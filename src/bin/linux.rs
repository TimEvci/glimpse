use std::alloc::{Layout, alloc_zeroed};
use std::ffi::c_void;
use std::io::Write;
use std::process::ExitCode;
use std::time::{Duration, Instant};

#[path = "../gic.rs"]
mod gic;

#[allow(non_camel_case_types)]
mod hv {
    use std::ffi::c_void;

    pub type hv_return_t = i32;
    pub type hv_vcpu_t = u64;

    #[repr(C)]
    pub struct hv_vcpu_exit_exception_t {
        pub syndrome: u64,
        pub virtual_address: u64,
        pub physical_address: u64,
    }

    #[repr(C)]
    pub struct hv_vcpu_exit_t {
        pub reason: u32,
        pub exception: hv_vcpu_exit_exception_t,
    }

    #[repr(C)]
    pub struct mach_timebase_info {
        pub numer: u32,
        pub denom: u32,
    }

    pub const EXIT_CANCELED: u32 = 0;
    pub const EXIT_EXCEPTION: u32 = 1;
    pub const EXIT_VTIMER_ACTIVATED: u32 = 2;

    pub const MEMORY_RWX: u64 = 0b111;
    pub const INTERRUPT_IRQ: u32 = 0;

    pub const REG_X0: u32 = 0;
    pub const REG_PC: u32 = 31;
    pub const REG_CPSR: u32 = 34;

    pub const SYS_REG_MPIDR_EL1: u16 = 0xc005;
    pub const SYS_REG_CNTV_CTL_EL0: u16 = 0xdf19;
    pub const SYS_REG_CNTV_CVAL_EL0: u16 = 0xdf1a;

    #[link(name = "Hypervisor", kind = "framework")]
    unsafe extern "C" {
        pub fn hv_vm_create(config: *mut c_void) -> hv_return_t;
        pub fn hv_vm_map(addr: *mut c_void, ipa: u64, size: usize, flags: u64) -> hv_return_t;
        pub fn hv_vcpu_create(
            vcpu: *mut hv_vcpu_t,
            exit: *mut *mut hv_vcpu_exit_t,
            config: *mut c_void,
        ) -> hv_return_t;
        pub fn hv_vcpu_run(vcpu: hv_vcpu_t) -> hv_return_t;
        pub fn hv_vcpu_get_reg(vcpu: hv_vcpu_t, reg: u32, value: *mut u64) -> hv_return_t;
        pub fn hv_vcpu_set_reg(vcpu: hv_vcpu_t, reg: u32, value: u64) -> hv_return_t;
        pub fn hv_vcpu_get_sys_reg(vcpu: hv_vcpu_t, reg: u16, value: *mut u64) -> hv_return_t;
        pub fn hv_vcpu_set_sys_reg(vcpu: hv_vcpu_t, reg: u16, value: u64) -> hv_return_t;
        pub fn hv_vcpu_set_vtimer_offset(vcpu: hv_vcpu_t, offset: u64) -> hv_return_t;
        pub fn hv_vcpu_set_vtimer_mask(vcpu: hv_vcpu_t, masked: bool) -> hv_return_t;

        pub fn hv_vcpu_set_pending_interrupt(vcpu: hv_vcpu_t, kind: u32, pending: bool) -> hv_return_t;
    }

    unsafe extern "C" {
        pub fn mach_absolute_time() -> u64;
        pub fn mach_timebase_info(info: *mut mach_timebase_info) -> i32;
    }
}

const RAM_BASE: u64 = 0x4000_0000;
const RAM_SIZE: usize = 512 << 20;
const INITRD_OFFSET: u64 = 0x0800_0000;
const DTB_OFFSET: u64 = 0x0c00_0000;
const GIC_DIST: u64 = 0x0800_0000;
const GIC_REDIST: u64 = 0x080a_0000;
const UART: u64 = 0x0900_0000;
const UART_SIZE: u64 = 0x1000;
const CPSR_EL1H_MASKED: u64 = 0x3c5;

const EC_WFX: u64 = 0x01;
const EC_HVC64: u64 = 0x16;
const EC_SYSREG: u64 = 0x18;
const EC_DABT_LOWER: u64 = 0x24;

const PSCI_VERSION: u64 = 0x8400_0000;
const PSCI_MIGRATE_INFO_TYPE: u64 = 0x8400_0006;
const PSCI_SYSTEM_OFF: u64 = 0x8400_0008;
const PSCI_SYSTEM_RESET: u64 = 0x8400_0009;
const PSCI_NOT_SUPPORTED: u64 = (-1i64) as u64;

fn ok(what: &str, r: hv::hv_return_t) {
    if r != 0 {
        panic!("{what} failed: 0x{:x}", r as u32);
    }
}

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
        while self.structs.len() % 4 != 0 {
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
        &[PPI, 13, LEVEL_HIGH, PPI, 14, LEVEL_HIGH, PPI, 11, LEVEL_HIGH, PPI, 10, LEVEL_HIGH],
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

struct Stats {
    exits: u64,
    wfi: u64,
    jumps: u64,
    skipped_ticks: u64,
    vtimer_exits: u64,
    sysreg_traps: u64,
    gic_traps: u64,
}

struct Vm {
    vcpu: hv::hv_vcpu_t,
    exit: *mut hv::hv_vcpu_exit_t,
    offset: u64,
    freq: u64,
    tb: (u64, u64),
    clock: Clock,
    started: Instant,
    line: Vec<u8>,
    stats: Stats,
    gic: gic::Gic,
    sleeps: Vec<(f64, f64)>,
}

impl Vm {
    fn reg(&self, r: u32) -> u64 {
        let mut v = 0;
        ok("get_reg", unsafe { hv::hv_vcpu_get_reg(self.vcpu, r, &mut v) });
        v
    }
    fn set_reg(&self, r: u32, v: u64) {
        ok("set_reg", unsafe { hv::hv_vcpu_set_reg(self.vcpu, r, v) });
    }
    fn sys_reg(&self, r: u16) -> u64 {
        let mut v = 0;
        ok("get_sys_reg", unsafe { hv::hv_vcpu_get_sys_reg(self.vcpu, r, &mut v) });
        v
    }
    fn advance_pc(&self) {
        let pc = self.reg(hv::REG_PC);
        self.set_reg(hv::REG_PC, pc + 4);
    }
    fn guest_now(&self) -> u64 {
        unsafe { hv::mach_absolute_time() - self.offset }
    }

    fn idle(&mut self) {
        self.stats.wfi += 1;
        if self.gic.irq_line() {
            return;
        }
        let ctl = self.sys_reg(hv::SYS_REG_CNTV_CTL_EL0);
        let armed = ctl & 0b11 == 0b01;
        let deadline = self.sys_reg(hv::SYS_REG_CNTV_CVAL_EL0);
        let now = self.guest_now();
        if !armed || deadline <= now {
            return;
        }
        match self.clock {
            Clock::Jump => {
                self.stats.jumps += 1;
                self.stats.skipped_ticks += deadline - now;
                self.offset = unsafe { hv::mach_absolute_time() } - deadline;
                ok("set_vtimer_offset", unsafe {
                    hv::hv_vcpu_set_vtimer_offset(self.vcpu, self.offset)
                });
            }
            Clock::Real => {
                let (n, d) = self.tb;
                std::thread::sleep(Duration::from_nanos((deadline - now) * n / d));
            }
        }
    }

    fn uart_write(&mut self, off: u64, value: u64) {
        if off != 0 {
            return;
        }
        let b = value as u8;
        if b == b'\n' {
            let text = String::from_utf8_lossy(&self.line).into_owned();
            let host_ms = self.started.elapsed().as_secs_f64() * 1e3;
            let guest_s = self.guest_now() as f64 / self.freq as f64;
            println!("host {host_ms:>9.1} ms | guest {guest_s:>11.3} s | {text}");
            if let Some(rest) = text.split("glimpse-init: sleep ").nth(1) {
                let nums: Vec<f64> = rest
                    .split(|c: char| !(c.is_ascii_digit() || c == '.'))
                    .filter_map(|t| t.parse().ok())
                    .collect();
                if let [asked, saw] = nums[..] {
                    self.sleeps.push((asked, saw));
                }
            }
            let _ = std::io::stdout().flush();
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

    fn mmio(&mut self, syndrome: u64, addr: u64) -> Result<(), String> {
        let iss_valid = syndrome & (1 << 24) != 0;
        if !iss_valid {
            return Err(format!("MMIO at 0x{addr:x} without a valid syndrome"));
        }
        let rt = ((syndrome >> 16) & 0x1f) as u32;
        let write = syndrome & (1 << 6) != 0;
        let size = 1u64 << ((syndrome >> 22) & 3);
        let mask = if size == 8 { u64::MAX } else { (1u64 << (size * 8)) - 1 };
        let value = if write && rt != 31 { Some(self.reg(hv::REG_X0 + rt) & mask) } else if write { Some(0) } else { None };
        let result = if (UART..UART + UART_SIZE).contains(&addr) {
            match value {
                Some(v) => {
                    self.uart_write(addr - UART, v);
                    0
                }
                None => self.uart_read(addr - UART),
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
        if value.is_none() && rt != 31 {
            self.set_reg(hv::REG_X0 + rt, result & mask);
        }
        self.advance_pc();
        Ok(())
    }

    fn sysreg(&mut self, syndrome: u64) {
        self.stats.sysreg_traps += 1;
        let read = syndrome & 1 == 1;
        let rt = ((syndrome >> 5) & 0x1f) as u32;
        let op0 = (syndrome >> 20) & 3;
        let op2 = (syndrome >> 17) & 7;
        let op1 = (syndrome >> 14) & 7;
        let crn = (syndrome >> 10) & 0xf;
        let crm = (syndrome >> 1) & 0xf;
        let write = if read { None } else if rt == 31 { Some(0) } else { Some(self.reg(hv::REG_X0 + rt)) };
        let value = match self.gic.sysreg(op0, op1, crn, crm, op2, write) {
            Some((v, eoi)) => {
                self.stats.gic_traps += 1;
                if let gic::Eoi::Vtimer = eoi {
                    ok("vtimer unmask", unsafe { hv::hv_vcpu_set_vtimer_mask(self.vcpu, false) });
                }
                v
            }
            None => {
                eprintln!("sysreg {} S{op0}_{op1}_C{crn}_C{crm}_{op2}: ignored", if read { "read" } else { "write" });
                0
            }
        };
        if read && rt != 31 {
            self.set_reg(hv::REG_X0 + rt, value);
        }
        self.advance_pc();
    }

    fn psci(&mut self) -> Option<&'static str> {
        let f = self.reg(hv::REG_X0);
        let ret = match f {
            PSCI_VERSION => 0x0001_0000,
            PSCI_MIGRATE_INFO_TYPE => 2,
            PSCI_SYSTEM_OFF => return Some("power off"),
            PSCI_SYSTEM_RESET => return Some("reset"),
            _ => PSCI_NOT_SUPPORTED,
        };
        self.set_reg(hv::REG_X0, ret);
        None
    }

    fn run(&mut self) -> Result<&'static str, String> {
        loop {
            let line = self.gic.irq_line();
            ok("set_pending_interrupt", unsafe {
                hv::hv_vcpu_set_pending_interrupt(self.vcpu, hv::INTERRUPT_IRQ, line)
            });
            ok("hv_vcpu_run", unsafe { hv::hv_vcpu_run(self.vcpu) });
            self.stats.exits += 1;
            let exit = unsafe { &*self.exit };
            match exit.reason {
                hv::EXIT_CANCELED => {}
                hv::EXIT_VTIMER_ACTIVATED => {
                    self.stats.vtimer_exits += 1;
                    self.gic.raise(gic::VTIMER_INTID);
                }
                hv::EXIT_EXCEPTION => {
                    let syndrome = exit.exception.syndrome;
                    let addr = exit.exception.physical_address;
                    match (syndrome >> 26) & 0x3f {
                        EC_WFX => {
                            if syndrome & 1 == 0 {
                                self.idle();
                            }
                            self.advance_pc();
                        }
                        EC_HVC64 => {
                            if let Some(why) = self.psci() {
                                return Ok(why);
                            }
                        }
                        EC_SYSREG => self.sysreg(syndrome),
                        EC_DABT_LOWER => self.mmio(syndrome, addr)?,
                        ec => {
                            return Err(format!(
                                "unhandled exception ec=0x{ec:x} syndrome=0x{syndrome:x} pc=0x{:x}",
                                self.reg(hv::REG_PC)
                            ));
                        }
                    }
                }
                r => return Err(format!("unexpected exit reason {r}")),
            }
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: linux <kernel Image> <initrd> <jump|real> [sleep ms ...]");
        return ExitCode::from(2);
    }
    let kernel = std::fs::read(&args[1]).expect("read kernel");
    let initrd = std::fs::read(&args[2]).expect("read initrd");
    let clock = match args[3].as_str() {
        "jump" => Clock::Jump,
        "real" => Clock::Real,
        other => panic!("unknown clock mode {other}"),
    };
    let sleeps = args[4..].join(" ");
    let seed = 4417;

    let started = Instant::now();
    unsafe {
        ok("hv_vm_create", hv::hv_vm_create(std::ptr::null_mut()));
    }
    let ram = unsafe { alloc_zeroed(Layout::from_size_align(RAM_SIZE, 0x4000).unwrap()) };
    let ram_slice = unsafe { std::slice::from_raw_parts_mut(ram, RAM_SIZE) };
    let text_offset = u64::from_le_bytes(kernel[8..16].try_into().unwrap());
    let kernel_at = text_offset as usize;
    ram_slice[kernel_at..kernel_at + kernel.len()].copy_from_slice(&kernel);
    let initrd_at = INITRD_OFFSET as usize;
    ram_slice[initrd_at..initrd_at + initrd.len()].copy_from_slice(&initrd);
    let initrd_range = (RAM_BASE + INITRD_OFFSET, RAM_BASE + INITRD_OFFSET + initrd.len() as u64);
    let bootargs = format!(
        "earlycon=pl011,mmio32,0x{UART:x} keep_bootcon loglevel=5 rdinit=/init -- {sleeps}"
    );
    let dtb = device_tree(&bootargs, initrd_range, gic::DIST_SIZE, gic::REDIST_SIZE, seed);
    let dtb_at = DTB_OFFSET as usize;
    ram_slice[dtb_at..dtb_at + dtb.len()].copy_from_slice(&dtb);

    let mut vcpu = 0;
    let mut exit = std::ptr::null_mut();
    let mut tb = hv::mach_timebase_info { numer: 0, denom: 0 };
    unsafe {
        ok("hv_vm_map", hv::hv_vm_map(ram as *mut c_void, RAM_BASE, RAM_SIZE, hv::MEMORY_RWX));
        ok("hv_vcpu_create", hv::hv_vcpu_create(&mut vcpu, &mut exit, std::ptr::null_mut()));
        ok("mpidr", hv::hv_vcpu_set_sys_reg(vcpu, hv::SYS_REG_MPIDR_EL1, 0x8000_0000));
        hv::mach_timebase_info(&mut tb);
    }
    let offset = unsafe { hv::mach_absolute_time() };
    ok("vtimer offset", unsafe { hv::hv_vcpu_set_vtimer_offset(vcpu, offset) });

    let mut vm = Vm {
        vcpu,
        exit,
        offset,
        freq: 24_000_000,
        tb: (tb.numer as u64, tb.denom as u64),
        clock,
        started,
        line: Vec::new(),
        stats: Stats {
            exits: 0,
            wfi: 0,
            jumps: 0,
            skipped_ticks: 0,
            vtimer_exits: 0,
            sysreg_traps: 0,
            gic_traps: 0,
        },
        gic: gic::Gic::new(),
        sleeps: Vec::new(),
    };
    let mut freq = 0u64;
    unsafe {
        std::arch::asm!("mrs {}, cntfrq_el0", out(reg) freq);
    }
    vm.freq = freq;
    vm.set_reg(hv::REG_X0, RAM_BASE + DTB_OFFSET);
    vm.set_reg(1, 0);
    vm.set_reg(2, 0);
    vm.set_reg(3, 0);
    vm.set_reg(hv::REG_PC, RAM_BASE + text_offset);
    vm.set_reg(hv::REG_CPSR, CPSR_EL1H_MASKED);

    let result = vm.run();
    let host = started.elapsed().as_secs_f64();
    let guest = vm.guest_now() as f64 / vm.freq as f64;
    let s = &vm.stats;
    println!();
    println!(
        "clock={} host={host:.3} s guest={guest:.3} s exits={} wfi={} jumps={} skipped={:.3} s vtimer_exits={} sysreg_traps={} gic_traps={}",
        if clock == Clock::Jump { "jump" } else { "real" },
        s.exits,
        s.wfi,
        s.jumps,
        s.skipped_ticks as f64 / vm.freq as f64,
        s.vtimer_exits,
        s.sysreg_traps,
        s.gic_traps
    );
    let mut failures = Vec::new();
    let asked: f64 = vm.sleeps.iter().map(|s| s.0).sum();
    for &(a, saw) in &vm.sleeps {
        if saw < a {
            failures.push(format!("{a} ms sleep woke early at {saw} ms"));
        }
        if clock == Clock::Jump && saw - a >= 1.0 {
            failures.push(format!("{a} ms sleep woke {:.3} ms late", saw - a));
        }
    }
    if clock == Clock::Jump && host * 1e3 >= asked / 5.0 {
        failures.push(format!("host time {host:.3} s is not 5x below the {asked} ms of sleeps"));
    }
    match result {
        Ok(why) => {
            println!("guest stopped: {why}");
            for f in &failures {
                println!("FAIL: {f}");
            }
            if failures.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Err(e) => {
            println!("FAIL: {e}");
            ExitCode::FAILURE
        }
    }
}
