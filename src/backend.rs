pub const REG_X0: u32 = 0;
pub const REG_PC: u32 = 31;
pub const REG_CPSR: u32 = 34;

pub const SYS_REG_MPIDR_EL1: u16 = 0xc005;
pub const SYS_REG_CNTV_CTL_EL0: u16 = 0xdf19;
pub const SYS_REG_CNTV_CVAL_EL0: u16 = 0xdf1a;

pub struct SysRegAccess {
    pub op0: u64,
    pub op1: u64,
    pub crn: u64,
    pub crm: u64,
    pub op2: u64,
}

/// A decoded guest exit. After `Mmio` and `SysReg`, call `Backend::complete` once with the
/// read result (any value for a write); the back end writes the target register and steps the PC.
pub enum Exit {
    Mmio {
        addr: u64,
        size: u64,
        write: Option<u64>,
    },
    SysReg {
        reg: SysRegAccess,
        write: Option<u64>,
    },
    Hypercall,
    Idle,
    /// The guest virtual timer fired. The back end masks it until `set_timer_masked(false)`.
    TimerFired,
    Canceled,
    Error(String),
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
    fn timer_masked(&self) -> bool;
    fn set_timer_masked(&mut self, masked: bool);
    fn set_irq(&mut self, level: bool);
    #[cfg(target_arch = "x86_64")]
    fn take_console(&mut self) -> Vec<u8> {
        Vec::new()
    }
    #[cfg(target_arch = "x86_64")]
    fn has_pending_irq(&self) -> bool {
        false
    }
    #[cfg(target_arch = "x86_64")]
    fn interrupts_enabled(&self) -> bool {
        true
    }
    #[cfg(target_arch = "x86_64")]
    fn pit_deadline(&self) -> Option<u64> {
        None
    }
    #[cfg(target_arch = "x86_64")]
    fn fire_pit(&mut self, _now: u64) {}
    fn run(&mut self) -> Exit;
    fn complete(&mut self, value: u64);
    /// Destroys the VM and its vCPU so that the process can fork; call `unmap_ram` first.
    /// The value must not be used afterwards.
    fn destroy(&mut self);
}
