//! The e200z759n3's performance monitor (CRM Rev. 2 ch. 8): four 32-bit counters (PMC0-3), each counting the event
//! its PMLCa selects, all frozen by PMGC0[FAC]. They're performance monitor registers, read and written with
//! mfpmr/mtpmr, which the OnCE can only run on a halted core (stuffed). So a count is: halt, set up, resume, wait,
//! halt, read, put back, as `e200 count` does with the debug counter. Nothing here needs a trace pin.
//!
//! The events (Table 8-10; the extracted text prints a footnote mark after each number, Com:23 is Com:2): 1 processor
//! cycles ("not in waiting, halted, stopped states and not in a debug session"), 2 instructions completed, 10 branches
//! completed, 11 branch-and-link, 12 conditional branches, 13 taken branches, 14 taken conditional branches, 15 loads,
//! 16 stores, 17 load micro-ops, 18 store micro-ops, 19 simple integer instructions.

use crate::dap::Error;
use crate::e200::{Jtag, Once};
use crate::clock::Instant;

/// PMR numbers (CRM Table 8-1)
pub mod pmr {
    pub const PMC0: u32 = 16;
    pub const PMC3: u32 = 19;
    pub const PMGC0: u32 = 400;
    pub const PMLCA0: u32 = 144;
    pub const PMLCB0: u32 = 272;
}

/// PMGC0[FAC]: freeze all counters
pub const FAC: u32 = 0x8000_0000;
/// PMLCa[FC]: freeze this counter
pub const FC: u32 = 0x8000_0000;

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

/// Event names `--events` takes, with their numbers (a decimal number 0-255 works as well)
pub const EVENTS: &[(&str, u32)] = &[
    ("cycles", 1),
    ("insns", 2),
    ("branches", 10),
    ("bl", 11),
    ("cond", 12),
    ("taken", 13),
    ("taken-cond", 14),
    ("loads", 15),
    ("stores", 16),
    ("load-uops", 17),
    ("store-uops", 18),
    ("int", 19),
];

pub fn event_number(s: &str) -> Option<u32> {
    EVENTS.iter().find(|(n, _)| *n == s).map(|x| x.1).or_else(|| s.parse().ok().filter(|&n: &u32| n < 256))
}

pub fn event_name(n: u32) -> String {
    EVENTS.iter().find(|x| x.1 == n).map(|x| x.0.to_string()).unwrap_or_else(|| n.to_string())
}

/// Every performance monitor register of a halted core
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct Pmrs {
    pub pmgc0: u32,
    pub pmlca: [u32; 4],
    pub pmlcb: [u32; 4],
    pub pmc: [u32; 4],
}

pub fn read_all<J: Jtag>(o: &mut Once<J>) -> Result<Pmrs, Error> {
    let mut p = Pmrs { pmgc0: o.read_pmr(pmr::PMGC0)?, ..Default::default() };
    for k in 0..4 {
        p.pmlca[k] = o.read_pmr(pmr::PMLCA0 + k as u32)?;
        p.pmlcb[k] = o.read_pmr(pmr::PMLCB0 + k as u32)?;
        p.pmc[k] = o.read_pmr(pmr::PMC0 + k as u32)?;
    }
    Ok(p)
}

/// Write them all, frozen while it happens: PMGC0[FAC] first, PMGC0 itself last
pub fn write_all<J: Jtag>(o: &mut Once<J>, p: &Pmrs) -> Result<(), Error> {
    o.write_pmr(pmr::PMGC0, FAC)?;
    for k in 0..4 {
        o.write_pmr(pmr::PMLCA0 + k as u32, p.pmlca[k])?;
        o.write_pmr(pmr::PMLCB0 + k as u32, p.pmlcb[k])?;
        o.write_pmr(pmr::PMC0 + k as u32, p.pmc[k])?;
    }
    o.write_pmr(pmr::PMGC0, p.pmgc0)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Counted {
    /// (event, count) for each counter used, PMC0 first
    pub counts: Vec<(u32, u32)>,
    /// Host seconds from the resume to the halt
    pub seconds: f64,
    /// The words at `words`, read halted before the resume and after the halt (with the counters frozen)
    pub before: Vec<u32>,
    pub after: Vec<u32>,
    /// What the registers held before: put back after
    pub saved: Pmrs,
}

/// Count `events` (up to four, PMC0 up) for `secs` with the core running, then put every PMR back and leave the
/// core as it was (running, or halted). The counters start at 0 just before the resume (PMGC0 unfrozen last) and
/// freeze at the first stuffed instruction after the halt, so the debugger's own instructions around the resume and
/// the halt can show up in an instruction count: a few, not thousands.
pub fn count<J: Jtag>(o: &mut Once<J>, events: &[u32], secs: f64, words: &[u32]) -> Result<Counted, Error> {
    if !o.has_edbsr() {
        return Err(err("the performance monitor here is the e200z759n3's (MPC5777C); the z0h hasn't one"));
    }
    if events.is_empty() || events.len() > 4 {
        return Err(err(format!("{} events: one to four (PMC0-PMC3)", events.len())));
    }
    let was_running = !o.halted();
    o.halt()?;
    let saved = read_all(o)?;
    let r = (|| {
        let before = words.iter().map(|&a| o.read32_mem(a)).collect::<Result<Vec<_>, _>>()?;
        let mut p = Pmrs { pmgc0: 0, ..Default::default() };
        for k in 0..4 {
            p.pmlca[k] = match events.get(k) {
                Some(&e) => (e & 0xFF) << 16,
                None => FC,
            };
        }
        write_all(o, &p)?;
        let back = read_all(o)?;
        if back.pmlca != p.pmlca || back.pmgc0 != 0 {
            return Err(err(format!("the PMRs didn't take the set-up: PMGC0 {:#010x}, PMLCa {:08x?}", back.pmgc0, back.pmlca)));
        }
        o.resume()?;
        let t = Instant::now();
        crate::clock::sleep(std::time::Duration::from_secs_f64(secs));
        o.halt()?;
        let seconds = t.elapsed().as_secs_f64();
        o.write_pmr(pmr::PMGC0, FAC)?;
        let counts = events.iter().enumerate().map(|(k, &e)| Ok((e, o.read_pmr(pmr::PMC0 + k as u32)?))).collect::<Result<Vec<_>, Error>>()?;
        let after = words.iter().map(|&a| o.read32_mem(a)).collect::<Result<Vec<_>, _>>()?;
        Ok(Counted { counts, seconds, before, after, saved })
    })();
    if !o.halted() {
        o.halt()?;
    }
    write_all(o, &saved)?;
    if was_running {
        o.resume()?;
    }
    r
}

/// PMLCa[PMP] (CRM Rev. 2 Table 8-5, bits 17:19, so bits 14:12 here): the counter bit, numbered from the LSB, whose
/// every change asserts the counter's watchpoint (#23 + k, Table 12-28). PMP 0b111 (bit 0) isn't offered: the CRM's
/// note 1 says it isn't guaranteed to assert for events that can count twice in a cycle.
pub const PMP_BITS: [(u32, u32); 7] = [(0b110, 1), (0b101, 2), (0b100, 4), (0b011, 8), (0b010, 14), (0b001, 20), (0b000, 31)];

/// The PMP and the preload that make counter bit b change on exactly the `n`th event after the start: the smallest
/// period 2^b at least `n`, and a start of 2^b - n (bit b is 0 until the count reaches 2^b). None past 2^31.
pub fn pmp_for(n: u32) -> Option<(u32, u32, u32)> {
    if n == 0 {
        return None;
    }
    PMP_BITS.iter().find(|(_, b)| (1u64 << b) >= n as u64).map(|&(pmp, b)| (pmp, b, ((1u64 << b) - n as u64) as u32))
}

/// A PMC watchpoint latch's result
#[derive(Debug, Clone, serde::Serialize)]
pub struct Latch {
    pub event: u32,
    pub n: u32,
    /// The counter bit (from the LSB) the watchpoint was on, and the PMC0 start
    pub bit: u32,
    pub start: u32,
    /// Seconds from the resume to the first poll that saw DC1's data trace bit set
    pub hit_s: Option<f64>,
    pub polls: usize,
    /// Events counted from the resume to the halt at the end (PMC0 less the start)
    pub counted: u32,
    /// Host seconds from the resume to the halt
    pub seconds: f64,
    /// Something else halted the core at some poll (OSR)
    pub saw_halt: bool,
}

/// `pmc --latch`: count `event` on PMC0 from a start that makes its watchpoint (#23, PMLCa0 PMP) assert on the
/// `n`th event, the watchpoint setting DC1's data trace bit through WT and DTSTC as `nexus watch` does with #27;
/// then poll DC1 with the core running, every `every`, up to `secs`. The core halts only to set up and to read
/// the end (PMRs take writes halted only); every PMR, WT, DTSTC and DC1 go back as found.
pub fn latch<J: Jtag>(o: &mut Once<J>, event: u32, n: u32, secs: f64, every: std::time::Duration) -> Result<Latch, Error> {
    use crate::e200_nexus::reg as nreg;
    use crate::e200_watch::nx;
    if !o.has_edbsr() {
        return Err(err("the performance monitor here is the e200z759n3's (MPC5777C); the z0h hasn't one"));
    }
    let (pmp, bit, start) = pmp_for(n).ok_or_else(|| err(format!("--latch {n}: 1 to 2^31")))?;
    let dc1 = o.nexus_read(nreg::DC1)?;
    if dc1 & 0x3F != 0 {
        return Err(err(format!("DC1 {dc1:#010x}: some trace is on already (TM), so its data trace bit can't be a latch")));
    }
    let was_running = !o.halted();
    o.halt()?;
    let saved = read_all(o)?;
    let wp = 1u32 << 23;
    let clear = |o: &mut Once<J>| -> Result<(), Error> {
        o.nexus_write(nx::WT, 0)?;
        o.nexus_write(nx::DTSTC, 0)?;
        o.nexus_write(nreg::DC1, dc1 & !0x3F)
    };
    let r = (|| {
        let mut p = Pmrs { pmgc0: 0, ..Default::default() };
        p.pmlca = [(event & 0xFF) << 16 | pmp << 12, FC, FC, FC];
        p.pmc[0] = start;
        write_all(o, &p)?;
        let back = read_all(o)?;
        if back.pmlca != p.pmlca || back.pmgc0 != 0 || back.pmc[0] != start {
            return Err(err(format!("the PMRs didn't take the set-up: PMGC0 {:#010x}, PMLCa {:08x?}, PMC0 {:#010x}", back.pmgc0, back.pmlca, back.pmc[0])));
        }
        o.nexus_write(nx::DTSTC, wp)?;
        o.nexus_write(nx::WT, nx::WT_DTS_EXT)?;
        for (reg, v) in [(nx::DTSTC, wp), (nx::WT, nx::WT_DTS_EXT)] {
            let b = o.nexus_read(reg)?;
            if b != v {
                return Err(err(format!("Nexus register {reg:#04x} reads back {b:#010x}, not {v:#010x}")));
            }
        }
        o.resume()?;
        let t = Instant::now();
        let (mut polls, mut saw_halt, mut hit_s) = (0, false, None);
        loop {
            let d = o.nexus_read(nreg::DC1)?;
            saw_halt |= o.last_osr.debug();
            polls += 1;
            if d & nx::DC1_TM_DATA != 0 {
                hit_s = Some(t.elapsed().as_secs_f64());
                break;
            }
            if t.elapsed().as_secs_f64() >= secs || crate::interrupt::hit() {
                break;
            }
            crate::clock::sleep(every);
        }
        o.halt()?;
        let seconds = t.elapsed().as_secs_f64();
        o.write_pmr(pmr::PMGC0, FAC)?;
        let counted = o.read_pmr(pmr::PMC0)?.wrapping_sub(start);
        Ok(Latch { event, n, bit, start, hit_s, polls, counted, seconds, saw_halt })
    })();
    if !o.halted() {
        o.halt()?;
    }
    clear(o)?;
    write_all(o, &saved)?;
    if was_running {
        o.resume()?;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;
    use crate::fake_e200::FakeE200;

    #[test]
    fn mfpmr_and_mtpmr_encode_the_crm_way() {
        // mfpmr r31,PMC0 (16): PMRN5:9 = 10000 in bits 11-15, PMRN0:4 = 0 in 16-20
        assert_eq!(crate::e200::vle::mfpmr(31, 16), 0x7FF0_029C);
        assert_eq!(crate::e200::vle::mtpmr(400, 31), 0x7FF0_639C);
    }

    #[test]
    fn a_count_sets_up_counts_and_puts_back() {
        // the fake's loop (nexus-loop.bin): six instructions, one load, one store, three taken branches a pass
        let mut f = FakeE200::new_z7();
        f.poke_be(0x4001_0000, include_bytes!("../../bench/mpc5777c/nexus-loop.bin"));
        f.run_pc = 0x4001_0000;
        f.run_limit = 6000;
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.set_pc(0x4001_0000).unwrap();
        // something there before: it comes back
        o.write_pmr(pmr::PMC3, 0x1234).unwrap();
        o.resume().unwrap();
        let c = count(&mut o, &[2, 16, 15, 13], 0.0, &[0x4001_0100]).unwrap();
        let n = c.after[0].wrapping_sub(c.before[0]);
        assert!(n > 100, "{c:?}");
        let get = |e: u32| c.counts.iter().find(|x| x.0 == e).unwrap().1;
        assert_eq!(get(16), n, "a store a pass");
        assert_eq!(get(15), n, "a load a pass");
        assert!(get(2).abs_diff(6 * n) <= 6, "{} vs 6 x {n}", get(2));
        assert!(get(13).abs_diff(3 * n) <= 3);
        assert!(!o.halted(), "left running as it was");
        o.halt().unwrap();
        assert_eq!(o.read_pmr(pmr::PMC0 + 3).unwrap(), 0x1234);
    }

    #[test]
    fn pmp_for_takes_the_smallest_period_and_starts_short_of_it() {
        assert_eq!(pmp_for(1), Some((0b110, 1, 1)), "not PMP 0b111 (note 1)");
        assert_eq!(pmp_for(2), Some((0b110, 1, 0)));
        assert_eq!(pmp_for(3), Some((0b101, 2, 1)));
        assert_eq!(pmp_for(1000), Some((0b010, 14, 16384 - 1000)));
        assert_eq!(pmp_for(1 << 31), Some((0b000, 31, 0)));
        assert_eq!(pmp_for(0), None);
        assert_eq!(pmp_for((1 << 31) + 1), None);
        // the bit is 0 at the start and first changes on the nth event
        for n in [1u32, 2, 3, 5, 16, 17, 1000, 70000] {
            let (_, b, s) = pmp_for(n).unwrap();
            assert_eq!(s >> b & 1, 0, "{n}");
            assert!((0..n - 1).all(|i| (s + i) >> b & 1 == 0), "{n}");
            assert_eq!((s + n) >> b & 1, 1, "{n}");
        }
    }

    /// The latch on the fake's loop: one store a pass, so `--latch 100` on stores latches, and the count at the
    /// end is past 100; a count the run can't reach doesn't latch; the registers and the Nexus ones go back
    #[test]
    fn a_latch_sets_dc1_on_the_nth_event_and_puts_everything_back() {
        use crate::e200_nexus::reg as nreg;
        use crate::e200_watch::nx;
        let mut f = FakeE200::new_z7();
        f.poke_be(0x4001_0000, include_bytes!("../../bench/mpc5777c/nexus-loop.bin"));
        f.run_pc = 0x4001_0000;
        f.run_limit = 6000;
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.set_pc(0x4001_0000).unwrap();
        o.write_pmr(pmr::PMC0 + 2, 0x55).unwrap();
        o.resume().unwrap();
        let l = latch(&mut o, 16, 100, 1.0, std::time::Duration::ZERO).unwrap();
        assert!(l.hit_s.is_some(), "{l:?}");
        assert!(l.counted >= 100, "{l:?}");
        assert!(!o.halted());
        assert_eq!(o.nexus_read(nx::WT).unwrap(), 0);
        assert_eq!(o.nexus_read(nx::DTSTC).unwrap(), 0);
        assert_eq!(o.nexus_read(nreg::DC1).unwrap() & 0x3F, 0);
        o.halt().unwrap();
        assert_eq!(o.read_pmr(pmr::PMC0 + 2).unwrap(), 0x55, "put back");
        o.resume().unwrap();
        // control: the fake's run limit is far short of 2^31 stores
        let l = latch(&mut o, 16, 1 << 31, 0.05, std::time::Duration::ZERO).unwrap();
        assert!(l.hit_s.is_none() && l.counted < 1 << 31, "{l:?}");
        // control: a latch on an event the fake never counts (19, simple integer) doesn't fire
        let l = latch(&mut o, 19, 1, 0.05, std::time::Duration::ZERO).unwrap();
        assert!(l.hit_s.is_none() && l.counted == 0, "{l:?}");
    }

    #[test]
    fn the_z0h_has_no_performance_monitor() {
        let mut d = Dap::new(FakeE200::new());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        let e = count(&mut o, &[2], 0.0, &[]).err().unwrap().to_string();
        assert!(e.contains("z0h"), "{e}");
    }

    #[test]
    fn event_names() {
        assert_eq!(event_number("stores"), Some(16));
        assert_eq!(event_number("200"), Some(200));
        assert_eq!(event_number("300"), None);
        assert_eq!(event_name(13), "taken");
    }
}
