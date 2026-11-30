//! `dory tck-scan`: find a debug clock that doesn't lose bits (dory_probe::tck): the fast search by default,
//! the full sweep with `--thorough`. Every command's default clock is `auto`, the same search (cached per target);
//! `--khz N` is a fixed clock, `--khz auto-thorough` the sweep.

use dory_probe::dap::{Dap, Port};
use dory_probe::e200::Once;
use dory_probe::e200_debug as dbg;
use dory_probe::e200_fast::EngineJtag;
use dory_probe::tck::{self, Sweep};
use dory_probe::usb::{DoryIface, UsbProbe};
use std::process::exit;
use std::time::Duration;

pub const USAGE: &str = "       dory tck-cache [clear]   (what --khz auto has kept for this probe: in its RAM, or a host file
          with older firmware; clear forgets it)
       dory tck-scan [--swd [--ram ADDR:WORDS]] [--ram ADDR:WORDS (e200)] [--thorough [--repeats N]] [--bits N] [--probe SERIAL] [--json]
         (finds the highest clean clock and picks half of it. By default a binary search over the 13 steps
          from 250 kHz with the cheap checks, then the full checks once at the pick (a few seconds);
          --thorough sweeps every step upward, every check, N repeats (3), stopping at the first failure.
          Cheap: BYPASS loopback + IDCODE (JTAG), DPIDR (SWD). Full adds, on an e200, SRAM words through the
          OnCE (saved and put back); on SWD the MEM-AP's TAR written and read back, target RAM with --ram.
          `--khz auto` on a command reuses the clock found for the same target ID after a quick check at it
          (--rescan: search again; auto-thorough: sweep), and says which. It is every command's default;
          --khz N runs a fixed clock and skips it)";

/// What `--khz auto` used: a line on stderr, or with `--json` a JSON line {"tck": ...} on stderr
/// What `--khz auto` used: a line on stderr, or with `--json` a JSON line {"tck": ...} on stderr; and the owner's
/// NOTE when finding it halted a running core (`halted_core` in the JSON)
pub fn report(c: &dory_probe::tck_cache::Choice, json: bool) {
    if json {
        eprintln!("{}", serde_json::json!({ "tck": c }));
    } else {
        eprintln!("{}", c.line());
        if c.halted_core {
            eprintln!("{}", dory_probe::tck::HALT_NOTE);
        }
    }
}

/// `dory tck-cache [clear]`
pub fn run_cache(args: &[String]) {
    use dory_probe::tck_cache::{describe, Where};
    let mut d = DoryIface::open(value(args, "--probe")).unwrap_or_else(|e| die(e));
    let mut w = Where::for_probe(&mut d).unwrap_or_else(|e| die(e));
    if args.get(1).map(String::as_str) == Some("clear") {
        w.clear(Some(&mut d)).unwrap_or_else(|e| die(e));
        println!("cleared ({})", w.name());
        return;
    }
    let b = w.get(Some(&mut d)).unwrap_or_else(|e| die(e));
    if flag(args, "--json") {
        println!("{}", serde_json::json!({"store": w.name(), "record": b.as_deref().map(|x| x.iter().map(|v| format!("{v:02x}")).collect::<String>()), "text": describe(b.as_deref())}));
    } else {
        println!("{} ({})", describe(b.as_deref()), w.name());
    }
}

fn flag(args: &[String], f: &str) -> bool {
    args.iter().any(|a| a == f)
}

fn value<'a>(args: &'a [String], f: &str) -> Option<&'a str> {
    args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn die(e: impl std::fmt::Display) -> ! {
    eprintln!("dory tck-scan: {e}");
    exit(1)
}

fn ram(args: &[String]) -> Option<(u32, usize)> {
    value(args, "--ram").map(|r| {
        let (a, n) = r.split_once(':').unwrap_or((r, "256"));
        let a = u32::from_str_radix(a.trim_start_matches("0x"), 16).unwrap_or_else(|_| die(format!("--ram {r}: ADDR is hex")));
        (a, n.parse().unwrap_or_else(|_| die(format!("--ram {r}: WORDS is decimal"))))
    })
}

/// A table of the sweep for a person
pub fn print(s: &Sweep, what: &str) {
    println!("{what}:");
    for p in &s.points {
        let bad = p.outcomes.iter().find(|o| !o.ok);
        let checks: Vec<&str> = {
            let mut c: Vec<&str> = p.outcomes.iter().map(|o| o.check).collect();
            c.dedup();
            c.sort();
            c.dedup();
            c
        };
        println!("  {:>6} kHz asked, {:>9.1} kHz run: {}", p.asked_khz, p.actual_hz as f64 / 1000.0, match bad {
            None => format!("clean ({})", checks.join(", ")),
            Some(o) => format!("FAIL {}: {}", o.check, o.detail),
        });
    }
    println!("{}", s.summary());
}

pub fn run(args: &[String]) {
    let serial = value(args, "--probe");
    let repeats: u32 = value(args, "--repeats").and_then(|x| x.parse().ok()).unwrap_or(3);
    let plan = if flag(args, "--thorough") { tck::Plan::Sweep { repeats } } else { tck::Plan::Search };
    let how = match plan {
        tck::Plan::Sweep { repeats } => format!("swept, {repeats} repeat(s) a step"),
        tck::Plan::Search => "searched: cheap checks, full at the pick".to_string(),
    };
    let t0 = std::time::Instant::now();
    let bits: usize = value(args, "--bits").and_then(|x| x.parse().ok()).unwrap_or(8192);
    let json = flag(args, "--json");
    let mut iface = DoryIface::open(serial).unwrap_or_else(|e| die(e));
    // a script left running by an earlier host would share the wire
    let _ = iface.request(&[0x02]);
    std::thread::sleep(Duration::from_millis(50));
    while iface.recv(Duration::from_millis(100)).is_ok() {}
    let sys = dory_probe::doctor::clk_sys(&mut iface).unwrap_or_else(|e| die(e));
    let mut dap = Dap::new(UsbProbe::open(serial).unwrap_or_else(|e| die(e)));
    let _ = dap.disconnect();
    let (s, what) = if flag(args, "--swd") {
        dap.connect(Port::Swd).unwrap_or_else(|e| die(e));
        let mut w = dory_probe::tck_cache::Where::for_probe(&mut iface).unwrap_or_else(|e| die(e));
        let id = dory_probe::tck_cache::SwdTarget { dap: &mut dap, clk_sys: sys, dory: None }.id().unwrap_or_else(|e| die(e));
        let s = tck::swd_plan(&mut dap, sys, tck::STEPS_KHZ[0], &tck::STEPS_KHZ, plan, ram(args)).unwrap_or_else(|e| die(e));
        let _ = dory_probe::tck_cache::store_sweep(&mut w, Some(&mut iface), dory_probe::tck_cache::Kind::Swd, &id, &s);
        let _ = dap.disconnect();
        (s, "SWD (DPIDR, TAR patterns".to_string() + if ram(args).is_some() { ", RAM)" } else { ")" })
    } else {
        dap.connect(Port::Jtag).unwrap_or_else(|e| die(e));
        dap.swj_clock(tck::STEPS_KHZ[0] * 1000).unwrap_or_else(|e| die(e));
        // an Arm SWJ-DP left in SWD answers JTAG only after the switch sequence (TMS only, ends in Test-Logic-Reset)
        dap.jtag_from_swd().unwrap_or_else(|e| die(e));
        let chain = dory_probe::jtag::scan_chain(&mut dap).unwrap_or_else(|e| die(e));
        if chain.tdo_stuck_low {
            die("TDO reads all zeros: the board is unpowered, or TDO isn't connected");
        }
        if chain.taps.iter().any(|t| t.idcode.is_some_and(dory_probe::jtag::is_e200)) {
            let jtagc = chain.taps.iter().find_map(|t| t.idcode).unwrap_or(0);
            let j = EngineJtag { dap, runner: iface, off: false };
            let o = Once::attach(j, false).unwrap_or_else(|e| die(e));
            let r = ram(args).unwrap_or(dbg::TCK_RAM);
            let mut t = dbg::E200Target { o: Some(o), clk_sys: sys, idcode: jtagc, halted_running: false };
            let id = t.id(jtagc).unwrap_or_else(|e| die(e));
            let mut o = t.o.take().unwrap();
            let mut w = dory_probe::tck_cache::Where::for_probe(&mut o.j.runner).unwrap_or_else(|e| die(e));
            let (s, mut o) = dbg::tck_plan(o, sys, tck::STEPS_KHZ[0], &tck::STEPS_KHZ, plan, bits, r).unwrap_or_else(|e| die(e));
            let _ = dory_probe::tck_cache::store_sweep(&mut w, Some(&mut o.j.runner), dory_probe::tck_cache::Kind::E200, &id, &s);
            let _ = o.release();
            (s, format!("JTAG, e200 (BYPASS {bits} bits, IDCODE, SRAM {} words at {:#010x})", r.1, r.0))
        } else {
            let mut w = dory_probe::tck_cache::Where::for_probe(&mut iface).unwrap_or_else(|e| die(e));
            let id = dory_probe::tck_cache::JtagChain { dap: &mut dap, clk_sys: sys, dory: None }.id().unwrap_or_else(|e| die(e));
            let s = tck::jtag_chain_plan(&mut dap, sys, tck::STEPS_KHZ[0], &tck::STEPS_KHZ, plan, bits).unwrap_or_else(|e| die(e));
            let _ = dory_probe::tck_cache::store_sweep(&mut w, Some(&mut iface), dory_probe::tck_cache::Kind::ArmJtag, &id, &s);
            let _ = dap.disconnect();
            (s, format!("JTAG, {} TAP(s) (BYPASS {bits} bits, IDCODE; no target-side check)", chain.taps.len()))
        }
    };
    let secs = t0.elapsed().as_secs_f64();
    let what = format!("{what}, {how}");
    if json {
        println!("{}", serde_json::json!({"what": what, "sweep": s, "seconds": secs}));
    } else {
        print(&s, &what);
        println!("took {secs:.1} s");
    }
    if s.chosen_khz.is_none() {
        exit(1)
    }
}
