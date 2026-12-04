//! A simulated STM32F4 flash interface for the fake f4 bench (RM0090 rev 22 §3.5-3.9): FLASH_KEYR's two keys,
//! FLASH_CR (LOCK, PG, SER, SNB, STRT, PSIZE), FLASH_SR's error bits (write 1 to clear), sector erase by SNB, x32
//! program (bits only go 1 to 0). The sector layout is RM0090's Tables 5 and 6, written out here and NOT read from a
//! part file, so a wrong sector in a part file shows as a test failure. Bank 2 (SNB 16-27) only on a 2048 KB part;
//! SNB 12-15 are "not allowed" (an erase sets PGSERR, as a wrong number would).
//!
//! And the routine: when the core is resumed in SRAM, [`run_routine`] runs the bytes there through fake_thumb.rs
//! until a BKPT, against this interface. That's whatever routine the host loaded (ours, or a vendor's FLM), as
//! its code says. It used to be a Rust copy of what stm32f4_flm.c was meant to do, which could only agree with us
//! (G7207). So the fake has the things a routine has to deal with:
//! - time: BSY stays set for a number of FLASH_SR reads, by sector size, twice as long at x8 as at x32
//! - the IWDG (KR, PR, RLR), counting down one per instruction while the routine runs, off unless started by
//!   0xCCCC or [`F4Flash::hardware_watchdog`]; running out resets the chip (the routine never comes back)
//! - a supply voltage: an erase or program with a wider PSIZE than RM0090 Table 13 allows at `vdd_mv` is counted
//!   in `out_of_spec` (on silicon it may read back fine and not be retained)
//! - program writes must be the size PSIZE says (PGPERR otherwise)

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
const SR_BSY: u32 = 1 << 16;
pub const IWDG_KR: u32 = 0x4000_3000;
const IWDG_PR: u32 = 0x4000_3004;
const IWDG_RLR: u32 = 0x4000_3008;
/// FLASH_SR polls a KB of erase keeps BSY set for at x32 (x8: twice as many). The fake's time is the routine's
/// instructions at 1/256 of a 16 MHz core's: a poll is about 5 instructions, so 128 KB is about 64k, a second (the
/// F429 measured 0.92 s at x32), and a 16 KB sector about 0.2 s.
const ERASE_POLLS_PER_KB: u32 = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// SNB, and the range it erased
    Erase(u32, u32, u32),
    /// address, words
    Program(u32, u32),
    Unlock,
    Lock,
    /// the IWDG ran out while the routine ran: the chip reset
    WatchdogReset,
    /// an erase or a program at a PSIZE wider than the supply allows: (PSIZE, vdd_mv)
    OutOfSpec(u32, u32),
    /// an instruction fake_thumb.rs doesn't run: (address, halfword)
    Undefined(u32, u32),
}

/// The independent watchdog, in instructions of the routine
#[derive(Debug, Clone, Default)]
pub struct Iwdg {
    pub running: bool,
    unlocked: bool,
    pub pr: u32,
    pub rlr: u32,
    pub left: u64,
}

impl Iwdg {
    /// RM0090 §21: (4 << PR) * (RLR + 1) cycles of the 32 kHz LSI, in the fake's instructions (16 MHz / 256, so
    /// two an LSI cycle): the default (PR 0, RLR 0xFFF, 0.51 s) is 32768, PR 6 (32.8 s) is 2097152
    pub fn timeout(&self) -> u64 {
        (4u64 << self.pr.min(6)) * (self.rlr as u64 + 1) * 2
    }
    fn write(&mut self, a: u32, v: u32) {
        match a {
            IWDG_KR => match v & 0xFFFF {
                0xAAAA => self.left = self.timeout(),
                0x5555 => self.unlocked = true,
                0xCCCC => {
                    self.running = true;
                    self.left = self.timeout();
                }
                _ => self.unlocked = false,
            },
            IWDG_PR if self.unlocked => self.pr = v & 7,
            IWDG_RLR if self.unlocked => self.rlr = v & 0xFFF,
            _ => {}
        }
    }
}

pub struct F4Flash {
    pub size_kb: u32,
    pub data: Vec<u8>,
    cr: u32,
    sr: u32,
    key1: bool,
    pub log: Vec<Event>,
    /// BSY never clears, so a routine that waits for it never comes back (the hang test): what it stands for
    pub hang: Option<&'static str>,
    /// SNBs write protected (nWRP clear): an erase sets WRPERR
    pub protected: Vec<u32>,
    /// a word whose program the flash drops with no error (a weak cell): only a read-back finds it
    pub weak: Option<u32>,
    /// FLASH_SR polls left with BSY set
    busy: u32,
    pub iwdg: Iwdg,
    /// the supply, for RM0090 Table 13
    pub vdd_mv: u32,
    /// operations started at a PSIZE the supply doesn't allow
    pub out_of_spec: u32,
}

impl F4Flash {
    /// `size_kb` of flash holding zeros (what the fake's flash read as before it had this interface)
    pub fn new(size_kb: u32) -> Self {
        F4Flash { size_kb, data: vec![0; size_kb as usize * 1024], cr: CR_LOCK, sr: 0, key1: false, log: vec![], hang: None, protected: vec![], weak: None, busy: 0, iwdg: Iwdg { rlr: 0xFFF, ..Iwdg::default() }, vdd_mv: 3300, out_of_spec: 0 }
    }

    /// The IWDG running from reset (FLASH_OPTCR WDG_SW 0) at its reset timeout; the bench clears WDG_SW too
    pub fn hardware_watchdog(&mut self) {
        self.iwdg = Iwdg { running: true, rlr: 0xFFF, ..Iwdg::default() };
        self.iwdg.left = self.iwdg.timeout();
    }

    /// RM0090 Table 13: count an operation at a PSIZE wider than this supply allows
    fn psize_ok(&mut self, psize: u32) {
        let max = match self.vdd_mv {
            2700.. => 2,
            2100..=2699 => 1,
            _ => 0,
        };
        if psize > max {
            self.out_of_spec += 1;
            self.log.push(Event::OutOfSpec(psize, self.vdd_mv));
        }
    }

    /// One instruction of the routine: the IWDG counts. False when it ran out (the chip reset).
    pub fn tick(&mut self) -> bool {
        if !self.iwdg.running {
            return true;
        }
        if self.iwdg.left == 0 {
            self.log.push(Event::WatchdogReset);
            return false;
        }
        self.iwdg.left -= 1;
        true
    }

    /// FLASH_SR as the routine polls it: each read is some time passing
    fn poll_sr(&mut self) -> u32 {
        let r = self.read(SR).unwrap();
        if self.busy > 0 {
            self.busy -= 1;
        }
        r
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
            SR => Some(self.sr | if self.busy > 0 || self.hang.is_some() { SR_BSY } else { 0 }),
            CR => Some(self.cr),
            KEYR => Some(0),
            _ if self.contains(a) => {
                let o = (a - 0x0800_0000) as usize & !3;
                Some(u32::from_le_bytes(self.data[o..o + 4].try_into().unwrap()))
            }
            _ => None,
        }
    }

    /// A word write (the debugger's); true when this interface took it
    pub fn write(&mut self, a: u32, v: u32) -> bool {
        self.write_sized(a, v, 4)
    }

    /// A bus write of `size` bytes (1, 2, 4); true when this interface took it
    pub fn write_sized(&mut self, a: u32, v: u32, size: u32) -> bool {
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
                            let psize = (v >> 8) & 3;
                            self.psize_ok(psize);
                            self.data[(s - 0x0800_0000) as usize..(s - 0x0800_0000 + n) as usize].fill(0xFF);
                            self.log.push(Event::Erase(snb, s, n));
                            self.sr |= 1;
                            self.busy = n / 1024 * ERASE_POLLS_PER_KB * if psize == 0 { 2 } else { 1 };
                        }
                        None => self.sr |= SR_PGSERR,
                    }
                }
                true
            }
            _ if self.contains(a) => {
                let psize = (self.cr >> 8) & 3;
                if self.cr & CR_LOCK != 0 || self.cr & CR_PG == 0 {
                    self.sr |= SR_PGSERR;
                    return true;
                }
                // the access must be PSIZE's width (x64 needs VPP: not here)
                if psize == 3 || size != 1 << psize || a & (size - 1) != 0 {
                    self.sr |= SR_PGPERR;
                    return true;
                }
                self.psize_ok(psize);
                self.busy = 2;
                if self.weak.is_some_and(|w| (w..w + 4).contains(&a)) {
                    return true;
                }
                let o = (a - 0x0800_0000) as usize;
                let n = size as usize;
                if self.data[o..o + n].iter().any(|&b| b != 0xFF) {
                    self.sr |= SR_PGPERR; // not erased (RM0090: programming over a non-erased word)
                }
                for k in 0..n {
                    self.data[o + k] &= (v >> (8 * k)) as u8;
                }
                // the log counts words: bytes in a row make words
                match self.log.last_mut() {
                    Some(Event::Program(s, w)) if a & !3 == *s + 4 * *w => *w += 1,
                    Some(Event::Program(s, w)) if a & !3 == *s + 4 * (*w - 1) => {}
                    _ => self.log.push(Event::Program(a & !3, 1)),
                }
                true
            }
            IWDG_KR..=IWDG_RLR => {
                self.iwdg.write(a, v);
                true
            }
            _ => false,
        }
    }
}

/// What came of resuming the core at `pc`
pub enum Ran {
    /// back at a BKPT, regs[15] on it, r0 the result
    Returned,
    /// still running (never comes back: a hang, a reset, an instruction the fake can't run)
    Running,
    /// `pc` isn't in SRAM: not a routine
    NotRoutine,
}

/// The routine's bus: this interface, the IWDG, and the fake's RAM (word-keyed, as FakeMem keeps it)
struct RoutineBus<'a> {
    mem: &'a mut BTreeMap<u32, u32>,
    f: &'a mut F4Flash,
}

impl crate::fake_thumb::Bus for RoutineBus<'_> {
    fn read(&mut self, a: u32, size: u32) -> u32 {
        let w = a & !3;
        let word = match crate::fake_f4periph::read(self.mem, w) {
            Some(v) => v,
            None if w == SR => self.f.poll_sr(),
            None => self.f.read(w).unwrap_or_else(|| *self.mem.get(&w).unwrap_or(&0)),
        };
        let mask = if size == 4 { u32::MAX } else { (1 << (8 * size)) - 1 };
        (word >> (8 * (a & 3))) & mask
    }
    fn write(&mut self, a: u32, v: u32, size: u32) {
        if size == 4 && crate::fake_f4periph::write(self.mem, a, v) {
            return;
        }
        if self.f.write_sized(a, v, size) {
            return;
        }
        let w = a & !3;
        let sh = 8 * (a & 3);
        let mask = if size == 4 { u32::MAX } else { ((1u32 << (8 * size)) - 1) << sh };
        let old = *self.mem.get(&w).unwrap_or(&0);
        self.mem.insert(w, (old & !mask) | ((v << sh) & mask));
    }
    fn tick(&mut self) -> bool {
        crate::fake_f4periph::tick(self.mem);
        self.f.tick()
    }
}

/// Instructions a routine call may run before the fake calls it hung
const BUDGET: u64 = 50_000_000;

/// Run the code at `pc` (in SRAM) until a BKPT. `regs` are the core's (r0-r15, xPSR at 16).
pub fn run_routine(pc: u32, regs: &mut [u32; 21], mem: &mut BTreeMap<u32, u32>, f: &mut F4Flash) -> Ran {
    if !(0x2000_0000..0x2004_0000).contains(&pc) {
        return Ran::NotRoutine;
    }
    regs[15] = pc;
    let stop = crate::fake_thumb::run(regs, &mut RoutineBus { mem, f: &mut *f }, BUDGET);
    crate::fake_f4periph::routine_done();
    match stop {
        crate::fake_thumb::Stop::Bkpt(_) => Ran::Returned,
        crate::fake_thumb::Stop::Budget | crate::fake_thumb::Stop::Reset => Ran::Running,
        crate::fake_thumb::Stop::Undefined(a, op) => {
            f.log.push(Event::Undefined(a, op as u32));
            Ran::Running
        }
    }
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
