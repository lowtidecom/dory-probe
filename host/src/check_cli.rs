//! `dory check [--list F [--walk] [--against GOOD.json]] [--bsdl F | --map M.json] [--target K] [--samples N] [--syms F]
//! [--json]`: a board's quick status with no test written (dulse-design docs/144 §144.7), model-free: only what the
//! probe and the `dory bs` target adapter (src/bscan/target.rs) find; part-specific reads stay in `dulsec debug
//! survey`. In order, each stage only if the one before it got through:
//!
//! 1. the wire: `dory scan` (the JTAG chain, and the SWD DP and APs unless the chain is an e200's);
//! 2. the survey, read only, the core left as found (src/check.rs): a Cortex-M over SWD. An e200 chain (the
//!    MPC5606B adapter) has no SWD, and stages 3 and 4 go through its adapter over JTAG instead;
//! 3. with `--list` (from `dulsec debug pins`, or `dory bs list`): the pull pass, the core halted and every register
//!    put back; `--walk` adds the walking test, `--against` the known-good diff. On a Cortex-M over SWD on the probe's
//!    engine, resumed after if it was running; on the e200 through the adapter, which resets into debug first and
//!    resets the part to run at the end;
//! 4. the boundary-scan TAP through the adapter (picked from the IDCODEs, `--target` overrides): its IDCODE and the
//!    boundary register's length, against `--bsdl`/`--map` when given. On a Cortex-M it needs `--bsdl` (the adapter's
//!    opcodes); the MPC5606B adapter has its own.

use crate::bscan_cli;
use crate::{connect, die, flag, syms, usage, value};
use dory_probe::bscan::target::{CpuRunner, Kind};
use dory_probe::dap::Dap;
use std::process::exit;

pub fn run(args: &[String]) {
    let json = flag(args, "--json");
    let samples: usize = value(args, "--samples").map(|v| v.parse().unwrap_or_else(|_| usage())).unwrap_or(256);
    let t0 = std::time::Instant::now();
    let mut out = serde_json::Map::new();
    let mut findings: Vec<String> = vec![];
    // 1. the wire
    let scan = {
        let p = dory_probe::usb::UsbProbe::open(value(args, "--probe")).unwrap_or_else(|e| die(e));
        let usb = p.found.clone();
        let mut s = dory_probe::scan(&mut Dap::new(p), dory_probe::ScanOptions::default()).unwrap_or_else(|e| die(e));
        dory_probe::usb::fill_from_usb(&mut s.probe, &usb);
        s
    };
    let swd_ok = matches!(&scan.swd, Some(Ok(w)) if w.powered_up && !w.aps.is_empty());
    if !json {
        println!("1. the wire");
        match &scan.jtag {
            Some(Ok(c)) => println!("   JTAG: {} TAP(s): {}", c.taps.len(), c.taps.iter().map(|t| t.idcode.map(|i| format!("{i:#010x}")).unwrap_or("(BYPASS only)".into())).collect::<Vec<_>>().join(", ")),
            Some(Err(e)) => println!("   JTAG: {e}"),
            None => println!("   JTAG: not tried"),
        }
        match &scan.swd {
            Some(Ok(w)) => println!("   SWD: DPIDR {:#010x}, {}", w.dpidr.raw, w.aps.iter().map(|a| format!("AP{} {}", a.index, a.kind)).collect::<Vec<_>>().join(", ")),
            Some(Err(e)) => println!("   SWD: {e}"),
            None => println!("   SWD: not tried"),
        }
    }
    out.insert("scan".into(), serde_json::to_value(&scan).unwrap());
    let taps: Vec<dory_probe::jtag::ScannedTap> = match &scan.jtag {
        Some(Ok(c)) => c.taps.clone(),
        _ => vec![],
    };
    let kind = Kind::pick(&taps, bscan_cli::forced(args)).ok();
    if kind == Some(Kind::Mpc5606b) {
        if !json {
            println!("2. the survey: a Cortex-M's over SWD; this chain is an e200's (no SWD), so stages 3 and 4 go through the mpc5606b adapter");
        }
        let mut r = bscan_cli::connect(args);
        if let Some(path) = value(args, "--list") {
            let set = dory_probe::pins::Settings { walk: flag(args, "--walk"), ..Default::default() };
            let list = read_list(path);
            let res = dory_probe::pins::check(&list, &mut CpuRunner(r.p()), set);
            let rep = r.or_finish(res);
            report_pins(args, json, &rep, set.walk, &mut findings, &mut out);
        }
        boundary(args, json, &mut r, &mut findings, &mut out);
        r.finish();
        finish(json, out, findings, t0);
        return;
    }
    if !swd_ok {
        findings.push("no SWD debug port with a MEM-AP: check power, GND and the wiring (dory doctor), then the reset line".into());
        finish(json, out, findings, t0);
        exit(1);
    }
    // 2. the survey
    let (mut dap, mut d) = connect(args).unwrap_or_else(|e| die(e));
    let s = dory_probe::check::survey(&mut dap, samples).unwrap_or_else(|e| die(e));
    findings.extend(dory_probe::check::findings(&s));
    if !json {
        println!("2. the survey (read only)");
        println!("   core {} ({}), CPUID {:#010x}", s.core, s.state.join(", "), s.cpuid);
        if let (Some(dz), Some(p)) = (s.rom_designer, s.rom_part) {
            println!("   ROM table: designer {dz:#05x}, part {p:#05x}{}", s.dbgmcu_idcode.map(|i| format!("; DBGMCU_IDCODE {i:#010x} (DEV_ID {:#05x}, REV_ID {:#06x})", i & 0xFFF, i >> 16)).unwrap_or_default());
        }
        if let Some(kb) = s.flash_kb {
            println!("   flash {kb} KB");
        }
        if let Some(o) = &s.option_bytes {
            println!("   RDP level {} ({:#04x}), {} protected sector(s)", o.rdp_level, o.rdp, o.protected.len());
        }
        if s.samples > 0 {
            let valid = s.samples - s.samples_invalid;
            // --syms F ("name 0xaddr" lines, as bench/f429/build.sh writes): each PC as function+offset
            let table = value(args, "--syms").map(syms).unwrap_or_default();
            let name = |pc: u32| match table.iter().rev().find(|(_, a)| *a <= pc) {
                Some((n, a)) if pc - a < 0x1000 => format!(" {n}+{:#x}", pc - a),
                _ => String::new(),
            };
            println!(
                "   {valid} of {} PC samples valid; commonest: {}",
                s.samples,
                s.top_pcs.iter().map(|(pc, n)| format!("{pc:#010x}{} ({}%)", name(*pc), 100 * n / valid.max(1))).collect::<Vec<_>>().join(", ")
            );
        }
    }
    out.insert("survey".into(), serde_json::to_value(&s).unwrap());
    // 3. the pins
    if let Some(path) = value(args, "--list") {
        let list = read_list(path);
        let was_running = s.halted_pc.is_none();
        dory_probe::cortexm::halt(&mut dap).unwrap_or_else(|e| die(e));
        let set = dory_probe::pins::Settings { walk: flag(args, "--walk"), ..Default::default() };
        let rep = dory_probe::pins::check(&list, &mut dory_probe::pins::EngineRunner { d: &mut d }, set).unwrap_or_else(|e| die(e));
        if was_running {
            dory_probe::cortexm::resume(&mut dap).unwrap_or_else(|e| die(e));
        }
        report_pins(args, json, &rep, set.walk, &mut findings, &mut out);
    }
    drop(dap);
    drop(d);
    // 4. boundary scan, through the adapter: a Cortex-M's needs --bsdl (its opcodes)
    if value(args, "--bsdl").is_some() {
        let mut r = bscan_cli::connect(args);
        boundary(args, json, &mut r, &mut findings, &mut out);
        r.finish();
    }
    finish(json, out, findings, t0);
}

fn read_list(path: &str) -> dory_probe::pins::PinList {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| {
        eprintln!("dory check: {path}: {e}");
        exit(1)
    }))
    .unwrap_or_else(|e| {
        eprintln!("dory check: {path}: {e}");
        exit(1)
    })
}

/// Stage 3's report: the classes, shorts, odd pins and the known-good diff as findings
fn report_pins(args: &[String], json: bool, rep: &dory_probe::pins::Report, walk: bool, findings: &mut Vec<String>, out: &mut serde_json::Map<String, serde_json::Value>) {
    let mut by: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    for p in &rep.pins {
        by.entry(p.class.letter()).or_default().push(&p.name);
    }
    if !json {
        println!("3. the pins");
    }
    for (c, what) in [("H", "held high"), ("L", "held low"), ("A", "active"), ("?", "odd")] {
        if let Some(v) = by.get(c) {
            if c == "?" {
                findings.push(format!("pins that read oddly under the pulls: {}", v.join(" ")));
            }
            if !json {
                println!("   {what}: {}", v.join(" "));
            }
        }
    }
    for sh in &rep.shorts {
        findings.push(format!("short: {}", sh.join(" - ")));
    }
    if let Some(g) = value(args, "--against") {
        let good: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(g).unwrap_or_else(|e| {
            eprintln!("dory check: {g}: {e}");
            exit(1)
        }))
        .unwrap_or_else(|e| {
            eprintln!("dory check: {g}: {e}");
            exit(1)
        });
        let gc: std::collections::BTreeMap<String, String> = good["pins"].as_array().into_iter().flatten().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p["class"].as_str().unwrap_or("").to_string())).collect();
        for p in &rep.pins {
            let now = serde_json::to_value(p.class).unwrap();
            if let Some(o) = gc.get(&p.name) {
                if now.as_str() != Some(o.as_str()) {
                    findings.push(format!("{}: {} on the good board, {} here", p.name, o, now.as_str().unwrap_or("")));
                }
            }
        }
    }
    if !json {
        println!("   {} tested ({} floating), {} short(s){}", rep.pins.len(), by.get("F").map(|v| v.len()).unwrap_or(0), rep.shorts.len(), if walk { "" } else { " (no walking test: --walk)" });
    }
    out.insert("pins".into(), serde_json::to_value(rep).unwrap());
}

/// Stage 4 on a connected adapter
fn boundary(args: &[String], json: bool, r: &mut bscan_cli::Run, findings: &mut Vec<String>, out: &mut serde_json::Map<String, serde_json::Value>) {
    let map = bscan_cli::cells(args, r.kind);
    let (line, f, v) = bscan_cli::chain_check(r, map.as_ref());
    if !json {
        println!("4. boundary scan ({} adapter): {line}", r.kind.name());
    }
    findings.extend(f);
    out.insert("boundary".into(), v);
}

fn finish(json: bool, mut out: serde_json::Map<String, serde_json::Value>, findings: Vec<String>, t0: std::time::Instant) {
    let secs = t0.elapsed().as_secs_f64();
    if json {
        out.insert("findings".into(), serde_json::to_value(&findings).unwrap());
        out.insert("seconds".into(), secs.into());
        println!("{}", serde_json::Value::Object(out));
        return;
    }
    if findings.is_empty() {
        println!("findings: none ({secs:.2} s)");
    } else {
        println!("findings ({secs:.2} s):");
        for f in &findings {
            println!("  - {f}");
        }
    }
}
