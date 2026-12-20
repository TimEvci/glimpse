use std::process::ExitCode;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod macos {
    use std::alloc::{Layout, alloc_zeroed};
    use std::arch::global_asm;
    use std::process::ExitCode;
    use std::time::{Duration, Instant};

    mod hv {
        #![allow(non_camel_case_types)]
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

        pub const EXIT_EXCEPTION: u32 = 1;
        pub const EXIT_VTIMER_ACTIVATED: u32 = 2;

        pub const MEMORY_READ: u64 = 1 << 0;
        pub const MEMORY_WRITE: u64 = 1 << 1;
        pub const MEMORY_EXEC: u64 = 1 << 2;

        pub const REG_X0: u32 = 0;
        pub const REG_PC: u32 = 31;
        pub const REG_CPSR: u32 = 34;

        pub const SYS_REG_CNTV_CTL_EL0: u16 = 0xdf19;
        pub const SYS_REG_CNTV_CVAL_EL0: u16 = 0xdf1a;

        #[repr(C)]
        pub struct mach_timebase_info {
            pub numer: u32,
            pub denom: u32,
        }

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
            pub fn hv_vcpu_set_vtimer_offset(vcpu: hv_vcpu_t, offset: u64) -> hv_return_t;
        }

        unsafe extern "C" {
            pub fn mach_absolute_time() -> u64;
            pub fn mach_timebase_info(info: *mut mach_timebase_info) -> i32;
        }
    }

    global_asm!(
        ".global _guest_start",
        ".global _guest_end",
        ".p2align 2",
        "_guest_start:",
        "    mrs x1, cntfrq_el0",
        "    mrs x2, cntvct_el0",
        "    mul x3, x0, x1",
        "    mov x4, #1000",
        "    udiv x3, x3, x4",
        "    add x5, x2, x3",
        "    msr cntv_cval_el0, x5",
        "    mov x6, #1",
        "    msr cntv_ctl_el0, x6",
        "    isb",
        "1:  wfi",
        "    mrs x7, cntv_ctl_el0",
        "    tbz x7, #2, 1b",
        "    mrs x8, cntvct_el0",
        "    sub x9, x8, x2",
        "    sub x11, x8, x5",
        "    mov x6, #0",
        "    msr cntv_ctl_el0, x6",
        "    hvc #0",
        "    b .",
        "_guest_end:",
    );

    unsafe extern "C" {
        static guest_start: u8;
        static guest_end: u8;
    }

    const GUEST_BASE: u64 = 0x4000_0000;
    const GUEST_SIZE: usize = 0x4000;
    const CPSR_EL1H_MASKED: u64 = 0x3c5;
    const EC_WFX: u64 = 0x01;
    const EC_HVC64: u64 = 0x16;

    #[derive(Clone, Copy, PartialEq)]
    enum Clock {
        Real,
        Jump,
    }

    struct Sample {
        guest_elapsed_ticks: u64,
        overshoot_ticks: u64,
        freq: u64,
        wall: Duration,
        wfi_exits: u32,
    }

    struct Vm {
        vcpu: hv::hv_vcpu_t,
        exit: *mut hv::hv_vcpu_exit_t,
        offset: u64,
        ns_per_tick: (u64, u64),
    }

    fn ok(what: &str, r: hv::hv_return_t) {
        if r != 0 {
            panic!("{what} failed: 0x{:x}", r as u32);
        }
    }

    impl Vm {
        fn new() -> Vm {
            unsafe {
                ok("hv_vm_create", hv::hv_vm_create(std::ptr::null_mut()));
                let layout = Layout::from_size_align(GUEST_SIZE, GUEST_SIZE).unwrap();
                let mem = alloc_zeroed(layout);
                let start = &raw const guest_start;
                let len = (&raw const guest_end as usize) - (start as usize);
                std::ptr::copy_nonoverlapping(start, mem, len);
                ok(
                    "hv_vm_map",
                    hv::hv_vm_map(
                        mem.cast(),
                        GUEST_BASE,
                        GUEST_SIZE,
                        hv::MEMORY_READ | hv::MEMORY_WRITE | hv::MEMORY_EXEC,
                    ),
                );
                let mut vcpu = 0;
                let mut exit = std::ptr::null_mut();
                ok(
                    "hv_vcpu_create",
                    hv::hv_vcpu_create(&mut vcpu, &mut exit, std::ptr::null_mut()),
                );
                let mut tb = hv::mach_timebase_info { numer: 0, denom: 0 };
                hv::mach_timebase_info(&mut tb);
                let offset = hv::mach_absolute_time();
                ok(
                    "set_vtimer_offset",
                    hv::hv_vcpu_set_vtimer_offset(vcpu, offset),
                );
                Vm {
                    vcpu,
                    exit,
                    offset,
                    ns_per_tick: (tb.numer as u64, tb.denom as u64),
                }
            }
        }

        fn reg(&self, r: u32) -> u64 {
            let mut v = 0;
            ok("get_reg", unsafe {
                hv::hv_vcpu_get_reg(self.vcpu, r, &mut v)
            });
            v
        }

        fn set_reg(&self, r: u32, v: u64) {
            ok("set_reg", unsafe { hv::hv_vcpu_set_reg(self.vcpu, r, v) });
        }

        fn sys_reg(&self, r: u16) -> u64 {
            let mut v = 0;
            ok("get_sys_reg", unsafe {
                hv::hv_vcpu_get_sys_reg(self.vcpu, r, &mut v)
            });
            v
        }

        fn guest_now(&self) -> u64 {
            unsafe { hv::mach_absolute_time() - self.offset }
        }

        fn jump_clock_to(&mut self, deadline: u64) {
            self.offset = unsafe { hv::mach_absolute_time() } - deadline;
            ok("set_vtimer_offset", unsafe {
                hv::hv_vcpu_set_vtimer_offset(self.vcpu, self.offset)
            });
        }

        fn sleep(&mut self, ms: u64, clock: Clock) -> Sample {
            self.set_reg(hv::REG_X0, ms);
            self.set_reg(hv::REG_PC, GUEST_BASE);
            self.set_reg(hv::REG_CPSR, CPSR_EL1H_MASKED);
            let mut wfi_exits = 0;
            let t0 = Instant::now();
            loop {
                ok("hv_vcpu_run", unsafe { hv::hv_vcpu_run(self.vcpu) });
                let exit = unsafe { &*self.exit };
                match exit.reason {
                    hv::EXIT_VTIMER_ACTIVATED => {}
                    hv::EXIT_EXCEPTION => {
                        let ec = (exit.exception.syndrome >> 26) & 0x3f;
                        match ec {
                            EC_WFX => {
                                wfi_exits += 1;
                                let ctl = self.sys_reg(hv::SYS_REG_CNTV_CTL_EL0);
                                let deadline = self.sys_reg(hv::SYS_REG_CNTV_CVAL_EL0);
                                let now = self.guest_now();
                                if ctl & 1 == 1 && deadline > now {
                                    match clock {
                                        Clock::Jump => self.jump_clock_to(deadline),
                                        Clock::Real => {
                                            let (n, d) = self.ns_per_tick;
                                            std::thread::sleep(Duration::from_nanos(
                                                (deadline - now) * n / d,
                                            ));
                                        }
                                    }
                                }
                                let pc = self.reg(hv::REG_PC);
                                self.set_reg(hv::REG_PC, pc + 4);
                            }
                            EC_HVC64 => {
                                return Sample {
                                    guest_elapsed_ticks: self.reg(9),
                                    overshoot_ticks: self.reg(11),
                                    freq: self.reg(1),
                                    wall: t0.elapsed(),
                                    wfi_exits,
                                };
                            }
                            _ => panic!(
                                "unexpected exception: ec=0x{ec:x} pc=0x{:x}",
                                self.reg(hv::REG_PC)
                            ),
                        }
                    }
                    r => panic!("unexpected exit reason {r}"),
                }
            }
        }
    }

    fn us(ticks: u64, freq: u64) -> f64 {
        ticks as f64 * 1e6 / freq as f64
    }

    fn human(ms: u64) -> String {
        match ms {
            m if m >= 86_400_000 => format!("{} d", m / 86_400_000),
            m if m >= 3_600_000 => format!("{} h", m / 3_600_000),
            m if m >= 60_000 => format!("{} min", m / 60_000),
            m if m >= 1000 => format!("{} s", m / 1000),
            m => format!("{m} ms"),
        }
    }

    pub fn main() -> ExitCode {
        let mut vm = Vm::new();
        let mut failures = Vec::new();

        println!("Clock: real (the host sleeps until the deadline; macOS often oversleeps)");
        println!("{:>8} | {:>12} | {:>12}", "sleep", "guest saw", "wall time");
        for ms in [1, 16, 100, 1000] {
            let s = vm.sleep(ms, Clock::Real);
            let guest_ms = us(s.guest_elapsed_ticks, s.freq) / 1000.0;
            println!(
                "{:>8} | {:>9.3} ms | {:>9.3} ms",
                human(ms),
                guest_ms,
                s.wall.as_secs_f64() * 1000.0
            );
            if s.wall.as_secs_f64() * 1000.0 < ms as f64 * 0.9 {
                failures.push(format!("real clock: {ms} ms sleep ended early"));
            }
        }

        const REPS: usize = 20;
        println!();
        println!("Clock: jump (Glimpse moves the guest clock to the timer deadline)");
        println!(
            "{:>8} | {:>16} | {:>16} | {:>16} | {:>14} | {:>5}",
            "sleep", "guest saw", "late by (max)", "guest saw spread", "wall (median)", "exits"
        );
        for ms in [1, 16, 100, 1000, 60_000, 3_600_000, 86_400_000] {
            let mut samples: Vec<Sample> = (0..REPS).map(|_| vm.sleep(ms, Clock::Jump)).collect();
            samples.sort_by_key(|s| s.wall);
            let median = &samples[REPS / 2];
            let max_late = samples.iter().map(|s| s.overshoot_ticks).max().unwrap();
            let freq = median.freq;
            let requested_ticks = ms * freq / 1000;
            for s in &samples {
                if s.guest_elapsed_ticks < requested_ticks {
                    failures.push(format!("jump: {ms} ms sleep woke early"));
                }
            }
            if us(max_late, freq) >= 1000.0 {
                failures.push(format!("jump: {ms} ms sleep landed 1 ms or more late"));
            }
            let lo = samples.iter().map(|s| s.guest_elapsed_ticks).min().unwrap();
            let hi = samples.iter().map(|s| s.guest_elapsed_ticks).max().unwrap();
            let speedup = ms as f64 / (median.wall.as_secs_f64() * 1000.0);
            if speedup < 10.0 {
                failures.push(format!("jump: {ms} ms sleep was less than 10x faster"));
            }
            println!(
                "{:>8} | {:>13.3} ms | {:>13.1} µs | {:>5} ticks/{:.1} µs | {:>11.1} µs | {:>5}",
                human(ms),
                us(median.guest_elapsed_ticks, freq) / 1000.0,
                us(max_late, freq),
                hi - lo,
                us(hi - lo, freq),
                median.wall.as_secs_f64() * 1e6,
                median.wfi_exits
            );
        }

        println!();
        let frames = 3600;
        let t0 = Instant::now();
        let mut guest_ticks = 0;
        let mut freq = 1;
        for _ in 0..frames {
            let s = vm.sleep(16, Clock::Jump);
            guest_ticks += s.guest_elapsed_ticks;
            freq = s.freq;
        }
        let wall = t0.elapsed().as_secs_f64();
        let guest = guest_ticks as f64 / freq as f64;
        println!(
            "Animation: {frames} frames of 16 ms. Guest saw {guest:.2} s. Wall time {:.1} ms. Speedup {:.0}x.",
            wall * 1000.0,
            guest / wall
        );

        if failures.is_empty() {
            println!("\nAll clock-jump claims hold.");
            ExitCode::SUCCESS
        } else {
            for f in &failures {
                println!("FAIL: {f}");
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() -> ExitCode {
    macos::main()
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() -> ExitCode {
    eprintln!("glimpse-proto requires macOS ARM64 Hypervisor.framework");
    ExitCode::from(2)
}
