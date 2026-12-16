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
    fn mount(
        src: *const std::ffi::c_char,
        target: *const std::ffi::c_char,
        fstype: *const std::ffi::c_char,
        flags: u64,
        data: *const u8,
    ) -> i32;
    fn pipe(fds: *mut i32) -> i32;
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
const SETTLE_MS: u64 = 2000;
const BROWSER_SETTLE_MS: u64 = 2000;
const TIMEOUT: Duration = Duration::from_secs(120);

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

fn field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let at = json.find(&format!("\"{key}\":\""))? + key.len() + 4;
    Some(&json[at..at + json[at..].find('"')?])
}

struct Browser {
    child: Child,
    console: mpsc::Receiver<String>,
    cdp_out: File,
    cdp_in: mpsc::Receiver<String>,
    next_id: u64,
    session: String,
}

impl Browser {
    fn launch(kmsg: &mut File, url: &str) -> Option<Browser> {
        let (to_browser_r, to_browser_w) = os_pipe();
        let (from_browser_r, from_browser_w) = os_pipe();
        let mut cmd = Command::new("/usr/lib/chromium/chromium-headless-shell");
        cmd.args([
            "--no-sandbox",
            "--disable-gpu",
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
                while let Some(end) = buf.iter().position(|&b| b == 0) {
                    let msg = String::from_utf8_lossy(&buf[..end]).into_owned();
                    buf.drain(..=end);
                    if tx.send(msg).is_err() {
                        return;
                    }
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
        };
        b.wait_console(kmsg, "ready")?;
        let targets = b.call(None, "Target.getTargets", "{}")?;
        let page = targets.split("\"type\":\"page\"").next()?;
        let target = page.rsplit("\"targetId\":\"").next()?.split('"').next()?.to_string();
        let attached = b.call(None, "Target.attachToTarget", &format!("{{\"targetId\":\"{target}\",\"flatten\":true}}"))?;
        b.session = field(&attached, "sessionId")?.to_string();
        Some(b)
    }

    fn call(&mut self, session: Option<&str>, method: &str, params: &str) -> Option<String> {
        let id = self.next_id;
        self.next_id += 1;
        let session = session.map(|s| format!(",\"sessionId\":\"{s}\"")).unwrap_or_default();
        let msg = format!("{{\"id\":{id}{session},\"method\":\"{method}\",\"params\":{params}}}\0");
        self.cdp_out.write_all(msg.as_bytes()).ok()?;
        let want = format!("\"id\":{id},");
        loop {
            let m = self.cdp_in.recv_timeout(TIMEOUT).ok()?;
            if m.starts_with(&format!("{{{want}")) || m.contains(&want) && !m.contains("\"method\"") {
                return Some(m);
            }
        }
    }

    fn wait_console(&mut self, kmsg: &mut File, prefix: &str) -> Option<()> {
        let t0 = Instant::now();
        let mut other = 0;
        loop {
            let line = self.console.recv_timeout(TIMEOUT.saturating_sub(t0.elapsed())).ok()?;
            if let Some(rest) = line.split("GLIMPSE ").nth(1) {
                let msg = rest.split('"').next().unwrap_or(rest);
                log(kmsg, &format!("browser {msg}"));
                if msg.starts_with(prefix) {
                    return Some(());
                }
                if let Some(name) = msg.strip_prefix("SHOT ") {
                    let session = self.session.clone();
                    let png = self.call(Some(&session), "Page.captureScreenshot", "{\"format\":\"png\"}")?;
                    let data = field(&png, "data")?;
                    log(kmsg, &format!("shot {name} {:016x}", fnv1a(data.as_bytes())));
                    self.call(Some(&session), "Runtime.evaluate", "{\"expression\":\"resume()\"}")?;
                }
            } else if other < 40 && !line.contains("dbus") {
                other += 1;
                log(kmsg, &format!("chromium: {line}"));
            }
        }
    }

    fn run(&mut self, kmsg: &mut File, mutant: &str) -> Option<()> {
        let session = self.session.clone();
        let expr = format!("{{\"expression\":\"start('{mutant}')\"}}");
        self.call(Some(&session), "Runtime.evaluate", &expr)?;
        self.wait_console(kmsg, "DONE")
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn read_arg(cmd: *mut u64) -> String {
    let mut bytes = Vec::new();
    loop {
        let word = unsafe { cmd.add(2).read_volatile() }.to_le_bytes();
        for b in word {
            if b == 0 {
                return String::from_utf8_lossy(&bytes).into_owned();
            }
            if b.is_ascii_alphanumeric() || b == b'_' {
                bytes.push(b);
            }
        }
    }
}

fn timed(f: impl FnOnce() -> bool) -> u64 {
    let t0 = Instant::now();
    if f() { t0.elapsed().as_nanos() as u64 } else { FAILED }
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
    let dev = unsafe { mmap(std::ptr::null_mut(), 0x1000, PROT_RW, MAP_SHARED, mem.as_raw_fd(), GLIMPSE_DEV) };
    assert!(dev as isize != -1, "mmap glimpse device");
    let cmd = dev as *mut u64;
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
                let ok = Browser::launch(&mut kmsg, "file:///journey.html").is_some_and(|mut b| {
                    let ok = b.run(&mut kmsg, "").is_some();
                    let _ = b.child.kill();
                    let _ = b.child.wait();
                    ok
                });
                ok
            }),
            LAUNCH => timed(|| {
                browser = Browser::launch(&mut kmsg, "file:///journey.html#wait");
                std::thread::sleep(Duration::from_millis(BROWSER_SETTLE_MS));
                browser.is_some()
            }),
            RUN => {
                let mutant = read_arg(cmd);
                if !mutant.is_empty() {
                    log(&mut kmsg, &format!("mutant {mutant}"));
                }
                timed(|| browser.as_mut().is_some_and(|b| b.run(&mut kmsg, &mutant).is_some()))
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
