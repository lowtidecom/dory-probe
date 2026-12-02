//! `dory bs ...`: boundary scan and the board checks through it (dulse-design docs/144), one command set over a
//! target adapter (src/bscan/target.rs). The part comes from the chain's IDCODEs (`--part` overrides), and its file's
//! `[bscan] shape` picks the adapter (docs/147 §147.10 step 3): `adi-jtagdp-plus-boundary-tap`
//! (src/bscan/adi_tap.rs) or `e200-jtagc-once` (src/bscan/e200_jtagc.rs). A chain no part file names gets the Arm
//! shape when the `--bsdl` given matches one of its TAPs. Every command that touches the part ends with the adapter's
//! `finish`, whatever happened: EXTEST off, IDCODE loaded, the core as it was found (an Arm core resumed if it was
//! running; the MPC5606BK reset to run).
//!
//! The cell map comes from `--bsdl FILE` (the part's BSDL) or `--map MAP.json` (a map `measure --out` wrote). On the
//! Arm shape the BSDL is also where the opcodes come from, so `--bsdl` is needed there; an e200 part file has its
//! JTAGC's table. The pins come from the part file (with `--board`) or `--list`.

use crate::cli::{Ctx, Fail};
use crate::base_cli::DapB;
use dory_probe::bscan::bsdl::Bsdl;
use dory_probe::bscan::measured::{self, MeasuredMap};
use dory_probe::bscan::adi_tap::AdiTapBs;
use dory_probe::bscan::e200_jtagc::OnceBs;
use dory_probe::bscan::target::{self as tg, CpuRunner, MeasureOpts, Opcodes, Target};
use dory_probe::bscan::{safe_image, Drive, DrivePolicy};
use dory_probe::dap::{Error, Port as DapPort};
use dory_probe::link::Link;
use dory_probe::parts::{Loaded, Shape, Wire};
use dory_probe::pins::{self, PinList};
use serde_json::json;
use crate::clock::Instant;
use std::time::Duration;

fn bsdl(ctx: &Ctx, p: &str) -> Result<Bsdl, Fail> {
    Bsdl::parse(&ctx.read_text(p)?).map_err(|e| Fail::file(p, format!("{e:?}")))
}

/// The pins for a check on a connected adapter: the part file's (with `--board`), or `--list`
fn list(ctx: &mut Ctx, r: &mut Run) -> Result<PinList, Fail> {
    let x = crate::part_cli::pin_list(ctx, r.part, Wire::Jtag);
    if x.is_err() {
        let _ = r.finish(ctx);
    }
    x
}

fn file_name(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The opcodes a part file has for its boundary TAP (an e200 JTAGC's); none for a part whose BSDL gives them
pub(crate) fn file_opcodes(part: Option<&Loaded>) -> Option<Opcodes> {
    let l = part?;
    let b = l.file.bscan.as_ref().filter(|b| b.shape == Shape::E200JtagcOnce)?;
    Opcodes::from_part(b, &l.file.part.name).ok()
}

fn policy(ctx: &Ctx) -> DrivePolicy {
    let p = match ctx.get("--safe") {
        Some(s) => DrivePolicy::board(&s.split(',').collect::<Vec<_>>()),
        None => DrivePolicy::default(),
    };
    let allow: Vec<&str> = ctx.get("--allow").map(|v| v.split(',').collect()).unwrap_or_default();
    p.allowing(&allow)
}

/// The TCK the run asks for, set on the probe: the one place the connect path picks a clock. `--khz N`, or `auto`: on
/// a Cortex-M chain the clock found before for this chain (its IDCODEs and IR total), checked, or a sweep
/// (src/tck_cache.rs). On an e200 chain `auto` needs the OnCE attached (`dory e200 ... --khz auto`), so it's refused.
fn tck(ctx: &mut Ctx, dap: &mut DapB, d: &mut Box<dyn Link>, taps: &[dory_probe::jtag::ScannedTap]) -> Result<(), Fail> {
    use dory_probe::tck::{Khz, JTAG_DEFAULT};
    let e200 = taps.iter().any(|t| t.idcode.is_some_and(dory_probe::jtag::is_e200));
    match ctx.khz(JTAG_DEFAULT) {
        Khz::Fixed(k) => {
            ctx.tck_khz = Some(k);
            Ok(dap.swj_clock(k * 1000)?)
        }
        Khz::Auto if !ctx.has("--khz") && e200 => {
            // the default is auto, which needs the OnCE on an e200: the start clock instead, said once
            ctx.note(format!(
                "TCK {} kHz (the default auto needs the OnCE on an e200 chain; `dory e200 status` finds and caches one, then pass it with --khz)",
                dory_probe::tck::START_KHZ
            ));
            ctx.tck_khz = Some(dory_probe::tck::START_KHZ);
            Ok(dap.swj_clock(dory_probe::tck::START_KHZ * 1000)?)
        }
        Khz::Auto | Khz::AutoThorough if e200 => Err(Error::Unsupported("--khz auto on an e200 chain: the clock finder needs the OnCE attached; `dory e200 id --khz auto` finds and caches it, then pass that --khz here".into()).into()),
        k @ (Khz::Auto | Khz::AutoThorough) => {
            let sys = dory_probe::doctor::clk_sys(&mut **d)?;
            let mut w = dory_probe::tck_cache::Where::for_probe(&mut **d)?;
            let mut t = dory_probe::tck_cache::JtagChain { dap: &mut *dap, clk_sys: sys, dory: Some(d) };
            let id = t.id()?;
            let c = dory_probe::tck_cache::choose(&mut t, &mut w, dory_probe::tck_cache::Kind::ArmJtag, &id, ctx.flag("--rescan"), k == Khz::AutoThorough)?;
            crate::tck_cli::report(ctx, &c);
            dap.step_note = Some(dory_probe::dap::StepNote { serial: ctx.bench.opened.clone().unwrap_or_default(), kind: dory_probe::tck_cache::Kind::ArmJtag as u8, id });
            Ok(dory_probe::jtag::reset_to_idle(dap)?)
        }
    }
}

/// The probe in JTAG at the default clock, the SWD-to-JTAG switch sent (TMS only: no TAP passes a Shift state), the
/// chain's IDCODEs read by a DR scan alone (so nothing but each part's reset instruction has been loaded), then the
/// clock the run asks for ([`tck`])
pub(crate) fn open(ctx: &mut Ctx) -> Result<(DapB, Vec<dory_probe::jtag::ScannedTap>), Fail> {
    let mut d = ctx.bench.link()?;
    // a script left running by an earlier host would share the wire
    crate::base_cli::settle(&mut ctx.bench, &mut *d)?;
    let mut dap = ctx.bench.dap()?;
    let _ = dap.disconnect();
    dap.connect(DapPort::Jtag)?;
    dap.swj_clock(dory_probe::tck::START_KHZ * 1000)?;
    dap.jtag_from_swd()?;
    let taps = dory_probe::jtag::idcodes(&mut dap)?;
    tck(ctx, &mut dap, &mut d, &taps)?;
    Ok((dap, taps))
}

/// The cell map: --map (a measured map, as a BSDL with the part file's opcodes) or --bsdl
pub(crate) fn cells(ctx: &Ctx, part: Option<&Loaded>) -> Result<Option<Bsdl>, Fail> {
    if let Some(m) = ctx.get("--map") {
        let map: MeasuredMap = serde_json::from_str(&ctx.read_text(m)?).map_err(|e| Fail::file(m, e))?;
        let reference = match ctx.get("--bsdl") {
            Some(b) => Some(bsdl(ctx, b)?),
            None => None,
        };
        let ops = file_opcodes(part);
        let text = measured::write_bsdl_with(&map, reference.as_ref(), ops.as_ref().map(|o| o.for_bsdl()).as_ref(), "MEASURED_MAP", &format!("map {}", file_name(m))).map_err(|e| Fail::file(m, e))?;
        return Ok(Some(Bsdl::parse(&text).map_err(|e| Fail::file(m, format!("{e:?}")))?));
    }
    match ctx.get("--bsdl") {
        Some(b) => Ok(Some(bsdl(ctx, b)?)),
        None => Ok(None),
    }
}

pub(crate) struct Run {
    t: Option<Box<dyn Target>>,
    /// the part file picked, if one names the chain
    pub(crate) part: Option<&'static Loaded>,
    pub(crate) shape: Shape,
}

impl Run {
    pub(crate) fn new(t: Box<dyn Target>, part: Option<&'static Loaded>, shape: Shape) -> Run {
        Run { t: Some(t), part, shape }
    }

    pub(crate) fn p(&mut self) -> &mut dyn Target {
        self.t.as_deref_mut().unwrap()
    }

    /// The run's end, whatever happened
    pub(crate) fn finish(&mut self, ctx: &mut Ctx) -> Result<(), Fail> {
        if let Some(mut t) = self.t.take() {
            match t.finish() {
                Ok(()) => {
                    ctx.note(format!("(left with IDCODE loaded and EXTEST off; {})", t.left_as()));
                    ctx.put("left_as", t.left_as());
                }
                Err(e) => return Err(Fail::from(e).hint("putting the part back")),
            }
        }
        Ok(())
    }

    /// A step's result, or the part put back and the run ended
    pub(crate) fn or_finish<T>(&mut self, ctx: &mut Ctx, r: Result<T, Error>) -> Result<T, Fail> {
        match r {
            Ok(v) => Ok(v),
            Err(e) => {
                let _ = self.finish(ctx);
                Err(e.into())
            }
        }
    }
}

/// The adapter for the chain, connected: the part from the IDCODEs (or `--part`), its file's shape. On the e200 shape
/// the part is reset into debug (the pin pass and EXTEST need the core and the SIUL).
pub(crate) fn connect(ctx: &mut Ctx) -> Result<Run, Fail> {
    connect_as(ctx, true)
}

/// [`connect`], and with `reset_into_debug` false the e200 shape attaches without the reset and leaves the core as
/// found: for the commands that only scan the JTAGC (G7066)
pub(crate) fn connect_as(ctx: &mut Ctx, reset_into_debug: bool) -> Result<Run, Fail> {
    let (dap, taps) = open(ctx)?;
    let b = match ctx.get("--bsdl") {
        Some(p) => Some(bsdl(ctx, p)?),
        None => None,
    };
    let ids: Vec<u32> = taps.iter().filter_map(|t| t.idcode).collect();
    let chain: Vec<String> = taps.iter().map(|t| t.idcode.map(|v| format!("{v:#010x}")).unwrap_or("BYPASS".into())).collect();
    let part = crate::part_cli::pick_jtag(ctx, &ids)?;
    // no part file names the chain, but the BSDL given matches a TAP: the Arm shape is the one for a Cortex-M's
    // JTAG-DP beside a BSDL-described TAP (it checks both from the chain)
    let bsdl_fits = b.as_ref().is_some_and(|b| taps.iter().any(|t| t.idcode.is_some_and(|i| b.idcode.is_some_and(|p| p.matches(i as u64)))));
    let shape = match part.and_then(|l| l.file.bscan.as_ref()) {
        Some(x) => x.shape,
        None if part.is_none() && bsdl_fits => Shape::AdiJtagdpPlusBoundaryTap,
        None => {
            return Err(match part {
                Some(l) => Fail::new("unsupported", format!("{}: the part file has no [bscan]", l.file.part.name)),
                None => crate::part_cli::none(&format!("the chain's IDCODEs ({})", chain.join(" "))).hint("`dory parts list`, `--part NAME`, or the part's BSDL with --bsdl"),
            })
        }
    };
    let t: Box<dyn Target> = match shape {
        Shape::AdiJtagdpPlusBoundaryTap => {
            let b = b.ok_or_else(|| Fail::usage(format!("{}: the opcodes come from the part's BSDL: --bsdl FILE", shape.name())))?;
            let mut s = AdiTapBs::connect(dap, &taps, &b)?;
            s.dp_bsdl = match ctx.get("--dp-bsdl") {
                Some(p) => Some(bsdl(ctx, p)?),
                None => None,
            };
            s.engine = ctx.bench.link().ok();
            Box::new(s)
        }
        Shape::E200JtagcOnce => {
            if !ids.iter().any(|&i| dory_probe::jtag::is_e200(i)) {
                return Err(Fail::new("no_target", format!("{}: no e200 JTAGC on the chain (IDCODEs {})", shape.name(), chain.join(" "))));
            }
            let f = &part.expect("an e200 shape comes from a part file").file;
            Box::new(if reset_into_debug { OnceBs::connect(dap, f)? } else { OnceBs::connect_as_found(dap, f)? })
        }
    };
    ctx.note(format!("{}: chain IDCODEs {}", t.name(), chain.join(" ")));
    ctx.put("shape", shape.name());
    ctx.put("chain", &chain);
    Ok(Run { t: Some(t), part, shape })
}

/// The boundary TAP checked against the cell map, if any: its IDCODE and the boundary register's length by shifting.
/// Returns (one line to print, findings, the facts as JSON).
pub(crate) fn chain_check(ctx: &mut Ctx, r: &mut Run, map: Option<&Bsdl>) -> Result<(String, Vec<String>, serde_json::Value), Fail> {
    let mut findings = vec![];
    let x = tg::idcode(r.p());
    let (cap, id) = r.or_finish(ctx, x)?;
    let smp = r.p().ops().sample;
    let max = map.map(|b| b.boundary_length.max(64) * 2).unwrap_or(1024);
    let x = tg::dr_length(r.p(), smp, max);
    let len = r.or_finish(ctx, x)?;
    if let Some(b) = map {
        if !b.idcode.is_some_and(|p| p.matches(id as u64)) {
            findings.push(format!("the boundary TAP's IDCODE {id:#010x} doesn't match {}'s IDCODE_REGISTER", b.entity));
        }
        if len != Some(b.boundary_length) {
            findings.push(format!("boundary register: {} measured, {} in {}", len.map(|n| format!("{n} cells")).unwrap_or(format!("no end within {max} bits")), b.boundary_length, b.entity));
        }
    } else if len.is_none() {
        findings.push(format!("boundary register: no end within {max} bits under SAMPLE"));
    }
    let line = format!(
        "IDCODE {id:#010x}, Capture-IR {cap}, boundary register {}{}",
        len.map(|n| format!("{n} cells")).unwrap_or("?".into()),
        map.map(|b| format!(" ({} says {} cells)", b.entity, b.boundary_length)).unwrap_or(" (no cell map to compare with)".into())
    );
    Ok((line, findings, json!({"shape": r.shape.name(), "part": r.part.map(|l| l.file.part.name.clone()), "idcode": format!("{id:#010x}"), "ir_capture": cap, "boundary_length": len, "cell_map": map.map(|b| b.entity.clone())})))
}

/// The part for a command with no probe: --part, else the map's IDCODE
fn offline_part(ctx: &Ctx, idcode: Option<&str>) -> Result<Option<&'static Loaded>, Fail> {
    let set = dory_probe::parts::active();
    if let Some(n) = ctx.get("--part") {
        return set.get(n).map(Some).ok_or_else(|| Fail::usage(format!("--part {n}: no such part file (dory parts list: {})", set.names().join(", "))));
    }
    Ok(idcode.and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()).and_then(|i| set.by_idcode(i)))
}

/// A connected adapter and its cell map, which this command needs
fn with_cells(ctx: &mut Ctx, what: &str) -> Result<(Run, Bsdl), Fail> {
    with_cells_as(ctx, what, true)
}

fn with_cells_as(ctx: &mut Ctx, what: &str, reset_into_debug: bool) -> Result<(Run, Bsdl), Fail> {
    let mut r = connect_as(ctx, reset_into_debug)?;
    match cells(ctx, r.part) {
        Ok(Some(b)) => Ok((r, b)),
        Ok(None) => {
            r.finish(ctx)?;
            Err(Fail::usage(format!("{what}: --bsdl or --map (the cell map) is needed")))
        }
        Err(e) => {
            r.finish(ctx)?;
            Err(e)
        }
    }
}

/// Run `f` on a connected adapter, then put the part back whatever happened
fn finishing<T>(ctx: &mut Ctx, r: &mut Run, f: impl FnOnce(&mut Ctx, &mut Run) -> Result<T, Fail>) -> Result<T, Fail> {
    let x = f(ctx, r);
    let fin = r.finish(ctx);
    let v = x?;
    fin?;
    Ok(v)
}

/// A BSDL from measure's map, with nothing in its boundary register that wasn't measured; opcodes (and package pins)
/// from REF when given, else the part file's (an e200 JTAGC's table from its RM), else BYPASS only
pub fn bs_write_bsdl(ctx: &mut Ctx) -> Result<(), Fail> {
    let map_path = ctx.req("--map").to_string();
    let out = ctx.req("--out").to_string();
    let map: MeasuredMap = serde_json::from_str(&ctx.read_text(&map_path)?).map_err(|e| Fail::file(&map_path, e))?;
    let reference = match ctx.get("--bsdl") {
        Some(b) => Some(bsdl(ctx, b)?),
        None => None,
    };
    let builtin = file_opcodes(offline_part(ctx, map.idcode.as_deref())?);
    let entity = ctx.get("--entity").map(str::to_string).unwrap_or_else(|| match &reference {
        Some(r) => format!("{}_MEASURED", r.entity),
        None => "MEASURED_PART".into(),
    });
    let ops = if reference.is_some() { None } else { builtin.as_ref().map(|o| o.for_bsdl()) };
    let text = measured::write_bsdl_with(&map, reference.as_ref(), ops.as_ref(), &entity, &format!("map {}", file_name(&map_path))).map_err(|e| Fail::usage(format!("write-bsdl: {e}")))?;
    // the file must read back with the same cells
    let back = Bsdl::parse(&text).map_err(|e| Fail::new("wire_error", format!("write-bsdl: the written file doesn't parse: {e:?}")))?;
    let pins = map.pins.iter().filter(|p| back.pin(&p.pin) != Default::default()).count();
    let cells = back.cells.iter().filter(|c| c.port.is_some() || c.function.is_control()).count();
    ctx.write_file(&out, &text)?;
    let source = match (&reference, &builtin) {
        (Some(_), _) => "opcodes from the reference BSDL".to_string(),
        (None, Some(o)) => format!("opcodes from {}", o.source),
        (None, None) => "BYPASS only: no reference BSDL".into(),
    };
    ctx.say(format!(
        "{out}: {} cells, {pins} of {} measured pins written ({cells} measured cells, {} not measured), IR {} bits, {} instructions ({source})",
        back.boundary_length,
        map.pins.len(),
        back.boundary_length - cells,
        back.instruction_length,
        back.instructions.len(),
    ));
    ctx.put("out", out);
    ctx.put("entity", entity);
    ctx.put("cells", back.boundary_length);
    ctx.put("pins_written", pins);
    ctx.put("measured_cells", cells);
    ctx.put("ir_bits", back.instruction_length);
    ctx.put("instructions", back.instructions.len());
    ctx.put("opcodes_from", source);
    Ok(())
}

pub fn bs_diff(ctx: &mut Ctx) -> Result<(), Fail> {
    let (m, r) = (bsdl(ctx, ctx.req("--bsdl"))?, bsdl(ctx, ctx.req("--ref"))?);
    let (same, d) = tg::diff_bsdl(&m, &r);
    ctx.say(format!("{same} measured cells the same as the reference's (port, function, control cell, off value); {} differences", d.len()));
    for x in &d {
        ctx.say(format!("  {x}"));
    }
    // by port too: when the two registers differ in length the cell numbers can't line up, the ports can
    let (mut same_p, mut diff_p, mut missing) = (0, vec![], vec![]);
    for port in m.scanned_ports() {
        let (a, b) = (m.pin(&port), r.pin(&port));
        if b == Default::default() {
            missing.push(port);
            continue;
        }
        let f = |c: &dory_probe::bscan::bsdl::PinCells| (c.input, c.output, c.control.map(|k| (k.cell, k.disable as u8)));
        if f(&a) == f(&b) {
            same_p += 1;
        } else {
            diff_p.push(format!("{port}: measured {:?}, the reference {:?}", f(&a), f(&b)));
        }
    }
    ctx.say(format!("by port: {same_p} ports with the same cells, {} with other cell numbers, {} not in the reference{}", diff_p.len(), missing.len(), if missing.is_empty() { String::new() } else { format!(" ({})", missing.join(" ")) }));
    for x in diff_p.iter().take(if ctx.flag("--all") { usize::MAX } else { 12 }) {
        ctx.say(format!("  {x}"));
    }
    ctx.put("cells_same", same);
    ctx.put("cell_differences", &d);
    ctx.put("ports_same", same_p);
    ctx.put("port_differences", &diff_p);
    ctx.put("ports_not_in_reference", &missing);
    Ok(())
}

pub fn bs_length(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut r = connect_as(ctx, false)?;
    finishing(ctx, &mut r, |ctx, r| {
        let map = cells(ctx, r.part)?;
        let max = map.as_ref().map(|b| b.boundary_length.max(64) * 2).unwrap_or(1024);
        let smp = r.p().ops().sample;
        let n = tg::dr_length(r.p(), smp, max)?;
        match (&map, n) {
            (Some(b), Some(n)) => ctx.say(format!("boundary register: {n} cells, measured by shifting ({} says {}{})", b.entity, b.boundary_length, if n == b.boundary_length { "" } else { ": DIFFERENT" })),
            (None, Some(n)) => ctx.say(format!("boundary register: {n} cells, measured by shifting")),
            (_, None) => ctx.say(format!("boundary register: no end found within {max} bits")),
        }
        if let (Some(b), Some(n)) = (&map, n) {
            if n != b.boundary_length {
                ctx.findings.push(format!("boundary register: {n} cells measured, {} in {}", b.boundary_length, b.entity));
            }
        }
        ctx.put("boundary_length", n);
        ctx.put("cell_map_says", map.as_ref().map(|b| b.boundary_length));
        Ok(())
    })
}

pub fn bs_sample(ctx: &mut Ctx) -> Result<(), Fail> {
    let names: Vec<String> = ctx.all("PIN").iter().map(|s| s.to_string()).collect();
    let (mut r, b) = with_cells_as(ctx, "sample", false)?;
    finishing(ctx, &mut r, |ctx, r| {
        let s = tg::sample(r.p(), &safe_image(&b))?;
        let mut levels = serde_json::Map::new();
        if names.is_empty() {
            let all: Vec<(String, bool)> = b.scanned_ports().into_iter().filter_map(|p| b.pin(&p).input.map(|c| (p, s[c]))).collect();
            ctx.say(format!("{} pins sampled, {} high", all.len(), all.iter().filter(|x| x.1).count()));
            ctx.say(all.iter().map(|(p, v)| format!("{p}={}", *v as u8)).collect::<Vec<_>>().join(" "));
            for (p, v) in all {
                levels.insert(p, json!(v as u8));
            }
        } else {
            for n in &names {
                let port = r.p().bsdl_port(n);
                match b.pin(&port).input {
                    Some(c) => {
                        ctx.say(format!("{n} ({port}) = {}", s[c] as u8));
                        levels.insert(n.clone(), json!(s[c] as u8));
                    }
                    None => {
                        ctx.say(format!("{n} ({port}): no input cell in the cell map"));
                        levels.insert(n.clone(), serde_json::Value::Null);
                    }
                }
            }
        }
        ctx.put("levels", levels);
        Ok(())
    })
}

pub fn bs_ir(ctx: &mut Ctx) -> Result<(), Fail> {
    let max = ctx.num_or("--max", 1024) as usize;
    let mut r = connect_as(ctx, false)?;
    finishing(ctx, &mut r, |ctx, r| {
        let b = cells(ctx, r.part)?;
        let safe = b.as_ref().map(safe_image);
        let t0 = Instant::now();
        let p = tg::probe_ir(r.p(), safe.as_deref(), max)?;
        let others = r.p().other_taps_ir(max)?;
        let secs = t0.elapsed().as_secs_f64();
        let ops = r.p().ops().clone();
        ctx.say(format!("boundary TAP (IR {}, opcodes from {}): Capture-IR {} (MSB first), IDCODE {:#010x}", ops.ir_len, ops.source, p.capture, p.idcode));
        for x in &p.rows {
            ctx.say(format!("  {} {:<20} {:>12}  ({})", x.opcode, x.name, x.len.map(|v| format!("{v} bits")).unwrap_or("-".into()), x.how));
        }
        if let (Some(b), Some(n)) = (&b, p.boundary_length) {
            ctx.say(format!("  the cell map says {} cells{}", b.boundary_length, if b.boundary_length == n { "" } else { ": DIFFERENT" }));
        }
        if !p.extest_capture.is_empty() {
            ctx.say(format!("  EXTEST with the safe image captured {} ones in {} cells", p.extest_capture.iter().filter(|&&x| x).count(), p.extest_capture.len()));
        }
        for (k, len, rows) in &others {
            ctx.say(format!("TAP {k} (IR {len}):"));
            for x in rows {
                let op = format!("{:0len$b}", x.doc.opcode);
                match (&x.measured, &x.skipped) {
                    (_, Some(why)) => ctx.say(format!("  {op} {:<10} {why}", x.doc.name)),
                    (Some(m), _) => ctx.say(format!(
                        "  {op} {:<10} {:<9} {} ({}; {})",
                        x.doc.name,
                        x.doc.register,
                        m.len.map(|n| format!("{n} bits")).unwrap_or(format!(">{max}")),
                        match x.agrees() {
                            Some(true) => "as documented".to_string(),
                            _ => format!("documented {}", x.doc.len.map(|n| n.to_string()).unwrap_or("?".into())),
                        },
                        x.doc.source
                    )),
                    _ => {}
                }
            }
        }
        ctx.say(format!("{:.2} s", secs));
        let o: Vec<serde_json::Value> = others.iter().map(|(k, len, rows)| json!({"tap": k, "ir": len, "rows": rows})).collect();
        let doc = json!({ "boundary": p, "others": o });
        if let Some(out) = ctx.get("--out") {
            ctx.write_file(out, serde_json::to_string_pretty(&doc).unwrap())?;
        }
        ctx.put("ir", doc);
        Ok(())
    })
}

pub fn bs_survey(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut r, b) = with_cells(ctx, "survey")?;
    let l = list(ctx, &mut r)?;
    finishing(ctx, &mut r, |ctx, r| {
        let t = Instant::now();
        let s = tg::survey(r.p(), &l, &b, Duration::from_millis(5))?;
        ctx.say(format!(
            "{} pin readings agree between the input register and SAMPLE, {} differ ({} pins with no input cell in the cell map{}); {:.1} s",
            s.agree,
            s.differ.len(),
            s.no_cell.len(),
            if s.no_cell.is_empty() { String::new() } else { format!(": {}", s.no_cell.join(" ")) },
            t.elapsed().as_secs_f64()
        ));
        for d in &s.differ {
            ctx.say(format!("  {d}"));
        }
        ctx.findings.extend(s.differ.iter().map(|d| d.to_string()));
        if let Some(out) = ctx.get("--out") {
            ctx.write_file(out, serde_json::to_string_pretty(&s).unwrap())?;
        }
        ctx.put("survey", &s);
        Ok(())
    })
}

pub fn bs_pins(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut set = pins::Settings { walk: !ctx.flag("--no-walk"), ..Default::default() };
    if let Some(v) = ctx.num("--settle-us") {
        set.settle_us = v;
    }
    let mut r = connect(ctx)?;
    let l = list(ctx, &mut r)?;
    finishing(ctx, &mut r, |ctx, r| {
        let t = Instant::now();
        let rep = pins::check(&l, &mut CpuRunner(r.p()), set)?;
        crate::base_cli::print_pins(ctx, &rep, &l, t.elapsed().as_secs_f64());
        ctx.findings.extend(rep.shorts.iter().map(|g| format!("short: {}", g.join(" - "))));
        ctx.findings.extend(rep.findings.iter().map(|f| f.text.clone()));
        if let Some(out) = ctx.get("--out") {
            ctx.write_file(out, serde_json::to_string_pretty(&rep).unwrap())?;
        }
        ctx.put("report", &rep);
        if let Some(g) = ctx.get("--against").map(str::to_string) {
            crate::base_cli::pins_against(ctx, &g, &rep)?;
        }
        Ok(())
    })
}

pub fn bs_pulls_off(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut r, b) = with_cells(ctx, "pulls-off")?;
    let l = list(ctx, &mut r)?;
    finishing(ctx, &mut r, |ctx, r| {
        let rep = pins::check(&l, &mut CpuRunner(r.p()), pins::Settings { walk: false, ..Default::default() })?;
        let floating: Vec<&pins::Pin> = l.pins.iter().filter(|p| p.skip.is_none() && rep.pins.iter().any(|x| x.name == p.name && x.class == pins::Class::F)).collect();
        let res = tg::pulls_off(r.p(), &l, &b, &floating, &[1, 3, 10, 30, 100, 300, 1000, 3000])?;
        for x in &res {
            ctx.say(format!(
                "pulled {}, then SAMPLE held loaded: of {} floating pins, still at the pulled level after {}",
                if x.up { "up" } else { "down" },
                x.pads,
                x.kept.iter().map(|(ms, k)| format!("{ms} ms: {k}")).collect::<Vec<_>>().join(", ")
            ));
            if !x.lost.is_empty() {
                ctx.say(format!("  lost it by the last: {}", x.lost.join(" ")));
            }
        }
        if let Some(out) = ctx.get("--out") {
            ctx.write_file(out, serde_json::to_string_pretty(&res).unwrap())?;
        }
        ctx.put("pulls_off", &res);
        Ok(())
    })
}

pub fn bs_measure(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut r = connect(ctx)?;
    let l = list(ctx, &mut r)?;
    finishing(ctx, &mut r, |ctx, r| {
        let b = cells(ctx, r.part)?;
        let (cap, id) = tg::idcode(r.p())?;
        let smp = r.p().ops().sample;
        let len = tg::dr_length(r.p(), smp, 4096)?.ok_or_else(|| Fail::new("no_target", "measure: no boundary register under SAMPLE (longer than 4096?)"))?;
        let ir_len = r.p().ops().ir_len;
        let fits = b.as_ref().filter(|x| x.boundary_length == len);
        ctx.say(format!(
            "measured from the chain: IDCODE {id:#010x}, IR {ir_len} bits (capture {cap}), boundary register {len} cells{}",
            match &b {
                Some(x) if fits.is_none() => format!(" (the cell map says {}: measuring without it)", x.boundary_length),
                Some(x) => format!(" (the cell map says IR {}, {} cells)", x.instruction_length, x.boundary_length),
                None => String::new(),
            }
        ));
        let img = fits.map(safe_image).unwrap_or_else(|| vec![false; len]);
        let watch: Vec<(String, usize)> = match fits {
            Some(x) => l.pins.iter().filter_map(|p| x.pin(&r.p().bsdl_port(&p.name)).input.map(|c| (p.name.clone(), c))).collect(),
            None => vec![],
        };
        let latches = fits.map(safe_image);
        let opts = MeasureOpts { extest: !ctx.flag("--no-extest"), held: ctx.flag("--held") };
        let m = tg::measure(r.p(), &l, &img, latches.as_deref(), &watch, opts)?;
        let kinds = |w: &str| m.pins.iter().filter(|p| p.extest.contains(w)).count();
        ctx.say(format!(
            "{} pins mapped ({} floating, {} held, {} pull only): cells learned by SAMPLE in {:.1} s; under EXTEST {} driven high and low by their own cells in {:.1} s",
            m.pins.len(),
            m.pins.len() - kinds("held") - kinds("pull only"),
            kinds("held"),
            kinds("pull only"),
            m.learn_s,
            m.driven,
            m.extest_s
        ));
        ctx.say(format!("cells that moved with nothing driven: {:?}", m.noisy));
        let bidir = m.pins.iter().filter(|p| p.input.len() == 1 && p.output == p.input).count();
        if bidir > 0 {
            ctx.say(format!("{bidir} pins came out as one bidirectional cell (the drive moved only the input cell) and a control cell"));
        }
        let mut differs_at = vec![];
        if let Some(x) = fits {
            let lat = safe_image(x);
            differs_at = (0..len).filter(|&i| !m.noisy.contains(&i) && lat[i] != m.measured_safe[i] && !x.cells.get(i).is_some_and(|c| c.function.observes_pin())).collect();
            ctx.say(format!(
                "the cell map's safe image and the measured one (SAMPLE, every pin an input) differ at {} cell(s), input cells aside{}",
                differs_at.len(),
                if differs_at.is_empty() { String::new() } else { format!(": {:?}", &differs_at[..differs_at.len().min(16)]) }
            ));
            let (agree, differ) = tg::compare(x, &m.pins);
            ctx.say(format!("against the cell map: {agree} pins have the same input, output and control cell and enable value, {} differ", differ.len()));
            for d in &differ {
                ctx.say(format!("  {d}"));
            }
            ctx.findings.extend(differ.iter().map(|d| d.to_string()));
        }
        if let Some(s) = &m.stopped {
            ctx.say(format!("stopped: {s}"));
            ctx.warnings.push(format!("stopped: {s}"));
        }
        let map = MeasuredMap {
            noisy: m.noisy.clone(),
            safe_image_differs_at: differs_at,
            pins: m.pins.clone(),
            boundary_length: Some(len),
            ir_length: Some(ir_len),
            ir_capture: Some(cap.clone()),
            idcode: Some(format!("{id:#010x}")),
            safe_image: Some(m.measured_safe.iter().map(|&x| if x { '1' } else { '0' }).collect()),
        };
        if let Some(out) = ctx.get("--out").map(str::to_string) {
            ctx.write_file(&out, serde_json::to_string_pretty(&map).unwrap())?;
            ctx.write_file(&format!("{out}.classes.json"), serde_json::to_string_pretty(&m.classes).unwrap())?;
        }
        ctx.put("map", &map);
        Ok(())
    })
}

pub fn bs_drive(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut want = vec![];
    for p in ctx.all("PIN=LEVEL") {
        let (n, v) = p.split_once('=').ok_or_else(|| Fail::usage(format!("drive: {p} is not PIN=0 or PIN=1")))?;
        let d = match v {
            "1" => Drive::High,
            "0" => Drive::Low,
            _ => return Err(Fail::usage(format!("drive: {p} is not PIN=0 or PIN=1"))),
        };
        want.push((n.to_string(), d));
    }
    let pol = policy(ctx);
    let (mut r, b) = with_cells(ctx, "drive")?;
    finishing(ctx, &mut r, |ctx, r| {
        let (back, warnings) = tg::drive(r.p(), &b, &pol, &want)?;
        for w in &warnings {
            ctx.warn(format!("warning: {w}"));
        }
        let mut out = vec![];
        for (n, d) in &want {
            let port = r.p().bsdl_port(n);
            let rb = b.pin(&port).input.map(|c| back[c] as u8);
            ctx.say(format!("{n}: driven {}, reads back {}", matches!(d, Drive::High) as u8, rb.map(|x| x.to_string()).unwrap_or("? (no input cell)".into())));
            out.push(json!({"pin": n, "driven": matches!(d, Drive::High) as u8, "reads_back": rb}));
        }
        ctx.put("pins", out);
        Ok(())
    })
}

pub fn bs_toggle(ctx: &mut Ctx) -> Result<(), Fail> {
    let pin = ctx.req("PIN").to_string();
    let scans = ctx.num_or("--scans", 1000) as usize;
    if scans < 2 {
        return Err(Fail::usage("--scans: 2 or more"));
    }
    let pol = policy(ctx);
    let (mut r, b) = with_cells(ctx, "toggle")?;
    finishing(ctx, &mut r, |ctx, r| {
        let (host, host_s, probe) = tg::toggle(r.p(), &b, &pol, &pin, scans)?;
        // scan k drives high when k is even; its capture sees scan k-1's level
        let want: Vec<bool> = (0..scans).map(|k| k > 0 && (k - 1) % 2 == 0).collect();
        let agree = |v: &[bool]| v.iter().zip(&want).skip(1).filter(|(a, b)| a == b).count();
        ctx.say(format!("{scans} scans toggling {pin}:"));
        ctx.say(format!("  host-driven: {:.3} s ({:.0} scans/s), {} of {} kept bits as expected", host_s, scans as f64 / host_s, agree(&host), scans - 1));
        ctx.put("host", json!({"seconds": host_s, "as_expected": agree(&host), "of": scans - 1}));
        match &probe {
            Ok((bits, s)) => {
                ctx.say(format!("  on the probe: {:.3} s ({:.0} scans/s), {} of {} kept bits as expected", s, scans as f64 / s, agree(bits), scans - 1));
                ctx.say(format!("  the two runners {}", if &host == bits { "kept the same bits" } else { "differ" }));
                ctx.put("probe", json!({"seconds": s, "as_expected": agree(bits), "of": scans - 1, "same_as_host": &host == bits}));
            }
            Err(why) => {
                ctx.say(format!("  on the probe: not run ({why})"));
                ctx.put("probe", json!({"not_run": why.to_string()}));
            }
        }
        Ok(())
    })
}
