#[path = "../../src/tree.rs"]
mod tree;
use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn sync();
    fn reboot(cmd: i32) -> i32;
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn munmap(addr: *mut u8, len: usize) -> i32;
    fn mount(
        src: *const std::ffi::c_char,
        target: *const std::ffi::c_char,
        fstype: *const std::ffi::c_char,
        flags: u64,
        data: *const u8,
    ) -> i32;
    fn pipe(fds: *mut i32) -> i32;
    fn socket(domain: i32, kind: i32, protocol: i32) -> i32;
    fn ioctl(fd: i32, req: u64, ...) -> i32;
    fn clock_settime(clock: i32, ts: *const [i64; 2]) -> i32;
    fn dup2(old: i32, new: i32) -> i32;
}

const RB_POWER_OFF: i32 = 0x4321fedc_u32 as i32;
const GLIMPSE_DEV: i64 = 0x0a00_0000;
const PROT_RW: i32 = 0x1 | 0x2;
const MAP_SHARED: i32 = 0x01;
const O_SYNC: i32 = 0o4010000;
const DONE: u64 = u64::MAX;
const FAILED: u64 = u64::MAX - 1;
const BROWSER: u64 = 1 << 62;
const LAUNCH: u64 = BROWSER | 1;
const RUN: u64 = BROWSER | 2;
const ACTION: u64 = BROWSER | 3;
const WORLD: u64 = BROWSER | 4;
const PUT: u64 = BROWSER | 5;
const TREEHASH: u64 = BROWSER | 6;
const CDP: u64 = BROWSER | 7;
const CDP_READY: u64 = 0x4344_5031;
const CDP_EOF: u64 = u64::MAX;
const FRAME_CDP: u8 = 0;
const FRAME_HTTP_REQ: u8 = 1;
const FRAME_HTTP_RESP: u8 = 2;
const FRAME_RESET: u8 = 3;
const CDP_WAIT: Duration = Duration::from_millis(10);
const INBOX: usize = 16 << 20;
const DEV_WARP_WORD: usize = 9;
const SETTLE_MS: u64 = 2000;
const BROWSER_SETTLE_MS: u64 = 2000;
const TIMEOUT: Duration = Duration::from_secs(120);
static DEV: std::sync::atomic::AtomicPtr<u64> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

fn mount_fs(fstype: &str, target: &str) {
    let _ = std::fs::create_dir_all(target);
    let c = |s: &str| CString::new(s).unwrap();
    let (s, t, f) = (c(fstype), c(target), c(fstype));
    unsafe { mount(s.as_ptr(), t.as_ptr(), f.as_ptr(), 0, std::ptr::null()) };
}

fn log(kmsg: &mut File, line: &str) {
    let _ = kmsg.write_all(format!("glimpse-init: {line}\n").as_bytes());
}

fn os_pipe() -> (i32, i32) {
    let mut fds = [0i32; 2];
    assert_eq!(unsafe { pipe(fds.as_mut_ptr()) }, 0);
    (fds[0], fds[1])
}

const PAGE_JS: &str = include_str!("page.js");

fn page_js_esc() -> &'static str {
    static ESC: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ESC.get_or_init(|| json_esc(PAGE_JS))
}

fn is_missing_glimpse(response: &str) -> bool {
    response.contains("\"exceptionDetails\"")
        && response.contains("ReferenceError")
        && response.contains("__glimpse")
}

fn drain_cdp_messages(buf: &mut Vec<u8>, mut emit: impl FnMut(String) -> bool) -> bool {
    let mut pos = 0;
    while let Some(rel) = buf[pos..].iter().position(|&b| b == 0) {
        let end = pos + rel;
        let msg = String::from_utf8_lossy(&buf[pos..end]).into_owned();
        pos = end + 1;
        if !emit(msg) {
            return false;
        }
    }
    if pos > 0 {
        buf.drain(..pos);
    }
    true
}

fn str_field(json: &str, key: &str) -> Option<String> {
    let at = json.find(&format!("\"{key}\":\""))? + key.len() + 4;
    let mut out = String::new();
    let mut chars = json[at..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('?'));
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

fn http_get(url: &str, header: &str) -> Option<String> {
    let rest = url.strip_prefix("http://")?;
    let (host, path) = rest
        .split_once('/')
        .map(|(h, p)| (h, format!("/{p}")))
        .unwrap_or((rest, "/".into()));
    let mut s = std::net::TcpStream::connect(host).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    let extra = if header.is_empty() {
        String::new()
    } else {
        format!("{header}\r\n")
    };
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: {host}\r\n{extra}\r\n").as_bytes())
        .ok()?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Some(
        text.split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default(),
    )
}

fn field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let at = json.find(&format!("\"{key}\":\""))? + key.len() + 4;
    Some(&json[at..at + json[at..].find('"')?])
}

fn recv_deadline(rx: &mpsc::Receiver<String>, deadline: Instant) -> Option<String> {
    let left = deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())?;
    rx.recv_timeout(left).ok()
}

struct Request {
    loader: String,
    url: String,
    responded: bool,
    last: Instant,
}

struct Browser {
    child: Child,
    console: mpsc::Receiver<String>,
    cdp_out: File,
    cdp_in: mpsc::Receiver<String>,
    next_id: u64,
    session: String,
    dom_ax_enabled: bool,
    page_js_ready: bool,
    inflight: std::collections::BTreeMap<String, Request>,
    net_active: Instant,
    offsite: Vec<String>,
}

impl Browser {
    fn launch(kmsg: &mut File, url: &str) -> Option<Browser> {
        let (to_browser_r, to_browser_w) = os_pipe();
        let (from_browser_r, from_browser_w) = os_pipe();
        let mut cmd = Command::new("/usr/lib/chromium/chromium-headless-shell");
        cmd.args([
            "--no-sandbox",
            "--disable-gpu",
            "--hide-scrollbars",
            "--enable-logging=stderr",
            "--v=0",
            "--user-data-dir=/tmp/chrome",
            "--no-first-run",
            "--window-size=800,600",
            "--remote-debugging-pipe",
            url,
        ])
        .env("HOME", "/tmp")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
        unsafe {
            cmd.pre_exec(move || {
                dup2(to_browser_r, 3);
                dup2(from_browser_w, 4);
                Ok(())
            });
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                log(kmsg, &format!("spawn failed: {e}"));
                return None;
            }
        };
        unsafe {
            File::from_raw_fd(to_browser_r);
            File::from_raw_fd(from_browser_w);
        }
        let stderr = child.stderr.take().unwrap();
        let (tx, console) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut reader = unsafe { File::from_raw_fd(from_browser_r) };
        let (tx, cdp_in) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 65536];
            while let Ok(n) = reader.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if !drain_cdp_messages(&mut buf, |msg| tx.send(msg).is_ok()) {
                    return;
                }
            }
        });
        let mut b = Browser {
            child,
            console,
            cdp_out: unsafe { File::from_raw_fd(to_browser_w) },
            cdp_in,
            next_id: 1,
            session: String::new(),
            dom_ax_enabled: false,
            page_js_ready: false,
            inflight: Default::default(),
            net_active: Instant::now(),
            offsite: Vec::new(),
        };
        if url.starts_with("file:///journey") {
            b.wait_console(kmsg, "ready")?;
        }
        let t0 = Instant::now();
        let targets = loop {
            let t = b.call(None, "Target.getTargets", "{}")?;
            if t.contains("\"type\":\"page\"") {
                break t;
            }
            if t0.elapsed() > TIMEOUT {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let page = targets.split("\"type\":\"page\"").next()?;
        let target = page
            .rsplit("\"targetId\":\"")
            .next()?
            .split('"')
            .next()?
            .to_string();
        let attached = b.call(
            None,
            "Target.attachToTarget",
            &format!("{{\"targetId\":\"{target}\",\"flatten\":true}}"),
        )?;
        b.session = field(&attached, "sessionId")?.to_string();
        let session = b.session.clone();
        b.call(Some(&session), "Page.enable", "{}")?;
        Some(b)
    }

    fn call(&mut self, session: Option<&str>, method: &str, params: &str) -> Option<String> {
        self.call_with_timeout(session, method, params, TIMEOUT)
    }

    fn call_with_timeout(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: &str,
        timeout: Duration,
    ) -> Option<String> {
        let id = self.next_id;
        self.next_id += 1;
        let session = session
            .map(|s| format!(",\"sessionId\":\"{s}\""))
            .unwrap_or_default();
        let msg = format!("{{\"id\":{id}{session},\"method\":\"{method}\",\"params\":{params}}}\0");
        self.cdp_out.write_all(msg.as_bytes()).ok()?;
        let want = format!("\"id\":{id},");
        let deadline = Instant::now() + timeout;
        loop {
            let m = recv_deadline(&self.cdp_in, deadline)?;
            if m.starts_with(&format!("{{{want}")) || m.contains(&want) && !m.contains("\"method\"")
            {
                return Some(m);
            }
            self.on_event(&m);
        }
    }

    fn on_event(&mut self, m: &str) {
        let Some(method) = field(m, "method") else {
            return;
        };
        let id = || field(m, "requestId").map(str::to_string);
        match method {
            "Network.requestWillBeSent" => {
                if let Some(url) = str_field(m, "url") {
                    let local = [
                        "data:",
                        "blob:",
                        "file:",
                        "about:",
                        "chrome-error:",
                        "http://127.0.0.1:",
                        "http://127.0.0.1/",
                        "http://localhost:",
                        "http://localhost/",
                    ]
                    .iter()
                    .any(|p| url.starts_with(p));
                    if !local && self.offsite.len() < 20 {
                        self.offsite.push(url.chars().take(200).collect());
                    }
                }
                if let Some(id) = id()
                    && !m.contains("\"type\":\"EventSource\"")
                {
                    let url: String = str_field(m, "url")
                        .unwrap_or_default()
                        .chars()
                        .take(120)
                        .collect();
                    let loader = field(m, "loaderId").unwrap_or_default().to_string();
                    self.inflight.insert(
                        id,
                        Request {
                            loader,
                            url,
                            responded: false,
                            last: Instant::now(),
                        },
                    );
                    self.net_active = Instant::now();
                }
            }
            "Page.frameNavigated" if !m.contains("\"parentId\"") => {
                self.page_js_ready = false;
                if let Some(loader) = field(m, "loaderId") {
                    self.inflight.retain(|_, r| r.loader == loader);
                }
            }
            "Network.responseReceived" | "Network.dataReceived" => {
                if let Some(r) = id().and_then(|id| self.inflight.get_mut(&id)) {
                    r.responded |= method == "Network.responseReceived";
                    r.last = Instant::now();
                }
            }
            "Network.loadingFinished" | "Network.loadingFailed" => {
                if let Some(id) = id() {
                    self.inflight.remove(&id);
                    self.net_active = Instant::now();
                }
            }
            _ => {}
        }
    }

    fn wait_console(&mut self, kmsg: &mut File, prefix: &str) -> Option<()> {
        let t0 = Instant::now();
        let mut other = 0;
        loop {
            let line = self
                .console
                .recv_timeout(TIMEOUT.saturating_sub(t0.elapsed()))
                .ok()?;
            if let Some(rest) = line.split("GLIMPSE ").nth(1) {
                let msg = rest.split('"').next().unwrap_or(rest);
                log(kmsg, &format!("browser {msg}"));
                if msg.starts_with(prefix) {
                    return Some(());
                }
                if let Some(name) = msg.strip_prefix("SHOT ") {
                    let session = self.session.clone();
                    let png = self.call(
                        Some(&session),
                        "Page.captureScreenshot",
                        "{\"format\":\"png\"}",
                    )?;
                    let data = field(&png, "data")?;
                    log(
                        kmsg,
                        &format!("shot {name} {:016x}", fnv1a(data.as_bytes())),
                    );
                    self.call(
                        Some(&session),
                        "Runtime.evaluate",
                        "{\"expression\":\"resume()\"}",
                    )?;
                }
            } else if other < 40 && !line.contains("dbus") {
                other += 1;
                log(kmsg, &format!("chromium: {line}"));
            }
        }
    }

    fn eval_str(&mut self, expr: &str, gesture: bool) -> Option<String> {
        while let Ok(m) = self.cdp_in.try_recv() {
            self.on_event(&m);
        }
        let session = self.session.clone();
        let escaped = json_esc(expr);
        let mut r = if self.page_js_ready {
            let params = format!(
                "{{\"expression\":\"{escaped}\",\"returnByValue\":true,\"awaitPromise\":true,\"userGesture\":{gesture}}}"
            );
            self.call(Some(&session), "Runtime.evaluate", &params)?
        } else {
            let params = format!(
                "{{\"expression\":\"{};{escaped}\",\"returnByValue\":true,\"awaitPromise\":true,\"userGesture\":{gesture}}}",
                page_js_esc()
            );
            let r = self.call(Some(&session), "Runtime.evaluate", &params)?;
            self.page_js_ready = !r.contains("\"exceptionDetails\"");
            r
        };
        if is_missing_glimpse(&r) {
            let params = format!(
                "{{\"expression\":\"{};{escaped}\",\"returnByValue\":true,\"awaitPromise\":true,\"userGesture\":{gesture}}}",
                page_js_esc()
            );
            r = self.call(Some(&session), "Runtime.evaluate", &params)?;
            self.page_js_ready = !r.contains("\"exceptionDetails\"");
        }
        str_field(&r, "value").or_else(|| str_field(&r, "description"))
    }

    fn key_command(&mut self, command: &str) -> Option<()> {
        let session = self.session.clone();
        for kind in ["rawKeyDown", "keyUp"] {
            let cmds = if kind == "rawKeyDown" {
                format!(",\"commands\":[\"{command}\"]")
            } else {
                String::new()
            };
            self.call(
                Some(&session),
                "Input.dispatchKeyEvent",
                &format!("{{\"type\":\"{kind}\"{cmds}}}"),
            )?;
        }
        Some(())
    }

    fn point(&mut self, kmsg: &mut File, target: &str) -> Option<Option<(f64, f64)>> {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let v = self.eval_str(&format!("__glimpse.point({target})"), true)?;
            if v == "clicked" {
                return Some(None);
            }
            if let Some(p) = v
                .split_once(',')
                .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))
            {
                return Some(Some(p));
            }
            if Instant::now() >= until {
                log(kmsg, &format!("error {v}"));
                let _ = self.try_action(kmsg, "savefull failed");
                return None;
            }
            if let Ok(line) = self.console.recv_timeout(Duration::from_millis(20)) {
                self.console_line(kmsg, &line)?;
            }
        }
    }

    fn check(&mut self, kmsg: &mut File, check: &str, http: Option<(&str, &str)>) -> Option<()> {
        let body = match http {
            Some((url, header)) => http_get(url, header).unwrap_or_default(),
            None => String::new(),
        };
        let v = self.eval_str(
            &format!("__glimpse.check({check}, \"{}\")", json_esc(&body)),
            false,
        )?;
        if v == "ok" {
            return Some(());
        }
        let page = self
            .eval_str("__glimpse.quiet()", false)
            .unwrap_or_default();
        log(
            kmsg,
            &format!(
                "error check failed: {check} -> {v}; page {page}, {} requests in flight",
                self.inflight.len()
            ),
        );
        let _ = self.try_action(kmsg, "savefull failed");
        None
    }

    fn expect(
        &mut self,
        kmsg: &mut File,
        ms: u64,
        check: &str,
        http: Option<(&str, &str)>,
    ) -> Option<()> {
        let until = Instant::now() + Duration::from_millis(ms);
        let mut last = String::new();
        loop {
            let body = match http {
                Some((url, header)) => http_get(url, header).unwrap_or_default(),
                None => String::new(),
            };
            last = self
                .eval_str(
                    &format!("__glimpse.check({check}, \"{}\")", json_esc(&body)),
                    false,
                )
                .unwrap_or(last);
            if last == "ok" {
                return Some(());
            }
            if Instant::now() >= until {
                log(kmsg, &format!("error expect failed: {check} -> {last}"));
                let _ = self.try_action(kmsg, "savefull failed");
                return None;
            }
            if let Ok(line) = self
                .console
                .recv_timeout(Duration::from_millis(if http.is_some() { 100 } else { 20 }))
            {
                self.console_line(kmsg, &line)?;
            }
        }
    }

    fn settle(&mut self, kmsg: &mut File) -> Option<()> {
        let until = Instant::now() + Duration::from_secs(30);
        let mut last = String::new();
        let mut rounds = 0;
        loop {
            while let Ok(m) = self.cdp_in.try_recv() {
                self.on_event(&m);
            }
            let q = self
                .eval_str("__glimpse.quiet()", false)
                .unwrap_or_default();
            rounds += 1;
            let waiting = self
                .inflight
                .values()
                .any(|r| !r.responded || r.last.elapsed() < SETTLE_WINDOW);
            if !waiting && q == last && q.ends_with(" idle") {
                log(kmsg, &format!("settled after {rounds} rounds"));
                return Some(());
            }
            last = q;
            if Instant::now() >= until {
                let urls: Vec<&str> = self
                    .inflight
                    .values()
                    .map(|r| r.url.as_str())
                    .take(5)
                    .collect();
                log(
                    kmsg,
                    &format!(
                        "error did not settle in 30 s: {} requests in flight {urls:?}, page {last}",
                        self.inflight.len()
                    ),
                );
                let _ = self.try_action(kmsg, "savefull failed");
                return None;
            }
            let wake = Instant::now() + SETTLE_WINDOW;
            while let Some(left) = wake
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
            {
                if let Ok(line) = self.console.recv_timeout(left) {
                    self.console_line(kmsg, &line)?;
                }
            }
        }
    }

    fn eval(&mut self, expr: &str) -> Option<String> {
        let session = self.session.clone();
        let params = format!(
            "{{\"expression\":\"{}\",\"returnByValue\":true,\"awaitPromise\":true}}",
            json_esc(expr)
        );
        let r = self.call(Some(&session), "Runtime.evaluate", &params)?;
        field(&r, "value").map(str::to_string)
    }

    fn drain_console(&mut self, kmsg: &mut File) {
        while let Ok(line) = self.console.try_recv() {
            let _ = self.console_line(kmsg, &line);
        }
    }

    fn console_line(&mut self, kmsg: &mut File, line: &str) -> Option<()> {
        let rest = line.split(":CONSOLE").nth(1)?;
        let text = rest.split_once("] \"").map(|x| x.1).unwrap_or(rest);
        let text = text
            .rsplit_once("\", source:")
            .map(|x| x.0)
            .unwrap_or(text)
            .to_string();
        log(kmsg, &format!("console {text}"));
        if let Some(name) = text.strip_prefix("GLIMPSE SHOT ") {
            let session = self.session.clone();
            let png = self.call(
                Some(&session),
                "Page.captureScreenshot",
                "{\"format\":\"png\"}",
            )?;
            let data = field(&png, "data")?;
            log(
                kmsg,
                &format!("obs frame:{name} {:016x}", fnv1a(data.as_bytes())),
            );
            self.call(
                Some(&session),
                "Runtime.evaluate",
                "{\"expression\":\"resume()\"}",
            )?;
        }
        Some(())
    }

    fn wait_event(&mut self, method: &str) -> Option<()> {
        self.wait_event_with_timeout(method, TIMEOUT)
    }

    fn wait_event_with_timeout(&mut self, method: &str, timeout: Duration) -> Option<()> {
        let want = format!("\"method\":\"{method}\"");
        let deadline = Instant::now() + timeout;
        loop {
            let m = recv_deadline(&self.cdp_in, deadline)?;
            if m.contains(&want) {
                return Some(());
            }
            self.on_event(&m);
        }
    }

    fn locate(&mut self, kmsg: &mut File, kind: &str, rest: &str) -> Option<(f64, f64)> {
        match kind {
            "verify" => {
                let id: String = rest
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c))
                    .collect();
                let v = self.eval(&format!(
                    "(() => {{ const e = document.querySelector('[data-verify=\"{id}\"]'); \
                     if (!e) return 'missing ' + [...document.querySelectorAll('[data-verify]')].map(x => x.dataset.verify).join(' '); \
                     e.scrollIntoView({{block: 'center'}}); const r = e.getBoundingClientRect(); \
                     return (r.x + r.width / 2) + ',' + (r.y + r.height / 2); }})()"
                ))?;
                if let Some(present) = v.strip_prefix("missing ") {
                    log(kmsg, &format!("missing verify {id} present {present}"));
                    return None;
                }
                let (x, y) = v.split_once(',')?;
                Some((x.parse().ok()?, y.parse().ok()?))
            }
            "role" => {
                let (role, name) = rest.split_once(' ')?;
                let session = self.session.clone();
                if !self.dom_ax_enabled {
                    for domain in ["DOM.enable", "Accessibility.enable"] {
                        self.call(Some(&session), domain, "{}")?;
                    }
                    self.dom_ax_enabled = true;
                }
                let doc = self.call(
                    Some(&session),
                    "Runtime.evaluate",
                    "{\"expression\":\"document\"}",
                )?;
                let object = field(&doc, "objectId")?.to_string();
                let q = self.call(
                    Some(&session),
                    "Accessibility.queryAXTree",
                    &format!(
                        "{{\"objectId\":\"{object}\",\"role\":\"{}\",\"accessibleName\":\"{}\"}}",
                        json_esc(role),
                        json_esc(name)
                    ),
                )?;
                let Some(at) = q.find("\"backendDOMNodeId\":") else {
                    log(kmsg, &format!("missing role {role} name {name}"));
                    return None;
                };
                let id: String = q[at + 19..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                let bm = self.call(
                    Some(&session),
                    "DOM.getBoxModel",
                    &format!("{{\"backendNodeId\":{id}}}"),
                )?;
                let quad = bm.split("\"content\":[").nth(1)?.split(']').next()?;
                let v: Vec<f64> = quad.split(',').filter_map(|n| n.parse().ok()).collect();
                if v.len() < 8 {
                    return None;
                }
                Some((
                    (v[0] + v[2] + v[4] + v[6]) / 4.0,
                    (v[1] + v[3] + v[5] + v[7]) / 4.0,
                ))
            }
            _ => None,
        }
    }

    fn click(&mut self, x: f64, y: f64) -> Option<()> {
        let session = self.session.clone();
        for kind in ["mousePressed", "mouseReleased"] {
            self.call(
                Some(&session),
                "Input.dispatchMouseEvent",
                &format!("{{\"type\":\"{kind}\",\"x\":{x},\"y\":{y},\"button\":\"left\",\"clickCount\":1}}"),
            )?;
        }
        Some(())
    }

    fn advance_wait(&mut self, kmsg: &mut File, dur: Duration) -> Option<()> {
        let until = Instant::now() + dur;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Some(());
            }
            let Ok(line) = self.console.recv_timeout(left) else {
                continue;
            };
            self.console_line(kmsg, &line)?;
        }
    }

    fn action(&mut self, kmsg: &mut File, line: &str) -> bool {
        self.try_action(kmsg, line).is_some()
    }

    fn try_action(&mut self, kmsg: &mut File, line: &str) -> Option<()> {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        let session = self.session.clone();
        match verb {
            "navigate" => {
                self.call(
                    Some(&session),
                    "Page.navigate",
                    &format!("{{\"url\":\"{}\"}}", json_esc(rest)),
                )?;
                self.wait_event("Page.loadEventFired")
            }
            "advance" => self.advance_wait(kmsg, Duration::from_millis(rest.parse().ok()?)),
            "warp" => {
                let ms: u64 = rest.parse().ok()?;
                set_warp(ms);
                let ok = self.advance_wait(kmsg, Duration::from_millis(ms));
                set_warp(0);
                ok
            }
            "activate" => {
                let (times, rest) = rest.split_once(' ')?;
                let (kind, target) = rest.split_once(' ')?;
                let (x, y) = self.locate(kmsg, kind, target)?;
                for _ in 0..times.parse::<u32>().ok()? {
                    self.click(x, y)?;
                }
                Some(())
            }
            "type" => {
                let (kind, rest) = rest.split_once(' ')?;
                let (target, text) = if kind == "verify" {
                    rest.split_once(' ')?
                } else {
                    let (role, more) = rest.split_once(' ')?;
                    let (name, text) = more.split_once('\t')?;
                    return self.type_into(kmsg, "role", &format!("{role} {name}"), text);
                };
                self.type_into(kmsg, kind, target, text)
            }
            "cookie" => {
                let mut p = rest.splitn(3, ' ');
                let (name, value, url) = (p.next()?, p.next()?, p.next()?);
                let params = format!(
                    "{{\"name\":\"{}\",\"value\":\"{}\",\"url\":\"{}\",\"secure\":{},\"path\":\"/\"}}",
                    json_esc(name),
                    json_esc(value),
                    json_esc(url),
                    name.starts_with("__Secure-")
                );
                let r = self.call(Some(&session), "Network.setCookie", &params)?;
                r.contains("\"success\":true").then_some(())
            }
            "eval" => self.eval(&format!("String({rest})")).map(|_| ()),
            "tap" => {
                let (times, target) = rest.split_once(' ')?;
                let times = times.parse::<u32>().ok()?;
                match self.point(kmsg, target)? {
                    Some((x, y)) => {
                        for _ in 0..times {
                            self.click(x, y)?;
                        }
                    }
                    None => {
                        for _ in 1..times {
                            self.point(kmsg, target)?;
                        }
                    }
                }
                Some(())
            }
            "fill" => {
                let (target, text) = rest.split_once('\t').unwrap_or((rest, ""));
                if text.contains('\n') {
                    return None;
                }
                if target.contains("\"popup\"") {
                    let v = self.eval_str(
                        &format!("__glimpse.setValue({target}, \"{}\")", json_esc(text)),
                        false,
                    )?;
                    return (v == "ok").then_some(());
                }
                let (x, y) = self.point(kmsg, target)??;
                self.click(x, y)?;
                self.key_command("selectAll")?;
                if text.is_empty() {
                    self.key_command("deleteBackward")
                } else {
                    self.call(
                        Some(&session),
                        "Input.insertText",
                        &format!("{{\"text\":\"{}\"}}", json_esc(text)),
                    )
                    .map(|_| ())
                }
            }
            "upload" => {
                let (target, file) = rest.split_once('\t')?;
                let v = self.eval_str(&format!("__glimpse.upload({target}, {file})"), false)?;
                if v != "ok" {
                    log(kmsg, &format!("error {v}"));
                }
                (v == "ok").then_some(())
            }
            "check" => self.check(kmsg, rest, None),
            "checkhttp" => {
                let mut parts = rest.splitn(3, '\t');
                let (url, header, check) = (parts.next()?, parts.next()?, parts.next()?);
                self.check(kmsg, check, Some((url, header)))
            }
            "expect" => {
                let (ms, check) = rest.split_once(' ')?;
                self.expect(kmsg, ms.parse().ok()?, check, None)
            }
            "expecthttp" => {
                let (ms, rest) = rest.split_once(' ')?;
                let mut parts = rest.splitn(3, '\t');
                let (url, header, check) = (parts.next()?, parts.next()?, parts.next()?);
                self.expect(kmsg, ms.parse().ok()?, check, Some((url, header)))
            }
            "settle" => self.settle(kmsg),
            "offsite" => {
                while let Ok(m) = self.cdp_in.try_recv() {
                    self.on_event(&m);
                }
                for url in &self.offsite {
                    log(kmsg, &format!("error request left the machine: {url}"));
                }
                self.offsite.is_empty().then_some(())
            }
            "mark" => self
                .eval_str("String(window.__glimpseMark = true)", false)
                .map(|_| ()),
            "popup" => {
                (self.eval_str(&format!("__glimpse.popup(\"{}\")", json_esc(rest)), true)? == "ok")
                    .then_some(())
            }
            "closepopup" => self.eval_str("__glimpse.closePopup()", false).map(|_| ()),
            "media" => {
                let features: Vec<String> = rest
                    .split_whitespace()
                    .filter_map(|kv| kv.split_once('='))
                    .map(|(k, v)| {
                        format!(
                            "{{\"name\":\"{}\",\"value\":\"{}\"}}",
                            json_esc(k),
                            json_esc(v)
                        )
                    })
                    .collect();
                let params = format!("{{\"features\":[{}]}}", features.join(","));
                self.call(Some(&session), "Emulation.setEmulatedMedia", &params)
                    .map(|_| ())
            }
            "viewport" => {
                let (w, h) = rest.split_once(' ')?;
                let params = format!(
                    "{{\"width\":{},\"height\":{},\"deviceScaleFactor\":1,\"mobile\":false}}",
                    w.parse::<u32>().ok()?,
                    h.parse::<u32>().ok()?
                );
                self.call(
                    Some(&session),
                    "Emulation.setDeviceMetricsOverride",
                    &params,
                )
                .map(|_| ())
            }
            "netwatch" => {
                let session = self.session.clone();
                self.call(Some(&session), "Network.enable", "{}")?;
                self.inflight.clear();
                Some(())
            }
            "idle" => {
                let (quiet, rest) = rest.split_once(' ')?;
                let (ms, expr) = rest.split_once(' ')?;
                let quiet = Duration::from_millis(quiet.parse().ok()?);
                let until = Instant::now() + Duration::from_millis(ms.parse().ok()?);
                loop {
                    while let Ok(m) = self.cdp_in.try_recv() {
                        self.on_event(&m);
                    }
                    let ok = self.eval(&format!("String(Boolean({expr}))"))? == "true";
                    if ok && self.inflight.is_empty() && self.net_active.elapsed() >= quiet {
                        return Some(());
                    }
                    if Instant::now() >= until {
                        log(
                            kmsg,
                            &format!(
                                "error idle timed out: {} in flight, {expr}",
                                self.inflight.len()
                            ),
                        );
                        return None;
                    }
                    if let Ok(line) = self.console.recv_timeout(Duration::from_millis(20)) {
                        self.console_line(kmsg, &line)?;
                    }
                }
            }
            "until" => {
                let (ms, expr) = rest.split_once(' ')?;
                let until = Instant::now() + Duration::from_millis(ms.parse().ok()?);
                loop {
                    if self.eval(&format!("String(Boolean({expr}))"))? == "true" {
                        return Some(());
                    }
                    if Instant::now() >= until {
                        log(kmsg, &format!("error until timed out: {expr}"));
                        return None;
                    }
                    if let Ok(line) = self.console.recv_timeout(Duration::from_millis(20)) {
                        self.console_line(kmsg, &line)?;
                    }
                }
            }
            "save" | "savefull" => {
                let params = if verb == "savefull" {
                    let size = self.eval("JSON.stringify([document.documentElement.scrollWidth, document.documentElement.scrollHeight])")?;
                    let (w, h) = size
                        .trim_matches(|c| c == '[' || c == ']')
                        .split_once(',')?;
                    format!(
                        "{{\"format\":\"png\",\"captureBeyondViewport\":true,\"clip\":{{\"x\":0,\"y\":0,\"width\":{w},\"height\":{h},\"scale\":1}}}}"
                    )
                } else {
                    "{\"format\":\"png\"}".to_string()
                };
                let png = self.call(Some(&session), "Page.captureScreenshot", &params)?;
                let data = field(&png, "data")?;
                log(
                    kmsg,
                    &format!("obs frame:{rest} {:016x}", fnv1a(data.as_bytes())),
                );
                send_blob(&base64(data)?);
                Some(())
            }
            "shot" => {
                let png = self.call(
                    Some(&session),
                    "Page.captureScreenshot",
                    "{\"format\":\"png\"}",
                )?;
                let data = field(&png, "data")?;
                log(
                    kmsg,
                    &format!("obs frame:{rest} {:016x}", fnv1a(data.as_bytes())),
                );
                Some(())
            }
            "call" => {
                let (f, arg) = rest.split_once(' ').unwrap_or((rest, ""));
                let f: String = f
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                self.eval(&format!("String(window['{f}']('{}'))", js_esc(arg)))?;
                Some(())
            }
            "observe" => {
                let (what, target) = rest.split_once(' ').unwrap_or((rest, ""));
                let value = match what {
                    "text" => self.eval("(() => { let h = 2166136261; for (const c of document.body.innerText) { h = Math.imul(h ^ c.charCodeAt(0), 16777619) >>> 0; } return h.toString(16); })()")?,
                    "dom" => self.eval("(() => { let h = 2166136261; for (const c of document.body.innerHTML) { h = Math.imul(h ^ c.charCodeAt(0), 16777619) >>> 0; } return h.toString(16); })()")?,
                    "textof" => {
                        let id: String = target.chars().filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c)).collect();
                        self.eval(&format!("(() => {{ const e = document.querySelector('[data-verify=\"{id}\"]'); return e ? e.innerText : '<missing>'; }})()"))?
                    }
                    _ => return None,
                };
                let key = if what == "textof" {
                    format!("textof:{target}")
                } else {
                    what.to_string()
                };
                log(kmsg, &format!("obs {key} {value}"));
                Some(())
            }
            _ => None,
        }
    }

    fn type_into(&mut self, kmsg: &mut File, kind: &str, target: &str, text: &str) -> Option<()> {
        let (x, y) = self.locate(kmsg, kind, target)?;
        self.click(x, y)?;
        let session = self.session.clone();
        self.call(
            Some(&session),
            "Input.insertText",
            &format!("{{\"text\":\"{}\"}}", json_esc(text)),
        )?;
        Some(())
    }

    fn run(&mut self, kmsg: &mut File, mutant: &str) -> Option<()> {
        let session = self.session.clone();
        let expr = format!("{{\"expression\":\"start('{mutant}')\"}}");
        self.call(Some(&session), "Runtime.evaluate", &expr)?;
        self.wait_console(kmsg, "DONE")
    }

    #[cold]
    #[inline(never)]
    fn reset_cdp_client(&mut self, sessions: &mut Vec<String>) {
        let _ = self.call_with_timeout(
            None,
            "Target.setAutoAttach",
            "{\"autoAttach\":false,\"waitForDebuggerOnStart\":false,\"flatten\":true}",
            Duration::from_secs(2),
        );
        for sid in sessions.drain(..) {
            let _ = self.call_with_timeout(
                None,
                "Target.detachFromTarget",
                &format!("{{\"sessionId\":\"{sid}\"}}"),
                Duration::from_secs(2),
            );
        }
        while self.cdp_in.try_recv().is_ok() {}
    }

    #[cold]
    #[inline(never)]
    fn bridge_cdp(&mut self, kmsg: &mut File) -> bool {
        let dev = DEV.load(std::sync::atomic::Ordering::SeqCst);
        unsafe { dev.add(10).write_volatile(CDP_READY) };
        self.next_id = self.next_id.max(1_000_000_000);
        if !self.session.is_empty() {
            let session = std::mem::take(&mut self.session);
            let _ = self.call_with_timeout(
                None,
                "Target.detachFromTarget",
                &format!("{{\"sessionId\":\"{session}\"}}"),
                Duration::from_secs(2),
            );
        }
        while self.cdp_in.try_recv().is_ok() {}
        let (http_tx, http_rx) = mpsc::channel::<Vec<u8>>();
        let mut rx_buf: Vec<u8> = Vec::new();
        let mut sessions: Vec<String> = Vec::new();
        loop {
            let mut busy = false;
            loop {
                let len = unsafe { dev.add(10).read_volatile() };
                if len == 0 {
                    break;
                }
                if len == CDP_EOF {
                    return true;
                }
                busy = true;
                let n = len as usize;
                if rx_buf.len() < n {
                    rx_buf.resize(n, 0);
                }
                for off in (0..n).step_by(4096) {
                    unsafe { rx_buf.as_mut_ptr().add(off).write_volatile(0) };
                }
                if n > 0 {
                    unsafe { rx_buf.as_mut_ptr().add(n - 1).write_volatile(0) };
                }
                unsafe { dev.add(11).write_volatile(rx_buf.as_ptr() as u64) };
                if n == 0 {
                    continue;
                }
                match rx_buf[0] {
                    FRAME_CDP => {
                        if self.cdp_out.write_all(&rx_buf[1..n]).is_err()
                            || self.cdp_out.write_all(&[0]).is_err()
                            || self.cdp_out.flush().is_err()
                        {
                            log(kmsg, "error cdp write failed");
                            return false;
                        }
                    }
                    FRAME_HTTP_REQ if n >= 11 => {
                        let req_id = u64::from_le_bytes(rx_buf[1..9].try_into().unwrap());
                        let port = u16::from_le_bytes(rx_buf[9..11].try_into().unwrap());
                        let req = rx_buf[11..n].to_vec();
                        let tx = http_tx.clone();
                        std::thread::spawn(move || {
                            let resp = proxy_local_http(port, &req);
                            let mut frame = Vec::with_capacity(9 + resp.len());
                            frame.push(FRAME_HTTP_RESP);
                            frame.extend_from_slice(&req_id.to_le_bytes());
                            frame.extend_from_slice(&resp);
                            let _ = tx.send(frame);
                        });
                    }
                    FRAME_RESET => {
                        self.reset_cdp_client(&mut sessions);
                        send_host_frame(dev, &[FRAME_RESET]);
                    }
                    _ => {}
                }
            }
            while let Ok(frame) = http_rx.try_recv() {
                busy = true;
                send_host_frame(dev, &frame);
            }
            while let Ok(msg) = self.cdp_in.try_recv() {
                busy = true;
                track_cdp_sessions(&mut sessions, &msg);
                send_cdp_to_host(dev, &msg);
            }
            if !busy {
                match self.cdp_in.recv_timeout(CDP_WAIT) {
                    Ok(msg) => {
                        track_cdp_sessions(&mut sessions, &msg);
                        send_cdp_to_host(dev, &msg);
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        log(kmsg, "error cdp pipe closed");
                        return false;
                    }
                }
            }
        }
    }
}

#[cold]
#[inline(never)]
fn track_cdp_sessions(sessions: &mut Vec<String>, msg: &str) {
    if msg.contains("\"method\":\"Target.attachedToTarget\"")
        || (msg.contains("\"result\":{") && msg.contains("\"sessionId\":\""))
    {
        if let Some(sid) = field(msg, "sessionId")
            && !sessions.iter().any(|s| s == sid)
        {
            sessions.push(sid.to_string());
        }
    } else if msg.contains("\"method\":\"Target.detachedFromTarget\"")
        && let Some(sid) = field(msg, "sessionId")
    {
        sessions.retain(|s| s != sid);
    }
}

#[cold]
#[inline(never)]
fn send_host_frame(dev: *mut u64, frame: &[u8]) {
    unsafe {
        dev.add(12).write_volatile(frame.len() as u64);
        dev.add(13).write_volatile(frame.as_ptr() as u64);
    }
}

#[cold]
#[inline(never)]
fn send_cdp_to_host(dev: *mut u64, msg: &str) {
    let mut frame = Vec::with_capacity(1 + msg.len());
    frame.push(FRAME_CDP);
    frame.extend_from_slice(msg.as_bytes());
    send_host_frame(dev, &frame);
}

#[cold]
#[inline(never)]
fn proxy_local_http(port: u16, req: &[u8]) -> Vec<u8> {
    let fallback =
        b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
    let Ok(mut s) = std::net::TcpStream::connect(("127.0.0.1", port)) else {
        return fallback;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    if s.write_all(req).is_err() {
        return fallback;
    }
    let mut resp = Vec::new();
    if s.read_to_end(&mut resp).is_err() || resp.is_empty() {
        return fallback;
    }
    resp
}

const SETTLE_WINDOW: Duration = Duration::from_millis(400);

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

fn read_arg(cmd: *mut u64) -> String {
    let mut bytes = Vec::new();
    loop {
        let word = unsafe { cmd.add(2).read_volatile() }.to_le_bytes();
        for b in word {
            if b == 0 {
                return String::from_utf8_lossy(&bytes).into_owned();
            }
            bytes.push(b);
        }
    }
}

fn json_esc(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

fn js_esc(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\'' => out.push_str("\\'"),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

fn timed(f: impl FnOnce() -> bool) -> u64 {
    let t0 = Instant::now();
    if f() {
        t0.elapsed().as_nanos() as u64
    } else {
        FAILED
    }
}

fn main() {
    mount_fs("proc", "/proc");
    mount_fs("sysfs", "/sys");
    mount_fs("devtmpfs", "/dev");
    mount_fs("tmpfs", "/dev/shm");
    mount_fs("tmpfs", "/tmp");
    let mut kmsg = OpenOptions::new().write(true).open("/dev/kmsg").unwrap();
    let mem = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_SYNC)
        .open("/dev/mem")
        .expect("open /dev/mem");
    let dev = unsafe {
        mmap(
            std::ptr::null_mut(),
            0x1000,
            PROT_RW,
            MAP_SHARED,
            mem.as_raw_fd(),
            GLIMPSE_DEV,
        )
    };
    assert!(dev as isize != -1, "mmap glimpse device");
    let cmd = dev as *mut u64;
    DEV.store(cmd, std::sync::atomic::Ordering::SeqCst);
    let result = unsafe { cmd.add(1) };
    std::thread::sleep(Duration::from_millis(SETTLE_MS));
    let mut browser: Option<Browser> = None;
    loop {
        let c = unsafe { cmd.read_volatile() };
        if c == DONE {
            break;
        }
        let r = match c {
            BROWSER => timed(|| {
                Browser::launch(&mut kmsg, "file:///journey.html#wait").is_some_and(|mut b| {
                    let ok = b.run(&mut kmsg, "").is_some();
                    let _ = b.child.kill();
                    let _ = b.child.wait();
                    ok
                })
            }),
            LAUNCH => {
                let url = read_arg(cmd);
                let url = if url.is_empty() {
                    "file:///journey.html#wait".to_string()
                } else {
                    url
                };
                timed(|| {
                    browser = Browser::launch(&mut kmsg, &url);
                    std::thread::sleep(Duration::from_millis(BROWSER_SETTLE_MS));
                    browser.is_some()
                })
            }
            WORLD => {
                let path = read_arg(cmd);
                timed(|| world(&mut kmsg, &path))
            }
            PUT => {
                let arg = read_arg(cmd);
                timed(|| put(&mut kmsg, &arg))
            }
            TREEHASH => {
                let dir = read_arg(cmd);
                timed(|| {
                    let t0 = Instant::now();
                    let h = tree::tree_hash(std::path::Path::new(&dir));
                    log(
                        &mut kmsg,
                        &format!("treehash {dir} {h:016x} in {} ms", t0.elapsed().as_millis()),
                    );
                    true
                })
            }
            ACTION => {
                let line = read_arg(cmd);
                timed(|| {
                    browser.as_mut().is_some_and(|b| {
                        let ok = b.action(&mut kmsg, &line);
                        if !ok {
                            log(&mut kmsg, &format!("error action failed: {line}"));
                        }
                        b.drain_console(&mut kmsg);
                        ok
                    })
                })
            }
            RUN => {
                let mutant: String = read_arg(cmd)
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !mutant.is_empty() {
                    log(&mut kmsg, &format!("mutant {mutant}"));
                }
                timed(|| {
                    browser
                        .as_mut()
                        .is_some_and(|b| b.run(&mut kmsg, &mutant).is_some())
                })
            }
            CDP => {
                let _ = read_arg(cmd);
                timed(|| browser.as_mut().is_some_and(|b| b.bridge_cdp(&mut kmsg)))
            }
            ms => timed(|| {
                std::thread::sleep(Duration::from_millis(ms));
                true
            }),
        };
        unsafe { result.write_volatile(r) };
    }
    unsafe {
        sync();
        reboot(RB_POWER_OFF);
    }
}

fn loopback_up() -> bool {
    let fd = unsafe { socket(2, 2, 0) };
    if fd < 0 {
        return false;
    }
    let mut ifr = [0u8; 40];
    ifr[..2].copy_from_slice(b"lo");
    if unsafe { ioctl(fd, 0x8913, ifr.as_mut_ptr()) } < 0 {
        return false;
    }
    let flags = i16::from_ne_bytes([ifr[16], ifr[17]]) | 0x1 | 0x40;
    ifr[16..18].copy_from_slice(&flags.to_ne_bytes());
    unsafe { ioctl(fd, 0x8914, ifr.as_mut_ptr()) >= 0 }
}

fn wait_port(port: u16, timeout: Duration) -> bool {
    let until = Instant::now() + timeout;
    while Instant::now() < until {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn wait_http(url: &str, timeout: Duration) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let (host, path) = rest
        .split_once('/')
        .map(|(h, p)| (h, format!("/{p}")))
        .unwrap_or((rest, "/".into()));
    let Ok(addrs) = std::net::ToSocketAddrs::to_socket_addrs(&host) else {
        return false;
    };
    let addrs: Vec<std::net::SocketAddr> = addrs.collect();
    if addrs.is_empty() {
        return false;
    }
    let until = Instant::now() + timeout;
    while Instant::now() < until {
        for &addr in &addrs {
            let Some(left) = until
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
            else {
                return false;
            };
            if let Ok(mut s) = std::net::TcpStream::connect_timeout(&addr, left) {
                let Some(left) = until
                    .checked_duration_since(Instant::now())
                    .filter(|d| !d.is_zero())
                else {
                    return false;
                };
                if s.set_write_timeout(Some(left)).is_ok()
                    && s.set_read_timeout(Some(left)).is_ok()
                    && s.write_all(
                        format!("GET {path} HTTP/1.0\r\nHost: {host}\r\n\r\n").as_bytes(),
                    )
                    .is_ok()
                {
                    let mut head = [0u8; 12];
                    if s.read_exact(&mut head).is_ok() && matches!(head[9], b'2' | b'3') {
                        return true;
                    }
                }
            }
        }
        let Some(left) = until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        else {
            return false;
        };
        std::thread::sleep(Duration::from_millis(50).min(left));
    }
    false
}

fn world(kmsg: &mut File, path: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        log(kmsg, &format!("error world file {path} missing"));
        return false;
    };
    let mut env: Vec<(String, String)> = Vec::new();
    let mut uid = 0u32;
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        let ok = match verb {
            "clock" => rest
                .parse::<i64>()
                .is_ok_and(|secs| unsafe { clock_settime(0, &[secs, 0]) } == 0),
            "loopback" => loopback_up(),
            "env" => rest
                .split_once('=')
                .map(|(k, v)| env.push((k.into(), v.into())))
                .is_some(),
            "envfile" => std::fs::read_to_string(rest).is_ok_and(|t| {
                for l in t.lines() {
                    if let Some((k, v)) = l.split_once('=') {
                        env.push((k.into(), v.into()));
                    }
                }
                true
            }),
            "user" => rest.parse().map(|u| uid = u).is_ok(),
            "exec" => {
                let mut words = rest.split_whitespace();
                let (Some(name), Some(cwd), Some(prog)) =
                    (words.next(), words.next(), words.next())
                else {
                    return false;
                };
                let mut c = Command::new(prog);
                c.args(words)
                    .current_dir(cwd)
                    .envs(env.iter().cloned())
                    .stdin(Stdio::null())
                    .uid(uid)
                    .gid(uid);
                match c.output() {
                    Ok(out) => {
                        for line in String::from_utf8_lossy(&out.stdout)
                            .lines()
                            .chain(String::from_utf8_lossy(&out.stderr).lines())
                            .take(40)
                        {
                            log(
                                kmsg,
                                &format!(
                                    "svc {name}: {}",
                                    line.chars().take(200).collect::<String>()
                                ),
                            );
                        }
                        out.status.success()
                    }
                    Err(e) => {
                        log(kmsg, &format!("error exec {name}: {e}"));
                        false
                    }
                }
            }
            "run" => {
                let mut words = rest.split_whitespace();
                let (Some(name), Some(cwd), Some(prog)) =
                    (words.next(), words.next(), words.next())
                else {
                    return false;
                };
                let mut c = Command::new(prog);
                c.args(words)
                    .current_dir(cwd)
                    .envs(env.iter().cloned())
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .uid(uid)
                    .gid(uid);
                match c.spawn() {
                    Ok(mut child) => {
                        for stream in [
                            child
                                .stdout
                                .take()
                                .map(|s| Box::new(s) as Box<dyn Read + Send>),
                            child
                                .stderr
                                .take()
                                .map(|s| Box::new(s) as Box<dyn Read + Send>),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            let mut k = kmsg.try_clone().expect("kmsg");
                            let name = name.to_string();
                            std::thread::spawn(move || {
                                for (i, line) in BufReader::new(stream)
                                    .lines()
                                    .map_while(Result::ok)
                                    .enumerate()
                                {
                                    if i < 40
                                        || line.contains("rror")
                                        || line.contains("FATAL")
                                        || line.contains("panic")
                                    {
                                        log(
                                            &mut k,
                                            &format!(
                                                "svc {name}: {}",
                                                line.chars().take(200).collect::<String>()
                                            ),
                                        );
                                    }
                                }
                            });
                        }
                        std::mem::forget(child);
                        true
                    }
                    Err(e) => {
                        log(kmsg, &format!("error run {name}: {e}"));
                        false
                    }
                }
            }
            "wait-port" => rest.parse().is_ok_and(|p| wait_port(p, TIMEOUT)),
            "wait-http" => wait_http(rest, TIMEOUT),
            _ => false,
        };
        log(
            kmsg,
            &format!(
                "world {verb} {}: {}",
                rest.chars().take(80).collect::<String>(),
                if ok { "ok" } else { "FAILED" }
            ),
        );
        if !ok {
            return false;
        }
    }
    true
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cold]
#[inline(never)]
fn set_warp(ms: u64) {
    let dev = DEV.load(std::sync::atomic::Ordering::SeqCst);
    if !dev.is_null() {
        unsafe { dev.add(DEV_WARP_WORD).write_volatile(ms) };
    }
}

fn send_blob(bytes: &[u8]) {
    let dev = DEV.load(std::sync::atomic::Ordering::SeqCst);
    unsafe {
        dev.add(4).write_volatile(bytes.len() as u64);
        for chunk in bytes.chunks(8) {
            let mut w = [0u8; 8];
            w[..chunk.len()].copy_from_slice(chunk);
            dev.add(3).write_volatile(u64::from_le_bytes(w));
        }
        dev.add(5).write_volatile(0);
    }
}

struct Inbox {
    buf: *mut u8,
    have: usize,
    pos: usize,
    remaining: u64,
    fills: usize,
}

impl Read for Inbox {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.pos == self.have {
            if self.remaining == 0 {
                return Ok(0);
            }
            let n = (INBOX as u64).min(self.remaining) as usize;
            let dev = DEV.load(std::sync::atomic::Ordering::SeqCst);
            unsafe {
                dev.add(8).write_volatile(n as u64);
                dev.add(7).write_volatile(self.buf as u64);
            }
            self.have = n;
            self.pos = 0;
            self.remaining -= n as u64;
            self.fills += 1;
        }
        let n = out.len().min(self.have - self.pos);
        unsafe { std::ptr::copy_nonoverlapping(self.buf.add(self.pos), out.as_mut_ptr(), n) };
        self.pos += n;
        Ok(n)
    }
}

fn put(kmsg: &mut File, arg: &str) -> bool {
    let t0 = Instant::now();
    let dev = DEV.load(std::sync::atomic::Ordering::SeqCst);
    let total = unsafe { dev.add(6).read_volatile() };
    let buf = unsafe { mmap(std::ptr::null_mut(), INBOX, PROT_RW, 0x02 | 0x20, -1, 0) };
    if buf as isize == -1 {
        log(kmsg, "error put: mmap inbox");
        return false;
    }
    for off in (0..INBOX).step_by(4096) {
        unsafe { buf.add(off).write_volatile(0) };
    }
    let mut inbox = Inbox {
        buf,
        have: 0,
        pos: 0,
        remaining: total,
        fills: 0,
    };
    let result = tree::apply(&mut std::io::BufReader::with_capacity(1 << 20, &mut inbox));
    unsafe { munmap(buf, INBOX) };
    match result {
        Ok(a) => {
            log(
                kmsg,
                &format!(
                    "put {} files={} links={} dirs={} deleted={} bytes={} fills={} in {} ms",
                    arg.split(' ').nth(1).unwrap_or(""),
                    a.files,
                    a.links,
                    a.dirs,
                    a.deleted,
                    a.bytes,
                    inbox.fills,
                    t0.elapsed().as_millis()
                ),
            );
            true
        }
        Err(e) => {
            log(kmsg, &format!("error put: {e}"));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_browser() -> (Browser, mpsc::Sender<String>, File) {
        let (r_fd, w_fd) = os_pipe();
        let (_console_tx, console) = mpsc::channel();
        let (cdp_tx, cdp_in) = mpsc::channel();
        let child = Command::new("true").spawn().expect("spawn true");
        let browser = Browser {
            child,
            console,
            cdp_out: unsafe { File::from_raw_fd(w_fd) },
            cdp_in,
            next_id: 1,
            session: String::new(),
            dom_ax_enabled: false,
            page_js_ready: false,
            inflight: Default::default(),
            net_active: Instant::now(),
            offsite: Vec::new(),
        };
        (browser, cdp_tx, unsafe { File::from_raw_fd(r_fd) })
    }

    #[test]
    fn browser_call_respects_overall_deadline_under_event_stream() {
        let (mut browser, tx, _sink) = test_browser();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = stop.clone();
        let handle = std::thread::spawn(move || {
            while !stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
                if tx
                    .send("{\"method\":\"Runtime.consoleAPICalled\"}".into())
                    .is_err()
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let t0 = Instant::now();
        let res = browser.call_with_timeout(None, "Page.reload", "{}", Duration::from_millis(60));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = handle.join();
        let _ = browser.child.wait();
        assert!(res.is_none());
        assert!(t0.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn browser_wait_event_respects_overall_deadline_under_event_stream() {
        let (mut browser, tx, _sink) = test_browser();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = stop.clone();
        let handle = std::thread::spawn(move || {
            while !stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
                if tx
                    .send("{\"method\":\"Network.loadingFinished\"}".into())
                    .is_err()
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let t0 = Instant::now();
        let res = browser.wait_event_with_timeout("Page.loadEventFired", Duration::from_millis(60));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = handle.join();
        let _ = browser.child.wait();
        assert!(res.is_none());
        assert!(t0.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn wait_http_times_out_on_stalled_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let handle = std::thread::spawn(move || {
            if let Ok((_stream, _)) = listener.accept() {
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        let t0 = Instant::now();
        let ok = wait_http(&format!("http://{addr}/health"), Duration::from_millis(80));
        assert!(!ok);
        assert!(t0.elapsed() < Duration::from_millis(400));
        let _ = handle.join();
    }

    #[test]
    fn drain_cdp_messages_handles_multiple_and_partial_chunks() {
        let mut buf = b"first\0second\0part".to_vec();
        let mut got = Vec::new();
        assert!(drain_cdp_messages(&mut buf, |m| {
            got.push(m);
            true
        }));
        assert_eq!(got, vec!["first", "second"]);
        assert_eq!(buf, b"part");

        buf.extend_from_slice(b"ial\0\0tail");
        assert!(drain_cdp_messages(&mut buf, |m| {
            got.push(m);
            true
        }));
        assert_eq!(got, vec!["first", "second", "partial", ""]);
        assert_eq!(buf, b"tail");
    }

    #[test]
    fn drain_cdp_messages_stops_when_receiver_closes() {
        let mut buf = b"one\0two\0".to_vec();
        let mut count = 0;
        assert!(!drain_cdp_messages(&mut buf, |_| {
            count += 1;
            false
        }));
        assert_eq!(count, 1);
    }

    #[test]
    fn missing_glimpse_matches_only_glimpse_reference_error() {
        let missing = r#"{"id":1,"result":{"result":{"type":"object","subtype":"error","className":"ReferenceError","description":"ReferenceError: __glimpse is not defined"},"exceptionDetails":{"exceptionId":1,"text":"Uncaught"}}}"#;
        let ok =
            r#"{"id":1,"result":{"result":{"type":"string","value":"ReferenceError: __glimpse"}}}"#;
        let other = r#"{"id":1,"result":{"result":{"type":"object","subtype":"error","className":"TypeError","description":"TypeError: x is undefined"},"exceptionDetails":{"exceptionId":1,"text":"Uncaught"}}}"#;
        assert!(is_missing_glimpse(missing));
        assert!(!is_missing_glimpse(ok));
        assert!(!is_missing_glimpse(other));
    }

    #[test]
    fn page_js_esc_caches_valid_escaped_source() {
        let a = page_js_esc();
        let b = page_js_esc();
        assert!(std::ptr::eq(a, b));
        assert!(a.contains("window.__glimpse"));
        assert!(!a.contains('\n'));
    }

    #[test]
    fn track_cdp_sessions_tracks_attach_and_detach() {
        let mut sessions = Vec::new();
        track_cdp_sessions(
            &mut sessions,
            r#"{"method":"Target.attachedToTarget","params":{"sessionId":"s1","targetInfo":{}}}"#,
        );
        track_cdp_sessions(&mut sessions, r#"{"id":2,"result":{"sessionId":"s2"}}"#);
        track_cdp_sessions(&mut sessions, r#"{"id":3,"result":{"sessionId":"s1"}}"#);
        assert_eq!(sessions, vec!["s1", "s2"]);
        track_cdp_sessions(
            &mut sessions,
            r#"{"method":"Target.detachedFromTarget","params":{"sessionId":"s1"}}"#,
        );
        assert_eq!(sessions, vec!["s2"]);
    }
}
