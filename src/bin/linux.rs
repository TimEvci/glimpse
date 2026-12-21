use std::alloc::{Layout, alloc_zeroed};
use std::collections::VecDeque;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

#[path = "../case.rs"]
mod case;
#[path = "../cdp.rs"]
mod cdp;
#[path = "../gic.rs"]
mod gic;
#[path = "../json.rs"]
mod json;
#[path = "../sha256.rs"]
mod sha256;
#[path = "../sysregs.rs"]
mod sysregs;
#[path = "../tree.rs"]
mod tree;
#[path = "../trie.rs"]
mod trie;

#[path = "../backend.rs"]
mod backend;
#[cfg(target_os = "macos")]
#[path = "../hvf.rs"]
mod hvf;

use backend::{
    Backend, Exit, REG_CPSR, REG_PC, REG_X0, SYS_REG_CNTV_CTL_EL0, SYS_REG_CNTV_CVAL_EL0,
    SysRegAccess,
};

#[cfg(target_os = "macos")]
type Platform = hvf::Hvf;

mod os {
    use std::ffi::c_void;
    unsafe extern "C" {
        pub fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: i32,
            flags: i32,
            fd: i32,
            off: i64,
        ) -> *mut c_void;
        pub fn munmap(addr: *mut c_void, len: usize) -> i32;
        pub fn mincore(addr: *const c_void, len: usize, vec: *mut u8) -> i32;
        pub fn clonefile(
            src: *const std::ffi::c_char,
            dst: *const std::ffi::c_char,
            flags: u32,
        ) -> i32;
        pub fn getpagesize() -> i32;
        pub fn statvfs(path: *const std::ffi::c_char, buf: *mut StatVfs) -> i32;
        pub fn fork() -> i32;
        pub fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
        pub fn pipe(fds: *mut i32) -> i32;
        pub fn read(fd: i32, buf: *mut c_void, n: usize) -> isize;
        pub fn write(fd: i32, buf: *const c_void, n: usize) -> isize;
        pub fn close(fd: i32) -> i32;
        pub fn _exit(code: i32) -> !;
        #[cfg(test)]
        pub fn kill(pid: i32, sig: i32) -> i32;
    }
    #[repr(C)]
    #[derive(Default)]
    pub struct StatVfs {
        pub bsize: u64,
        pub frsize: u64,
        pub blocks: u32,
        pub bfree: u32,
        pub bavail: u32,
        pub files: u32,
        pub ffree: u32,
        pub favail: u32,
        pub fsid: u64,
        pub flag: u64,
        pub namemax: u64,
    }
    pub fn free_bytes(dir: &std::path::Path) -> u64 {
        let c = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()).unwrap();
        let mut st = StatVfs::default();
        assert_eq!(
            unsafe { statvfs(c.as_ptr(), &mut st) },
            0,
            "statvfs {}",
            dir.display()
        );
        st.bavail as u64 * st.frsize
    }
    unsafe extern "C" {}
    pub const MINCORE_DIRTY: u8 = 0x4 | 0x20 | 0x40 | 0x80;
    pub fn clone_file(src: &std::path::Path, dst: &std::path::Path) -> bool {
        let c =
            |p: &std::path::Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
        let (a, b) = (c(src), c(dst));
        unsafe { clonefile(a.as_ptr(), b.as_ptr(), 0) == 0 }
    }
    unsafe extern "C" {}
}

const RAM_BASE: u64 = 0x4000_0000;
static RAM_SIZE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

fn ram_size() -> usize {
    *RAM_SIZE.get_or_init(|| {
        std::env::var("GLIMPSE_RAM_MB")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(2048)
            << 20
    })
}

fn use_snapshot_ram(dir: &Path) {
    let len = std::fs::metadata(dir.join("mem.raw"))
        .expect("mem.raw")
        .len() as usize;
    RAM_SIZE.set(len).expect("RAM size set twice");
}
const INITRD_OFFSET: u64 = 0x0800_0000;
const DTB_OFFSET: u64 = 0x0400_0000;
const GIC_DIST: u64 = 0x0800_0000;
const GIC_REDIST: u64 = 0x080a_0000;
const UART: u64 = 0x0900_0000;
const UART_SIZE: u64 = 0x1000;
const DEV: u64 = 0x0a00_0000;
const DEV_SIZE: u64 = 0x1000;
const DEV_WARP: u64 = 0x48;
const MAX_WARP_STEP_SECS: u64 = 60;
const DONE: u64 = u64::MAX;
const BROWSER: u64 = 1 << 62;
const LAUNCH: u64 = BROWSER | 1;
const RUN: u64 = BROWSER | 2;
const ACTION: u64 = BROWSER | 3;
const WORLD: u64 = BROWSER | 4;
const PUT: u64 = BROWSER | 5;
const TREEHASH: u64 = BROWSER | 6;
const CDP: u64 = BROWSER | 7;
const SYS_REG_TTBR0_EL1: u16 = 0xc100;
const SYS_REG_TTBR1_EL1: u16 = 0xc101;
const SYS_REG_TCR_EL1: u16 = 0xc102;
const FAILED: u64 = u64::MAX - 1;
const CHUNK: usize = 0x4000;
const PROT_RW: i32 = 0x1 | 0x2;
const MAP_PRIVATE: i32 = 0x02;
const CPSR_EL1H_MASKED: u64 = 0x3c5;
const DEFAULT_VM_TIMEOUT_SECS: u64 = 180;

const PSCI_VERSION: u64 = 0x8400_0000;
const PSCI_MIGRATE_INFO_TYPE: u64 = 0x8400_0006;
const PSCI_SYSTEM_OFF: u64 = 0x8400_0008;
const PSCI_SYSTEM_RESET: u64 = 0x8400_0009;
const PSCI_NOT_SUPPORTED: u64 = (-1i64) as u64;

#[derive(Default)]
struct Fdt {
    structs: Vec<u8>,
    strings: Vec<u8>,
}

impl Fdt {
    fn u32(&mut self, v: u32) {
        self.structs.extend_from_slice(&v.to_be_bytes());
    }
    fn pad(&mut self) {
        while !self.structs.len().is_multiple_of(4) {
            self.structs.push(0);
        }
    }
    fn begin(&mut self, name: &str) {
        self.u32(1);
        self.structs.extend_from_slice(name.as_bytes());
        self.structs.push(0);
        self.pad();
    }
    fn end(&mut self) {
        self.u32(2);
    }
    fn prop(&mut self, name: &str, value: &[u8]) {
        let off = match find(&self.strings, name) {
            Some(o) => o,
            None => {
                let o = self.strings.len();
                self.strings.extend_from_slice(name.as_bytes());
                self.strings.push(0);
                o
            }
        };
        self.u32(3);
        self.u32(value.len() as u32);
        self.u32(off as u32);
        self.structs.extend_from_slice(value);
        self.pad();
    }
    fn cells(&mut self, name: &str, cells: &[u32]) {
        let v: Vec<u8> = cells.iter().flat_map(|c| c.to_be_bytes()).collect();
        self.prop(name, &v);
    }
    fn str(&mut self, name: &str, s: &str) {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        self.prop(name, &v);
    }
    fn strs(&mut self, name: &str, list: &[&str]) {
        let mut v = Vec::new();
        for s in list {
            v.extend_from_slice(s.as_bytes());
            v.push(0);
        }
        self.prop(name, &v);
    }
    fn finish(mut self) -> Vec<u8> {
        self.u32(9);
        let header = 40;
        let rsv = 16;
        let off_struct = header + rsv;
        let off_strings = off_struct + self.structs.len();
        let total = off_strings + self.strings.len();
        let mut out = Vec::with_capacity(total);
        for v in [
            0xd00d_feed,
            total as u32,
            off_struct as u32,
            off_strings as u32,
            header as u32,
            17,
            16,
            0,
            self.strings.len() as u32,
            self.structs.len() as u32,
        ] {
            out.extend_from_slice(&u32::to_be_bytes(v));
        }
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&self.structs);
        out.extend_from_slice(&self.strings);
        out
    }
}

fn find(hay: &[u8], name: &str) -> Option<usize> {
    let mut i = 0;
    while i < hay.len() {
        let end = i + hay[i..].iter().position(|&b| b == 0).unwrap();
        if &hay[i..end] == name.as_bytes() {
            return Some(i);
        }
        i = end + 1;
    }
    None
}

fn hi(v: u64) -> u32 {
    (v >> 32) as u32
}
fn lo(v: u64) -> u32 {
    v as u32
}

struct Splitmix(u64);
impl Splitmix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

fn device_tree(bootargs: &str, initrd: (u64, u64), dist: u64, redist: u64, seed: u64) -> Vec<u8> {
    const GIC_PHANDLE: u32 = 1;
    const PPI: u32 = 1;
    const LEVEL_HIGH: u32 = 4;
    let mut rng = Splitmix(seed);
    let mut f = Fdt::default();
    f.begin("");
    f.str("compatible", "linux,dummy-virt");
    f.cells("#address-cells", &[2]);
    f.cells("#size-cells", &[2]);
    f.cells("interrupt-parent", &[GIC_PHANDLE]);

    f.begin("chosen");
    f.str("bootargs", bootargs);
    f.prop("linux,initrd-start", &initrd.0.to_be_bytes());
    f.prop("linux,initrd-end", &initrd.1.to_be_bytes());
    let seed_bytes: Vec<u8> = (0..8).flat_map(|_| rng.next().to_le_bytes()).collect();
    f.prop("rng-seed", &seed_bytes);
    f.prop("kaslr-seed", &rng.next().to_be_bytes());
    f.end();

    f.begin(&format!("memory@{RAM_BASE:x}"));
    f.str("device_type", "memory");
    f.cells(
        "reg",
        &[
            hi(RAM_BASE),
            lo(RAM_BASE),
            hi(ram_size() as u64),
            lo(ram_size() as u64),
        ],
    );
    f.end();

    f.begin("cpus");
    f.cells("#address-cells", &[1]);
    f.cells("#size-cells", &[0]);
    f.begin("cpu@0");
    f.str("device_type", "cpu");
    f.str("compatible", "arm,arm-v8");
    f.cells("reg", &[0]);
    f.str("enable-method", "psci");
    f.end();
    f.end();

    f.begin("psci");
    f.strs("compatible", &["arm,psci-1.0", "arm,psci-0.2"]);
    f.str("method", "hvc");
    f.end();

    f.begin(&format!("intc@{GIC_DIST:x}"));
    f.str("compatible", "arm,gic-v3");
    f.cells("#interrupt-cells", &[3]);
    f.prop("interrupt-controller", &[]);
    f.cells(
        "reg",
        &[
            hi(GIC_DIST),
            lo(GIC_DIST),
            0,
            dist as u32,
            hi(GIC_REDIST),
            lo(GIC_REDIST),
            0,
            redist as u32,
        ],
    );
    f.cells("phandle", &[GIC_PHANDLE]);
    f.end();

    f.begin("timer");
    f.str("compatible", "arm,armv8-timer");
    f.cells(
        "interrupts",
        &[
            PPI, 13, LEVEL_HIGH, PPI, 14, LEVEL_HIGH, PPI, 11, LEVEL_HIGH, PPI, 10, LEVEL_HIGH,
        ],
    );
    f.prop("always-on", &[]);
    f.end();

    f.end();
    f.finish()
}

#[derive(Clone, Copy, PartialEq)]
enum Clock {
    Real,
    Jump,
}

#[derive(Default)]
struct Stats {
    exits: u64,
    wfi: u64,
    jumps: u64,
    skipped_ticks: u64,
    vtimer_exits: u64,
    sysreg_traps: u64,
    gic_traps: u64,
    host_ms: f64,
}

struct Vm<B: Backend> {
    cpu: B,
    ram: *mut u8,
    freq: u64,
    clock: Clock,
    started: Instant,
    line: Vec<u8>,
    stats: Stats,
    gic: gic::Gic,
    commands: VecDeque<(u64, String)>,
    current: u64,
    arg: Vec<u8>,
    results: Vec<(u64, u64)>,
    snapshot_to: Option<PathBuf>,
    ready_at: Option<Duration>,
    done: bool,
    pause_at_end: bool,
    paused: bool,
    frames: PathBuf,
    quiet: bool,
    captured: Vec<String>,
    blob: Vec<u8>,
    blob_len: usize,
    saved: usize,
    reads: usize,
    snapshot_after: usize,
    trace: std::collections::BTreeMap<&'static str, (u64, f64)>,
    parent: Option<PathBuf>,
    inbox: Vec<u8>,
    inbox_pos: usize,
    fill_len: usize,
    put_files: std::collections::BTreeMap<String, std::collections::BTreeMap<String, tree::Entry>>,
    warp_until: u64,
}

struct CdpState {
    bridge: std::sync::Arc<cdp::Bridge>,
    tx_len: usize,
    guest_ready: bool,
    stop_on_ready: bool,
    handshake_deadline: u64,
}

trait CdpHook {
    const ACTIVE: bool;
    fn as_ref(&self) -> Option<&CdpState> {
        None
    }
    fn as_mut(&mut self) -> Option<&mut CdpState> {
        None
    }
}

struct NoCdp;

impl CdpHook for NoCdp {
    const ACTIVE: bool = false;
}

impl CdpHook for &mut CdpState {
    const ACTIVE: bool = true;
    fn as_ref(&self) -> Option<&CdpState> {
        Some(self)
    }
    fn as_mut(&mut self) -> Option<&mut CdpState> {
        Some(self)
    }
}

impl<B: Backend> Vm<B> {
    fn new(ram: *mut u8, clock: Clock, started: Instant) -> Vm<B> {
        let mut cpu = B::new();
        cpu.map_ram(ram, RAM_BASE, ram_size());
        let freq = cpu.counter_freq();
        Vm {
            cpu,
            ram,
            freq,
            clock,
            started,
            line: Vec::new(),
            stats: Stats::default(),
            gic: gic::Gic::new(),
            commands: VecDeque::new(),
            current: 0,
            arg: Vec::new(),
            results: Vec::new(),
            snapshot_to: None,
            ready_at: None,
            done: false,
            pause_at_end: false,
            paused: false,
            frames: PathBuf::from(
                std::env::var("GLIMPSE_FRAMES").unwrap_or_else(|_| "target/frames".into()),
            ),
            quiet: false,
            captured: Vec::new(),
            blob: Vec::new(),
            blob_len: 0,
            saved: 0,
            reads: 0,
            snapshot_after: 0,
            trace: Default::default(),
            parent: None,
            inbox: Vec::new(),
            inbox_pos: 0,
            fill_len: 0,
            put_files: Default::default(),
            warp_until: 0,
        }
    }

    fn reg(&self, r: u32) -> u64 {
        self.cpu.reg(r)
    }
    fn set_reg(&mut self, r: u32, v: u64) {
        self.cpu.set_reg(r, v);
    }
    fn sys_reg(&self, r: u16) -> u64 {
        self.cpu
            .sys_reg(r)
            .unwrap_or_else(|| panic!("get_sys_reg 0x{r:x} failed"))
    }
    fn guest_now(&self) -> u64 {
        self.cpu.guest_counter()
    }
    fn set_guest_now(&mut self, ticks: u64) {
        self.cpu.set_guest_counter(ticks);
    }

    #[cold]
    #[inline(never)]
    fn idle_cdp(&mut self, cdp: &CdpState) -> Result<(), String> {
        self.stats.wfi += 1;
        if self.gic.irq_line() {
            return Ok(());
        }
        if cdp.bridge.is_timed_out() {
            cdp.bridge.shutdown();
        }
        let ctl = self.sys_reg(SYS_REG_CNTV_CTL_EL0);
        let armed = ctl & 0b11 == 0b01;
        let deadline = self.sys_reg(SYS_REG_CNTV_CVAL_EL0);
        let now = self.guest_now();
        if !cdp.guest_ready {
            if now >= cdp.handshake_deadline {
                return Err(
                    "snapshot guest-init does not support CDP (rebuild snapshot with current guest-init)"
                        .into(),
                );
            }
            if armed && deadline > now {
                let target = deadline.min(cdp.handshake_deadline);
                if self.clock == Clock::Jump {
                    self.stats.jumps += 1;
                    self.stats.skipped_ticks += target - now;
                    self.set_guest_now(target);
                    if target >= cdp.handshake_deadline {
                        return Err(
                            "snapshot guest-init does not support CDP (rebuild snapshot with current guest-init)"
                                .into(),
                        );
                    }
                } else {
                    let d = Duration::from_nanos(
                        ((target - now) as u128 * 1_000_000_000 / self.freq as u128) as u64,
                    );
                    std::thread::sleep(d);
                    if self.guest_now() >= cdp.handshake_deadline {
                        return Err(
                            "snapshot guest-init does not support CDP (rebuild snapshot with current guest-init)"
                                .into(),
                        );
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
            return Ok(());
        }
        match cdp.bridge.idle_action(self.clock == Clock::Jump) {
            cdp::IdleAction::Park => {
                cdp.bridge.wait_while_parked(Duration::from_millis(50));
                self.set_guest_now(now);
            }
            cdp::IdleAction::Jump => {
                if armed && deadline > now {
                    let wake_only = self.clock == Clock::Real;
                    let max_wake = self.freq / 50;
                    if !wake_only || deadline - now <= max_wake {
                        self.stats.jumps += 1;
                        self.stats.skipped_ticks += deadline - now;
                        self.set_guest_now(deadline);
                    } else {
                        let d = Duration::from_nanos(
                            ((deadline - now) as u128 * 1_000_000_000 / self.freq as u128) as u64,
                        );
                        std::thread::sleep(d);
                    }
                }
            }
            cdp::IdleAction::RealPace => {
                if armed && deadline > now {
                    let d = Duration::from_nanos(
                        ((deadline - now) as u128 * 1_000_000_000 / self.freq as u128) as u64,
                    );
                    if cdp.bridge.wait_for_host_frame(d) {
                        let after = self.guest_now();
                        let max_wake = self.freq / 50;
                        if deadline > after && deadline - after <= max_wake {
                            self.stats.jumps += 1;
                            self.stats.skipped_ticks += deadline - after;
                            self.set_guest_now(deadline);
                        }
                    }
                } else {
                    cdp.bridge.wait_for_host_frame(Duration::from_millis(10));
                }
            }
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn warp_target(&mut self, now: u64, deadline: u64) -> u64 {
        let warp_until = self.warp_until;
        if now >= warp_until {
            self.warp_until = 0;
            return deadline;
        }
        let step_cap = now.saturating_add(self.freq.saturating_mul(MAX_WARP_STEP_SECS));
        let target = deadline.max(warp_until.min(step_cap));
        if target >= warp_until {
            self.warp_until = 0;
        }
        target
    }

    #[cold]
    #[inline(never)]
    fn arm_warp(&mut self, ms: u64) {
        if ms == 0 {
            self.warp_until = 0;
        } else if self.clock == Clock::Jump {
            let ticks = u64::try_from((ms as u128 * self.freq as u128) / 1_000).unwrap_or(u64::MAX);
            self.warp_until = if ticks > 0 {
                self.guest_now().saturating_add(ticks)
            } else {
                0
            };
        }
    }

    fn idle(&mut self) {
        self.stats.wfi += 1;
        if self.gic.irq_line() {
            return;
        }
        let ctl = self.sys_reg(SYS_REG_CNTV_CTL_EL0);
        let armed = ctl & 0b11 == 0b01;
        let deadline = self.sys_reg(SYS_REG_CNTV_CVAL_EL0);
        let now = self.guest_now();
        if !armed || deadline <= now {
            return;
        }
        match self.clock {
            Clock::Jump => {
                let target = if self.warp_until != 0 {
                    self.warp_target(now, deadline)
                } else {
                    deadline
                };
                self.stats.jumps += 1;
                self.stats.skipped_ticks += target - now;
                self.set_guest_now(target);
            }
            Clock::Real => {
                std::thread::sleep(Duration::from_nanos(
                    ((deadline - now) as u128 * 1_000_000_000 / self.freq as u128) as u64,
                ));
            }
        }
    }

    fn uart_write(&mut self, off: u64, value: u64) {
        if off != 0 {
            return;
        }
        let b = value as u8;
        if b == b'\n' {
            if let Some(rest) = String::from_utf8_lossy(&self.line)
                .split("glimpse-init: ")
                .nth(1)
            {
                self.captured.push(rest.to_string());
            }
            if !self.quiet {
                let text = String::from_utf8_lossy(&self.line);
                let host_ms = self.started.elapsed().as_secs_f64() * 1e3;
                let guest_s = self.guest_now() as f64 / self.freq as f64;
                println!("host {host_ms:>9.1} ms | guest {guest_s:>11.3} s | {text}");
                let _ = std::io::stdout().flush();
            }
            self.line.clear();
        } else if b != b'\r' {
            self.line.push(b);
        }
    }

    fn uart_read(&self, off: u64) -> u64 {
        match off {
            0x18 => 0x90,
            _ => 0,
        }
    }

    fn dev_read(&mut self, off: u64) -> u64 {
        if off == 0x10 {
            let mut word = [0u8; 8];
            let n = self.arg.len().min(8);
            word[..n].copy_from_slice(&self.arg[..n]);
            self.arg.drain(..n);
            return u64::from_le_bytes(word);
        }
        if off == 0x30 {
            return (self.inbox.len() - self.inbox_pos) as u64;
        }
        if off != 0 {
            return 0;
        }
        self.reads += 1;
        if self.reads > self.snapshot_after
            && let Some(dir) = self.snapshot_to.take()
        {
            let t0 = Instant::now();
            self.snapshot(&dir);
            println!(
                "snapshot: wrote {} in {:.1} ms",
                dir.display(),
                t0.elapsed().as_secs_f64() * 1e3
            );
        }
        if self.ready_at.is_none() {
            self.ready_at = Some(self.started.elapsed());
            if std::env::var_os("GLIMPSE_TRACE").is_some() {
                eprintln!("ready after {} exits: {:?}", self.stats.exits, self.trace);
            }
        }
        match self.commands.pop_front() {
            Some((c, arg)) => {
                self.current = c;
                if c == PUT {
                    self.prepare_put(&arg);
                }
                self.arg = arg.into_bytes();
                c
            }
            None if self.pause_at_end => {
                self.paused = true;
                0
            }
            None => {
                self.done = true;
                DONE
            }
        }
    }

    fn dev_write(&mut self, off: u64, v: u64) {
        match off {
            8 => self.results.push((self.current, v)),
            0x18 => self.blob.extend_from_slice(&v.to_le_bytes()),
            0x38 => {
                let n = self.fill_len.min(self.inbox.len() - self.inbox_pos);
                let data = std::mem::take(&mut self.inbox);
                let ok = self.write_guest_va(v, &data[self.inbox_pos..self.inbox_pos + n]);
                self.inbox = data;
                self.inbox_pos += n;
                if !ok {
                    self.captured.push("put translate failed".into());
                    self.inbox_pos = self.inbox.len();
                }
            }
            0x40 => self.fill_len = v as usize,
            DEV_WARP => self.arm_warp(v),
            0x20 => {
                self.blob.clear();
                self.blob_len = v as usize;
            }
            0x28 => {
                self.blob.truncate(self.blob_len);
                let dir = self.frames.clone();
                let _ = std::fs::create_dir_all(&dir);
                self.saved += 1;
                let path = dir.join(format!("frame-{:03}.png", self.saved));
                std::fs::write(&path, &self.blob).expect("write frame");
                self.captured.push(format!("saved {}", path.display()));
                self.blob.clear();
            }
            _ => {}
        }
    }

    #[cold]
    #[inline(never)]
    fn mmio_cdp(&mut self, off: u64, value: Option<u64>, cdp: &mut CdpState) -> u64 {
        match (off, value) {
            (0x50, Some(v)) if v == cdp::CDP_READY => {
                cdp.guest_ready = true;
                0
            }
            (0x50, None) => cdp.bridge.peek_host_len(),
            (0x58, Some(v)) => {
                if let Some(frame) = cdp.bridge.pop_host_frame()
                    && !self.write_guest_va(v, &frame)
                {
                    self.captured.push("cdp write translate failed".into());
                }
                0
            }
            (0x60, Some(v)) => {
                cdp.tx_len = v as usize;
                0
            }
            (0x68, Some(v)) => {
                let len = std::mem::replace(&mut cdp.tx_len, 0);
                if let Some(frame) = self.read_guest_va(v, len) {
                    cdp.bridge.on_guest_frame(frame);
                } else {
                    self.captured.push("cdp read translate failed".into());
                }
                0
            }
            _ => 0,
        }
    }

    fn prepare_put(&mut self, arg: &str) {
        let t0 = Instant::now();
        let mut words = arg.split(' ');
        let (Some(host), Some(guest)) = (words.next(), words.next()) else {
            panic!("put: <host dir> <guest dir> [skip ...]")
        };
        let skip: Vec<&str> = words.collect();
        let new = tree::manifest(Path::new(host), self.put_files.get(guest), &skip);
        let d = tree::delta(Path::new(host), guest, self.put_files.get(guest), &new);
        println!(
            "put {guest}: {} of {} entries, {} deleted, {:.1} MB stream, host side {:.1} ms",
            d.sent,
            d.total,
            d.deleted,
            d.stream.len() as f64 / 1048576.0,
            t0.elapsed().as_secs_f64() * 1e3
        );
        self.inbox = d.stream;
        self.inbox_pos = 0;
        self.put_files.insert(guest.to_string(), new);
    }

    fn guest_u64(&self, pa: u64) -> Option<u64> {
        let off = pa.checked_sub(RAM_BASE)? as usize;
        if off + 8 > ram_size() {
            return None;
        }
        Some(unsafe { self.ram.add(off).cast::<u64>().read_unaligned() })
    }

    fn translate(&self, va: u64) -> Option<u64> {
        let tcr = self.sys_reg(SYS_REG_TCR_EL1);
        let high = va >> 63 == 1;
        let (ttbr, tsz, granule_4k) = if high {
            (
                self.sys_reg(SYS_REG_TTBR1_EL1),
                (tcr >> 16) & 0x3f,
                (tcr >> 30) & 3 == 0b10,
            )
        } else {
            (
                self.sys_reg(SYS_REG_TTBR0_EL1),
                tcr & 0x3f,
                (tcr >> 14) & 3 == 0b00,
            )
        };
        if !granule_4k {
            return None;
        }
        let bits = 64 - tsz;
        let levels = (bits - 12).div_ceil(9);
        let mut level = 4 - levels;
        let mut table = ttbr & 0x0000_ffff_ffff_fffe;
        const OA: u64 = 0x0000_ffff_ffff_f000;
        loop {
            let shift = 12 + 9 * (3 - level);
            let idx = (va >> shift) & ((1u64 << (bits - shift).min(9)) - 1);
            let desc = self.guest_u64(table + idx * 8)?;
            if desc & 1 == 0 {
                return None;
            }
            if level == 3 {
                return (desc & 2 != 0).then_some((desc & OA) | (va & 0xfff));
            }
            if desc & 2 == 0 {
                let mask = (1u64 << shift) - 1;
                return Some((desc & OA & !mask) | (va & mask));
            }
            table = desc & OA;
            level += 1;
        }
    }

    fn write_guest_va(&mut self, va: u64, data: &[u8]) -> bool {
        let mut done = 0;
        while done < data.len() {
            let at = va + done as u64;
            let n = (0x1000 - (at & 0xfff) as usize).min(data.len() - done);
            let Some(pa) = self.translate(at) else {
                return false;
            };
            let off = (pa - RAM_BASE) as usize;
            if off + n > ram_size() {
                return false;
            }
            unsafe { std::ptr::copy_nonoverlapping(data[done..].as_ptr(), self.ram.add(off), n) };
            done += n;
        }
        true
    }

    #[cold]
    #[inline(never)]
    fn read_guest_va(&self, va: u64, len: usize) -> Option<Vec<u8>> {
        let mut out = vec![0u8; len];
        let mut done = 0;
        while done < len {
            let at = va + done as u64;
            let n = (0x1000 - (at & 0xfff) as usize).min(len - done);
            let pa = self.translate(at)?;
            let off = (pa - RAM_BASE) as usize;
            if off + n > ram_size() {
                return None;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(self.ram.add(off), out[done..].as_mut_ptr(), n);
            }
            done += n;
        }
        Some(out)
    }

    fn mmio(&mut self, addr: u64, size: u64, value: Option<u64>) -> Result<u64, String> {
        let result = if (UART..UART + UART_SIZE).contains(&addr) {
            match value {
                Some(v) => {
                    self.uart_write(addr - UART, v);
                    0
                }
                None => self.uart_read(addr - UART),
            }
        } else if (DEV..DEV + DEV_SIZE).contains(&addr) {
            match value {
                Some(v) => {
                    self.dev_write(addr - DEV, v);
                    0
                }
                None => self.dev_read(addr - DEV),
            }
        } else if (GIC_DIST..GIC_DIST + gic::DIST_SIZE).contains(&addr) {
            self.stats.gic_traps += 1;
            self.gic.dist(addr - GIC_DIST, size, value)
        } else if (GIC_REDIST..GIC_REDIST + gic::REDIST_SIZE).contains(&addr) {
            self.stats.gic_traps += 1;
            self.gic.redist(addr - GIC_REDIST, size, value)
        } else {
            return Err(format!("MMIO at unmapped address 0x{addr:x}"));
        };
        Ok(result)
    }

    fn sysreg(&mut self, r: SysRegAccess, write: Option<u64>) -> u64 {
        self.stats.sysreg_traps += 1;
        let read = write.is_none();
        let SysRegAccess {
            op0,
            op1,
            crn,
            crm,
            op2,
        } = r;
        match self.gic.sysreg(op0, op1, crn, crm, op2, write) {
            Some((v, eoi)) => {
                self.stats.gic_traps += 1;
                if let gic::Eoi::Vtimer = eoi {
                    self.cpu.set_timer_masked(false);
                }
                v
            }
            None => {
                eprintln!(
                    "sysreg {} S{op0}_{op1}_C{crn}_C{crm}_{op2}: ignored",
                    if read { "read" } else { "write" }
                );
                0
            }
        }
    }

    fn psci(&mut self) -> Option<&'static str> {
        let f = self.reg(REG_X0);
        let ret = match f {
            PSCI_VERSION => 0x0001_0000,
            PSCI_MIGRATE_INFO_TYPE => 2,
            PSCI_SYSTEM_OFF => return Some("power off"),
            PSCI_SYSTEM_RESET => return Some("reset"),
            _ => PSCI_NOT_SUPPORTED,
        };
        self.set_reg(REG_X0, ret);
        None
    }

    fn run(&mut self) -> Result<&'static str, String> {
        let timeout = std::env::var("GLIMPSE_VM_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(Duration::from_secs(DEFAULT_VM_TIMEOUT_SECS));
        self.run_with_timeout(timeout)
    }

    fn run_with_timeout(&mut self, timeout: Duration) -> Result<&'static str, String> {
        self.run_inner(timeout, NoCdp)
    }

    #[cold]
    #[inline(never)]
    fn run_cdp(&mut self, timeout: Duration, cdp: &mut CdpState) -> Result<&'static str, String> {
        self.run_inner(timeout, cdp)
    }

    fn run_inner<C: CdpHook>(
        &mut self,
        timeout: Duration,
        mut cdp: C,
    ) -> Result<&'static str, String> {
        let deadline = Instant::now().checked_add(timeout);
        loop {
            let line = self.gic.irq_line();
            self.cpu.set_irq(line);
            let t_run = Instant::now();
            if deadline.is_some_and(|d| t_run >= d) {
                return Err("VM run timed out".into());
            }
            let exit = self.cpu.run();
            let now = Instant::now();
            let dt = now.saturating_duration_since(t_run).as_secs_f64() * 1e3;
            self.stats.exits += 1;
            if self.ready_at.is_none() {
                let kind = match &exit {
                    Exit::TimerFired => "vtimer",
                    Exit::Idle => "wfx",
                    Exit::SysReg { .. } => "sysreg",
                    Exit::Mmio { .. } => "mmio",
                    Exit::Hypercall => "hvc",
                    _ => "other",
                };
                let e = self.trace.entry(kind).or_insert((0, 0.0));
                e.0 += 1;
                e.1 += dt;
            }
            match exit {
                Exit::Canceled => {}
                Exit::TimerFired => {
                    self.stats.vtimer_exits += 1;
                    self.gic.raise(gic::VTIMER_INTID);
                }
                Exit::Idle => {
                    if C::ACTIVE {
                        self.idle_cdp(cdp.as_ref().unwrap())?;
                    } else {
                        self.idle();
                    }
                }
                Exit::Hypercall => {
                    if let Some(why) = self.psci() {
                        return Ok(why);
                    }
                }
                Exit::SysReg { reg, write } => {
                    let v = self.sysreg(reg, write);
                    self.cpu.complete(v);
                }
                Exit::Mmio { addr, size, write } => {
                    let v = if C::ACTIVE && (DEV + 0x50..=DEV + 0x68).contains(&addr) {
                        self.mmio_cdp(addr - DEV, write, cdp.as_mut().unwrap())
                    } else {
                        self.mmio(addr, size, write)?
                    };
                    if self.paused {
                        return Ok("paused");
                    }
                    self.cpu.complete(v);
                    if C::ACTIVE
                        && cdp
                            .as_ref()
                            .is_some_and(|c| c.stop_on_ready && c.guest_ready)
                    {
                        return Ok("cdp ready");
                    }
                    if self.done {
                        return Ok("journey done");
                    }
                }
                Exit::Error(e) => return Err(e),
            }
            if deadline.is_some_and(|d| now >= d) {
                return Err("VM run timed out".into());
            }
        }
    }

    fn cpu_state(&self) -> Vec<u64> {
        let mut v = Vec::new();
        for r in 0..=REG_CPSR {
            v.push(self.reg(r));
        }
        for r in 0..32 {
            let q = self.cpu.simd(r);
            v.push(q as u64);
            v.push((q >> 64) as u64);
        }
        for &(_, id) in sysregs::SYS_REGS {
            let x = self.cpu.sys_reg(id);
            v.push(x.is_some() as u64);
            v.push(x.unwrap_or(0));
        }
        v.push(self.cpu.timer_masked() as u64);
        v.push(self.guest_now());
        v
    }

    fn set_cpu_state(&mut self, v: &[u64]) -> usize {
        let mut rejected = 0;
        for (i, &(_, id)) in sysregs::SYS_REGS.iter().enumerate() {
            let base = REG_CPSR as usize + 1 + 64 + i * 2;
            if v[base] == 1 && !self.cpu.set_sys_reg(id, v[base + 1]) {
                rejected += 1;
            }
        }
        for r in 0..=REG_CPSR {
            self.set_reg(r, v[r as usize]);
        }
        for r in 0..32usize {
            let base = REG_CPSR as usize + 1 + r * 2;
            let q = (v[base] as u128) | ((v[base + 1] as u128) << 64);
            self.cpu.set_simd(r as u32, q);
        }
        let tail = REG_CPSR as usize + 1 + 64 + sysregs::SYS_REGS.len() * 2;
        self.cpu.set_timer_masked(v[tail] != 0);
        self.set_guest_now(v[tail + 1]);
        self.warp_until = 0;
        rejected
    }

    fn snapshot(&self, dir: &Path) {
        let parent = self
            .parent
            .as_deref()
            .filter(|_| std::env::var_os("GLIMPSE_FULL_SNAPSHOT").is_none());
        let mut state = self.cpu_state();
        let gic = self.gic.save();
        state.push(gic.len() as u64);
        state.extend(gic);
        let bytes: Vec<u8> = state.iter().flat_map(|w| w.to_le_bytes()).collect();
        self.snapshot_from(dir, parent, &bytes);
        if let Some(full) = std::env::var_os("GLIMPSE_ALSO_FULL") {
            self.snapshot_from(Path::new(&full), None, &bytes);
        }
    }

    fn snapshot_from(&self, dir: &Path, parent: Option<&Path>, bytes: &[u8]) {
        std::fs::create_dir_all(dir).expect("snapshot dir");
        let ram = unsafe { std::slice::from_raw_parts(self.ram, ram_size()) };
        let n_chunks = ram_size() / CHUNK;
        let t0 = Instant::now();
        let (hashes, written, kind) = match parent {
            Some(p) => {
                let same = std::fs::canonicalize(p).ok() == std::fs::canonicalize(dir).ok();
                assert!(!same, "a layer cannot overwrite its parent {}", p.display());
                let mut hashes = chunk_hashes(p);
                let dirty = dirty_chunks(self.ram);
                ensure_space(dir, (dirty.len() * CHUNK) as u64);
                let _ = std::fs::remove_file(dir.join("mem.raw"));
                assert!(
                    os::clone_file(&p.join("mem.raw"), &dir.join("mem.raw")),
                    "clonefile {}",
                    p.display()
                );
                let mem = std::fs::OpenOptions::new()
                    .write(true)
                    .open(dir.join("mem.raw"))
                    .expect("mem.raw");
                for &k in &dirty {
                    hashes[k] = chunk_hash(k, &ram[k * CHUNK..(k + 1) * CHUNK]);
                }
                write_runs(&mem, ram, dirty.iter().copied());
                std::fs::write(dir.join("parent.txt"), format!("{}\n", p.display()))
                    .expect("parent.txt");
                (hashes, dirty.len(), "diff")
            }
            None => {
                let _ = std::fs::remove_file(dir.join("mem.raw"));
                ensure_space(dir, ram_size() as u64);
                let mem = std::fs::File::create(dir.join("mem.raw")).expect("mem.raw");
                mem.set_len(ram_size() as u64).expect("set_len");
                let hashes: Vec<u64> = ram
                    .chunks(CHUNK)
                    .enumerate()
                    .map(|(k, c)| chunk_hash(k, c))
                    .collect();
                let written = write_runs(&mem, ram, (0..n_chunks).filter(|&k| hashes[k] != 0));
                let _ = std::fs::remove_file(dir.join("parent.txt"));
                (hashes, written, "full")
            }
        };
        let mem_ms = t0.elapsed().as_secs_f64() * 1e3;
        let mut world = sha256::Sha256::new();
        world.update(B::ID.as_bytes());
        world.update(bytes);
        for h in hashes.iter().filter(|&&h| h != 0) {
            world.update(&h.to_le_bytes());
        }
        let table: Vec<u8> = hashes.iter().flat_map(|h| h.to_le_bytes()).collect();
        std::fs::write(dir.join("hashes.bin"), table).expect("hashes.bin");
        let mut world_txt = format!("sha256:{}\n", world.hex());
        let guest_init_hash = std::env::var("GLIMPSE_GUEST_INIT_HASH")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.parent.as_deref().and_then(|p| {
                    std::fs::read_to_string(p.join("world.txt"))
                        .ok()
                        .and_then(|s| {
                            s.lines()
                                .find_map(|l| l.strip_prefix("guest-init:").map(str::to_string))
                        })
                })
            });
        if let Some(h) = guest_init_hash {
            world_txt.push_str(&format!("guest-init:{h}\n"));
        }
        std::fs::write(dir.join("world.txt"), world_txt).expect("world.txt");
        std::fs::write(dir.join("state.bin"), bytes).expect("state.bin");
        std::fs::write(dir.join("backend.txt"), format!("{}\n", B::ID)).expect("backend.txt");
        tree::save_manifests(&dir.join("files.tsv"), &self.put_files);
        println!(
            "snapshot: {kind}, wrote {} of {} memory chunks ({} MB) in {mem_ms:.1} ms",
            written,
            n_chunks,
            (written * CHUNK) >> 20
        );
    }
}

fn ensure_space(dir: &Path, need: u64) {
    let margin = std::env::var("GLIMPSE_MIN_FREE_GB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(2)
        << 30;
    let free = os::free_bytes(dir);
    if free < need + margin {
        eprintln!(
            "snapshot: refusing to write {}: needs up to {:.1} GB plus {} GB spare, {:.1} GB free. Run: python3 tools/gc.py target",
            dir.display(),
            need as f64 / (1u64 << 30) as f64,
            margin >> 30,
            free as f64 / (1u64 << 30) as f64
        );
        let _ = std::fs::remove_dir(dir);
        std::process::exit(3);
    }
}

fn chunk_runs(chunks: impl IntoIterator<Item = usize>) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for k in chunks {
        match runs.last_mut() {
            Some((start, len)) if *start + *len == k => *len += 1,
            _ => runs.push((k, 1)),
        }
    }
    runs
}

fn write_runs(mem: &std::fs::File, ram: &[u8], chunks: impl IntoIterator<Item = usize>) -> usize {
    let mut written = 0;
    for (start, len) in chunk_runs(chunks) {
        mem.write_all_at(
            &ram[start * CHUNK..(start + len) * CHUNK],
            (start * CHUNK) as u64,
        )
        .expect("write mem");
        written += len;
    }
    written
}

fn chunk_hash(k: usize, chunk: &[u8]) -> u64 {
    let words: &[u64] = unsafe { std::slice::from_raw_parts(chunk.as_ptr().cast(), CHUNK / 8) };
    if words.iter().all(|&w| w == 0) {
        return 0;
    }
    words
        .iter()
        .fold(k as u64 ^ 0x9e37_79b9_7f4a_7c15, |h, &w| {
            (h ^ w).wrapping_mul(0x100_0000_01b3).rotate_left(29)
        })
}

fn chunk_hashes(dir: &Path) -> Vec<u64> {
    if let Ok(bytes) = std::fs::read(dir.join("hashes.bin"))
        && bytes.len() == ram_size() / CHUNK * 8
    {
        return bytes
            .chunks(8)
            .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
            .collect();
    }
    let t0 = Instant::now();
    let p = map_snapshot(dir);
    let ram = unsafe { std::slice::from_raw_parts(p, ram_size()) };
    let hashes: Vec<u64> = ram
        .chunks(CHUNK)
        .enumerate()
        .map(|(k, c)| chunk_hash(k, c))
        .collect();
    unsafe { os::munmap(p.cast(), ram_size()) };
    let table: Vec<u8> = hashes.iter().flat_map(|h| h.to_le_bytes()).collect();
    std::fs::write(dir.join("hashes.bin"), table).expect("hashes.bin");
    println!(
        "snapshot: hashed parent {} in {:.1} ms",
        dir.display(),
        t0.elapsed().as_secs_f64() * 1e3
    );
    hashes
}

fn dirty_chunks(ram: *mut u8) -> Vec<usize> {
    let page = unsafe { os::getpagesize() } as usize;
    assert_eq!(page, CHUNK, "host page size must equal the snapshot chunk");
    let mut vec = vec![0u8; ram_size() / page];
    let r = unsafe { os::mincore(ram.cast(), ram_size(), vec.as_mut_ptr()) };
    assert_eq!(r, 0, "mincore");
    vec.iter()
        .enumerate()
        .filter(|(_, f)| **f & os::MINCORE_DIRTY != 0)
        .map(|(k, _)| k)
        .collect()
}

fn map_snapshot(dir: &Path) -> *mut u8 {
    let _ = std::fs::write(dir.join("used"), b"");
    let f = std::fs::File::open(dir.join("mem.raw")).expect("open mem.raw");
    let p = unsafe {
        os::mmap(
            std::ptr::null_mut(),
            ram_size(),
            PROT_RW,
            MAP_PRIVATE,
            f.as_raw_fd(),
            0,
        )
    };
    assert!(p as isize != -1, "mmap mem.raw");
    p.cast()
}

fn check_backend(dir: &Path) {
    let made_by = std::fs::read_to_string(dir.join("backend.txt")).unwrap_or_default();
    if made_by.trim() != Platform::ID {
        eprintln!(
            "snapshot {} was made by back end {:?}, this build runs {:?}",
            dir.display(),
            made_by.trim(),
            Platform::ID
        );
        std::process::exit(2);
    }
}

fn read_state(dir: &Path) -> (Vec<u64>, gic::Gic) {
    check_backend(dir);
    let bytes = std::fs::read(dir.join("state.bin")).expect("state.bin");
    let words: Vec<u64> = bytes
        .chunks(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
        .collect();
    let cpu_len = REG_CPSR as usize + 1 + 64 + sysregs::SYS_REGS.len() * 2 + 2;
    let gic_len = words[cpu_len] as usize;
    let gic = gic::Gic::load(&words[cpu_len + 1..cpu_len + 1 + gic_len]);
    (words[..cpu_len].to_vec(), gic)
}

fn check(clock: Clock, results: &[(u64, u64)], failures: &mut Vec<String>) {
    for &(ms, ns) in results {
        if ms & BROWSER != 0 {
            if ns == FAILED {
                failures.push(format!("{} failed", cmd_name(ms)));
            }
            continue;
        }
        let saw = ns as f64 / 1e6;
        if saw < ms as f64 {
            failures.push(format!("{ms} ms sleep woke early at {saw:.3} ms"));
        }
        if clock == Clock::Jump && saw - ms as f64 >= 1.0 {
            failures.push(format!("{ms} ms sleep woke {:.3} ms late", saw - ms as f64));
        }
    }
}

fn parse_cmd(a: &str) -> (u64, String) {
    let (name, arg) = a.split_once(':').unwrap_or((a, ""));
    let c = match name {
        "browser" => BROWSER,
        "launch" => LAUNCH,
        "run" => RUN,
        "act" => ACTION,
        "world" => WORLD,
        "put" => PUT,
        "treehash" => TREEHASH,
        _ => name
            .parse()
            .expect("sleep ms, 'browser', 'launch' or 'run[:mutant]'"),
    };
    (c, arg.to_string())
}

fn cmd_name(c: u64) -> &'static str {
    match c {
        BROWSER => "browser launch and journey",
        LAUNCH => "browser launch",
        RUN => "browser journey",
        ACTION => "browser action",
        WORLD => "world start",
        PUT => "file put",
        TREEHASH => "tree hash",
        CDP => "cdp bridge",
        _ => "sleep",
    }
}

fn parse_clock(s: &str) -> Clock {
    match s {
        "jump" => Clock::Jump,
        "real" => Clock::Real,
        other => panic!("unknown clock mode {other}"),
    }
}

fn print_results(results: &[(u64, u64)]) {
    for &(ms, ns) in results {
        if ms & BROWSER != 0 {
            println!("  {}, guest saw {:.3} ms", cmd_name(ms), ns as f64 / 1e6);
            continue;
        }
        println!("  sleep {ms} ms, guest saw {:.3} ms", ns as f64 / 1e6);
    }
}

fn boot(args: &[String]) -> ExitCode {
    let kernel = std::fs::read(&args[0]).expect("read kernel");
    let initrd = std::fs::read(&args[1]).expect("read initrd");
    let clock = parse_clock(&args[2]);
    let mut rest = &args[3..];
    let mut snapshot_to = None;
    let mut snapshot_after = 0;
    if rest.first().map(String::as_str) == Some("--snapshot") {
        snapshot_to = Some(PathBuf::from(&rest[1]));
        rest = &rest[2..];
    }
    if rest.first().map(String::as_str) == Some("--after") {
        snapshot_after = rest[1].parse().expect("--after count");
        rest = &rest[2..];
    }
    let commands: VecDeque<(u64, String)> = rest.iter().map(|a| parse_cmd(a)).collect();
    let seed = 4417;

    let started = Instant::now();
    let ram = unsafe { alloc_zeroed(Layout::from_size_align(ram_size(), CHUNK).unwrap()) };
    let ram_slice = unsafe { std::slice::from_raw_parts_mut(ram, ram_size()) };
    let text_offset = u64::from_le_bytes(kernel[8..16].try_into().unwrap());
    let kernel_at = text_offset as usize;
    ram_slice[kernel_at..kernel_at + kernel.len()].copy_from_slice(&kernel);
    let initrd_at = INITRD_OFFSET as usize;
    ram_slice[initrd_at..initrd_at + initrd.len()].copy_from_slice(&initrd);
    let initrd_range = (
        RAM_BASE + INITRD_OFFSET,
        RAM_BASE + INITRD_OFFSET + initrd.len() as u64,
    );
    let bootargs = format!(
        "earlycon=pl011,mmio32,0x{UART:x} keep_bootcon loglevel=5 printk.devkmsg=on rdinit=/init"
    );
    let dtb = device_tree(
        &bootargs,
        initrd_range,
        gic::DIST_SIZE,
        gic::REDIST_SIZE,
        seed,
    );
    let dtb_at = DTB_OFFSET as usize;
    ram_slice[dtb_at..dtb_at + dtb.len()].copy_from_slice(&dtb);

    let mut vm = Vm::<Platform>::new(ram, clock, started);
    vm.commands = commands;
    vm.snapshot_to = snapshot_to;
    vm.snapshot_after = snapshot_after;
    vm.set_reg(REG_X0, RAM_BASE + DTB_OFFSET);
    vm.set_reg(1, 0);
    vm.set_reg(2, 0);
    vm.set_reg(3, 0);
    vm.set_reg(REG_PC, RAM_BASE + text_offset);
    vm.set_reg(REG_CPSR, CPSR_EL1H_MASKED);

    let result = vm.run();
    let host = started.elapsed().as_secs_f64() * 1e3;
    let ready = vm
        .ready_at
        .map(|d| d.as_secs_f64() * 1e3)
        .unwrap_or(f64::NAN);
    print_results(&vm.results);
    let s = &vm.stats;
    println!(
        "boot clock={} ready={ready:.1} ms total={host:.1} ms exits={} jumps={} skipped={:.3} s",
        if clock == Clock::Jump { "jump" } else { "real" },
        s.exits,
        s.jumps,
        s.skipped_ticks as f64 / vm.freq as f64
    );
    let mut failures = Vec::new();
    check(clock, &vm.results, &mut failures);
    finish(result, failures)
}

fn worlds(args: &[String]) -> ExitCode {
    let dir = PathBuf::from(&args[0]);
    let clock = parse_clock(&args[1]);
    let n: usize = args[2].parse().expect("world count");
    let mut rest = &args[3..];
    let mut baseline: Option<(bool, PathBuf)> = None;
    if let Some(flag @ ("--baseline" | "--save-baseline")) = rest.first().map(String::as_str) {
        baseline = Some((flag == "--save-baseline", PathBuf::from(&rest[1])));
        rest = &rest[2..];
    }
    let commands: VecDeque<(u64, String)> = rest.iter().map(|a| parse_cmd(a)).collect();

    let process_start = Instant::now();
    let (cpu, gic) = read_state(&dir);
    use_snapshot_ram(&dir);
    let mut vm = Vm::<Platform>::new(map_snapshot(&dir), clock, process_start);
    vm.quiet = std::env::var_os("GLIMPSE_GUEST_LOG").is_none();
    let first_setup = process_start.elapsed();

    let mut failures = Vec::new();
    let mut restores = Vec::new();
    let mut totals = Vec::new();
    let mut reference: Option<Vec<(u64, u64)>> = None;
    let mut seen: std::collections::BTreeMap<String, std::collections::BTreeMap<String, usize>> =
        Default::default();
    for w in 0..n {
        let t0 = Instant::now();
        if w > 0 {
            vm.cpu.unmap_ram(RAM_BASE, ram_size());
            unsafe { os::munmap(vm.ram.cast(), ram_size()) };
            vm.ram = map_snapshot(&dir);
            vm.cpu.map_ram(vm.ram, RAM_BASE, ram_size());
        }
        let rejected = vm.set_cpu_state(&cpu);
        if w == 0 && rejected > 0 {
            println!("note: {rejected} system registers were rejected on restore");
        }
        vm.gic = gic::Gic::load(&gic.save());
        vm.commands = commands.clone();
        vm.put_files = tree::load_manifests(&dir.join("files.tsv"));
        vm.results.clear();
        vm.captured.clear();
        vm.done = false;
        vm.started = t0;
        vm.ready_at = None;
        vm.stats = Stats::default();
        vm.trace.clear();
        let restore = t0.elapsed();
        let result = vm.run();
        let total = t0.elapsed();
        if let Err(e) = &result {
            failures.push(format!("world {w}: {e}"));
            break;
        }
        if vm.results.len() != commands.len() || vm.results.iter().any(|r| r.1 == FAILED) {
            failures.push(format!(
                "world {w}: {} of {} commands ran",
                vm.results.len(),
                commands.len()
            ));
        }
        check(clock, &vm.results, &mut failures);
        for line in &vm.captured {
            let mut parts = line.splitn(3, ' ');
            let (kind, key, value) = (
                parts.next().unwrap_or(""),
                parts.next().unwrap_or(""),
                parts.next().unwrap_or(""),
            );
            if kind == "browser" && (key == "ready" || key.starts_with("SHOT"))
                || kind == "chromium:"
                || kind == "mutant"
            {
                continue;
            }
            let key = if key == "DONE" {
                "DONE".to_string()
            } else {
                format!("{kind} {key}")
            };
            *seen
                .entry(key)
                .or_default()
                .entry(value.to_string())
                .or_default() += 1;
        }
        if reference.is_none() {
            reference = Some(vm.results.clone());
            print_results(&vm.results);
        }
        restores.push(restore.as_secs_f64() * 1e3);
        totals.push((
            vm.ready_at.unwrap_or_default().as_secs_f64() * 1e3,
            total.as_secs_f64() * 1e3,
        ));
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    };
    let mut ready: Vec<f64> = totals.iter().map(|t| t.0).collect();
    let mut total: Vec<f64> = totals.iter().map(|t| t.1).collect();
    let max_ready = ready.iter().cloned().fold(0.0, f64::max);
    println!(
        "worlds n={} clock={} process_setup={:.1} ms restore_median={:.3} ms ready_median={:.3} ms ready_max={:.3} ms world_total_median={:.1} ms all={:.1} ms",
        totals.len(),
        if clock == Clock::Jump { "jump" } else { "real" },
        first_setup.as_secs_f64() * 1e3,
        median(&mut restores),
        median(&mut ready),
        max_ready,
        median(&mut total),
        process_start.elapsed().as_secs_f64() * 1e3
    );
    if !seen.is_empty() {
        println!("value across worlds                 | distinct | most common (count)");
        for (key, values) in &seen {
            let (top, count) = values.iter().max_by_key(|v| v.1).unwrap();
            println!("{key:<35} | {:>8} | {top} ({count})", values.len());
        }
        for key in ["browser VERDICT", "shot end", "shot mid_set"] {
            let Some(v) = seen.get(key) else { continue };
            if v.len() > 1 {
                failures.push(format!(
                    "{key} differs between worlds: {:?}",
                    v.keys().collect::<Vec<_>>()
                ));
            }
            if key == "browser VERDICT" && !v.contains_key("pass") {
                failures.push(format!(
                    "{key} is not pass: {:?}",
                    v.keys().collect::<Vec<_>>()
                ));
            }
        }
    }
    if let Some((save, path)) = &baseline {
        let keys = ["browser VERDICT", "shot end", "shot mid_set"];
        let top = |k: &str| {
            seen.get(k)
                .and_then(|v| v.iter().max_by_key(|e| e.1))
                .map(|e| e.0.clone())
        };
        if *save {
            let text: String = keys
                .iter()
                .map(|k| format!("{k}\t{}\n", top(k).unwrap_or_default()))
                .collect();
            std::fs::write(path, text).expect("write baseline");
            println!("baseline saved to {}", path.display());
        } else {
            for line in std::fs::read_to_string(path)
                .expect("read baseline")
                .lines()
            {
                let (k, want) = line.split_once('\t').unwrap();
                match top(k) {
                    Some(got) if got == want => println!("baseline {k}: same"),
                    Some(got) => failures.push(format!(
                        "{k} differs from baseline: {got} instead of {want}"
                    )),
                    None => failures.push(format!("{k} missing (baseline {want})")),
                }
            }
        }
    }
    let limit: f64 = std::env::var("GLIMPSE_READY_LIMIT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5.0);
    if max_ready >= limit {
        failures.push(format!(
            "a world took {max_ready:.3} ms to reach ready (limit {limit} ms)"
        ));
    }
    finish(Ok("all worlds done"), failures)
}

fn layer(args: &[String]) -> ExitCode {
    let parent = PathBuf::from(&args[0]);
    let child = PathBuf::from(&args[1]);
    let clock = parse_clock(&args[2]);
    let commands: VecDeque<(u64, String)> = args[3..].iter().map(|a| parse_cmd(a)).collect();
    let started = Instant::now();
    let (cpu, gic) = read_state(&parent);
    use_snapshot_ram(&parent);
    let mut vm = Vm::<Platform>::new(map_snapshot(&parent), clock, started);
    vm.set_cpu_state(&cpu);
    vm.gic = gic;
    vm.snapshot_after = commands.len();
    vm.commands = commands;
    vm.parent = Some(parent.clone());
    vm.snapshot_to = Some(child);
    vm.put_files = tree::load_manifests(&parent.join("files.tsv"));
    let result = vm.run();
    print_results(&vm.results);
    println!(
        "layer total={:.1} ms exits={}",
        started.elapsed().as_secs_f64() * 1e3,
        vm.stats.exits
    );
    for line in &vm.captured {
        if line.starts_with("error") || line.starts_with("put") || line.starts_with("treehash") {
            println!("guest: {line}");
        }
    }
    let mut failures = Vec::new();
    check(clock, &vm.results, &mut failures);
    if vm.results.iter().any(|r| r.1 == FAILED)
        || vm.captured.iter().any(|l| l == "put translate failed")
    {
        failures.push("a layer command failed".into());
    }
    finish(result, failures)
}

fn parse_forward(spec: &str) -> (Option<String>, u16, u16) {
    let (env, ports) = match spec.split_once('=') {
        Some((k, v)) => (Some(k.to_string()), v),
        None => (None, spec),
    };
    let (h, g) = ports
        .split_once(':')
        .expect("forward must be [ENV=]HOST_PORT:GUEST_PORT");
    (
        env,
        h.parse().expect("host port"),
        g.parse().expect("guest port"),
    )
}

fn cdp_cmd(args: &[String]) -> ExitCode {
    let dir = PathBuf::from(&args[0]);
    let clock = parse_clock(&args[1]);
    let mut port: u16 = 0;
    let mut forwards: Vec<(Option<String>, u16, u16)> = Vec::new();
    let mut cwd: Option<PathBuf> = None;
    let mut idle_timeout: Option<Duration> = None;
    let mut wait_cap = Duration::from_secs(300);
    let mut child_cmd: Option<Vec<String>> = None;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--port" => {
                port = args[i + 1].parse().expect("--port");
                i += 2;
            }
            "--forward" => {
                forwards.push(parse_forward(&args[i + 1]));
                i += 2;
            }
            "--cwd" => {
                cwd = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--idle-timeout" => {
                let s: u64 = args[i + 1].parse().expect("--idle-timeout");
                idle_timeout = (s > 0).then(|| Duration::from_secs(s));
                i += 2;
            }
            "--wait-cap" => {
                let s: u64 = args[i + 1].parse().expect("--wait-cap");
                wait_cap = Duration::from_secs(s);
                i += 2;
            }
            "--" => {
                if i + 1 < args.len() {
                    child_cmd = Some(args[i + 1..].to_vec());
                }
                break;
            }
            other => panic!("unknown cdp flag {other}"),
        }
    }
    if child_cmd.is_none() && idle_timeout.is_none() {
        idle_timeout = Some(Duration::from_secs(30));
    }

    let started = Instant::now();
    let (cpu, gic) = read_state(&dir);
    use_snapshot_ram(&dir);
    let mut vm = Vm::<Platform>::new(map_snapshot(&dir), clock, started);
    vm.quiet = std::env::var_os("GLIMPSE_GUEST_LOG").is_none();
    vm.set_cpu_state(&cpu);
    vm.gic = gic;
    vm.put_files = tree::load_manifests(&dir.join("files.tsv"));

    let bridge = cdp::Bridge::new(wait_cap, idle_timeout);
    let guest_start = vm.guest_now();
    let mut cdp_state = CdpState {
        bridge: std::sync::Arc::clone(&bridge),
        tx_len: 0,
        guest_ready: false,
        stop_on_ready: true,
        handshake_deadline: guest_start.saturating_add(vm.freq.saturating_mul(2)),
    };
    vm.commands.push_back((CDP, String::new()));
    let handshake = vm.run_cdp(Duration::from_secs(5), &mut cdp_state);
    if !cdp_state.guest_ready {
        let msg = match handshake {
            Err(e) => e,
            Ok(_) => {
                "snapshot guest-init does not support CDP (rebuild snapshot with current guest-init)"
                    .into()
            }
        };
        eprintln!("FAIL: {msg}");
        return ExitCode::from(2);
    }
    if let Err(e) = handshake {
        eprintln!("FAIL: {e}");
        return ExitCode::FAILURE;
    }

    let cdp_port =
        cdp::start_server(std::sync::Arc::clone(&bridge), port).expect("bind CDP server");
    let cdp_url = format!("http://127.0.0.1:{cdp_port}");
    println!("GLIMPSE_CDP_URL={cdp_url}");
    let mut child_env: Vec<(String, String)> = vec![("GLIMPSE_CDP_URL".into(), cdp_url)];
    for (env_name, host_p, guest_p) in forwards {
        let actual = cdp::start_forwarder(std::sync::Arc::clone(&bridge), host_p, guest_p)
            .expect("bind forwarder");
        let url = format!("http://127.0.0.1:{actual}");
        if let Some(name) = env_name {
            println!("{name}={url}");
            child_env.push((name, url));
        }
    }
    let _ = std::io::stdout().flush();

    let child_handle = child_cmd.map(|cmd_args| {
        let mut c = std::process::Command::new(&cmd_args[0]);
        c.args(&cmd_args[1..]).envs(child_env.iter().cloned());
        if let Some(d) = &cwd {
            c.current_dir(d);
        }
        let mut child = c.spawn().expect("spawn cdp client command");
        let b = std::sync::Arc::clone(&bridge);
        std::thread::spawn(move || {
            let deadline = Instant::now() + wait_cap;
            let code = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break status.code().unwrap_or(1),
                    Ok(None) => {
                        if Instant::now() >= deadline || b.is_closed() {
                            let _ = child.kill();
                            let _ = child.wait();
                            break 124;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break 1,
                }
            };
            b.shutdown();
            code
        })
    });

    cdp_state.stop_on_ready = false;
    let result = vm.run_cdp(wait_cap, &mut cdp_state);
    bridge.shutdown();
    let wall = started.elapsed().as_secs_f64();
    let guest_s = vm.guest_now().saturating_sub(guest_start) as f64 / vm.freq as f64;
    let speed = if wall > 0.0 { guest_s / wall } else { 0.0 };
    println!(
        "cdp clock={} wall={wall:.2} s guest={guest_s:.2} s speed={speed:.1}x exits={} jumps={}",
        if clock == Clock::Jump { "jump" } else { "real" },
        vm.stats.exits,
        vm.stats.jumps
    );

    if let Some(handle) = child_handle {
        let code = handle.join().unwrap_or(1);
        if !cdp_state.guest_ready {
            let msg = match result {
                Err(e) => e,
                Ok(_) => "snapshot guest-init does not support CDP (rebuild snapshot with current guest-init)".into(),
            };
            eprintln!("FAIL: {msg}");
            return ExitCode::from(2);
        }
        if let Err(e) = result {
            eprintln!("FAIL: {e}");
            return ExitCode::FAILURE;
        }
        return ExitCode::from(code as u8);
    }
    if !cdp_state.guest_ready {
        let msg = match result {
            Err(e) => e,
            Ok(_) => "snapshot guest-init does not support CDP (rebuild snapshot with current guest-init)".into(),
        };
        eprintln!("FAIL: {msg}");
        return ExitCode::from(2);
    }
    let mut failures = Vec::new();
    check(clock, &vm.results, &mut failures);
    finish(result, failures)
}

fn finish(result: Result<&'static str, String>, failures: Vec<String>) -> ExitCode {
    match result {
        Ok(why) => {
            println!("stopped: {why}");
            for f in &failures {
                println!("FAIL: {f}");
            }
            if failures.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            println!("FAIL: {e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("boot") if args.len() >= 5 => boot(&args[2..]),
        Some("worlds") if args.len() >= 5 => worlds(&args[2..]),
        Some("case") if args.len() >= 4 && args[2] == "run" => case_run(&args[3..]),
        Some("case") if args.len() >= 4 && args[2] == "lines" => case_lines(&args[3]),
        Some("case") if args.len() >= 4 && args[2] == "trie" => trie::run(&args[3..]),
        Some("layer") if args.len() >= 5 => layer(&args[2..]),
        Some("cdp") if args.len() >= 4 => cdp_cmd(&args[2..]),
        Some("treehash") if args.len() == 3 => {
            println!("treehash {:016x}", tree::tree_hash(Path::new(&args[2])));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: linux boot <kernel> <initrd> <jump|real> [--snapshot DIR] [ms ...]");
            eprintln!("       linux worlds <DIR> <jump|real> <count> [ms ...]");
            eprintln!("       linux case run <case.json> [--no-cache]");
            eprintln!("       linux case trie [--jobs N] <case.json> ...");
            eprintln!("       linux layer <parent DIR> <child DIR> <jump|real> [cmd ...]");
            eprintln!(
                "       linux cdp <DIR> <jump|real> [--port N] [--forward [ENV=]H:G] [--cwd DIR] [--idle-timeout S] [--wait-cap S] [-- cmd ...]"
            );
            eprintln!("       linux treehash <dir>");
            ExitCode::from(2)
        }
    }
}

struct Branch {
    obs: std::collections::BTreeMap<String, String>,
    console: Vec<String>,
    errors: Vec<String>,
    exits: u64,
    wakes: u64,
    guest_ms: f64,
    host_ms: f64,
    memory_hits: std::collections::BTreeMap<String, usize>,
}

fn count(hay: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let first = needle[0];
    let mut n = 0;
    let mut i = 0;
    while let Some(p) = hay[i..].iter().position(|&b| b == first) {
        let at = i + p;
        if hay[at..].starts_with(needle) {
            n += 1;
        }
        i = at + 1;
        if i + needle.len() > hay.len() {
            break;
        }
    }
    n
}

fn case_lines(path: &str) -> ExitCode {
    let parsed = std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| json::Json::parse(&t).map_err(|e| e.to_string()));
    match parsed
        .map_err(|e| vec![e])
        .and_then(|j| case::Case::from_json(&j))
    {
        Ok(c) => {
            for line in &c.branch_lines()[0].1 {
                if !line.starts_with("observe ") && !line.starts_with("shot ") && line != "offsite"
                {
                    println!("act:{line}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(errors) => {
            println!("invalid case {path}:");
            for e in errors {
                println!("  {e}");
            }
            ExitCode::from(2)
        }
    }
}

fn load_case(path: &str) -> Result<(case::Case, String), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("invalid case {path}: {e}"))?;
    let parsed = json::Json::parse(&text).map_err(|e| format!("invalid case {path}: {e}"))?;
    let c = case::Case::from_json(&parsed).map_err(|errors| {
        format!(
            "invalid case {path}:\n{}",
            errors
                .iter()
                .map(|e| format!("  {e}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    })?;
    Ok((c, sha256::hex(parsed.canonical().as_bytes())))
}

fn world_hash(path: &str, c: &case::Case) -> Result<String, (String, ExitCode)> {
    let dir = PathBuf::from(&c.snapshot);
    check_backend(&dir);
    let hash = std::fs::read_to_string(dir.join("world.txt"))
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if hash.is_empty() {
        return Err((
            format!(
                "invalid case {path}: snapshot {} has no world.txt",
                dir.display()
            ),
            ExitCode::from(2),
        ));
    }
    if let Some(pin) = &c.world_hash
        && *pin != hash
    {
        return Err((
            format!("world changed: case pins {pin}, snapshot is {hash}"),
            ExitCode::FAILURE,
        ));
    }
    Ok(hash)
}

fn branch_of<B: Backend>(
    vm: &Vm<B>,
    result: Result<&'static str, String>,
    lines: &[String],
    needles: &[String],
    host_ms: f64,
) -> Branch {
    let mut b = Branch {
        obs: Default::default(),
        console: Vec::new(),
        errors: Vec::new(),
        exits: vm.stats.exits,
        wakes: vm.stats.jumps,
        guest_ms: vm
            .results
            .iter()
            .filter(|r| r.1 != FAILED)
            .map(|r| r.1 as f64 / 1e6)
            .sum(),
        host_ms,
        memory_hits: Default::default(),
    };
    if let Err(e) = result {
        b.errors.push(e);
    }
    if vm.results.len() != lines.len() {
        b.errors.push(format!(
            "{} of {} actions ran",
            vm.results.len(),
            lines.len()
        ));
    }
    for (line, r) in lines.iter().zip(&vm.results) {
        if r.1 == FAILED {
            b.errors.push(format!("action failed: {line}"));
        }
    }
    for l in &vm.captured {
        if let Some(rest) = l.strip_prefix("obs ") {
            let (k, v) = rest.split_once(' ').unwrap_or((rest, ""));
            b.obs.insert(k.to_string(), v.to_string());
        } else if let Some(rest) = l.strip_prefix("console ") {
            b.console.push(rest.to_string());
        } else if l.starts_with("missing ") || l.starts_with("error ") {
            b.errors.push(l.clone());
        }
    }
    let ram = unsafe { std::slice::from_raw_parts(vm.ram, ram_size()) };
    for needle in needles {
        let latin1 = count(ram, needle.as_bytes());
        let utf16: Vec<u8> = needle
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        b.memory_hits
            .insert(needle.clone(), latin1 + count(ram, &utf16));
    }
    b
}

fn case_report(
    c: &case::Case,
    case_hash: &str,
    world_hash: &str,
    branches: &[(String, Branch)],
) -> (String, bool) {
    let mut report = String::new();
    report.push_str(&format!("case {} sha256:{}\n", c.name, case_hash));
    report.push_str(&format!("world {} {}\n", c.snapshot, world_hash));
    report.push_str(&format!(
        "seed {} (recorded; not yet applied to snapshot worlds)\n",
        c.seed
    ));
    for (name, b) in branches {
        report.push_str(&format!(
            "branch {name}: host {:.1} ms, guest {:.1} ms, exits {}, wakes {}\n",
            b.host_ms, b.guest_ms, b.exits, b.wakes
        ));
        for e in &b.errors {
            report.push_str(&format!("  error: {e}\n"));
        }
    }
    let mut pass = branches.iter().all(|(_, b)| b.errors.is_empty());
    for p in &c.properties {
        let (ok, line) = p.check(
            &branches
                .iter()
                .map(|(n, b)| (n.as_str(), b))
                .collect::<Vec<_>>(),
        );
        pass &= ok;
        report.push_str(&format!("{} {line}\n", if ok { "PASS" } else { "FAIL" }));
    }
    report.push_str(&format!("verdict {}\n", if pass { "pass" } else { "fail" }));
    (report, pass)
}

fn case_run(args: &[String]) -> ExitCode {
    let path = &args[0];
    let no_cache = args.iter().any(|a| a == "--no-cache");
    let (c, case_hash) = match load_case(path) {
        Ok(x) => x,
        Err(e) => {
            println!("{e}");
            return ExitCode::from(2);
        }
    };
    let world_hash = match world_hash(path, &c) {
        Ok(h) => h,
        Err((e, code)) => {
            println!("{e}");
            return code;
        }
    };
    let dir = PathBuf::from(&c.snapshot);
    let key = format!("{}-{}", &case_hash[..16], &world_hash[7..23]);
    let cache = PathBuf::from("target/results").join(format!("{key}.txt"));
    if !no_cache && let Ok(prev) = std::fs::read_to_string(&cache) {
        print!("{prev}");
        println!("(cached: {})", cache.display());
        return if prev.contains("\nverdict pass") {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    let process_start = Instant::now();
    let (cpu, gic) = read_state(&dir);
    use_snapshot_ram(&dir);
    let mut vm = Vm::<Platform>::new(map_snapshot(&dir), Clock::Jump, process_start);
    vm.quiet = std::env::var_os("GLIMPSE_GUEST_LOG").is_none();

    let mut branches: Vec<(String, Branch)> = Vec::new();
    for (i, (name, lines)) in c.branch_lines().into_iter().enumerate() {
        let t0 = Instant::now();
        if i > 0 {
            vm.cpu.unmap_ram(RAM_BASE, ram_size());
            unsafe { os::munmap(vm.ram.cast(), ram_size()) };
            vm.ram = map_snapshot(&dir);
            vm.cpu.map_ram(vm.ram, RAM_BASE, ram_size());
        }
        vm.set_cpu_state(&cpu);
        vm.gic = gic::Gic::load(&gic.save());
        vm.commands = lines.iter().map(|l| (ACTION, l.clone())).collect();
        vm.results.clear();
        vm.captured.clear();
        vm.done = false;
        vm.stats = Stats::default();
        let result = vm.run();
        let b = branch_of(
            &vm,
            result,
            &lines,
            &c.memory_needles(&name),
            t0.elapsed().as_secs_f64() * 1e3,
        );
        branches.push((name, b));
    }

    let (report, pass) = case_report(&c, &case_hash, &world_hash, &branches);
    print!("{report}");
    println!(
        "ran in {:.1} ms",
        process_start.elapsed().as_secs_f64() * 1e3
    );
    let _ = std::fs::create_dir_all("target/results");
    let _ = std::fs::write(&cache, &report);
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_runs_coalesce_consecutive_chunks() {
        assert_eq!(
            chunk_runs([1, 4, 5, 6, 7, 10, 11, 13, 14, 15]),
            vec![(1, 1), (4, 4), (10, 2), (13, 3)]
        );
        assert_eq!(chunk_runs([]), vec![]);
        assert_eq!(chunk_runs(0..4), vec![(0, 4)]);
        assert_eq!(chunk_runs([3, 5, 7]), vec![(3, 1), (5, 1), (7, 1)]);
    }

    #[test]
    fn coalesced_writes_match_per_chunk_writes() {
        let n = 16;
        let mut words = vec![0u64; n * CHUNK / 8];
        let nonzero = [1usize, 4, 5, 6, 7, 10, 11, 13, 14, 15];
        for &k in &nonzero {
            let base = k * CHUNK / 8;
            words[base] = (k as u64).wrapping_mul(0x1234_5678_9abc_def1) ^ 0xa5a5_5a5a_f0f0_0f0f;
            words[base + CHUNK / 8 - 1] = 0xdead_beef_0000_0000 | k as u64;
        }
        let ram: &[u8] = unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), n * CHUNK) };
        let tmp = std::env::temp_dir().join(format!("glimpse-runs-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).expect("temp dir");
        let one = std::fs::File::create(tmp.join("one.raw")).expect("one.raw");
        one.set_len(ram.len() as u64).expect("set_len");
        for &k in &nonzero {
            one.write_all_at(&ram[k * CHUNK..(k + 1) * CHUNK], (k * CHUNK) as u64)
                .expect("write");
        }
        let runs = std::fs::File::create(tmp.join("runs.raw")).expect("runs.raw");
        runs.set_len(ram.len() as u64).expect("set_len");
        let hashes: Vec<u64> = ram
            .chunks(CHUNK)
            .enumerate()
            .map(|(k, c)| chunk_hash(k, c))
            .collect();
        let written = write_runs(&runs, ram, (0..n).filter(|&k| hashes[k] != 0));
        assert_eq!(written, nonzero.len());
        assert_eq!(
            std::fs::read(tmp.join("runs.raw")).unwrap(),
            std::fs::read(tmp.join("one.raw")).unwrap()
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    struct FakeBackend {
        freq: u64,
        counter: u64,
        deadline_delta: u64,
    }

    impl Backend for FakeBackend {
        const ID: &'static str = "fake";
        fn new() -> Self {
            Self {
                freq: 24_000_000,
                counter: 1_000_000,
                deadline_delta: 4_800_000,
            }
        }
        fn map_ram(&mut self, _host: *mut u8, _guest: u64, _size: usize) {}
        fn unmap_ram(&mut self, _guest: u64, _size: usize) {}
        fn reg(&self, _r: u32) -> u64 {
            0
        }
        fn set_reg(&mut self, _r: u32, _v: u64) {}
        fn sys_reg(&self, id: u16) -> Option<u64> {
            match id {
                SYS_REG_CNTV_CTL_EL0 => Some(0b01),
                SYS_REG_CNTV_CVAL_EL0 => Some(self.counter.saturating_add(self.deadline_delta)),
                _ => None,
            }
        }
        fn set_sys_reg(&mut self, _id: u16, _v: u64) -> bool {
            false
        }
        fn simd(&self, _r: u32) -> u128 {
            0
        }
        fn set_simd(&mut self, _r: u32, _q: u128) {}
        fn counter_freq(&self) -> u64 {
            self.freq
        }
        fn guest_counter(&self) -> u64 {
            self.counter
        }
        fn set_guest_counter(&mut self, ticks: u64) {
            self.counter = ticks;
        }
        fn timer_masked(&self) -> bool {
            false
        }
        fn set_timer_masked(&mut self, _masked: bool) {}
        fn set_irq(&mut self, _level: bool) {}
        fn run(&mut self) -> Exit {
            Exit::Canceled
        }
        fn complete(&mut self, _value: u64) {}
        fn destroy(&mut self) {}
    }

    #[test]
    fn clock_warp_advances_in_idle_steps_in_jump_mode() {
        let mut vm = Vm::<FakeBackend>::new(std::ptr::null_mut(), Clock::Jump, Instant::now());
        let start = vm.guest_now();

        vm.dev_write(DEV_WARP, 7_200_000);
        assert_eq!(vm.guest_now(), start);
        assert_eq!(vm.stats.jumps, 0);

        for _ in 0..120 {
            vm.idle();
        }
        let expected_ticks = 7_200 * 24_000_000;
        assert_eq!(vm.guest_now(), start + expected_ticks);
        assert_eq!(vm.stats.jumps, 120);
        assert_eq!(vm.stats.skipped_ticks, expected_ticks);
        assert_eq!(vm.warp_until, 0);

        vm.idle();
        assert_eq!(vm.guest_now(), start + expected_ticks + 4_800_000);
    }

    #[test]
    fn clock_warp_cancel_and_real_mode_are_safe() {
        let mut vm = Vm::<FakeBackend>::new(std::ptr::null_mut(), Clock::Jump, Instant::now());
        let start = vm.guest_now();
        vm.dev_write(DEV_WARP, 7_200_000);
        vm.idle();
        assert_eq!(vm.guest_now(), start + 60 * 24_000_000);
        vm.dev_write(DEV_WARP, 0);
        assert_eq!(vm.warp_until, 0);
        vm.idle();
        assert_eq!(vm.guest_now(), start + 60 * 24_000_000 + 4_800_000);

        let mut real = Vm::<FakeBackend>::new(std::ptr::null_mut(), Clock::Real, Instant::now());
        let real_start = real.guest_now();
        real.dev_write(DEV_WARP, 7_200_000);
        assert_eq!(real.warp_until, 0);
        assert_eq!(real.guest_now(), real_start);
    }

    #[test]
    fn set_cpu_state_clears_armed_clock_warp() {
        let mut vm = Vm::<FakeBackend>::new(std::ptr::null_mut(), Clock::Jump, Instant::now());
        let saved = vm.cpu_state();
        vm.dev_write(DEV_WARP, 7_200_000);
        assert_ne!(vm.warp_until, 0);
        vm.set_cpu_state(&saved);
        assert_eq!(vm.warp_until, 0);
    }

    struct StallBackend;

    impl Backend for StallBackend {
        const ID: &'static str = "stall";
        fn new() -> Self {
            StallBackend
        }
        fn map_ram(&mut self, _host: *mut u8, _guest: u64, _size: usize) {}
        fn unmap_ram(&mut self, _guest: u64, _size: usize) {}
        fn reg(&self, _r: u32) -> u64 {
            0
        }
        fn set_reg(&mut self, _r: u32, _v: u64) {}
        fn sys_reg(&self, _id: u16) -> Option<u64> {
            None
        }
        fn set_sys_reg(&mut self, _id: u16, _v: u64) -> bool {
            true
        }
        fn simd(&self, _r: u32) -> u128 {
            0
        }
        fn set_simd(&mut self, _r: u32, _q: u128) {}
        fn counter_freq(&self) -> u64 {
            24_000_000
        }
        fn guest_counter(&self) -> u64 {
            0
        }
        fn set_guest_counter(&mut self, _ticks: u64) {}
        fn timer_masked(&self) -> bool {
            false
        }
        fn set_timer_masked(&mut self, _masked: bool) {}
        fn set_irq(&mut self, _level: bool) {}
        fn run(&mut self) -> Exit {
            std::thread::sleep(Duration::from_millis(2));
            Exit::Canceled
        }
        fn complete(&mut self, _value: u64) {}
        fn destroy(&mut self) {}
    }

    #[test]
    fn vm_run_times_out_when_deadline_expires() {
        let mut vm = Vm::<StallBackend>::new(std::ptr::null_mut(), Clock::Jump, Instant::now());
        let t0 = Instant::now();
        let res = vm.run_with_timeout(Duration::from_millis(20));
        assert_eq!(res, Err("VM run timed out".into()));
        assert!(t0.elapsed() < Duration::from_secs(1));
    }

    struct CdpMmioBackend {
        ram: *mut u8,
        guest_ticks: u64,
        cval: u64,
        step: usize,
        rx_len: usize,
        tx_len: usize,
        resets: usize,
        replies: usize,
        ready_sent: bool,
    }

    impl Backend for CdpMmioBackend {
        const ID: &'static str = "cdp-mmio-test";
        fn new() -> Self {
            CdpMmioBackend {
                ram: std::ptr::null_mut(),
                guest_ticks: 0,
                cval: 240_000,
                step: 0,
                rx_len: 0,
                tx_len: 0,
                resets: 0,
                replies: 0,
                ready_sent: false,
            }
        }
        fn map_ram(&mut self, host: *mut u8, _guest: u64, _size: usize) {
            self.ram = host;
        }
        fn unmap_ram(&mut self, _guest: u64, _size: usize) {}
        fn reg(&self, _r: u32) -> u64 {
            0
        }
        fn set_reg(&mut self, _r: u32, _v: u64) {}
        fn sys_reg(&self, id: u16) -> Option<u64> {
            match id {
                SYS_REG_TCR_EL1 => Some(25),
                SYS_REG_TTBR0_EL1 => Some(RAM_BASE + 0x1000),
                SYS_REG_TTBR1_EL1 => Some(0),
                SYS_REG_CNTV_CTL_EL0 => Some(1),
                SYS_REG_CNTV_CVAL_EL0 => Some(self.cval),
                _ => None,
            }
        }
        fn set_sys_reg(&mut self, _id: u16, _v: u64) -> bool {
            true
        }
        fn simd(&self, _r: u32) -> u128 {
            0
        }
        fn set_simd(&mut self, _r: u32, _q: u128) {}
        fn counter_freq(&self) -> u64 {
            24_000_000
        }
        fn guest_counter(&self) -> u64 {
            self.guest_ticks
        }
        fn set_guest_counter(&mut self, ticks: u64) {
            self.guest_ticks = ticks;
        }
        fn timer_masked(&self) -> bool {
            false
        }
        fn set_timer_masked(&mut self, _masked: bool) {}
        fn set_irq(&mut self, _level: bool) {}
        fn run(&mut self) -> Exit {
            if !self.ready_sent {
                return Exit::Mmio {
                    addr: DEV + 0x50,
                    size: 8,
                    write: Some(cdp::CDP_READY),
                };
            }
            match self.step {
                0 => Exit::Mmio {
                    addr: DEV + 0x50,
                    size: 8,
                    write: None,
                },
                1 => Exit::Mmio {
                    addr: DEV + 0x58,
                    size: 8,
                    write: Some(0x0000),
                },
                2 => Exit::Mmio {
                    addr: DEV + 0x60,
                    size: 8,
                    write: Some(self.tx_len as u64),
                },
                3 => Exit::Mmio {
                    addr: DEV + 0x68,
                    size: 8,
                    write: Some(0x1000),
                },
                4 => {
                    self.cval = self.guest_ticks + 240_000;
                    self.step = 0;
                    Exit::Idle
                }
                _ => Exit::Mmio {
                    addr: DEV,
                    size: 8,
                    write: None,
                },
            }
        }
        fn complete(&mut self, value: u64) {
            if !self.ready_sent {
                self.ready_sent = true;
                return;
            }
            match self.step {
                0 => {
                    if value == cdp::CDP_EOF {
                        self.step = 5;
                    } else if value == 0 {
                        self.step = 4;
                    } else {
                        self.rx_len = value as usize;
                        self.step = 1;
                    }
                }
                1 => {
                    let rx =
                        unsafe { std::slice::from_raw_parts(self.ram.add(0x4000), self.rx_len) };
                    if rx[0] == 3 {
                        self.resets += 1;
                        self.tx_len = 1;
                        unsafe {
                            *self.ram.add(0x5000) = 3;
                        }
                        self.step = 2;
                    } else if rx[0] == 0 {
                        let req = std::str::from_utf8(&rx[1..]).unwrap_or("");
                        let id = if req.contains("\"id\":1") { 1 } else { 2 };
                        let reply = format!(
                            "{{\"id\":{id},\"result\":{{\"product\":\"HeadlessChrome/test\"}}}}"
                        );
                        let mut frame = Vec::with_capacity(1 + reply.len());
                        frame.push(0);
                        frame.extend_from_slice(reply.as_bytes());
                        self.tx_len = frame.len();
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                frame.as_ptr(),
                                self.ram.add(0x5000),
                                frame.len(),
                            );
                        }
                        self.replies += 1;
                        self.step = 2;
                    } else {
                        self.step = 0;
                    }
                }
                2 => self.step = 3,
                3 => self.step = 0,
                _ => {}
            }
        }
        fn destroy(&mut self) {}
    }

    #[test]
    fn cdp_mmio_bridge_handles_two_connections_and_reset() {
        use std::io::{BufRead, BufReader, Read};
        use std::net::TcpStream;

        let mut mem = vec![0u8; 64 * 1024];
        let write_pte = |buf: &mut [u8], off: usize, val: u64| {
            buf[off..off + 8].copy_from_slice(&val.to_le_bytes());
        };
        write_pte(&mut mem, 0x1000, (RAM_BASE + 0x2000) | 3);
        write_pte(&mut mem, 0x2000, (RAM_BASE + 0x3000) | 3);
        write_pte(&mut mem, 0x3000, (RAM_BASE + 0x4000) | 3);
        write_pte(&mut mem, 0x3008, (RAM_BASE + 0x5000) | 3);

        let bridge = cdp::Bridge::new(Duration::from_secs(10), None);
        let port = cdp::start_server(std::sync::Arc::clone(&bridge), 0).unwrap();

        let client_bridge = std::sync::Arc::clone(&bridge);
        let client = std::thread::spawn(move || {
            for id in [1u32, 2u32] {
                let mut ws = TcpStream::connect(("127.0.0.1", port)).unwrap();
                ws.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let req = format!(
                    "GET /devtools/browser/glimpse HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
                );
                ws.write_all(req.as_bytes()).unwrap();
                let mut reader = BufReader::new(ws);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("HTTP/1.1 101 "));
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                }
                let payload = format!("{{\"id\":{id},\"method\":\"Browser.getVersion\"}}");
                let mut frame = vec![0x81, 0x80 | payload.len() as u8, 1, 2, 3, 4];
                for (i, b) in payload.bytes().enumerate() {
                    frame.push(b ^ [1, 2, 3, 4][i & 3]);
                }
                reader.get_mut().write_all(&frame).unwrap();
                let mut hdr = [0u8; 2];
                reader.read_exact(&mut hdr).unwrap();
                let len = (hdr[1] & 0x7f) as usize;
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).unwrap();
                let text = String::from_utf8(body).unwrap();
                assert!(text.contains("\"product\":\"HeadlessChrome/test\""));
                reader
                    .get_mut()
                    .write_all(&[0x88, 0x80, 0, 0, 0, 0])
                    .unwrap();
            }
            client_bridge.shutdown();
        });

        let mut vm = Vm::<CdpMmioBackend>::new(mem.as_mut_ptr(), Clock::Jump, Instant::now());
        let mut cdp_state = CdpState {
            bridge: std::sync::Arc::clone(&bridge),
            tx_len: 0,
            guest_ready: false,
            stop_on_ready: false,
            handshake_deadline: vm.freq * 2,
        };
        let res = vm.run_cdp(Duration::from_secs(5), &mut cdp_state);
        client.join().unwrap();
        assert_eq!(res, Ok("journey done"));
        assert!(cdp_state.guest_ready);
        assert_eq!(vm.cpu.replies, 2);
        assert!(vm.cpu.resets >= 1);
    }

    struct PreCdpGuestBackend {
        guest_ticks: u64,
        cval: u64,
        idle_exits: usize,
    }

    impl Backend for PreCdpGuestBackend {
        const ID: &'static str = "pre-cdp-test";
        fn new() -> Self {
            PreCdpGuestBackend {
                guest_ticks: 0,
                cval: 24_000_000,
                idle_exits: 0,
            }
        }
        fn map_ram(&mut self, _host: *mut u8, _guest: u64, _size: usize) {}
        fn unmap_ram(&mut self, _guest: u64, _size: usize) {}
        fn reg(&self, _r: u32) -> u64 {
            0
        }
        fn set_reg(&mut self, _r: u32, _v: u64) {}
        fn sys_reg(&self, id: u16) -> Option<u64> {
            match id {
                SYS_REG_CNTV_CTL_EL0 => Some(1),
                SYS_REG_CNTV_CVAL_EL0 => Some(self.cval),
                _ => None,
            }
        }
        fn set_sys_reg(&mut self, _id: u16, _v: u64) -> bool {
            true
        }
        fn simd(&self, _r: u32) -> u128 {
            0
        }
        fn set_simd(&mut self, _r: u32, _q: u128) {}
        fn counter_freq(&self) -> u64 {
            24_000_000
        }
        fn guest_counter(&self) -> u64 {
            self.guest_ticks
        }
        fn set_guest_counter(&mut self, ticks: u64) {
            self.guest_ticks = ticks;
        }
        fn timer_masked(&self) -> bool {
            false
        }
        fn set_timer_masked(&mut self, _masked: bool) {}
        fn set_irq(&mut self, _level: bool) {}
        fn run(&mut self) -> Exit {
            self.idle_exits += 1;
            self.cval = self.guest_ticks + 24_000_000;
            Exit::Idle
        }
        fn complete(&mut self, _value: u64) {}
        fn destroy(&mut self) {}
    }

    #[test]
    fn cdp_rejects_snapshot_without_guest_cdp_support() {
        let bridge = cdp::Bridge::new(Duration::from_secs(10), None);
        let mut vm =
            Vm::<PreCdpGuestBackend>::new(std::ptr::null_mut(), Clock::Jump, Instant::now());
        let mut cdp_state = CdpState {
            bridge,
            tx_len: 0,
            guest_ready: false,
            stop_on_ready: true,
            handshake_deadline: vm.freq * 2,
        };
        let res = vm.run_cdp(Duration::from_secs(5), &mut cdp_state);
        assert!(
            res.as_ref()
                .is_err_and(|e| e.contains("does not support CDP")),
            "expected pre-CDP snapshot error, got {res:?}"
        );
        assert!(!cdp_state.guest_ready);
        assert!(vm.cpu.idle_exits <= 3);
    }

    #[test]
    #[should_panic]
    fn parse_cmd_rejects_cdp_outside_cdp_subcommand() {
        let _ = parse_cmd("cdp");
    }
}
