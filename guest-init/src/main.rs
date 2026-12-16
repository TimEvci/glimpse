use std::fs::{File, OpenOptions};
use std::io::Write;
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn sync();
    fn reboot(cmd: i32) -> i32;
}

const RB_POWER_OFF: i32 = 0x4321fedc_u32 as i32;

fn log(kmsg: &mut File, line: String) {
    let _ = kmsg.write_all(line.as_bytes());
}

fn main() {
    let mut kmsg = OpenOptions::new().write(true).open("/dev/kmsg").unwrap();
    let sleeps: Vec<u64> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    log(&mut kmsg, "glimpse-init: ready\n".into());
    let start = Instant::now();
    for ms in sleeps {
        let t0 = Instant::now();
        std::thread::sleep(Duration::from_millis(ms));
        let seen = t0.elapsed().as_secs_f64() * 1e3;
        log(&mut kmsg, format!("glimpse-init: sleep {ms} ms, guest saw {seen:.3} ms\n"));
    }
    let total = start.elapsed().as_secs_f64();
    log(&mut kmsg, format!("glimpse-init: done, guest time in sleeps {total:.3} s\n"));
    unsafe {
        sync();
        reboot(RB_POWER_OFF);
    }
}
