//! A simulated STM32F4 flash interface for the fake f4 bench (RM0090 rev 22 §3.5-3.9): FLASH_KEYR's two keys,
//! FLASH_CR (LOCK, PG, SER, SNB, STRT, PSIZE), FLASH_SR's error bits (write 1 to clear), sector erase by SNB, x32
//! program (bits only go 1 to 0). The sector layout is RM0090's Tables 5 and 6, written out here and NOT read from a
//! part file, so a wrong sector in a part file shows as a test failure. Bank 2 (SNB 16-27) only on a 2048 KB part;
//! SNB 12-15 are "not allowed" (an erase sets PGSERR, as a wrong number would).
//!
//! And the routine: FakeCore can't run Thumb, so [`run_entry`] does what host/flash/stm32f4_flm.c does, through
//! this interface's registers, when the core is resumed at one of its entry points. It finds which entry by
//! comparing the code in the fake's RAM with the FLM's bytes, so the routine has to have been loaded where it's
//! called, and checks the call's r9 and LR the way the silicon would need them.

use std::collections::BTreeMap;

pub const KEYR: u32 = 0x4002_3C04;
pub const SR: u32 = 0x4002_3C0C;
pub const CR: u32 = 0x4002_3C10;
const SR_PGSERR: u32 = 1 << 7;
const SR_PGPERR: u32 = 1 << 6;
const SR_ERR: u32 = 0xF2;
const CR_PG: u32 = 1;
const CR_SER: u32 = 2;
const CR_STRT: u32 = 1 << 16;
const CR_LOCK: u32 = 1 << 31;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// SNB, and the range it erased
    Erase(u32, u32, u32),
    /// address, words
    Program(u32, u32),
    Unlock,
    Lock,
}

pub struct F4Flash {
    pub size_kb: u32,
    pub data: Vec<u8>,
    cr: u32,
    sr: u32,
    key1: bool,
    pub log: Vec<Event>,
    /// a routine entry that never returns (the hang test): its name
    pub hang: Option<&'static str>,
    /// SNBs write protected (nWRP clear): an erase sets WRPERR
    pub protected: Vec<u32>,
    /// a word whose program the flash drops with no error (a weak cell): only a read-back finds it
    pub weak: Option<u32>,
}

impl F4Flash {
    /// `size_kb` of flash holding zeros (what the fake's flash read as before it had this interface)
    pub fn new(size_kb: u32) -> Self {
        F4Flash { size_kb, data: vec![0; size_kb as usize * 1024], cr: CR_LOCK, sr: 0, key1: false, log: vec![], hang: None, protected: vec![], weak: None }
    }

    /// RM0090 Table 6: the range an SNB erases on this part
    pub fn sector(&self, snb: u32) -> Option<(u32, u32)> {
        let bank1 = |n: u32| -> (u32, u32) {
            match n {
                0..=3 => (0x0800_0000 + n * 0x4000, 0x4000),
                4 => (0x0801_0000, 0x10000),
                _ => (0x0802_0000 + (n - 5) * 0x20000, 0x20000),
            }
        };
        let r = match snb {
            0..=11 => bank1(snb),
            16..=27 if self.size_kb == 2048 => {
                let (a, n) = bank1(snb - 16);
                (a + 0x10_0000, n)
            }
            _ => return None,
        };
        (r.0 + r.1 <= 0x0800_0000 + self.size_kb * 1024).then_some(r)
    }

    pub fn contains(&self, a: u32) -> bool {
        (0x0800_0000..0x0800_0000 + self.size_kb * 1024).contains(&a)
    }

    pub fn read(&self, a: u32) -> Option<u32> {
        match a {
            SR => Some(self.sr),
            CR => Some(self.cr),
            KEYR => Some(0),
            _ if self.contains(a) => {
                let o = (a - 0x0800_0000) as usize & !3;
                Some(u32::from_le_bytes(self.data[o..o + 4].try_into().unwrap()))
            }
            _ => None,
        }
    }

    /// A bus write; true when this interface took it
    pub fn write(&mut self, a: u32, v: u32) -> bool {
        match a {
            KEYR => {
                if self.cr & CR_LOCK != 0 {
                    if !self.key1 && v == 0x4567_0123 {
                        self.key1 = true;
                    } else if self.key1 && v == 0xCDEF_89AB {
                        self.cr &= !CR_LOCK;
                        self.key1 = false;
                        self.log.push(Event::Unlock);
                    } else {
                        self.key1 = false;
                    }
                }
                true
            }
            SR => {
                self.sr &= !(v & (SR_ERR | 1));
                true
            }
            CR => {
                if self.cr & CR_LOCK != 0 {
                    return true; // locked: ignored
                }
                if v & CR_LOCK != 0 {
                    self.cr = CR_LOCK;
                    self.log.push(Event::Lock);
                    return true;
                }
                self.cr = v & !CR_STRT;
                if v & CR_STRT != 0 && v & CR_SER != 0 {
                    let snb = (v >> 3) & 0x1F;
                    if self.protected.contains(&snb) {
                        self.sr |= 1 << 4;
                        return true;
                    }
                    match self.sector(snb) {
                        Some((s, n)) => {
                            self.data[(s - 0x0800_0000) as usize..(s - 0x0800_0000 + n) as usize].fill(0xFF);
                            self.log.push(Event::Erase(snb, s, n));
                            self.sr |= 1;
                        }
                        None => self.sr |= SR_PGSERR,
                    }
                }
                true
            }
            _ if self.contains(a) => {
                if self.cr & CR_LOCK != 0 || self.cr & CR_PG == 0 || (self.cr >> 8) & 3 != 2 || a & 3 != 0 {
                    self.sr |= SR_PGSERR;
                    return true;
                }
                if self.weak == Some(a) {
                    return true;
                }
                let o = (a - 0x0800_0000) as usize;
                let old = u32::from_le_bytes(self.data[o..o + 4].try_into().unwrap());
                if old != 0xFFFF_FFFF {
                    self.sr |= SR_PGPERR; // not erased (RM0090: programming over a non-erased word)
                }
                self.data[o..o + 4].copy_from_slice(&(old & v).to_le_bytes());
                match self.log.last_mut() {
                    Some(Event::Program(s, n)) if *s + 4 * *n == a => *n += 1,
                    _ => self.log.push(Event::Program(a, 1)),
                }
                true
            }
            _ => false,
        }
    }
}

/// What came of resuming the core at `pc`
pub enum Ran {
    /// back at LR with r0 set
    Returned,
    /// still running (never comes back)
    Running,
    /// `pc` isn't one of the routine's entry points
    NotRoutine,
}

fn word(mem: &BTreeMap<u32, u32>, a: u32) -> u32 {
    *mem.get(&a).unwrap_or(&0)
}

/// Run the FLM entry point the core was resumed at, on `f`. `regs` are the core's (r0-r15).
pub fn run_entry(flm: &crate::flm::Flm, pc: u32, regs: &mut [u32; 21], mem: &BTreeMap<u32, u32>, f: &mut F4Flash) -> Ran {
    let e = &flm.entries;
    let mut named = vec![("EraseSector", e.erase_sector), ("ProgramPage", e.program_page)];
    named.extend(e.init.map(|x| ("Init", x)));
    named.extend(e.uninit.map(|x| ("UnInit", x)));
    // which entry: the RAM at pc holds the routine's code from that entry on, and the routine's start is pc - entry
    let Some(&(name, off)) = named.iter().find(|(_, off)| {
        let load = pc.wrapping_sub(*off);
        load.is_multiple_of(4) && (0..flm.image.len().min(64) / 4).all(|k| word(mem, load + 4 * k as u32) == u32::from_le_bytes(flm.image[4 * k..4 * k + 4].try_into().unwrap()))
    }) else {
        return Ran::NotRoutine;
    };
    let load = pc - off;
    // the call: r9 the static base, LR at a BKPT (the halfword 0xBE00), SP 8-aligned above the code
    let lr = regs[14] & !1;
    let bkpt = if lr.is_multiple_of(4) { word(mem, lr) & 0xFFFF } else { word(mem, lr - 2) >> 16 };
    if regs[9] != load + flm.data_off || bkpt != 0xBE00 || !regs[13].is_multiple_of(8) || regs[13] <= load + flm.image.len() as u32 || f.hang == Some(name) {
        return Ran::Running;
    }
    let (r0, r1, r2) = (regs[0], regs[1], regs[2]);
    let rc = match name {
        "Init" => {
            if f.read(CR).unwrap() & CR_LOCK != 0 {
                f.write(KEYR, 0x4567_0123);
                f.write(KEYR, 0xCDEF_89AB);
            }
            if f.read(CR).unwrap() & CR_LOCK != 0 {
                1
            } else {
                f.write(SR, SR_ERR | 1);
                0
            }
        }
        "UnInit" => {
            f.write(CR, CR_LOCK);
            0
        }
        "EraseSector" => {
            // stm32f4_flm.c's snb()
            let off = r0.wrapping_sub(0x0800_0000);
            if off >= 0x20_0000 {
                0x100
            } else {
                let (bank, o) = if off >= 0x10_0000 { (16, off - 0x10_0000) } else { (0, off) };
                let n = if o < 0x10000 { bank + (o >> 14) } else if o < 0x20000 { bank + 4 } else { bank + 4 + (o >> 17) };
                f.write(SR, SR_ERR | 1);
                f.write(CR, (2 << 8) | CR_SER | (n << 3));
                f.write(CR, (2 << 8) | CR_SER | (n << 3) | CR_STRT);
                f.write(CR, 0);
                f.read(SR).unwrap() & SR_ERR
            }
        }
        _ => {
            // ProgramPage(adr, sz, buf)
            f.write(SR, SR_ERR | 1);
            f.write(CR, (2 << 8) | CR_PG);
            let mut err = 0;
            for i in 0..r1.div_ceil(4) {
                let w = word(mem, r2 + 4 * i);
                if w == 0xFFFF_FFFF {
                    continue;
                }
                f.write(r0 + 4 * i, w);
                err = f.read(SR).unwrap() & SR_ERR;
                if err != 0 {
                    break;
                }
            }
            f.write(CR, 0);
            err
        }
    };
    regs[0] = rc;
    Ran::Returned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_is_rm0090s() {
        let f = F4Flash::new(2048);
        assert_eq!(f.sector(0), Some((0x0800_0000, 0x4000)));
        assert_eq!(f.sector(4), Some((0x0801_0000, 0x10000)));
        assert_eq!(f.sector(11), Some((0x080E_0000, 0x20000)));
        assert_eq!(f.sector(12), None);
        assert_eq!(f.sector(16), Some((0x0810_0000, 0x4000)));
        assert_eq!(f.sector(27), Some((0x081E_0000, 0x20000)));
        let f = F4Flash::new(1024);
        assert_eq!(f.sector(16), None);
        assert_eq!(f.sector(11), Some((0x080E_0000, 0x20000)));
    }

    #[test]
    fn locked_ignores_writes_and_keys_unlock() {
        let mut f = F4Flash::new(1024);
        f.write(CR, (2 << 8) | CR_SER | CR_STRT);
        assert!(f.log.is_empty());
        f.write(KEYR, 0x4567_0123);
        f.write(KEYR, 0xCDEF_89AB);
        assert_eq!(f.read(CR).unwrap() & CR_LOCK, 0);
        f.write(CR, (2 << 8) | CR_PG);
        f.write(0x0800_0000, 0x1234_5678);
        assert_eq!(f.read(SR).unwrap() & SR_ERR, SR_PGPERR, "zeros aren't erased");
    }
}
