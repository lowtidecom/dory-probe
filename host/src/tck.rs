//! Choosing the debug clock (`--khz auto`, `dory tck-scan`): sweep the clock upward, run checks at each
//! speed a few times, take the highest speed where every check passed at it and at every speed below it,
//! and use about half of that. Nothing here is turned on by default: the default stays 1 MHz.
//!
//! How lost bits show up, by check:
//! - BYPASS loopback (JTAG, any chain): every TAP's IR is filled with ones (BYPASS), and a long
//!   pseudo-random pattern goes through DR. A TAP in BYPASS is one flip-flop, so TDO is the pattern delayed by
//!   the number of TAPs; any bit that doesn't come back is a bit lost on TDI, TCK or TDO. Needs nothing on
//!   the target, and doesn't change it (BYPASS is the one instruction every TAP has, and it does nothing).
//! - IDCODE: the chain's IDCODEs at this speed against the ones read at the slowest.
//! - A target pattern: words written and read back through the debug logic (the e200's SRAM through the
//!   OnCE, saved and restored around it; an Arm MEM-AP's TAR register; target RAM with `--ram`). This is the
//!   only check that covers the core side: on the MPC5606BK the loss at 9.4 MHz was a stored word, not a
//!   shift (see the session E OUTBOX, G6785).
//!
//! The clock the probe runs is never above the one asked (the F429 timed it, DORY-NEXT): [`jtag_actual_hz`]
//! gives it for JTAG, [`crate::doctor::actual_swclk`] for SWD.

use crate::dap::{Dap, Error, Transport};
use crate::jtag;
use serde::Serialize;

/// A command's clock: a fixed one, or `auto` (tck_cache.rs: the cached pick, checked, else a search). `auto`
/// searches fast (a binary search with cheap checks, then one full check at the pick: [`search`]);
/// `auto-thorough` runs the full upward sweep with repeats ([`sweep`]) when nothing usable is cached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Khz {
    Fixed(u32),
    Auto,
    AutoThorough,
}

impl Khz {
    pub fn is_auto(self) -> bool {
        matches!(self, Khz::Auto | Khz::AutoThorough)
    }
}

/// How a speed is searched for: the full sweep (every step upward, `repeats` times each, every check), or the
/// fast search (cheap checks in a binary search, the full checks only at the pick)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Sweep { repeats: u32 },
    Search,
}

/// The JTAG and e200 commands' clock when `--khz` isn't given: the cached auto (owner, 2026-11-30, Q8; it was a
/// fixed 1 MHz). A search on a target's first run (0.1-1.2 s on the bench), a quick check after that; `--khz N`
/// skips both. On an e200 chain without the OnCE (`dory bs`), [`START_KHZ`] instead.
pub const JTAG_DEFAULT: Khz = Khz::Auto;

/// The SWD commands' clock when `--khz` isn't given: the cached auto too (Q8). It was a fixed 18.75 MHz, then
/// a fixed 4 MHz, which is what doctor's step 7 still uses.
pub const SWD_DEFAULT: Khz = Khz::Auto;

/// The clock a JTAG connect starts at before `auto` has picked one
pub const START_KHZ: u32 = 1000;

/// SWD's fixed clock where a fixed one is needed (doctor's step 7)
pub const SWD_FIXED_KHZ: u32 = 4000;

/// Printed when finding the clock halted a running core (owner, 2026-11-30, Q8)
pub const HALT_NOTE: &str = "NOTE: Core halted for check, specify connect frequency with --khz to avoid this";

/// `--khz` as given: a number, `auto`, or the default
pub fn parse_khz(v: Option<&str>, default: Khz) -> Option<Khz> {
    match v {
        None => Some(default),
        Some("auto") => Some(Khz::Auto),
        Some("auto-thorough") => Some(Khz::AutoThorough),
        Some(k) => k.parse().ok().map(Khz::Fixed),
    }
}

/// The speeds tried, in kHz asked. On a 150 MHz Pico 2 these run at 250, 500, 987, 1974 kHz, 2.88, 3.75,
/// 4.69, 5.36, 7.5, 9.38, 12.5, 18.75 and 37.5 MHz (each a different divider).
pub const STEPS_KHZ: [u32; 13] = [250, 500, 1000, 2000, 3000, 4000, 5000, 6000, 8000, 10000, 15000, 20000, 40000];

/// The JTAG TCK the probe runs for a request of `hz`: DAP.c's clock_delay (half a period in CPU cycles,
/// less one), then jtag_pio.c's PIO divider (4 PIO cycles a bit)
pub fn jtag_actual_hz(clk_sys: u32, hz: u32) -> u32 {
    let half_max = clk_sys / 2; // MAX_SWJ_CLOCK(0): the fast clock, divider 1
    let div = if hz >= half_max {
        1
    } else {
        let delay = half_max.div_ceil(hz.max(1));
        let delay = if delay > 1 { delay - 1 } else { 1 };
        ((delay + 2) / 2).clamp(1, 65535)
    };
    clk_sys / (4 * div)
}

/// One check's outcome at one speed
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub check: &'static str,
    pub ok: bool,
    pub detail: String,
}

impl Outcome {
    pub fn ok(check: &'static str, detail: impl Into<String>) -> Self {
        Outcome { check, ok: true, detail: detail.into() }
    }
    pub fn bad(check: &'static str, detail: impl Into<String>) -> Self {
        Outcome { check, ok: false, detail: detail.into() }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Point {
    pub asked_khz: u32,
    pub actual_hz: u32,
    pub clean: bool,
    /// Every check of every repeat, in order (a failed repeat stops the point)
    pub outcomes: Vec<Outcome>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Sweep {
    pub points: Vec<Point>,
    pub repeats: u32,
    /// The highest speed clean at it and at every speed below it
    pub highest_clean_khz: Option<u32>,
    pub highest_clean_hz: Option<u32>,
    /// The fastest step whose real clock is at most half of the highest clean one's (the slowest step if
    /// none is); None when even the slowest step failed
    pub chosen_khz: Option<u32>,
    pub chosen_hz: Option<u32>,
}

impl Sweep {
    /// One line for a person: what was clean and what was picked
    pub fn summary(&self) -> String {
        let f = |hz: u32| if hz >= 1_000_000 { format!("{:.2} MHz", hz as f64 / 1e6) } else { format!("{} kHz", hz / 1000) };
        match (self.highest_clean_hz, self.chosen_khz, self.chosen_hz) {
            (Some(h), Some(k), Some(c)) => {
                let failed = self.points.iter().find(|p| !p.clean);
                let why = failed.map(|p| {
                    let o = p.outcomes.iter().find(|o| !o.ok).map(|o| format!("{}: {}", o.check, o.detail)).unwrap_or_default();
                    format!("; {} failed ({o})", f(p.actual_hz))
                });
                format!("highest clean {} over {} repeats{}; chose --khz {k} ({}, half or less)", f(h), self.repeats, why.unwrap_or_else(|| " (every step)".into()), f(c))
            }
            _ => {
                let o = self.points.first().and_then(|p| p.outcomes.iter().find(|o| !o.ok)).map(|o| format!("{}: {}", o.check, o.detail)).unwrap_or_default();
                format!("not clean even at the slowest step ({o})")
            }
        }
    }
}

/// Sweep `steps` upward: `at(khz)` sets the clock and runs every check once; each step runs `repeats`
/// times and the sweep stops at the first step with a failure. `actual(khz)` is the clock that request
/// really gives (for reporting and for halving).
pub fn sweep(steps: &[u32], repeats: u32, actual: impl Fn(u32) -> u32, mut at: impl FnMut(u32) -> Vec<Outcome>) -> Sweep {
    let mut points = vec![];
    for &k in steps {
        let mut p = Point { asked_khz: k, actual_hz: actual(k), clean: true, outcomes: vec![] };
        for _ in 0..repeats.max(1) {
            let o = at(k);
            if std::env::var_os("DORY_TRACE").is_some() {
                eprintln!("tck {k} kHz: {o:?}");
            }
            let bad = o.iter().any(|x| !x.ok);
            p.outcomes.extend(o);
            if bad {
                p.clean = false;
                break;
            }
        }
        let clean = p.clean;
        points.push(p);
        if !clean {
            break;
        }
    }
    let best = points.iter().take_while(|p| p.clean).last();
    let (highest_clean_khz, highest_clean_hz) = (best.map(|p| p.asked_khz), best.map(|p| p.actual_hz));
    let chosen = highest_clean_hz.map(|h| {
        steps.iter().copied().filter(|&k| actual(k) <= h / 2).last().unwrap_or(steps[0])
    });
    Sweep { points, repeats: repeats.max(1), highest_clean_khz, highest_clean_hz, chosen_khz: chosen, chosen_hz: chosen.map(&actual) }
}

/// The fast search (`--khz auto`): `at(khz, full)` sets the clock and runs the checks once, the cheap ones only
/// when `full` is false (BYPASS and IDCODE; DPIDR on SWD), all of them when true.
///
/// 1. The slowest step must pass the cheap checks, or nothing is chosen.
/// 2. A binary search over `steps` for the highest step whose cheap checks pass. This takes a speed that
///    passes to mean every slower one would, which is true of a wire: it only gets worse with speed.
/// 3. The full checks at that step. If they fail, a second binary search, full checks, below it: the e200's
///    OnCE loses SRAM words at speeds its BYPASS and IDCODE pass (G6785), and the pick has to be half of the
///    speed the full checks pass at, not of the cheap one (on the MPC5606BK, half of 12.5 MHz was 71% of the
///    SRAM path's 7.5 MHz limit, 2026-11-30).
/// 4. The pick is the fastest step at half that or less, as the sweep picks; the full checks run there once.
/// 5. If they fail, the limit is taken to be the step below the pick, and the pick is halved again (up to four
///    times).
///
/// About 5 cheap points and 2 full ones where both kinds of check agree; 5 cheap and 5 or 6 full where they
/// don't. The sweep runs 13 x 3. Every point is kept in `points`, in the order run.
pub fn search(steps: &[u32], actual: impl Fn(u32) -> u32, mut at: impl FnMut(u32, bool) -> Vec<Outcome>) -> Sweep {
    let mut points: Vec<Point> = vec![];
    let mut probe = |i: usize, full: bool, points: &mut Vec<Point>| -> bool {
        let k = steps[i];
        let o = at(k, full);
        if std::env::var_os("DORY_TRACE").is_some() {
            eprintln!("tck {k} kHz ({}): {o:?}", if full { "full" } else { "cheap" });
        }
        let clean = o.iter().all(|x| x.ok);
        points.push(Point { asked_khz: k, actual_hz: actual(k), clean, outcomes: o });
        clean
    };
    let none = |points: Vec<Point>| Sweep { points, repeats: 1, highest_clean_khz: None, highest_clean_hz: None, chosen_khz: None, chosen_hz: None };
    if steps.is_empty() || !probe(0, false, &mut points) {
        return none(points);
    }
    let (mut lo, mut hi) = (0usize, steps.len());
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if probe(mid, false, &mut points) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    // the full checks' limit: at the cheap one, or a binary search below it (the slowest step taken as clean:
    // the pick's own full check below says otherwise if it isn't)
    let mut highest = lo;
    if !probe(highest, true, &mut points) {
        let (mut flo, mut fhi) = (0usize, highest);
        while flo + 1 < fhi {
            let mid = (flo + fhi) / 2;
            if probe(mid, true, &mut points) {
                flo = mid;
            } else {
                fhi = mid;
            }
        }
        highest = flo;
    }
    for _ in 0..4 {
        let h = actual(steps[highest]);
        let c = (0..steps.len()).filter(|&i| actual(steps[i]) <= h / 2).last().unwrap_or(0);
        if probe(c, true, &mut points) {
            let (hk, ck) = (steps[highest], steps[c]);
            return Sweep { points, repeats: 1, highest_clean_khz: Some(hk), highest_clean_hz: Some(actual(hk)), chosen_khz: Some(ck), chosen_hz: Some(actual(ck)) };
        }
        if c == 0 {
            break;
        }
        highest = c - 1;
    }
    none(points)
}

/// [`sweep`] or [`search`], as `plan` says; `at(khz, full)` as for [`search`] (the sweep always asks full)
pub fn run(steps: &[u32], plan: Plan, actual: impl Fn(u32) -> u32, mut at: impl FnMut(u32, bool) -> Vec<Outcome>) -> Sweep {
    match plan {
        Plan::Sweep { repeats } => sweep(steps, repeats, actual, |k| at(k, true)),
        Plan::Search => search(steps, actual, at),
    }
}

/// A pseudo-random bit pattern (xorshift32), the same for the same seed
pub fn pattern(n: usize, seed: u32) -> Vec<bool> {
    let mut x = seed | 1;
    (0..n).map(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x & 1 != 0
    }).collect()
}

/// Pseudo-random words (the same generator)
pub fn pattern_words(n: usize, seed: u32) -> Vec<u32> {
    let mut x = seed | 1;
    (0..n).map(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    }).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Loop {
    /// TDO's delay against TDI in bits: the number of TAPs in BYPASS (None: no delay up to 32 matched)
    pub delay: Option<usize>,
    /// Bits that came back wrong at that delay
    pub errors: usize,
    pub bits: usize,
}

/// The BYPASS loopback, from Run-Test/Idle and back to it (no Test-Logic-Reset, so an e200's OnCE and a
/// halted core keep their state): `ir_bits` ones into the IR of the whole chain (more than its total IR
/// length), then `n` pattern bits and 32 zeros through DR, TDO kept. `expect` is the delay to score against
/// (from a run at a slow clock); without it the delay with the fewest errors is used.
pub fn bypass_loopback<T: Transport>(dap: &mut Dap<T>, n: usize, seed: u32, expect: Option<usize>) -> Result<Loop, Error> {
    jtag::shift(dap, true, &vec![true; 128])?;
    let p = pattern(n, seed);
    let mut tdi = p.clone();
    tdi.extend([false; 32]);
    let tdo = jtag::shift(dap, false, &tdi)?;
    let errs = |d: usize| (0..n).filter(|&i| tdo.get(i + d) != Some(&p[i])).count();
    let (delay, errors) = match expect {
        Some(d) => (Some(d), errs(d)),
        None => {
            let (d, e) = (0..=32).map(|d| (d, errs(d))).min_by_key(|x| x.1).unwrap();
            // a delay that matches less than 90% of the bits is no delay at all (TDO stuck, say)
            if e * 10 > n { (None, e) } else { (Some(d), e) }
        }
    };
    Ok(Loop { delay, errors, bits: n })
}

/// The BYPASS check as an [`Outcome`]
pub fn bypass_outcome(r: Result<Loop, Error>, expect: Option<usize>) -> Outcome {
    match r {
        Ok(l) if l.delay.is_some() && l.errors == 0 && (expect.is_none() || l.delay == expect) => {
            Outcome::ok("bypass", format!("{} bits back, {} TAP(s) in BYPASS", l.bits, l.delay.unwrap()))
        }
        Ok(l) => match l.delay {
            None => Outcome::bad("bypass", format!("TDO isn't TDI delayed ({} of {} bits wrong at best)", l.errors, l.bits)),
            Some(d) => Outcome::bad("bypass", format!("{} of {} bits wrong at a delay of {d}", l.errors, l.bits)),
        },
        Err(e) => Outcome::bad("bypass", e.to_string()),
    }
}

/// IDCODEs at this speed against `want` (read at the slowest)
pub fn idcode_outcome(got: Result<Vec<Option<u32>>, Error>, want: &[Option<u32>]) -> Outcome {
    let show = |v: &[Option<u32>]| v.iter().map(|i| i.map(|x| format!("{x:#010x}")).unwrap_or_else(|| "BYPASS".into())).collect::<Vec<_>>().join(" ");
    match got {
        Ok(g) if g == want => Outcome::ok("idcode", show(&g)),
        Ok(g) => Outcome::bad("idcode", format!("read {}, not {}", show(&g), show(want))),
        Err(e) => Outcome::bad("idcode", e.to_string()),
    }
}

/// Words written and read back: how many came back wrong
pub fn pattern_outcome(check: &'static str, wrote: &[u32], got: Result<Vec<u32>, Error>) -> Outcome {
    match got {
        Ok(g) => {
            let wrong: Vec<usize> = (0..wrote.len()).filter(|&i| g.get(i) != Some(&wrote[i])).collect();
            match wrong.first() {
                None => Outcome::ok(check, format!("{} words back", wrote.len())),
                Some(&i) => Outcome::bad(check, format!("{} of {} words wrong (word {i}: {:#010x}, expected {:#010x})", wrong.len(), wrote.len(), g.get(i).copied().unwrap_or(0), wrote[i])),
            }
        }
        Err(e) => Outcome::bad(check, e.to_string()),
    }
}

/// A JTAG chain with no target-side check: BYPASS loopback and IDCODEs. Starts with a Test-Logic-Reset
/// (an Arm chain: nothing to keep). `clk_sys` is the probe's, for the real clock. Leaves the clock at the
/// chosen speed (or the slowest step if nothing was clean).
pub fn sweep_jtag_chain<T: Transport>(dap: &mut Dap<T>, clk_sys: u32, steps: &[u32], repeats: u32, bits: usize) -> Result<Sweep, Error> {
    sweep_jtag_chain_from(dap, clk_sys, steps[0], steps, repeats, bits)
}

/// As [`sweep_jtag_chain`], the reference (IDCODEs, the TAP count) read at `slow_khz`, not the first step
pub fn sweep_jtag_chain_from<T: Transport>(dap: &mut Dap<T>, clk_sys: u32, slow_khz: u32, steps: &[u32], repeats: u32, bits: usize) -> Result<Sweep, Error> {
    jtag_chain_plan(dap, clk_sys, slow_khz, steps, Plan::Sweep { repeats }, bits)
}

/// The JTAG chain's checks under either plan; the cheap ones are the same two, with 1024 bits through BYPASS.
/// The wire-error step-down (dap.rs) is off while it runs: a sweep is the one place errors are the answer.
pub fn jtag_chain_plan<T: Transport>(dap: &mut Dap<T>, clk_sys: u32, slow_khz: u32, steps: &[u32], plan: Plan, bits: usize) -> Result<Sweep, Error> {
    let was = std::mem::replace(&mut dap.wire_retry, false);
    let r = jtag_chain_plan_inner(dap, clk_sys, slow_khz, steps, plan, bits);
    dap.wire_retry = was;
    r
}

fn jtag_chain_plan_inner<T: Transport>(dap: &mut Dap<T>, clk_sys: u32, slow_khz: u32, steps: &[u32], plan: Plan, bits: usize) -> Result<Sweep, Error> {
    dap.swj_clock(slow_khz * 1000)?;
    jtag::reset_to_idle(dap)?;
    let want: Vec<Option<u32>> = jtag::scan_chain(dap)?.taps.iter().map(|t| t.idcode).collect();
    let expect = bypass_loopback(dap, bits, 1, None)?.delay;
    let mut seed = 2;
    let s = run(steps, plan, |k| jtag_actual_hz(clk_sys, k * 1000), |k, full| {
        seed += 1;
        if let Err(e) = dap.swj_clock(k * 1000) {
            return vec![Outcome::bad("clock", e.to_string())];
        }
        let n = if full { bits } else { bits.min(1024) };
        let b = bypass_outcome(bypass_loopback(dap, n, seed, expect), expect);
        let i = idcode_outcome(jtag::scan_chain(dap).map(|c| c.taps.iter().map(|t| t.idcode).collect()), &want);
        vec![b, i]
    });
    dap.swj_clock(s.chosen_khz.unwrap_or(steps[0]) * 1000)?;
    jtag::reset_to_idle(dap)?;
    Ok(s)
}

/// SWD: the DPIDR (a line reset and a read, which has parity) and the MEM-AP's TAR written and read back
/// with 16 patterns; with `ram`, also `words` words written to target RAM and read back (saved and put
/// back after; the core is not halted, so pick RAM nothing else writes). Leaves the clock at the chosen speed.
pub fn sweep_swd<T: Transport>(dap: &mut Dap<T>, clk_sys: u32, steps: &[u32], repeats: u32, ram: Option<(u32, usize)>) -> Result<Sweep, Error> {
    sweep_swd_from(dap, clk_sys, steps[0], steps, repeats, ram)
}

/// As [`sweep_swd`], the reference read at `slow_khz`
pub fn sweep_swd_from<T: Transport>(dap: &mut Dap<T>, clk_sys: u32, slow_khz: u32, steps: &[u32], repeats: u32, ram: Option<(u32, usize)>) -> Result<Sweep, Error> {
    swd_plan(dap, clk_sys, slow_khz, steps, Plan::Sweep { repeats }, ram)
}

/// SWD's checks under either plan; the cheap one is the DPIDR alone. The step-down is off while it runs.
pub fn swd_plan<T: Transport>(dap: &mut Dap<T>, clk_sys: u32, slow_khz: u32, steps: &[u32], plan: Plan, ram: Option<(u32, usize)>) -> Result<Sweep, Error> {
    let was = std::mem::replace(&mut dap.wire_retry, false);
    let r = swd_plan_inner(dap, clk_sys, slow_khz, steps, plan, ram);
    dap.wire_retry = was;
    r
}

fn swd_plan_inner<T: Transport>(dap: &mut Dap<T>, clk_sys: u32, slow_khz: u32, steps: &[u32], plan: Plan, ram: Option<(u32, usize)>) -> Result<Sweep, Error> {
    use crate::dap::Access;
    dap.swj_clock(slow_khz * 1000)?;
    let dpidr = crate::adi::scan_swd(dap)?.dpidr.raw;
    let saved = match ram {
        Some((a, n)) => Some(crate::cortexm::read_words(dap, a, n)?),
        None => None,
    };
    let mut seed = 2;
    let s = run(steps, plan, |k| crate::doctor::actual_swclk(clk_sys, k * 1000), |k, full| {
        seed += 1;
        if let Err(e) = dap.swj_clock(k * 1000) {
            return vec![Outcome::bad("clock", e.to_string())];
        }
        let mut v = vec![];
        match crate::adi::scan_swd(dap) {
            Ok(s) if s.dpidr.raw == dpidr => v.push(Outcome::ok("dpidr", format!("{dpidr:#010x}"))),
            Ok(s) => v.push(Outcome::bad("dpidr", format!("{:#010x}, not {dpidr:#010x}", s.dpidr.raw))),
            Err(e) => {
                v.push(Outcome::bad("dpidr", e.to_string()));
                return v;
            }
        }
        if !full {
            return v;
        }
        // four patterns a DAP_Transfer: 32 bytes asked, 19 answered. The probe's packet is 64 bytes, and one
        // transfer of all 16 (104 bytes) left today's firmware's CMSIS-DAP side hung until a reflash (G6787)
        let pats = pattern_words(16, seed);
        let got = (|| -> Result<Vec<u32>, Error> {
            let mut got = vec![];
            for four in pats.chunks(4) {
                let mut acc = vec![Access::DpWrite(0x8, 0)];
                for &p in four {
                    acc.push(Access::ApWrite(0x4, p));
                    acc.push(Access::ApRead(0x4));
                }
                got.extend(dap.transfer(&acc)?);
            }
            Ok(got)
        })();
        v.push(pattern_outcome("tar", &pats, got));
        if let Some((a, n)) = ram {
            let w = pattern_words(n, seed ^ 0x5A5A);
            let got = crate::cortexm::write_words(dap, a, &w).and_then(|_| crate::cortexm::read_words(dap, a, n));
            v.push(pattern_outcome("ram", &w, got));
        }
        v
    });
    dap.swj_clock(slow_khz * 1000)?;
    crate::adi::scan_swd(dap)?;
    if let (Some((a, _)), Some(w)) = (ram, saved) {
        crate::cortexm::write_words(dap, a, &w)?;
        if crate::cortexm::read_words(dap, a, w.len())? != w {
            return Err(Error::Transport(format!("the RAM at {a:#010x} didn't read back as it was after the scan")));
        }
    }
    dap.swj_clock(s.chosen_khz.unwrap_or(steps[0]) * 1000)?;
    crate::adi::scan_swd(dap)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jtag_clock_matches_the_firmware() {
        // jtag_pio.c's comment and the F429's timer (DORY-NEXT): 20 MHz -> 18.75, 10 -> 9.375, 1 -> 986.8 kHz
        let s = 150_000_000;
        assert_eq!(jtag_actual_hz(s, 20_000_000), 18_750_000);
        assert_eq!(jtag_actual_hz(s, 10_000_000), 9_375_000);
        assert_eq!(jtag_actual_hz(s, 12_000_000), 9_375_000, "the 12 MHz of session E was 9.375 MHz");
        assert_eq!(jtag_actual_hz(s, 8_000_000), 7_500_000);
        assert_eq!(jtag_actual_hz(s, 4_000_000), 3_750_000);
        assert_eq!(jtag_actual_hz(s, 1_000_000), 986_842);
        assert_eq!(jtag_actual_hz(s, 40_000_000), 37_500_000);
        for k in STEPS_KHZ {
            assert!(jtag_actual_hz(s, k * 1000) <= k * 1000, "{k} kHz asked runs faster");
        }
        let mut a: Vec<u32> = STEPS_KHZ.iter().map(|k| jtag_actual_hz(s, k * 1000)).collect();
        a.dedup();
        assert_eq!(a.len(), STEPS_KHZ.len(), "every step a different divider");
    }

    #[test]
    fn sweep_takes_half_the_highest_clean_speed() {
        let act = |k: u32| jtag_actual_hz(150_000_000, k * 1000);
        // clean up to 8000 (7.5 MHz), fails at 10000: half of 7.5 MHz is 3.75 MHz: 4000 asked
        let s = sweep(&STEPS_KHZ, 3, act, |k| vec![if k <= 8000 { Outcome::ok("x", "") } else { Outcome::bad("x", "lost") }]);
        assert_eq!(s.highest_clean_khz, Some(8000));
        assert_eq!(s.chosen_khz, Some(4000));
        assert_eq!(s.chosen_hz, Some(3_750_000));
        assert_eq!(s.points.len(), 10, "stops at the first failing step");
        assert!(s.summary().contains("chose --khz 4000"), "{}", s.summary());
        // a failure on the second repeat counts
        let mut n = 0;
        let s = sweep(&STEPS_KHZ, 3, act, |k| {
            n += 1;
            vec![if k == 2000 && n % 3 == 2 { Outcome::bad("x", "once") } else { Outcome::ok("x", "") }]
        });
        assert_eq!(s.highest_clean_khz, Some(1000));
        assert_eq!(s.chosen_khz, Some(250), "half of 987 kHz is under 500 kHz");
        // nothing clean
        let s = sweep(&STEPS_KHZ, 3, act, |_| vec![Outcome::bad("x", "no target")]);
        assert_eq!(s.chosen_khz, None);
        assert!(s.summary().contains("not clean"));
        // everything clean: half of 37.5 MHz is 18.75 MHz
        let s = sweep(&STEPS_KHZ, 2, act, |_| vec![Outcome::ok("x", "")]);
        assert_eq!(s.chosen_khz, Some(20000));
    }

    #[test]
    fn bypass_loopback_finds_the_chain_and_counts_lost_bits() {
        use crate::fake::FakeProbe;
        // the fake boundary-scan chain: TAPs in BYPASS delay by one bit each
        let mut d = Dap::new(FakeProbe::stm32f4_like());
        d.connect(crate::dap::Port::Jtag).unwrap();
        jtag::reset_to_idle(&mut d).unwrap();
        let l = bypass_loopback(&mut d, 4096, 7, None).unwrap();
        assert_eq!(l, Loop { delay: Some(2), errors: 0, bits: 4096 });
        assert!(bypass_outcome(Ok(l), Some(2)).ok);
        // the same chain scored against a wrong delay fails, and so does a stuck TDO
        assert!(!bypass_outcome(Ok(Loop { delay: Some(1), errors: 2000, bits: 4096 }), Some(2)).ok);
        let mut d = Dap::new(FakeProbe::stm32f4_like());
        d.transport.stuck_tdo = Some(true);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let l = bypass_loopback(&mut d, 1024, 7, None).unwrap();
        assert_eq!(l.delay, None);
        assert!(!bypass_outcome(Ok(l), None).ok);
    }

    #[test]
    fn the_swd_sweep_fits_the_probes_64_byte_packet() {
        use crate::fake::FakeProbe;
        let mut d = Dap::new(FakeProbe::stm32f4_like());
        d.connect(crate::dap::Port::Swd).unwrap();
        let s = sweep_swd(&mut d, 150_000_000, &STEPS_KHZ[..3], 2, None).unwrap();
        assert!(s.points.iter().all(|p| p.outcomes.iter().any(|o| o.check == "tar")), "{s:?}");
        let big = d.transport.log.iter().map(|r| r.len()).max().unwrap();
        assert!(big <= 64, "a request of {big} bytes: the probe's packet is 64");
    }

    #[test]
    fn bit_loss_in_the_wire_is_caught() {
        use crate::fake::FakeProbe;
        // drop one TDO bit in 1000 above a "speed": the sweep stops there
        let mut d = Dap::new(FakeProbe::stm32f4_like());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let s = sweep_jtag_chain(&mut d, 150_000_000, &STEPS_KHZ, 3, 4096).unwrap();
        assert_eq!(s.highest_clean_khz, Some(40000), "a clean fake is clean everywhere");
        let mut d = Dap::new(FakeProbe::stm32f4_like());
        d.connect(crate::dap::Port::Jtag).unwrap();
        d.transport.flip_tdo_above_hz = Some((5_000_000, 1000));
        let s = sweep_jtag_chain(&mut d, 150_000_000, &STEPS_KHZ, 3, 4096).unwrap();
        assert_eq!(s.highest_clean_khz, Some(5000));
        assert_eq!(s.chosen_khz, Some(2000));
        let bad = s.points.last().unwrap();
        assert!(!bad.clean && bad.outcomes.iter().any(|o| o.check == "bypass" && !o.ok), "{bad:?}");
    }

    #[test]
    fn the_search_picks_as_the_sweep_does_in_fewer_points() {
        let actual = |k: u32| k * 1000;
        for clean_to in [250u32, 1000, 4000, 8000, 15000, 40000] {
            let check = |k: u32| vec![if k <= clean_to { Outcome::ok("bypass", "") } else { Outcome::bad("bypass", "") }];
            let sw = sweep(&STEPS_KHZ, 1, actual, check);
            let se = search(&STEPS_KHZ, actual, |k, _| check(k));
            assert_eq!(se.chosen_khz, sw.chosen_khz, "clean to {clean_to}");
            assert_eq!(se.highest_clean_khz, sw.highest_clean_khz, "clean to {clean_to}");
            assert!(se.points.len() <= 7, "clean to {clean_to}: {} points (the sweep: 13 x 3)", se.points.len());
        }
        // nothing clean
        let se = search(&STEPS_KHZ, actual, |_, _| vec![Outcome::bad("bypass", "")]);
        assert_eq!((se.chosen_khz, se.points.len()), (None, 1));
    }

    #[test]
    fn a_full_check_failing_at_the_pick_lowers_the_limit_and_halves_again() {
        // the e200 case (G6785): BYPASS and IDCODE clean to 20 MHz, the SRAM stores only to 5 MHz
        let actual = |k: u32| k * 1000;
        let s = search(&STEPS_KHZ, actual, |k, full| {
            let cheap = k <= 20000;
            let stores = !full || k <= 5000;
            vec![if cheap && stores { Outcome::ok("x", "") } else { Outcome::bad(if cheap { "sram" } else { "bypass" }, "") }]
        });
        // cheap limit 20000, which fails full; the full search below finds 5000; half is 2500, so 2000: the
        // sweep's pick, from its own limit
        assert_eq!(s.chosen_khz, Some(2000), "{:?}", s.points.iter().map(|p| (p.asked_khz, p.clean)).collect::<Vec<_>>());
        assert_eq!(s.highest_clean_khz, Some(5000));
        let sw = sweep(&STEPS_KHZ, 1, actual, |k| vec![if k <= 5000 { Outcome::ok("x", "") } else { Outcome::bad("sram", "") }]);
        assert_eq!((s.chosen_khz, s.highest_clean_khz), (sw.chosen_khz, sw.highest_clean_khz));
        assert!(s.points.len() <= 12, "{} points", s.points.len());
    }

    #[test]
    fn the_search_runs_on_the_fake_chain_and_swd() {
        let mut d = Dap::new(crate::fake::FakeProbe::stm32f4_like());
        d.connect(crate::dap::Port::Jtag).unwrap();
        d.transport.flip_tdo_above_hz = Some((4_000_000, 97));
        let s = jtag_chain_plan(&mut d, 150_000_000, STEPS_KHZ[0], &STEPS_KHZ, Plan::Search, 4096).unwrap();
        let sw = sweep_jtag_chain(&mut d, 150_000_000, &STEPS_KHZ, 3, 4096).unwrap();
        assert_eq!(s.chosen_khz, sw.chosen_khz);
        assert!(s.points.len() <= 7, "{} points", s.points.len());
        assert!(d.wire_retry, "the step-down is back on after the search");
    }
}
