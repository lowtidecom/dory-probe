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
