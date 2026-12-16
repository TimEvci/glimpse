pub const DIST_SIZE: u64 = 0x1_0000;
pub const REDIST_SIZE: u64 = 0x2_0000;
pub const VTIMER_INTID: usize = 27;
const SPURIOUS: u64 = 1023;
const NR_IRQS: usize = 64;
const PIDR2_GICV3: u64 = 0x3b;
const IIDR_ARM: u64 = 0x43b;

pub struct Gic {
    dist_ctlr: u64,
    enabled: u64,
    pending: u64,
    active: u64,
    group: u64,
    cfg: [u32; 4],
    prio: [u8; NR_IRQS],
    pmr: u64,
    bpr1: u64,
    igrpen1: u64,
    icc_ctlr: u64,
    running: Vec<(usize, u8)>,
}

pub enum Eoi {
    None,
    Vtimer,
}

impl Gic {
    pub fn new() -> Gic {
        Gic {
            dist_ctlr: 0,
            enabled: 0,
            pending: 0,
            active: 0,
            group: 0,
            cfg: [0; 4],
            prio: [0; NR_IRQS],
            pmr: 0,
            bpr1: 0,
            igrpen1: 0,
            icc_ctlr: 4 << 8,
            running: Vec::new(),
        }
    }

    pub fn save(&self) -> Vec<u64> {
        let mut v = vec![
            self.dist_ctlr,
            self.enabled,
            self.pending,
            self.active,
            self.group,
            self.pmr,
            self.bpr1,
            self.igrpen1,
            self.icc_ctlr,
        ];
        v.extend(self.cfg.iter().map(|&c| c as u64));
        v.extend(self.prio.iter().map(|&p| p as u64));
        v.push(self.running.len() as u64);
        for r in &self.running {
            v.push(r.0 as u64);
            v.push(r.1 as u64);
        }
        v
    }

    pub fn load(v: &[u64]) -> Gic {
        let mut g = Gic::new();
        [
            g.dist_ctlr,
            g.enabled,
            g.pending,
            g.active,
            g.group,
            g.pmr,
            g.bpr1,
            g.igrpen1,
            g.icc_ctlr,
        ] = v[..9].try_into().unwrap();
        for i in 0..4 {
            g.cfg[i] = v[9 + i] as u32;
        }
        for i in 0..NR_IRQS {
            g.prio[i] = v[13 + i] as u8;
        }
        let n = v[13 + NR_IRQS] as usize;
        let base = 14 + NR_IRQS;
        g.running = (0..n)
            .map(|k| (v[base + 2 * k] as usize, v[base + 2 * k + 1] as u8))
            .collect();
        g
    }

    pub fn raise(&mut self, intid: usize) {
        self.pending |= 1 << intid;
    }

    fn running_prio(&self) -> u8 {
        self.running.last().map(|r| r.1).unwrap_or(0xff)
    }

    fn best(&self) -> Option<usize> {
        if self.igrpen1 & 1 == 0 {
            return None;
        }
        let ready = self.pending & self.enabled & !self.active;
        let mut best: Option<usize> = None;
        for i in 0..NR_IRQS {
            if ready & (1 << i) == 0 {
                continue;
            }
            if best.is_none_or(|b| self.prio[i] < self.prio[b]) {
                best = Some(i);
            }
        }
        best.filter(|&i| (self.prio[i] as u64) < self.pmr && self.prio[i] < self.running_prio())
    }

    pub fn irq_line(&self) -> bool {
        self.best().is_some()
    }

    fn word(bits: u64, word: u64) -> u64 {
        (bits >> (32 * word)) & 0xffff_ffff
    }

    fn set_word(bits: &mut u64, word: u64, v: u64, set: bool) {
        let mask = (v & 0xffff_ffff) << (32 * word);
        if set {
            *bits |= mask;
        } else {
            *bits &= !mask;
        }
    }

    fn bank(&mut self, off: u64, size: u64, write: Option<u64>, first: u64) -> u64 {
        let reg = off & !0x7f;
        let word = ((off & 0x7f) / 4) + first;
        if word > 1 {
            return 0;
        }
        match (reg, write) {
            (0x080, None) => Self::word(self.group, word),
            (0x080, Some(v)) => {
                let keep = !(0xffff_ffffu64 << (32 * word));
                self.group = (self.group & keep) | ((v & 0xffff_ffff) << (32 * word));
                0
            }
            (0x100 | 0x180, None) => Self::word(self.enabled, word),
            (0x100, Some(v)) => {
                Self::set_word(&mut self.enabled, word, v, true);
                0
            }
            (0x180, Some(v)) => {
                Self::set_word(&mut self.enabled, word, v, false);
                0
            }
            (0x200 | 0x280, None) => Self::word(self.pending, word),
            (0x200, Some(v)) => {
                Self::set_word(&mut self.pending, word, v, true);
                0
            }
            (0x280, Some(v)) => {
                Self::set_word(&mut self.pending, word, v, false);
                0
            }
            (0x300 | 0x380, None) => Self::word(self.active, word),
            (0x300, Some(v)) => {
                Self::set_word(&mut self.active, word, v, true);
                0
            }
            (0x380, Some(v)) => {
                Self::set_word(&mut self.active, word, v, false);
                0
            }
            (0x400..=0x7ff, _) => self.priority(off - 0x400 + first * 32, size, write),
            _ => 0,
        }
    }

    fn priority(&mut self, byte: u64, size: u64, write: Option<u64>) -> u64 {
        let mut out = 0;
        for i in 0..size {
            let idx = (byte + i) as usize;
            if idx >= NR_IRQS {
                break;
            }
            match write {
                Some(v) => self.prio[idx] = (v >> (8 * i)) as u8,
                None => out |= (self.prio[idx] as u64) << (8 * i),
            }
        }
        out
    }

    pub fn dist(&mut self, off: u64, size: u64, write: Option<u64>) -> u64 {
        match (off, write) {
            (0x0000, None) => self.dist_ctlr,
            (0x0000, Some(v)) => {
                self.dist_ctlr = v & 0x37;
                0
            }
            (0x0004, None) => (9 << 19) | ((NR_IRQS as u64 / 32) - 1),
            (0x0008, None) => IIDR_ARM,
            (0xffe8, None) => PIDR2_GICV3,
            (0x0c00..=0x0cff, w) => {
                let idx = ((off - 0xc00) / 4) as usize;
                if idx < 2 {
                    return 0;
                }
                match w {
                    Some(v) if idx < 4 => {
                        self.cfg[idx] = v as u32;
                        0
                    }
                    None if idx < 4 => self.cfg[idx] as u64,
                    _ => 0,
                }
            }
            (0x0080..=0x03ff, _) if (off & 0x7f) < 4 => 0,
            (0x0400..=0x041f, _) => 0,
            (0x0080..=0x07ff, _) => self.bank(off, size, write, 0),
            _ => 0,
        }
    }

    pub fn redist(&mut self, off: u64, size: u64, write: Option<u64>) -> u64 {
        if off >= 0x1_0000 {
            let sgi = off - 0x1_0000;
            return match (sgi, write) {
                (0x0c00, None) => self.cfg[0] as u64,
                (0x0c00, Some(v)) => {
                    self.cfg[0] = v as u32;
                    0
                }
                (0x0c04, None) => self.cfg[1] as u64,
                (0x0c04, Some(v)) => {
                    self.cfg[1] = v as u32;
                    0
                }
                (0x0080..=0x041f, _) => self.bank(sgi, size, write, 0),
                _ => 0,
            };
        }
        match (off, write) {
            (0x0004, None) => IIDR_ARM,
            (0x0008, None) => 1 << 4,
            (0x000c, None) => 0,
            (0xffe8, None) => PIDR2_GICV3,
            _ => 0,
        }
    }

    pub fn sysreg(
        &mut self,
        op0: u64,
        op1: u64,
        crn: u64,
        crm: u64,
        op2: u64,
        write: Option<u64>,
    ) -> Option<(u64, Eoi)> {
        if (op0, op1, crn) == (3, 0, 4) && (crm, op2) == (6, 0) {
            return Some(match write {
                Some(v) => {
                    self.pmr = v & 0xff;
                    (0, Eoi::None)
                }
                None => (self.pmr, Eoi::None),
            });
        }
        if (op0, op1, crn) != (3, 0, 12) {
            return None;
        }
        let r = match ((crm, op2), write) {
            ((12, 0), None) => match self.best() {
                Some(i) => {
                    self.pending &= !(1 << i);
                    self.active |= 1 << i;
                    self.running.push((i, self.prio[i]));
                    (i as u64, Eoi::None)
                }
                None => (SPURIOUS, Eoi::None),
            },
            ((12, 1), Some(v)) => {
                let i = (v & 0xffffff) as usize;
                if i < NR_IRQS {
                    self.active &= !(1 << i);
                    if let Some(pos) = self.running.iter().rposition(|r| r.0 == i) {
                        self.running.remove(pos);
                    }
                    if i == VTIMER_INTID {
                        return Some((0, Eoi::Vtimer));
                    }
                }
                (0, Eoi::None)
            }
            ((12, 2), None) => (self.best().map(|i| i as u64).unwrap_or(SPURIOUS), Eoi::None),
            ((12, 3), None) => (self.bpr1, Eoi::None),
            ((12, 3), Some(v)) => {
                self.bpr1 = v & 7;
                (0, Eoi::None)
            }
            ((12, 4), None) => (self.icc_ctlr, Eoi::None),
            ((12, 4), Some(v)) => {
                self.icc_ctlr = (4 << 8) | (v & 0x3);
                (0, Eoi::None)
            }
            ((12, 5), None) => (0x7, Eoi::None),
            ((12, 7), None) => (self.igrpen1, Eoi::None),
            ((12, 7), Some(v)) => {
                self.igrpen1 = v & 1;
                (0, Eoi::None)
            }
            ((11, 1), Some(v)) => {
                let i = (v & 0xffffff) as usize;
                if i < NR_IRQS {
                    self.active &= !(1 << i);
                }
                (0, Eoi::None)
            }
            ((11, 3), None) => (self.running_prio() as u64, Eoi::None),
            ((11, 5), Some(v)) => {
                let intid = ((v >> 24) & 0xf) as usize;
                let broadcast = v & (1 << 40) != 0;
                let aff_ok =
                    (v >> 16) & 0xff == 0 && (v >> 32) & 0xff == 0 && (v >> 48) & 0xff == 0;
                if !broadcast && aff_ok && v & 1 == 1 {
                    self.raise(intid);
                }
                (0, Eoi::None)
            }
            (_, None) => (0, Eoi::None),
            (_, Some(_)) => (0, Eoi::None),
        };
        Some(r)
    }
}
