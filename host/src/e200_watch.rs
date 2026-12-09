//! What an e200z759n3 (the MPC5777C's cores) shows over JTAG alone while it runs, with no trace port: the
//! OnCE's PC FIFO, the debug counter (DBCNT), and a Nexus data-trace range used as a watchpoint whose hit
//! is latched in DC1. None of these stops the core to be read.
//!
//! - PC FIFO (e200z759n3 CRM Rev. 2 §12.4.10): the last eight change-of-flow targets the core took. Table
//!   12-26: read with the core running, no EDM needed. Loading OCMD with RS 0x2D copies the FIFO's pointer to
//!   a temporary one and freezes the FIFO; each 32-bit read gives the next entry, oldest first; another OCMD
//!   lets it run again. Not the PC: where the core last branched to.
//! - Debug counter (§12.3.2, DBCR3 §12.3.3.4): two 16-bit counters, concatenated to 32 bits with DBCR3
//!   CONFIG, that count down on IAC/DAC hits, completed instructions or interrupts, with EDM set and the
//!   events themselves left off in DBCR0 (so nothing halts). Frozen while the core is in debug mode, read
//!   with it running (Table 12-26 note 2: read twice for a consistent value). DBCR3, DBCNT, DAC and IAC take
//!   writes only while halted on the z7 (bench 2026-12-04), so setting up and taking down halts it twice.
//! - DTC watchpoint (§13.4.10-13.4.12, §12.5 Table 12-28): data-trace range 1 asserts watchpoint #27 on an
//!   access that meets it, whether or not trace is on, and DTC-based watchpoints aren't qualified by EDM.
//!   Nexus registers take writes with the core running. With WT's data-trace-start field at 0xF and
//!   DTSTC bit 27, that watchpoint sets DC1's data trace enable (§13.4.7), which the debugger reads back: a
//!   one-shot latch of "an access in the range happened", with no trace pins and no halt.
//!
//! All three last only as long as JCOMP is held: the NPC resets every Nexus block when it drops (RM Rev. 8
//! §59.5.7), and the JTAGC taking the TAP back clears EDBCR0's EDM (bench 2026-12-04). So each is one dory
//! command from setup to readout.

use crate::dap::Error;
use crate::e200::{rs, value, Jtag, Once, Scan, OCMD_LEN, OCMD_READ};
use crate::e200_nexus::reg as nreg;
use crate::clock::Instant;
use std::time::Duration;

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

/// DBCR3 fields (CRM Table 12-9; bit 0 is the MSB)
pub mod dbcr3 {
    pub const DEVT1C1: u32 = 1 << 31;
    pub const ICMPC1: u32 = 1 << 29;
    pub const IAC1C1: u32 = 1 << 28;
    pub const IAC2C1: u32 = 1 << 27;
    pub const DAC1RC1: u32 = 1 << 24;
    pub const DAC1WC1: u32 = 1 << 23;
    pub const IRPTC1: u32 = 1 << 20;
    pub const RETC1: u32 = 1 << 19;
    /// Counter 1 and 2 as one 32-bit counter, Counter 1's enables
    pub const CONFIG: u32 = 1;
}

/// Nexus 3 registers past the read/write access ones (CRM Figures 13-4, 13-9, 13-17 to 13-22 and 13-12; the
/// register map table, 13-8, is garbled in Rev. 2, the figures carry the numbers)
pub mod nx {
    pub const WT: u8 = 0xB;
    pub const DTC: u8 = 0xD;
    pub const DTSA1: u8 = 0xE;
    pub const DTEA1: u8 = 0x12;
    pub const DTSTC: u8 = 0x37;
    /// DC1 TM: data trace enabled
    pub const DC1_TM_DATA: u32 = 0x2;
    /// WT DTS = 0xF: use DTSTC
    pub const WT_DTS_EXT: u32 = 0xF << 20;
    /// DTC RWT1: read trace, write trace (bits 30, 31)
    pub const DTC_RWT1_READ: u32 = 1 << 30;
    pub const DTC_RWT1_WRITE: u32 = 1 << 31;
    /// Watchpoint #27: data trace range 1 (CRM Table 12-28)
    pub const WP_DTC1: u32 = 27;
}

/// The eight change-of-flow targets in the PC FIFO, oldest first, read without stopping the core. The OCMD
/// before the reads selects nothing (so the PCFIFO select is a transition and takes the pointer), and the one
/// after lets the FIFO run again.
pub fn pcfifo<J: Jtag>(o: &mut Once<J>) -> Result<[u32; 8], Error> {
    let mut scans = vec![Scan::ir((OCMD_READ | rs::NONE) as u64, OCMD_LEN)];
    for _ in 0..8 {
        scans.push(Scan::ir((OCMD_READ | rs::PCFIFO) as u64, OCMD_LEN));
        scans.push(Scan::dr(0, 32));
    }
    scans.push(Scan::ir((OCMD_READ | rs::NONE) as u64, OCMD_LEN));
    let r = o.j.scans(&scans)?;
    o.last_osr = crate::e200::Osr(value(&r[r.len() - 1]) as u16);
    let mut out = [0u32; 8];
    for (k, w) in out.iter_mut().enumerate() {
        *w = value(&r[2 + 2 * k]) as u32;
    }
    Ok(out)
}

/// A profile from the PC FIFO: `samples` reads, `gap` apart. Each read's newest entry is the core's latest
/// branch target at that moment, and every read counts: a loop that branches to one place fills the FIFO with
/// it, so a read the same as the one before doesn't mean nothing ran (bench 2026-12-05, the stock image's idle
/// loop: 1955 of 2000 reads the same). `unchanged` says how many there were.
#[derive(Debug, Clone, serde::Serialize)]
pub struct FifoProfile {
    /// (target, how many reads had it newest), most first: sums to `reads`
    pub newest: Vec<(u32, usize)>,
    /// (target, in how many reads it was anywhere in the eight), most first
    pub anywhere: Vec<(u32, usize)>,
    pub reads: usize,
    /// Reads the same as the one before
    pub unchanged: usize,
    /// Reads whose OSR showed the core in debug mode (it was halted by something else)
    pub halted_reads: usize,
}

pub fn fifo_profile<J: Jtag>(o: &mut Once<J>, samples: usize, gap: Duration) -> Result<FifoProfile, Error> {
    let mut reads = Vec::with_capacity(samples);
    for _ in 0..samples {
        if crate::interrupt::hit() {
            break;
        }
        let f = pcfifo(o)?;
        reads.push((f, o.last_osr.debug()));
        if !gap.is_zero() {
            crate::clock::sleep(gap);
        }
    }
    Ok(tally(&reads))
}

/// [`fifo_profile`] with the loop on the probe's engine (G8364): one script the host sends once, `samples` passes
/// of the PC FIFO read and the OSR after it, `gap_us` apart, every pass streamed back. None: the probe has no engine
pub fn fifo_profile_engine<J: Jtag>(o: &mut Once<J>, samples: u32, gap_us: u32) -> Option<Result<FifoProfile, Error>> {
    o.j.bulk(&[])?.ok()?;
    Some(pcfifo_engine(o, samples, gap_us).map(|r| tally(&r)))
}

fn pcfifo_engine<J: Jtag>(o: &mut Once<J>, samples: u32, gap_us: u32) -> Result<Vec<([u32; 8], bool)>, Error> {
    use crate::e200_fast::{cmd_bytes, commands, wanted, Stream};
    if samples == 0 {
        return Ok(vec![]);
    }
    // as pcfifo() scans it: the RS 0x2D OCMD freezes the FIFO for eight reads, the next OCMD (kept: the OSR)
    // lets it run
    let mut st = Stream::default();
    st.ir(OCMD_READ | rs::NONE, false);
    for _ in 0..8 {
        st.ir(OCMD_READ | rs::PCFIFO, false);
        st.dr(&[false; 32], 32);
    }
    st.ir(OCMD_READ | rs::NONE, true);
    st.idle();
    let cmds = commands(&st.seqs());
    let mut s = crate::engine::Script::new();
    s.repeat(samples);
    for c in &cmds {
        s.dap(0, &cmd_bytes(c));
    }
    if gap_us > 0 {
        s.delay_us(gap_us);
    }
    s.end();
    let recs = o.j.script(&s.0).ok_or_else(|| Error::Transport("the probe lost its engine".into()))??;
    if recs.len() != cmds.len() * samples as usize {
        return Err(Error::Transport(format!("the engine sent {} records for {samples} passes of {} commands", recs.len(), cmds.len())));
    }
    let mut out = Vec::with_capacity(samples as usize);
    for pass in recs.chunks(cmds.len()) {
        let mut b = vec![];
        for (c, r) in cmds.iter().zip(pass) {
            b.extend(wanted(c, r)?);
        }
        let mut f = [0u32; 8];
        for (k, w) in f.iter_mut().enumerate() {
            *w = value(&b[32 * k..32 * k + 32]) as u32;
        }
        let osr = crate::e200::Osr(value(&b[256..265]) as u16);
        o.last_osr = osr;
        out.push((f, osr.debug()));
    }
    Ok(out)
}

/// Each read's FIFO and whether the core was in debug mode, counted
fn tally(reads: &[([u32; 8], bool)]) -> FifoProfile {
    use std::collections::BTreeMap;
    let mut newest: BTreeMap<u32, usize> = BTreeMap::new();
    let mut anywhere: BTreeMap<u32, usize> = BTreeMap::new();
    let (mut last, mut unchanged, mut halted_reads) = (None, 0, 0);
    for &(f, halted) in reads {
        if halted {
            halted_reads += 1;
        }
        if last == Some(f) {
            unchanged += 1;
        }
        *newest.entry(f[7]).or_insert(0) += 1;
        let mut seen = f.to_vec();
        seen.sort_unstable();
        seen.dedup();
        for a in seen {
            *anywhere.entry(a).or_insert(0) += 1;
        }
        last = Some(f);
    }
    let sorted = |m: BTreeMap<u32, usize>| {
        let mut v: Vec<(u32, usize)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    };
    FifoProfile { newest: sorted(newest), anywhere: sorted(anywhere), reads: reads.len(), unchanged, halted_reads }
}

/// What the debug counter counts
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Event {
    /// DAC1 hits at the address: loads, stores, or both. With `end`, DAC1-2 as the range addr <= EA < end
    /// (DBCR2 DAC12M 0b10)
    Data {
        addr: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        end: Option<u32>,
        read: bool,
        write: bool,
    },
    /// IAC1 hits: the instruction at the address completing
    Insn { addr: u32 },
    /// Every completed instruction
    Instructions,
    /// Interrupts taken
    Interrupts,
}

impl Event {
    fn dbcr3(self) -> u32 {
        dbcr3::CONFIG
            | match self {
                Event::Data { read, write, .. } => (if read { dbcr3::DAC1RC1 } else { 0 }) | (if write { dbcr3::DAC1WC1 } else { 0 }),
                Event::Insn { .. } => dbcr3::IAC1C1,
                Event::Instructions => dbcr3::ICMPC1,
                Event::Interrupts => dbcr3::IRPTC1,
            }
    }
}

/// One reading of the counter while the core ran
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Reading {
    pub t_s: f64,
    pub count: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Count {
    /// Events counted between the resume and the halt
    pub count: u64,
    /// Seconds the core ran with the counter on (host time, resume to halt)
    pub seconds: f64,
    /// Readings taken with the core running
    pub readings: Vec<Reading>,
    /// Running reads that disagreed with the read before them (each reading is two reads that agree)
    pub reread: usize,
    /// The words at `words`, read halted before the resume and after the final halt
    pub before: Vec<u32>,
    pub after: Vec<u32>,
    /// The counter went down to 0 and stopped (2^32 events)
    pub saturated: bool,
}

const FULL: u32 = 0xFFFF_FFFF;

/// The counter read with the core running. CRM §12.4.7 says to read until two reads agree, but a counter
/// counting at MHz rates never reads the same twice (bench 2026-12-05: 6 of 8 counts failed that way). It only
/// counts down, so three reads in a row that never go up vouch for the middle one: a torn read would break the
/// order. `reread` counts the triples that didn't.
fn dbcnt_running<J: Jtag>(o: &mut Once<J>, reread: &mut usize) -> Result<u32, Error> {
    let s = Scan::ir((OCMD_READ | rs::DBCNT) as u64, OCMD_LEN);
    for _ in 0..8 {
        let r = o.j.scans(&[s.clone(), Scan::dr(0, 32), s.clone(), Scan::dr(0, 32), s.clone(), Scan::dr(0, 32)])?;
        let (a, b, c) = (value(&r[1]) as u32, value(&r[3]) as u32, value(&r[5]) as u32);
        if a >= b && b >= c {
            return Ok(b);
        }
        *reread += 1;
    }
    Err(err("DBCNT went up within three reads, eight times over: not a counter counting down"))
}

/// Count `ev` for `secs` with the core running. Halts to set DBCR3/DBCNT (and DAC1 or IAC1), reads `words`,
/// resumes; reads the counter every `every` while it runs; halts, reads the counter and `words` again, puts
/// DBCR3, DBCNT, DAC1 and IAC1 back as they were, and resumes if the core was running at the start. Refuses
/// when DBCR0 has DAC1 or IAC1 enabled (a `dory e200 watchpoint` or `break`): they'd halt instead of count.
pub fn count<J: Jtag>(o: &mut Once<J>, ev: Event, secs: f64, every: Duration, words: &[u32], each: &mut dyn FnMut(&Reading)) -> Result<Count, Error> {
    if !o.has_edbsr() {
        return Err(err("the debug counter is the e200z759n3's (MPC5777C): this core hasn't DBCR3/DBCNT"));
    }
    let was_running = !o.halted();
    o.halt()?;
    let en = o.read32(rs::DBCR0)?;
    let range = matches!(ev, Event::Data { end: Some(_), .. });
    let (slot_rs, slot_bit) = match ev {
        Event::Data { .. } if range => (Some(rs::DAC1), crate::e200::dbcr0::DAC1R | crate::e200::dbcr0::DAC1W | crate::e200::dbcr0::DAC2R | crate::e200::dbcr0::DAC2W),
        Event::Data { .. } => (Some(rs::DAC1), crate::e200::dbcr0::DAC1R | crate::e200::dbcr0::DAC1W),
        Event::Insn { .. } => (Some(rs::IAC1), crate::e200::dbcr0::IAC1),
        _ => (None, 0),
    };
    if en & slot_bit != 0 {
        let r = Err(err(format!("{} is in use (dory e200 breaks): clear it first", if range { "DAC1 or DAC2" } else if slot_rs == Some(rs::DAC1) { "DAC1" } else { "IAC1" })));
        if was_running {
            o.resume()?;
        }
        return r;
    }
    let old3 = o.read32(rs::DBCR3)?;
    let oldcnt = o.read32(rs::DBCNT)?;
    let oldslot = slot_rs.map(|r| o.read32(r)).transpose()?;
    let old_range = if range { Some((o.read32(rs::DAC2)?, o.read32(rs::DBCR2)?)) } else { None };
    let r = count_armed(o, ev, slot_rs, secs, every, words, each);
    // put it all back whatever happened (halted: the z7 takes these writes only then)
    if !o.halted() {
        o.halt()?;
    }
    o.write32(rs::DBCR3, 0)?;
    o.write32(rs::DBCNT, oldcnt)?;
    o.write32(rs::DBCR3, old3)?;
    if let (Some(r), Some(v)) = (slot_rs, oldslot) {
        o.write32(r, v)?;
    }
    if let Some((d2, b2)) = old_range {
        o.write32(rs::DAC2, d2)?;
        o.write32(rs::DBCR2, b2)?;
    }
    if was_running {
        o.resume()?;
    }
    r
}

/// DBCR2[DAC12M] (bits 8-9): 0b10 is DAC1 <= EA < DAC2
const DBCR2_DAC12M: u32 = 0x00C0_0000;
const DBCR2_DAC_RANGE: u32 = 0x0080_0000;

fn count_armed<J: Jtag>(o: &mut Once<J>, ev: Event, slot_rs: Option<u16>, secs: f64, every: Duration, words: &[u32], each: &mut dyn FnMut(&Reading)) -> Result<Count, Error> {
    if let (Some(r), Event::Data { addr, .. } | Event::Insn { addr }) = (slot_rs, ev) {
        o.write32(r, addr)?;
        if o.read32(r)? != addr {
            return Err(err(format!("the compare register reads back {:#010x}, not {addr:#010x}", o.read32(r)?)));
        }
    }
    if let Event::Data { addr, end: Some(end), .. } = ev {
        if end <= addr {
            return Err(err(format!("{addr:#010x}..{end:#010x}: the end must be above the start")));
        }
        let old = o.read32(rs::DBCR2)?;
        o.write32(rs::DAC2, end)?;
        o.write32(rs::DBCR2, old & !DBCR2_DAC12M | DBCR2_DAC_RANGE)?;
        let back = (o.read32(rs::DAC2)?, o.read32(rs::DBCR2)? & DBCR2_DAC12M);
        if back != (end, DBCR2_DAC_RANGE) {
            return Err(err(format!("DAC2 {:#010x} DAC12M {:#x} read back: not the range asked for", back.0, back.1 >> 22)));
        }
    }
    // the words first: a read that faults leaves nothing counting
    let before = words.iter().map(|&a| o.read32_mem(a)).collect::<Result<Vec<_>, _>>()?;
    o.write32(rs::DBCR3, 0)?;
    o.write32(rs::DBCNT, FULL)?;
    o.write32(rs::DBCR3, ev.dbcr3())?;
    let (d3, c) = (o.read32(rs::DBCR3)?, o.read32(rs::DBCNT)?);
    if d3 != ev.dbcr3() || c != FULL {
        return Err(err(format!("DBCR3 {d3:#010x} / DBCNT {c:#010x} didn't take {:#010x} / {FULL:#010x}", ev.dbcr3())));
    }
    o.resume()?;
    let t = Instant::now();
    let mut readings = vec![];
    let mut reread = 0;
    while t.elapsed().as_secs_f64() < secs && !crate::interrupt::hit() {
        let left = Duration::from_secs_f64((secs - t.elapsed().as_secs_f64()).max(0.0));
        crate::clock::sleep(every.min(left));
        if t.elapsed().as_secs_f64() >= secs {
            break;
        }
        let v = dbcnt_running(o, &mut reread)?;
        let r = Reading { t_s: t.elapsed().as_secs_f64(), count: (FULL - v) as u64 };
        each(&r);
        readings.push(r);
    }
    o.halt()?;
    let seconds = t.elapsed().as_secs_f64();
    let end = o.read32(rs::DBCNT)?;
    let after = words.iter().map(|&a| o.read32_mem(a)).collect::<Result<Vec<_>, _>>()?;
    Ok(Count { count: (FULL - end) as u64, seconds, readings, reread, before, after, saturated: end == 0 })
}

/// A DTC watchpoint's result
#[derive(Debug, Clone, serde::Serialize)]
pub struct Latch {
    /// Seconds from arming to the first poll that saw DC1's data trace bit set
    pub hit_s: Option<f64>,
    pub polls: usize,
    /// DC1 as read last
    #[serde(serialize_with = "crate::hex::u32")]
    pub dc1: u32,
    /// The core was in debug mode at some poll (OSR): something else halted it
    pub saw_halt: bool,
}

/// Arm data-trace range 1 on `start..=end` for loads (`read`), stores (`write`) or both, its watchpoint (#27)
/// to set DC1's data trace enable through WT and DTSTC, all over Nexus with the core left running; poll DC1
/// every `every` for up to `secs`, stop at the first hit; put WT, DTSTC, DTC, the range and DC1 back to 0.
/// `end` must be above `start` (CRM Table 13-23: equal is no range).
pub fn dtc_latch<J: Jtag>(o: &mut Once<J>, start: u32, end: u32, read: bool, write: bool, secs: f64, every: Duration) -> Result<Latch, Error> {
    if !o.has_edbsr() {
        return Err(err("the Nexus 3 data trace registers are the e200z759n3's (MPC5777C)"));
    }
    if end <= start {
        return Err(err(format!("{start:#010x}..{end:#010x}: the end must be above the start (CRM Table 13-23)")));
    }
    if !read && !write {
        return Err(err("neither loads nor stores"));
    }
    let rwt = (if read { nx::DTC_RWT1_READ } else { 0 }) | (if write { nx::DTC_RWT1_WRITE } else { 0 });
    let dc1 = o.nexus_read(nreg::DC1)?;
    if dc1 & 0x3F != 0 {
        return Err(err(format!("DC1 {dc1:#010x}: some trace is on already (TM), so its data trace bit can't be a latch")));
    }
    let clear = |o: &mut Once<J>| -> Result<(), Error> {
        o.nexus_write(nx::WT, 0)?;
        o.nexus_write(nx::DTSTC, 0)?;
        o.nexus_write(nx::DTC, 0)?;
        o.nexus_write(nx::DTSA1, 0)?;
        o.nexus_write(nx::DTEA1, 0)?;
        o.nexus_write(nreg::DC1, dc1 & !0x3F)
    };
    // the range and the trigger first, the trace-range enable (which arms the watchpoint) last
    o.nexus_write(nx::DTSA1, start)?;
    o.nexus_write(nx::DTEA1, end)?;
    o.nexus_write(nx::DTSTC, 1 << nx::WP_DTC1)?;
    o.nexus_write(nx::WT, nx::WT_DTS_EXT)?;
    let set = [(nx::DTSA1, start), (nx::DTEA1, end), (nx::DTSTC, 1 << nx::WP_DTC1), (nx::WT, nx::WT_DTS_EXT)];
    for (r, v) in set {
        let b = o.nexus_read(r)?;
        if b != v {
            clear(o)?;
            return Err(err(format!("Nexus register {r:#04x} reads back {b:#010x}, not {v:#010x}")));
        }
    }
    o.nexus_write(nx::DTC, rwt)?;
    let t = Instant::now();
    let mut polls = 0;
    let mut saw_halt = false;
    let mut hit_s = None;
    let last = loop {
        let last = o.nexus_read(nreg::DC1)?;
        saw_halt |= o.last_osr.debug();
        polls += 1;
        if last & nx::DC1_TM_DATA != 0 {
            hit_s = Some(t.elapsed().as_secs_f64());
            break last;
        }
        if t.elapsed().as_secs_f64() >= secs || crate::interrupt::hit() {
            break last;
        }
        crate::clock::sleep(every);
    };
    clear(o)?;
    Ok(Latch { hit_s, polls, dc1: last, saw_halt })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;
    use crate::fake_e200::FakeE200;

    /// The loop the bench uses (bench/mpc5777c/nexus-loop.s, assembled with powerpc-linux-gnu-as -mvle), at
    /// 0x4001_0000, its counter at 0x4001_0100: r3 += 1, stored; e_bl f; e_b loop; f: e_lwz r5,4(r4); se_blr.
    /// Six instructions a pass, three branch targets: loop, the return after the e_bl, and f.
    const LOOP_AT: u32 = 0x4001_0000;
    const VAR: u32 = 0x4001_0100;
    const LOOP_TOP: u32 = 0x4001_000C;
    const RET: u32 = 0x4001_0018;
    const FUNC: u32 = 0x4001_001C;
    const PROGRAM: &[u8] = include_bytes!("../../bench/mpc5777c/nexus-loop.bin");

    fn z7_running_loop() -> Once<Dap<FakeE200>> {
        let mut f = FakeE200::new_z7();
        f.poke_be(LOOP_AT, PROGRAM);
        f.run_limit = 6000;
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.set_pc(LOOP_AT).unwrap();
        o
    }

    #[test]
    fn the_pc_fifo_holds_the_loops_three_targets_and_reading_it_doesnt_halt() {
        let mut o = z7_running_loop();
        o.resume().unwrap();
        let f = pcfifo(&mut o).unwrap();
        assert!(!o.status().unwrap().debug());
        let mut s: Vec<u32> = f.to_vec();
        s.sort_unstable();
        s.dedup();
        assert_eq!(s, vec![LOOP_TOP, RET, FUNC], "{f:x?}");
        // oldest first: the order the loop takes them
        let k = f.iter().position(|&a| a == FUNC).unwrap();
        assert_eq!(f[(k + 1) % 8], RET);
        assert_eq!(f[(k + 2) % 8], LOOP_TOP);
        // control: the same read again, nothing run in between, is the same eight
        assert_eq!(pcfifo(&mut o).unwrap(), f);
    }

    /// G8364: the PC FIFO profile looped on the probe's engine sees what the host loop sees, the core running
    #[test]
    fn the_fifo_profile_on_the_probe_matches_the_host_loop() {
        use crate::e200_fast::{EngineJtag, ModelRunner};
        let mut f = FakeE200::new_z7();
        f.poke_be(LOOP_AT, PROGRAM);
        f.run_limit = 6000;
        f.max_request = 1040;
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(EngineJtag { dap: d, runner: ModelRunner, off: false }, true).unwrap();
        o.halt().unwrap();
        o.set_pc(LOOP_AT).unwrap();
        o.resume().unwrap();
        let p = fifo_profile_engine(&mut o, 30, 0).expect("an engine").unwrap();
        assert_eq!(p.reads, 30);
        assert_eq!(p.halted_reads, 0);
        assert!(!o.status().unwrap().debug(), "never halted");
        let mut seen: Vec<u32> = p.anywhere.iter().map(|a| a.0).collect();
        seen.sort_unstable();
        assert_eq!(seen, vec![LOOP_TOP, RET, FUNC], "{:x?}", p.anywhere);
        let h = fifo_profile(&mut o, 30, Duration::ZERO).unwrap();
        let mut hs: Vec<u32> = h.anywhere.iter().map(|a| a.0).collect();
        hs.sort_unstable();
        assert_eq!(hs, seen);
        assert!(fifo_profile_engine(&mut z7_running_loop(), 1, 0).is_none(), "no engine on a plain CMSIS-DAP");
    }

    /// G8867: a value watchpoint halts on the store of that value and no other; one for a value the loop never
    /// stores doesn't halt; a halfword compare on the counter's low half works; clear puts DBCR2's DVC fields back,
    /// so a plain watchpoint after halts on the next store whatever its value
    #[test]
    fn a_value_watchpoint_halts_only_on_its_value_and_clear_takes_the_compare_away() {
        use crate::e200_debug::{clear, set_watch, set_watch_value, wait, Access};
        use std::time::Duration;
        let ms = Duration::from_millis(100);
        let mut o = z7_running_loop();
        let v0 = o.read32_mem(VAR).unwrap();
        let (k, d2, dvc) = set_watch_value(&mut o, VAR, Access::Write, 4, v0 + 40).unwrap();
        assert_eq!((k, d2 & 0x000F_FFFF, dvc), (1, 0x0004_F000, ((v0 + 40) as u64) << 32), "{d2:#x} {dvc:#x}");
        o.resume().unwrap();
        let st = wait(&mut o, ms).unwrap().expect("halted on the value");
        assert!(st.why.contains(&"DAC1W"), "{:?}", st.why);
        assert_eq!(o.read32_mem(VAR).unwrap(), v0 + 40, "at the store of that value, not before");
        // control: a value the loop won't reach in the run
        clear(&mut o, None).unwrap();
        set_watch_value(&mut o, VAR, Access::Write, 4, 0xFFFF_0000).unwrap();
        let before = o.read32_mem(VAR).unwrap();
        o.resume().unwrap();
        assert!(wait(&mut o, ms).unwrap().is_none(), "no halt");
        o.halt().unwrap();
        assert!(o.read32_mem(VAR).unwrap() > before + 100, "the loop ran");
        // a halfword at VAR+2 (bytes 2-3 of the doubleword: DVC1BE 0x30, the value in DVC1's bytes 2-3)
        clear(&mut o, None).unwrap();
        let v1 = o.read32_mem(VAR).unwrap();
        let want = (v1 + 7) & 0xFFFF;
        let (_, d2, dvc) = set_watch_value(&mut o, VAR + 2, Access::Write, 2, want).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((d2 & 0xFF00, dvc), (0x3000, (want as u64) << 32), "{d2:#x} {dvc:#x}");
        // the loop's store is a word at VAR, which doesn't hit a DAC at VAR+2 (exact address compares): no halt.
        // So the halfword case is checked by its fields only, and the word store's lanes 2-3 by the word case
        clear(&mut o, None).unwrap();
        assert_eq!(o.read32(rs::DBCR2).unwrap() & 0x000F_FFFF, 0, "clear takes DVC1M/DVC1BE away");
        set_watch(&mut o, VAR, Access::Write).unwrap();
        let v2 = o.read32_mem(VAR).unwrap();
        o.resume().unwrap();
        assert!(wait(&mut o, ms).unwrap().is_some());
        assert_eq!(o.read32_mem(VAR).unwrap(), v2 + 1, "a plain watchpoint after: the very next store");
        // a value that doesn't fit, and misalignment, are refused before anything is set
        assert!(set_watch_value(&mut o, VAR + 1, Access::Write, 2, 1).is_err());
        assert!(set_watch_value(&mut o, VAR, Access::Write, 1, 0x100).is_err());
    }

    #[test]
    fn counting_stores_matches_the_programs_own_counter_and_a_wrong_address_counts_nothing() {
        let mut o = z7_running_loop();
        let c = count(&mut o, Event::Data { addr: VAR, end: None, read: false, write: true }, 0.0, Duration::ZERO, &[VAR], &mut |_| {}).unwrap();
        assert!(o.halted(), "the core was halted at the start, so it's left halted");
        let delta = c.after[0].wrapping_sub(c.before[0]) as u64;
        assert!(delta > 100, "{delta}");
        assert_eq!(c.count, delta);
        // the loads at VAR+4: one a pass too
        let r = count(&mut o, Event::Data { addr: VAR + 4, end: None, read: true, write: false }, 0.0, Duration::ZERO, &[VAR], &mut |_| {}).unwrap();
        assert_eq!(r.count, r.after[0].wrapping_sub(r.before[0]) as u64);
        // control: stores at VAR+4 (only loaded) count nothing
        let n = count(&mut o, Event::Data { addr: VAR + 4, end: None, read: false, write: true }, 0.0, Duration::ZERO, &[VAR], &mut |_| {}).unwrap();
        assert_eq!(n.count, 0);
        assert!(n.after[0] != n.before[0], "the loop ran");
        // and DBCR3 is back to 0
        assert_eq!(o.read32(rs::DBCR3).unwrap(), 0);
    }

    #[test]
    fn counting_loads_in_a_range_takes_in_the_word_and_puts_dac2_dbcr2_back() {
        let mut o = z7_running_loop();
        let one = count(&mut o, Event::Data { addr: VAR + 4, end: None, read: true, write: false }, 0.0, Duration::ZERO, &[VAR], &mut |_| {}).unwrap();
        let per = one.count as f64 / one.after[0].wrapping_sub(one.before[0]) as f64;
        // a range around VAR+4 counts the same loads, a pass each
        let r = count(&mut o, Event::Data { addr: VAR, end: Some(VAR + 0x10), read: true, write: false }, 0.0, Duration::ZERO, &[VAR], &mut |_| {}).unwrap();
        let rr = r.count as f64 / r.after[0].wrapping_sub(r.before[0]) as f64;
        assert!(r.count > 0 && (rr - per).abs() < 0.05, "{rr} vs {per}");
        // control: a range that leaves VAR+4 out counts nothing
        let n = count(&mut o, Event::Data { addr: VAR + 8, end: Some(VAR + 0x10), read: true, write: false }, 0.0, Duration::ZERO, &[VAR], &mut |_| {}).unwrap();
        assert_eq!(n.count, 0);
        assert_eq!((o.read32(rs::DAC2).unwrap(), o.read32(rs::DBCR2).unwrap()), (0, 0), "DAC2 and DBCR2 put back");
    }

    #[test]
    fn a_fault_mid_count_puts_dbcr3_back() {
        let mut o = z7_running_loop();
        // SRAM never written: the stuffed load takes an ECC exception in the fake, as on the board
        assert!(count(&mut o, Event::Instructions, 0.0, Duration::ZERO, &[0x4000_8000], &mut |_| {}).is_err());
        assert_eq!(o.read32(rs::DBCR3).unwrap(), 0);
        assert!(o.halted());
    }

    #[test]
    fn a_counter_that_moves_between_reads_is_read_running() {
        let mut o = z7_running_loop();
        o.j.transport.dbcnt_tick_on_read = 3;
        // 0.2 s, not 0.02: a Windows sleep rounds up to ~15.6 ms, and two of them used to end the count with no reading
        let c = count(&mut o, Event::Instructions, 0.2, Duration::from_millis(5), &[VAR], &mut |_| {}).unwrap();
        assert!(!c.readings.is_empty());
        assert!(c.readings.windows(2).all(|w| w[0].count <= w[1].count), "{:?}", c.readings);
        // control: a counter that goes up between reads is refused
        o.j.transport.dbcnt_tick_on_read = 0;
        o.j.transport.dbcnt_up_on_read = true;
        o.resume().unwrap();
        let mut n = 0;
        assert!(dbcnt_running(&mut o, &mut n).is_err());
        assert_eq!(n, 8);
    }

    #[test]
    fn counting_instructions_is_six_a_pass() {
        let mut o = z7_running_loop();
        let c = count(&mut o, Event::Instructions, 0.0, Duration::ZERO, &[VAR], &mut |_| {}).unwrap();
        let passes = c.after[0].wrapping_sub(c.before[0]) as u64;
        assert!(c.count >= 6 * passes - 6 && c.count <= 6 * passes + 6, "{} vs {passes} passes", c.count);
    }

    #[test]
    fn a_dac_watchpoint_in_use_is_refused() {
        let mut o = z7_running_loop();
        crate::e200_debug::set_watch(&mut o, VAR, crate::e200_debug::Access::Write).unwrap();
        assert!(count(&mut o, Event::Data { addr: VAR, end: None, read: false, write: true }, 0.0, Duration::ZERO, &[], &mut |_| {}).is_err());
        // DAC2 isn't the counter's
        crate::e200_debug::clear(&mut o, None).unwrap();
        assert!(count(&mut o, Event::Interrupts, 0.0, Duration::ZERO, &[], &mut |_| {}).is_ok());
    }

    #[test]
    fn the_dtc_latch_sets_on_a_store_in_range_and_not_outside_it() {
        let mut o = z7_running_loop();
        let l = dtc_latch(&mut o, VAR, VAR + 3, false, true, 0.0, Duration::ZERO).unwrap();
        // nothing ran since arming: no hit
        assert_eq!(l.hit_s, None);
        // the fake runs at resume: arm with the core halted, then run
        o.nexus_write(nx::DTSA1, VAR).unwrap();
        o.nexus_write(nx::DTEA1, VAR + 3).unwrap();
        o.nexus_write(nx::DTSTC, 1 << nx::WP_DTC1).unwrap();
        o.nexus_write(nx::WT, nx::WT_DTS_EXT).unwrap();
        o.nexus_write(nx::DTC, nx::DTC_RWT1_WRITE).unwrap();
        o.resume().unwrap();
        assert_eq!(o.nexus_read(nreg::DC1).unwrap() & nx::DC1_TM_DATA, nx::DC1_TM_DATA);
        // control: a range the loop never stores to
        o.nexus_write(nreg::DC1, 0).unwrap();
        o.halt().unwrap();
        o.nexus_write(nx::DTSA1, VAR + 0x40).unwrap();
        o.nexus_write(nx::DTEA1, VAR + 0x43).unwrap();
        o.resume().unwrap();
        assert_eq!(o.nexus_read(nreg::DC1).unwrap(), 0);
    }
}

/// One pass of [`top_engine`]: each core's PC FIFO and OSR, and eTPU engine A's CSSR, CPSSR and IDLER read over
/// Core0's Nexus (each `Err` a bus error's message; `None` read before its data came)
#[derive(Debug, Clone)]
pub struct TopPass {
    pub fifo: [[u32; 8]; 2],
    pub osr: [crate::e200::Osr; 2],
    pub etpu: Option<Result<[u32; 3], String>>,
}

/// eTPU_A's CSSR, CPSSR and IDLER, as `e200 top` reads them
pub const TOP_ETPU: [u32; 3] = [0xC3FC_0290, 0xC3FC_0280, 0xC3FC_0068];

/// `e200 top`'s sample loop on the probe: one script, `samples` passes, each Core0's FIFO and OSR, the three eTPU
/// words over Core0's Nexus, then the TAP handed back to the JTAGC and given to Core1's OnCE (ACCESS_AUX_ONCE_1) for
/// its FIFO and OSR, and back to `o`'s own OnCE. Nothing halts either core. None: no engine on this probe.
/// `etpu`: read eTPU A's words too; false when SIU_HLT1 halts it (G9539), and then each pass's `etpu` is None
pub fn top_engine<J: Jtag>(o: &mut Once<J>, samples: u32, gap_us: u32, etpu: bool) -> Option<Result<Vec<TopPass>, Error>> {
    o.j.bulk(&[])?.ok()?;
    Some(top_engine_run(o, samples, gap_us, etpu))
}

fn top_engine_run<J: Jtag>(o: &mut Once<J>, samples: u32, gap_us: u32, with_etpu: bool) -> Result<Vec<TopPass>, Error> {
    use crate::e200::{Osr, IR_ACCESS_AUX_ONCE_1, JTAGC_IR_LEN};
    use crate::e200_fast::{cmd_bytes, commands, wanted, Stream, SCRIPT_ROOM};
    use crate::e200_nexus::rwcs;
    if samples == 0 {
        return Ok(vec![]);
    }
    let fifo = |st: &mut Stream| {
        st.ir(OCMD_READ | rs::NONE, false);
        for _ in 0..8 {
            st.ir(OCMD_READ | rs::PCFIFO, false);
            st.dr(&[false; 32], 32);
        }
        st.ir(OCMD_READ | rs::NONE, true);
    };
    let mut st = Stream::default();
    fifo(&mut st);
    if with_etpu {
        crate::e200_nexus::sample_into(&mut st, &TOP_ETPU.map(|a| (a, 1)));
    }
    let ne = if with_etpu { 192 } else { 0 };
    st.ir(OCMD_READ | rs::NONE, false);
    st.pause_dr();
    st.ir_len(IR_ACCESS_AUX_ONCE_1, JTAGC_IR_LEN, true);
    fifo(&mut st);
    st.pause_dr();
    st.ir_len(o.aux_ir, JTAGC_IR_LEN, true);
    st.ir(OCMD_READ | rs::NONE, false);
    st.idle();
    let cmds = commands(&st.seqs());
    let mut s = crate::engine::Script::new();
    s.repeat(samples);
    for c in &cmds {
        s.dap(0, &cmd_bytes(c));
    }
    if gap_us > 0 {
        s.delay_us(gap_us);
    }
    s.end();
    if s.0.len() > SCRIPT_ROOM {
        return Err(Error::Transport("a top pass doesn't fit one engine script".into()));
    }
    let recs = o.j.script(&s.0).ok_or_else(|| Error::Transport("the probe lost its engine".into()))??;
    if recs.len() != cmds.len() * samples as usize {
        return Err(Error::Transport(format!("the engine sent {} records for {samples} passes of {} commands", recs.len(), cmds.len())));
    }
    let mut out = Vec::with_capacity(samples as usize);
    for pass in recs.chunks(cmds.len()) {
        let mut b = vec![];
        for (c, r) in cmds.iter().zip(pass) {
            b.extend(wanted(c, r)?);
        }
        // 256 + 9 Core0, 3 x 64 Nexus (none with the eTPU halted), 5 JTAGC, 256 + 9 Core1, 5 JTAGC
        if b.len() != 265 + ne + 5 + 265 + 5 {
            return Err(Error::Transport(format!("a top pass gave {} bits", b.len())));
        }
        let take = |b: &[bool]| -> ([u32; 8], Osr) {
            let mut f = [0u32; 8];
            for (k, w) in f.iter_mut().enumerate() {
                *w = value(&b[32 * k..32 * k + 32]) as u32;
            }
            (f, Osr(value(&b[256..265]) as u16))
        };
        let (f0, s0) = take(&b[..265]);
        let mut etpu = with_etpu.then_some(Ok([0u32; 3]));
        for (k, (w, a)) in b[265..265 + ne].chunks(64).zip(TOP_ETPU).enumerate() {
            let cs = value(&w[..32]) as u32;
            if let Some(Ok(v)) = &mut etpu {
                if cs & rwcs::ERR != 0 {
                    etpu = Some(Err(format!("transport: Nexus read at {a:#010x}: bus error (RWCS {cs:#010x})")));
                } else if cs & rwcs::DV == 0 {
                    etpu = None;
                } else {
                    v[k] = (value(&w[32..64]) as u32).swap_bytes();
                }
            }
        }
        for (at, who) in [(265 + ne, "Core1's"), (535 + ne, "Core0's")] {
            if value(&b[at..at + 5]) as u32 & 0b11 != 0b01 {
                return Err(Error::Transport(format!("the JTAGC's IR capture was wrong handing the TAP to {who} OnCE in a top pass")));
            }
        }
        let (f1, s1) = take(&b[270 + ne..535 + ne]);
        o.last_osr = s0;
        out.push(TopPass { fifo: [f0, f1], osr: [s0, s1], etpu });
    }
    // the JTAGC took the TAP back each pass, which clears EDBCR0: select this OnCE again as attach does (EDM)
    o.detour(|_| Ok(()))?;
    Ok(out)
}
