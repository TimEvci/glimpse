use std::time::Duration;

pub const REG_X0: u32 = 0;
pub const REG_PC: u32 = 31;
pub const REG_CPSR: u32 = 34;

pub const SYS_REG_MPIDR_EL1: u16 = 0xc005;
pub const SYS_REG_CNTV_CTL_EL0: u16 = 0xdf19;
pub const SYS_REG_CNTV_CVAL_EL0: u16 = 0xdf1a;

pub enum Exit {
    Exception { syndrome: u64, ipa: u64 },
    TimerFired,
    Canceled,
    Other(u32),
}

pub trait Backend: Sized {
    const ID: &'static str;
    fn new() -> Self;
    fn map_ram(&mut self, host: *mut u8, guest: u64, size: usize);
    fn unmap_ram(&mut self, guest: u64, size: usize);
    fn reg(&self, r: u32) -> u64;
    fn set_reg(&mut self, r: u32, v: u64);
    fn sys_reg(&self, id: u16) -> Option<u64>;
    fn set_sys_reg(&mut self, id: u16, v: u64) -> bool;
    fn simd(&self, r: u32) -> u128;
    fn set_simd(&mut self, r: u32, q: u128);
    fn counter_freq(&self) -> u64;
    fn guest_counter(&self) -> u64;
    fn set_guest_counter(&mut self, ticks: u64);
    fn ticks_to_duration(&self, ticks: u64) -> Duration;
    fn timer_masked(&self) -> bool;
    fn set_timer_masked(&mut self, masked: bool);
    fn set_irq(&mut self, level: bool);
    fn run(&mut self) -> Exit;
}
