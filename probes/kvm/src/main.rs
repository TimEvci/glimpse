#![cfg_attr(target_arch = "x86_64", allow(unused))]
use std::ffi::{CString, c_char};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn open(path: *const c_char, flags: i32, ...) -> i32;
    fn ioctl(fd: i32, req: u64, ...) -> i32;
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn pread(fd: i32, buf: *mut u8, n: usize, off: i64) -> isize;
    fn alarm(s: u32) -> u32;
    fn signal(sig: i32, h: extern "C" fn(i32)) -> usize;
    fn pthread_self() -> usize;
    fn pthread_kill(t: usize, sig: i32) -> i32;
    fn mount(
        src: *const c_char,
        target: *const c_char,
        fstype: *const c_char,
        flags: u64,
        data: *const u8,
    ) -> i32;
    fn reboot(cmd: i32) -> i32;
    fn __errno_location() -> *mut i32;
}

const SIGUSR1: i32 = 10;
const SIGALRM: i32 = 14;
const EINTR: i32 = 4;

const KVM_GET_API_VERSION: u64 = 0xAE00;
const KVM_CREATE_VM: u64 = 0xAE01;
const KVM_GET_VCPU_MMAP_SIZE: u64 = 0xAE04;
const KVM_CREATE_VCPU: u64 = 0xAE41;
const KVM_SET_USER_MEMORY_REGION: u64 = 0x4020_AE46;
const KVM_RUN: u64 = 0xAE80;
const KVM_GET_STATS_FD: u64 = 0xAECE;

#[cfg(target_arch = "x86_64")]
const EXIT_IO: u32 = 2;
#[cfg(target_arch = "aarch64")]
const EXIT_HYPERCALL: u32 = 3;
#[cfg(target_arch = "x86_64")]
const EXIT_HLT: u32 = 5;
#[cfg(target_arch = "aarch64")]
const EXIT_MMIO: u32 = 6;
#[cfg(target_arch = "aarch64")]
const EXIT_INTR: u32 = 10;

extern "C" fn on_signal(_: i32) {}

fn say(key: &str, value: String) {
    println!("probe: {key}: {value}");
}

fn errno() -> i32 {
    unsafe { *__errno_location() }
}

fn ctl(fd: i32, req: u64, arg: u64) -> Result<i32, i32> {
    let r = unsafe { ioctl(fd, req, arg) };
    if r < 0 { Err(errno()) } else { Ok(r) }
}

fn ptr<T>(v: &T) -> u64 {
    v as *const T as u64
}

struct Vcpu {
    fd: i32,
    run: *mut u8,
}

impl Vcpu {
    fn exit_reason(&self) -> u32 {
        unsafe { (self.run.add(8) as *const u32).read_volatile() }
    }
    fn at<T: Copy>(&self, off: usize) -> T {
        unsafe { (self.run.add(off) as *const T).read_unaligned() }
    }
    fn go(&self, timeout_s: u32) -> Result<u32, i32> {
        unsafe { alarm(timeout_s) };
        let r = ctl(self.fd, KVM_RUN, 0);
        unsafe { alarm(0) };
        r.map(|_| self.exit_reason())
    }
}

fn anon(size: usize) -> *mut u8 {
    let p = unsafe { mmap(std::ptr::null_mut(), size, 3, 0x22, -1, 0) };
    assert!(p as isize != -1, "mmap");
    p
}

fn new_vm(kvm: i32, mem: *mut u8, gpa: u64, size: usize) -> i32 {
    let vm = ctl(kvm, KVM_CREATE_VM, 0).expect("KVM_CREATE_VM");
    let region: [u64; 4] = [0, gpa, size as u64, mem as u64];
    ctl(vm, KVM_SET_USER_MEMORY_REGION, ptr(&region)).expect("KVM_SET_USER_MEMORY_REGION");
    vm
}

fn new_vcpu(kvm: i32, vm: i32) -> Vcpu {
    let fd = ctl(vm, KVM_CREATE_VCPU, 0).expect("KVM_CREATE_VCPU");
    let size = ctl(kvm, KVM_GET_VCPU_MMAP_SIZE, 0).expect("mmap size") as usize;
    let run = unsafe { mmap(std::ptr::null_mut(), size, 3, 1, fd, 0) };
    assert!(run as isize != -1, "mmap kvm_run");
    Vcpu { fd, run }
}

struct Stat {
    fd: i32,
    offset: i64,
}

fn blocking_stat(vcpu: &Vcpu) -> Result<Stat, String> {
    let fd =
        ctl(vcpu.fd, KVM_GET_STATS_FD, 0).map_err(|e| format!("KVM_GET_STATS_FD errno {e}"))?;
    let mut h = [0u32; 6];
    unsafe { pread(fd, h.as_mut_ptr().cast(), 24, 0) };
    let (name_size, num_desc, desc_offset, data_offset) =
        (h[1] as usize, h[2] as usize, h[4] as i64, h[5] as i64);
    let step = 16 + name_size;
    let mut buf = vec![0u8; step * num_desc];
    unsafe { pread(fd, buf.as_mut_ptr(), buf.len(), desc_offset) };
    for d in buf.chunks(step) {
        let name: Vec<u8> = d[16..].iter().copied().take_while(|&b| b != 0).collect();
        if name == b"blocking" {
            let off = u32::from_le_bytes(d[8..12].try_into().unwrap()) as i64;
            return Ok(Stat {
                fd,
                offset: data_offset + off,
            });
        }
    }
    Err("no \"blocking\" stat".into())
}

impl Stat {
    fn read(&self) -> u64 {
        let mut v = 0u64;
        unsafe { pread(self.fd, (&mut v as *mut u64).cast(), 8, self.offset) };
        v
    }
}

#[cfg(target_arch = "aarch64")]
mod arm {
    use super::*;

    core::arch::global_asm!(
        ".pushsection .rodata.glimpse_guest, \"a\"",
        ".balign 2048",
        ".globl glimpse_guest_start",
        "glimpse_guest_start:",
        "mov x10, #0x10000000",
        "adr x0, 9f",
        "msr vbar_el1, x0",
        "isb",
        "mrs x1, cntv_cval_el0",
        "str x1, [x10, #0x00]",
        "mrs x1, cntvct_el0",
        "str x1, [x10, #0x08]",
        "mrs x1, cntfrq_el0",
        "str x1, [x10, #0x10]",
        "mov x9, #1",
        "mrs x1, S3_0_C12_C12_5",
        "str x1, [x10, #0x18]",
        "mov x9, #2",
        "mov x1, #0xf0",
        "msr S3_0_C4_C6_0, x1",
        "str x1, [x10, #0x20]",
        "mov x9, #3",
        "mrs x1, S3_0_C12_C12_0",
        "str x1, [x10, #0x28]",
        "cbz x20, 1f",
        "movz x0, #0xc400, lsl #16",
        "movk x0, #1",
        "mov x1, #0",
        "hvc #0",
        "str x0, [x10, #0x30]",
        "1:",
        "str xzr, [x10, #0x38]",
        "wfi",
        "mrs x1, cntvct_el0",
        "str x1, [x10, #0x40]",
        "mrs x1, cntvct_el0",
        "mrs x2, cntfrq_el0",
        "add x1, x1, x2, lsl #2",
        "msr cntv_cval_el0, x1",
        "mov x1, #1",
        "msr cntv_ctl_el0, x1",
        "isb",
        "mrs x1, cntv_cval_el0",
        "str x1, [x10, #0x48]",
        "2:",
        "wfi",
        "mrs x1, cntv_ctl_el0",
        "tbz x1, #2, 2b",
        "msr cntv_ctl_el0, xzr",
        "mrs x1, cntvct_el0",
        "str x1, [x10, #0x50]",
        "str xzr, [x10, #0x58]",
        "3:",
        "b 3b",
        ".balign 2048",
        "9:",
        ".rept 16",
        "mrs x1, esr_el1",
        "str x1, [x10, #0x80]",
        "mrs x2, elr_el1",
        "add x2, x2, #4",
        "msr elr_el1, x2",
        "eret",
        ".balign 128",
        ".endr",
        ".globl glimpse_guest_end",
        "glimpse_guest_end:",
        ".popsection",
    );

    unsafe extern "C" {
        static glimpse_guest_start: u8;
        static glimpse_guest_end: u8;
    }

    const KVM_SET_ONE_REG: u64 = 0x4010_AEAC;
    const KVM_GET_ONE_REG: u64 = 0x4010_AEAB;
    const KVM_ARM_VCPU_INIT: u64 = 0x4020_AEAE;
    const KVM_ARM_PREFERRED_TARGET: u64 = 0x8020_AEAF;
    const KVM_SET_DEVICE_ATTR: u64 = 0x4018_AEE1;
    const KVM_IRQ_LINE: u64 = 0x4008_AE61;

    const CORE: u64 = 0x6030_0000_0010_0000;
    const SYSREG: u64 = 0x6030_0000_0013_0000;
    const RAM: u64 = 0x4000_0000;
    const REPORT: u64 = 0x1000_0000;
    const PSCI_CPU_SUSPEND64: u32 = 0xc400_0001;

    fn x(n: u64) -> u64 {
        CORE | (n * 2)
    }
    fn sysreg(op0: u64, op1: u64, crn: u64, crm: u64, op2: u64) -> u64 {
        SYSREG | (op0 << 14) | (op1 << 11) | (crn << 7) | (crm << 3) | op2
    }

    fn set(v: &Vcpu, id: u64, value: u64) -> Result<i32, i32> {
        let reg: [u64; 2] = [id, ptr(&value)];
        ctl(v.fd, KVM_SET_ONE_REG, ptr(&reg))
    }
    fn get(v: &Vcpu, id: u64) -> Result<u64, i32> {
        let mut value = 0u64;
        let reg: [u64; 2] = [id, &mut value as *mut u64 as u64];
        ctl(v.fd, KVM_GET_ONE_REG, ptr(&reg)).map(|_| value)
    }
    fn irq(vm: i32, level: u32) -> Result<i32, i32> {
        let line: [u32; 2] = [0, level];
        ctl(vm, KVM_IRQ_LINE, ptr(&line))
    }

    pub fn probe(kvm: i32) {
        let size = 2 << 20;
        let mem = anon(size);
        let code = unsafe {
            let s = &raw const glimpse_guest_start;
            let e = &raw const glimpse_guest_end;
            std::slice::from_raw_parts(s, e as usize - s as usize)
        };
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), mem, code.len()) };
        let vm = new_vm(kvm, mem, RAM, size);

        let mut filter = [0u8; 24];
        filter[0..4].copy_from_slice(&PSCI_CPU_SUSPEND64.to_le_bytes());
        filter[4..8].copy_from_slice(&1u32.to_le_bytes());
        filter[8] = 2;
        let attr: [u64; 3] = [0, 0, ptr(&filter)];
        let fwd = ctl(vm, KVM_SET_DEVICE_ATTR, ptr(&attr));
        say(
            "gap1.smccc_filter_forward_psci_cpu_suspend",
            match fwd {
                Ok(_) => "accepted".into(),
                Err(e) => format!("rejected, errno {e}"),
            },
        );

        let v = new_vcpu(kvm, vm);
        let mut init = [0u32; 8];
        ctl(vm, KVM_ARM_PREFERRED_TARGET, init.as_mut_ptr() as u64)
            .expect("KVM_ARM_PREFERRED_TARGET");
        init[1] |= 1 << 2;
        ctl(v.fd, KVM_ARM_VCPU_INIT, ptr(&init)).expect("KVM_ARM_VCPU_INIT");
        set(&v, CORE | 64, RAM).expect("pc");
        set(&v, CORE | 66, 0x3c5).expect("pstate");
        set(&v, x(20), fwd.is_ok() as u64).expect("x20");

        let uapi_timer_cval = sysreg(3, 3, 14, 0, 2);
        let uapi_timer_cnt = sysreg(3, 3, 14, 3, 2);
        let marker = 0x0012_3456_789a_bcde;
        say(
            "gap3.set_KVM_REG_ARM_TIMER_CVAL",
            format!("{:?}", set(&v, uapi_timer_cval, marker)),
        );

        let main_thread = unsafe { pthread_self() };
        let mut phase = "start";
        let mut armed_at: Option<Instant> = None;
        let mut jumped = false;
        let mut faulted = 0u64;
        let mut intr_exits = 0;
        let kicked = std::sync::Arc::new(AtomicU64::new(0));
        let t_start = Instant::now();
        loop {
            let timeout = if phase == "armed" { 12 } else { 3 };
            let t0 = Instant::now();
            let r = v.go(timeout);
            let dt = t0.elapsed();
            match r {
                Err(EINTR) if phase == "unarmed" => {
                    say(
                        "gap1.wfi_without_timer",
                        format!(
                            "KVM_RUN blocked {:.0} ms, then returned EINTR on our alarm: WFI stays in the kernel",
                            dt.as_secs_f64() * 1e3
                        ),
                    );
                    let r = irq(vm, 1);
                    say("gap1.irq_line_assert_to_wake", format!("{r:?}"));
                    phase = "woken";
                }
                Err(EINTR) if phase == "armed" && kicked.load(Ordering::SeqCst) > 0 && !jumped => {
                    let watch_ms = kicked.load(Ordering::SeqCst) as f64 / 1e3;
                    let pc = get(&v, CORE | 64);
                    let cval = get(&v, uapi_timer_cval);
                    let cnt = get(&v, uapi_timer_cnt);
                    say(
                        "gap1.watcher",
                        format!(
                            "saw blocking=1 after {watch_ms:.3} ms of KVM_RUN; kicked vCPU; pc={pc:x?} timer_cval={cval:x?} timer_cnt={cnt:x?}"
                        ),
                    );
                    if let (Ok(cval), Ok(_)) = (cval, cnt) {
                        say(
                            "gap1.jump_set_counter_to_cval",
                            format!("{:?}", set(&v, uapi_timer_cnt, cval)),
                        );
                    }
                    jumped = true;
                }
                Err(EINTR) if v.exit_reason() == EXIT_INTR && intr_exits < 20 => {
                    intr_exits += 1;
                    let level: u64 = v.at(304);
                    say(
                        "timer.kvm_exit_intr",
                        format!(
                            "KVM_RUN returned EINTR with KVM_EXIT_INTR, device_irq_level=0x{level:x}, phase {phase}, jumped {jumped}"
                        ),
                    );
                }
                Err(e) => {
                    say(
                        "error",
                        format!(
                            "KVM_RUN errno {e} in phase {phase} after {:.0} ms",
                            dt.as_secs_f64() * 1e3
                        ),
                    );
                    return;
                }
                Ok(EXIT_MMIO) => {
                    let addr: u64 = v.at(32);
                    let data: u64 = v.at(40);
                    let tag = addr.wrapping_sub(REPORT);
                    match tag {
                        0x00 => say(
                            "gap3.guest_reads_cntv_cval_el0",
                            format!(
                                "0x{data:x} ({})",
                                if data == marker {
                                    "equals the value set through KVM_REG_ARM_TIMER_CVAL: uapi name maps to CVAL"
                                } else {
                                    "differs from the value set"
                                }
                            ),
                        ),
                        0x08 => say("guest.cntvct", format!("0x{data:x}")),
                        0x10 => say("guest.cntfrq", format!("{data}")),
                        0x18 if faulted == 1 => {}
                        0x20 if faulted == 2 => {}
                        0x28 if faulted == 3 => {}
                        0x18 => say(
                            "gap2.icc_sre_el1_read",
                            format!("no trap to guest, value 0x{data:x}"),
                        ),
                        0x20 => say("gap2.icc_pmr_el1_write", "no trap to guest".into()),
                        0x28 => say(
                            "gap2.icc_iar1_el1_read",
                            format!("no trap to guest, value 0x{data:x}"),
                        ),
                        0x80 => {
                            let step = get(&v, x(9)).unwrap_or(0);
                            faulted = step;
                            let which = [
                                "?",
                                "icc_sre_el1_read",
                                "icc_pmr_el1_write",
                                "icc_iar1_el1_read",
                            ]
                            .get(step as usize)
                            .copied()
                            .unwrap_or("?");
                            say(
                                &format!("gap2.{which}"),
                                format!(
                                    "guest took an exception, ESR=0x{data:x} EC=0x{:x} (0x0 = UNDEF)",
                                    data >> 26
                                ),
                            );
                        }
                        0x30 => say("gap1.hvc_cpu_suspend_return_x0", format!("0x{data:x}")),
                        0x38 => phase = "unarmed",
                        0x40 => {
                            if phase == "woken" {
                                let r = irq(vm, 0);
                                say(
                                    "gap1.wfi_without_timer_resumed",
                                    format!("guest ran on after the IRQ line; deassert {r:?}"),
                                );
                            } else {
                                say(
                                    "gap1.wfi_without_timer",
                                    format!(
                                        "returned to the guest after {:.0} ms without blocking",
                                        dt.as_secs_f64() * 1e3
                                    ),
                                );
                            }
                            phase = "after_unarmed";
                        }
                        0x48 => {
                            say("gap1.timer_armed_4s_ahead_cval", format!("0x{data:x}"));
                            armed_at = Some(Instant::now());
                            phase = "armed";
                            match blocking_stat(&v) {
                                Ok(stat) => {
                                    let kicked = kicked.clone();
                                    let start = Instant::now();
                                    std::thread::spawn(move || {
                                        while start.elapsed() < Duration::from_secs(8) {
                                            if stat.read() == 1 {
                                                kicked.store(
                                                    start.elapsed().as_micros().max(1) as u64,
                                                    Ordering::SeqCst,
                                                );
                                                unsafe { pthread_kill(main_thread, SIGUSR1) };
                                                return;
                                            }
                                            std::thread::sleep(Duration::from_micros(50));
                                        }
                                    });
                                }
                                Err(e) => say("gap1.watcher", format!("unavailable: {e}")),
                            }
                        }
                        0x50 => {
                            let wall = armed_at
                                .map(|t| t.elapsed().as_secs_f64() * 1e3)
                                .unwrap_or(f64::NAN);
                            say(
                                "gap1.timer_wait_result",
                                format!(
                                    "guest passed its 4 s timer after {wall:.1} ms wall time; counter jumped by us: {jumped}"
                                ),
                            );
                        }
                        0x58 => {
                            say(
                                "done",
                                format!(
                                    "guest finished in {:.0} ms",
                                    t_start.elapsed().as_secs_f64() * 1e3
                                ),
                            );
                            return;
                        }
                        t => say("unexpected_mmio", format!("offset 0x{t:x} data 0x{data:x}")),
                    }
                }
                Ok(EXIT_HYPERCALL) => {
                    let nr: u64 = v.at(32);
                    say(
                        "gap1.hypercall_exit_to_userspace",
                        format!("function 0x{nr:x}"),
                    );
                    let _ = set(&v, x(0), 0xabcd);
                }
                Ok(EXIT_INTR) => {
                    let level: u64 = v.at(304);
                    say(
                        "timer.exit_intr",
                        format!("device_irq_level=0x{level:x} in phase {phase}"),
                    );
                }
                Ok(reason) => {
                    say(
                        "error",
                        format!("unexpected exit reason {reason} in phase {phase}"),
                    );
                    return;
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::*;

    const KVM_CREATE_IRQCHIP: u64 = 0xAE60;
    const KVM_GET_SREGS: u64 = 0x8138_AE83;
    const KVM_SET_SREGS: u64 = 0x4138_AE84;
    const KVM_SET_REGS: u64 = 0x4090_AE82;

    pub fn probe(kvm: i32) {
        for irqchip in [false, true] {
            let size = 0x10000;
            let mem = anon(size);
            let code = [0xb0, 0x01, 0xe6, 0x10, 0xf4, 0xb0, 0x02, 0xe6, 0x10, 0xf4];
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), mem.add(0x1000), code.len()) };
            let vm = new_vm(kvm, mem, 0, size);
            if irqchip {
                ctl(vm, KVM_CREATE_IRQCHIP, 0).expect("KVM_CREATE_IRQCHIP");
            }
            let v = new_vcpu(kvm, vm);
            let mut sregs = [0u8; 312];
            ctl(v.fd, KVM_GET_SREGS, sregs.as_mut_ptr() as u64).expect("get sregs");
            sregs[0..8].fill(0);
            sregs[12..14].fill(0);
            ctl(v.fd, KVM_SET_SREGS, ptr(&sregs)).expect("set sregs");
            let mut regs = [0u64; 18];
            regs[16] = 0x1000;
            regs[17] = 2;
            ctl(v.fd, KVM_SET_REGS, ptr(&regs)).expect("set regs");
            let label = if irqchip {
                "x86.with_in_kernel_irqchip"
            } else {
                "x86.userspace_irqchip"
            };
            let mut hlts = 0;
            for _ in 0..8 {
                let t0 = Instant::now();
                match v.go(2) {
                    Ok(EXIT_IO) => {
                        let port: u16 = v.at(34);
                        let off: u64 = v.at(40);
                        let value: u8 = v.at(off as usize);
                        say(label, format!("io exit port 0x{port:x} value {value}"));
                    }
                    Ok(EXIT_HLT) => {
                        hlts += 1;
                        say(
                            label,
                            format!(
                                "HLT exits to userspace (KVM_EXIT_HLT) after {:.3} ms",
                                t0.elapsed().as_secs_f64() * 1e3
                            ),
                        );
                        if hlts == 2 {
                            break;
                        }
                    }
                    Err(EINTR) => {
                        say(
                            label,
                            format!(
                                "HLT blocked in the kernel {:.0} ms until our alarm",
                                t0.elapsed().as_secs_f64() * 1e3
                            ),
                        );
                        break;
                    }
                    other => {
                        say(label, format!("unexpected {other:?}"));
                        break;
                    }
                }
            }
        }
    }
}

fn init_mounts() {
    let _ = std::fs::create_dir_all("/dev");
    let _ = std::fs::create_dir_all("/proc");
    for (fs, target) in [("devtmpfs", "/dev"), ("proc", "/proc")] {
        let f = CString::new(fs).unwrap();
        let t = CString::new(target).unwrap();
        unsafe { mount(f.as_ptr(), t.as_ptr(), f.as_ptr(), 0, std::ptr::null()) };
    }
}

fn main() {
    let pid1 = std::process::id() == 1;
    if pid1 {
        init_mounts();
    }
    unsafe {
        signal(SIGALRM, on_signal);
        signal(SIGUSR1, on_signal);
    }
    say("arch", std::env::consts::ARCH.into());
    say(
        "kernel",
        std::fs::read_to_string("/proc/version")
            .unwrap_or_default()
            .trim()
            .into(),
    );
    let path = CString::new("/dev/kvm").unwrap();
    let kvm = unsafe { open(path.as_ptr(), 2) };
    if kvm < 0 {
        say("kvm", format!("cannot open /dev/kvm, errno {}", errno()));
    } else {
        say(
            "kvm.api_version",
            format!("{:?}", ctl(kvm, KVM_GET_API_VERSION, 0)),
        );
        #[cfg(target_arch = "aarch64")]
        arm::probe(kvm);
        #[cfg(target_arch = "x86_64")]
        x86::probe(kvm);
    }
    println!("probe: end");
    if pid1 {
        unsafe { reboot(0x4321_fedc) };
    }
}
