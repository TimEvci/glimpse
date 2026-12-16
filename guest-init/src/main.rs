use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn sync();
    fn reboot(cmd: i32) -> i32;
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn mount(src: *const std::ffi::c_char, target: *const std::ffi::c_char, fstype: *const std::ffi::c_char, flags: u64, data: *const u8) -> i32;
}

const RB_POWER_OFF: i32 = 0x4321fedc_u32 as i32;
const GLIMPSE_DEV: i64 = 0x0a00_0000;
const PROT_RW: i32 = 0x1 | 0x2;
const MAP_SHARED: i32 = 0x01;
const O_SYNC: i32 = 0o4010000;
const DONE: u64 = u64::MAX;
const BROWSER: u64 = 1 << 62;
const FAILED: u64 = u64::MAX - 1;
const SETTLE_MS: u64 = 2000;
const BROWSER_TIMEOUT: Duration = Duration::from_secs(120);

fn mount_fs(fstype: &str, target: &str) {
    let _ = std::fs::create_dir_all(target);
    let c = |s: &str| CString::new(s).unwrap();
    let (s, t, f) = (c(fstype), c(target), c(fstype));
    unsafe { mount(s.as_ptr(), t.as_ptr(), f.as_ptr(), 0, std::ptr::null()) };
}

fn log(kmsg: &mut File, line: &str) {
    let _ = kmsg.write_all(format!("glimpse-init: {line}\n").as_bytes());
}

fn browser(kmsg: &mut File) -> u64 {
    let t0 = Instant::now();
    let mut child = match Command::new("/usr/lib/chromium/chromium-headless-shell")
        .args([
            "--no-sandbox",
            "--disable-gpu",
            "--enable-logging=stderr",
            "--v=0",
            "--user-data-dir=/tmp/chrome",
            "--no-first-run",
            "--window-size=800,600",
            "file:///journey.html",
        ])
        .env("HOME", "/tmp")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            log(kmsg, &format!("spawn failed: {e}"));
            return FAILED;
        }
    };
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut result = FAILED;
    let mut other = 0;
    loop {
        let left = BROWSER_TIMEOUT.saturating_sub(t0.elapsed());
        match rx.recv_timeout(left) {
            Ok(line) => {
                if let Some(rest) = line.split("GLIMPSE ").nth(1) {
                    let msg = rest.split('"').next().unwrap_or(rest);
                    log(kmsg, &format!("browser {msg}"));
                    if msg.starts_with("DONE") {
                        result = t0.elapsed().as_nanos() as u64;
                        break;
                    }
                } else if other < 40 && !line.contains("dbus") {
                    other += 1;
                    log(kmsg, &format!("chromium: {line}"));
                }
            }
            Err(_) => {
                log(kmsg, "browser journey did not finish");
                break;
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    result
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
    loop {
        let c = unsafe { cmd.read_volatile() };
        if c == DONE {
            break;
        }
        let r = if c == BROWSER {
            browser(&mut kmsg)
        } else {
            let t0 = Instant::now();
            std::thread::sleep(Duration::from_millis(c));
            t0.elapsed().as_nanos() as u64
        };
        unsafe { result.write_volatile(r) };
    }
    unsafe {
        sync();
        reboot(RB_POWER_OFF);
    }
}
