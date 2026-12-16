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
#[path = "../gic.rs"]
mod gic;
#[path = "../json.rs"]
mod json;
#[path = "../memscan.rs"]
mod memscan;
#[path = "../sha256.rs"]
mod sha256;
#[path = "../sysregs.rs"]
mod sysregs;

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
#[cfg(all(test, not(target_os = "macos")))]
type Platform = tests::MockBackend;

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
    }
}

const RAM_BASE: u64 = 0x4000_0000;
const RAM_SIZE: usize = 2048 << 20;
const INITRD_OFFSET: u64 = 0x0800_0000;
const DTB_OFFSET: u64 = 0x0400_0000;
const GIC_DIST: u64 = 0x0800_0000;
const GIC_REDIST: u64 = 0x080a_0000;
const UART: u64 = 0x0900_0000;
const UART_SIZE: u64 = 0x1000;
const DEV: u64 = 0x0a00_0000;
const DEV_SIZE: u64 = 0x1000;
const DONE: u64 = u64::MAX;
const BROWSER: u64 = 1 << 62;
const LAUNCH: u64 = BROWSER | 1;
const RUN: u64 = BROWSER | 2;
const ACTION: u64 = BROWSER | 3;
const FAILED: u64 = u64::MAX - 1;
const CHUNK: usize = 0x4000;
const PROT_RW: i32 = 0x1 | 0x2;
const MAP_PRIVATE: i32 = 0x02;
const CPSR_EL1H_MASKED: u64 = 0x3c5;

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
    f.cells("reg", &[hi(RAM_BASE), lo(RAM_BASE), 0, RAM_SIZE as u32]);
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
    quiet: bool,
    captured: Vec<String>,
    reads: usize,
    snapshot_after: usize,
    trace: std::collections::BTreeMap<&'static str, (u64, f64)>,
}

impl<B: Backend> Vm<B> {
    fn new(ram: *mut u8, clock: Clock, started: Instant) -> Vm<B> {
        let mut cpu = B::new();
        cpu.map_ram(ram, RAM_BASE, RAM_SIZE);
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
            quiet: false,
            captured: Vec::new(),
            reads: 0,
            snapshot_after: 0,
            trace: Default::default(),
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
                self.stats.jumps += 1;
                self.stats.skipped_ticks += deadline - now;
                self.set_guest_now(deadline);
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
                self.arg = arg.into_bytes();
                c
            }
            None => {
                self.done = true;
                DONE
            }
        }
    }

    fn dev_write(&mut self, off: u64, v: u64) {
        if off == 8 {
            self.results.push((self.current, v));
        }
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
        loop {
            let line = self.gic.irq_line();
            self.cpu.set_irq(line);
            let t_run = Instant::now();
            let exit = self.cpu.run();
            let dt = t_run.elapsed().as_secs_f64() * 1e3;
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
                Exit::Idle => self.idle(),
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
                    let v = self.mmio(addr, size, write)?;
                    self.cpu.complete(v);
                    if self.done {
                        return Ok("journey done");
                    }
                }
                Exit::Error(e) => return Err(e),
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
        rejected
    }

    fn snapshot(&self, dir: &Path) {
        std::fs::create_dir_all(dir).expect("snapshot dir");
        let mem = std::fs::File::create(dir.join("mem.raw")).expect("mem.raw");
        mem.set_len(RAM_SIZE as u64).expect("set_len");
        let ram = unsafe { std::slice::from_raw_parts(self.ram, RAM_SIZE) };
        let mut state = self.cpu_state();
        let gic = self.gic.save();
        state.push(gic.len() as u64);
        state.extend(gic);
        let bytes: Vec<u8> = state.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut world = sha256::Sha256::new();
        world.update(B::ID.as_bytes());
        world.update(&bytes);
        let written = write_and_hash_ram(ram, &mut world, |buf, off| {
            mem.write_all_at(buf, off).expect("write mem");
        });
        std::fs::write(dir.join("world.txt"), format!("sha256:{}\n", world.hex()))
            .expect("world.txt");
        std::fs::write(dir.join("state.bin"), bytes).expect("state.bin");
        std::fs::write(dir.join("backend.txt"), format!("{}\n", B::ID)).expect("backend.txt");
        println!(
            "snapshot: {} of {} memory chunks are non-zero ({} MB)",
            written,
            RAM_SIZE / CHUNK,
            (written * CHUNK) >> 20
        );
    }
}

fn write_and_hash_ram(
    ram: &[u8],
    world: &mut sha256::Sha256,
    mut write_at: impl FnMut(&[u8], u64),
) -> usize {
    assert_eq!(ram.len() % CHUNK, 0);
    assert_eq!(ram.as_ptr() as usize % std::mem::align_of::<u64>(), 0);
    let mut written = 0usize;
    let mut run_start: Option<usize> = None;
    for (k, chunk) in ram.chunks(CHUNK).enumerate() {
        let words: &[u64] = unsafe { std::slice::from_raw_parts(chunk.as_ptr().cast(), CHUNK / 8) };
        if words.iter().any(|&w| w != 0) {
            let h = words
                .iter()
                .fold(k as u64 ^ 0x9e37_79b9_7f4a_7c15, |h, &w| {
                    (h ^ w).wrapping_mul(0x100_0000_01b3).rotate_left(29)
                });
            world.update(&h.to_le_bytes());
            written += 1;
            if run_start.is_none() {
                run_start = Some(k);
            }
        } else if let Some(start) = run_start.take() {
            write_at(&ram[start * CHUNK..k * CHUNK], (start * CHUNK) as u64);
        }
    }
    if let Some(start) = run_start {
        let end = ram.len() / CHUNK;
        write_at(&ram[start * CHUNK..end * CHUNK], (start * CHUNK) as u64);
    }
    written
}

fn map_snapshot(dir: &Path) -> *mut u8 {
    let f = std::fs::File::open(dir.join("mem.raw")).expect("open mem.raw");
    let p = unsafe {
        os::mmap(
            std::ptr::null_mut(),
            RAM_SIZE,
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
    let ram = unsafe { alloc_zeroed(Layout::from_size_align(RAM_SIZE, CHUNK).unwrap()) };
    let ram_slice = unsafe { std::slice::from_raw_parts_mut(ram, RAM_SIZE) };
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
    let mut vm = Vm::<Platform>::new(map_snapshot(&dir), clock, process_start);
    vm.quiet = true;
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
            vm.cpu.unmap_ram(RAM_BASE, RAM_SIZE);
            unsafe { os::munmap(vm.ram.cast(), RAM_SIZE) };
            vm.ram = map_snapshot(&dir);
            vm.cpu.map_ram(vm.ram, RAM_BASE, RAM_SIZE);
        }
        let rejected = vm.set_cpu_state(&cpu);
        if w == 0 && rejected > 0 {
            println!("note: {rejected} system registers were rejected on restore");
        }
        vm.gic = gic::Gic::load(&gic.save());
        vm.commands = commands.clone();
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
        _ => {
            eprintln!("usage: linux boot <kernel> <initrd> <jump|real> [--snapshot DIR] [ms ...]");
            eprintln!("       linux worlds <DIR> <jump|real> <count> [ms ...]");
            eprintln!("       linux case run <case.json> [--no-cache]");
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

#[cfg(test)]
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

fn case_run(args: &[String]) -> ExitCode {
    let path = &args[0];
    let no_cache = args.iter().any(|a| a == "--no-cache");
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            println!("invalid case {path}: {e}");
            return ExitCode::from(2);
        }
    };
    let parsed = match json::Json::parse(&text) {
        Ok(j) => j,
        Err(e) => {
            println!("invalid case {path}: {e}");
            return ExitCode::from(2);
        }
    };
    let c = match case::Case::from_json(&parsed) {
        Ok(c) => c,
        Err(errors) => {
            println!("invalid case {path}:");
            for e in errors {
                println!("  {e}");
            }
            return ExitCode::from(2);
        }
    };
    let case_hash = sha256::hex(parsed.canonical().as_bytes());
    let dir = PathBuf::from(&c.snapshot);
    check_backend(&dir);
    let world_hash = std::fs::read_to_string(dir.join("world.txt"))
        .unwrap_or_default()
        .trim()
        .to_string();
    if world_hash.is_empty() {
        println!(
            "invalid case {path}: snapshot {} has no world.txt",
            dir.display()
        );
        return ExitCode::from(2);
    }
    if let Some(pin) = &c.world_hash
        && *pin != world_hash
    {
        println!("world changed: case pins {pin}, snapshot is {world_hash}");
        return ExitCode::FAILURE;
    }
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
    let mut vm = Vm::<Platform>::new(map_snapshot(&dir), Clock::Jump, process_start);
    vm.quiet = true;

    let branch_specs = c.branch_lines();
    let mut all_needles = Vec::new();
    for (name, _) in &branch_specs {
        for n in c.memory_needles(name) {
            if !n.is_empty() {
                all_needles.push(n);
            }
        }
    }
    let snapshot_index = if all_needles.is_empty() {
        None
    } else {
        let f = std::fs::File::open(dir.join("mem.raw")).expect("open mem.raw");
        Some(memscan::SnapshotIndex::build(
            &f,
            RAM_SIZE,
            CHUNK,
            &all_needles,
        ))
    };

    let mut branches: Vec<(String, Branch)> = Vec::new();
    for (i, (name, lines)) in branch_specs.into_iter().enumerate() {
        let t0 = Instant::now();
        if i > 0 {
            vm.cpu.unmap_ram(RAM_BASE, RAM_SIZE);
            unsafe { os::munmap(vm.ram.cast(), RAM_SIZE) };
            vm.ram = map_snapshot(&dir);
            vm.cpu.map_ram(vm.ram, RAM_BASE, RAM_SIZE);
        }
        vm.set_cpu_state(&cpu);
        vm.gic = gic::Gic::load(&gic.save());
        vm.commands = lines.iter().map(|l| (ACTION, l.clone())).collect();
        vm.results.clear();
        vm.captured.clear();
        vm.done = false;
        vm.stats = Stats::default();
        let branch_needles = c.memory_needles(&name);
        let track_memory = branch_needles.iter().any(|n| !n.is_empty());
        if track_memory {
            vm.cpu.track_dirty(RAM_BASE, RAM_SIZE, CHUNK);
        }
        let result = vm.run();
        let dirty = if track_memory {
            vm.cpu.take_dirty()
        } else {
            Vec::new()
        };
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
            host_ms: t0.elapsed().as_secs_f64() * 1e3,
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
        if let Some(index) = &snapshot_index
            && track_memory
        {
            b.memory_hits = unsafe { index.count_branch(vm.ram, &dirty, &branch_needles) };
        } else {
            for needle in &branch_needles {
                b.memory_hits.insert(needle.clone(), 0);
            }
        }
        branches.push((name, b));
    }

    let mut report = String::new();
    report.push_str(&format!("case {} sha256:{}\n", c.name, case_hash));
    report.push_str(&format!("world {} {}\n", c.snapshot, world_hash));
    report.push_str(&format!(
        "seed {} (recorded; not yet applied to snapshot worlds)\n",
        c.seed
    ));
    for (name, b) in &branches {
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

    /// Simulated guest event for testing dirty-page tracking and exit-count invariance.
    enum MockStep {
        /// Guest writes bytes to `addr` (with optional ISV=0 simulating SIMD/multi-reg store).
        GuestWrite {
            addr: u64,
            bytes: Vec<u8>,
            isv: bool,
        },
        /// Guest reads `DEV` command register (0x0a00_0000), finishing when `DONE` is returned.
        DevRead,
    }

    pub struct MockBackend {
        host_ram: *mut u8,
        ram_guest: u64,
        ram_size: usize,
        dirty_guest: u64,
        dirty_size: usize,
        dirty_chunk: usize,
        dirty_bitmap: Option<Vec<u64>>,
        protect_calls: usize,
        write_faults: usize,
        pc: u64,
        steps: VecDeque<MockStep>,
    }

    impl Backend for MockBackend {
        const ID: &'static str = "mock-test";

        fn new() -> Self {
            MockBackend {
                host_ram: std::ptr::null_mut(),
                ram_guest: 0,
                ram_size: 0,
                dirty_guest: 0,
                dirty_size: 0,
                dirty_chunk: 0,
                dirty_bitmap: None,
                protect_calls: 0,
                write_faults: 0,
                pc: 0x1000,
                steps: VecDeque::new(),
            }
        }

        fn map_ram(&mut self, host: *mut u8, guest: u64, size: usize) {
            self.host_ram = host;
            self.ram_guest = guest;
            self.ram_size = size;
        }

        fn unmap_ram(&mut self, _guest: u64, _size: usize) {
            self.dirty_bitmap = None;
        }

        fn track_dirty(&mut self, guest: u64, size: usize, chunk_size: usize) {
            self.protect_calls += 1;
            self.dirty_guest = guest;
            self.dirty_size = size;
            self.dirty_chunk = chunk_size;
            self.dirty_bitmap = Some(vec![0u64; (size / chunk_size).div_ceil(64)]);
        }

        fn take_dirty(&mut self) -> Vec<u64> {
            self.dirty_bitmap.take().unwrap_or_default()
        }

        fn reg(&self, r: u32) -> u64 {
            if r == REG_PC { self.pc } else { 0 }
        }
        fn set_reg(&mut self, r: u32, v: u64) {
            if r == REG_PC {
                self.pc = v;
            }
        }
        fn sys_reg(&self, _id: u16) -> Option<u64> {
            Some(0)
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
            loop {
                match self.steps.pop_front() {
                    Some(MockStep::GuestWrite { addr, bytes, isv }) => {
                        // Mirror Hvf::decode: check guest RAM range + WnR BEFORE ISV bit,
                        // handle dirty write fault internally without stepping PC or returning an Exit.
                        let fault_bits = (0x24u64 << 26) | ((isv as u64) << 24) | (1u64 << 6);
                        if let Some(bm) = &mut self.dirty_bitmap
                            && (self.dirty_guest..self.dirty_guest + self.dirty_size as u64)
                                .contains(&addr)
                            && fault_bits & (1 << 6) != 0
                        {
                            let pc_before = self.pc;
                            let start_chunk =
                                ((addr - self.dirty_guest) as usize) / self.dirty_chunk;
                            let end_chunk = ((addr - self.dirty_guest) as usize
                                + bytes.len().saturating_sub(1))
                                / self.dirty_chunk;
                            for c in start_chunk..=end_chunk {
                                if bm[c / 64] & (1u64 << (c % 64)) == 0 {
                                    bm[c / 64] |= 1u64 << (c % 64);
                                    self.protect_calls += 1;
                                    self.write_faults += 1;
                                }
                            }
                            assert_eq!(self.pc, pc_before, "dirty fault must not step PC");
                        }
                        let off = (addr - self.ram_guest) as usize;
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                bytes.as_ptr(),
                                self.host_ram.add(off),
                                bytes.len(),
                            );
                        }
                        self.pc += 4;
                    }
                    Some(MockStep::DevRead) => {
                        return Exit::Mmio {
                            addr: DEV,
                            size: 8,
                            write: None,
                        };
                    }
                    None => return Exit::Canceled,
                }
            }
        }

        fn complete(&mut self, _value: u64) {
            self.pc += 4;
        }
    }

    #[test]
    fn dirty_faults_do_not_inflate_vm_exits_and_no_needles_has_zero_overhead() {
        let size = 16 * CHUNK;
        let mut ram_plain = vec![0u8; size];
        let mut ram_tracked = vec![0u8; size];

        let run_case = |ram: &mut [u8], enable_tracking: bool| -> (u64, usize, usize, Vec<u64>) {
            let mut vm = Vm::<MockBackend>::new(ram.as_mut_ptr(), Clock::Jump, Instant::now());
            vm.cpu.map_ram(ram.as_mut_ptr(), RAM_BASE, size);
            vm.cpu.steps.push_back(MockStep::GuestWrite {
                addr: RAM_BASE + (2 * CHUNK + 16) as u64,
                bytes: b"4242424242424242".to_vec(),
                isv: false, // SIMD/multi-register store without ISV bit
            });
            vm.cpu.steps.push_back(MockStep::GuestWrite {
                addr: RAM_BASE + (5 * CHUNK - 4) as u64,
                bytes: b"secret-token".to_vec(),
                isv: true,
            });
            vm.cpu.steps.push_back(MockStep::DevRead);

            if enable_tracking {
                vm.cpu.track_dirty(RAM_BASE, size, CHUNK);
            }
            let res = vm.run();
            assert_eq!(res.as_deref(), Ok("journey done"));
            let dirty = if enable_tracking {
                vm.cpu.take_dirty()
            } else {
                Vec::new()
            };
            (
                vm.stats.exits,
                vm.cpu.protect_calls,
                vm.cpu.write_faults,
                dirty,
            )
        };

        let (exits_plain, protects_plain, faults_plain, _) = run_case(&mut ram_plain, false);
        let (exits_tracked, protects_tracked, faults_tracked, dirty) =
            run_case(&mut ram_tracked, true);

        // No memory needles => zero protect calls, zero write faults.
        assert_eq!(protects_plain, 0);
        assert_eq!(faults_plain, 0);

        // With dirty tracking => exits count is identical despite write faults (including ISV=0).
        assert_eq!(exits_tracked, exits_plain);
        assert_eq!(faults_tracked, 3); // chunk 2, chunk 4, chunk 5
        assert_eq!(protects_tracked, 1 + 3); // initial RX protect + 3 chunk RWX restores

        // Verify exact parity with reference `count` and Property::Absent::check.
        let path = std::env::temp_dir().join(format!("glimpse-vm-test-{}.raw", std::process::id()));
        let f = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        f.set_len(size as u64).unwrap();
        let needles = vec![
            "4242424242424242".to_string(),
            "secret-token".to_string(),
            "missing".to_string(),
        ];
        let idx = memscan::SnapshotIndex::build(&f, size, CHUNK, &needles);
        let hits = unsafe { idx.count_branch(ram_tracked.as_ptr(), &dirty, &needles) };
        for n in &needles {
            let utf16: Vec<u8> = n.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
            let expected = count(&ram_tracked, n.as_bytes()) + count(&ram_tracked, &utf16);
            assert_eq!(hits[n], expected);
        }

        let b = Branch {
            obs: Default::default(),
            console: Vec::new(),
            errors: Vec::new(),
            exits: exits_tracked,
            wakes: 0,
            guest_ms: 0.0,
            host_ms: 1.0,
            memory_hits: hits,
        };
        let p_fail = case::Property::Absent {
            text: "4242424242424242".into(),
            places: vec!["memory".into()],
            branch: None,
        };
        let (ok, msg) = p_fail.check(&[("main", &b)]);
        assert!(!ok);
        assert!(
            msg.contains("1 copies in guest memory"),
            "unexpected message: {msg}"
        );

        let p_pass = case::Property::Absent {
            text: "missing".into(),
            places: vec!["memory".into()],
            branch: None,
        };
        let (ok, _) = p_pass.check(&[("main", &b)]);
        assert!(ok);

        let _ = std::fs::remove_file(path);
    }

    fn reference_two_pass(
        ram: &[u8],
        backend_id: &str,
        state_bytes: &[u8],
        mem_path: &Path,
    ) -> (usize, String) {
        let mem = std::fs::File::create(mem_path).expect("ref mem.raw");
        mem.set_len(ram.len() as u64).expect("ref set_len");
        let mut written = 0usize;
        for (k, chunk) in ram.chunks(CHUNK).enumerate() {
            let words: &[u64] =
                unsafe { std::slice::from_raw_parts(chunk.as_ptr().cast(), CHUNK / 8) };
            if words.iter().any(|&w| w != 0) {
                mem.write_all_at(chunk, (k * CHUNK) as u64)
                    .expect("ref write");
                written += 1;
            }
        }
        let mut world = sha256::Sha256::new();
        world.update(backend_id.as_bytes());
        world.update(state_bytes);
        for (k, chunk) in ram.chunks(CHUNK).enumerate() {
            let words: &[u64] =
                unsafe { std::slice::from_raw_parts(chunk.as_ptr().cast(), CHUNK / 8) };
            if words.iter().any(|&w| w != 0) {
                let h = words
                    .iter()
                    .fold(k as u64 ^ 0x9e37_79b9_7f4a_7c15, |h, &w| {
                        (h ^ w).wrapping_mul(0x100_0000_01b3).rotate_left(29)
                    });
                world.update(&h.to_le_bytes());
            }
        }
        (written, world.hex())
    }

    #[test]
    fn coalesced_single_pass_matches_two_pass() {
        let num_chunks = 16usize;
        let words_per_chunk = CHUNK / 8;
        let mut ram_words = vec![0u64; num_chunks * words_per_chunk];

        // Non-zero runs: [1..2] (1 chunk), [4..8] (4 chunks), [10..12] (2 chunks), [13..16] (trailing 3 chunks).
        // Zero holes at chunks: 0, 2, 3, 8, 9, 12.
        let non_zero_chunks = [1usize, 4, 5, 6, 7, 10, 11, 13, 14, 15];
        for &k in &non_zero_chunks {
            let base = k * words_per_chunk;
            ram_words[base] =
                (k as u64).wrapping_mul(0x1234_5678_9abc_def1) ^ 0xa5a5_5a5a_f0f0_0f0f;
            ram_words[base + words_per_chunk - 1] = 0xdead_beef_0000_0000 | (k as u64);
        }
        let ram: &[u8] = unsafe {
            std::slice::from_raw_parts(ram_words.as_ptr().cast::<u8>(), num_chunks * CHUNK)
        };

        let backend_id = "hvf-arm64";
        let state_bytes: Vec<u8> = (0..120u8).collect();

        let tmp = std::env::temp_dir().join(format!("glimpse-snap-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).expect("create temp dir");
        let ref_path = tmp.join("ref.raw");
        let opt_path = tmp.join("opt.raw");

        let (ref_written, ref_hash) = reference_two_pass(ram, backend_id, &state_bytes, &ref_path);

        let opt_mem = std::fs::File::create(&opt_path).expect("opt mem.raw");
        opt_mem.set_len(ram.len() as u64).expect("opt set_len");
        let mut world = sha256::Sha256::new();
        world.update(backend_id.as_bytes());
        world.update(&state_bytes);
        let mut write_calls: Vec<(u64, usize)> = Vec::new();
        let opt_written = write_and_hash_ram(ram, &mut world, |buf, off| {
            write_calls.push((off, buf.len()));
            opt_mem.write_all_at(buf, off).expect("opt write");
        });
        let opt_hash = world.hex();

        assert_eq!(opt_written, ref_written);
        assert_eq!(opt_written, non_zero_chunks.len());
        assert_eq!(opt_hash, ref_hash);
        // Must coalesce contiguous runs into exactly 4 writes rather than 10 per-chunk writes.
        assert_eq!(
            write_calls,
            vec![
                (CHUNK as u64, CHUNK),
                ((4 * CHUNK) as u64, 4 * CHUNK),
                ((10 * CHUNK) as u64, 2 * CHUNK),
                ((13 * CHUNK) as u64, 3 * CHUNK),
            ]
        );

        let ref_meta = std::fs::metadata(&ref_path).expect("ref metadata");
        let opt_meta = std::fs::metadata(&opt_path).expect("opt metadata");
        assert_eq!(opt_meta.len(), ref_meta.len());
        assert_eq!(opt_meta.len(), (num_chunks * CHUNK) as u64);
        assert_eq!(
            std::fs::read(&opt_path).expect("read opt"),
            std::fs::read(&ref_path).expect("read ref")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn coalesced_edge_cases_all_zero_and_all_nonzero() {
        let num_chunks = 4usize;
        let words_per_chunk = CHUNK / 8;

        // All-zero RAM: 0 writes, 0 non-zero chunks.
        let zero_words = vec![0u64; num_chunks * words_per_chunk];
        let zero_ram: &[u8] = unsafe {
            std::slice::from_raw_parts(zero_words.as_ptr().cast::<u8>(), num_chunks * CHUNK)
        };
        let mut w_zero = sha256::Sha256::new();
        let mut zero_calls = 0usize;
        let n_zero = write_and_hash_ram(zero_ram, &mut w_zero, |_, _| zero_calls += 1);
        assert_eq!(n_zero, 0);
        assert_eq!(zero_calls, 0);
        assert_eq!(w_zero.hex(), sha256::hex(b""));

        // All non-zero RAM: single coalesced write covering the entire buffer.
        let full_words = vec![1u64; num_chunks * words_per_chunk];
        let full_ram: &[u8] = unsafe {
            std::slice::from_raw_parts(full_words.as_ptr().cast::<u8>(), num_chunks * CHUNK)
        };
        let mut w_full = sha256::Sha256::new();
        let mut full_calls: Vec<(u64, usize)> = Vec::new();
        let n_full = write_and_hash_ram(full_ram, &mut w_full, |buf, off| {
            full_calls.push((off, buf.len()));
        });
        assert_eq!(n_full, num_chunks);
        assert_eq!(full_calls, vec![(0, num_chunks * CHUNK)]);
    }
}
