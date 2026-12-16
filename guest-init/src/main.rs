use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn sync();
    fn reboot(cmd: i32) -> i32;
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
}

const RB_POWER_OFF: i32 = 0x4321fedc_u32 as i32;
const GLIMPSE_DEV: i64 = 0x0a00_0000;
const PROT_RW: i32 = 0x1 | 0x2;
const MAP_SHARED: i32 = 0x01;
const O_SYNC: i32 = 0o4010000;
const DONE: u64 = u64::MAX;
const SETTLE_MS: u64 = 2000;

fn main() {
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
        let ms = unsafe { cmd.read_volatile() };
        if ms == DONE {
            break;
        }
        let t0 = Instant::now();
        std::thread::sleep(Duration::from_millis(ms));
        let saw = t0.elapsed().as_nanos() as u64;
        unsafe { result.write_volatile(saw) };
    }
    unsafe {
        sync();
        reboot(RB_POWER_OFF);
    }
}
