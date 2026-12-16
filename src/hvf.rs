use std::ffi::c_void;

use crate::backend::{Backend, Exit, REG_PC, REG_X0, SYS_REG_MPIDR_EL1, SysRegAccess};

const EC_WFX: u64 = 0x01;
const EC_HVC64: u64 = 0x16;
const EC_SYSREG: u64 = 0x18;
const EC_DABT_LOWER: u64 = 0x24;

struct Pending {
    rt: u32,
    read: bool,
    mask: u64,
}

struct DirtyTracker {
    guest: u64,
    size: usize,
    chunk_size: usize,
    bitmap: Vec<u64>,
}

#[allow(non_camel_case_types)]
mod ffi {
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

    pub const EXIT_CANCELED: u32 = 0;
    pub const EXIT_EXCEPTION: u32 = 1;
    pub const EXIT_VTIMER_ACTIVATED: u32 = 2;
    pub const MEMORY_RX: u64 = 0b101;
    pub const MEMORY_RWX: u64 = 0b111;
    pub const INTERRUPT_IRQ: u32 = 0;

    #[link(name = "Hypervisor", kind = "framework")]
    unsafe extern "C" {
        pub fn hv_vm_create(config: *mut c_void) -> hv_return_t;
        pub fn hv_vm_map(addr: *mut c_void, ipa: u64, size: usize, flags: u64) -> hv_return_t;
        pub fn hv_vm_unmap(ipa: u64, size: usize) -> hv_return_t;
        pub fn hv_vm_protect(ipa: u64, size: usize, flags: u64) -> hv_return_t;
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
        pub fn hv_vcpu_get_simd_fp_reg(vcpu: hv_vcpu_t, reg: u32, value: *mut u128) -> hv_return_t;
        pub fn hv_vcpu_set_simd_fp_reg();
        pub fn hv_vcpu_set_vtimer_offset(vcpu: hv_vcpu_t, offset: u64) -> hv_return_t;
        pub fn hv_vcpu_get_vtimer_mask(vcpu: hv_vcpu_t, masked: *mut bool) -> hv_return_t;
        pub fn hv_vcpu_set_vtimer_mask(vcpu: hv_vcpu_t, masked: bool) -> hv_return_t;
        pub fn hv_vcpu_set_pending_interrupt(
            vcpu: hv_vcpu_t,
            kind: u32,
            pending: bool,
        ) -> hv_return_t;
    }

    unsafe extern "C" {
        pub fn mach_absolute_time() -> u64;
    }
}

fn ok(what: &str, r: ffi::hv_return_t) {
    if r != 0 {
        panic!("{what} failed: 0x{:x}", r as u32);
    }
}

pub struct Hvf {
    vcpu: ffi::hv_vcpu_t,
    exit: *mut ffi::hv_vcpu_exit_t,
    offset: u64,
    freq: u64,
    pending: Option<Pending>,
    dirty: Option<DirtyTracker>,
}

impl Backend for Hvf {
    const ID: &'static str = "hvf-arm64";

    fn new() -> Hvf {
        let mut vcpu = 0;
        let mut exit = std::ptr::null_mut();
        let freq: u64;
        unsafe {
            ok("hv_vm_create", ffi::hv_vm_create(std::ptr::null_mut()));
            ok(
                "hv_vcpu_create",
                ffi::hv_vcpu_create(&mut vcpu, &mut exit, std::ptr::null_mut()),
            );
            ok(
                "mpidr",
                ffi::hv_vcpu_set_sys_reg(vcpu, SYS_REG_MPIDR_EL1, 0x8000_0000),
            );
            std::arch::asm!("mrs {}, cntfrq_el0", out(reg) freq);
        }
        let mut hvf = Hvf {
            vcpu,
            exit,
            offset: 0,
            freq,
            pending: None,
            dirty: None,
        };
        hvf.set_guest_counter(0);
        hvf
    }

    fn map_ram(&mut self, host: *mut u8, guest: u64, size: usize) {
        ok("hv_vm_map", unsafe {
            ffi::hv_vm_map(host as *mut c_void, guest, size, ffi::MEMORY_RWX)
        });
    }

    fn unmap_ram(&mut self, guest: u64, size: usize) {
        self.dirty = None;
        ok("hv_vm_unmap", unsafe { ffi::hv_vm_unmap(guest, size) });
    }

    fn track_dirty(&mut self, guest: u64, size: usize, chunk_size: usize) {
        assert!(
            chunk_size > 0 && size.is_multiple_of(chunk_size),
            "invalid dirty tracking geometry"
        );
        let chunks = size / chunk_size;
        ok("hv_vm_protect", unsafe {
            ffi::hv_vm_protect(guest, size, ffi::MEMORY_RX)
        });
        self.dirty = Some(DirtyTracker {
            guest,
            size,
            chunk_size,
            bitmap: vec![0u64; chunks.div_ceil(64)],
        });
    }

    fn take_dirty(&mut self) -> Vec<u64> {
        self.dirty.take().map(|d| d.bitmap).unwrap_or_default()
    }

    fn reg(&self, r: u32) -> u64 {
        let mut v = 0;
        ok("get_reg", unsafe {
            ffi::hv_vcpu_get_reg(self.vcpu, r, &mut v)
        });
        v
    }

    fn set_reg(&mut self, r: u32, v: u64) {
        ok("set_reg", unsafe { ffi::hv_vcpu_set_reg(self.vcpu, r, v) });
    }

    fn sys_reg(&self, id: u16) -> Option<u64> {
        let mut v = 0;
        (unsafe { ffi::hv_vcpu_get_sys_reg(self.vcpu, id, &mut v) } == 0).then_some(v)
    }

    fn set_sys_reg(&mut self, id: u16, v: u64) -> bool {
        unsafe { ffi::hv_vcpu_set_sys_reg(self.vcpu, id, v) == 0 }
    }

    fn simd(&self, r: u32) -> u128 {
        let mut q = 0u128;
        ok("get_simd", unsafe {
            ffi::hv_vcpu_get_simd_fp_reg(self.vcpu, r, &mut q)
        });
        q
    }

    fn set_simd(&mut self, r: u32, q: u128) {
        let f = ffi::hv_vcpu_set_simd_fp_reg as *const () as usize;
        let ret: u64;
        unsafe {
            std::arch::asm!(
                "fmov d0, {lo}",
                "mov v0.d[1], {hi}",
                "blr {f}",
                f = in(reg) f,
                lo = in(reg) q as u64,
                hi = in(reg) (q >> 64) as u64,
                inout("x0") self.vcpu => ret,
                in("x1") r as u64,
                clobber_abi("C"),
            );
        }
        ok("set_simd", ret as ffi::hv_return_t);
    }

    fn counter_freq(&self) -> u64 {
        self.freq
    }

    fn guest_counter(&self) -> u64 {
        unsafe { ffi::mach_absolute_time() - self.offset }
    }

    fn set_guest_counter(&mut self, ticks: u64) {
        self.offset = unsafe { ffi::mach_absolute_time() } - ticks;
        ok("set_vtimer_offset", unsafe {
            ffi::hv_vcpu_set_vtimer_offset(self.vcpu, self.offset)
        });
    }

    fn timer_masked(&self) -> bool {
        let mut masked = false;
        ok("get_vtimer_mask", unsafe {
            ffi::hv_vcpu_get_vtimer_mask(self.vcpu, &mut masked)
        });
        masked
    }

    fn set_timer_masked(&mut self, masked: bool) {
        ok("set_vtimer_mask", unsafe {
            ffi::hv_vcpu_set_vtimer_mask(self.vcpu, masked)
        });
    }

    fn set_irq(&mut self, level: bool) {
        ok("set_pending_interrupt", unsafe {
            ffi::hv_vcpu_set_pending_interrupt(self.vcpu, ffi::INTERRUPT_IRQ, level)
        });
    }

    fn run(&mut self) -> Exit {
        self.pending = None;
        loop {
            ok("hv_vcpu_run", unsafe { ffi::hv_vcpu_run(self.vcpu) });
            let (reason, syndrome, physical_address) = unsafe {
                let exit = &*self.exit;
                (
                    exit.reason,
                    exit.exception.syndrome,
                    exit.exception.physical_address,
                )
            };
            match reason {
                ffi::EXIT_CANCELED => return Exit::Canceled,
                ffi::EXIT_VTIMER_ACTIVATED => return Exit::TimerFired,
                ffi::EXIT_EXCEPTION => {
                    if let Some(decoded) = self.decode(syndrome, physical_address) {
                        return decoded;
                    }
                }
                r => return Exit::Error(format!("unexpected exit reason {r}")),
            }
        }
    }

    fn complete(&mut self, value: u64) {
        if let Some(p) = self.pending.take() {
            if p.read && p.rt != 31 {
                self.set_reg(REG_X0 + p.rt, value & p.mask);
            }
            self.step();
        }
    }
}

impl Hvf {
    fn step(&mut self) {
        let pc = self.reg(REG_PC);
        self.set_reg(REG_PC, pc + 4);
    }

    fn source(&self, rt: u32) -> u64 {
        if rt == 31 { 0 } else { self.reg(REG_X0 + rt) }
    }

    fn decode(&mut self, syndrome: u64, addr: u64) -> Option<Exit> {
        match (syndrome >> 26) & 0x3f {
            EC_WFX => {
                self.step();
                Some(if syndrome & 1 == 0 {
                    Exit::Idle
                } else {
                    Exit::Canceled
                })
            }
            EC_HVC64 => Some(Exit::Hypercall),
            EC_SYSREG => {
                let read = syndrome & 1 == 1;
                let rt = ((syndrome >> 5) & 0x1f) as u32;
                let reg = SysRegAccess {
                    op0: (syndrome >> 20) & 3,
                    op2: (syndrome >> 17) & 7,
                    op1: (syndrome >> 14) & 7,
                    crn: (syndrome >> 10) & 0xf,
                    crm: (syndrome >> 1) & 0xf,
                };
                let write = (!read).then(|| self.source(rt));
                self.pending = Some(Pending {
                    rt,
                    read,
                    mask: u64::MAX,
                });
                Some(Exit::SysReg { reg, write })
            }
            EC_DABT_LOWER => {
                if let Some(dirty) = &mut self.dirty
                    && (dirty.guest..dirty.guest + dirty.size as u64).contains(&addr)
                    && syndrome & (1 << 6) != 0
                {
                    let chunk = ((addr - dirty.guest) as usize) / dirty.chunk_size;
                    dirty.bitmap[chunk / 64] |= 1u64 << (chunk % 64);
                    let ipa = dirty.guest + (chunk * dirty.chunk_size) as u64;
                    ok("hv_vm_protect", unsafe {
                        ffi::hv_vm_protect(ipa, dirty.chunk_size, ffi::MEMORY_RWX)
                    });
                    return None;
                }
                if syndrome & (1 << 24) == 0 {
                    return Some(Exit::Error(format!(
                        "MMIO at 0x{addr:x} without a valid syndrome"
                    )));
                }
                let rt = ((syndrome >> 16) & 0x1f) as u32;
                let read = syndrome & (1 << 6) == 0;
                let size = 1u64 << ((syndrome >> 22) & 3);
                let mask = if size == 8 {
                    u64::MAX
                } else {
                    (1u64 << (size * 8)) - 1
                };
                let write = (!read).then(|| self.source(rt) & mask);
                self.pending = Some(Pending { rt, read, mask });
                Some(Exit::Mmio { addr, size, write })
            }
            ec => Some(Exit::Error(format!(
                "unhandled exception ec=0x{ec:x} syndrome=0x{syndrome:x} pc=0x{:x}",
                self.reg(REG_PC)
            ))),
        }
    }
}
