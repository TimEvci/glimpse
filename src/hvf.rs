use std::ffi::c_void;
use std::time::Duration;

use crate::backend::{Backend, Exit, SYS_REG_MPIDR_EL1};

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

    #[link(name = "Hypervisor", kind = "framework")]
    unsafe extern "C" {
        pub fn hv_vm_create(config: *mut c_void) -> hv_return_t;
        pub fn hv_vm_map(addr: *mut c_void, ipa: u64, size: usize, flags: u64) -> hv_return_t;
        pub fn hv_vm_unmap(ipa: u64, size: usize) -> hv_return_t;
        pub fn hv_vcpu_create(vcpu: *mut hv_vcpu_t, exit: *mut *mut hv_vcpu_exit_t, config: *mut c_void) -> hv_return_t;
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
        pub fn hv_vcpu_set_pending_interrupt(vcpu: hv_vcpu_t, kind: u32, pending: bool) -> hv_return_t;
    }

    unsafe extern "C" {
        pub fn mach_absolute_time() -> u64;
        pub fn mach_timebase_info(info: *mut mach_timebase_info) -> i32;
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
    tb: (u64, u64),
}

impl Backend for Hvf {
    const ID: &'static str = "hvf-arm64";

    fn new() -> Hvf {
        let mut vcpu = 0;
        let mut exit = std::ptr::null_mut();
        let mut tb = ffi::mach_timebase_info { numer: 0, denom: 0 };
        let freq: u64;
        unsafe {
            ok("hv_vm_create", ffi::hv_vm_create(std::ptr::null_mut()));
            ok("hv_vcpu_create", ffi::hv_vcpu_create(&mut vcpu, &mut exit, std::ptr::null_mut()));
            ok("mpidr", ffi::hv_vcpu_set_sys_reg(vcpu, SYS_REG_MPIDR_EL1, 0x8000_0000));
            ffi::mach_timebase_info(&mut tb);
            std::arch::asm!("mrs {}, cntfrq_el0", out(reg) freq);
        }
        let mut hvf = Hvf { vcpu, exit, offset: 0, freq, tb: (tb.numer as u64, tb.denom as u64) };
        hvf.set_guest_counter(0);
        hvf
    }

    fn map_ram(&mut self, host: *mut u8, guest: u64, size: usize) {
        ok("hv_vm_map", unsafe { ffi::hv_vm_map(host as *mut c_void, guest, size, ffi::MEMORY_RWX) });
    }

    fn unmap_ram(&mut self, guest: u64, size: usize) {
        ok("hv_vm_unmap", unsafe { ffi::hv_vm_unmap(guest, size) });
    }

    fn reg(&self, r: u32) -> u64 {
        let mut v = 0;
        ok("get_reg", unsafe { ffi::hv_vcpu_get_reg(self.vcpu, r, &mut v) });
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
        ok("get_simd", unsafe { ffi::hv_vcpu_get_simd_fp_reg(self.vcpu, r, &mut q) });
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
        ok("set_vtimer_offset", unsafe { ffi::hv_vcpu_set_vtimer_offset(self.vcpu, self.offset) });
    }

    fn ticks_to_duration(&self, ticks: u64) -> Duration {
        Duration::from_nanos(ticks * self.tb.0 / self.tb.1)
    }

    fn timer_masked(&self) -> bool {
        let mut masked = false;
        ok("get_vtimer_mask", unsafe { ffi::hv_vcpu_get_vtimer_mask(self.vcpu, &mut masked) });
        masked
    }

    fn set_timer_masked(&mut self, masked: bool) {
        ok("set_vtimer_mask", unsafe { ffi::hv_vcpu_set_vtimer_mask(self.vcpu, masked) });
    }

    fn set_irq(&mut self, level: bool) {
        ok("set_pending_interrupt", unsafe {
            ffi::hv_vcpu_set_pending_interrupt(self.vcpu, ffi::INTERRUPT_IRQ, level)
        });
    }

    fn run(&mut self) -> Exit {
        ok("hv_vcpu_run", unsafe { ffi::hv_vcpu_run(self.vcpu) });
        let exit = unsafe { &*self.exit };
        match exit.reason {
            ffi::EXIT_CANCELED => Exit::Canceled,
            ffi::EXIT_VTIMER_ACTIVATED => Exit::TimerFired,
            ffi::EXIT_EXCEPTION => Exit::Exception {
                syndrome: exit.exception.syndrome,
                ipa: exit.exception.physical_address,
            },
            r => Exit::Other(r),
        }
    }
}
