//! Cortex-M run control beyond halt and go: hardware breakpoints (FPB), watchpoints (DWT), single step, why the
//! core halted (DFSR), all the core registers, and running until a breakpoint. Armv7-M (ARM DDI 0403E): §C1.6.1
//! DHCSR (C_STEP bit 2), §C1.6.4 DFSR, §C1.11 the FPB (FP_CTRL 0xE0002000, FP_COMPn from 0xE0002008), §C1.8 the DWT
//! (COMPn/MASKn/FUNCTIONn 16 bytes apart from 0xE0001020, NUMCOMP in DWT_CTRL[31:28]).
//!
//! FPB version 1 (Cortex-M3/M4): a comparator matches a word address below 0x20000000, and REPLACE[31:30] picks the
//! halfword (01 lower, 10 upper) for a breakpoint. Version 2 (FP_CTRL.REV = 1: Cortex-M7, Armv8-M) takes any
//! halfword address in BPADDR[31:1] with BE in bit 0. Both are handled; only version 1 has been on a bench.
//!
//! The comparators stay set between `dory` commands (the probe holds nothing), so `bp` and `wp` list and clear what
//! is there, whoever set it.

use crate::cortexm::{self, read32, write32, DBGKEY, C_DEBUGEN, C_HALT, C_MASKINTS, DEMCR, DEMCR_TRCENA, DFSR, DHCSR, DWT_CTRL, S_HALT};
use crate::dap::{Dap, Error, Transport};
use serde::Serialize;
use crate::clock::Instant;
use std::time::Duration;

pub const FP_CTRL: u32 = 0xE000_2000;
pub const C_STEP: u32 = 1 << 2;
pub const S_RETIRE_ST: u32 = 1 << 24;
pub const S_LOCKUP: u32 = 1 << 19;
pub const S_SLEEP: u32 = 1 << 18;

pub fn fp_comp(n: u32) -> u32 {
    0xE000_2008 + 4 * n
}

/// DFSR bits: HALTED (a halt request or a step), BKPT, DWTTRAP, VCATCH, EXTERNAL (EDBGRQ)
pub fn dfsr_names(v: u32) -> Vec<&'static str> {
    let names = [(0, "HALTED (halt request or step)"), (1, "BKPT"), (2, "DWTTRAP"), (3, "VCATCH"), (4, "EXTERNAL")];
    names.iter().filter(|(b, _)| v & (1 << b) != 0).map(|(_, n)| *n).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fpb {
    pub rev: u8,
    pub code: u32,
    pub literal: u32,
    pub enabled: bool,
}

pub fn fpb<T: Transport>(dap: &mut Dap<T>) -> Result<Fpb, Error> {
    let c = read32(dap, FP_CTRL)?;
    Ok(Fpb {
        rev: (c >> 28) as u8,
        code: ((c >> 8) & 0x70) | ((c >> 4) & 0xF),
        literal: (c >> 8) & 0xF,
        enabled: c & 1 != 0,
    })
}

/// The comparator value that breaks at `addr` (a halfword address)
pub fn fp_comp_value(rev: u8, addr: u32) -> Result<u32, String> {
    if addr & 1 != 0 {
        return Err(format!("{addr:#x}: a breakpoint address is a halfword (Thumb) address, even"));
    }
    if rev == 0 {
        if addr >= 0x2000_0000 {
            return Err(format!("{addr:#x}: FPB version 1 breaks only in the code region (below 0x20000000)"));
        }
        let replace = if addr & 2 == 0 { 1 } else { 2 };
        Ok((replace << 30) | (addr & 0x1FFF_FFFC) | 1)
    } else {
        Ok(addr | 1)
    }
}

/// The address a comparator breaks at, or None when it is off (or, in version 1, set to remap rather than break)
pub fn fp_comp_addr(rev: u8, v: u32) -> Option<u32> {
    if v & 1 == 0 {
        return None;
    }
    if rev == 0 {
        match v >> 30 {
            1 => Some(v & 0x1FFF_FFFC),
            2 => Some((v & 0x1FFF_FFFC) | 2),
            3 => Some(v & 0x1FFF_FFFC), // both halfwords
            _ => None,
        }
    } else {
        Some(v & !1)
    }
}

/// Keep the core's state: C_DEBUGEN on (a BKPT with it off is a HardFault), C_HALT as it is
fn debug_on<T: Transport>(dap: &mut Dap<T>) -> Result<(), Error> {
    let d = read32(dap, DHCSR)?;
    let halt = if d & S_HALT != 0 { C_HALT } else { 0 };
    if d & C_DEBUGEN == 0 {
        write32(dap, DHCSR, DBGKEY | C_DEBUGEN | halt)?;
    }
    Ok(())
}

/// Breakpoints set now, by comparator
pub fn breakpoints<T: Transport>(dap: &mut Dap<T>) -> Result<Vec<(u32, u32)>, Error> {
    let f = fpb(dap)?;
    let mut v = vec![];
    for n in 0..f.code {
        if let Some(a) = fp_comp_addr(f.rev, read32(dap, fp_comp(n))?) {
            v.push((n, a));
        }
    }
    Ok(v)
}

/// A breakpoint at `addr` in the first free comparator; returns it. Already set there: that comparator.
pub fn set_breakpoint<T: Transport>(dap: &mut Dap<T>, addr: u32) -> Result<u32, Error> {
    let f = fpb(dap)?;
    let value = fp_comp_value(f.rev, addr).map_err(Error::Transport)?;
    let mut free = None;
    for n in 0..f.code {
        let v = read32(dap, fp_comp(n))?;
        if fp_comp_addr(f.rev, v) == Some(addr) {
            return Ok(n);
        }
        if v & 1 == 0 && free.is_none() {
            free = Some(n);
        }
    }
    let n = free.ok_or_else(|| Error::Transport(format!("all {} breakpoint comparators are in use (dory bp --clear)", f.code)))?;
    debug_on(dap)?;
    write32(dap, fp_comp(n), value)?;
    write32(dap, FP_CTRL, 0b11)?; // KEY, ENABLE
    Ok(n)
}

/// Clear the breakpoint at `addr`, or every one with None; returns how many were cleared
pub fn clear_breakpoints<T: Transport>(dap: &mut Dap<T>, addr: Option<u32>) -> Result<usize, Error> {
    let mut k = 0;
    for (n, a) in breakpoints(dap)? {
        if addr.is_none_or(|x| x == a) {
            write32(dap, fp_comp(n), 0)?;
            k += 1;
        }
    }
    Ok(k)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Access {
    Read,
    Write,
    ReadWrite,
}

impl Access {
    /// DWT_FUNCTION for a data address watchpoint that halts (Armv7-M Table C1-14)
    pub fn function(self) -> u32 {
        match self {
            Access::Read => 5,
            Access::Write => 6,
            Access::ReadWrite => 7,
        }
    }

    pub fn from_function(f: u32) -> Option<Self> {
        match f & 0xF {
            5 => Some(Access::Read),
            6 => Some(Access::Write),
            7 => Some(Access::ReadWrite),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Watchpoint {
    pub comparator: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub addr: u32,
    pub size: u32,
    pub access: Access,
    /// DWT_FUNCTION.MATCHED: this one fired since it was last read
    pub matched: bool,
}

pub fn dwt_count<T: Transport>(dap: &mut Dap<T>) -> Result<u32, Error> {
    Ok(read32(dap, DWT_CTRL)? >> 28)
}

/// Watchpoints set now (a comparator whose FUNCTION is 5, 6 or 7). Reading FUNCTION clears MATCHED.
pub fn watchpoints<T: Transport>(dap: &mut Dap<T>) -> Result<Vec<Watchpoint>, Error> {
    let n = dwt_count(dap)?;
    let mut v = vec![];
    for k in 0..n {
        let base = cortexm::dwt_comp(k);
        let f = read32(dap, base + 8)?;
        if let Some(access) = Access::from_function(f) {
            let addr = read32(dap, base)?;
            let mask = read32(dap, base + 4)? & 0x1F;
            v.push(Watchpoint { comparator: k, addr, size: 1 << mask, access, matched: f & (1 << 24) != 0 });
        }
    }
    Ok(v)
}

/// A watchpoint on `size` bytes at `addr` (a power of two, `addr` aligned to it), halting the core on the access
pub fn set_watchpoint<T: Transport>(dap: &mut Dap<T>, addr: u32, size: u32, access: Access) -> Result<u32, Error> {
    if !size.is_power_of_two() || !addr.is_multiple_of(size) {
        return Err(Error::Transport(format!("watchpoint of {size} bytes at {addr:#x}: the size must be a power of two and the address aligned to it")));
    }
    let n = dwt_count(dap)?;
    let mut free = None;
    for k in 0..n {
        let f = read32(dap, cortexm::dwt_comp(k) + 8)?;
        if f & 0xF == 0 && free.is_none() {
            free = Some(k);
        }
    }
    let k = free.ok_or_else(|| Error::Transport(format!("all {n} DWT comparators are in use (dory wp --clear)")))?;
    debug_on(dap)?;
    let demcr = read32(dap, DEMCR)?;
    write32(dap, DEMCR, demcr | DEMCR_TRCENA)?;
    let base = cortexm::dwt_comp(k);
    write32(dap, base, addr)?;
    write32(dap, base + 4, size.trailing_zeros())?;
    write32(dap, base + 8, access.function())?;
    Ok(k)
}

pub fn clear_watchpoints<T: Transport>(dap: &mut Dap<T>, addr: Option<u32>) -> Result<usize, Error> {
    let mut k = 0;
    for w in watchpoints(dap)? {
        if addr.is_none_or(|x| x == w.addr) {
            write32(dap, cortexm::dwt_comp(w.comparator) + 8, 0)?;
            k += 1;
        }
    }
    Ok(k)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stop {
    #[serde(serialize_with = "crate::hex::u32")]
    pub pc: u32,
    pub dfsr: u32,
    pub reasons: Vec<&'static str>,
}

/// Why the core is halted, from DFSR, which is then cleared (write ones) so the next stop's reason is its own
pub fn stop_reason<T: Transport>(dap: &mut Dap<T>) -> Result<Stop, Error> {
    let dfsr = read32(dap, DFSR)? & 0x1F;
    let pc = cortexm::read_reg(dap, cortexm::REG_PC)?;
    write32(dap, DFSR, dfsr)?;
    Ok(Stop { pc, dfsr, reasons: dfsr_names(dfsr) })
}

/// One instruction with interrupts masked (as debuggers step by default); the core must be halted. Returns the new pc.
pub fn step<T: Transport>(dap: &mut Dap<T>, mask_ints: bool) -> Result<u32, Error> {
    let d = read32(dap, DHCSR)?;
    if d & S_HALT == 0 {
        return Err(Error::Transport("the core is running: halt it first (dory halt)".into()));
    }
    let mask = if mask_ints { C_MASKINTS } else { 0 };
    // a breakpoint on this instruction would halt the step before it runs: the FPB off for the one step
    let pc = cortexm::read_reg(dap, cortexm::REG_PC)?;
    let fp = read32(dap, FP_CTRL)?;
    let over = fp & 1 != 0 && breakpoints(dap)?.iter().any(|&(_, a)| a == pc);
    if over {
        write32(dap, FP_CTRL, 0b10)?;
    }
    // C_MASKINTS may only change while halted, so set it with C_HALT, then step from it
    write32(dap, DHCSR, DBGKEY | C_DEBUGEN | C_HALT | mask)?;
    write32(dap, DHCSR, DBGKEY | C_DEBUGEN | C_STEP | mask)?;
    let mut halted = false;
    for _ in 0..100 {
        if read32(dap, DHCSR)? & S_HALT != 0 {
            halted = true;
            break;
        }
    }
    if over {
        write32(dap, FP_CTRL, 0b11)?;
    }
    if !halted {
        return Err(Error::Transport("the step never halted".into()));
    }
    write32(dap, DHCSR, DBGKEY | C_DEBUGEN | C_HALT)?;
    cortexm::read_reg(dap, cortexm::REG_PC)
}

/// Resume and wait until the core halts (a breakpoint, a watchpoint, a halt from elsewhere) or `timeout` passes.
/// None on the timeout, with the core left running.
/// Halted on a breakpoint, it steps off it first, so the run doesn't stop where it started.
pub fn run_until_halt<T: Transport>(dap: &mut Dap<T>, timeout: Duration) -> Result<Option<Stop>, Error> {
    if read32(dap, DHCSR)? & S_HALT != 0 {
        let pc = cortexm::read_reg(dap, cortexm::REG_PC)?;
        if breakpoints(dap)?.iter().any(|&(_, a)| a == pc) {
            step(dap, true)?;
            // the step itself may have stopped on a watchpoint
            if read32(dap, DFSR)? & (1 << 2) != 0 {
                return stop_reason(dap).map(Some);
            }
        }
    }
    let _ = read32(dap, DFSR).and_then(|v| write32(dap, DFSR, v));
    cortexm::resume(dap)?;
    wait_halt(dap, timeout)
}

pub fn wait_halt<T: Transport>(dap: &mut Dap<T>, timeout: Duration) -> Result<Option<Stop>, Error> {
    let t = Instant::now();
    loop {
        if read32(dap, DHCSR)? & S_HALT != 0 {
            return stop_reason(dap).map(Some);
        }
        if t.elapsed() >= timeout {
            return Ok(None);
        }
        crate::clock::sleep(Duration::from_millis(1));
    }
}

/// Core register names by DCRSR.REGSEL (Armv7-M Table C1-22): r0-r12, sp, lr, the return address, xPSR, MSP, PSP,
/// and 20, CONTROL/FAULTMASK/BASEPRI/PRIMASK in one word (CONTROL in bits 31:24, PRIMASK in 7:0)
pub const REGS: &[(u16, &str)] = &[
    (0, "r0"), (1, "r1"), (2, "r2"), (3, "r3"), (4, "r4"), (5, "r5"), (6, "r6"), (7, "r7"), (8, "r8"), (9, "r9"),
    (10, "r10"), (11, "r11"), (12, "r12"), (13, "sp"), (14, "lr"), (15, "pc"), (16, "xpsr"), (17, "msp"), (18, "psp"),
    (20, "control:faultmask:basepri:primask"),
];

pub fn read_regs<T: Transport>(dap: &mut Dap<T>) -> Result<Vec<(&'static str, u32)>, Error> {
    REGS.iter().map(|&(n, name)| cortexm::read_reg(dap, n).map(|v| (name, v))).collect()
}

/// The core's run state in words: halted, running, sleeping, locked up, and whether it's been reset since DHCSR was
/// last read (S_RESET_ST, bit 25)
pub fn core_state(dhcsr: u32) -> Vec<&'static str> {
    let mut v = vec![if dhcsr & S_HALT != 0 { "halted" } else { "running" }];
    if dhcsr & S_SLEEP != 0 {
        v.push("sleeping");
    }
    if dhcsr & S_LOCKUP != 0 {
        v.push("locked up");
    }
    if dhcsr & (1 << 25) != 0 {
        v.push("reset since last read");
    }
    if dhcsr & C_DEBUGEN == 0 {
        v.push("debug off (C_DEBUGEN 0)");
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fpb_v1_comparator_values() {
        // lower halfword of the word at 0x08000100: REPLACE 01
        assert_eq!(fp_comp_value(0, 0x0800_0100).unwrap(), 0x4800_0101);
        // upper halfword: REPLACE 10
        assert_eq!(fp_comp_value(0, 0x0800_0102).unwrap(), 0x8800_0101);
        assert!(fp_comp_value(0, 0x2000_0000).is_err());
        assert!(fp_comp_value(0, 0x0800_0101).is_err());
        for a in [0x0800_0100, 0x0800_0102, 0x0000_0004, 0x1FFF_FFFE] {
            assert_eq!(fp_comp_addr(0, fp_comp_value(0, a).unwrap()), Some(a));
        }
        assert_eq!(fp_comp_addr(0, 0x4800_0100), None); // enable clear
        assert_eq!(fp_comp_addr(0, 0x0800_0101), None); // REPLACE 00 is a remap, not a breakpoint
    }

    #[test]
    fn fpb_v2_comparator_values() {
        assert_eq!(fp_comp_value(1, 0x2000_0102).unwrap(), 0x2000_0103);
        assert_eq!(fp_comp_addr(1, 0x2000_0103), Some(0x2000_0102));
    }

    use crate::fake_core::FakeCore;

    /// A loop of eight halfword instructions from 0x08000100; the fourth stores to 0x20000010
    fn core() -> Dap<FakeCore> {
        let path: Vec<u32> = (0..8).map(|i| 0x0800_0100 + 2 * i).collect();
        Dap::new(FakeCore::new(path, vec![(3, 0x2000_0010)]))
    }

    #[test]
    fn breakpoint_stops_the_run_there_and_the_next_run_steps_off_it() {
        let mut dap = core();
        cortexm::halt(&mut dap).unwrap();
        let _ = stop_reason(&mut dap).unwrap();
        assert_eq!(set_breakpoint(&mut dap, 0x0800_0106).unwrap(), 0);
        assert_eq!(set_breakpoint(&mut dap, 0x0800_0106).unwrap(), 0, "the same address twice uses one comparator");
        assert_eq!(set_breakpoint(&mut dap, 0x0800_010A).unwrap(), 1);
        assert_eq!(breakpoints(&mut dap).unwrap(), vec![(0, 0x0800_0106), (1, 0x0800_010A)]);
        let s = run_until_halt(&mut dap, Duration::from_millis(100)).unwrap().unwrap();
        assert_eq!((s.pc, s.reasons.clone()), (0x0800_0106, vec!["BKPT"]));
        // from the breakpoint: steps off it, runs to the next one
        let s = run_until_halt(&mut dap, Duration::from_millis(100)).unwrap().unwrap();
        assert_eq!((s.pc, s.reasons.clone()), (0x0800_010A, vec!["BKPT"]));
        assert_eq!(clear_breakpoints(&mut dap, Some(0x0800_0106)).unwrap(), 1);
        assert_eq!(breakpoints(&mut dap).unwrap(), vec![(1, 0x0800_010A)]);
        assert_eq!(clear_breakpoints(&mut dap, None).unwrap(), 1);
        // nothing set: the run doesn't halt
        assert_eq!(run_until_halt(&mut dap, Duration::from_millis(20)).unwrap(), None);
    }

    #[test]
    fn step_moves_one_instruction_even_from_a_breakpoint() {
        let mut dap = core();
        cortexm::halt(&mut dap).unwrap();
        assert_eq!(cortexm::read_reg(&mut dap, cortexm::REG_PC).unwrap(), 0x0800_0100);
        set_breakpoint(&mut dap, 0x0800_0100).unwrap();
        assert_eq!(step(&mut dap, true).unwrap(), 0x0800_0102);
        assert_eq!(step(&mut dap, true).unwrap(), 0x0800_0104);
        // the breakpoint is back on after the step over it
        assert_eq!(read32(&mut dap, FP_CTRL).unwrap() & 1, 1);
        clear_breakpoints(&mut dap, None).unwrap();
        cortexm::resume(&mut dap).unwrap();
        assert!(step(&mut dap, true).is_err(), "a running core isn't stepped");
    }

    #[test]
    fn write_watchpoint_halts_after_the_store() {
        let mut dap = core();
        cortexm::halt(&mut dap).unwrap();
        let _ = stop_reason(&mut dap).unwrap();
        assert!(set_watchpoint(&mut dap, 0x2000_0011, 4, Access::Write).is_err(), "unaligned");
        assert_eq!(set_watchpoint(&mut dap, 0x2000_0010, 4, Access::Write).unwrap(), 0);
        let w = watchpoints(&mut dap).unwrap();
        assert_eq!((w.len(), w[0].addr, w[0].size, w[0].access), (1, 0x2000_0010, 4, Access::Write));
        let s = run_until_halt(&mut dap, Duration::from_millis(100)).unwrap().unwrap();
        // the store is the instruction at 0x08000106; the core halts on the one after
        assert_eq!((s.pc, s.reasons.clone()), (0x0800_0108, vec!["DWTTRAP"]));
        assert_eq!(clear_watchpoints(&mut dap, None).unwrap(), 1);
        assert!(watchpoints(&mut dap).unwrap().is_empty());
    }

    #[test]
    fn a_watchpoint_on_another_word_never_fires() {
        let mut dap = core();
        cortexm::halt(&mut dap).unwrap();
        set_watchpoint(&mut dap, 0x2000_0020, 4, Access::Write).unwrap();
        assert_eq!(run_until_halt(&mut dap, Duration::from_millis(20)).unwrap(), None);
    }

    #[test]
    fn regs_read_by_name() {
        let mut dap = core();
        cortexm::halt(&mut dap).unwrap();
        cortexm::write_reg(&mut dap, 3, 0x1234).unwrap();
        let r = read_regs(&mut dap).unwrap();
        assert_eq!(r.iter().find(|x| x.0 == "r3").unwrap().1, 0x1234);
        assert_eq!(r.iter().find(|x| x.0 == "pc").unwrap().1, 0x0800_0100);
    }

    #[test]
    fn dfsr_and_state_words() {
        assert_eq!(dfsr_names(0b00110), ["BKPT", "DWTTRAP"]);
        assert_eq!(core_state(S_HALT | C_DEBUGEN), ["halted"]);
        assert_eq!(core_state(S_LOCKUP), ["running", "locked up", "debug off (C_DEBUGEN 0)"]);
    }
}
