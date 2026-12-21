use std::ffi::{CString, c_char, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::backend::{Backend, Exit};

const KVM_CREATE_VM: u64 = 0xae01;
const KVM_GET_VCPU_MMAP_SIZE: u64 = 0xae04;
const KVM_GET_SUPPORTED_CPUID: u64 = 0xc008_ae05;
const KVM_CREATE_VCPU: u64 = 0xae41;
const KVM_SET_USER_MEMORY_REGION: u64 = 0x4020_ae46;
const KVM_SET_TSS_ADDR: u64 = 0xae47;
const KVM_RUN: u64 = 0xae80;
const KVM_SET_REGS: u64 = 0x4090_ae82;
const KVM_GET_SREGS: u64 = 0x8138_ae83;
const KVM_SET_SREGS: u64 = 0x4138_ae84;
const KVM_INTERRUPT: u64 = 0x4004_ae86;
const KVM_GET_MSRS: u64 = 0xc008_ae88;
const KVM_SET_CPUID2: u64 = 0x4008_ae90;
const KVM_GET_TSC_KHZ: u64 = 0xaea3;
const KVM_SET_DEVICE_ATTR: u64 = 0x4018_aee1;
const KVM_GET_DEVICE_ATTR: u64 = 0x4018_aee2;
const KVM_HAS_DEVICE_ATTR: u64 = 0x4018_aee3;

const KVM_VCPU_TSC_CTRL: u32 = 0;
const KVM_VCPU_TSC_OFFSET: u64 = 0;

const EXIT_IO: u32 = 2;
const EXIT_HLT: u32 = 5;
const EXIT_MMIO: u32 = 6;
const EXIT_IRQ_WINDOW_OPEN: u32 = 7;
const EXIT_SHUTDOWN: u32 = 8;
const EXIT_FAIL_ENTRY: u32 = 9;
const EXIT_INTR: u32 = 10;
const EXIT_INTERNAL_ERROR: u32 = 17;

const IO_IN: u8 = 0;
const IO_OUT: u8 = 1;

const MSR_IA32_TSC: u32 = 0x10;
const PIT_FREQ: u64 = 1_193_182;
const SIGUSR1: i32 = 10;

const BOOT_PARAMS_ADDR: u64 = 0x0000_7000;
const CMDLINE_ADDR: u64 = 0x0002_0000;
const GDT_ADDR: u64 = 0x0000_0500;
const PML4_ADDR: u64 = 0x0000_9000;
const PDPT_ADDR: u64 = 0x0000_a000;
const PD_BASE_ADDR: u64 = 0x0000_b000;
const KERNEL_LOAD_ADDR: u64 = 0x0010_0000;
const STACK_ADDR: u64 = 0x0000_8ff0;
const MAX_LOW_RAM: usize = 0xc000_0000;

unsafe extern "C" {
    fn open(path: *const c_char, flags: i32, ...) -> i32;
    fn close(fd: i32) -> i32;
    fn ioctl(fd: i32, req: u64, ...) -> i32;
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64)
    -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    fn pthread_self() -> usize;
    fn pthread_kill(thread: usize, sig: i32) -> i32;
    fn __errno_location() -> *mut i32;
}

extern "C" fn on_sigusr1(_: i32) {}

fn errno() -> i32 {
    unsafe { *__errno_location() }
}

fn ctl(fd: i32, req: u64, arg: u64) -> Result<i32, i32> {
    let r = unsafe { ioctl(fd, req, arg) };
    if r < 0 { Err(errno()) } else { Ok(r) }
}

#[repr(C)]
struct KvmUserspaceMemoryRegion {
    slot: u32,
    flags: u32,
    guest_phys_addr: u64,
    memory_size: u64,
    userspace_addr: u64,
}

#[repr(C)]
#[derive(Default)]
struct KvmRegs {
    rax: u64,
    rbx: u64,
    rcx: u64,
    rdx: u64,
    rsi: u64,
    rdi: u64,
    rsp: u64,
    rbp: u64,
    r8: u64,
    r9: u64,
    r10: u64,
    r11: u64,
    r12: u64,
    r13: u64,
    r14: u64,
    r15: u64,
    rip: u64,
    rflags: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct KvmSegment {
    base: u64,
    limit: u32,
    selector: u16,
    kind: u8,
    present: u8,
    dpl: u8,
    db: u8,
    s: u8,
    l: u8,
    g: u8,
    avl: u8,
    unusable: u8,
    padding: u8,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct KvmDtable {
    base: u64,
    limit: u16,
    padding: [u16; 3],
}

#[repr(C)]
#[derive(Default)]
struct KvmSregs {
    cs: KvmSegment,
    ds: KvmSegment,
    es: KvmSegment,
    fs: KvmSegment,
    gs: KvmSegment,
    ss: KvmSegment,
    tr: KvmSegment,
    ldt: KvmSegment,
    gdt: KvmDtable,
    idt: KvmDtable,
    cr0: u64,
    cr2: u64,
    cr3: u64,
    cr4: u64,
    cr8: u64,
    efer: u64,
    apic_base: u64,
    interrupt_bitmap: [u64; 4],
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct KvmMsrEntry {
    index: u32,
    reserved: u32,
    data: u64,
}

#[repr(C)]
struct KvmMsrs1 {
    nmsrs: u32,
    pad: u32,
    entry: KvmMsrEntry,
}

#[repr(C)]
struct KvmDeviceAttr {
    flags: u32,
    group: u32,
    attr: u64,
    addr: u64,
}

fn next_tsc_offset(offset: u64, cur_tsc: u64, target_tsc: u64) -> u64 {
    offset.wrapping_add(target_tsc.wrapping_sub(cur_tsc))
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct KvmCpuidEntry2 {
    function: u32,
    index: u32,
    flags: u32,
    eax: u32,
    ebx: u32,
    ecx: u32,
    edx: u32,
    padding: [u32; 3],
}

#[repr(C)]
struct KvmCpuid2 {
    nent: u32,
    padding: u32,
    entries: [KvmCpuidEntry2; 256],
}

pub struct BootLayout {
    pub entry: u64,
    pub boot_params: u64,
    pub gdt: u64,
    pub pml4: u64,
}

pub fn load_bzimage(
    ram: &mut [u8],
    kernel: &[u8],
    initrd: &[u8],
    cmdline: &str,
) -> Result<BootLayout, String> {
    if ram.len() > MAX_LOW_RAM {
        return Err(format!(
            "RAM size 0x{:x} exceeds x86-64 low memory limit 0x{MAX_LOW_RAM:x}",
            ram.len()
        ));
    }
    if kernel.len() < 0x260 {
        return Err("bzImage too small".into());
    }
    if &kernel[0x202..0x206] != b"HdrS" {
        return Err("bzImage missing HdrS signature".into());
    }
    let setup_sects = match kernel[0x1f1] {
        0 => 4usize,
        n => n as usize,
    };
    let setup_size = (setup_sects + 1) * 512;
    if setup_size >= kernel.len() {
        return Err("bzImage setup_sects exceeds file length".into());
    }
    let payload = &kernel[setup_size..];
    let kernel_at = KERNEL_LOAD_ADDR as usize;
    if kernel_at + payload.len() > ram.len() {
        return Err("bzImage payload exceeds guest RAM".into());
    }
    ram[kernel_at..kernel_at + payload.len()].copy_from_slice(payload);

    let initrd_addr_max = u32::from_le_bytes(kernel[0x22c..0x230].try_into().unwrap()) as usize;
    let initrd_limit = if initrd_addr_max == 0 {
        ram.len()
    } else {
        ram.len().min(initrd_addr_max + 1)
    };
    if initrd.len() + 0x0200_0000 > initrd_limit {
        return Err("initrd does not fit in guest RAM".into());
    }
    let initrd_addr = (initrd_limit - initrd.len()) & !0xfff;
    ram[initrd_addr..initrd_addr + initrd.len()].copy_from_slice(initrd);

    let cmd_bytes = cmdline.as_bytes();
    let cmd_at = CMDLINE_ADDR as usize;
    if cmd_at + cmd_bytes.len() + 1 > ram.len() {
        return Err("cmdline exceeds guest RAM".into());
    }
    ram[cmd_at..cmd_at + cmd_bytes.len()].copy_from_slice(cmd_bytes);
    ram[cmd_at + cmd_bytes.len()] = 0;

    let bp = BOOT_PARAMS_ADDR as usize;
    ram[bp..bp + 4096].fill(0);
    let hdr_end = (0x202 + kernel[0x201] as usize).min(kernel.len()).min(4096);
    ram[bp + 0x1f1..bp + hdr_end].copy_from_slice(&kernel[0x1f1..hdr_end]);
    ram[bp + 0x210] = 0xff;
    ram[bp + 0x211] |= 0x01;
    ram[bp + 0x218..bp + 0x21c].copy_from_slice(&(initrd_addr as u32).to_le_bytes());
    ram[bp + 0x21c..bp + 0x220].copy_from_slice(&(initrd.len() as u32).to_le_bytes());
    ram[bp + 0x228..bp + 0x22c].copy_from_slice(&(CMDLINE_ADDR as u32).to_le_bytes());

    let e820: [(u64, u64, u32); 3] = [
        (0x0000_0000, 0x0009_fc00, 1),
        (0x0009_fc00, 0x0006_0400, 2),
        (
            0x0010_0000,
            (ram.len() as u64).saturating_sub(0x0010_0000),
            1,
        ),
    ];
    ram[bp + 0x1e8] = e820.len() as u8;
    for (i, &(addr, size, kind)) in e820.iter().enumerate() {
        let off = bp + 0x2d0 + i * 20;
        ram[off..off + 8].copy_from_slice(&addr.to_le_bytes());
        ram[off + 8..off + 16].copy_from_slice(&size.to_le_bytes());
        ram[off + 16..off + 20].copy_from_slice(&kind.to_le_bytes());
    }

    let gdt_entries: [u64; 4] = [0, 0, 0x00af_9b00_0000_ffff, 0x00cf_9300_0000_ffff];
    let gdt_at = GDT_ADDR as usize;
    for (i, &entry) in gdt_entries.iter().enumerate() {
        ram[gdt_at + i * 8..gdt_at + (i + 1) * 8].copy_from_slice(&entry.to_le_bytes());
    }

    let pml4_at = PML4_ADDR as usize;
    ram[pml4_at..pml4_at + 4096].fill(0);
    ram[pml4_at..pml4_at + 8].copy_from_slice(&(PDPT_ADDR | 0x3).to_le_bytes());

    let pdpt_at = PDPT_ADDR as usize;
    ram[pdpt_at..pdpt_at + 4096].fill(0);
    for i in 0..4u64 {
        let pd_addr = PD_BASE_ADDR + i * 0x1000;
        let off = pdpt_at + (i as usize) * 8;
        ram[off..off + 8].copy_from_slice(&(pd_addr | 0x3).to_le_bytes());
        let pd_at = pd_addr as usize;
        for j in 0..512u64 {
            let phys = (i << 30) | (j << 21);
            let entry = phys | 0x83;
            let p_off = pd_at + (j as usize) * 8;
            ram[p_off..p_off + 8].copy_from_slice(&entry.to_le_bytes());
        }
    }

    let xloadflags = u16::from_le_bytes(kernel[0x236..0x238].try_into().unwrap());
    let entry = if xloadflags & 1 != 0 {
        KERNEL_LOAD_ADDR + 0x200
    } else {
        KERNEL_LOAD_ADDR
    };
    Ok(BootLayout {
        entry,
        boot_params: BOOT_PARAMS_ADDR,
        gdt: GDT_ADDR,
        pml4: PML4_ADDR,
    })
}

pub struct Uart16550 {
    ier: u8,
    lcr: u8,
    mcr: u8,
    scr: u8,
    dll: u8,
    dlm: u8,
    fifo_enabled: bool,
    thre_ip: bool,
    out: Vec<u8>,
}

impl Uart16550 {
    pub fn new() -> Self {
        Self {
            ier: 0,
            lcr: 0,
            mcr: 0,
            scr: 0,
            dll: 0x0c,
            dlm: 0,
            fifo_enabled: false,
            thre_ip: false,
            out: Vec::new(),
        }
    }

    pub fn read(&mut self, off: u16) -> u8 {
        let dlab = self.lcr & 0x80 != 0;
        match off {
            0 if dlab => self.dll,
            0 => 0,
            1 if dlab => self.dlm,
            1 => self.ier,
            2 => {
                let fifo = if self.fifo_enabled { 0xc0 } else { 0 };
                if self.thre_ip && self.ier & 0x02 != 0 {
                    self.thre_ip = false;
                    fifo | 0x02
                } else {
                    fifo | 0x01
                }
            }
            3 => self.lcr,
            4 => self.mcr,
            5 => 0x60,
            6 => {
                if self.mcr & 0x10 != 0 {
                    ((self.mcr & 0x01) << 5)
                        | ((self.mcr & 0x02) << 3)
                        | ((self.mcr & 0x04) << 4)
                        | ((self.mcr & 0x08) << 4)
                } else {
                    0xb0
                }
            }
            7 => self.scr,
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u16, val: u8) -> bool {
        let dlab = self.lcr & 0x80 != 0;
        match off {
            0 if dlab => {
                self.dll = val;
                false
            }
            0 => {
                if self.mcr & 0x10 == 0 {
                    self.out.push(val);
                }
                self.thre_ip = true;
                self.ier & 0x02 != 0
            }
            1 if dlab => {
                self.dlm = val;
                false
            }
            1 => {
                self.ier = val;
                if val & 0x02 != 0 {
                    self.thre_ip = true;
                    true
                } else {
                    false
                }
            }
            2 => {
                self.fifo_enabled = val & 0x01 != 0;
                false
            }
            3 => {
                self.lcr = val;
                false
            }
            4 => {
                self.mcr = val;
                false
            }
            7 => {
                self.scr = val;
                false
            }
            _ => false,
        }
    }

    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }

    pub fn has_newline(&self) -> bool {
        self.out.contains(&b'\n')
    }
}

struct PicChip {
    icw_state: u8,
    icw4_needed: bool,
    vector_offset: u8,
    imr: u8,
    irr: u8,
    isr: u8,
    read_isr: bool,
    auto_eoi: bool,
}

impl PicChip {
    fn new(vector_offset: u8) -> Self {
        Self {
            icw_state: 0,
            icw4_needed: false,
            vector_offset,
            imr: 0xff,
            irr: 0,
            isr: 0,
            read_isr: false,
            auto_eoi: false,
        }
    }

    fn read_cmd(&self) -> u8 {
        if self.read_isr { self.isr } else { self.irr }
    }

    fn read_data(&self) -> u8 {
        self.imr
    }

    fn write_cmd(&mut self, val: u8) {
        if val & 0x10 != 0 {
            self.icw4_needed = val & 0x01 != 0;
            self.icw_state = 1;
            self.imr = 0;
            self.isr = 0;
            self.irr = 0;
            self.read_isr = false;
            self.auto_eoi = false;
        } else if val & 0x08 == 0 {
            match val & 0xe0 {
                0x20 => {
                    if self.isr != 0 {
                        let bit = self.isr.trailing_zeros();
                        self.isr &= !(1u8 << bit);
                    }
                }
                0x60 => {
                    self.isr &= !(1u8 << (val & 0x07));
                }
                _ => {}
            }
        } else if val & 0x02 != 0 {
            self.read_isr = val & 0x01 != 0;
        }
    }

    fn write_data(&mut self, val: u8) {
        match self.icw_state {
            1 => {
                self.vector_offset = val & 0xf8;
                self.icw_state = 2;
            }
            2 => {
                self.icw_state = if self.icw4_needed { 3 } else { 0 };
            }
            3 => {
                self.auto_eoi = val & 0x02 != 0;
                self.icw_state = 0;
            }
            _ => {
                self.imr = val;
            }
        }
    }

    fn highest_pending(&self) -> Option<u8> {
        let pending = self.irr & !self.imr;
        if pending == 0 {
            return None;
        }
        let bit = pending.trailing_zeros() as u8;
        if self.isr != 0 && (self.isr.trailing_zeros() as u8) <= bit {
            return None;
        }
        Some(bit)
    }

    fn ack(&mut self, bit: u8) -> u8 {
        self.irr &= !(1u8 << bit);
        if !self.auto_eoi {
            self.isr |= 1u8 << bit;
        }
        self.vector_offset.wrapping_add(bit)
    }
}

pub struct Pic8259 {
    master: PicChip,
    slave: PicChip,
}

impl Pic8259 {
    pub fn new() -> Self {
        Self {
            master: PicChip::new(0x08),
            slave: PicChip::new(0x70),
        }
    }

    pub fn read(&self, port: u16) -> u8 {
        match port {
            0x20 => self.master.read_cmd(),
            0x21 => self.master.read_data(),
            0xa0 => self.slave.read_cmd(),
            0xa1 => self.slave.read_data(),
            _ => 0xff,
        }
    }

    pub fn write(&mut self, port: u16, val: u8) {
        match port {
            0x20 => self.master.write_cmd(val),
            0x21 => self.master.write_data(val),
            0xa0 => self.slave.write_cmd(val),
            0xa1 => self.slave.write_data(val),
            _ => {}
        }
    }

    pub fn raise(&mut self, irq: u8) {
        if irq < 8 {
            self.master.irr |= 1u8 << irq;
        } else if irq < 16 {
            self.slave.irr |= 1u8 << (irq - 8);
            self.master.irr |= 1u8 << 2;
        }
    }

    pub fn has_pending(&self) -> bool {
        let Some(bit) = self.master.highest_pending() else {
            return false;
        };
        if bit == 2 {
            self.slave.highest_pending().is_some()
        } else {
            true
        }
    }

    pub fn next_vector(&mut self) -> Option<u8> {
        let bit = self.master.highest_pending()?;
        if bit == 2 {
            let sbit = self.slave.highest_pending()?;
            let vec = self.slave.ack(sbit);
            if self.slave.irr & !self.slave.imr == 0 {
                self.master.irr &= !(1u8 << 2);
            }
            if !self.master.auto_eoi {
                self.master.isr |= 1u8 << 2;
            }
            Some(vec)
        } else {
            Some(self.master.ack(bit))
        }
    }
}

struct PitChannel {
    mode: u8,
    access: u8,
    reload: u16,
    low_byte: u8,
    write_hi: bool,
    read_hi: bool,
    latched: u16,
    latched_bytes: u8,
    armed: bool,
    start_tsc: u64,
    deadline_tsc: u64,
    period_tsc: u64,
}

impl PitChannel {
    fn new() -> Self {
        Self {
            mode: 3,
            access: 3,
            reload: 0,
            low_byte: 0,
            write_hi: false,
            read_hi: false,
            latched: 0,
            latched_bytes: 0,
            armed: false,
            start_tsc: 0,
            deadline_tsc: 0,
            period_tsc: 0,
        }
    }

    fn reload_ticks(&self) -> u64 {
        if self.reload == 0 {
            65536
        } else {
            self.reload as u64
        }
    }

    fn is_periodic(&self) -> bool {
        matches!(self.mode, 2 | 3 | 6 | 7)
    }

    fn count_at(&self, now_tsc: u64, tsc_hz: u64) -> u16 {
        if !self.armed {
            return 0;
        }
        let elapsed_tsc = now_tsc.saturating_sub(self.start_tsc);
        let elapsed_pit = ((elapsed_tsc as u128) * (PIT_FREQ as u128) / (tsc_hz as u128)) as u64;
        let ticks = self.reload_ticks();
        if self.is_periodic() {
            (ticks - (elapsed_pit % ticks)) as u16
        } else {
            ticks.saturating_sub(elapsed_pit) as u16
        }
    }

    fn output_high(&self, now_tsc: u64) -> bool {
        !self.armed || now_tsc >= self.deadline_tsc
    }
}

pub struct Pit8254 {
    tsc_hz: u64,
    channels: [PitChannel; 3],
    port61: u8,
}

impl Pit8254 {
    pub fn new(tsc_hz: u64) -> Self {
        Self {
            tsc_hz: tsc_hz.max(1),
            channels: [PitChannel::new(), PitChannel::new(), PitChannel::new()],
            port61: 0,
        }
    }

    fn pit_to_tsc(&self, pit_ticks: u64) -> u64 {
        (((pit_ticks as u128) * (self.tsc_hz as u128)).div_ceil(PIT_FREQ as u128)) as u64
    }

    pub fn write_cmd(&mut self, val: u8, now_tsc: u64) {
        let ch_idx = (val >> 6) as usize;
        if ch_idx == 3 {
            if val & 0x20 == 0 {
                for i in 0..3 {
                    if val & (1 << (i + 1)) != 0 {
                        let cnt = self.channels[i].count_at(now_tsc, self.tsc_hz);
                        self.channels[i].latched = cnt;
                        self.channels[i].latched_bytes = 2;
                    }
                }
            }
            return;
        }
        let access = (val >> 4) & 0x03;
        if access == 0 {
            let cnt = self.channels[ch_idx].count_at(now_tsc, self.tsc_hz);
            self.channels[ch_idx].latched = cnt;
            self.channels[ch_idx].latched_bytes = 2;
            return;
        }
        let ch = &mut self.channels[ch_idx];
        ch.access = access;
        ch.mode = (val >> 1) & 0x07;
        ch.write_hi = false;
        ch.read_hi = false;
        ch.latched_bytes = 0;
        ch.armed = false;
    }

    pub fn write_data(&mut self, ch_idx: usize, val: u8, now_tsc: u64) {
        let reload = {
            let ch = &mut self.channels[ch_idx];
            match ch.access {
                1 => Some(val as u16),
                2 => Some((val as u16) << 8),
                _ => {
                    if !ch.write_hi {
                        ch.low_byte = val;
                        ch.write_hi = true;
                        None
                    } else {
                        ch.write_hi = false;
                        Some(ch.low_byte as u16 | ((val as u16) << 8))
                    }
                }
            }
        };
        if let Some(r) = reload {
            let ticks = if r == 0 { 65536 } else { r as u64 };
            let delta = self.pit_to_tsc(ticks);
            let ch = &mut self.channels[ch_idx];
            ch.reload = r;
            ch.start_tsc = now_tsc;
            ch.period_tsc = delta;
            ch.deadline_tsc = now_tsc.saturating_add(delta);
            ch.armed = true;
        }
    }

    pub fn read_data(&mut self, ch_idx: usize, now_tsc: u64) -> u8 {
        let ch = &mut self.channels[ch_idx];
        if ch.latched_bytes == 2 {
            ch.latched_bytes = 1;
            return ch.latched as u8;
        }
        if ch.latched_bytes == 1 {
            ch.latched_bytes = 0;
            return (ch.latched >> 8) as u8;
        }
        let cnt = ch.count_at(now_tsc, self.tsc_hz);
        match ch.access {
            1 => cnt as u8,
            2 => (cnt >> 8) as u8,
            _ => {
                if !ch.read_hi {
                    ch.read_hi = true;
                    cnt as u8
                } else {
                    ch.read_hi = false;
                    (cnt >> 8) as u8
                }
            }
        }
    }

    pub fn read_port61(&mut self, now_tsc: u64) -> u8 {
        self.port61 ^= 0x10;
        let out2 = if self.channels[2].output_high(now_tsc) {
            0x20
        } else {
            0
        };
        (self.port61 & 0x1f) | out2
    }

    pub fn write_port61(&mut self, val: u8, now_tsc: u64) {
        let prev_gate = self.port61 & 1;
        self.port61 = (self.port61 & 0x10) | (val & 0x0f);
        if prev_gate == 0 && (val & 1) != 0 && self.channels[2].armed {
            let delta = self.channels[2].period_tsc;
            self.channels[2].start_tsc = now_tsc;
            self.channels[2].deadline_tsc = now_tsc.saturating_add(delta);
        }
    }

    pub fn ch0_deadline(&self) -> Option<u64> {
        let ch = &self.channels[0];
        ch.armed.then_some(ch.deadline_tsc)
    }

    pub fn poll_ch0(&mut self, now_tsc: u64) -> bool {
        let ch = &mut self.channels[0];
        if !ch.armed || now_tsc < ch.deadline_tsc {
            return false;
        }
        if ch.is_periodic() && ch.period_tsc > 0 {
            let passed = (now_tsc - ch.deadline_tsc) / ch.period_tsc + 1;
            ch.deadline_tsc = ch.deadline_tsc.saturating_add(passed * ch.period_tsc);
        } else {
            ch.armed = false;
        }
        true
    }
}

pub struct Kvm {
    kvm_fd: i32,
    vm_fd: i32,
    vcpu_fd: i32,
    run: *mut u8,
    run_size: usize,
    tsc_hz: u64,
    mmio_read_len: usize,
    uart: Uart16550,
    pic: Pic8259,
    pit: Pit8254,
    in_kvm: Arc<AtomicBool>,
    stop_kicker: Arc<AtomicBool>,
    kicker: Option<std::thread::JoinHandle<()>>,
}

impl Kvm {
    fn run_at<T: Copy>(&self, off: usize) -> T {
        unsafe { (self.run.add(off) as *const T).read_unaligned() }
    }

    fn run_write<T: Copy>(&self, off: usize, val: T) {
        unsafe { (self.run.add(off) as *mut T).write_unaligned(val) }
    }

    fn setup_cpuid(kvm_fd: i32, vcpu_fd: i32, tsc_khz: u32) {
        let mut cpuid = KvmCpuid2 {
            nent: 256,
            padding: 0,
            entries: [KvmCpuidEntry2::default(); 256],
        };
        ctl(
            kvm_fd,
            KVM_GET_SUPPORTED_CPUID,
            &mut cpuid as *mut KvmCpuid2 as u64,
        )
        .expect("KVM_GET_SUPPORTED_CPUID");

        let mut out = KvmCpuid2 {
            nent: 0,
            padding: 0,
            entries: [KvmCpuidEntry2::default(); 256],
        };
        let mut has_leaf_15 = false;
        let mut has_leaf_80000007 = false;
        let (denom, numer, crystal_hz) = if tsc_khz <= 4_294_000 {
            (1u32, 1u32, tsc_khz * 1000)
        } else {
            (1u32, 2u32, (tsc_khz / 2) * 1000)
        };

        for mut e in cpuid
            .entries
            .into_iter()
            .take((cpuid.nent as usize).min(256))
        {
            if (0x4000_0000..=0x4000_ffff).contains(&e.function) {
                continue;
            }
            match e.function {
                0x0 => {
                    if e.eax < 0x15 {
                        e.eax = 0x15;
                    }
                }
                0x1 => {
                    e.edx &= !(1 << 9);
                    e.ecx &= !((1 << 21) | (1 << 24) | (1 << 31));
                }
                0x15 => {
                    has_leaf_15 = true;
                    e.eax = denom;
                    e.ebx = numer;
                    e.ecx = crystal_hz;
                    e.edx = 0;
                }
                0x8000_0007 => {
                    has_leaf_80000007 = true;
                    e.edx |= 1 << 8;
                }
                _ => {}
            }
            if (out.nent as usize) < 256 {
                out.entries[out.nent as usize] = e;
                out.nent += 1;
            }
        }
        if !has_leaf_15 && (out.nent as usize) < 256 {
            out.entries[out.nent as usize] = KvmCpuidEntry2 {
                function: 0x15,
                eax: denom,
                ebx: numer,
                ecx: crystal_hz,
                ..Default::default()
            };
            out.nent += 1;
        }
        if !has_leaf_80000007 && (out.nent as usize) < 256 {
            out.entries[out.nent as usize] = KvmCpuidEntry2 {
                function: 0x8000_0007,
                edx: 1 << 8,
                ..Default::default()
            };
            out.nent += 1;
        }
        ctl(vcpu_fd, KVM_SET_CPUID2, &out as *const KvmCpuid2 as u64).expect("KVM_SET_CPUID2");
    }

    pub fn init_boot(&mut self, layout: &BootLayout) {
        let mut sregs = KvmSregs::default();
        ctl(
            self.vcpu_fd,
            KVM_GET_SREGS,
            &mut sregs as *mut KvmSregs as u64,
        )
        .expect("KVM_GET_SREGS");

        let code = KvmSegment {
            base: 0,
            limit: 0xffff_ffff,
            selector: 0x10,
            kind: 0xb,
            present: 1,
            dpl: 0,
            db: 0,
            s: 1,
            l: 1,
            g: 1,
            avl: 0,
            unusable: 0,
            padding: 0,
        };
        let data = KvmSegment {
            base: 0,
            limit: 0xffff_ffff,
            selector: 0x18,
            kind: 0x3,
            present: 1,
            dpl: 0,
            db: 1,
            s: 1,
            l: 0,
            g: 1,
            avl: 0,
            unusable: 0,
            padding: 0,
        };
        sregs.cs = code;
        sregs.ds = data;
        sregs.es = data;
        sregs.fs = data;
        sregs.gs = data;
        sregs.ss = data;
        sregs.gdt = KvmDtable {
            base: layout.gdt,
            limit: 31,
            padding: [0; 3],
        };
        sregs.cr0 = 0x8005_0033;
        sregs.cr3 = layout.pml4;
        sregs.cr4 = 0x0620;
        sregs.efer = 0x0500;
        ctl(
            self.vcpu_fd,
            KVM_SET_SREGS,
            &sregs as *const KvmSregs as u64,
        )
        .expect("KVM_SET_SREGS");

        let regs = KvmRegs {
            rsi: layout.boot_params,
            rsp: STACK_ADDR,
            rip: layout.entry,
            rflags: 0x2,
            ..Default::default()
        };
        ctl(self.vcpu_fd, KVM_SET_REGS, &regs as *const KvmRegs as u64).expect("KVM_SET_REGS");
        self.set_guest_counter(0);
    }

    fn handle_io(&mut self) -> Option<&'static str> {
        let dir: u8 = self.run_at(32);
        let size: u8 = self.run_at(33);
        let port: u16 = self.run_at(34);
        let count: u32 = self.run_at(36);
        let data_off: u64 = self.run_at(40);
        let now = self.guest_counter();

        for i in 0..count as usize {
            let off = data_off as usize + i * size as usize;
            if dir == IO_OUT {
                let val: u8 = self.run_at(off);
                match port {
                    0x20..=0x21 | 0xa0..=0xa1 => self.pic.write(port, val),
                    0x40..=0x42 => self.pit.write_data((port - 0x40) as usize, val, now),
                    0x43 => self.pit.write_cmd(val, now),
                    0x61 => self.pit.write_port61(val, now),
                    0x64 if val == 0xfe => return Some("reset"),
                    0x3f8..=0x3ff if self.uart.write(port - 0x3f8, val) => {
                        self.pic.raise(4);
                    }
                    _ => {}
                }
            } else if dir == IO_IN {
                let val: u32 = match port {
                    0x20..=0x21 | 0xa0..=0xa1 => self.pic.read(port) as u32,
                    0x40..=0x42 => self.pit.read_data((port - 0x40) as usize, now) as u32,
                    0x61 => self.pit.read_port61(now) as u32,
                    0x3f8..=0x3ff => self.uart.read(port - 0x3f8) as u32,
                    0x2f8..=0x2ff | 0x3e8..=0x3ef | 0x2e8..=0x2ef => 0xff,
                    0xcf8..=0xcff => 0xffff_ffff,
                    _ => 0,
                };
                match size {
                    1 => self.run_write::<u8>(off, val as u8),
                    2 => self.run_write::<u16>(off, val as u16),
                    4 => self.run_write::<u32>(off, val),
                    _ => {}
                }
            }
        }
        None
    }

    fn get_tsc_offset(&self) -> u64 {
        let mut offset = 0u64;
        let attr = KvmDeviceAttr {
            flags: 0,
            group: KVM_VCPU_TSC_CTRL,
            attr: KVM_VCPU_TSC_OFFSET,
            addr: &mut offset as *mut u64 as u64,
        };
        ctl(
            self.vcpu_fd,
            KVM_GET_DEVICE_ATTR,
            &attr as *const KvmDeviceAttr as u64,
        )
        .expect("KVM_GET_DEVICE_ATTR KVM_VCPU_TSC_OFFSET failed (requires Linux >= 5.16)");
        offset
    }

    fn set_tsc_offset(&self, offset: u64) {
        let attr = KvmDeviceAttr {
            flags: 0,
            group: KVM_VCPU_TSC_CTRL,
            attr: KVM_VCPU_TSC_OFFSET,
            addr: &offset as *const u64 as u64,
        };
        ctl(
            self.vcpu_fd,
            KVM_SET_DEVICE_ATTR,
            &attr as *const KvmDeviceAttr as u64,
        )
        .expect("KVM_SET_DEVICE_ATTR KVM_VCPU_TSC_OFFSET failed (requires Linux >= 5.16)");
    }

    fn deliver_irq(&mut self) {
        let now = self.guest_counter();
        if self.pit.poll_ch0(now) {
            self.pic.raise(0);
        }
        if !self.pic.has_pending() {
            self.run_write::<u8>(0, 0);
            return;
        }
        let ready: u8 = self.run_at(12);
        if ready != 0 {
            self.run_write::<u8>(0, 0);
            if let Some(vec) = self.pic.next_vector() {
                let irq = vec as u32;
                let _ = ctl(self.vcpu_fd, KVM_INTERRUPT, &irq as *const u32 as u64);
            }
        } else {
            self.run_write::<u8>(0, 1);
        }
    }
}

impl Backend for Kvm {
    const ID: &'static str = "kvm-x86_64";

    fn new() -> Self {
        let path = CString::new("/dev/kvm").unwrap();
        let kvm_fd = unsafe { open(path.as_ptr(), 0x80002) };
        assert!(kvm_fd >= 0, "open /dev/kvm failed: errno {}", errno());
        let vm_fd = ctl(kvm_fd, KVM_CREATE_VM, 0).expect("KVM_CREATE_VM");
        let _ = ctl(vm_fd, KVM_SET_TSS_ADDR, 0xfffb_d000);
        let vcpu_fd = ctl(vm_fd, KVM_CREATE_VCPU, 0).expect("KVM_CREATE_VCPU");
        let tsc_attr = KvmDeviceAttr {
            flags: 0,
            group: KVM_VCPU_TSC_CTRL,
            attr: KVM_VCPU_TSC_OFFSET,
            addr: 0,
        };
        if ctl(
            vcpu_fd,
            KVM_HAS_DEVICE_ATTR,
            &tsc_attr as *const KvmDeviceAttr as u64,
        )
        .is_err()
        {
            eprintln!("kvm-x86_64: KVM_VCPU_TSC_OFFSET not supported (requires Linux >= 5.16)");
            unsafe {
                close(vcpu_fd);
                close(vm_fd);
                close(kvm_fd);
            }
            std::process::exit(2);
        }
        let run_size =
            ctl(kvm_fd, KVM_GET_VCPU_MMAP_SIZE, 0).expect("KVM_GET_VCPU_MMAP_SIZE") as usize;
        let run = unsafe { mmap(std::ptr::null_mut(), run_size, 3, 1, vcpu_fd, 0) };
        assert!(run as isize != -1, "mmap kvm_run failed: errno {}", errno());

        let tsc_khz = match ctl(vcpu_fd, KVM_GET_TSC_KHZ, 0) {
            Ok(khz) if khz > 0 => khz as u32,
            _ => 2_000_000,
        };
        Self::setup_cpuid(kvm_fd, vcpu_fd, tsc_khz);
        let tsc_hz = tsc_khz as u64 * 1000;

        unsafe { signal(SIGUSR1, on_sigusr1) };
        let vcpu_thread = unsafe { pthread_self() };
        let in_kvm = Arc::new(AtomicBool::new(false));
        let stop_kicker = Arc::new(AtomicBool::new(false));
        let in_kvm_bg = Arc::clone(&in_kvm);
        let stop_bg = Arc::clone(&stop_kicker);
        let kicker = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(2));
                if in_kvm_bg.load(Ordering::Acquire) {
                    unsafe { pthread_kill(vcpu_thread, SIGUSR1) };
                }
            }
        });

        Self {
            kvm_fd,
            vm_fd,
            vcpu_fd,
            run: run.cast(),
            run_size,
            tsc_hz,
            mmio_read_len: 0,
            uart: Uart16550::new(),
            pic: Pic8259::new(),
            pit: Pit8254::new(tsc_hz),
            in_kvm,
            stop_kicker,
            kicker: Some(kicker),
        }
    }

    fn map_ram(&mut self, host: *mut u8, guest: u64, size: usize) {
        let region = KvmUserspaceMemoryRegion {
            slot: 0,
            flags: 0,
            guest_phys_addr: guest,
            memory_size: size as u64,
            userspace_addr: host as u64,
        };
        ctl(
            self.vm_fd,
            KVM_SET_USER_MEMORY_REGION,
            &region as *const KvmUserspaceMemoryRegion as u64,
        )
        .expect("KVM_SET_USER_MEMORY_REGION");
    }

    fn unmap_ram(&mut self, guest: u64, _size: usize) {
        let region = KvmUserspaceMemoryRegion {
            slot: 0,
            flags: 0,
            guest_phys_addr: guest,
            memory_size: 0,
            userspace_addr: 0,
        };
        ctl(
            self.vm_fd,
            KVM_SET_USER_MEMORY_REGION,
            &region as *const KvmUserspaceMemoryRegion as u64,
        )
        .expect("KVM_SET_USER_MEMORY_REGION unmap");
    }

    fn reg(&self, _r: u32) -> u64 {
        0
    }

    fn set_reg(&mut self, _r: u32, _v: u64) {}

    fn sys_reg(&self, _id: u16) -> Option<u64> {
        None
    }

    fn set_sys_reg(&mut self, _id: u16, _v: u64) -> bool {
        false
    }

    fn simd(&self, _r: u32) -> u128 {
        0
    }

    fn set_simd(&mut self, _r: u32, _q: u128) {}

    fn counter_freq(&self) -> u64 {
        self.tsc_hz
    }

    fn guest_counter(&self) -> u64 {
        let mut msrs = KvmMsrs1 {
            nmsrs: 1,
            pad: 0,
            entry: KvmMsrEntry {
                index: MSR_IA32_TSC,
                reserved: 0,
                data: 0,
            },
        };
        ctl(
            self.vcpu_fd,
            KVM_GET_MSRS,
            &mut msrs as *mut KvmMsrs1 as u64,
        )
        .expect("KVM_GET_MSRS");
        msrs.entry.data
    }

    fn set_guest_counter(&mut self, ticks: u64) {
        let offset = self.get_tsc_offset();
        let cur = self.guest_counter();
        self.set_tsc_offset(next_tsc_offset(offset, cur, ticks));
    }

    fn timer_masked(&self) -> bool {
        false
    }

    fn set_timer_masked(&mut self, _masked: bool) {}

    fn set_irq(&mut self, _level: bool) {}

    fn take_console(&mut self) -> Vec<u8> {
        self.uart.take_output()
    }

    fn has_pending_irq(&self) -> bool {
        self.pic.has_pending()
    }

    fn interrupts_enabled(&self) -> bool {
        self.run_at::<u8>(13) != 0
    }

    fn pit_deadline(&self) -> Option<u64> {
        self.pit.ch0_deadline()
    }

    fn fire_pit(&mut self, now_tsc: u64) {
        if self.pit.poll_ch0(now_tsc) {
            self.pic.raise(0);
        }
    }

    fn run(&mut self) -> Exit {
        self.mmio_read_len = 0;
        for _ in 0..256 {
            self.deliver_irq();
            let arm_kick = self.pit.ch0_deadline().is_some();
            if arm_kick {
                self.in_kvm.store(true, Ordering::Release);
            }
            let r = ctl(self.vcpu_fd, KVM_RUN, 0);
            if arm_kick {
                self.in_kvm.store(false, Ordering::Release);
            }
            if let Err(e) = r {
                if e == 4 {
                    return Exit::Canceled;
                }
                return Exit::Error(format!("KVM_RUN errno {e}"));
            }
            let reason: u32 = self.run_at(8);
            match reason {
                EXIT_IO => {
                    if let Some(why) = self.handle_io() {
                        return Exit::Error(why.into());
                    }
                    if self.uart.has_newline() {
                        return Exit::Canceled;
                    }
                }
                EXIT_IRQ_WINDOW_OPEN => {}
                EXIT_INTR => return Exit::Canceled,
                EXIT_HLT => return Exit::Idle,
                EXIT_MMIO => {
                    let addr: u64 = self.run_at(32);
                    let data: [u8; 8] = self.run_at(40);
                    let len: u32 = self.run_at(48);
                    let is_write: u8 = self.run_at(52);
                    let write = if is_write != 0 {
                        Some(u64::from_le_bytes(data))
                    } else {
                        self.mmio_read_len = (len as usize).min(8);
                        None
                    };
                    return Exit::Mmio {
                        addr,
                        size: len as u64,
                        write,
                    };
                }
                EXIT_SHUTDOWN => return Exit::Error("guest shutdown".into()),
                EXIT_FAIL_ENTRY => {
                    let hw: u64 = self.run_at(32);
                    return Exit::Error(format!("KVM_EXIT_FAIL_ENTRY 0x{hw:x}"));
                }
                EXIT_INTERNAL_ERROR => {
                    let sub: u32 = self.run_at(32);
                    return Exit::Error(format!("KVM_EXIT_INTERNAL_ERROR {sub}"));
                }
                r => return Exit::Error(format!("unexpected KVM exit {r}")),
            }
        }
        Exit::Canceled
    }

    fn complete(&mut self, value: u64) {
        if self.mmio_read_len > 0 {
            let bytes = value.to_le_bytes();
            for (i, &b) in bytes.iter().take(self.mmio_read_len).enumerate() {
                self.run_write::<u8>(40 + i, b);
            }
            self.mmio_read_len = 0;
        }
    }

    fn destroy(&mut self) {
        self.stop_kicker.store(true, Ordering::Relaxed);
        if let Some(h) = self.kicker.take() {
            let _ = h.join();
        }
        unsafe {
            if !self.run.is_null() {
                munmap(self.run.cast(), self.run_size);
                self.run = std::ptr::null_mut();
            }
            if self.vcpu_fd >= 0 {
                close(self.vcpu_fd);
                self.vcpu_fd = -1;
            }
            if self.vm_fd >= 0 {
                close(self.vm_fd);
                self.vm_fd = -1;
            }
            if self.kvm_fd >= 0 {
                close(self.kvm_fd);
                self.kvm_fd = -1;
            }
        }
    }
}

impl Drop for Kvm {
    fn drop(&mut self) {
        self.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uart_loopback_and_tx() {
        let mut u = Uart16550::new();
        u.write(7, 0x5a);
        assert_eq!(u.read(7), 0x5a);
        assert_eq!(u.read(5), 0x60);
        u.write(4, 0x10 | 0x03);
        assert_eq!(u.read(6), 0x30);
        u.write(0, b'X');
        assert!(u.take_output().is_empty());
        u.write(4, 0x03);
        u.write(0, b'A');
        u.write(0, b'\n');
        assert!(u.has_newline());
        assert_eq!(u.take_output(), b"A\n");
    }

    #[test]
    fn pic_icw_priority_and_eoi() {
        let mut p = Pic8259::new();
        p.write(0x20, 0x11);
        p.write(0x21, 0x20);
        p.write(0x21, 0x04);
        p.write(0x21, 0x01);
        p.write(0x21, 0xee);
        p.raise(4);
        p.raise(0);
        assert!(p.has_pending());
        assert_eq!(p.next_vector(), Some(0x20));
        assert_eq!(p.next_vector(), None);
        p.write(0x20, 0x60);
        assert_eq!(p.next_vector(), Some(0x24));
        p.write(0x20, 0x20);
        assert!(!p.has_pending());
    }

    #[test]
    fn pit_oneshot_and_periodic() {
        let tsc_hz = 2_000_000_000;
        let mut pit = Pit8254::new(tsc_hz);
        pit.write_cmd(0x30, 1000);
        pit.write_data(0, 0x99, 1000);
        assert!(pit.ch0_deadline().is_none());
        pit.write_data(0, 0x04, 1000);
        let d = pit.ch0_deadline().unwrap();
        assert!(d > 1000);
        assert!(!pit.poll_ch0(d - 1));
        assert!(pit.poll_ch0(d));
        assert!(pit.ch0_deadline().is_none());

        pit.write_cmd(0x34, d);
        pit.write_data(0, 0x00, d);
        pit.write_data(0, 0x10, d);
        let d1 = pit.ch0_deadline().unwrap();
        assert!(pit.poll_ch0(d1));
        let d2 = pit.ch0_deadline().unwrap();
        assert!(d2 > d1);
    }

    #[test]
    fn bzimage_loader_populates_boot_params_and_tables() {
        let mut ram = vec![0u8; 64 << 20];
        let mut kernel = vec![0u8; 4096];
        kernel[0x1f1] = 2;
        kernel[0x201] = 0x50;
        kernel[0x202..0x206].copy_from_slice(b"HdrS");
        kernel[0x22c..0x230].copy_from_slice(&0x3fff_ffffu32.to_le_bytes());
        kernel[0x236..0x238].copy_from_slice(&1u16.to_le_bytes());
        let payload_start = 3 * 512;
        kernel[payload_start..payload_start + 4].copy_from_slice(b"KRNL");
        let initrd = b"INITRD";
        let layout = load_bzimage(&mut ram, &kernel, initrd, "console=ttyS0 rdinit=/init")
            .expect("load_bzimage");
        assert_eq!(layout.entry, KERNEL_LOAD_ADDR + 0x200);
        assert_eq!(
            &ram[KERNEL_LOAD_ADDR as usize..KERNEL_LOAD_ADDR as usize + 4],
            b"KRNL"
        );
        let bp = layout.boot_params as usize;
        assert_eq!(ram[bp + 0x1e8], 3);
        let initrd_addr = u32::from_le_bytes(ram[bp + 0x218..bp + 0x21c].try_into().unwrap());
        let initrd_len = u32::from_le_bytes(ram[bp + 0x21c..bp + 0x220].try_into().unwrap());
        assert_eq!(initrd_len as usize, initrd.len());
        assert_eq!(
            &ram[initrd_addr as usize..initrd_addr as usize + initrd.len()],
            initrd
        );
        let cmd_ptr = u32::from_le_bytes(ram[bp + 0x228..bp + 0x22c].try_into().unwrap()) as usize;
        assert!(ram[cmd_ptr..].starts_with(b"console=ttyS0 rdinit=/init\0"));
        let pml4_e0 = u64::from_le_bytes(
            ram[layout.pml4 as usize..layout.pml4 as usize + 8]
                .try_into()
                .unwrap(),
        );
        assert_eq!(pml4_e0, PDPT_ADDR | 0x3);
    }

    #[test]
    fn tsc_offset_jump_and_reset() {
        let host_tsc = 0x1234_5678_9abc_def0u64;
        let offset = 0u64.wrapping_sub(host_tsc);
        let cur = host_tsc.wrapping_add(offset);
        assert_eq!(cur, 0);

        let target = 100_000_000u64;
        let new_offset = next_tsc_offset(offset, cur, target);
        assert_eq!(host_tsc.wrapping_add(new_offset), target);

        let reset_offset = next_tsc_offset(new_offset, target, 0);
        assert_eq!(host_tsc.wrapping_add(reset_offset), 0);
    }
}
