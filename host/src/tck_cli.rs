//! `dory tck-scan`: find a debug clock that doesn't lose bits (dory_probe::tck): the fast search by default, the full
//! sweep with `--thorough`. Every command's default clock is `auto`, the same search (cached per target); `--khz N`
//! is a fixed clock, `--khz auto-thorough` the sweep.

use crate::cli::{Ctx, Fail};
use dory_probe::dap::Port;
use dory_probe::e200::Once;
use dory_probe::e200_debug as dbg;
use dory_probe::e200_fast::EngineJtag;
use dory_probe::tck::{self, Sweep};

/// What `--khz auto` used: a line on stderr (and the owner's NOTE when finding it halted a running core), or with
/// `--json` the result's `tck` field and `tck_khz`, the NOTE as a warning
pub fn report(ctx: &mut Ctx, c: &dory_probe::tck_cache::Choice) {
    ctx.tck_khz = Some(c.khz);
    ctx.put("tck", c);
    ctx.note(c.line());
    if c.halted_core {
        ctx.warn(tck::HALT_NOTE);
    }
}

/// The clock this session picked earlier, used with no check (dory serve)
pub fn kept(ctx: &mut Ctx, khz: u32) {
    ctx.tck_khz = Some(khz);
    ctx.put("tck", serde_json::json!({"khz": khz, "source": "session"}));
}

/// `dory tck-cache`
pub fn cache(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::tck_cache::{describe, Where};
    let mut d = ctx.bench.link()?;
    let mut w = Where::for_probe(&mut *d)?;
    let b = w.get(Some(&mut d))?;
    ctx.say(format!("{} ({})", describe(b.as_deref()), w.name()));
    ctx.put("store", w.name());
    ctx.put("record", b.as_deref().map(|x| x.iter().map(|v| format!("{v:02x}")).collect::<String>()));
    ctx.put("text", describe(b.as_deref()));
    Ok(())
}

/// `dory tck-cache clear`
pub fn cache_clear(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::tck_cache::Where;
    let mut d = ctx.bench.link()?;
    let mut w = Where::for_probe(&mut *d)?;
    w.clear(Some(&mut d))?;
    ctx.say(format!("cleared ({})", w.name()));
    ctx.put("store", w.name());
    Ok(())
}

/// A table of the sweep for a person
pub fn print(ctx: &Ctx, s: &Sweep, what: &str) {
    ctx.say(format!("{what}:"));
    for p in &s.points {
        let bad = p.outcomes.iter().find(|o| !o.ok);
        let checks: Vec<&str> = {
            let mut c: Vec<&str> = p.outcomes.iter().map(|o| o.check).collect();
            c.sort();
            c.dedup();
            c
        };
        ctx.say(format!(
            "  {:>6} kHz asked, {:>9.1} kHz run: {}",
            p.asked_khz,
            p.actual_hz as f64 / 1000.0,
            match bad {
                None => format!("clean ({})", checks.join(", ")),
                Some(o) => format!("FAIL {}: {}", o.check, o.detail),
            }
        ));
    }
    ctx.say(s.summary());
}

pub fn scan(ctx: &mut Ctx) -> Result<(), Fail> {
    let repeats = ctx.num_or("--repeats", 3);
    if ctx.has("--repeats") && !ctx.flag("--thorough") {
        return Err(Fail::usage("--repeats is for --thorough"));
    }
    let plan = if ctx.flag("--thorough") { tck::Plan::Sweep { repeats } } else { tck::Plan::Search };
    let how = match plan {
        tck::Plan::Sweep { repeats } => format!("swept, {repeats} repeat(s) a step"),
        tck::Plan::Search => "searched: cheap checks, full at the pick".to_string(),
    };
    let ram = match ctx.get("--ram") {
        Some(r) => Some(match r.split_once(':') {
            Some(_) => crate::cli::pair(r, "ADDR:WORDS").map(|(a, n)| (a, n as usize))?,
            None => (crate::cli::addr(r).map_err(Fail::usage)?, 256),
        }),
        None => None,
    };
    let t0 = crate::clock::Instant::now();
    let bits = ctx.num_or("--bits", 8192) as usize;
    let mut iface = ctx.bench.link()?;
    // a script left running by an earlier host would share the wire
    let _ = crate::base_cli::flush(&mut *iface);
    let sys = dory_probe::doctor::clk_sys(&mut *iface)?;
    let mut dap = ctx.bench.dap()?;
    let _ = dap.disconnect();
    let (s, what) = if ctx.flag("--swd") {
        dap.connect(Port::Swd)?;
        let mut w = dory_probe::tck_cache::Where::for_probe(&mut *iface)?;
        let id = dory_probe::tck_cache::SwdTarget { dap: &mut dap, clk_sys: sys, dory: None }.id()?;
        let s = tck::swd_plan(&mut dap, sys, tck::STEPS_KHZ[0], &tck::STEPS_KHZ, plan, ram)?;
        let _ = dory_probe::tck_cache::store_sweep(&mut w, Some(&mut iface), dory_probe::tck_cache::Kind::Swd, &id, &s);
        let _ = dap.disconnect();
        (s, "SWD (DPIDR, TAR patterns".to_string() + if ram.is_some() { ", RAM)" } else { ")" })
    } else {
        dap.connect(Port::Jtag)?;
        dap.swj_clock(tck::STEPS_KHZ[0] * 1000)?;
        // an Arm SWJ-DP left in SWD answers JTAG only after the switch sequence (TMS only, ends in Test-Logic-Reset)
        dap.jtag_from_swd()?;
        let chain = dory_probe::jtag::scan_chain(&mut dap)?;
        if chain.tdo_stuck_low {
            return Err(Fail::new("no_target", "TDO reads all zeros: the board is unpowered, or TDO isn't connected"));
        }
        if chain.taps.iter().any(|t| t.idcode.is_some_and(dory_probe::jtag::is_e200)) {
            let jtagc = chain.taps.iter().find_map(|t| t.idcode).unwrap_or(0);
            let j = EngineJtag { dap, runner: iface, off: false };
            let o = Once::attach(j, false)?;
            let r = ram.unwrap_or(dbg::TCK_RAM);
            let mut t = dbg::E200Target { o: Some(o), clk_sys: sys, idcode: jtagc, halted_running: false };
            let id = t.id(jtagc)?;
            let mut o = t.o.take().unwrap();
            let mut w = dory_probe::tck_cache::Where::for_probe(&mut *o.j.runner)?;
            let (s, mut o) = dbg::tck_plan(o, sys, tck::STEPS_KHZ[0], &tck::STEPS_KHZ, plan, bits, r)?;
            let _ = dory_probe::tck_cache::store_sweep(&mut w, Some(&mut o.j.runner), dory_probe::tck_cache::Kind::E200, &id, &s);
            let _ = o.release();
            (s, format!("JTAG, e200 (BYPASS {bits} bits, IDCODE, SRAM {} words at {:#010x})", r.1, r.0))
        } else {
            let mut w = dory_probe::tck_cache::Where::for_probe(&mut *iface)?;
            let id = dory_probe::tck_cache::JtagChain { dap: &mut dap, clk_sys: sys, dory: None }.id()?;
            let s = tck::jtag_chain_plan(&mut dap, sys, tck::STEPS_KHZ[0], &tck::STEPS_KHZ, plan, bits)?;
            let _ = dory_probe::tck_cache::store_sweep(&mut w, Some(&mut iface), dory_probe::tck_cache::Kind::ArmJtag, &id, &s);
            let _ = dap.disconnect();
            (s, format!("JTAG, {} TAP(s) (BYPASS {bits} bits, IDCODE; no target-side check)", chain.taps.len()))
        }
    };
    let secs = t0.elapsed().as_secs_f64();
    let what = format!("{what}, {how}");
    print(ctx, &s, &what);
    ctx.say(format!("took {secs:.1} s"));
    ctx.tck_khz = s.chosen_khz;
    ctx.put("what", &what);
    ctx.put("sweep", &s);
    ctx.put("seconds", secs);
    if s.chosen_khz.is_none() {
        return Err(Fail::new("wire_error", format!("no clean clock: {}", s.summary())));
    }
    Ok(())
}
