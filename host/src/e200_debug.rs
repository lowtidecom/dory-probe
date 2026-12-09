//! e200 debug commands on top of e200.rs: hardware breakpoints (IAC1-4) and watchpoints (DAC1-2), why the
//! core stopped (DBSR), the exception and reset state (`faults`), PC and memory sampling by halting
//! (the z0h has no way to read either while it runs: Nexus class 1 only), and `doctor` for a JTAG-only e200
//! chain.
//!
//! Breakpoints and watchpoints live in the OnCE (DBCR0 with EDM): every `dory e200` command keeps them
//! (e200.rs `enter_session`), run_until borrows IAC1 for a stub's stop and puts it back, and a Test-Logic-
//! A reset clears DBCR0[EDM] and with it every enable; a `--tlr` doesn't, on the MPC5777C (TL37). The DAC compare is the exact effective address
//! of the access (DBCR2 at its reset value: no masks), so a byte load inside a watched word doesn't hit unless it
//! is at the word's address. A range (DBCR2 DAC12M 0b10) takes both DACs: DAC1 <= EA < DAC2.

use crate::dap::{Dap, Error, Transport};
use crate::e200::{self, dbcr0, dbsr, rs, spr, Jtag, Once};
use serde::Serialize;
use crate::clock::Instant;
use std::time::Duration;

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

const IAC: [(u16, u32); 4] = [(rs::IAC1, dbcr0::IAC1), (rs::IAC2, dbcr0::IAC2), (rs::IAC3, dbcr0::IAC3), (rs::IAC4, dbcr0::IAC4)];
/// IAC4-8, which share DBSR's IAC4 bit on the e200z759n3; IAC5-8 are set through `dreg`
const IAC4_8: [(u16, u32); 5] = [(rs::IAC4, dbcr0::IAC4), (rs::IAC5, dbcr0::IAC5), (rs::IAC6, dbcr0::IAC6), (rs::IAC7, dbcr0::IAC7), (rs::IAC8, dbcr0::IAC8)];
const IAC_AT: [&str; 4] = ["IAC1 (the pc is its address)", "IAC2 (the pc is its address)", "IAC3 (the pc is its address)", "IAC4 (the pc is its address)"];
const DAC: [(u16, u32, u32); 2] = [(rs::DAC1, dbcr0::DAC1R, dbcr0::DAC1W), (rs::DAC2, dbcr0::DAC2R, dbcr0::DAC2W)];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Access {
    Read,
    Write,
    Any,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Points {
    /// (slot 1-4, address) of each enabled IAC
    pub breaks: Vec<(usize, String)>,
    /// (slot 1-2, address, access) of each enabled DAC
    pub watches: Vec<(usize, String, Access)>,
}

fn enables<J: Jtag>(o: &mut Once<J>) -> Result<u32, Error> {
    Ok(o.read32(rs::DBCR0)? & dbcr0::USER)
}

/// The enabled breakpoints and watchpoints
pub fn points<J: Jtag>(o: &mut Once<J>) -> Result<Points, Error> {
    let en = enables(o)?;
    let mut p = Points { breaks: vec![], watches: vec![] };
    for (k, (r, bit)) in IAC.iter().enumerate() {
        if en & bit != 0 {
            p.breaks.push((k + 1, format!("{:#010x}", o.read32(*r)?)));
        }
    }
    for (k, (r, rd, wr)) in DAC.iter().enumerate() {
        let a = match (en & rd != 0, en & wr != 0) {
            (true, true) => Access::Any,
            (true, false) => Access::Read,
            (false, true) => Access::Write,
            _ => continue,
        };
        p.watches.push((k + 1, format!("{:#010x}", o.read32(*r)?), a));
    }
    Ok(p)
}

/// A hardware breakpoint at `addr` (an instruction's address; VLE instructions are halfword aligned) in the
/// first free IAC, IAC2-4 before IAC1 (which stubs borrow). Returns the slot (1-4); one already at `addr`
/// is returned as it is.
pub fn set_break<J: Jtag>(o: &mut Once<J>, addr: u32) -> Result<usize, Error> {
    if addr & 1 != 0 {
        return Err(err(format!("{addr:#010x}: instructions are halfword aligned")));
    }
    o.while_halted(|o| set_break_halted(o, addr))
}

fn set_break_halted<J: Jtag>(o: &mut Once<J>, addr: u32) -> Result<usize, Error> {
    let en = enables(o)?;
    for (k, (r, bit)) in IAC.iter().enumerate() {
        if en & bit != 0 && o.read32(*r)? == addr {
            return Ok(k + 1);
        }
    }
    for k in [1, 2, 3, 0] {
        let (r, bit) = IAC[k];
        if en & bit == 0 {
            // EDM first: right after a reset EDM is clear and the z7 drops an IAC write (reads back 0, 2026-12-05
            // R0/R1 on the DEVB), as run_until found
            o.set_dbcr0(en)?;
            o.write32(r, addr)?;
            o.set_dbcr0(en | bit)?;
            if o.read32(r)? != addr {
                return Err(err(format!("IAC{} reads back {:#010x}, not {addr:#010x}: this core may not have it", k + 1, o.read32(r)?)));
            }
            return Ok(k + 1);
        }
    }
    Err(err("all four instruction breakpoints (IAC1-4) are in use: clear one first"))
}

/// A data watchpoint on accesses to `addr` in the first free DAC. Returns the slot (1-2).
pub fn set_watch<J: Jtag>(o: &mut Once<J>, addr: u32, a: Access) -> Result<usize, Error> {
    o.while_halted(|o| set_watch_halted(o, addr, a))
}

fn set_watch_halted<J: Jtag>(o: &mut Once<J>, addr: u32, a: Access) -> Result<usize, Error> {
    let en = enables(o)?;
    if range_set(o)? {
        return Err(err("both data watchpoints (DAC1-2) are one range: clear it first"));
    }
    if en & DAC_ALL == 0 {
        // nothing watched: DBCR2 back to exact compares, in case an old range was left there (a --tlr, a crash)
        let d2 = o.read32(rs::DBCR2)?;
        if d2 & DBCR2_DAC12M != 0 {
            o.write32(rs::DBCR2, d2 & !DBCR2_DAC12M)?;
        }
    }
    for (k, (r, rd, wr)) in DAC.iter().enumerate() {
        if en & (rd | wr) == 0 {
            let bits = match a {
                Access::Read => *rd,
                Access::Write => *wr,
                Access::Any => rd | wr,
            };
            dvc_off(o, k)?;
            o.write32(*r, addr)?;
            o.set_dbcr0(en | bits)?;
            if o.read32(*r)? != addr {
                return Err(err(format!("DAC{} reads back {:#010x}, not {addr:#010x}: this core may not have it", k + 1, o.read32(*r)?)));
            }
            return Ok(k + 1);
        }
    }
    Err(err("both data watchpoints (DAC1-2) are in use: clear one first"))
}

/// Clear the breakpoints and watchpoints at `addr` (all of them with None); returns how many
pub fn clear<J: Jtag>(o: &mut Once<J>, addr: Option<u32>) -> Result<usize, Error> {
    o.while_halted(|o| clear_halted(o, addr))
}

fn clear_halted<J: Jtag>(o: &mut Once<J>, addr: Option<u32>) -> Result<usize, Error> {
    let mut en = enables(o)?;
    let mut n = 0;
    for (r, bit) in IAC {
        if en & bit != 0 && addr.is_none_or(|a| o.read32(r).ok() == Some(a)) {
            en &= !bit;
            n += 1;
        }
    }
    // IAC5-8 (z7), set only through `dreg`: `break` keeps to IAC1-4, whose step-off `go` knows
    for (r, bit) in [(rs::IAC5, dbcr0::IAC5), (rs::IAC6, dbcr0::IAC6), (rs::IAC7, dbcr0::IAC7), (rs::IAC8, dbcr0::IAC8)] {
        if en & bit != 0 && addr.is_none_or(|a| o.read32(r).ok() == Some(a)) {
            en &= !bit;
            n += 1;
        }
    }
    for (k, (r, rd, wr)) in DAC.iter().enumerate() {
        if en & (rd | wr) != 0 && addr.is_none_or(|a| o.read32(*r).ok() == Some(a)) {
            en &= !(rd | wr);
            n += 1;
            dvc_off(o, k)?;
        }
    }
    o.set_dbcr0(en)?;
    Ok(n)
}

/// Clear the instruction breakpoints (IACs) at `addr`, leaving any watchpoint there; returns how many
pub fn clear_break<J: Jtag>(o: &mut Once<J>, addr: u32) -> Result<usize, Error> {
    o.while_halted(|o| {
        let mut en = enables(o)?;
        let mut n = 0;
        for (r, bit) in IAC {
            if en & bit != 0 && o.read32(r)? == addr {
                en &= !bit;
                n += 1;
            }
        }
        o.set_dbcr0(en)?;
        Ok(n)
    })
}

/// Clear the data watchpoints (DACs) on `addr` set for access `a`, leaving breakpoints; returns how many
pub fn clear_watch<J: Jtag>(o: &mut Once<J>, addr: u32, a: Access) -> Result<usize, Error> {
    o.while_halted(|o| {
        let mut en = enables(o)?;
        let mut n = 0;
        for (r, rd, wr) in DAC {
            let bits = match a {
                Access::Read => rd,
                Access::Write => wr,
                Access::Any => rd | wr,
            };
            if en & (rd | wr) == bits && o.read32(r)? == addr {
                en &= !bits;
                n += 1;
            }
        }
        o.set_dbcr0(en)?;
        Ok(n)
    })
}

/// On a halted core: the data watchpoint that stopped it, as (DAC slot 1-2, its address, the access that hit), from
/// the event status. If that's empty (the z7's EDBSR0 doesn't outlive the JTAGC taking the TAP back) and exactly one
/// DAC is set with no IAC at the pc, that one, with the access it was set for. None for anything else.
pub fn watch_hit<J: Jtag>(o: &mut Once<J>) -> Result<Option<(usize, u32, Access)>, Error> {
    let d = o.events()?;
    if range_set(o)? {
        // either DAC's status bits may be the one set; a range is DAC1's address, with the access it was set for
        let en = enables(o)?;
        let ds = dbsr::DAC1R | dbsr::DAC1W | dbsr::DAC2R | dbsr::DAC2W;
        if d & ds == 0 && d != 0 {
            return Ok(None);
        }
        let a = match (en & (dbcr0::DAC1R | dbcr0::DAC2R) != 0, en & (dbcr0::DAC1W | dbcr0::DAC2W) != 0) {
            (true, true) => Access::Any,
            (true, false) => Access::Read,
            (false, true) => Access::Write,
            _ => return Ok(None),
        };
        return Ok(Some((1, o.read32(rs::DAC1)?, a)));
    }
    for (k, (r, _, _)) in DAC.iter().enumerate() {
        let (rb, wb) = if k == 0 { (dbsr::DAC1R, dbsr::DAC1W) } else { (dbsr::DAC2R, dbsr::DAC2W) };
        let a = match (d & rb != 0, d & wb != 0) {
            (true, true) => Access::Any,
            (true, false) => Access::Read,
            (false, true) => Access::Write,
            _ => continue,
        };
        return Ok(Some((k + 1, o.read32(*r)?, a)));
    }
    if d != 0 {
        return Ok(None);
    }
    let p = points(o)?;
    let pc = o.entry.map(|e| e.pc);
    if p.watches.len() != 1 || p.breaks.iter().any(|(_, a)| Some(u32::from_str_radix(a.trim_start_matches("0x"), 16).unwrap_or(0)) == pc) {
        return Ok(None);
    }
    let (k, a, acc) = &p.watches[0];
    Ok(Some((*k, u32::from_str_radix(a.trim_start_matches("0x"), 16).unwrap_or(0), *acc)))
}

#[derive(Debug, Clone, Serialize)]
pub struct Stop {
    #[serde(serialize_with = "crate::hex::u32")]
    pub pc: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub dbsr: u32,
    pub why: Vec<&'static str>,
}

/// Wait for the core to stop (a breakpoint, a watchpoint, an se_illegal with OCR[FDB]); what DBSR says
pub fn wait<J: Jtag>(o: &mut Once<J>, timeout: Duration) -> Result<Option<Stop>, Error> {
    let t = Instant::now();
    loop {
        let s = o.status()?;
        if s.debug() {
            let c = o.read_cpuscr()?;
            o.entry = Some(c);
            let d = o.events()?;
            let mut why = dbsr::names(d);
            // DBSR's IAC4 bit is IAC4-8's (CRM Table 12-13, G9857): name the one whose address is the pc
            if d & dbcr0::IAC4 != 0 {
                let en = enables(o)?;
                let mut at = vec![];
                for (n, (r, bit)) in IAC4_8.iter().enumerate() {
                    if en & bit != 0 && o.read32(*r)? & !1 == c.pc & !1 {
                        at.push(n + 4);
                    }
                }
                let name: &'static str = match at[..] {
                    [4] => "IAC4",
                    [k] => ["IAC5 (DBSR's IAC4-8 bit; IAC5 is at the pc)", "IAC6 (DBSR's IAC4-8 bit; IAC6 is at the pc)", "IAC7 (DBSR's IAC4-8 bit; IAC7 is at the pc)", "IAC8 (DBSR's IAC4-8 bit; IAC8 is at the pc)"][k - 5],
                    _ => "IAC4-8 (DBSR has one bit for them; none, or more than one, is at the pc)",
                };
                for w in why.iter_mut().filter(|w| **w == "IAC4") {
                    *w = name;
                }
            }
            if why.is_empty() && o.has_edbsr() {
                // EDBSR0 is cleared with EDBCR0 whenever the JTAGC takes the TAP back, so a hit that happened
                // under an earlier command has no status left: say which breakpoint is at the pc
                let en = enables(o)?;
                for (k, (r, bit)) in IAC.iter().enumerate() {
                    if en & bit != 0 && o.read32(*r)? == c.pc {
                        why.push(IAC_AT[k]);
                    }
                }
                for (k, (r, bit)) in IAC4_8[1..].iter().enumerate() {
                    if en & bit != 0 && o.read32(*r)? & !1 == c.pc {
                        why.push(["IAC5 (the pc is its address)", "IAC6 (the pc is its address)", "IAC7 (the pc is its address)", "IAC8 (the pc is its address)"][k]);
                    }
                }
                if why.is_empty() && en & (dbcr0::DAC1R | dbcr0::DAC1W | dbcr0::DAC2R | dbcr0::DAC2W) != 0 {
                    why.push("a watchpoint, likely (one is set; the z7 keeps no event status from an earlier command)");
                }
            }
            if why.is_empty() {
                why.push("no DBSR event (OCR[DR], or se_illegal with FDB)");
            }
            return Ok(Some(Stop { pc: c.pc, dbsr: d, why }));
        }
        // a Ctrl-C or a client's cancel: as a timeout, the core left running
        if t.elapsed() > timeout || crate::interrupt::hit() {
            return Ok(None);
        }
        crate::clock::sleep(Duration::from_millis(5));
    }
}

/// MPC560xB reset generation module (RM chapter 9): RGM_FES at 0xC3FE_4000, RGM_DES at +2, read as one word
pub const RGM_FES: u32 = 0xC3FE_4000;
/// MPC5777C SIU_RSR (MPC5777CRM Rev. 8 §8.2.2): the last reset's sources; this part has no RGM
pub const SIU_RSR_5777: u32 = 0xC3F9_000C;
/// Flag names in bit order, from CodeWarrior's MPC5606B.h (the RM rev 2 figures lost most names in the PDF)
const FES: [(u32, &str); 10] = [
    (0x8000, "F_EXR (external reset)"),
    (0x0100, "F_FLASH"),
    (0x0080, "F_LVD45"),
    (0x0040, "F_CMU_FHL"),
    (0x0020, "F_CMU_OLR"),
    (0x0010, "F_FMPLL"),
    (0x0008, "F_CHKSTOP"),
    (0x0004, "F_SOFT_FUNC"),
    (0x0002, "F_CORE"),
    (0x0001, "F_JTAG"),
];
const DES: [(u32, &str); 6] = [(0x8000, "F_POR"), (0x0010, "F_LVD27_VREG"), (0x0008, "F_LVD27"), (0x0004, "F_SWT (watchdog)"), (0x0002, "F_LVD12_PD1"), (0x0001, "F_LVD12_PD0")];

pub fn reset_flags(fes: u32, des: u32) -> Vec<&'static str> {
    FES.iter().filter(|(b, _)| fes & b != 0).chain(DES.iter().filter(|(b, _)| des & b != 0)).map(|(_, n)| *n).collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct Faults {
    #[serde(serialize_with = "crate::hex::u32")]
    pub pc: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub msr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub srr0: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub srr1: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub csrr0: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub csrr1: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub esr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub dear: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub mcsr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub ivpr: u32,
    /// The MPC560xB's RGM_FES/RGM_DES; None on the MPC5777C, which has no RGM (G9531)
    #[serde(serialize_with = "crate::hex::opt_u32", skip_serializing_if = "Option::is_none")]
    pub rgm_fes: Option<u32>,
    #[serde(serialize_with = "crate::hex::opt_u32", skip_serializing_if = "Option::is_none")]
    pub rgm_des: Option<u32>,
    /// The MPC5777C's SIU_RSR (RM §8.2.2), its record of the last reset, where the MPC560xB has RGM (G9531)
    #[serde(serialize_with = "crate::hex::opt_u32", skip_serializing_if = "Option::is_none")]
    pub siu_rsr: Option<u32>,
    pub resets: Vec<&'static str>,
    pub esr_bits: Vec<&'static str>,
}

/// ESR bits (Book E / e200z0: PIL, PPR, PTR, ST, DLK, ILK, BO, SPE, VLEMI, ...) as integers
pub const ESR: [(u32, &str); 8] = [
    (0x0800_0000, "PIL (illegal instruction)"),
    (0x0400_0000, "PPR (privileged)"),
    (0x0200_0000, "PTR (trap)"),
    (0x0080_0000, "ST (store)"),
    (0x0002_0000, "BO (byte ordering)"),
    (0x0000_0020, "VLEMI (VLE instruction)"),
    (0x0000_0002, "MIF (misaligned instruction fetch)"),
    (0x0000_0001, "XTE (external termination error)"),
];

/// The exception state of a halted core and the last resets: where an exception came from (SRR0/CSRR0),
/// why (ESR, MCSR, DEAR), where the vectors are (IVPR), and RGM's reset flags
pub fn faults<J: Jtag>(o: &mut Once<J>) -> Result<Faults, Error> {
    let e = o.need_halt()?;
    // the MPC5777C (a z7) has no RGM at 0xC3FE_4000: its last reset is SIU_RSR, read over Nexus (physical, whatever
    // the MMU holds); reading RGM there gave a false "no flags" (G9531)
    let (fes, des, rsr) = if o.has_edbsr() {
        (None, None, Some(o.nexus_read_words(SIU_RSR_5777, 1, crate::e200_nexus::Size::Word)?[0]))
    } else {
        let r = o.read32_mem(RGM_FES)?;
        (Some(r >> 16), Some(r & 0xFFFF), None)
    };
    let esr = o.read_spr(spr::ESR)?;
    Ok(Faults {
        pc: e.pc,
        msr: e.msr,
        srr0: o.read_spr(spr::SRR0)?,
        srr1: o.read_spr(spr::SRR1)?,
        csrr0: o.read_spr(spr::CSRR0)?,
        csrr1: o.read_spr(spr::CSRR1)?,
        esr,
        dear: o.read_spr(spr::DEAR)?,
        mcsr: o.read_spr(spr::MCSR)?,
        ivpr: o.read_spr(spr::IVPR)?,
        rgm_fes: fes,
        rgm_des: des,
        siu_rsr: rsr,
        resets: match (rsr, fes, des) {
            (Some(v), _, _) => crate::e200_safety::rsr_sources(v),
            (None, Some(f), Some(d)) => reset_flags(f, d),
            _ => vec![],
        },
        esr_bits: ESR.iter().filter(|(b, _)| esr & b != 0).map(|(_, n)| *n).collect(),
    })
}

/// Where a PC is on the MPC5606BK
pub fn region(pc: u32) -> &'static str {
    match pc {
        0x0000_0000..=0x000F_FFFF => "CFlash",
        0x0080_0000..=0x0080_FFFF => "DFlash",
        0x4000_0000..=0x4001_3FFF => "SRAM",
        0xFFFF_C000..=0xFFFF_FFFF => "BAM ROM (boot assist: J17 at FAB, or no valid RCHW)",
        _ => "somewhere unmapped",
    }
}

/// A PC's region by the part file's [memory] (its boot ROM named as the vendor's boot code), or the MPC5606BK's map
/// when there's no part file to go by
pub fn region_of(part: Option<&crate::parts::PartFile>, pc: u32) -> String {
    let Some(m) = part.and_then(|p| p.memory.as_ref()) else { return region(pc).to_string() };
    let hit = |r: &crate::parts::Region| (r.base as u64..r.base as u64 + r.len()).contains(&(pc as u64));
    if let Some(r) = m.boot_rom.iter().find(|r| hit(r)) {
        return format!("{} (the vendor's boot code: no valid boot word, or serial boot)", r.name);
    }
    m.flash.iter().chain(&m.ram).find(|r| hit(r)).map(|r| r.name.clone()).unwrap_or_else(|| "somewhere unmapped".into())
}

/// PC samples by halting: each one stops the core for a few ms (the z0h has no PC sampling while running).
/// Returns (pc, count) most frequent first, and the samples taken.
pub fn profile<J: Jtag>(o: &mut Once<J>, samples: usize, gap: Duration) -> Result<(Vec<(u32, usize)>, usize), Error> {
    if o.halted() {
        return Err(err("the core is halted: profile samples a running core"));
    }
    let mut h = std::collections::BTreeMap::new();
    for _ in 0..samples {
        let e = o.halt()?;
        *h.entry(e.pc).or_insert(0usize) += 1;
        o.resume()?;
        crate::clock::sleep(gap);
    }
    let mut v: Vec<(u32, usize)> = h.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok((v, samples))
}

/// Words at `addrs` read every `every` for `count` rounds, the core halted for each read and resumed:
/// what `dory watch` does on an Arm core without stopping it. `each` sees every round as it's read.
pub fn sample<J: Jtag>(o: &mut Once<J>, addrs: &[u32], every: Duration, count: usize, each: &mut dyn FnMut(f64, &[u32])) -> Result<Vec<(f64, Vec<u32>)>, Error> {
    let t = Instant::now();
    let mut out = vec![];
    for _ in 0..count {
        if crate::interrupt::hit() {
            break;
        }
        let was = !o.halted();
        if was {
            o.halt()?;
        }
        let v = addrs.iter().map(|&a| o.read32_mem(a)).collect::<Result<Vec<_>, _>>()?;
        if was {
            o.resume()?;
        }
        let ts = t.elapsed().as_secs_f64();
        each(ts, &v);
        out.push((ts, v));
        crate::clock::sleep(every);
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub t_s: f64,
    #[serde(serialize_with = "crate::hex::u32")]
    pub pc: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub lr: u32,
    /// The watched word after the store (a single-address watch only: a range doesn't say which word)
    #[serde(serialize_with = "crate::hex::u32")]
    pub value: u32,
    /// A range watch: r0-r31 at the hit, so the store's address and value can be worked out from the instruction
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gprs: Option<Vec<String>>,
    /// A range watch: the 8 bytes before the pc (the store is the instruction that ends there), hex
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// DBCR2[DAC12M] (bits 8-9): 0b10 is DAC1 <= EA < DAC2, the two DACs as one range
const DBCR2_DAC12M: u32 = 0x00C0_0000;

/// DBCR2's data value compare fields, the Book E layout (the e200z3 RM Rev. 2 Table 2-19 reserves DBCR2 44-63 for
/// them): DVC1M 44-45 and DVC2M 46-47 (00 off, 01 every enabled byte, 10 any), DVC1BE 48-55 and DVC2BE 56-63, a
/// bit a byte lane of the doubleword, B0 (byte 0) the most significant. The e200z759n3 has DVC1-2 (OnCE 0x26/0x27,
/// CRM Rev. 2 Table 12-24); its DBCR2 layout is taken to be this one and is checked by reading it back
fn dvc_mask(k: usize) -> u32 {
    (3 << (18 - 2 * k)) | (0xFF << (8 - 8 * k))
}

/// DBCR2 and DVCk for a `size`-byte access at `addr` holding `value`: (DBCR2's DVCkM|DVCkBE bits, DVCk)
pub fn dvc_fields(k: usize, addr: u32, size: u32, value: u32) -> (u32, u64) {
    let o = addr & 7;
    let be: u32 = (o..o + size).map(|i| 1u32 << (7 - i)).sum();
    let v = if size == 4 { value as u64 } else { value as u64 & ((1u64 << (8 * size)) - 1) };
    ((1 << (18 - 2 * k)) | (be << (8 - 8 * k)), v << (8 * (8 - o - size)))
}

/// DAC k's value compare off (z7 only: the z0h's DBCR2 has no such fields)
fn dvc_off<J: Jtag>(o: &mut Once<J>, k: usize) -> Result<(), Error> {
    if !o.has_edbsr() {
        return Ok(());
    }
    let d2 = o.read32(rs::DBCR2)?;
    if d2 & dvc_mask(k) != 0 {
        o.write32(rs::DBCR2, d2 & !dvc_mask(k))?;
    }
    Ok(())
}

/// A data watchpoint that halts only when the access's value is `value` (DAC plus DVC): a `size`-byte access
/// (1, 2 or 4) at `addr`, which must be aligned to it. Returns (slot, DBCR2, DVCk) as read back; refused, with the
/// watchpoint cleared, if DBCR2 or DVCk doesn't read back as written (a core without the compare)
pub fn set_watch_value<J: Jtag>(o: &mut Once<J>, addr: u32, a: Access, size: u32, value: u32) -> Result<(usize, u32, u64), Error> {
    if !o.has_edbsr() {
        return Err(err("a value compare is the e200z759n3's (MPC5777C) DVC1-2"));
    }
    if !matches!(size, 1 | 2 | 4) || !addr.is_multiple_of(size) {
        return Err(err(format!("{addr:#010x}: a {size}-byte access must be aligned to {size} (sizes 1, 2 or 4)")));
    }
    if size < 4 && value >> (8 * size) != 0 {
        return Err(err(format!("{value:#x} doesn't fit in {size} byte{}", if size == 1 { "" } else { "s" })));
    }
    o.while_halted(|o| {
        let k = set_watch_halted(o, addr, a)? - 1;
        let (bits, dvc) = dvc_fields(k, addr, size, value);
        let dvc_rs = if k == 0 { rs::DVC1 } else { rs::DVC2 };
        o.write_reg(dvc_rs, e200::bits(dvc as u128, 64))?;
        let d2 = o.read32(rs::DBCR2)?;
        o.write32(rs::DBCR2, d2 & !dvc_mask(k) | bits)?;
        let back2 = o.read32(rs::DBCR2)?;
        let backv = e200::value(&o.read_reg(dvc_rs, 64)?) as u64;
        if back2 & dvc_mask(k) != bits || backv != dvc {
            clear_halted(o, Some(addr))?;
            return Err(err(format!(
                "the value compare didn't stick: DBCR2 reads {back2:#010x} (wrote {:#010x}), DVC{} {backv:#018x} (wrote {dvc:#018x}); watchpoint cleared",
                d2 & !dvc_mask(k) | bits,
                k + 1
            )));
        }
        Ok((k + 1, back2, backv))
    })
}
const DBCR2_DAC_RANGE: u32 = 0x0080_0000;
const DAC_ALL: u32 = dbcr0::DAC1R | dbcr0::DAC1W | dbcr0::DAC2R | dbcr0::DAC2W;

/// DBCR2 says the DACs are one range and a DAC is enabled
fn range_set<J: Jtag>(o: &mut Once<J>) -> Result<bool, Error> {
    Ok(enables(o)? & DAC_ALL != 0 && o.read32(rs::DBCR2)? & DBCR2_DAC12M == DBCR2_DAC_RANGE)
}

/// Both DACs as one watched range, DAC1 <= EA < DAC2 (DBCR2 DAC12M 0b10), for access `a`. The compare is on the
/// access's own address, so an access that starts below `lo` and runs into the range doesn't hit. Refuses if
/// either DAC is in use. Returns DBCR2 as it was, for [`clear_watch_range`].
pub fn set_watch_range<J: Jtag>(o: &mut Once<J>, lo: u32, hi: u32, a: Access) -> Result<u32, Error> {
    o.while_halted(|o| set_range_halted(o, lo, hi, a))
}

fn set_range_halted<J: Jtag>(o: &mut Once<J>, lo: u32, hi: u32, a: Access) -> Result<u32, Error> {
    if hi <= lo {
        return Err(err(format!("range {lo:#010x}-{hi:#010x}: empty")));
    }
    if enables(o)? & DAC_ALL != 0 {
        return Err(err("a range takes both data watchpoints (DAC1-2): clear them first"));
    }
    let bits = match a {
        Access::Read => dbcr0::DAC1R | dbcr0::DAC2R,
        Access::Write => dbcr0::DAC1W | dbcr0::DAC2W,
        Access::Any => DAC_ALL,
    };
    let old = o.read32(rs::DBCR2)?;
    o.write32(rs::DAC1, lo)?;
    o.write32(rs::DAC2, hi)?;
    o.write32(rs::DBCR2, old & !DBCR2_DAC12M | DBCR2_DAC_RANGE)?;
    let en = enables(o)?;
    o.set_dbcr0(en | bits)?;
    let back = (o.read32(rs::DAC1)?, o.read32(rs::DAC2)?, o.read32(rs::DBCR2)? & DBCR2_DAC12M);
    if back != (lo, hi, DBCR2_DAC_RANGE) {
        return Err(err(format!("DAC1 {:#010x} DAC2 {:#010x} DAC12M {:#x} read back: not the range asked for", back.0, back.1, back.2 >> 22)));
    }
    Ok(old)
}

/// Clear a range set by [`set_watch_range`]: both DACs off, DBCR2 back to `old` (or to exact compares with None)
pub fn clear_watch_range<J: Jtag>(o: &mut Once<J>, old: Option<u32>) -> Result<(), Error> {
    o.while_halted(|o| clear_range_halted(o, old))
}

fn clear_range_halted<J: Jtag>(o: &mut Once<J>, old: Option<u32>) -> Result<(), Error> {
    let en = enables(o)?;
    o.set_dbcr0(en & !DAC_ALL)?;
    let v = match old {
        Some(v) => v,
        None => o.read32(rs::DBCR2)? & !DBCR2_DAC12M,
    };
    o.write32(rs::DBCR2, v)?;
    Ok(())
}

/// What [`capture`] watches: one word, or every store in [lo, hi)
#[derive(Debug, Clone, Copy)]
pub enum Watch {
    Word(u32),
    Range(u32, u32),
}

/// `dory capture` for the e200: a write watchpoint on a word or a range; at each hit the PC (the instruction after
/// the store), LR and for a word the value stored, for a range r0-r31 and the code before the pc, then the core runs
/// on. Host-driven: each hit costs a halt and a resume over JTAG (tens of ms), so a fast loop is sampled, not
/// followed. The watchpoint is cleared after. `quiet`: a `timeout` with no hit ends the capture with what it has
/// (a boot's writes, then nothing), instead of an error. `each` sees every hit as it comes.
pub fn capture<J: Jtag>(o: &mut Once<J>, w: Watch, read: bool, count: usize, timeout: Duration, quiet: bool, each: &mut dyn FnMut(&Hit)) -> Result<Vec<Hit>, Error> {
    let was_halted = o.halted();
    if !was_halted {
        o.halt()?;
    }
    let (addr, dbcr2) = match w {
        Watch::Word(a) => {
            set_watch(o, a, if read { Access::Read } else { Access::Write })?;
            (a, None)
        }
        Watch::Range(lo, hi) => {
            let old = set_range_halted(o, lo, hi, if read { Access::Read } else { Access::Write })?;
            (lo, Some(old))
        }
    };
    let t = Instant::now();
    let mut hits = vec![];
    let r = (|| -> Result<(), Error> {
        for _ in 0..count {
            if crate::interrupt::hit() {
                break;
            }
            o.resume()?;
            let Some(s) = wait(o, timeout)? else {
                o.halt()?;
                if quiet {
                    return Ok(());
                }
                return Err(Error::Timeout(format!("no {} {addr:#010x} in {timeout:?} (after {} hits)", if read { "load from" } else { "store to" }, hits.len())));
            };
            let lr = o.read_spr(spr::LR)?;
            let h = match w {
                Watch::Word(a) => Hit { t_s: t.elapsed().as_secs_f64(), pc: s.pc, lr, value: o.read32_mem(a)?, gprs: None, code: None },
                Watch::Range(..) => {
                    let g = (0..32).map(|n| o.read_gpr(n).map(|v| format!("{v:#010x}"))).collect::<Result<Vec<_>, _>>()?;
                    let code = o.read_bytes(s.pc.wrapping_sub(8), 8).map(|b| b.iter().map(|x| format!("{x:02x}")).collect::<String>()).unwrap_or_default();
                    Hit { t_s: t.elapsed().as_secs_f64(), pc: s.pc, lr, value: 0, gprs: Some(g), code: Some(code) }
                }
            };
            each(&h);
            hits.push(h);
        }
        Ok(())
    })();
    match dbcr2 {
        None => {
            clear(o, Some(addr))?;
        }
        Some(old) => {
            clear_range_halted(o, Some(old))?;
        }
    }
    if !was_halted {
        o.resume()?;
    }
    r.map(|_| hits)
}

/// Where the speed finder's SRAM pattern goes on the MPC5606BK: the first KB of SRAM (saved before and
/// put back after, checked)
pub const TCK_RAM: (u32, usize) = (0x4000_0000, 256);

/// The speed finder (tck.rs) on an e200. At each speed, in this order:
/// 1. the BYPASS loopback and 2. the JTAGC's IDCODE, with the OnCE released to the JTAGC (no Test-Logic-
///    Reset: a halted core stays halted);
/// 3. only if both passed: `ram.1` words of SRAM at `ram.0` read by the fast path and compared with a read
///    at the slowest clock (loads only);
/// 4. only if that passed: a pattern written there and read back, both fast. These run instructions on the
///    core at the speed being tried, so they come after the checks that can't do anything to the target,
///    and the one that stores comes last: at a speed where injected instructions go wrong a store can land
///    anywhere (a checkstop on the board, 2026-11-30, RGM F_CHKSTOP).
///
/// The release and attach between them run at the slowest step's clock. The core is halted for the sweep
/// (resumed after if it was running) and the SRAM put back as it was. The clock is left at the chosen
/// speed (the slowest step if nothing was clean).
pub fn tck_sweep<T: Transport, R: crate::e200_fast::Runner<T>>(
    o: Once<crate::e200_fast::EngineJtag<T, R>>,
    clk_sys: u32,
    steps: &[u32],
    repeats: u32,
    bits: usize,
    ram: (u32, usize),
) -> Result<(crate::tck::Sweep, Once<crate::e200_fast::EngineJtag<T, R>>), Error> {
    tck_sweep_from(o, clk_sys, steps[0], steps, repeats, bits, ram)
}

/// As [`tck_sweep`], the references (IDCODE, TAP count, the SRAM's words) read at `slow_khz`
pub fn tck_sweep_from<T: Transport, R: crate::e200_fast::Runner<T>>(
    o: Once<crate::e200_fast::EngineJtag<T, R>>,
    clk_sys: u32,
    slow_khz: u32,
    steps: &[u32],
    repeats: u32,
    bits: usize,
    ram: (u32, usize),
) -> Result<(crate::tck::Sweep, Once<crate::e200_fast::EngineJtag<T, R>>), Error> {
    tck_plan(o, clk_sys, slow_khz, steps, crate::tck::Plan::Sweep { repeats }, bits, ram)
}

/// The e200's checks under either plan (tck::run): the cheap ones are BYPASS (1024 bits) and IDCODE, with no
/// SRAM access; the full ones add the SRAM read and the SRAM write-and-read
pub fn tck_plan<T: Transport, R: crate::e200_fast::Runner<T>>(
    mut o: Once<crate::e200_fast::EngineJtag<T, R>>,
    clk_sys: u32,
    slow_khz: u32,
    steps: &[u32],
    plan: crate::tck::Plan,
    bits: usize,
    ram: (u32, usize),
) -> Result<(crate::tck::Sweep, Once<crate::e200_fast::EngineJtag<T, R>>), Error> {
    use crate::tck::{self, Outcome};
    let slow = slow_khz * 1000;
    let was_running = !o.halted();
    if was_running {
        if let Some(at) = nexus_reference(&o) {
            return tck_plan_nexus(o, clk_sys, slow_khz, steps, plan, bits, (at, ram.1));
        }
        o.halt()?;
    }
    o.j.dap.swj_clock(slow)?;
    // SRAM never written since power-on fails its ECC check when read: nothing to keep there, and a pattern
    // written slowly is what the fast reads compare against
    let saved = o.read_words(ram.0, ram.1).ok();
    let reference = match &saved {
        Some(w) => w.clone(),
        None => {
            let w = tck::pattern_words(ram.1, 0x5EED);
            o.write_words(ram.0, &w)?;
            w
        }
    };
    // park before every release: the entry image (PC, MSR) and the clobbered GPRs go back, or the next attach
    // reads the state the debugger's own instructions left (a PC of 0x80000008 on the board, 2026-11-30)
    o.park()?;
    let aux = o.aux_ir;
    let mut j = o.release()?;
    let want = vec![Some(e200::idcode(&mut j)?)];
    let expect = tck::bypass_loopback(&mut j.dap, bits, 1, None)?.delay;
    let mut state = Some(Once::attach_core(j, false, aux)?);
    let mut broken: Option<Error> = None;
    let mut seed = 2u32;
    let s = tck::run(steps, plan, |k| tck::jtag_actual_hz(clk_sys, k * 1000), |k, full| {
        seed += 1;
        let Some(o) = state.take() else {
            return vec![Outcome::bad("attach", "the OnCE was lost at an earlier step")];
        };
        let mut v = vec![];
        let r = (|| -> Result<Once<_>, Error> {
            let mut o = o;
            o.park()?;
            let mut j = o.release()?;
            j.dap.swj_clock(k * 1000)?;
            let n = if full { bits } else { bits.min(1024) };
            v.push(tck::bypass_outcome(tck::bypass_loopback(&mut j.dap, n, seed, expect), expect));
            v.push(tck::idcode_outcome(e200::idcode(&mut j).map(|i| vec![Some(i)]), &want));
            j.dap.swj_clock(slow)?;
            let mut o = Once::attach_core(j, false, aux)?;
            if full && v.iter().all(|x| x.ok) {
                o.j.dap.swj_clock(k * 1000)?;
                let got = o.read_words(ram.0, ram.1);
                o.j.dap.swj_clock(slow)?;
                v.push(tck::pattern_outcome("sram-read", &reference, got));
            }
            if full && v.iter().all(|x| x.ok) {
                let w = tck::pattern_words(ram.1, seed);
                o.j.dap.swj_clock(k * 1000)?;
                let got = o.write_words(ram.0, &w).and_then(|_| o.read_words(ram.0, ram.1));
                o.j.dap.swj_clock(slow)?;
                v.push(tck::pattern_outcome("sram", &w, got));
                // the next step's read compares against what is there now
                if o.write_words(ram.0, &reference).is_err() {
                    v.push(Outcome::bad("sram", "the reference words didn't go back at the slow clock"));
                }
            }
            Ok(o)
        })();
        match r {
            Ok(o) => state = Some(o),
            Err(e) => {
                v.push(Outcome::bad("attach", format!("at the slow clock between checks: {e}")));
                broken.get_or_insert(e);
            }
        }
        v
    });
    let mut o = match (state, broken) {
        (Some(o), _) => o,
        (None, Some(e)) => return Err(e),
        (None, None) => return Err(err("the OnCE was lost during the speed sweep")),
    };
    o.j.dap.swj_clock(slow)?;
    if let Some(saved) = saved {
        o.write_words(ram.0, &saved)?;
        if o.read_words(ram.0, ram.1)? != saved {
            return Err(err(format!("the SRAM at {:#010x} didn't read back as it was after the speed sweep", ram.0)));
        }
    }
    o.j.dap.swj_clock(s.chosen_khz.unwrap_or(steps[0]) * 1000)?;
    if was_running {
        o.resume()?;
    }
    Ok((s, o))
}

/// Where a running z7's clock check reads its reference words, over Nexus: the start of the part file's largest
/// flash region (on the MPC5777C the Large blocks, with the RCHW). None for a core with no Nexus path here (the
/// z0h), or no part file with flash.
fn nexus_reference<J: crate::e200::Jtag>(o: &Once<J>) -> Option<u32> {
    if !o.has_edbsr() {
        return None;
    }
    let l = crate::parts::active().by_once_id(o.once_id)?;
    // len(), not size: a region given by its sectors has no size (G7413: High, the CSE's, was picked and machine-checks)
    l.file.memory.as_ref()?.flash.iter().max_by_key(|r| r.len()).map(|r| r.base)
}

/// [`tck_plan`] for a running z7: the core is never halted and nothing is written. The memory check is a Nexus
/// block read of flash at each step, compared with the same words read at the slow clock (bench 2026-12-04:
/// the old check halted the DEVB's program and wrote its SRAM at 0x40000000).
fn tck_plan_nexus<T: Transport, R: crate::e200_fast::Runner<T>>(
    o: Once<crate::e200_fast::EngineJtag<T, R>>,
    clk_sys: u32,
    slow_khz: u32,
    steps: &[u32],
    plan: crate::tck::Plan,
    bits: usize,
    reference_at: (u32, usize),
) -> Result<(crate::tck::Sweep, Once<crate::e200_fast::EngineJtag<T, R>>), Error> {
    use crate::e200_nexus::Size;
    use crate::tck::{self, Outcome};
    let slow = slow_khz * 1000;
    let (at, n) = (reference_at.0, reference_at.1 & !1);
    let mut o = o;
    o.j.dap.swj_clock(slow)?;
    let reference = o.nexus_read_words(at, n, Size::Double)?;
    let aux = o.aux_ir;
    let mut j = o.release()?;
    let want = vec![Some(e200::idcode(&mut j)?)];
    let expect = tck::bypass_loopback(&mut j.dap, bits, 1, None)?.delay;
    let mut state = Some(Once::attach_core(j, false, aux)?);
    let mut broken: Option<Error> = None;
    let mut seed = 2u32;
    let s = tck::run(steps, plan, |k| tck::jtag_actual_hz(clk_sys, k * 1000), |k, full| {
        seed += 1;
        let Some(o) = state.take() else {
            return vec![Outcome::bad("attach", "the OnCE was lost at an earlier step")];
        };
        let mut v = vec![];
        let r = (|| -> Result<Once<_>, Error> {
            let mut j = o.release()?;
            j.dap.swj_clock(k * 1000)?;
            let bn = if full { bits } else { bits.min(1024) };
            v.push(tck::bypass_outcome(tck::bypass_loopback(&mut j.dap, bn, seed, expect), expect));
            v.push(tck::idcode_outcome(e200::idcode(&mut j).map(|i| vec![Some(i)]), &want));
            j.dap.swj_clock(slow)?;
            let mut o = Once::attach_core(j, false, aux)?;
            if full && v.iter().all(|x| x.ok) {
                o.j.dap.swj_clock(k * 1000)?;
                let got = o.nexus_read_words(at, n, Size::Double);
                o.j.dap.swj_clock(slow)?;
                v.push(tck::pattern_outcome("nexus-read", &reference, got));
            }
            Ok(o)
        })();
        match r {
            Ok(o) => state = Some(o),
            Err(e) => {
                v.push(Outcome::bad("attach", format!("at the slow clock between checks: {e}")));
                broken.get_or_insert(e);
            }
        }
        v
    });
    let mut o = match (state, broken) {
        (Some(o), _) => o,
        (None, Some(e)) => return Err(e),
        (None, None) => return Err(err("the OnCE was lost during the speed sweep")),
    };
    o.j.dap.swj_clock(s.chosen_khz.unwrap_or(steps[0]) * 1000)?;
    Ok((s, o))
}

/// A runner that may be Dory's interface (where `--khz auto` keeps its record)
pub trait MaybeDory {
    fn dory(&mut self) -> Option<&mut (dyn crate::link::Link + 'static)> {
        None
    }
}
impl MaybeDory for Box<dyn crate::link::Link> {
    fn dory(&mut self) -> Option<&mut (dyn crate::link::Link + 'static)> {
        Some(&mut **self)
    }
}
impl MaybeDory for crate::e200_fast::ModelRunner {}

/// `--khz auto` on an e200 (tck_cache.rs): the ID is the JTAGC's IDCODE and the OnCE's JTAG ID; the quick check
/// is one step of [`tck_sweep`] at the cached clock (BYPASS 1024 bits, IDCODE, 32 SRAM words read and then
/// written, the references read at 250 kHz), the full one the whole sweep
pub struct E200Target<T: Transport, R: crate::e200_fast::Runner<T>> {
    pub o: Option<Once<crate::e200_fast::EngineJtag<T, R>>>,
    pub clk_sys: u32,
    /// The JTAGC's IDCODE: which part's clock registers [`core_hz`] may read
    pub idcode: u32,
    /// A check or a clock-register read found the core running and halted it (then resumed it)
    pub halted_running: bool,
}

/// The part file's `[clocks]` for the part with this JTAGC IDCODE, if it names a clock reader dory has (docs/147
/// §147.5's named behaviours: `mpc560xb-me-cgm`, `mpc5777c-siu-plldig`)
pub fn clocks_for(idcode: u32) -> Option<crate::parts::Clocks> {
    crate::parts::active().by_idcode(idcode).and_then(|l| l.file.clocks.clone()).filter(|c| crate::parts::CLOCK_READERS.iter().any(|r| r.0 == c.reader))
}

/// The crystal: `DORY_FXOSC_HZ`, else the part file's (the usual board's: the TRK-MPC5606B's 8 MHz, the
/// MPC5777C-DEVB's 40 MHz)
fn fxosc(c: &crate::parts::Clocks) -> u32 {
    std::env::var("DORY_FXOSC_HZ").ok().and_then(|v| v.parse().ok()).unwrap_or(c.fxosc_hz)
}

/// What a clock reader made of its registers
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// The core clock, when the reader works this source out
    pub hz: Option<u32>,
    pub source: String,
    /// The crystal is in the core clock's path, so a measured core clock gives a measured crystal
    pub crystal: bool,
    /// Core clocks per STM count at prescaler 1
    pub stm_div: u32,
    /// The eTPU's clock and how, where the reader knows it (the MPC5777C's): None where it doesn't
    pub etpu: Option<(Option<u32>, String)>,
}

/// The words a reader reads: its names for them and their addresses
fn clock_words(c: &crate::parts::Clocks) -> Vec<(&'static str, u32)> {
    let r = |n: &str| c.regs.get(n).copied().unwrap_or(0);
    match c.reader.as_str() {
        "mpc5777c-siu-plldig" => {
            let p = r("plldig");
            // PLLDIG's 0x0C-0x1C are reserved: a read there is a bus error (bench 2026-12-05)
            vec![("SIU_SYSDIV", r("sysdiv")), ("SIU_PCSIFR", r("pcsifr")), ("PLL0CR", p), ("PLL0DV", p + 0x08), ("PLL1CR", p + 0x20), ("PLL1DV", p + 0x28), ("PLL1FD", p + 0x30)]
        }
        _ => vec![("ME_GS", r("me_gs")), ("FMPLL_CR", r("fmpll_cr"))],
    }
}

/// The reader's arithmetic on the words [`clock_words`] names, read in that order
pub fn work_out(reader: &str, w: &[u32], fxosc: u32) -> Reading {
    match reader {
        "mpc5777c-siu-plldig" => mpc5777c_core_hz(w[0], w[1], [w[2], w[3]], [w[4], w[5], w[6]], fxosc),
        _ => {
            let s = sysclk_hz(w[0], w[1], fxosc);
            Reading { crystal: matches!(w[0] & 0xF, 0x2 | 0x4), hz: s.as_ref().map(|s| s.0), source: s.map(|s| s.1).unwrap_or_else(|| format!("S_SYSCLK {:#x} (not worked out here)", w[0] & 0xF)), stm_div: 1, etpu: None }
        }
    }
}

/// A word for a clock reader: over Nexus when `nexus`, else through the halted core
fn clk_rd<J: crate::e200::Jtag>(o: &mut Once<J>, nexus: bool, a: u32) -> Result<u32, Error> {
    Ok(if nexus { o.nexus_read_words(a, 1, crate::e200_nexus::Size::Word)?[0] } else { o.read_words(a, 1)?[0] })
}

fn clk_wr<J: crate::e200::Jtag>(o: &mut Once<J>, nexus: bool, a: u32, v: u32) -> Result<(), Error> {
    if nexus { o.nexus_write_words(a, &[v], crate::e200_nexus::Size::Word) } else { o.write_words(a, &[v]) }
}

/// Run `f` with the clock registers in reach: over Nexus on a running z7 (the core isn't stopped), else with the core
/// halted and resumed as it was
fn clk_access<J: crate::e200::Jtag, T>(o: &mut Once<J>, f: impl FnOnce(&mut Once<J>, bool) -> Result<T, Error>) -> Result<T, Error> {
    let running = !o.halted();
    let nexus = running && o.has_edbsr();
    if running && !nexus {
        o.halt()?;
    }
    let r = f(o, nexus);
    if running && !nexus {
        o.resume()?;
    }
    r
}

fn read_clock_words<J: crate::e200::Jtag>(o: &mut Once<J>, nexus: bool, c: &crate::parts::Clocks) -> Result<Vec<(&'static str, u32)>, Error> {
    clock_words(c).into_iter().map(|(n, a)| Ok((n, clk_rd(o, nexus, a)?))).collect()
}

/// The core clock from the registers the part file's `[clocks]` names: None for a part with no such section
pub fn core_hz<J: crate::e200::Jtag>(o: &mut Once<J>, idcode: u32) -> Result<Option<(u32, String)>, Error> {
    let Some(c) = clocks_for(idcode) else {
        return Ok(None);
    };
    let w = clk_access(o, |o, nx| read_clock_words(o, nx, &c))?;
    let r = work_out(&c.reader, &w.iter().map(|x| x.1).collect::<Vec<_>>(), fxosc(&c));
    Ok(r.hz.map(|h| (h, r.source)))
}

/// What `dory e200 clocks` measured (Q9)
#[derive(Debug, Clone, Serialize)]
pub struct Clocks {
    /// The reader's registers as read, in its order
    pub registers: Vec<(String, String)>,
    /// The clock source the registers name
    pub source: String,
    /// The core clock the registers give, with the crystal taken as `fxosc_assumed_hz`
    pub from_registers_hz: Option<u32>,
    pub fxosc_assumed_hz: u32,
    /// The core clock from the STM's count over `seconds` at prescaler 1 (times `stm_div`)
    pub measured_hz: u32,
    /// Core clocks per STM count: 1 on an MPC560xB, 2 on an MPC5777C (its STM runs on the platform clock)
    pub stm_div: u32,
    pub seconds: f64,
    /// The crystal the measurement implies (None when the crystal isn't in the path)
    pub fxosc_measured_hz: Option<u32>,
    /// The measured crystal is more than 3% off the one taken
    pub disagrees: bool,
    /// The eTPU's clock from the registers, where the reader knows it (not measured here)
    pub etpu_from_registers_hz: Option<u32>,
    pub etpu_source: Option<String>,
}

/// Measure the core clock with the STM, and from it the crystal (Q9). On a running z7 everything goes over Nexus and
/// the core runs on; otherwise the core is halted for about `secs` (the STM counts on: STM_CR.FRZ is cleared for the
/// count) and left as found. STM_CR is put back, and the count too when the STM was off.
pub fn measure_clocks<J: crate::e200::Jtag>(o: &mut Once<J>, idcode: u32, secs: f64) -> Result<Clocks, Error> {
    let c = clocks_for(idcode).ok_or_else(|| err(format!("no part file with a [clocks] section for IDCODE {idcode:#010x}")))?;
    let (stm_cr_at, stm_cnt_at) = (c.stm, c.stm + 4);
    let fxosc = fxosc(&c);
    clk_access(o, |o, nx| {
        let words = read_clock_words(o, nx, &c)?;
        let reading = work_out(&c.reader, &words.iter().map(|x| x.1).collect::<Vec<_>>(), fxosc);
        let (stm_cr, stm_cnt) = (clk_rd(o, nx, stm_cr_at)?, clk_rd(o, nx, stm_cnt_at)?);
        clk_wr(o, nx, stm_cr_at, 0x0000_0001)?; // TEN, prescaler 1, FRZ clear
        let read = |o: &mut Once<J>| -> Result<(u32, crate::clock::Instant), Error> {
            let t = crate::clock::Instant::now();
            let c = clk_rd(o, nx, stm_cnt_at)?;
            let half = t.elapsed() / 2;
            Ok((c, t + half))
        };
        let measured = (|| -> Result<(u32, f64), Error> {
            let (a, ta) = read(o)?;
            crate::clock::sleep(std::time::Duration::from_secs_f64(secs));
            let (b, tb) = read(o)?;
            let dt = (tb - ta).as_secs_f64();
            Ok(((b.wrapping_sub(a) as f64 / dt) as u32, dt))
        })();
        // STM_CR first: a timer that was off stops before its count goes back (the other order left it 0.7 ms on)
        clk_wr(o, nx, stm_cr_at, stm_cr)?;
        if stm_cr & 1 == 0 {
            clk_wr(o, nx, stm_cnt_at, stm_cnt)?;
        }
        let (stm_hz, dt) = measured?;
        let hz = (stm_hz as u64 * reading.stm_div as u64) as u32;
        let xtal = match reading.hz {
            Some(r) if reading.crystal && r > 0 => Some((fxosc as u64 * hz as u64 / r as u64) as u32),
            _ => None,
        };
        let disagrees = xtal.is_some_and(|x| (x as f64 - fxosc as f64).abs() > 0.03 * fxosc as f64);
        Ok(Clocks {
            registers: words.iter().map(|(n, v)| (n.to_string(), format!("{v:#010x}"))).collect(),
            source: reading.source,
            from_registers_hz: reading.hz,
            fxosc_assumed_hz: fxosc,
            measured_hz: hz,
            stm_div: reading.stm_div,
            seconds: dt,
            fxosc_measured_hz: xtal,
            disagrees,
            etpu_from_registers_hz: reading.etpu.as_ref().and_then(|e| e.0),
            etpu_source: reading.etpu.map(|e| e.1),
        })
    })
}

/// [`core_hz`]'s arithmetic on an MPC560xB: ME_GS's S_SYSCLK picks the source; the FMPLL runs at crystal x NDIV /
/// (IDF + 1) / 2^(ODF + 1)
pub fn sysclk_hz(gs: u32, fmpll_cr: u32, fxosc: u32) -> Option<(u32, String)> {
    match gs & 0xF {
        0x0 => Some((16_000_000, "the 16 MHz FIRC".to_string())),
        0x2 => Some((fxosc, format!("the crystal ({} MHz taken)", fxosc / 1_000_000))),
        0x4 => {
            let (idf, odf, ndiv) = ((fmpll_cr >> 26 & 0xF) + 1, 2u32 << (fmpll_cr >> 24 & 0x3), fmpll_cr >> 16 & 0x7F);
            let hz = (fxosc as u64 * ndiv as u64 / idf as u64 / odf as u64) as u32;
            Some((hz, format!("the FMPLL ({} MHz crystal x {ndiv} / {idf} / {odf})", fxosc / 1_000_000)))
        }
        _ => None, // a divided FIRC or crystal, or off: not worked out here
    }
}

/// An MPC5777C's core clock (RM Rev. 8 ch. 19, §8.2.37, §8.2.52, ch. 21). Fields LSB-numbered:
/// - SIU_SYSDIV: PLL0SEL 28 (0 XOSC, 1 IRC), PLL1SEL 26 (0 XOSC, 1 PLL0 PHI1), SYSCLKSEL 13:12 (IRC, XOSC, PLL1,
///   PLL0), SYSCLKDIV 4:2 (/2, /4, /8, /16, then /1), PCSEN 0. Under the PCS (PCSEN) SIU_PCSIFR's PCSMS (2:1) is
///   the source that drives the clock, in SYSCLKSEL's code.
/// - PLLxCR CLKCFG 9:8, 11 on. PLL0DV: RFDPHI1 30:27, RFDPHI 21:16, PREDIV 14:12 (0 inhibits), MFD 6:0;
///   PLL0 PHI = ref x MFD / (PREDIV x RFDPHI), PHI1 the same with RFDPHI1 (Figures 21-9, 21-10).
/// - PLL1DV: RFDPHI 21:16, MFD 6:0; PLL1FD: FDEN 30, DTHDIS1 17, FRCDIV 11:0; PLL1 PHI = ref x (MFD + FRCDIV/2^12
///   + 1/2^13 while FDEN with dither) / (2 x RFDPHI) (Figures 21-11, 21-12).
/// - The STM runs on plat_clk, half the core clock (§19.8, a fixed 2:1); the bench 2026-12-05 counted 25.0 MHz with
///   the registers giving 50 MHz.
/// - The eTPU runs on PERCLKSEL's source (24), not the system clock, divided by 2 unless ETPUDIV (8) is set: measured
///   by m77-etpu's P260 guard (TB1R against the bench clock, G8701): PERCLKSEL 1 and PLL0 PHI 192 MHz gave 192.0 with
///   ETPUDIV 1 (system 200 and 264) and 96.0 with ETPUDIV 0. PERCLKSEL 0 isn't measured, so not worked out.
pub fn mpc5777c_core_hz(sysdiv: u32, pcsifr: u32, pll0: [u32; 2], pll1: [u32; 3], fxosc: u32) -> Reading {
    const IRC: f64 = 16e6;
    let x = fxosc as f64;
    let xm = fxosc / 1_000_000;
    let on = |cr: u32| cr >> 8 & 3 == 3;
    // PLL0's PHI and PHI1 and whether the crystal feeds it
    let pll0_out = || -> Option<(f64, f64, bool, String)> {
        let dv = pll0[1];
        let (rfd1, rfd, pre, mfd) = (dv >> 27 & 0xF, dv >> 16 & 0x3F, dv >> 12 & 7, dv & 0x7F);
        if !on(pll0[0]) || pre == 0 || rfd == 0 {
            return None;
        }
        let (r, xt, rn) = if sysdiv >> 28 & 1 == 1 { (IRC, false, "the 16 MHz IRC".to_string()) } else { (x, true, format!("the {xm} MHz crystal")) };
        let phi = r * mfd as f64 / (pre * rfd) as f64;
        let phi1 = if rfd1 == 0 { 0.0 } else { r * mfd as f64 / (pre * rfd1) as f64 };
        Some((phi, phi1, xt, format!("{rn} x {mfd} / {pre} / {rfd}")))
    };
    let pll1_out = || -> Option<(f64, bool, String)> {
        let (cr, dv, fd) = (pll1[0], pll1[1], pll1[2]);
        let (rfd, mfd) = (dv >> 16 & 0x3F, dv & 0x7F);
        if !on(cr) || rfd == 0 {
            return None;
        }
        let (r, xt, rn) = if sysdiv >> 26 & 1 == 1 {
            let (_, phi1, xt, _) = pll0_out()?;
            (phi1, xt, format!("PLL0 PHI1 ({:.2} MHz)", phi1 / 1e6))
        } else {
            (x, true, format!("the {xm} MHz crystal"))
        };
        let frac = if fd >> 30 & 1 == 1 { (fd & 0xFFF) as f64 / 4096.0 + if fd >> 17 & 1 == 0 { 1.0 / 8192.0 } else { 0.0 } } else { 0.0 };
        let m = mfd as f64 + frac;
        let ms = if frac == 0.0 { format!("{mfd}") } else { format!("{m:.5}") };
        Some((r * m / (2 * rfd) as f64, xt, format!("{rn} x {ms} / 2 / {rfd}")))
    };
    let pcs = sysdiv & 1 == 1;
    let sel = if pcs { pcsifr >> 1 & 3 } else { sysdiv >> 12 & 3 };
    let div = match sysdiv >> 2 & 7 {
        0 => 2,
        1 => 4,
        2 => 8,
        3 => 16,
        _ => 1,
    };
    let src: Option<(f64, bool, String)> = match sel {
        0 => Some((IRC, false, "the 16 MHz IRC".into())),
        1 => Some((x, true, format!("the crystal ({xm} MHz taken)"))),
        2 => pll1_out().map(|(f, xt, s)| (f, xt, format!("PLL1 ({s})"))),
        _ => pll0_out().map(|(f, _, xt, s)| (f, xt, format!("PLL0 ({s})"))),
    };
    let how = if pcs { " (SIU_PCSIFR: the PCS's switch)" } else { "" };
    let etpu_div = if sysdiv >> 8 & 1 == 1 { 1 } else { 2 };
    let etpu = if sysdiv >> 24 & 1 == 0 {
        (None, "PERCLKSEL 0: only PERCLKSEL 1 has been measured".to_string())
    } else {
        match pll0_out() {
            Some((phi, ..)) => {
                let d = if etpu_div == 1 { "ETPUDIV 1, /1".to_string() } else { "ETPUDIV 0, /2".to_string() };
                (Some((phi / etpu_div as f64).round() as u32), format!("PERCLKSEL 1: PLL0 PHI {:.2} MHz, {d}", phi / 1e6))
            }
            None => (None, "PERCLKSEL 1: PLL0, off or not set up".to_string()),
        }
    };
    match src {
        Some((f, xt, s)) => Reading {
            hz: Some((f / div as f64).round() as u32),
            source: if div == 1 { format!("{s}{how}") } else { format!("{s} / {div}{how}") },
            crystal: xt,
            stm_div: 2,
            etpu: Some(etpu),
        },
        None => Reading { hz: None, source: format!("{} off or not set up (not worked out here){how}", ["", "", "PLL1", "PLL0"][sel as usize]), crystal: false, stm_div: 2, etpu: Some(etpu) },
    }
}

impl<T: Transport, R: crate::e200_fast::Runner<T>> E200Target<T, R> {
    pub fn id(&mut self, jtagc_idcode: u32) -> Result<String, Error> {
        let o = self.o.as_mut().ok_or_else(|| err("no OnCE"))?;
        Ok(format!("e200 {jtagc_idcode:08x} once {:08x}", o.read32(rs::JTAG_ID)?))
    }
    fn run(&mut self, slow: u32, steps: &[u32], plan: crate::tck::Plan, bits: usize, ram: (u32, usize)) -> Result<crate::tck::Sweep, Error> {
        let o = self.o.take().ok_or_else(|| err("the OnCE was lost in an earlier sweep"))?;
        // tck_plan halts a running core for the whole run (SRAM checks, the park before each release), except a
        // z7's, whose check reads over Nexus
        self.halted_running |= !o.halted() && nexus_reference(&o).is_none();
        let (s, o) = tck_plan(o, self.clk_sys, slow, steps, plan, bits, ram)?;
        self.o = Some(o);
        Ok(s)
    }
}

impl<T: Transport, R: crate::e200_fast::Runner<T> + MaybeDory> crate::tck_cache::Prober for E200Target<T, R> {
    fn quick(&mut self, khz: u32) -> Result<crate::tck::Point, Error> {
        let s = self.run(crate::tck_cache::CHECK_SLOW_KHZ, &[khz], crate::tck::Plan::Sweep { repeats: 1 }, 1024, (TCK_RAM.0, 32))?;
        Ok(s.points[0].clone())
    }
    fn fast(&mut self) -> Result<crate::tck::Sweep, Error> {
        // 64 SRAM words a full point, not the sweep's 256: the search runs 5 or 6 of them (2026-11-30)
        self.run(crate::tck::STEPS_KHZ[0], &crate::tck::STEPS_KHZ, crate::tck::Plan::Search, 8192, (TCK_RAM.0, 64))
    }
    fn full(&mut self) -> Result<crate::tck::Sweep, Error> {
        self.run(crate::tck::STEPS_KHZ[0], &crate::tck::STEPS_KHZ, crate::tck::Plan::Sweep { repeats: 3 }, 8192, TCK_RAM)
    }
    fn set_khz(&mut self, khz: u32) -> Result<(), Error> {
        self.o.as_mut().ok_or_else(|| err("no OnCE"))?.j.dap.swj_clock(khz * 1000)
    }
    fn dory(&mut self) -> Option<&mut (dyn crate::link::Link + 'static)> {
        self.o.as_mut()?.j.runner.dory()
    }
    fn halted_core(&self) -> bool {
        self.halted_running
    }
    /// Half the core clock: the SRAM path failed at a TCK 1.17 x the core clock and was clean at 0.94 x
    /// (an 8 MHz core, 9.375 and 7.5 MHz); with the core at 64 MHz it was clean to 12.5 MHz, where the wire's
    /// own limit is (session E, Q2)
    fn cap(&mut self) -> Result<Option<(u32, String)>, Error> {
        let idcode = self.idcode;
        let o = self.o.as_mut().ok_or_else(|| err("no OnCE"))?;
        if idcode & 0x0FFF_FFFF == 0x06A4_401D {
            self.halted_running |= !o.halted();
        }
        Ok(core_hz(o, idcode)?.map(|(hz, src)| (hz / 2000, format!("half the core clock, {:.2} MHz from {src}", hz as f64 / 1e6))))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub check: &'static str,
    /// "ok", "warn", "fail"
    pub status: &'static str,
    pub detail: String,
}

fn check(v: &mut Vec<Check>, check: &'static str, status: &'static str, detail: impl Into<String>) {
    v.push(Check { check, status, detail: detail.into() });
}

/// What `dory e200 doctor` checks, in order, on a JTAG-only e200 chain (the MPC5606BK: no JCOMP, no SWD):
/// 1. the chain: one TAP with a 5-bit IR. A 10-bit IR is the OnCE still holding the TAP, which a Test-
///    Logic-Reset doesn't undo on this part (bench 2026-11-29); a Pause-DR pass hands it back.
/// 2. the JTAGC's Capture-IR: 0b00001 on the 0N13E silicon, 0b10101 in RM rev 2.
/// 3. IDCODE 0x06A4401D read 20 times at each of 1, 4 and 8 MHz.
/// 4. the OnCE: its JTAG ID, the OSR (RESET, CHKSTOP, STOP, HALT, DEBUG), nRESET's level.
/// 5. with the core halted for a moment: the PC's region (the BAM means J17 at FAB), the SWT, RGM's reset
///    flags, the flash controllers (an operation left selected, the locks), PFCR0/1 (ERR006620).
/// 6. the engine path: a block read fast and slow, the same words.
pub fn doctor<T: Transport, R: crate::e200_fast::Runner<T>>(mut j: crate::e200_fast::EngineJtag<T, R>, khz: u32) -> (Vec<Check>, Option<Once<crate::e200_fast::EngineJtag<T, R>>>) {
    let mut v = vec![];
    let part: Option<&'static crate::parts::PartFile>;
    // 1. the chain, as `dory scan` sees it (it starts with a Test-Logic-Reset)
    match crate::jtag::scan_chain(&mut j.dap) {
        Ok(c) => {
            // the part file the first IDCODE names: what the later checks expect comes from it
            part = c.taps.iter().filter_map(|t| t.idcode).find_map(|id| crate::parts::active().by_idcode(id)).map(|l| &l.file);
            let total = c.ir.as_ref().map(|i| i.total);
            let ids: Vec<String> = c.taps.iter().map(|t| t.idcode.map(|i| format!("{i:#010x}")).unwrap_or("BYPASS".into())).collect();
            if c.tdo_stuck_low {
                check(&mut v, "chain", "fail", "TDO reads all zeros: the board is unpowered, or TDO isn't connected");
                return (v, None);
            }
            match total {
                Some(5) => check(&mut v, "chain", "ok", format!("1 TAP, IR 5 bits, {}", ids.join(", "))),
                Some(10) => {
                    // the OnCE holds the TAP: hand it back and look again
                    let _ = j.pause_dr();
                    let again = crate::jtag::scan_chain(&mut j.dap).ok().and_then(|c| c.ir.map(|i| i.total));
                    check(&mut v, "chain", "warn", format!("IR 10 bits ({}): the OnCE held the TAP, left by an earlier session; Test-Logic-Reset doesn't release it on this part, a Pause-DR pass does. After one: IR {again:?} bits", ids.join(", ")));
                }
                t => check(&mut v, "chain", "fail", format!("IR {t:?} bits, TAPs {}: not one e200 JTAGC", ids.join(", "))),
            }
        }
        Err(e) => {
            check(&mut v, "chain", "fail", format!("no chain: {e}"));
            return (v, None);
        }
    }
    match part {
        Some(p) => check(&mut v, "part", "ok", format!("{} ({}), by its IDCODE", p.part.name, p.part.title)),
        None => check(&mut v, "part", "warn", "no part file names this IDCODE: the MPC5606BK's values are expected below"),
    }
    let want_id = part.map_or(vec![0x06A4_401D], |p| p.identify.jtag.clone());
    let want_once = part.and_then(|p| p.debug.as_ref()?.once.as_ref().map(|t| t.idcode)).unwrap_or(0x07C1_C01D);
    let name = part.map_or("MPC5606BK", |p| p.part.title.as_str());
    // the SWT, RGM, C90 flash and PFCR checks read the MPC560xB's registers: a part with the C90 flash in its file only
    let mpc56 = part.is_none_or(|p| crate::flash_mpc56::C90::from_loaded(crate::parts::active().get(&p.part.name).unwrap()).is_ok());
    // 2. Capture-IR
    let _ = j.pause_dr();
    match j.scans(&[e200::Scan::ir(e200::IR_BYPASS as u64, e200::JTAGC_IR_LEN)]) {
        Ok(r) => {
            let cap = e200::value(&r[0]) as u32;
            let (st, what) = match cap {
                e200::JTAGC_IR_CAPTURE => ("ok", "as the 0N13E silicon (RM rev 2 says 0b10101)"),
                e200::JTAGC_IR_CAPTURE_RM => ("ok", "as RM rev 2 says"),
                c if c & 3 == 1 => ("warn", "ends 01 as 1149.1 needs, but neither value seen before"),
                _ => ("fail", "doesn't end 01: not a 1149.1 TAP's IR"),
            };
            check(&mut v, "capture-ir", st, format!("{cap:#07b}: {what}"));
        }
        Err(e) => check(&mut v, "capture-ir", "fail", e.to_string()),
    }
    // 3. IDCODE at three clocks
    let mut detail = vec![];
    let mut worst = "ok";
    for k in [1000u32, 4000, 8000] {
        let _ = j.dap.swj_clock(k * 1000);
        let mut bad = 0;
        let mut last = 0;
        for _ in 0..20 {
            match e200::idcode(&mut j) {
                Ok(id) => {
                    last = id;
                    if !want_id.contains(&id) {
                        bad += 1;
                    }
                }
                Err(_) => bad += 1,
            }
        }
        if bad > 0 {
            worst = if k == 1000 { "fail" } else if worst == "ok" { "warn" } else { worst };
        }
        detail.push(format!("{} MHz {}/20 wrong (last {last:#010x})", k / 1000, bad));
    }
    let _ = j.dap.swj_clock(khz * 1000);
    let ids: Vec<String> = want_id.iter().map(|i| format!("{i:#010X}")).collect();
    check(&mut v, "idcode", worst, format!("{} ({name}) expected: {}", ids.join(" or "), detail.join(", ")));
    // 4. the OnCE
    let mut o = match Once::attach(j, false) {
        Ok(o) => o,
        Err(e) => {
            check(&mut v, "once", "fail", format!("ACCESS_AUX_TAP_ONCE: {e}"));
            return (v, None);
        }
    };
    let id = o.read32(rs::JTAG_ID).unwrap_or(0);
    let s = o.status().unwrap_or(e200::Osr(0));
    let pin = o.j.dap.swj_pins(0, 0, 0).map(|p| p & 0x80 != 0);
    let mut st = if id == want_once { "ok" } else { "warn" };
    let mut notes = vec![];
    if s.0 & e200::osr::RESET != 0 {
        st = "fail";
        notes.push("OSR RESET: the core is held in reset (nRESET low, or the MC33905 holding RSTB)");
    }
    if s.0 & e200::osr::CHKSTOP != 0 {
        st = "fail";
        notes.push("CHKSTOP: the core is checkstopped; a reset clears it");
    }
    if s.0 & e200::osr::STOP != 0 {
        notes.push("STOP: the core is in a low-power mode; it won't halt until it wakes");
    }
    if pin == Ok(false) {
        st = "fail";
        notes.push("nRESET reads low at the probe");
    }
    check(&mut v, "once", st, format!("OnCE JTAG ID {id:#010x} ({want_once:#010X} expected), OSR {s}, nRESET {}{}{}", match pin {
        Ok(true) => "high",
        Ok(false) => "low",
        Err(_) => "unread",
    }, if notes.is_empty() { "" } else { ": " }, notes.join("; ")));
    // 5. a moment halted
    let was_running = !o.halted();
    if s.0 & (e200::osr::RESET | e200::osr::CHKSTOP) == 0 {
        match o.halt() {
            Ok(e) => {
                let pcs = if e.ctl & e200::ctl::PCINV != 0 { "invalid (stopped at a reset)".to_string() } else { format!("{:#010x}, {}", e.pc, region_of(part, e.pc)) };
                check(&mut v, "pc", "ok", format!("{} the core was {}", pcs, if was_running { "running (halted for this, resumed after)" } else { "halted" }));
                if !mpc56 {
                    check(&mut v, "registers", "warn", format!("no SWT, reset, flash or PFCR checks for {name}: the doctor reads the MPC560xB's registers only"));
                }
                if mpc56 {
                match o.read32_mem(e200::SWT_CR) {
                    Ok(cr) if cr & e200::SWT_CR_WEN != 0 => check(&mut v, "swt", "warn", format!("SWT_CR {cr:#010x}: on, frozen while halted; a program left running is reset in ms (`--swt-off`; the BAM turns it off when it runs)")),
                    Ok(cr) => check(&mut v, "swt", "ok", format!("SWT_CR {cr:#010x}: off")),
                    Err(e) => check(&mut v, "swt", "fail", e.to_string()),
                }
                match o.read32_mem(RGM_FES) {
                    Ok(r) => check(&mut v, "resets", if r & 0x4 != 0 { "warn" } else { "ok" }, format!("RGM_FES {:#06x} RGM_DES {:#06x}: {}", r >> 16, r & 0xFFFF, reset_flags(r >> 16, r & 0xFFFF).join(", "))),
                    Err(e) => check(&mut v, "resets", "fail", e.to_string()),
                }
                let c90 = crate::flash_mpc56::C90::for_idcode(want_id[0]);
                if let Err(e) = &c90 {
                    check(&mut v, "flash", "fail", e.clone());
                }
                for m in c90.iter().flat_map(|c| c.modules.clone()) {
                    use crate::flash_mpc56 as fm;
                    match fm::read_regs(&mut o, &m) {
                        Ok(r) => {
                            let busy = r.mcr & (fm::MCR_PGM | fm::MCR_ERS | fm::MCR_EHV) != 0;
                            let unlocked: Vec<u32> = m.sectors.iter().filter(|s| !m.locked(&r, s)).map(|s| s.n).collect();
                            check(&mut v, "flash", if busy || r.mcr & fm::MCR_DONE == 0 { "warn" } else { "ok" }, format!("{} MCR {:#010x}{}; LML {:#010x} SLL {:#010x}; unlocked sectors {unlocked:?}; TSLK {}", m.name, r.mcr, if busy { " (an operation left selected: `dory flash` clears it)" } else { "" }, r.lml, r.sll, if (r.lml | r.sll) & fm::LML_TSLK != 0 { "set" } else { "CLEAR (shadow/test writable)" }));
                        }
                        Err(e) => check(&mut v, "flash", "fail", e.to_string()),
                    }
                }
                match o.read_words_slow(0xC3F8_801C, 2) {
                    Ok(p) => {
                        let ok = p.iter().all(|x| x >> 27 & 0x1F == x >> 17 & 0x1F);
                        check(&mut v, "pfcr", if ok { "ok" } else { "warn" }, format!("PFCR0 {:#010x} PFCR1 {:#010x}: APC {} RWSC (ERR006620: unequal turns flash ECC reporting off)", p[0], p[1], if ok { "=" } else { "!=" }));
                    }
                    Err(e) => check(&mut v, "pfcr", "fail", e.to_string()),
                }
                }
                // 6. the engine path against the plain one
                let t = Instant::now();
                let slow = o.read_words_slow(0, 64);
                let ts = t.elapsed().as_secs_f64();
                let t = Instant::now();
                let fast = o.read_words(0, 1024);
                let tf = t.elapsed().as_secs_f64();
                match (slow, fast) {
                    (Ok(s), Ok(f)) if f[..64] == s[..] => check(&mut v, "fast-path", if o.redone > 0 { "warn" } else { "ok" }, format!("engine reads match: {:.0} B/s against {:.0} B/s one word at a time{}", 4096.0 / tf, 256.0 / ts, if o.redone > 0 { format!(", {} words redone", o.redone) } else { String::new() })),
                    (Ok(_), Ok(_)) => check(&mut v, "fast-path", "fail", "the engine path and the plain path read different words from CFlash at 0"),
                    (Err(e), _) | (_, Err(e)) => check(&mut v, "fast-path", "fail", e.to_string()),
                }
                if was_running {
                    if let Err(e) = o.resume() {
                        check(&mut v, "resume", "fail", e.to_string());
                    }
                }
            }
            Err(e) => check(&mut v, "pc", "fail", format!("no halt: {e}")),
        }
    }
    (v, Some(o))
}

/// The DAP behind a session, for callers that need the plain probe
pub fn dap_of<T: Transport, R: crate::e200_fast::Runner<T>>(o: &mut Once<crate::e200_fast::EngineJtag<T, R>>) -> &mut Dap<T> {
    &mut o.j.dap
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::e200_fast::{EngineJtag, ModelRunner};
    use crate::fake_e200::FakeE200;

    fn engine() -> EngineJtag<FakeE200, ModelRunner> {
        let mut f = FakeE200::new();
        f.max_request = 1040;
        let mut dap = Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        EngineJtag { dap, runner: ModelRunner, off: false }
    }

    #[test]
    fn breakpoint_stops_the_program_and_survives_sessions() {
        let mut f = FakeE200::new();
        // e_ori r3,r3,0 x3 then the spin, in SRAM
        f.poke_be(0x4000_0000, &[0x18, 0x63, 0xD0, 0x00, 0x18, 0x63, 0xD0, 0x00, 0x18, 0x63, 0xD0, 0x00, 0x78, 0, 0, 0]);
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        assert_eq!(set_break(&mut o, 0x4000_0008).unwrap(), 2, "IAC2 first: stubs borrow IAC1");
        assert_eq!(set_break(&mut o, 0x4000_0008).unwrap(), 2, "the same address is the same slot");
        assert!(set_break(&mut o, 0x4000_0009).is_err());
        // the next command's session keeps it
        o.park().unwrap();
        let j = o.release().unwrap();
        let mut o = Once::attach(j, false).unwrap();
        o.halt().unwrap();
        assert_eq!(points(&mut o).unwrap().breaks, vec![(2, "0x40000008".to_string())]);
        o.set_pc(0x4000_0000).unwrap();
        o.resume().unwrap();
        let s = wait(&mut o, Duration::from_millis(100)).unwrap().unwrap();
        assert_eq!(s.pc, 0x4000_0008);
        assert!(s.why.contains(&"IAC2"), "{:?}", s.why);
        // a stub run borrows IAC1 and leaves IAC2 alone
        o.run_until(0x4000_0000, 0x4000_0004, Duration::from_millis(100)).unwrap();
        assert_eq!(points(&mut o).unwrap().breaks.len(), 1);
        assert_eq!(clear(&mut o, None).unwrap(), 1);
        assert!(points(&mut o).unwrap().breaks.is_empty());
        // all four, then a fifth is refused
        for a in 0..4 {
            set_break(&mut o, 0x100 + 2 * a).unwrap();
        }
        assert!(format!("{:?}", set_break(&mut o, 0x200)).contains("in use"));
        assert_eq!(clear(&mut o, Some(0x102)).unwrap(), 1);
        assert_eq!(points(&mut o).unwrap().breaks.len(), 3);
    }

    /// The e200z759n3 (MPC5777C, bench 2026-12-04): a breakpoint set while the core runs still takes (halted for the
    /// write), EDM is set through EDBCR0 and again at each attach, and resuming on the breakpoint steps past it.
    /// Control: the same core driven the z0h way (EDM through DBCR0, no re-arm) never stops.
    #[test]
    fn z7_breakpoint_set_while_running_stops_the_program() {
        fn run(z0h_way: bool) -> Option<Stop> {
            let mut f = FakeE200::new_z7();
            // e_ori r3,r3,0 x3 then e_b back to the start: the breakpoint is passed on every lap
            f.poke_be(0x4000_0000, &[0x18, 0x63, 0xD0, 0x00, 0x18, 0x63, 0xD0, 0x00, 0x18, 0x63, 0xD0, 0x00, 0x79, 0xFF, 0xFF, 0xF4]);
            f.run_pc = 0x4000_0000;
            f.run_limit = 40;
            if z0h_way {
                f.jtag_id = Some(crate::fake_e200::CORE_JTAG_ID);
            }
            let mut d = Dap::new(f);
            d.connect(crate::dap::Port::Jtag).unwrap();
            let mut o = Once::attach(d, true).unwrap();
            // running: the write needs a halt on this core, which set_break does
            assert!(!o.halted());
            // the z0h way never sets EDBCR0[EDM], and with it clear the z7 drops the IAC write
            if z0h_way && set_break(&mut o, 0x4000_0008).is_err() {
                return None;
            }
            if !z0h_way {
                set_break(&mut o, 0x4000_0008).unwrap();
            }
            assert!(!o.halted(), "set_break leaves a running core running");
            // the command ends: the JTAGC takes the TAP back, which clears EDBCR0
            o.park().unwrap();
            let j = o.release().unwrap();
            let mut o = Once::attach(j, false).unwrap();
            // the fake runs a lap per Go+Exit: halt and resume once so it runs past the breakpoint's address
            o.halt().unwrap();
            o.set_pc(0x4000_0000).unwrap();
            o.resume().unwrap();
            let s = wait(&mut o, Duration::from_millis(50)).unwrap();
            if let Some(s) = &s {
                // and going on from the breakpoint steps past it, to stop there again on the next lap
                o.resume().unwrap();
                let again = wait(&mut o, Duration::from_millis(50)).unwrap().expect("the next lap stops again");
                assert_eq!(again.pc, s.pc);
            }
            s
        }
        let s = run(false).expect("the z7 way stops at the breakpoint");
        assert_eq!(s.pc, 0x4000_0008);
        assert!(s.why.contains(&"IAC2"), "{:?}", s.why);
        assert!(run(true).is_none(), "driven the z0h way, the z7 never stops");
    }

    #[test]
    fn watchpoint_on_a_store() {
        let mut f = FakeE200::new();
        // the count loop: e_lis r4,0x4001; e_li r3,0; loop: e_addi r3,r3,1; e_stw r3,0x200(r4); e_b loop
        // (e_lis isn't in the fake: r4 set by hand)
        f.poke_be(0x4000_0000, &[0x70, 0x60, 0x00, 0x00, 0x18, 0x63, 0x80, 0x01, 0x54, 0x64, 0x02, 0x00, 0x79, 0xFF, 0xFF, 0xF8]);
        f.poke_be(0x4001_0200, &[0, 0, 0, 0]);
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.write_gpr(4, 0x4001_0000).unwrap();
        assert_eq!(set_watch(&mut o, 0x4001_0200, Access::Write).unwrap(), 1);
        o.set_pc(0x4000_0000).unwrap();
        o.resume().unwrap();
        let s = wait(&mut o, Duration::from_millis(100)).unwrap().unwrap();
        assert!(s.why.contains(&"DAC1W"), "{:?}", s.why);
        assert_eq!(o.read32_mem(0x4001_0200).unwrap(), 1);
        // reads don't hit a write watchpoint
        assert_eq!(points(&mut o).unwrap().watches, vec![(1, "0x40010200".to_string(), Access::Write)]);
        set_watch(&mut o, 0x4001_0300, Access::Read).unwrap();
        assert!(set_watch(&mut o, 0x4001_0400, Access::Any).is_err());
        assert_eq!(clear(&mut o, None).unwrap(), 2);
    }

    /// G9858: the DAC compares the access's own address, as the part does: a DAC at X+1 doesn't see a word store at
    /// X, one at X does
    #[test]
    fn a_watchpoint_inside_a_stored_word_misses() {
        let mut f = FakeE200::new();
        f.poke_be(0x4000_0000, &[0x70, 0x60, 0x00, 0x00, 0x18, 0x63, 0x80, 0x01, 0x54, 0x64, 0x02, 0x00, 0x79, 0xFF, 0xFF, 0xF8]);
        f.poke_be(0x4001_0200, &[0, 0, 0, 0]);
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.write_gpr(4, 0x4001_0000).unwrap();
        set_watch(&mut o, 0x4001_0201, Access::Write).unwrap();
        o.set_pc(0x4000_0000).unwrap();
        o.resume().unwrap();
        assert!(wait(&mut o, Duration::from_millis(50)).unwrap().is_none(), "a word store at X isn't a hit at X+1");
        o.halt().unwrap();
        clear(&mut o, None).unwrap();
        set_watch(&mut o, 0x4001_0200, Access::Write).unwrap();
        o.resume().unwrap();
        let s = wait(&mut o, Duration::from_millis(100)).unwrap().unwrap();
        assert!(s.why.contains(&"DAC1W"), "{:?}", s.why);
    }

    /// G9857: DBSR has one bit for IAC4-8, so `wait` names an IAC5-8 hit by the IAC at the pc
    #[test]
    fn wait_names_an_iac5_hit() {
        let mut f = FakeE200::new_z7();
        f.poke_be(0x4000_0000, &[0x18, 0x63, 0xD0, 0x00, 0x18, 0x63, 0xD0, 0x00, 0x18, 0x63, 0xD0, 0x00, 0x79, 0xFF, 0xFF, 0xF4]);
        f.run_pc = 0x4000_0000;
        f.run_limit = 40;
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.write32(rs::IAC5, 0x4000_0008).unwrap();
        let en = enables(&mut o).unwrap();
        o.set_dbcr0(en | dbcr0::IAC5).unwrap();
        o.set_pc(0x4000_0000).unwrap();
        o.resume().unwrap();
        let s = wait(&mut o, Duration::from_millis(100)).unwrap().expect("IAC5 stops it");
        assert_eq!(s.pc, 0x4000_0008);
        assert_eq!(s.why, vec!["IAC5 (DBSR's IAC4-8 bit; IAC5 is at the pc)"]);
    }

    #[test]
    fn capture_follows_the_stores() {
        let mut f = FakeE200::new();
        f.poke_be(0x4000_0000, &[0x70, 0x60, 0x00, 0x00, 0x18, 0x63, 0x80, 0x01, 0x54, 0x64, 0x02, 0x00, 0x79, 0xFF, 0xFF, 0xF8]);
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.write_gpr(4, 0x4001_0000).unwrap();
        o.set_pc(0x4000_0000).unwrap();
        let mut seen = vec![];
        let h = capture(&mut o, Watch::Word(0x4001_0200), false, 3, Duration::from_millis(100), false, &mut |x| seen.push(x.value)).unwrap();
        assert_eq!(h.iter().map(|x| x.value).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(seen, vec![1, 2, 3], "each hit seen as it came");
        assert!(h.iter().all(|x| x.pc == 0x4000_000C));
        assert!(points(&mut o).unwrap().watches.is_empty(), "cleared after");
        assert!(o.halted(), "left as it was found");
    }

    /// A range: DAC1-2 with DBCR2 DAC12M 0b10; a store inside stops the core with its registers, one outside
    /// doesn't, and DBCR2 is put back
    #[test]
    fn capture_a_range() {
        let mut f = FakeE200::new();
        f.poke_be(0x4000_0000, &[0x70, 0x60, 0x00, 0x00, 0x18, 0x63, 0x80, 0x01, 0x54, 0x64, 0x02, 0x00, 0x79, 0xFF, 0xFF, 0xF8]);
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.write_gpr(4, 0x4001_0000).unwrap();
        o.set_pc(0x4000_0000).unwrap();
        let h = capture(&mut o, Watch::Range(0x4001_0100, 0x4001_0300), false, 2, Duration::from_millis(100), false, &mut |_| {}).unwrap();
        assert_eq!(h.len(), 2);
        assert!(h.iter().all(|x| x.pc == 0x4000_000C));
        let g = h[1].gprs.as_ref().unwrap();
        assert_eq!(g[3], "0x00000002");
        assert_eq!(g[4], "0x40010000");
        assert_eq!(h[0].code.as_deref(), Some("1863800154640200"), "the e_addi and e_stw before the pc");
        assert_eq!(o.read32(rs::DBCR2).unwrap(), 0, "DBCR2 put back");
        assert!(points(&mut o).unwrap().watches.is_empty(), "cleared after");
        // a range that misses the store: quiet ends with nothing, not an error
        let h = capture(&mut o, Watch::Range(0x4001_0204, 0x4001_0300), false, 2, Duration::from_millis(50), true, &mut |_| {}).unwrap();
        assert!(h.is_empty());
        // the same store loop watched for loads: none
        let h = capture(&mut o, Watch::Range(0x4001_0100, 0x4001_0300), true, 2, Duration::from_millis(50), true, &mut |_| {}).unwrap();
        assert!(h.is_empty(), "a store isn't a load");
    }

    /// `--read`: a load loop (e_lwz r5,0x100(r4); e_b back) halts after each load in the range, r5 the word loaded
    #[test]
    fn capture_the_loads_in_a_range() {
        let mut f = FakeE200::new();
        f.poke_be(0x4000_0000, &[0x50, 0xA4, 0x01, 0x00, 0x79, 0xFF, 0xFF, 0xFC]);
        f.poke_be(0x4001_0100, &[0xCA, 0xFE, 0xF0, 0x0D]);
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.write_gpr(4, 0x4001_0000).unwrap();
        o.set_pc(0x4000_0000).unwrap();
        let h = capture(&mut o, Watch::Range(0x4001_0100, 0x4001_0104), true, 3, Duration::from_millis(100), false, &mut |_| {}).unwrap();
        assert_eq!(h.len(), 3);
        assert!(h.iter().all(|x| x.pc == 0x4000_0004), "{:?}", h.iter().map(|x| x.pc).collect::<Vec<_>>());
        assert_eq!(h[2].gprs.as_ref().unwrap()[5], "0xcafef00d");
        assert_eq!(o.read32(rs::DBCR2).unwrap(), 0, "DBCR2 put back");
        assert!(points(&mut o).unwrap().watches.is_empty(), "cleared after");
        // a store-only watch on the load loop: nothing
        let h = capture(&mut o, Watch::Range(0x4001_0100, 0x4001_0104), false, 1, Duration::from_millis(50), true, &mut |_| {}).unwrap();
        assert!(h.is_empty());
    }

    #[test]
    fn tck_sweep_on_the_fake_e200_restores_sram_and_the_run_state() {
        use crate::e200_fast::{EngineJtag, ModelRunner};
        let mut f = FakeE200::new();
        f.max_request = 1040;
        let mut init = vec![0u8; 256];
        init[..4].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
        f.poke_be(0x4000_0000, &init);
        let mut dap = Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        let o = Once::attach(EngineJtag { dap, runner: ModelRunner, off: false }, true).unwrap();
        assert!(!o.halted());
        let steps = [250, 1000, 4000];
        let (s, mut o) = tck_sweep(o, 150_000_000, &steps, 2, 512, (0x4000_0000, 64)).unwrap();
        assert_eq!(s.highest_clean_khz, Some(4000), "{}", s.summary());
        assert_eq!(s.chosen_khz, Some(1000));
        let p = &s.points[2];
        for c in ["bypass", "idcode", "sram-read", "sram"] {
            assert!(p.outcomes.iter().any(|x| x.check == c && x.ok), "{c} missing: {p:?}");
        }
        assert!(p.outcomes.iter().any(|x| x.check == "bypass" && x.detail.contains("1 TAP")), "{p:?}");
        assert!(!o.halted(), "resumed, as it was found");
        o.halt().unwrap();
        assert_eq!(o.read_words(0x4000_0000, 1).unwrap(), vec![0x1234_5678], "SRAM put back");
        // a halted core keeps its PC and registers through the sweep (each step parks before the release)
        o.set_pc(0x4000_0200).unwrap();
        o.write_gpr(3, 0x1111_2222).unwrap();
        o.park().unwrap();
        // the entry image as the next command would read it (its PC field is the one before the next fetch)
        let o = Once::attach(o.release().unwrap(), false).unwrap();
        let pc0 = o.entry.unwrap().pc;
        let (_, mut o) = tck_sweep(o, 150_000_000, &steps, 2, 512, (0x4000_0000, 64)).unwrap();
        assert!(o.halted());
        assert_eq!(o.entry.unwrap().pc, pc0, "the PC moved during the sweep");
        assert_eq!(o.read_gpr(3).unwrap(), 0x1111_2222, "r3 clobbered");
    }

    #[test]
    fn auto_tck_on_the_fake_e200_scans_once_then_reuses() {
        use crate::e200_fast::{EngineJtag, ModelRunner};
        use crate::tck_cache::{choose, Kind, MemStore, Where};
        let mut f = FakeE200::new();
        f.max_request = 1040;
        f.poke_be(0x4000_0000, &[0u8; 1024]);
        let mut dap = Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        let o = Once::attach(EngineJtag { dap, runner: ModelRunner, off: false }, true).unwrap();
        let mut t = E200Target { o: Some(o), clk_sys: 150_000_000, idcode: 0, halted_running: false };
        let id = t.id(0x06A4_401D).unwrap();
        assert!(id.starts_with("e200 06a4401d once "), "{id}");
        let mut st = Where::Mem(MemStore::default());
        let c = choose(&mut t, &mut st, Kind::E200, &id, false, false).unwrap();
        assert_eq!(c.source, "scanned");
        let c = choose(&mut t, &mut st, Kind::E200, &id, false, false).unwrap();
        assert_eq!(c.source, "cached", "{c:?}");
        assert!(c.check.as_deref().unwrap().contains("sram"), "{c:?}");
        assert_eq!(t.o.as_ref().unwrap().j.dap.hz, c.khz * 1000, "left at the clock chosen");
    }

    /// G7413: the MPC5777C's LowMid and Large are given by their sectors (no size): the largest is still Large
    #[test]
    fn the_z7s_clocks_measured_over_nexus_while_it_runs() {
        let mut d = Dap::new(crate::fake_e200::FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, false).unwrap();
        assert!(!o.halted());
        assert_eq!(core_hz(&mut o, 0x1837_701D).unwrap().map(|x| x.0), Some(50_000_000));
        let c = measure_clocks(&mut o, 0x1837_701D, 0.2).unwrap();
        assert_eq!((c.from_registers_hz, c.stm_div, c.disagrees), (Some(50_000_000), 2, false), "{c:?}");
        assert!((c.measured_hz as f64 / 50e6 - 1.0).abs() < 0.1, "{c:?}");
        assert!(c.fxosc_measured_hz.is_some_and(|x| (x as f64 / 40e6 - 1.0).abs() < 0.1), "{c:?}");
        assert_eq!(c.registers[0], ("SIU_SYSDIV".to_string(), "0x04003110".to_string()));
        assert!(!o.halted());
        let f = &o.j.transport;
        assert_eq!((f.halts, f.stm_cr), (0, 0), "the core ran on, and the STM is off again");
    }

    #[test]
    fn the_z7_clock_check_reads_the_large_blocks() {
        let mut d = Dap::new(crate::fake_e200::FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let o = Once::attach(d, true).unwrap();
        assert_eq!(nexus_reference(&o), Some(0x0080_0000));
    }

    #[test]
    fn auto_tck_on_a_running_z7_reads_over_nexus_and_never_halts() {
        use crate::e200_fast::{EngineJtag, ModelRunner};
        use crate::tck_cache::{choose, Kind, MemStore, Where};
        let mut f = FakeE200::new_z7();
        f.jtag_id = Some(0x07C4_601D); // the MPC5777C's Core0 OnCE: the part file names its flash
        f.max_request = 1040;
        f.poke_be(0x0080_0000, &[0x01, 0x5A, 0, 0, 0x00, 0x80, 0x04, 0x00]);
        let mut dap = Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        let o = Once::attach(EngineJtag { dap, runner: ModelRunner, off: false }, false).unwrap();
        assert!(!o.halted());
        let mut t = E200Target { o: Some(o), clk_sys: 150_000_000, idcode: 0, halted_running: false };
        let id = t.id(0x1837_701D).unwrap();
        let mut st = Where::Mem(MemStore::default());
        let c = choose(&mut t, &mut st, Kind::E200, &id, false, false).unwrap();
        assert!(!c.halted_core, "{c:?}");
        let fk = &t.o.as_ref().unwrap().j.dap.transport;
        assert_eq!(fk.halts, 0, "the core was never asked to halt");
        assert!(fk.nexus_accesses > 0, "the memory check went over Nexus");
        assert!(!t.o.as_ref().unwrap().halted());
        // control: the same with a z0h's OnCE halts it for the SRAM checks
        let mut f = FakeE200::new();
        f.max_request = 1040;
        f.poke_be(0x4000_0000, &[0u8; 1024]);
        let mut dap = Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        let o = Once::attach(EngineJtag { dap, runner: ModelRunner, off: false }, false).unwrap();
        let mut t = E200Target { o: Some(o), clk_sys: 150_000_000, idcode: 0, halted_running: false };
        let id = t.id(0x06A4_401D).unwrap();
        let mut st = Where::Mem(MemStore::default());
        let c = choose(&mut t, &mut st, Kind::E200, &id, false, false).unwrap();
        assert!(c.halted_core);
        assert!(t.o.as_ref().unwrap().j.dap.transport.halts > 0);
    }

    #[test]
    fn auto_tck_says_when_it_halted_a_running_core() {
        use crate::e200_fast::{EngineJtag, ModelRunner};
        use crate::tck_cache::{choose, Kind, MemStore, Where};
        let mut f = FakeE200::new();
        f.max_request = 1040;
        f.poke_be(0x4000_0000, &[0u8; 1024]);
        let mut dap = Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        let o = Once::attach(EngineJtag { dap, runner: ModelRunner, off: false }, false).unwrap();
        assert!(!o.halted(), "the fake's core runs");
        let mut t = E200Target { o: Some(o), clk_sys: 150_000_000, idcode: 0, halted_running: false };
        let id = t.id(0x06A4_401D).unwrap();
        let mut st = Where::Mem(MemStore::default());
        let c = choose(&mut t, &mut st, Kind::E200, &id, false, false).unwrap();
        assert!(c.halted_core, "the search halted it for the SRAM checks");
        assert!(!t.o.as_ref().unwrap().halted(), "and resumed it");
        let json = serde_json::to_value(&c).unwrap();
        assert_eq!(json["halted_core"], true);
        // a core halted before: the checks leave it halted, and no NOTE
        let mut o = t.o.take().unwrap();
        o.halt().unwrap();
        let mut t = E200Target { o: Some(o), clk_sys: 150_000_000, idcode: 0, halted_running: false };
        let c = choose(&mut t, &mut st, Kind::E200, &id, false, false).unwrap();
        assert_eq!(c.source, "cached");
        assert!(!c.halted_core, "{c:?}");
        assert!(t.o.as_ref().unwrap().halted());
    }

    #[test]
    fn reset_flags_decode() {
        assert_eq!(reset_flags(0x8000, 0x0004), vec!["F_EXR (external reset)", "F_SWT (watchdog)"]);
        assert_eq!(region(0xFFFF_C000).split(' ').next(), Some("BAM"));
    }

    #[test]
    fn doctor_on_the_fake() {
        let (v, o) = doctor(engine(), 1000);
        let get = |n: &str| v.iter().find(|c| c.check == n).unwrap_or_else(|| panic!("no {n} in {v:?}")).clone();
        assert_eq!(get("chain").status, "ok", "{v:?}");
        assert!(get("capture-ir").detail.starts_with("0b00001"), "{v:?}");
        assert_eq!(get("idcode").status, "ok");
        assert_eq!(get("swt").status, "warn");
        assert_eq!(get("fast-path").status, "ok", "{v:?}");
        assert!(v.iter().filter(|c| c.check == "flash").all(|c| c.detail.contains("TSLK set")));
        assert!(o.unwrap().j.dap.transport.running(), "resumed");
        // a TAP left with the OnCE: doctor says so and hands it back
        let mut j = engine();
        j.tlr().unwrap();
        j.scans(&[e200::Scan::ir(e200::IR_ACCESS_AUX_TAP_ONCE as u64, 5)]).unwrap();
        let (v, _) = doctor(j, 1000);
        assert!(v[0].status == "warn" && v[0].detail.contains("Pause-DR") && v[0].detail.contains("Some(5)"), "{v:?}");
    }

    #[test]
    fn faults_and_profile() {
        let mut j = engine();
        j.dap.transport.sprs.insert(spr::SRR0, 0x1234);
        let mut o = Once::attach(j, true).unwrap();
        let (h, n) = profile(&mut o, 5, Duration::from_millis(0)).unwrap();
        assert_eq!((h, n), (vec![(0x3000, 5)], 5));
        o.halt().unwrap();
        let f = faults(&mut o).unwrap();
        assert_eq!(f.srr0, 0x1234);
        let mut seen = 0;
        let s = sample(&mut o, &[e200::PFLASH_PFCR0], Duration::from_millis(0), 3, &mut |_, _| seen += 1).unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!(seen, 3, "each round seen as it came");
        assert_eq!(s[2].1, vec![0x18C7_80ED]);
    }

    #[test]
    fn the_mpc5606bks_clock_from_its_registers() {
        // the bench, 2026-11-30: the BAM on the crystal, then the FMPLL at 0x02400100 (the STM: 7.99, 64.11 MHz)
        assert_eq!(sysclk_hz(0x301F_0032, 0x0240_0001, 8_000_000).unwrap().0, 8_000_000);
        assert_eq!(sysclk_hz(0x301F_0074, 0x0240_0119, 8_000_000).unwrap().0, 64_000_000);
        assert_eq!(sysclk_hz(0x301F_0010, 0, 8_000_000).unwrap().0, 16_000_000);
        assert_eq!(sysclk_hz(0x301F_0011, 0, 8_000_000), None, "a divided FIRC isn't worked out");
    }

    #[test]
    fn the_mpc5777cs_clock_from_its_registers() {
        // the DEVB's image, bench 2026-12-05: the system clock on PLL0 (40 MHz x 10 / 2 / 4), PLL1 from PLL0's PHI1
        // with the dithered fraction on; the STM counted 25.0 MHz
        let (sd, pll0, pll1) = (0x0400_3110, [0x0000_0300, 0x2004_200A], [0x0000_0300, 0x0005_000A, 0x4000_0000]);
        let r = mpc5777c_core_hz(sd, 0x7, pll0, pll1, 40_000_000);
        assert_eq!((r.hz, r.crystal, r.stm_div), (Some(50_000_000), true, 2), "{}", r.source);
        // the same with SYSCLKSEL on PLL1: 50 MHz x (10 + 1/8192) / 10
        let r = mpc5777c_core_hz(sd & !0x1000, 0, pll0, pll1, 40_000_000);
        assert_eq!(r.hz, Some(50_000_610), "{}", r.source);
        // reset: the IRC, SYSCLKDIV 100 (/1); then the crystal / 4 (SYSCLKDIV 001)
        assert_eq!(mpc5777c_core_hz(0x10, 0, [0; 2], [0; 3], 40_000_000).hz, Some(16_000_000));
        assert_eq!(mpc5777c_core_hz(0x1004, 0, [0; 2], [0; 3], 40_000_000).hz, Some(10_000_000));
        // PCSEN: PCSMS, not SYSCLKSEL, names the source (here still the IRC)
        assert_eq!(mpc5777c_core_hz(0x3011, 0x1, pll0, pll1, 40_000_000).hz, Some(16_000_000));
        // PLL0 off
        assert_eq!(mpc5777c_core_hz(sd, 0, [0, 0x2004_200A], pll1, 40_000_000).hz, None);
    }

    /// m77-etpu's P260 (G8701), the measured clocks at each of its three images, against the words the images write
    /// (clk200.inc, clk264.inc, clk264e0.inc): PLL0DV 0x6003_5048 (PHI 192, PHI1 48 from the 40 MHz crystal), PLL1
    /// from PHI1, the PCS switched to PLL1 (PCSIFR PCSI with PCSMS 2). Measured, system / eTPU: 200.0 / 192.0,
    /// 264.0 / 191.9, 263.6 / 96.0 MHz
    #[test]
    fn the_mpc5777cs_clocks_at_p260s_three_images() {
        let pll0 = [0x0000_0300, 0x6003_5048];
        let pcsifr = 0x5;
        for (name, sd, pll1dv, sys, etpu) in [
            ("clk200", 0x0500_2111, 0x0003_0019, 200_000_000, 192_000_000),
            ("clk264", 0x0500_2111, 0x0002_0016, 264_000_000, 192_000_000),
            ("clk264e0", 0x0500_2011, 0x0002_0016, 264_000_000, 96_000_000),
        ] {
            let r = mpc5777c_core_hz(sd, pcsifr, pll0, [0x0000_0300, pll1dv, 0], 40_000_000);
            assert_eq!(r.hz, Some(sys), "{name}: {}", r.source);
            let (e, how) = r.etpu.clone().unwrap();
            assert_eq!(e, Some(etpu), "{name}: {how}");
        }
        // the control: the system clock isn't the eTPU's (clk200's system 200 against its eTPU 192)
        let r = mpc5777c_core_hz(0x0500_2111, pcsifr, pll0, [0x0000_0300, 0x0003_0019, 0], 40_000_000);
        assert_ne!(r.hz, r.etpu.unwrap().0);
        // PERCLKSEL 0: not worked out
        assert_eq!(mpc5777c_core_hz(0x0400_2111, pcsifr, pll0, [0x0000_0300, 0x0003_0019, 0], 40_000_000).etpu.unwrap().0, None);
    }

    #[test]
    fn a_breakpoint_right_after_a_reset_halt_takes_on_the_z7() {
        // the DEVB 2026-12-05 (R0): `reset --halt` then `break` got IAC2 reading back 0, EDM clear after the reset
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.reset_halt(std::time::Duration::from_millis(1)).unwrap();
        // a new command: on the board the JTAGC taking the TAP back between commands cleared EDM (the fake keeps it)
        o.write32(rs::EDBCR0, 0).unwrap();
        let k = set_break(&mut o, 0x0081_AB2E).unwrap();
        assert_eq!(points(&mut o).unwrap().breaks, vec![(k, "0x0081ab2e".to_string())]);
    }
}
