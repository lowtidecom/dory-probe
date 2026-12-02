//! `dory check`: a board's quick status with no test written (dulse-design docs/144 §144.7). check.rs is model-free;
//! what is part-specific comes from the part file picked (docs/147 Q2): its survey reads, its boot ROM, its pins and
//! its boundary-scan shape. In order, each stage only if the one before it got through:
//!
//! 1. the wire: `dory scan` (the JTAG chain, and the SWD DP and APs unless the chain is an e200's);
//! 2. the survey, the core left as found (src/check.rs): a Cortex-M over SWD (read only, DWT_PCSR samples), or an
//!    e200 over JTAG and the OnCE (OSR, PVR/SVR, the exception registers when found halted, PC samples that halt the
//!    core for each one: `--samples`, 32 by default); then the part file's reads, decoded, and a finding when the PC
//!    is in the part's boot ROM;
//! 3. with `--pins` (the part file's pins), `--board` (with a board file's limits) or `--list` (a list from `dulsec
//!    debug pins`): the pull pass, the core halted and every register put back; `--walk` adds the walking test,
//!    `--against` the known-good diff. On a Cortex-M over SWD on the probe's engine, resumed after if it was running;
//!    on the e200 through the adapter, which resets into debug first and resets the part to run at the end;
//! 4. the boundary-scan TAP through the adapter (the part file's shape): its IDCODE and the boundary register's
//!    length, against `--bsdl`/`--map` when given. On a Cortex-M it needs `--bsdl` (its opcodes); an e200 part file
//!    has its own.

use crate::bscan_cli;
use crate::cli::{Ctx, Fail};
use crate::base_cli::{connect, syms};
use dory_probe::bscan::target::CpuRunner;
use dory_probe::parts::{Shape, Wire};

/// Stage 3 asked for
fn pins_asked(ctx: &Ctx) -> bool {
    ctx.has("--pins") || ctx.has("--board") || ctx.has("--list")
}

pub fn run(ctx: &mut Ctx) -> Result<(), Fail> {
    if (ctx.has("--walk") || ctx.has("--against")) && !pins_asked(ctx) {
        return Err(Fail::usage("--walk and --against go with the pin pass: --pins, --board or --list"));
    }
    let t0 = crate::clock::Instant::now();
    // 1. the wire
    let scan = {
        let (mut dap, usb) = ctx.bench.dap_usb()?;
        let mut s = dory_probe::scan(&mut dap, dory_probe::ScanOptions::default())?;
        if let Some(u) = &usb {
            dory_probe::usb::fill_from_usb(&mut s.probe, u);
        }
        s
    };
    let swd_ok = matches!(&scan.swd, Some(Ok(w)) if w.powered_up && !w.aps.is_empty());
    ctx.say("1. the wire");
    match &scan.jtag {
        Some(Ok(c)) => ctx.say(format!("   JTAG: {} TAP(s): {}", c.taps.len(), c.taps.iter().map(|t| t.idcode.map(|i| format!("{i:#010x}")).unwrap_or("(BYPASS only)".into())).collect::<Vec<_>>().join(", "))),
        Some(Err(e)) => ctx.say(format!("   JTAG: {e}")),
        None => ctx.say("   JTAG: not tried"),
    }
    match &scan.swd {
        Some(Ok(w)) => ctx.say(format!("   SWD: DPIDR {:#010x}, {}", w.dpidr.raw, w.aps.iter().map(|a| format!("AP{} {}", a.index, a.kind)).collect::<Vec<_>>().join(", "))),
        Some(Err(e)) => ctx.say(format!("   SWD: {e}")),
        None => ctx.say("   SWD: not tried"),
    }
    ctx.put("scan", &scan);
    let taps: Vec<dory_probe::jtag::ScannedTap> = match &scan.jtag {
        Some(Ok(c)) => c.taps.clone(),
        _ => vec![],
    };
    let ids: Vec<u32> = taps.iter().filter_map(|t| t.idcode).collect();
    let part = crate::part_cli::pick_jtag(ctx, &ids)?;
    let e200 = part.is_some_and(|l| l.file.part.arch == dory_probe::parts::Arch::E200) || ids.iter().any(|&i| dory_probe::jtag::is_e200(i));
    let r = if e200 {
        e200_check(ctx, &taps, part)
    } else if part.is_none() && matches!(&scan.swd, Some(Err(e)) if e == dory_probe::NOT_ARM) {
        // G7065: nothing on this chain is Arm's and no part file names it
        ctx.findings.push("the JTAG chain's TAPs aren't Arm's and no part file names them: no SWD tried, nothing more to check (dory parts list)".into());
        finish(ctx, t0);
        return Err(Fail::new("unsupported", "no part file for this chain, and its TAPs aren't Arm's").hint("dory parts list; dory bs with --bsdl"));
    } else if !swd_ok {
        ctx.findings.push("no SWD debug port with a MEM-AP: check power, GND and the wiring (dory doctor), then the reset line".into());
        finish(ctx, t0);
        return Err(Fail::new("no_target", "no SWD debug port with a MEM-AP").hint("dory doctor"));
    } else {
        arm_check(ctx, part)
    };
    r?;
    finish(ctx, t0);
    Ok(())
}

/// `dory check`'s step 2 on a Cortex-M: the survey, then the part file's reads
fn arm_survey(ctx: &mut Ctx, dap: &mut crate::base_cli::DapB, part: Option<&'static dory_probe::parts::Loaded>, samples: usize) -> Result<dory_probe::check::Survey, Fail> {
    let s = dory_probe::check::survey(dap, samples)?;
    ctx.findings.extend(dory_probe::check::findings(&s));
    ctx.say("2. the survey (read only)");
    ctx.say(format!("   core {} ({}), CPUID {:#010x}", s.core, s.state.join(", "), s.cpuid));
    if let (Some(dz), Some(p)) = (s.rom_designer, s.rom_part) {
        ctx.say(format!("   ROM table: designer {dz:#05x}, part {p:#05x}"));
    }
    if s.samples > 0 {
        let valid = s.samples - s.samples_invalid;
        // --syms F ("name 0xaddr" lines, as bench/f429/build.sh writes): each PC as function+offset
        let table = match ctx.get("--syms").map(str::to_string) {
            Some(p) => syms(ctx, &p)?,
            None => vec![],
        };
        let name = |pc: u32| match table.iter().rev().find(|(_, a)| *a <= pc) {
            Some((n, a)) if pc - a < 0x1000 => format!(" {n}+{:#x}", pc - a),
            _ => String::new(),
        };
        ctx.say(format!(
            "   {valid} of {} PC samples valid; commonest: {}",
            s.samples,
            s.top_pcs.iter().map(|(pc, n)| format!("{pc:#010x}{} ({}%)", name(*pc), 100 * n / valid.max(1))).collect::<Vec<_>>().join(", ")
        ));
    }
    ctx.put("survey", &s);
    if let Some(l) = part {
        ctx.say(format!("   the part's reads ({}, part file):", l.file.part.name));
        crate::part_cli::survey_reads(ctx, l, &mut |a| dory_probe::cortexm::read32(dap, a))?;
        let pcs: Vec<u32> = match s.halted_pc {
            Some(pc) => vec![pc],
            None => s.top_pcs.iter().map(|p| p.0).collect(),
        };
        crate::part_cli::boot_rom(ctx, l, &pcs);
    }
    Ok(s)
}

fn arm_check(ctx: &mut Ctx, part: Option<&'static dory_probe::parts::Loaded>) -> Result<(), Fail> {
    let samples = ctx.num_or("--samples", 256) as usize;
    // 2. the survey
    let (mut dap, mut d) = connect(ctx)?;
    // the part: from the JTAG chain already, or now from the DPIDR, the ROM table and the file's reads
    let part = match part {
        Some(l) => Some(l),
        None => crate::part_cli::pick_swd(ctx, &mut dap)?.0,
    };
    // the survey reads target memory while the core may run: the part's [reads] setup first (G7100)
    let setup = crate::part_cli::read_setup_for(ctx, &mut dap, part)?;
    let r = arm_survey(ctx, &mut dap, part, samples);
    crate::part_cli::put_back(&mut dap, setup)?;
    let s = r?;
    // 3. the pins
    if pins_asked(ctx) {
        let list = crate::part_cli::pin_list(ctx, part, Wire::Swd)?;
        let was_running = s.halted_pc.is_none();
        dory_probe::cortexm::halt(&mut dap)?;
        let set = dory_probe::pins::Settings { walk: ctx.flag("--walk"), ..Default::default() };
        let rep = dory_probe::pins::check(&list, &mut dory_probe::pins::EngineRunner { d: &mut *d }, set)?;
        if was_running {
            dory_probe::cortexm::resume(&mut dap)?;
        }
        report_pins(ctx, &rep, set.walk)?;
    }
    drop(dap);
    drop(d);
    // 4. boundary scan, through the adapter: a Cortex-M's needs --bsdl (its opcodes)
    if ctx.has("--bsdl") {
        let mut r = bscan_cli::connect(ctx)?;
        let b = boundary(ctx, &mut r);
        r.finish(ctx)?;
        b?;
    }
    Ok(())
}

/// PC samples on an e200 when `--samples` isn't given: each one halts the core for a few ms
pub const E200_SAMPLES: usize = 32;

/// Stages 2-4 on an e200 chain (no SWD). Stage 2 is `check::survey_e200` on a session that doesn't reset the part;
/// with no `--list` stage 4 (the boundary TAP, JTAGC scans only) runs on the same session, so the core is left as
/// found. `--list` needs the core halted at reset (the pull pass), so it goes through the mpc5606b adapter's reset
/// into debug, and the run ends with the part reset to run.
fn e200_check(ctx: &mut Ctx, taps: &[dory_probe::jtag::ScannedTap], part: Option<&'static dory_probe::parts::Loaded>) -> Result<(), Fail> {
    use dory_probe::check::{findings_e200, survey_e200};
    let n = ctx.num("--samples").map(|v| v as usize).unwrap_or(E200_SAMPLES);
    // the JTAGC's IDCODE (not an OnCE TAP's JTAG ID, when the chain was left handed over)
    let idcode = taps.iter().find_map(|t| t.idcode.filter(|&i| dory_probe::jtag::is_e200(i) && dory_probe::parts::active().by_once_id(i).is_none())).unwrap_or(0);
    let (dap, _) = bscan_cli::open(ctx)?;
    let mut o = dory_probe::e200::Once::attach(dap, false)?;
    let s = survey_e200(&mut o, idcode, n, std::time::Duration::from_millis(5))?;
    ctx.findings.extend(findings_e200(&s));
    ctx.say("2. the survey (the e200 core and its OnCE only; no SWD on this chain)");
    let id = |v: Option<u32>| v.map(|x| format!("{x:#010x}")).unwrap_or("not read".into());
    ctx.say(format!("   core {} (OSR {:#05x} [{}]), JTAGC IDCODE {:#010x}, PVR {}, SVR {}", s.state, s.osr, s.osr_bits.join(" "), s.idcode, id(s.pvr), id(s.svr)));
    if let Some(x) = &s.exceptions {
        ctx.say(format!(
            "   found halted: PC {}, DBSR {} [{}]; MSR {:#010x}, ESR {:#010x}, MCSR {:#010x}, SRR0/1 {:#010x} {:#010x}, CSRR0/1 {:#010x} {:#010x}, IVPR {}",
            s.halted_pc.map(|p| format!("{p:#010x}")).unwrap_or("not valid (reset into debug)".into()),
            id(s.dbsr),
            s.dbsr_bits.join(" "),
            x.msr,
            x.esr,
            x.mcsr,
            x.srr0,
            x.srr1,
            x.csrr0,
            x.csrr1,
            id(s.ivpr)
        ));
        ctx.say("   left halted, as found");
    }
    if s.samples > 0 {
        let table = match ctx.get("--syms").map(str::to_string) {
            Some(p) => syms(ctx, &p)?,
            None => vec![],
        };
        let name = |pc: u32| match table.iter().rev().find(|(_, a)| *a <= pc) {
            Some((n, a)) if pc - a < 0x1000 => format!(" {n}+{:#x}", pc - a),
            _ => String::new(),
        };
        ctx.say(format!(
            "   {} PC samples, each by halting the core and resuming it (unlike a Cortex-M's DWT_PCSR, which doesn't stop the core): {:.0} ms halted in all, {:.1} ms each; IVPR {}",
            s.samples,
            s.halted_ms,
            s.halted_ms / s.samples as f64,
            id(s.ivpr)
        ));
        ctx.say(format!("   commonest: {}; the core left running", s.top_pcs.iter().map(|(pc, k)| format!("{pc:#010x}{} ({}%)", name(*pc), 100 * k / s.samples)).collect::<Vec<_>>().join(", ")));
    }
    ctx.put("survey", &s);
    if let Some(l) = part {
        if l.file.survey.as_ref().is_some_and(|v| !v.read.is_empty()) {
            // the OnCE reads memory with the core halted: one halt for all of them, resumed after if it was running
            let was_running = !o.halted();
            if was_running {
                o.halt()?;
            }
            ctx.say(format!("   the part's reads ({}, part file; {}):", l.file.part.name, if was_running { "the core halted for them and resumed" } else { "the core halted, as found" }));
            let r = crate::part_cli::survey_reads(ctx, l, &mut |a| o.read32_mem(a));
            if was_running {
                o.resume()?;
            }
            r?;
        }
        let pcs: Vec<u32> = match s.halted_pc {
            Some(pc) => vec![pc],
            None => s.top_pcs.iter().map(|p| p.0).collect(),
        };
        crate::part_cli::boot_rom(ctx, l, &pcs);
    }
    if pins_asked(ctx) {
        drop(o);
        ctx.say("   (the pin pull pass needs the core halted at reset: the adapter resets into debug now, and the part is reset to run at the end)");
        let mut r = bscan_cli::connect(ctx)?;
        let set = dory_probe::pins::Settings { walk: ctx.flag("--walk"), ..Default::default() };
        let list = match crate::part_cli::pin_list(ctx, r.part, Wire::Jtag) {
            Ok(l) => l,
            Err(e) => {
                let _ = r.finish(ctx);
                return Err(e);
            }
        };
        let res = dory_probe::pins::check(&list, &mut CpuRunner(r.p()), set);
        let rep = r.or_finish(ctx, res)?;
        let p = report_pins(ctx, &rep, set.walk).and_then(|_| boundary(ctx, &mut r));
        r.finish(ctx)?;
        p?;
    } else {
        let l = part.ok_or_else(|| crate::part_cli::none(&format!("the e200 JTAGC {idcode:#010x}")))?;
        let mut b = dory_probe::bscan::e200_jtagc::OnceBs::new(o, &l.file)?;
        b.reset_at_end = false;
        let mut r = bscan_cli::Run::new(Box::new(b), part, Shape::E200JtagcOnce);
        let x = boundary(ctx, &mut r);
        r.finish(ctx)?;
        x?;
    }
    Ok(())
}

/// Stage 3's report: the classes, shorts, odd pins and the known-good diff as findings
fn report_pins(ctx: &mut Ctx, rep: &dory_probe::pins::Report, walk: bool) -> Result<(), Fail> {
    let mut by: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    for p in &rep.pins {
        by.entry(p.class.letter()).or_default().push(&p.name);
    }
    ctx.say("3. the pins");
    for (c, what) in [("H", "held high"), ("L", "held low"), ("A", "active"), ("?", "odd")] {
        if let Some(v) = by.get(c) {
            if c == "?" {
                ctx.findings.push(format!("pins that read oddly under the pulls: {}", v.join(" ")));
            }
            ctx.say(format!("   {what}: {}", v.join(" ")));
        }
    }
    for sh in &rep.shorts {
        ctx.findings.push(format!("short: {}", sh.join(" - ")));
    }
    if let Some(g) = ctx.get("--against").map(str::to_string) {
        let good: serde_json::Value = serde_json::from_str(&ctx.read_text(&g)?).map_err(|e| Fail::file(&g, e))?;
        let gc: std::collections::BTreeMap<String, String> = good["pins"].as_array().into_iter().flatten().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p["class"].as_str().unwrap_or("").to_string())).collect();
        for p in &rep.pins {
            let now = serde_json::to_value(p.class).unwrap();
            if let Some(o) = gc.get(&p.name) {
                if now.as_str() != Some(o.as_str()) {
                    ctx.findings.push(format!("{}: {} on the good board, {} here", p.name, o, now.as_str().unwrap_or("")));
                }
            }
        }
    }
    ctx.say(format!("   {} tested ({} floating), {} short(s){}", rep.pins.len(), by.get("F").map(|v| v.len()).unwrap_or(0), rep.shorts.len(), if walk { "" } else { " (no walking test: --walk)" }));
    ctx.put("pins", rep);
    Ok(())
}

/// Stage 4 on a connected adapter
fn boundary(ctx: &mut Ctx, r: &mut bscan_cli::Run) -> Result<(), Fail> {
    let map = bscan_cli::cells(ctx, r.part)?;
    let (line, f, v) = bscan_cli::chain_check(ctx, r, map.as_ref())?;
    ctx.say(format!("4. boundary scan ({}): {line}", r.shape.name()));
    ctx.findings.extend(f);
    ctx.put("boundary", v);
    Ok(())
}

fn finish(ctx: &mut Ctx, t0: crate::clock::Instant) {
    let secs = t0.elapsed().as_secs_f64();
    if ctx.findings.is_empty() {
        ctx.say(format!("findings: none ({secs:.2} s)"));
    } else {
        ctx.say(format!("findings ({secs:.2} s):"));
        for f in &ctx.findings {
            ctx.say(format!("  - {f}"));
        }
    }
}
