//! A simulated C90LC flash controller as the MPC5606BK has it twice (RM rev 2 chapter 30): CFlash (registers
//! at 0xC3F8_8000, 1 MB in 12 sectors, the shadow sector at 0x0020_0000, TestFlash at 0x0040_0000) and DFlash
//! (0xC3F8_C000, 64 KB in four 16 KB sectors, TestFlash at 0x00C0_0000). For fake_e200.rs.
//!
//! Modelled: MCR (PGM, ERS, EHV, DONE, PEG; DONE low for `busy_reads` MCR reads after EHV), LML/HBL/SLL with
//! their passwords (A1A11111, B2B22222, C3C33333) and the enable bits they set, LMS/HBS, the interlock write
//! and the PEAS it implies (shadow or test space), double-word program (bits only go 1 to 0, and a program
//! over programmed data reports no error, as ERR003040 says the silicon doesn't), sector erase, the TestFlash
//! never erasable, and TSLK/STSLK guarding the shadow and test space. Lock reset values are what the board
//! read 2026-11-29 (CFlash LML/SLL 0x0013FFFF, HBL 0x00000FFF; DFlash LML/SLL 0x0013FFFF: all locked).

use std::collections::{BTreeMap, BTreeSet};

pub const CFLASH_REGS: u32 = 0xC3F8_8000;
pub const DFLASH_REGS: u32 = 0xC3F8_C000;

pub const MCR_PGM: u32 = 0x10;
pub const MCR_ERS: u32 = 0x04;
pub const MCR_EHV: u32 = 0x01;
pub const MCR_DONE: u32 = 0x400;
pub const MCR_PEG: u32 = 0x200;
pub const MCR_PEAS: u32 = 0x800;
pub const LML_LME: u32 = 0x8000_0000;
pub const LML_TSLK: u32 = 0x0010_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    Low(u32),
    Mid(u32),
    High(u32),
}

#[derive(Debug, Clone)]
pub struct C90 {
    pub regs: u32,
    pub array: (u32, u32),
    pub shadow: Option<(u32, u32)>,
    pub test: (u32, u32),
    pub sectors: Vec<(u32, u32, Lock)>,
    pub mcr: u32,
    pub lml: u32,
    pub hbl: u32,
    pub sll: u32,
    pub lms: u32,
    pub hbs: u32,
    pub lme: bool,
    pub hbe: bool,
    pub sle: bool,
    interlock: Option<u32>,
    data: [u32; 2],
    busy: u32,
    pub busy_reads: u32,
    /// What the module did: "program 0x...", "erase 0x...", "refused ..."
    pub log: Vec<String>,
    /// Double words programmed since their last erase: a second program is logged ("ECC: ...")
    programmed: BTreeSet<u32>,
    /// The passwords do nothing (a test's part whose enable bits never set)
    pub deaf: bool,
}

impl C90 {
    pub fn cflash() -> C90 {
        let mut sectors = vec![];
        let mut a = 0;
        for (i, kb) in [32, 16, 16, 32, 32, 128].iter().enumerate() {
            sectors.push((a, kb * 1024, Lock::Low(i as u32)));
            a += kb * 1024;
        }
        for i in 0..2 {
            sectors.push((a, 128 * 1024, Lock::Mid(i)));
            a += 128 * 1024;
        }
        for i in 0..4 {
            sectors.push((a, 128 * 1024, Lock::High(i)));
            a += 128 * 1024;
        }
        C90::new(CFLASH_REGS, (0, 0x10_0000), Some((0x20_0000, 0x20_4000)), (0x40_0000, 0x40_4000), sectors, 0x0013_FFFF, 0x0000_0FFF)
    }

    pub fn dflash() -> C90 {
        let sectors = (0..4).map(|i| (0x80_0000 + i * 0x4000, 0x4000, Lock::Low(i))).collect();
        C90::new(DFLASH_REGS, (0x80_0000, 0x81_0000), None, (0xC0_0000, 0xC0_4000), sectors, 0x0013_FFFF, 0)
    }

    fn new(regs: u32, array: (u32, u32), shadow: Option<(u32, u32)>, test: (u32, u32), sectors: Vec<(u32, u32, Lock)>, lml: u32, hbl: u32) -> C90 {
        C90 { regs, array, shadow, test, sectors, mcr: MCR_DONE | MCR_PEG, lml, hbl, sll: lml, lms: 0, hbs: 0, lme: false, hbe: false, sle: false, interlock: None, data: [!0; 2], busy: 0, busy_reads: 3, log: vec![], programmed: BTreeSet::new(), deaf: false }
    }

    fn low_mask(&self) -> u32 {
        let n = self.sectors.iter().filter(|s| matches!(s.2, Lock::Low(_))).count();
        (1 << n) - 1
    }

    fn mid_mask(&self) -> u32 {
        if self.sectors.iter().any(|s| matches!(s.2, Lock::Mid(_))) {
            0x0003_0000
        } else {
            0
        }
    }

    pub fn is_regs(&self, a: u32) -> bool {
        (self.regs..self.regs + 0x1C).contains(&a)
    }

    /// Any of this module's spaces: the array, the shadow sector, TestFlash
    pub fn owns(&self, a: u32) -> bool {
        (self.array.0..self.array.1).contains(&a) || self.shadow.is_some_and(|s| (s.0..s.1).contains(&a)) || (self.test.0..self.test.1).contains(&a)
    }

    pub fn read_reg(&mut self, a: u32) -> u32 {
        match a - self.regs {
            0x00 => {
                if self.busy > 0 {
                    self.busy -= 1;
                    return 0x0320_0000 | (self.mcr & !MCR_DONE);
                }
                0x0320_0000 | self.mcr
            }
            0x04 => (self.lme as u32) << 31 | self.lml,
            0x08 => (self.hbe as u32) << 31 | self.hbl,
            0x0C => (self.sle as u32) << 31 | self.sll,
            0x10 => self.lms,
            0x14 => self.hbs,
            _ => 0,
        }
    }

    fn locked(&self, l: Lock) -> bool {
        let both = self.lml | self.sll;
        match l {
            Lock::Low(i) => both >> i & 1 != 0,
            Lock::Mid(i) => both >> (16 + i) & 1 != 0,
            Lock::High(i) => self.hbl >> i & 1 != 0,
        }
    }

    fn space_locked(&self, a: u32) -> bool {
        if (self.array.0..self.array.1).contains(&a) {
            return self.sectors.iter().find(|s| (s.0..s.0 + s.1).contains(&a)).is_none_or(|s| self.locked(s.2));
        }
        (self.lml | self.sll) & LML_TSLK != 0
    }

    pub fn write_reg(&mut self, a: u32, v: u32, mem: &mut BTreeMap<u32, u8>) {
        let lockable = LML_TSLK | self.mid_mask() | self.low_mask();
        match a - self.regs {
            0x00 => self.write_mcr(v, mem),
            0x04 if v == 0xA1A1_1111 && !self.deaf => self.lme = true,
            0x04 if self.lme && self.mcr & MCR_EHV == 0 => self.lml = (self.lml & !lockable) | (v & lockable),
            0x08 if v == 0xB2B2_2222 => self.hbe = true,
            0x08 if self.hbe && self.mcr & MCR_EHV == 0 => self.hbl = (self.hbl & !0xF) | (v & 0xF),
            0x0C if v == 0xC3C3_3333 => self.sle = true,
            0x0C if self.sle && self.mcr & MCR_EHV == 0 => self.sll = (self.sll & !lockable) | (v & lockable),
            0x10 if self.interlock.is_none() => self.lms = v & (self.mid_mask() | self.low_mask()),
            0x14 if self.interlock.is_none() && self.regs == CFLASH_REGS => self.hbs = v & 0xF,
            _ => {}
        }
    }

    fn write_mcr(&mut self, v: u32, mem: &mut BTreeMap<u32, u8>) {
        let was = self.mcr;
        let ops = MCR_PGM | MCR_ERS | MCR_EHV;
        self.mcr = (self.mcr & !ops) | (v & ops);
        if self.mcr & (MCR_PGM | MCR_ERS) == 0 {
            self.interlock = None;
            self.data = [!0; 2];
            self.mcr &= !MCR_PEAS;
        }
        if was & MCR_EHV == 0 && v & MCR_EHV != 0 {
            self.busy = self.busy_reads;
            let ok = if v & MCR_PGM != 0 { self.program(mem) } else if v & MCR_ERS != 0 { self.erase(mem) } else { false };
            self.mcr = if ok { self.mcr | MCR_PEG } else { self.mcr & !MCR_PEG };
            self.mcr |= MCR_DONE;
        }
        if was & MCR_EHV != 0 && v & MCR_EHV == 0 && self.mcr & MCR_PGM != 0 {
            // the next double word starts with a new interlock write
            self.interlock = None;
            self.data = [!0; 2];
        }
    }

    /// A store into one of this module's spaces: the interlock write, or the second word. False: no
    /// operation selected, so the store is refused (a bus error on the core)
    pub fn array_store(&mut self, a: u32, v: u32) -> bool {
        if self.mcr & (MCR_PGM | MCR_ERS) == 0 || self.mcr & MCR_EHV != 0 {
            return false;
        }
        if self.interlock.is_none() {
            self.interlock = Some(a & !7);
            if !(self.array.0..self.array.1).contains(&a) {
                self.mcr |= MCR_PEAS;
            }
        }
        if self.mcr & MCR_PGM != 0 {
            self.data[(a >> 2 & 1) as usize] = v;
        }
        true
    }

    fn program(&mut self, mem: &mut BTreeMap<u32, u8>) -> bool {
        let Some(a) = self.interlock else {
            self.log.push("refused: program with no interlock write".into());
            return false;
        };
        if self.space_locked(a) {
            self.log.push(format!("refused: program at {a:#010x}, locked"));
            return false;
        }
        if !self.programmed.insert(a) {
            self.log.push(format!("ECC: second program of {a:#010x} since its erase"));
        }
        for (k, w) in self.data.iter().enumerate() {
            for (j, b) in w.to_be_bytes().iter().enumerate() {
                let x = a + 4 * k as u32 + j as u32;
                let old = *mem.get(&x).unwrap_or(&0xFF);
                mem.insert(x, old & b);
            }
        }
        self.log.push(format!("program {a:#010x}"));
        true
    }

    fn erase(&mut self, mem: &mut BTreeMap<u32, u8>) -> bool {
        let Some(a) = self.interlock else {
            self.log.push("refused: erase with no interlock write".into());
            return false;
        };
        if (self.test.0..self.test.1).contains(&a) {
            self.log.push("refused: erase of TestFlash".into());
            return false;
        }
        if self.mcr & MCR_PEAS != 0 {
            if self.space_locked(a) {
                self.log.push("refused: shadow erase, TSLK".into());
                return false;
            }
            let (s, e) = self.shadow.unwrap();
            mem.retain(|x, _| !(s..e).contains(x));
            self.programmed.retain(|x| !(s..e).contains(x));
            self.log.push(format!("erase {s:#010x}"));
            return true;
        }
        let mut ok = true;
        for &(s, n, l) in &self.sectors.clone() {
            let sel = match l {
                Lock::Low(i) => self.lms >> i & 1 != 0,
                Lock::Mid(i) => self.lms >> (16 + i) & 1 != 0,
                Lock::High(i) => self.hbs >> i & 1 != 0,
            };
            if !sel {
                continue;
            }
            if self.locked(l) {
                self.log.push(format!("refused: erase {s:#010x}, locked"));
                ok = false;
                continue;
            }
            mem.retain(|x, _| !(s..s + n).contains(x));
            self.programmed.retain(|x| !(s..s + n).contains(x));
            self.log.push(format!("erase {s:#010x}"));
        }
        ok
    }
}
