use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

const FRAME_CDP: u8 = 0;
const FRAME_HTTP_REQ: u8 = 1;
const FRAME_HTTP_RESP: u8 = 2;
const FRAME_RESET: u8 = 3;
pub const CDP_READY: u64 = 0x4344_5031;
pub const CDP_EOF: u64 = u64::MAX;

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_WS_FRAME: usize = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleAction {
    Park,
    RealPace,
    Jump,
}

struct BridgeState {
    host_to_guest: VecDeque<Vec<u8>>,
    active_ws: Option<(u64, mpsc::Sender<Vec<u8>>)>,
    http_waiters: HashMap<u64, mpsc::Sender<Vec<u8>>>,
    cdp_inflight: HashSet<u64>,
    pending_resets: usize,
    closed: bool,
    last_disconnect: Instant,
}

pub struct Bridge {
    state: Mutex<BridgeState>,
    cv: Condvar,
    started: Instant,
    wait_cap: Duration,
    idle_timeout: Option<Duration>,
    next_id: AtomicU64,
}

impl Bridge {
    pub fn new(wait_cap: Duration, idle_timeout: Option<Duration>) -> Arc<Bridge> {
        let now = Instant::now();
        Arc::new(Bridge {
            state: Mutex::new(BridgeState {
                host_to_guest: VecDeque::new(),
                active_ws: None,
                http_waiters: HashMap::new(),
                cdp_inflight: HashSet::new(),
                pending_resets: 0,
                closed: false,
                last_disconnect: now,
            }),
            cv: Condvar::new(),
            started: now,
            wait_cap,
            idle_timeout,
            next_id: AtomicU64::new(1),
        })
    }

    pub fn shutdown(&self) {
        let mut s = self.state.lock().unwrap();
        s.closed = true;
        s.active_ws = None;
        s.http_waiters.clear();
        s.cdp_inflight.clear();
        s.pending_resets = 0;
        self.cv.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }

    pub fn is_timed_out(&self) -> bool {
        if self.started.elapsed() >= self.wait_cap {
            return true;
        }
        if let Some(idle) = self.idle_timeout {
            let s = self.state.lock().unwrap();
            let only_reset = s
                .host_to_guest
                .iter()
                .all(|f| f.first() == Some(&FRAME_RESET));
            if s.active_ws.is_none()
                && only_reset
                && s.http_waiters.is_empty()
                && s.last_disconnect.elapsed() >= idle
            {
                return true;
            }
        }
        false
    }

    pub fn idle_action(&self, jump_mode: bool) -> IdleAction {
        let s = self.state.lock().unwrap();
        if s.closed || !s.host_to_guest.is_empty() {
            return IdleAction::Jump;
        }
        if s.pending_resets > 0 {
            return if jump_mode {
                IdleAction::Jump
            } else {
                IdleAction::RealPace
            };
        }
        if s.active_ws.is_none() && s.http_waiters.is_empty() {
            return IdleAction::Park;
        }
        if jump_mode && (!s.cdp_inflight.is_empty() || !s.http_waiters.is_empty()) {
            return IdleAction::Jump;
        }
        IdleAction::RealPace
    }

    pub fn wait_while_parked(&self, max_wait: Duration) {
        let s = self.state.lock().unwrap();
        if s.closed
            || !s.host_to_guest.is_empty()
            || s.active_ws.is_some()
            || !s.http_waiters.is_empty()
        {
            return;
        }
        let _ = self.cv.wait_timeout(s, max_wait);
    }

    pub fn wait_for_host_frame(&self, max_wait: Duration) -> bool {
        let s = self.state.lock().unwrap();
        if s.closed || !s.host_to_guest.is_empty() {
            return true;
        }
        let (s, _) = self.cv.wait_timeout(s, max_wait).unwrap();
        s.closed || !s.host_to_guest.is_empty()
    }

    fn push_cdp_from_host(&self, payload: &[u8]) {
        let mut s = self.state.lock().unwrap();
        if s.closed {
            return;
        }
        if let (Some(id), true) = cdp_msg_id(payload) {
            s.cdp_inflight.insert(id);
        }
        s.host_to_guest.push_back(encode_cdp(payload));
        self.cv.notify_all();
    }

    pub fn peek_host_len(&self) -> u64 {
        if self.is_timed_out() {
            self.shutdown();
        }
        let s = self.state.lock().unwrap();
        if s.closed {
            CDP_EOF
        } else if let Some(front) = s.host_to_guest.front() {
            front.len() as u64
        } else {
            0
        }
    }

    pub fn pop_host_frame(&self) -> Option<Vec<u8>> {
        let mut s = self.state.lock().unwrap();
        s.host_to_guest.pop_front()
    }

    pub fn on_guest_frame(&self, frame: Vec<u8>) {
        let Some((&kind, payload)) = frame.split_first() else {
            return;
        };
        match kind {
            FRAME_CDP => {
                let mut s = self.state.lock().unwrap();
                if s.pending_resets > 0 {
                    return;
                }
                if let (Some(id), false) = cdp_msg_id(payload) {
                    s.cdp_inflight.remove(&id);
                }
                if let Some((_, tx)) = &s.active_ws
                    && tx.send(payload.to_vec()).is_err()
                {
                    s.active_ws = None;
                    s.cdp_inflight.clear();
                    s.last_disconnect = Instant::now();
                    if !s.closed {
                        s.pending_resets += 1;
                        s.host_to_guest.push_back(vec![FRAME_RESET]);
                    }
                    self.cv.notify_all();
                }
            }
            FRAME_RESET => {
                let mut s = self.state.lock().unwrap();
                s.pending_resets = s.pending_resets.saturating_sub(1);
                self.cv.notify_all();
            }
            FRAME_HTTP_RESP => {
                if payload.len() < 8 {
                    return;
                }
                let req_id = u64::from_le_bytes(payload[..8].try_into().unwrap());
                let body = payload[8..].to_vec();
                let tx = self.state.lock().unwrap().http_waiters.remove(&req_id);
                if let Some(tx) = tx {
                    let _ = tx.send(body);
                }
            }
            _ => {}
        }
    }

    fn attach_ws(&self) -> (u64, mpsc::Receiver<Vec<u8>>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        let mut s = self.state.lock().unwrap();
        if s.active_ws.is_some() && !s.closed {
            s.pending_resets += 1;
            s.host_to_guest.push_back(vec![FRAME_RESET]);
        }
        s.cdp_inflight.clear();
        s.active_ws = Some((id, tx));
        self.cv.notify_all();
        (id, rx)
    }

    fn detach_ws(&self, id: u64) {
        let mut s = self.state.lock().unwrap();
        if s.active_ws.as_ref().is_some_and(|(cur, _)| *cur == id) {
            s.active_ws = None;
            s.cdp_inflight.clear();
            s.last_disconnect = Instant::now();
            if !s.closed {
                s.pending_resets += 1;
                s.host_to_guest.push_back(vec![FRAME_RESET]);
            }
            self.cv.notify_all();
        }
    }

    fn proxy_http(&self, guest_port: u16, req: &[u8], timeout: Duration) -> Option<Vec<u8>> {
        let req_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        {
            let mut s = self.state.lock().unwrap();
            if s.closed {
                return None;
            }
            s.http_waiters.insert(req_id, tx);
            s.host_to_guest
                .push_back(encode_http_req(req_id, guest_port, req));
            self.cv.notify_all();
        }
        let resp = rx.recv_timeout(timeout).ok();
        if resp.is_none() {
            self.state.lock().unwrap().http_waiters.remove(&req_id);
        }
        resp
    }
}

fn encode_cdp(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + payload.len());
    out.push(FRAME_CDP);
    out.extend_from_slice(payload);
    out
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

fn skip_json_string(b: &[u8], mut i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

fn skip_json_value(b: &[u8], mut i: usize) -> Option<usize> {
    i = skip_ws(b, i);
    match *b.get(i)? {
        b'"' => skip_json_string(b, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            while i < b.len() {
                match b[i] {
                    b'"' => i = skip_json_string(b, i)?,
                    b'{' | b'[' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        i += 1;
                        if depth == 0 {
                            return Some(i);
                        }
                    }
                    _ => i += 1,
                }
            }
            None
        }
        _ => {
            while i < b.len() && !matches!(b[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
            {
                i += 1;
            }
            Some(i)
        }
    }
}

fn cdp_msg_id(b: &[u8]) -> (Option<u64>, bool) {
    let mut i = skip_ws(b, 0);
    if b.get(i) != Some(&b'{') {
        return (None, false);
    }
    i += 1;
    let mut id = None;
    let mut has_method = false;
    loop {
        i = skip_ws(b, i);
        if b.get(i) == Some(&b'}') || i >= b.len() {
            break;
        }
        let key_start = i + 1;
        let Some(key_end_quote) = skip_json_string(b, i) else {
            break;
        };
        let key = &b[key_start..key_end_quote - 1];
        i = skip_ws(b, key_end_quote);
        if b.get(i) != Some(&b':') {
            break;
        }
        i = skip_ws(b, i + 1);
        if key == b"id" {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i > start {
                id = std::str::from_utf8(&b[start..i])
                    .ok()
                    .and_then(|s| s.parse().ok());
            } else if let Some(next) = skip_json_value(b, start) {
                i = next;
            } else {
                break;
            }
        } else {
            if key == b"method" {
                has_method = true;
            }
            let Some(next) = skip_json_value(b, i) else {
                break;
            };
            i = next;
        }
        i = skip_ws(b, i);
        if b.get(i) == Some(&b',') {
            i += 1;
        }
    }
    (id, has_method)
}

fn encode_http_req(req_id: u64, guest_port: u16, req: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(11 + req.len());
    out.push(FRAME_HTTP_REQ);
    out.extend_from_slice(&req_id.to_le_bytes());
    out.extend_from_slice(&guest_port.to_le_bytes());
    out.extend_from_slice(req);
    out
}

pub fn start_server(bridge: Arc<Bridge>, port: u16) -> std::io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let actual_port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    std::thread::spawn(move || {
        while !bridge.is_closed() {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_nodelay(true);
                    let b = Arc::clone(&bridge);
                    std::thread::spawn(move || handle_cdp_conn(b, actual_port, stream));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    Ok(actual_port)
}

pub fn start_forwarder(
    bridge: Arc<Bridge>,
    host_port: u16,
    guest_port: u16,
) -> std::io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", host_port))?;
    let actual_port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    std::thread::spawn(move || {
        while !bridge.is_closed() {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_nodelay(true);
                    let b = Arc::clone(&bridge);
                    std::thread::spawn(move || handle_http_forward(b, guest_port, stream));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    Ok(actual_port)
}

fn read_http_head(reader: &mut BufReader<TcpStream>) -> Option<(String, Vec<(String, String)>)> {
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).ok()? == 0 {
        return None;
    }
    let request_line = request_line.trim_end_matches(['\r', '\n']).to_string();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    Some((request_line, headers))
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn handle_cdp_conn(bridge: Arc<Bridge>, port: u16, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream);
    let Some((req_line, headers)) = read_http_head(&mut reader) else {
        return;
    };
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    if find_header(&headers, "upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
        let Some(key) = find_header(&headers, "sec-websocket-key") else {
            return;
        };
        let accept = ws_accept_key(key);
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        if reader.get_mut().write_all(resp.as_bytes()).is_err() {
            return;
        }
        let _ = reader.get_mut().set_read_timeout(None);
        run_ws_session(bridge, reader);
        return;
    }
    let clean_path = path.split('?').next().unwrap_or(path).trim_end_matches('/');
    let (status, body) = if method == "GET" && clean_path == "/json/version" {
        (
            "200 OK",
            format!(
                "{{\"Browser\":\"Chrome/159.0.0.0\",\"Protocol-Version\":\"1.3\",\"User-Agent\":\"HeadlessChrome/159.0.0.0\",\"V8-Version\":\"15.9.0\",\"WebKit-Version\":\"537.36\",\"webSocketDebuggerUrl\":\"ws://127.0.0.1:{port}/devtools/browser/glimpse\"}}"
            ),
        )
    } else if method == "GET" && (clean_path == "/json" || clean_path == "/json/list") {
        ("200 OK", "[]".to_string())
    } else {
        ("404 Not Found", "{}".to_string())
    };
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = reader.get_mut().write_all(resp.as_bytes());
}

fn run_ws_session(bridge: Arc<Bridge>, mut reader: BufReader<TcpStream>) {
    let Ok(mut writer) = reader.get_ref().try_clone() else {
        return;
    };
    let (ws_id, rx) = bridge.attach_ws();
    let writer_handle = std::thread::spawn(move || {
        while let Ok(msg) = rx.recv() {
            if write_ws_frame(&mut writer, 0x1, &msg).is_err() {
                break;
            }
        }
    });
    let mut assembled = Vec::new();
    let mut in_fragment = false;
    loop {
        match read_ws_frame(&mut reader) {
            Ok(WsFrame::Text(data, fin)) | Ok(WsFrame::Binary(data, fin)) => {
                if fin && !in_fragment {
                    bridge.push_cdp_from_host(&data);
                } else {
                    assembled.extend_from_slice(&data);
                    in_fragment = !fin;
                    if fin {
                        bridge.push_cdp_from_host(&assembled);
                        assembled.clear();
                    }
                }
            }
            Ok(WsFrame::Continuation(data, fin)) => {
                if !in_fragment {
                    break;
                }
                assembled.extend_from_slice(&data);
                if fin {
                    in_fragment = false;
                    bridge.push_cdp_from_host(&assembled);
                    assembled.clear();
                }
            }
            Ok(WsFrame::Ping(data)) => {
                if write_ws_frame(reader.get_mut(), 0xA, &data).is_err() {
                    break;
                }
            }
            Ok(WsFrame::Pong) => {}
            Ok(WsFrame::Close) | Err(_) => {
                let _ = write_ws_frame(reader.get_mut(), 0x8, &[]);
                break;
            }
        }
    }
    bridge.detach_ws(ws_id);
    let _ = writer_handle.join();
}

fn handle_http_forward(bridge: Arc<Bridge>, guest_port: u16, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream);
    let Some((req_line, headers)) = read_http_head(&mut reader) else {
        return;
    };
    let content_len: usize = find_header(&headers, "content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; content_len.min(16 << 20)];
    if !body.is_empty() && reader.read_exact(&mut body).is_err() {
        return;
    }
    let mut raw = Vec::new();
    raw.extend_from_slice(req_line.as_bytes());
    raw.extend_from_slice(b"\r\n");
    for (k, v) in &headers {
        if k.eq_ignore_ascii_case("connection") {
            continue;
        }
        raw.extend_from_slice(k.as_bytes());
        raw.extend_from_slice(b": ");
        raw.extend_from_slice(v.as_bytes());
        raw.extend_from_slice(b"\r\n");
    }
    raw.extend_from_slice(b"Connection: close\r\n\r\n");
    raw.extend_from_slice(&body);
    let resp = bridge
        .proxy_http(guest_port, &raw, Duration::from_secs(15))
        .unwrap_or_else(|| {
            b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
        });
    let _ = reader.get_mut().write_all(&resp);
}

enum WsFrame {
    Text(Vec<u8>, bool),
    Binary(Vec<u8>, bool),
    Continuation(Vec<u8>, bool),
    Ping(Vec<u8>),
    Pong,
    Close,
}

fn read_ws_frame<R: Read>(r: &mut R) -> std::io::Result<WsFrame> {
    let mut hdr = [0u8; 2];
    r.read_exact(&mut hdr)?;
    let fin = hdr[0] & 0x80 != 0;
    let opcode = hdr[0] & 0x0f;
    let masked = hdr[1] & 0x80 != 0;
    let len_code = hdr[1] & 0x7f;
    let len: usize = match len_code {
        126 => {
            let mut b = [0u8; 2];
            r.read_exact(&mut b)?;
            u16::from_be_bytes(b) as usize
        }
        127 => {
            let mut b = [0u8; 8];
            r.read_exact(&mut b)?;
            u64::from_be_bytes(b) as usize
        }
        n => n as usize,
    };
    if len > MAX_WS_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "websocket frame too large",
        ));
    }
    let mask = if masked {
        let mut m = [0u8; 4];
        r.read_exact(&mut m)?;
        Some(m)
    } else {
        None
    };
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i & 3];
        }
    }
    Ok(match opcode {
        0x0 => WsFrame::Continuation(payload, fin),
        0x1 => WsFrame::Text(payload, fin),
        0x2 => WsFrame::Binary(payload, fin),
        0x8 => WsFrame::Close,
        0x9 => WsFrame::Ping(payload),
        0xA => WsFrame::Pong,
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unknown websocket opcode",
            ));
        }
    })
}

fn write_ws_frame<W: Write>(w: &mut W, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut hdr = Vec::with_capacity(10);
    hdr.push(0x80 | (opcode & 0x0f));
    let len = payload.len();
    if len < 126 {
        hdr.push(len as u8);
    } else if len <= u16::MAX as usize {
        hdr.push(126);
        hdr.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        hdr.push(127);
        hdr.extend_from_slice(&(len as u64).to_be_bytes());
    }
    w.write_all(&hdr)?;
    w.write_all(payload)?;
    w.flush()
}

fn ws_accept_key(key: &str) -> String {
    let mut input = Vec::with_capacity(key.len() + WS_GUID.len());
    input.extend_from_slice(key.trim().as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    base64_encode(&sha1(&input))
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdcu32),
                _ => (b ^ c ^ d, 0xca62_c1d6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn encode_http_resp(req_id: u64, resp: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(9 + resp.len());
        out.push(FRAME_HTTP_RESP);
        out.extend_from_slice(&req_id.to_le_bytes());
        out.extend_from_slice(resp);
        out
    }

    fn write_masked_ws_frame<W: Write>(
        w: &mut W,
        opcode: u8,
        fin: bool,
        mask: [u8; 4],
        payload: &[u8],
    ) {
        let mut hdr = Vec::new();
        hdr.push((if fin { 0x80 } else { 0 }) | (opcode & 0x0f));
        let len = payload.len();
        if len < 126 {
            hdr.push(0x80 | len as u8);
        } else if len <= u16::MAX as usize {
            hdr.push(0x80 | 126);
            hdr.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            hdr.push(0x80 | 127);
            hdr.extend_from_slice(&(len as u64).to_be_bytes());
        }
        hdr.extend_from_slice(&mask);
        w.write_all(&hdr).unwrap();
        let masked: Vec<u8> = payload
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ mask[i & 3])
            .collect();
        w.write_all(&masked).unwrap();
        w.flush().unwrap();
    }

    #[test]
    fn ws_accept_key_matches_rfc6455_vector() {
        assert_eq!(
            ws_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn ws_frame_codec_handles_small_medium_and_masked() {
        let mut buf = Vec::new();
        let small = br#"{"id":1,"method":"Browser.getVersion"}"#;
        write_masked_ws_frame(&mut buf, 0x1, true, [0x37, 0xfa, 0x21, 0x3d], small);
        let medium = vec![b'x'; 2000];
        write_ws_frame(&mut buf, 0x1, &medium).unwrap();
        let mut cur = Cursor::new(buf);
        match read_ws_frame(&mut cur).unwrap() {
            WsFrame::Text(data, true) => assert_eq!(data, small),
            _ => panic!("expected text frame"),
        }
        match read_ws_frame(&mut cur).unwrap() {
            WsFrame::Text(data, true) => assert_eq!(data, medium),
            _ => panic!("expected medium text frame"),
        }
    }

    #[test]
    fn cdp_http_handshake_echo_reconnect_and_shutdown() {
        let bridge = Bridge::new(Duration::from_secs(10), None);
        let port = start_server(Arc::clone(&bridge), 0).unwrap();

        for path in ["/json/version", "/json/version/", "/json/version/?t=1"] {
            let mut http = TcpStream::connect(("127.0.0.1", port)).unwrap();
            http.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
                .unwrap();
            let mut resp = String::new();
            http.read_to_string(&mut resp).unwrap();
            assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"), "path={path}");
            assert!(resp.contains(&format!(
                "\"webSocketDebuggerUrl\":\"ws://127.0.0.1:{port}/devtools/browser/glimpse\""
            )));
        }
        for path in ["/json", "/json/", "/json/list", "/json/list/"] {
            let mut http = TcpStream::connect(("127.0.0.1", port)).unwrap();
            http.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
                .unwrap();
            let mut resp = String::new();
            http.read_to_string(&mut resp).unwrap();
            assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"), "path={path}");
            assert!(resp.ends_with("\r\n\r\n[]"), "path={path}");
        }
        {
            let mut http = TcpStream::connect(("127.0.0.1", port)).unwrap();
            http.write_all(b"GET /json/unknown HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                .unwrap();
            let mut resp = String::new();
            http.read_to_string(&mut resp).unwrap();
            assert!(resp.starts_with("HTTP/1.1 404 Not Found\r\n"));
        }

        let guest_bridge = Arc::clone(&bridge);
        let guest = std::thread::spawn(move || {
            let mut resets = 0usize;
            loop {
                let len = guest_bridge.peek_host_len();
                if len == CDP_EOF {
                    break;
                }
                if len == 0 {
                    guest_bridge.wait_while_parked(Duration::from_millis(10));
                    continue;
                }
                let frame = guest_bridge.pop_host_frame().unwrap();
                if frame[0] == FRAME_RESET {
                    resets += 1;
                    guest_bridge.on_guest_frame(vec![FRAME_RESET]);
                    continue;
                }
                assert_eq!(frame[0], FRAME_CDP);
                let reply = format!("{{\"echo\":{}}}", String::from_utf8_lossy(&frame[1..]));
                guest_bridge.on_guest_frame(encode_cdp(reply.as_bytes()));
            }
            resets
        });

        for id in [1u32, 2u32] {
            let mut ws = TcpStream::connect(("127.0.0.1", port)).unwrap();
            ws.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let req = format!(
                "GET /devtools/browser/glimpse HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
            );
            ws.write_all(req.as_bytes()).unwrap();
            let mut reader = BufReader::new(ws);
            let (status, headers) = read_http_head(&mut reader).unwrap();
            assert!(status.starts_with("HTTP/1.1 101 "));
            assert_eq!(
                find_header(&headers, "sec-websocket-accept"),
                Some("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
            );

            let msg = format!("{{\"id\":{id},\"method\":\"Target.getTargets\"}}");
            let half = msg.len() / 2;
            write_masked_ws_frame(
                reader.get_mut(),
                0x1,
                false,
                [1, 2, 3, 4],
                &msg.as_bytes()[..half],
            );
            write_masked_ws_frame(
                reader.get_mut(),
                0x0,
                true,
                [5, 6, 7, 8],
                &msg.as_bytes()[half..],
            );
            match read_ws_frame(&mut reader).unwrap() {
                WsFrame::Text(data, true) => {
                    assert_eq!(
                        String::from_utf8(data).unwrap(),
                        format!("{{\"echo\":{msg}}}")
                    );
                }
                _ => panic!("expected echo text frame"),
            }
            write_masked_ws_frame(reader.get_mut(), 0x8, true, [9, 9, 9, 9], &[]);
            let _ = read_ws_frame(&mut reader);
        }

        bridge.shutdown();
        let resets = guest.join().unwrap();
        assert!(resets >= 1);
        assert_eq!(bridge.peek_host_len(), CDP_EOF);
    }

    #[test]
    fn http_forwarder_round_trips_and_wait_cap_closes_bridge() {
        let bridge = Bridge::new(Duration::from_millis(400), None);
        let fwd_port = start_forwarder(Arc::clone(&bridge), 0, 4010).unwrap();

        let guest_bridge = Arc::clone(&bridge);
        let guest = std::thread::spawn(move || {
            while guest_bridge.peek_host_len() != CDP_EOF {
                if let Some(frame) = guest_bridge.pop_host_frame() {
                    assert_eq!(frame[0], FRAME_HTTP_REQ);
                    let req_id = u64::from_le_bytes(frame[1..9].try_into().unwrap());
                    let port = u16::from_le_bytes(frame[9..11].try_into().unwrap());
                    assert_eq!(port, 4010);
                    let req_text = String::from_utf8_lossy(&frame[11..]);
                    assert!(req_text.starts_with("GET /health HTTP/1.1\r\n"));
                    let body = b"{\"ok\":true}";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let mut raw = resp.into_bytes();
                    raw.extend_from_slice(body);
                    guest_bridge.on_guest_frame(encode_http_resp(req_id, &raw));
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        });

        let mut s = TcpStream::connect(("127.0.0.1", fwd_port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.contains("{\"ok\":true}"));

        guest.join().unwrap();
        assert!(bridge.is_closed());
    }

    #[test]
    fn abrupt_disconnect_triggers_idle_timeout_and_ping_replies_pong() {
        let bridge = Bridge::new(Duration::from_secs(10), Some(Duration::from_millis(120)));
        let port = start_server(Arc::clone(&bridge), 0).unwrap();

        let mut ws = TcpStream::connect(("127.0.0.1", port)).unwrap();
        ws.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let req = format!(
            "GET /devtools/browser/glimpse HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        ws.write_all(req.as_bytes()).unwrap();
        let mut reader = BufReader::new(ws);
        let (status, _) = read_http_head(&mut reader).unwrap();
        assert!(status.starts_with("HTTP/1.1 101 "));

        write_masked_ws_frame(reader.get_mut(), 0x9, true, [1, 3, 5, 7], b"hi");
        match read_ws_frame(&mut reader).unwrap() {
            WsFrame::Pong => {}
            _ => panic!("expected pong frame"),
        }
        drop(reader);

        let deadline = Instant::now() + Duration::from_secs(3);
        while bridge.peek_host_len() != CDP_EOF {
            assert!(
                Instant::now() < deadline,
                "bridge did not close after disconnect"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(bridge.is_closed());
    }

    #[test]
    fn cdp_msg_id_parses_top_level_and_ignores_nested_keys() {
        assert_eq!(
            cdp_msg_id(br#"{"id":42,"method":"Browser.getVersion","params":{}}"#),
            (Some(42), true)
        );
        assert_eq!(
            cdp_msg_id(br#"{"id":42,"result":{"method":"GET","nested":{"id":99}}}"#),
            (Some(42), false)
        );
        assert_eq!(
            cdp_msg_id(br#"{"method":"Target.attachedToTarget","params":{"id":7}}"#),
            (None, true)
        );
    }

    #[test]
    fn idle_action_paces_idle_client_and_jumps_only_inflight_or_queued() {
        let bridge = Bridge::new(Duration::from_secs(10), None);
        assert_eq!(bridge.idle_action(true), IdleAction::Park);
        assert_eq!(bridge.idle_action(false), IdleAction::Park);

        let (ws_id, _rx) = bridge.attach_ws();
        assert_eq!(bridge.idle_action(true), IdleAction::RealPace);
        assert_eq!(bridge.idle_action(false), IdleAction::RealPace);

        bridge.push_cdp_from_host(br#"{"id":1,"method":"Browser.getVersion"}"#);
        assert_eq!(bridge.idle_action(true), IdleAction::Jump);
        assert_eq!(bridge.idle_action(false), IdleAction::Jump);

        let frame = bridge.pop_host_frame().unwrap();
        assert_eq!(frame[0], FRAME_CDP);
        assert_eq!(bridge.idle_action(true), IdleAction::Jump);
        assert_eq!(bridge.idle_action(false), IdleAction::RealPace);

        bridge.on_guest_frame(encode_cdp(br#"{"id":1,"result":{"product":"Chrome"}}"#));
        assert_eq!(bridge.idle_action(true), IdleAction::RealPace);

        let b2 = Arc::clone(&bridge);
        let t0 = Instant::now();
        let woke = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(25));
            b2.push_cdp_from_host(br#"{"id":2,"method":"Target.getTargets"}"#);
        });
        assert!(bridge.wait_for_host_frame(Duration::from_secs(2)));
        assert!(t0.elapsed() < Duration::from_millis(300));
        woke.join().unwrap();
        let _ = bridge.pop_host_frame();

        bridge.detach_ws(ws_id);
        assert_eq!(bridge.idle_action(true), IdleAction::Jump);
        assert_eq!(bridge.pop_host_frame(), Some(vec![FRAME_RESET]));
        assert_eq!(bridge.idle_action(true), IdleAction::Jump);
        bridge.on_guest_frame(vec![FRAME_RESET]);
        assert_eq!(bridge.idle_action(true), IdleAction::Park);
    }
}
