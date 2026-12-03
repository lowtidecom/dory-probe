//! `dory pkg ...` (dulse-design docs/152 W8): the part's package as its pads, each pad's state, and pins set, through
//! the core (the part file's GPIO writes, over SWD) or boundary scan (SAMPLE and EXTEST, over JTAG). The package and
//! the pin state are lib modules (src/package.rs, src/pinstate.rs); this is the command side.
//!
//! - `pkg show`: the package, no probe. With `--bsdl` the pads are checked against the BSDL's PIN_MAP.
//! - `pkg get`: every pad's level and how the back end sees it. Reads only (inspect).
//! - `pkg set PIN=STATE ..`: pins set, read back, held `--hold S`, then everything put back (pintest).
//! - `pkg cross PIN ..`: each pin set by one back end and read by the other (pintest): the §152.6 check.
//! - `pkg take` / `pkg release`: a session's hold (the page's Take control). The core halted, the ports' clocks on,
//!   and kept that way between requests, so `pkg get` sees every pin and each `pkg set` changes pins inside the one
//!   hold. `pkg release`, or the session's end, puts every register back and resumes a core that was running.
//!
//! What may be set is decided before anything is sent (src/pinstate.rs `refusal`): not a supply, crystal, strap or
//! the debug wire's pin; within the board file's limits; and with no board file, no driving a pin the run doesn't
//! name with `--allow`.

use crate::base_cli::DapB;
use crate::bscan_cli;
use crate::cli::{Ctx, Fail};
use dory_probe::bscan::bsdl::Bsdl;
use dory_probe::cortexm;
use dory_probe::dap::Error;
use dory_probe::package::{self, Kind, Package};
use dory_probe::parts::{self, Loaded, Wire};
use dory_probe::pinstate::{self, Backend, BoardLimit, BsBackend, CoreBackend, PinRead, Via, Want};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// The package: `--package FILE.toml`, or the part's by name (`--package lqfp144`) or its only one
fn package(ctx: &Ctx, part: Option<&str>) -> Result<Package, Fail> {
    let arg = ctx.get("--package");
    if let Some(f) = arg.filter(|a| a.ends_with(".toml")) {
        return Package::parse(&ctx.read_text(f)?, f).map_err(|e| Fail::file(f, e));
    }
    let part = part.ok_or_else(|| Fail::new("no_target", "no part file was picked, so no package").hint("--part NAME, or --package FILE.toml"))?;
    let set = package::Set::builtin().map_err(|e| Fail::new("unsupported", e))?;
    set.pick(part, arg).cloned().map_err(|e| Fail::new("unsupported", e))
}

/// The run's limits on setting pins: the board file's rows, `--allow`, the part file's roles
struct Limits {
    board: Option<parts::Board>,
    allow: BTreeSet<String>,
    roles: BTreeMap<String, Vec<String>>,
}

impl Limits {
    fn new(ctx: &Ctx, part: Option<&Loaded>) -> Result<Limits, Fail> {
        let board = match ctx.get("--board") {
            Some(b) => Some(parts::Board::parse(&ctx.read_text(b)?, b).map_err(|e| Fail::file(b, e))?),
            None => None,
        };
        let allow = ctx.get("--allow").map(|s| s.split(',').map(|p| p.trim().to_ascii_uppercase()).filter(|p| !p.is_empty()).collect()).unwrap_or_default();
        let roles = part.and_then(|l| l.file.pins.as_ref()).map(|p| p.pin.iter().filter(|d| !d.roles.is_empty()).map(|d| (d.name.to_ascii_uppercase(), d.roles.clone())).collect()).unwrap_or_default();
        Ok(Limits { board, allow, roles })
    }

    /// A drive the board file allows (a `yes` row, or no row) is only for a pin that floats ("pulled, and driven when
    /// it floats", docs/147 §147.7): the pin is pulled up then down through the core first, and refused if the board
    /// holds it. A pin named with `--allow` skips the test: the run's word for it, after the schematic.
    fn needs_float_test(&self, pin: &str, want: Want) -> bool {
        want.drives() && self.board.is_some() && !self.allow.contains(&pin.to_ascii_uppercase())
    }

    fn refusal(&self, pkg: &Package, pin: &str, want: Want) -> Option<String> {
        let kind = pkg.by_name(pin).first().map(|p| p.kind);
        let roles = self.roles.get(&pin.to_ascii_uppercase()).cloned().unwrap_or_default();
        let row = self.board.as_ref().map(|b| {
            b.rows.iter().find(|r| r.pin.eq_ignore_ascii_case(pin)).map(|r| BoardLimit {
                test: match r.test {
                    parts::Test::Yes => "yes",
                    parts::Test::Pull => "pull",
                    parts::Test::Skip => "skip",
                }
                .into(),
                why: if r.why.is_empty() { r.net.clone() } else { r.why.clone() },
            })
        });
        pinstate::refusal(pin, want, kind, &roles, row.as_ref().map(|r| r.as_ref()), self.allow.contains(&pin.to_ascii_uppercase()))
    }
}

/// `PIN=STATE` words, the pin by its name or its pad number
fn wants(ctx: &Ctx, pkg: &Package) -> Result<Vec<(String, Want)>, Fail> {
    let mut out = vec![];
    for w in ctx.all("PIN=STATE") {
        let (p, s) = w.split_once('=').ok_or_else(|| Fail::usage(format!("{w}: PIN=STATE (in, up, down, high, low)")))?;
        let want = Want::parse(s).ok_or_else(|| Fail::usage(format!("{w}: the state is in, up, down, high or low")))?;
        let pad = pkg.find(p).ok_or_else(|| Fail::usage(format!("{p}: no pad of {} has that number or name", pkg.name)))?;
        out.push((pad.name.clone(), want));
    }
    Ok(out)
}

/// The io pads' names, in pad order, or the ones named on the command line
fn pin_names(ctx: &Ctx, pkg: &Package, arg: &str) -> Result<Vec<String>, Fail> {
    let named = ctx.all(arg);
    if named.is_empty() {
        return Ok(pkg.pad.iter().filter(|p| p.kind == Kind::Io).map(|p| p.name.clone()).collect());
    }
    named.iter().map(|n| pkg.find(n).map(|p| p.name.clone()).ok_or_else(|| Fail::usage(format!("{n}: no pad of {} has that number or name", pkg.name)))).collect()
}

fn pads_json(pkg: &Package, reads: &BTreeMap<String, PinRead>) -> Vec<Value> {
    pkg.pad
        .iter()
        .filter_map(|p| reads.get(&p.name).map(|r| {
            let mut v = r.json();
            v["pad"] = json!(p.n);
            v["pin"] = json!(p.name);
            v
        }))
        .collect()
}

fn say_reads(ctx: &Ctx, pkg: &Package, reads: &BTreeMap<String, PinRead>, only: Option<&[String]>) {
    for p in &pkg.pad {
        if only.is_some_and(|o| !o.contains(&p.name)) {
            continue;
        }
        if let Some(r) = reads.get(&p.name) {
            ctx.say(format!("  pad {:>4} {:<6} {}  {}", p.n, p.name, r.level.map(|l| (l as u8).to_string()).unwrap_or("?".into()), r.seen.words()));
        }
    }
}

// ------------------------------------------------------------------ show

pub fn show(ctx: &mut Ctx) -> Result<(), Fail> {
    let set = parts::active();
    let part = match ctx.get("PART") {
        Some(n) => Some(set.get(n).ok_or_else(|| Fail::usage(format!("{n}: no such part file (dory parts list: {})", set.names().join(", "))))?),
        None => None,
    };
    let pkg = package(ctx, part.map(|l| l.file.part.name.as_str()))?;
    let part = part.or_else(|| set.get(&pkg.part));
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for p in &pkg.pad {
        *kinds.entry(serde_json::to_value(p.kind).unwrap().as_str().unwrap_or("").to_string()).or_default() += 1;
    }
    ctx.say(format!("{} {} ({:?}, {} pads, {} mm body, {} mm pitch): {}", pkg.part, pkg.name, pkg.outline, pkg.pads, pkg.body_mm, pkg.pitch_mm, kinds.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", ")));
    ctx.say(format!("  from: {}", pkg.cite));
    let placed = package::layout(&pkg);
    let roles: BTreeMap<String, Vec<String>> = part.and_then(|l| l.file.pins.as_ref()).map(|p| p.pin.iter().map(|d| (d.name.clone(), d.roles.clone())).collect()).unwrap_or_default();
    for side in ["left", "bottom", "right", "top", "under"] {
        let names: Vec<String> = placed
            .iter()
            .filter(|x| serde_json::to_value(x.side).unwrap() == side)
            .filter_map(|x| pkg.by_number(&x.n).map(|p| format!("{}:{}", p.n, p.name)))
            .collect();
        if !names.is_empty() {
            ctx.say(format!("  {side}: {}", names.join(" ")));
        }
    }
    let pads: Vec<Value> = pkg
        .pad
        .iter()
        .zip(&placed)
        .map(|(p, x)| {
            json!({"n": p.n, "name": p.name, "label": p.label, "kind": p.kind, "x": x.x, "y": x.y, "w": x.w, "h": x.h, "side": x.side,
                   "roles": roles.get(&p.name).cloned().unwrap_or_default()})
        })
        .collect();
    let mut checks = Map::new();
    if let Some(l) = part {
        let bad = package::check_part(&pkg, &l.file);
        ctx.say(format!("  against the part file {}: {}", l.file.part.name, if bad.is_empty() { "every io pad a pin of it, every pin on a pad".into() } else { format!("{} differences", bad.len()) }));
        ctx.findings.extend(bad.iter().cloned());
        checks.insert("part_file".into(), json!({"part": l.file.part.name, "differences": bad}));
    }
    if let Some(b) = ctx.get("--bsdl").map(str::to_string) {
        let bsdl = Bsdl::parse(&ctx.read_text(&b)?).map_err(|e| Fail::file(&b, format!("{e:?}")))?;
        let (n, bad) = package::check_bsdl(&pkg, &bsdl);
        ctx.say(format!("  against {}'s PIN_MAP: {} ports, {}", bsdl.entity, n, if bad.is_empty() { "all on the pads the data sheet has".into() } else { format!("{} disagree", bad.len()) }));
        for x in &bad {
            ctx.say(format!("    {x}"));
        }
        ctx.findings.extend(bad.iter().cloned());
        checks.insert("bsdl".into(), json!({"entity": bsdl.entity, "ports": n, "differences": bad}));
    }
    ctx.put("package", json!({"name": pkg.name, "part": pkg.part, "outline": pkg.outline, "pads": pkg.pads, "body_mm": pkg.body_mm, "pitch_mm": pkg.pitch_mm, "rows": pkg.rows, "cols": pkg.cols, "cite": pkg.cite, "checked": pkg.checked}));
    ctx.put("pads", pads);
    ctx.put("checks", checks);
    Ok(())
}

// ------------------------------------------------------------------ the two back ends, connected

/// The core over SWD: the probe, the part, its pins and how to put the core back
struct OnCore {
    dap: DapB,
    d: Box<dyn dory_probe::link::Link>,
    part: Option<&'static Loaded>,
    core: CoreBackend,
    was_running: Option<bool>,
    /// the session's hold this request runs inside (`pkg take`): kept on, not put back, at the end
    in_hold: bool,
}

fn no_pull(part: Option<&Loaded>) -> BTreeSet<String> {
    part.and_then(|l| l.file.pins.as_ref()).map(|p| p.pin.iter().filter(|d| d.no_pull).map(|d| d.name.clone()).collect()).unwrap_or_default()
}

/// The pins' writes: `--list`, or the part file's with the board file on top (the wire's own pins left alone)
fn pin_list(ctx: &mut Ctx, part: Option<&Loaded>, wire: Wire) -> Result<dory_probe::pins::PinList, Fail> {
    if ctx.has("--list") {
        return crate::part_cli::pin_list(ctx, part, wire);
    }
    let l = part.ok_or_else(|| Fail::new("no_target", "no part file was picked, so there are no pin writes").hint("`--part NAME`, or a pin list with `--list FILE`"))?;
    let board = match ctx.get("--board") {
        Some(b) => Some(parts::Board::parse(&ctx.read_text(b)?, b).map_err(|e| Fail::file(b, e))?),
        None => None,
    };
    l.file.pin_list(board.as_ref(), Some(wire)).map_err(|e| Fail::new("unsupported", e))
}

fn on_core(ctx: &mut Ctx) -> Result<OnCore, Fail> {
    let (mut dap, d) = crate::base_cli::connect(ctx)?;
    if let Some(h) = ctx.bench.held.take() {
        let other = ctx.get("--part").filter(|p| h.part.is_some_and(|l| !l.file.part.name.eq_ignore_ascii_case(p)));
        if other.is_some() || ctx.has("--list") {
            ctx.bench.held = Some(h);
            return Err(Fail::usage("the session holds the pins of the part it took (pkg take): --part and --list can't change that; pkg release first"));
        }
        return Ok(OnCore { dap, d, part: h.part, core: h.core, was_running: Some(h.was_running), in_hold: true });
    }
    let part = if ctx.has("--list") { None } else { crate::part_cli::pick_swd(ctx, &mut dap)?.0 };
    let list = pin_list(ctx, part, Wire::Swd)?;
    Ok(OnCore { dap, d, part, core: CoreBackend::new(list, no_pull(part)), was_running: None, in_hold: false })
}

impl OnCore {
    fn halt(&mut self) -> Result<(), Fail> {
        if self.in_hold {
            return Ok(());
        }
        let running = cortexm::read32(&mut self.dap, cortexm::DHCSR)? & cortexm::S_HALT == 0;
        if running {
            cortexm::halt(&mut self.dap)?;
        }
        self.was_running = Some(running);
        Ok(())
    }

    /// The pins put back, then the core as found; inside a session's hold, the hold kept for the next request
    fn finish(self, ctx: &mut Ctx) -> Result<(), Fail> {
        let mut me = self;
        if me.in_hold {
            ctx.note("(inside the session's hold: the core stays halted and the pins stay set until pkg release)");
            ctx.put("in_hold", true);
            let held = Held { core: me.core, was_running: me.was_running == Some(true), part: me.part };
            // the record again: its put-back lets go the pins this changed first
            if let Some(s) = file_serial(ctx) {
                hold_file::write(&s, &hold_record(ctx.bench.opened.as_deref(), &held));
            }
            ctx.bench.held = Some(held);
            return Ok(());
        }
        me.finish_now(ctx)
    }

    fn finish_now(&mut self, ctx: &mut Ctx) -> Result<(), Fail> {
        let mut r = dory_probe::pins::EngineRunner { d: &mut *self.d };
        let x = self.core.restore(&mut Via::Core(&mut r));
        if self.was_running == Some(true) {
            cortexm::resume(&mut self.dap)?;
        }
        if self.was_running.is_some() {
            ctx.note(format!("(the pins' registers put back; the core {})", if self.was_running == Some(true) { "resumed" } else { "left halted, as found" }));
        }
        x.map_err(Fail::from)
    }
}


/// Boundary scan over JTAG: the adapter, its cell map, and the part file's names for the BSDL's ports
struct OnChain {
    run: bscan_cli::Run,
    bs: BsBackend,
}

fn on_chain(ctx: &mut Ctx, reset_into_debug: bool) -> Result<OnChain, Fail> {
    let mut run = bscan_cli::connect_as(ctx, reset_into_debug)?;
    let b = match bscan_cli::cells(ctx, run.part) {
        Ok(Some(b)) => b,
        Ok(None) => {
            run.finish(ctx)?;
            return Err(Fail::usage("boundary scan: --bsdl or --map (the cell map) is needed"));
        }
        Err(e) => {
            run.finish(ctx)?;
            return Err(e);
        }
    };
    let ports = run.part.and_then(|l| l.file.pins.as_ref()).map(|p| p.pin.iter().filter_map(|d| d.port.clone().map(|x| (d.name.clone(), x))).collect()).unwrap_or_default();
    Ok(OnChain { run, bs: BsBackend::new(b, ports) })
}

fn via_name(ctx: &Ctx) -> &'static str {
    match ctx.get("--via") {
        Some("bs") => "bs",
        _ => "core",
    }
}

/// Read every `secs` / 4 until `secs` is up (or Ctrl-C), each read an event: a page's view polls nothing while a
/// set is held. Returns the reads made.
fn hold(ctx: &mut Ctx, pkg: &Package, secs: f64, mut read: impl FnMut() -> Result<BTreeMap<String, PinRead>, Error>) -> Result<usize, Fail> {
    if secs <= 0.0 {
        return Ok(0);
    }
    let _g = dory_probe::interrupt::arm();
    let t0 = crate::clock::Instant::now();
    let mut n = 0;
    ctx.note(format!("holding for {secs} s (Ctrl-C ends it early), then putting the pins back"));
    while t0.elapsed().as_secs_f64() < secs && !dory_probe::interrupt::hit() {
        crate::clock::sleep(Duration::from_millis(250));
        let r = read()?;
        n += 1;
        ctx.event(json!({"kind": "pins", "t_s": t0.elapsed().as_secs_f64(), "pads": pads_json(pkg, &r)}));
    }
    Ok(n)
}

// ------------------------------------------------------------------ get

pub fn get(ctx: &mut Ctx) -> Result<(), Fail> {
    let via = via_name(ctx);
    ctx.put("via", via);
    if via == "core" {
        let setup = ctx.has("--setup");
        let mut oc = on_core(ctx)?;
        let in_hold = oc.in_hold;
        let x = (|| -> Result<_, Fail> {
            let pkg = package(ctx, oc.part.map(|l| l.file.part.name.as_str()))?;
            let names = pin_names(ctx, &pkg, "PIN")?;
            if setup && !in_hold {
                oc.halt()?;
                // a set of nothing: saves, and turns the setup (the ports' clocks) on
                let mut r = dory_probe::pins::EngineRunner { d: &mut *oc.d };
                oc.core.set(&mut Via::Core(&mut r), &[])?;
            }
            let mut r = dory_probe::pins::EngineRunner { d: &mut *oc.d };
            let reads = oc.core.read(&mut Via::Core(&mut r), &names)?;
            Ok((pkg, reads))
        })();
        let fin = oc.finish(ctx);
        let (pkg, reads) = x?;
        fin?;
        let how = if in_hold {
            "inside the session's hold: the core halted, the ports' clocks on"
        } else if setup {
            "with the setup on (core halted, the ports' clocks on, then all put back as found)"
        } else {
            "the core left as it was, nothing written"
        };
        ctx.say(format!("{} {}, by the core's registers ({} pins; {how}):", pkg.part, pkg.name, reads.len()));
        say_reads(ctx, &pkg, &reads, None);
        ctx.put("package", &pkg.name);
        ctx.put("pads", pads_json(&pkg, &reads));
        return Ok(());
    }
    if ctx.has("--setup") {
        return Err(Fail::usage("--setup is the core's: boundary scan reads every pad with no clocks to turn on"));
    }
    let mut ch = on_chain(ctx, false)?;
    let x = (|| -> Result<_, Fail> {
        let pkg = package(ctx, ch.run.part.map(|l| l.file.part.name.as_str()))?;
        let names = pin_names(ctx, &pkg, "PIN")?;
        let reads = ch.bs.read(&mut Via::Chain(ch.run.p()), &names)?;
        Ok((pkg, reads))
    })();
    let fin = ch.run.finish(ctx);
    let (pkg, reads) = x?;
    fin?;
    ctx.say(format!("{} {}, by SAMPLE ({} pins; 'driven' is the core's output enable as the control cells capture it, pulls aren't seen):", pkg.part, pkg.name, reads.len()));
    say_reads(ctx, &pkg, &reads, None);
    let missing: Vec<String> = pin_names(ctx, &pkg, "PIN")?.into_iter().filter(|n| !reads.contains_key(n)).collect();
    if !missing.is_empty() {
        ctx.say(format!("  no boundary cells (not in the BSDL under these names; the JTAG pins never are): {}", missing.join(" ")));
        ctx.put("no_cells", &missing);
    }
    ctx.put("package", &pkg.name);
    ctx.put("pads", pads_json(&pkg, &reads));
    Ok(())
}

// ------------------------------------------------------------------ set

/// The floating test before a drive (Limits::needs_float_test): the pin pulled up, read, pulled down, read, through
/// the core's registers; then the registers put back. Err with the refusal if the pin doesn't follow both pulls.
fn float_test(ctx: &mut Ctx, core: &mut CoreBackend, via: &mut Via, pin: &str) -> Result<(), Fail> {
    let p = [pin.to_string()];
    // inside a hold, the registers go back to where the hold had them, not as found
    let held = core.holding().then(|| core.now());
    core.set(via, &[(pin.to_string(), Want::Up)])?;
    let up = core.read(via, &p)?.get(pin).and_then(|r| r.level);
    core.set(via, &[(pin.to_string(), Want::Down)])?;
    let down = core.read(via, &p)?.get(pin).and_then(|r| r.level);
    match &held {
        Some(regs) => core.back_to(via, regs)?,
        None => core.restore(via)?,
    }
    let lv = |x: Option<bool>| x.map(|l| (l as u8).to_string()).unwrap_or("?".into());
    if up == Some(true) && down == Some(false) {
        ctx.note(format!("{pin}: follows the pull up and the pull down, so nothing on the board holds it: driving it"));
        return Ok(());
    }
    Err(Fail::from(Error::Refused(format!(
        "{pin}: the board holds it (reads {} pulled up, {} pulled down), and the board file allows a drive only on a pin that floats; --allow {pin} after checking the schematic",
        lv(up),
        lv(down)
    ))))
}

fn check_wants(ctx: &mut Ctx, pkg: &Package, lim: &Limits, be: &dyn Backend, want: &[(String, Want)]) -> Result<(), Fail> {
    for (p, w) in want {
        if let Some(why) = lim.refusal(pkg, p, *w).or_else(|| be.cannot(p, *w)) {
            return Err(Fail::from(Error::Refused(format!("{p}={}: {why}", w.name()))));
        }
        if let Some(n) = be.note(p, *w) {
            ctx.note(format!("{p}: {n}"));
        }
    }
    Ok(())
}

fn say_set(ctx: &mut Ctx, pkg: &Package, want: &[(String, Want)], reads: &BTreeMap<String, PinRead>, be: &dyn Backend) {
    let mut out = vec![];
    for (p, w) in want {
        let r = reads.get(p);
        let level = r.and_then(|r| r.level);
        let ok = match w {
            Want::High => level == Some(true),
            Want::Low => level == Some(false),
            _ => true,
        };
        ctx.say(format!(
            "{p} (pad {}) {}: reads {}, {}{}",
            pkg.by_name(p).first().map(|d| d.n.as_str()).unwrap_or("?"),
            w.name(),
            level.map(|l| (l as u8).to_string()).unwrap_or("?".into()),
            r.map(|r| r.seen.words()).unwrap_or_default(),
            if ok { "" } else { "  <- not the level it was driven to: something on the board holds it" }
        ));
        if !ok {
            ctx.findings.push(format!("{p} driven {} by {} reads {}", w.name(), be.name(), level.map(|l| (l as u8).to_string()).unwrap_or("?".into())));
        }
        out.push(json!({"pin": p, "want": w, "read": r.map(|r| r.json()), "note": be.note(p, *w)}));
    }
    ctx.put("set", out);
}

pub fn set(ctx: &mut Ctx) -> Result<(), Fail> {
    let via = via_name(ctx);
    let secs = ctx.float_or("--hold", 0.0);
    ctx.put("via", via);
    if via == "core" {
        let mut oc = on_core(ctx)?;
        let pkg = package(ctx, oc.part.map(|l| l.file.part.name.as_str()))?;
        let want = wants(ctx, &pkg)?;
        let lim = Limits::new(ctx, oc.part)?;
        check_wants(ctx, &pkg, &lim, &oc.core, &want)?;
        let names = pin_names(ctx, &pkg, "--no-such-arg")?;
        oc.halt()?;
        let x = (|| -> Result<_, Fail> {
            let mut r = dory_probe::pins::EngineRunner { d: &mut *oc.d };
            for (p, w) in &want {
                if lim.needs_float_test(p, *w) {
                    float_test(ctx, &mut oc.core, &mut Via::Core(&mut r), p)?;
                }
            }
            oc.core.set(&mut Via::Core(&mut r), &want)?;
            let reads = oc.core.read(&mut Via::Core(&mut r), &names)?;
            say_set(ctx, &pkg, &want, &reads, &oc.core);
            let n = hold(ctx, &pkg, secs, || oc.core.read(&mut Via::Core(&mut dory_probe::pins::EngineRunner { d: &mut *oc.d }), &names))?;
            Ok((reads, n))
        })();
        let in_hold = oc.in_hold;
        let fin = oc.finish(ctx);
        let (reads, n) = x?;
        fin?;
        ctx.put("pads", pads_json(&pkg, &reads));
        ctx.put("held", json!({"seconds": secs, "reads": n}));
        ctx.put("put_back", !in_hold);
        return Ok(());
    }
    let mut ch = on_chain(ctx, true)?;
    let x = (|| -> Result<_, Fail> {
        let pkg = package(ctx, ch.run.part.map(|l| l.file.part.name.as_str()))?;
        let want = wants(ctx, &pkg)?;
        let lim = Limits::new(ctx, ch.run.part)?;
        check_wants(ctx, &pkg, &lim, &ch.bs, &want)?;
        if let Some(c) = ch.bs.compliance() {
            ctx.note(format!("EXTEST runs with {c} held (the BSDL's compliance pattern): the part is in reset while these pins are driven"));
        }
        let names = pin_names(ctx, &pkg, "--no-such-arg")?;
        if want.iter().any(|(p, w)| lim.needs_float_test(p, *w)) {
            let list = pin_list(ctx, ch.run.part, Wire::Jtag)?;
            let mut core = CoreBackend::new(list, no_pull(ch.run.part));
            for (p, w) in &want {
                if lim.needs_float_test(p, *w) {
                    let r = float_test(ctx, &mut core, &mut Via::Chain(ch.run.p()), p);
                    core.restore(&mut Via::Chain(ch.run.p()))?;
                    r?;
                }
            }
        }
        let r = (|| -> Result<_, Fail> {
            ch.bs.set(&mut Via::Chain(ch.run.p()), &want)?;
            let reads = ch.bs.read(&mut Via::Chain(ch.run.p()), &names)?;
            say_set(ctx, &pkg, &want, &reads, &ch.bs);
            let n = hold(ctx, &pkg, secs, || ch.bs.read(&mut Via::Chain(ch.run.p()), &names))?;
            Ok((reads, n))
        })();
        let back = ch.bs.restore(&mut Via::Chain(ch.run.p()));
        let (reads, n) = r?;
        back?;
        Ok((pkg, reads, n))
    })();
    let fin = ch.run.finish(ctx);
    let (pkg, reads, n) = x?;
    fin?;
    ctx.put("pads", pads_json(&pkg, &reads));
    ctx.put("held", json!({"seconds": secs, "reads": n}));
    ctx.put("put_back", true);
    Ok(())
}

// ------------------------------------------------------------------ take control (a session's hold)

/// A session's hold on the pins (`pkg take`), kept in its bench between requests: the core backend with what it
/// saved, whether the core was running, and the part whose pins these are
pub struct Held {
    core: CoreBackend,
    was_running: bool,
    part: Option<&'static Loaded>,
}

impl Held {
    pub fn part_name(&self) -> Option<&str> {
        self.part.map(|l| l.file.part.name.as_str())
    }
}

/// What a hold's record on file says: enough for another process to put the pins back and resume the core, if the
/// one holding them dies (the page's tab killed, `dory serve` killed). JSON, the same on the page (kept in its
/// browser storage) as on the native side (in the temp folder, by probe serial).
pub fn hold_record(probe: Option<&str>, h: &Held) -> Value {
    json!({
        "format": 1,
        "kind": "dory pkg hold",
        "probe": probe,
        "part": h.part_name(),
        "was_running": h.was_running,
        "pid": hold_file::pid(),
        "put_back": h.core.put_back_writes().unwrap_or_default().iter().map(|(a, v)| [format!("{a:#010x}"), format!("{v:#010x}")]).collect::<Vec<_>>(),
    })
}

/// The hold's record in the temp folder, by probe serial (native only: the page has no temp folder, and keeps its
/// own copy in browser storage)
pub mod hold_file {
    use serde_json::Value;

    #[cfg(not(target_family = "wasm"))]
    fn path(serial: &str) -> std::path::PathBuf {
        crate::vfs::temp_dir().join(format!("dory-hold-{}.json", serial.chars().filter(char::is_ascii_alphanumeric).collect::<String>()))
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn pid() -> Option<u32> {
        Some(std::process::id())
    }
    #[cfg(target_family = "wasm")]
    pub fn pid() -> Option<u32> {
        None
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn write(serial: &str, v: &Value) {
        let _ = std::fs::write(path(serial), v.to_string());
    }
    #[cfg(not(target_family = "wasm"))]
    pub fn read(serial: &str) -> Option<Value> {
        serde_json::from_str(&std::fs::read_to_string(path(serial)).ok()?).ok()
    }
    #[cfg(not(target_family = "wasm"))]
    pub fn remove(serial: &str) {
        let _ = std::fs::remove_file(path(serial));
    }

    #[cfg(target_family = "wasm")]
    pub fn write(_serial: &str, _v: &Value) {}
    #[cfg(target_family = "wasm")]
    pub fn read(_serial: &str) -> Option<Value> {
        None
    }
    #[cfg(target_family = "wasm")]
    pub fn remove(_serial: &str) {}
}

/// The record's writes, checked: pairs of 0x words
fn record_writes(v: &Value) -> Result<Vec<(u32, u32)>, String> {
    let w = v["put_back"].as_array().ok_or("no put_back list")?;
    w.iter()
        .map(|p| {
            let n = |x: &Value| x.as_str().and_then(|s| s.strip_prefix("0x")).and_then(|s| u32::from_str_radix(s, 16).ok());
            match (n(&p[0]), n(&p[1])) {
                (Some(a), Some(b)) => Ok((a, b)),
                _ => Err(format!("{p}: not [\"0xADDR\", \"0xVALUE\"]")),
            }
        })
        .collect()
}

/// A probe's serial, for the hold file; none on a simulated bench (tests run side by side)
fn file_serial(ctx: &Ctx) -> Option<String> {
    if ctx.bench.is_fake() {
        return None;
    }
    ctx.bench.opened.clone()
}

/// `pkg take`: halt, save, the setup on, and keep it all for the session's next requests
pub fn take(ctx: &mut Ctx) -> Result<(), Fail> {
    if !ctx.bench.is_session() {
        return Err(Fail::usage("pkg take holds the pins across requests, so it's for a session (dory serve, the page); on the command line: pkg get --setup, or pkg set PIN=STATE --hold S"));
    }
    let mut oc = on_core(ctx)?;
    let again = oc.in_hold;
    let x = (|| -> Result<_, Fail> {
        let pkg = package(ctx, oc.part.map(|l| l.file.part.name.as_str()))?;
        let names = pin_names(ctx, &pkg, "--no-such-arg")?;
        oc.halt()?;
        let mut r = dory_probe::pins::EngineRunner { d: &mut *oc.d };
        oc.core.set(&mut Via::Core(&mut r), &[])?;
        let reads = oc.core.read(&mut Via::Core(&mut r), &names)?;
        Ok((pkg, reads))
    })();
    let (pkg, reads) = match x {
        Ok(v) => v,
        Err(e) => {
            // nothing kept: put back what was done
            if !again {
                let _ = oc.finish_now(ctx);
            } else {
                let _ = oc.finish(ctx);
            }
            return Err(e);
        }
    };
    let was_running = oc.was_running == Some(true);
    let held = Held { core: oc.core, was_running, part: oc.part };
    let rec = hold_record(ctx.bench.opened.as_deref(), &held);
    if let Some(s) = file_serial(ctx) {
        hold_file::write(&s, &rec);
    }
    ctx.bench.held = Some(held);
    ctx.say(format!(
        "{} {}: {} (the core {}, the ports' clocks on); pkg set changes pins inside it, pkg release puts everything back:",
        pkg.part,
        pkg.name,
        if again { "already held" } else { "held" },
        if was_running { "halted, and resumed at release" } else { "was halted already, and stays so at release" },
    ));
    say_reads(ctx, &pkg, &reads, None);
    ctx.put("via", "core");
    ctx.put("package", &pkg.name);
    ctx.put("pads", pads_json(&pkg, &reads));
    ctx.put("in_hold", true);
    ctx.put("was_running", was_running);
    ctx.put("record", rec);
    Ok(())
}

/// `pkg release`: the session's hold put back; or, with none, a record a dead process left (`--left FILE`, or the
/// temp folder's for this probe)
pub fn release(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut dap, mut d) = crate::base_cli::connect(ctx)?;
    if let Some(mut h) = ctx.bench.held.take() {
        let mut r = dory_probe::pins::EngineRunner { d: &mut *d };
        if let Err(e) = h.core.restore(&mut Via::Core(&mut r)) {
            ctx.bench.held = Some(h);
            return Err(e.into());
        }
        if h.was_running {
            cortexm::resume(&mut dap)?;
        }
        if let Some(s) = file_serial(ctx) {
            hold_file::remove(&s);
        }
        ctx.say(format!("released: every pin register and the ports' clocks put back as found; the core {}", if h.was_running { "resumed" } else { "left halted, as found" }));
        ctx.put("released", "session");
        ctx.put("resumed", h.was_running);
        return Ok(());
    }
    let (rec, from) = match ctx.get("--left") {
        Some(f) => (serde_json::from_str::<Value>(&ctx.read_text(f)?).map_err(|e| Fail::file(f, e.to_string()))?, f.to_string()),
        None => match file_serial(ctx).and_then(|s| hold_file::read(&s)) {
            Some(v) => (v, "the temp folder's record".to_string()),
            None => {
                ctx.say("nothing held: no hold in this session and no record of one left on this probe");
                ctx.put("released", Value::Null);
                return Ok(());
            }
        },
    };
    if rec["kind"] != "dory pkg hold" {
        return Err(Fail::file(&from, "not a dory pkg hold record"));
    }
    if let (Some(p), Some(o)) = (rec["probe"].as_str(), ctx.bench.opened.as_deref()) {
        if p != o && !ctx.bench.is_fake() {
            return Err(Fail::usage(format!("{from}: a hold on probe {p}, not this one ({o})")));
        }
    }
    let writes = record_writes(&rec).map_err(|e| Fail::file(&from, e))?;
    let mut r = dory_probe::pins::EngineRunner { d: &mut *d };
    dory_probe::pins::restore_writes(&mut r, &writes)?;
    let resume = rec["was_running"] == true && cortexm::read32(&mut dap, cortexm::DHCSR)? & cortexm::S_HALT != 0;
    if resume {
        cortexm::resume(&mut dap)?;
    }
    if ctx.get("--left").is_none() {
        if let Some(s) = file_serial(ctx) {
            hold_file::remove(&s);
        }
    }
    ctx.say(format!(
        "released a hold left by {} (from {from}): {} registers put back; the core {}",
        rec["pid"].as_u64().map(|p| format!("process {p}")).unwrap_or("an earlier page".into()),
        writes.len(),
        if resume { "resumed" } else { "left as it is" }
    ));
    ctx.put("released", "left");
    ctx.put("resumed", resume);
    Ok(())
}

/// Commands that would undo or break a session's hold from under it: refused while one is on
pub fn breaks_hold(name: &str, words: &[String]) -> Option<&'static str> {
    let bs = words.windows(2).any(|w| w[0] == "--via" && w[1] == "bs");
    if name.starts_with("bus ") || name == "pkg cross" {
        return Some("it sets pins and puts them back on its own");
    }
    if name.starts_with("pkg ") && bs {
        return Some("boundary scan over JTAG, and EXTEST holds the part in reset");
    }
    let runs = ["go", "reset", "run-ram", "stub", "bootsel", "reboot", "pins", "pins find", "check", "doctor"];
    if runs.contains(&name) || name.starts_with("flash") || name.starts_with("bs ") || name.starts_with("e200") {
        return Some("it runs, resets or reconfigures the part");
    }
    None
}

// ------------------------------------------------------------------ cross

/// One step of the cross check: a pin set by one back end, read by both
fn row(by: &str, pin: &str, want: Want, setter: Option<&PinRead>, other: Option<&PinRead>, other_why: Option<String>) -> (Value, bool, String) {
    let lv = |r: Option<&PinRead>| r.and_then(|r| r.level);
    let want_level = match want {
        Want::High => Some(true),
        Want::Low => Some(false),
        _ => None,
    };
    // agree: the two back ends read the same level; a drive also reads the level it was driven to
    let both = lv(setter).is_some() && lv(other).is_some();
    let agree = match (both, want_level) {
        (true, Some(l)) => lv(setter) == Some(l) && lv(other) == Some(l),
        (true, None) => lv(setter) == lv(other),
        (false, Some(l)) => lv(setter) == Some(l),
        (false, None) => true,
    };
    let s = |r: Option<&PinRead>| r.map(|r| format!("{} ({})", r.level.map(|l| (l as u8).to_string()).unwrap_or("?".into()), r.seen.words())).unwrap_or("-".into());
    let other_by = if by == "core" { "bs" } else { "core" };
    let line = format!(
        "  {pin:<6} {by:>4} sets {:<5} {by} reads {:<34} {other_by} reads {}{}",
        want.name(),
        s(setter),
        other_why.clone().unwrap_or_else(|| s(other)),
        if agree { "" } else { "   <- DISAGREE" }
    );
    let v = json!({"pin": pin, "set_by": by, "want": want, "setter_read": setter.map(|r| r.json()), "other_read": other.map(|r| r.json()), "other_not_read": other_why, "agree": agree});
    (v, agree, line)
}

pub fn cross(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut ch = on_chain(ctx, true)?;
    let x = (|| -> Result<_, Fail> {
        let pkg = package(ctx, ch.run.part.map(|l| l.file.part.name.as_str()))?;
        let pins = pin_names(ctx, &pkg, "PIN")?;
        let lim = Limits::new(ctx, ch.run.part)?;
        let list = pin_list(ctx, ch.run.part, Wire::Jtag)?;
        let mut core = CoreBackend::new(list, no_pull(ch.run.part));
        let compliance = ch.bs.compliance();
        ctx.say(format!("{} {}: each pin set through the core then read by SAMPLE, then driven by EXTEST and read back:", pkg.part, pkg.name));
        let (mut rows, mut agree, mut skipped) = (vec![], 0, vec![]);
        for p in &pins {
            let mut pulled: BTreeMap<&str, Option<bool>> = BTreeMap::new();
            for w in [Want::Up, Want::Down, Want::Float, Want::High, Want::Low] {
                if w.drives() && lim.needs_float_test(p, w) && !(pulled.get("up") == Some(&Some(true)) && pulled.get("down") == Some(&Some(false))) {
                    skipped.push(json!({"pin": p, "set_by": "core", "want": w, "why": "the board holds it (it didn't follow both pulls just now) and the board file drives only a pin that floats"}));
                    continue;
                }
                if let Some(why) = lim.refusal(&pkg, p, w).or_else(|| core.cannot(p, w)) {
                    skipped.push(json!({"pin": p, "set_by": "core", "want": w, "why": why}));
                    continue;
                }
                core.set(&mut Via::Chain(ch.run.p()), &[(p.clone(), w)])?;
                let c = core.read(&mut Via::Chain(ch.run.p()), std::slice::from_ref(p))?;
                let b = ch.bs.read(&mut Via::Chain(ch.run.p()), std::slice::from_ref(p))?;
                if !w.drives() {
                    pulled.insert(w.name(), c.get(p).and_then(|r| r.level));
                }
                let (v, ok, line) = row("core", p, w, c.get(p), b.get(p), None);
                ctx.say(line);
                agree += ok as usize;
                rows.push(v);
            }
            core.restore(&mut Via::Chain(ch.run.p()))?;
            for w in [Want::High, Want::Low] {
                if lim.needs_float_test(p, w) && !(pulled.get("up") == Some(&Some(true)) && pulled.get("down") == Some(&Some(false))) {
                    skipped.push(json!({"pin": p, "set_by": "bs", "want": w, "why": "the board holds it (it didn't follow both pulls) and the board file drives only a pin that floats"}));
                    continue;
                }
                if let Some(why) = lim.refusal(&pkg, p, w).or_else(|| ch.bs.cannot(p, w)) {
                    skipped.push(json!({"pin": p, "set_by": "bs", "want": w, "why": why}));
                    continue;
                }
                let r = (|| -> Result<_, Fail> {
                    ch.bs.set(&mut Via::Chain(ch.run.p()), &[(p.clone(), w)])?;
                    let b = ch.bs.read(&mut Via::Chain(ch.run.p()), std::slice::from_ref(p))?;
                    // the core can't be asked while the compliance pattern holds the part in reset
                    let (c, why) = match &compliance {
                        Some(cp) => (None, Some(format!("not read: EXTEST holds {cp}, so the core is in reset"))),
                        None => (core.read(&mut Via::Chain(ch.run.p()), std::slice::from_ref(p))?.remove(p), None),
                    };
                    Ok((b, c, why))
                })();
                let back = ch.bs.restore(&mut Via::Chain(ch.run.p()));
                let (b, c, why) = r?;
                back?;
                let (v, ok, line) = row("bs", p, w, b.get(p), c.as_ref(), why);
                ctx.say(line);
                agree += ok as usize;
                rows.push(v);
            }
        }
        Ok((rows, agree, skipped))
    })();
    let fin = ch.run.finish(ctx);
    let (rows, agree, skipped) = x?;
    fin?;
    ctx.say(format!("{} of {} steps agree; {} skipped (refused)", agree, rows.len(), skipped.len()));
    for s in &skipped {
        ctx.note(format!("  skipped {} {} by {}: {}", s["pin"].as_str().unwrap_or(""), s["want"].as_str().unwrap_or(""), s["set_by"].as_str().unwrap_or(""), s["why"].as_str().unwrap_or("")));
    }
    for r in rows.iter().filter(|r| r["agree"] == false) {
        ctx.findings.push(format!("{} set {} by {}: the back ends disagree", r["pin"].as_str().unwrap_or(""), r["want"].as_str().unwrap_or(""), r["set_by"].as_str().unwrap_or("")));
    }
    ctx.put("steps", rows);
    ctx.put("agree", agree);
    ctx.put("skipped", skipped);
    Ok(())
}

// ------------------------------------------------------------------ buses (docs/152 W9)

/// A bus pin's refusal: the pad and the part file's rules, then the board file. A bus drives its pins, so a pin
/// with no board file row (or no board file) needs `--allow`; the floating test isn't used, since an I2C line with
/// its pull-ups on the board never floats. An input (SPI's MISO) is only read, so the part file's rules are all
/// that apply to it.
fn bus_refusal(lim: &Limits, pkg: &Package, pin: &str, input: bool) -> Option<String> {
    if let Some(r) = lim.refusal(pkg, pin, Want::Up) {
        return Some(r);
    }
    if input {
        return None;
    }
    let allowed = lim.allow.contains(&pin.to_ascii_uppercase());
    let row = lim.board.as_ref().and_then(|b| b.rows.iter().find(|r| r.pin.eq_ignore_ascii_case(pin)));
    match row {
        _ if allowed => None,
        Some(r) if r.test == parts::Test::Yes => None,
        Some(r) => Some(format!("{pin}: the board file has it as `{}` ({}), not a pin a bus may drive", if r.test == parts::Test::Pull { "pull" } else { "skip" }, if r.why.is_empty() { &r.net } else { &r.why })),
        None => Some(format!("{pin}: a bus drives its pins, and no board file row says {pin} may be driven; pass --allow {pin} after checking the schematic")),
    }
}

/// Whether `pin` is the bus's input only (SPI's --miso)
fn bus_input(ctx: &Ctx, pin: &str) -> bool {
    ctx.get("--miso").is_some_and(|m| m.eq_ignore_ascii_case(pin))
}

/// Run one bus transaction on the run's back end, the pins put back after; (samples, seconds, a line about speed)
/// `calibrate`: before the run, time single writes on that bus pin on the probe and hand the cost (us) to `make`,
/// which builds the ops instead (the UART: each bit's wait less one write)
type MakeOps<'a> = Option<&'a dyn Fn(u32) -> Vec<dory_probe::bus::Op>>;

fn bus_run(ctx: &mut Ctx, names: &[&str], ops: &[dory_probe::bus::Op], rise: &[usize]) -> Result<(Vec<bool>, f64, (String, Value)), Fail> {
    bus_run_with(ctx, names, ops, None, None, rise)
}

/// `--pull up|none`: up (the default) unless none
fn bus_pull(ctx: &Ctx) -> Result<bool, Fail> {
    match ctx.get("--pull") {
        None | Some("up") => Ok(true),
        Some("none") => Ok(false),
        Some(x) => Err(Fail::usage(format!("--pull {x}: up or none"))),
    }
}

/// The GPIO's weak pull-up on an STM32F4 (data sheet R_PU: 30 to 50 kOhm, 40 typical)
const PULL_UP_OHMS: f64 = 40e3;

/// What the pull on the released lines was, said once with the result: which was used, and for I2C what the
/// internal pull-up alone allows. `rise`: the core's check (each line driven low, let go, sampled until it reads 1).
fn say_pull(ctx: &mut Ctx, speed: &Value, i2c: bool) {
    let p = &speed["pull"];
    ctx.note(format!("pull: {}", p["used"].as_str().unwrap_or("?")));
    // said when asked for by name: the default's `pull` field says it already, without a warning on every bs run
    if ctx.get("--pull") == Some("up") && speed["via"] == "bs" {
        ctx.warn("--pull up on boundary scan: a BSDL has no pull cells, so a released line is the output turned off and only the board's own pull-ups lift it");
    }
    if p["asked"] == "none" && i2c {
        ctx.warn("--pull none: a released line floats, so I2C needs the board's own pull-ups (4.7 kOhm to 3.3 V is usual)");
    }
    if let Some(r) = speed.get("rise").filter(|r| !r.is_null()) {
        for l in r["lines"].as_array().into_iter().flatten() {
            ctx.note(format!("  {}: {}", l["pin"].as_str().unwrap_or("?"), l["words"].as_str().unwrap_or("")));
        }
        if let Some(n) = r["note"].as_str() {
            ctx.note(n);
        }
    }
}

fn bus_run_with(ctx: &mut Ctx, names: &[&str], ops: &[dory_probe::bus::Op], calibrate: Option<usize>, make: MakeOps, rise: &[usize]) -> Result<(Vec<bool>, f64, (String, Value)), Fail> {
    use dory_probe::bus::{BsBus, CoreBus, Op, PinBus};
    let up = bus_pull(ctx)?;
    let cap = crate::la_cli::BusCap::from_ctx(ctx)?;
    if bus_via(ctx) == "core-direct" {
        let mut oc = on_core(ctx)?;
        let pkg = package(ctx, oc.part.map(|l| l.file.part.name.as_str()))?;
        let lim = Limits::new(ctx, oc.part)?;
        for n in names {
            if let Some(why) = bus_refusal(&lim, &pkg, n, bus_input(ctx, n)) {
                return Err(Fail::from(Error::Refused(why)));
            }
        }
        let mut bus = CoreBus::new(oc.core.list.clone(), names).map_err(|e| Fail::new("unsupported", e))?;
        bus.pull_up = up;
        oc.halt()?;
        let x = (|| -> Result<_, Fail> {
            let mut r = dory_probe::pins::TimedEngine { d: &mut *oc.d, probe_us: 0 };
            // the pins saved first (bus.run's first call), so the transaction's own time is its scripts alone
            bus.run(&mut Via::Core(&mut r), &[])?;
            // the rise check: the time a sample takes on the probe, then each line driven low, let go onto its
            // pull, and sampled back to back until it reads 1
            let rise = if up && !rise.is_empty() {
                use dory_probe::pins::Runner;
                // N reads in one transfer, back to back; their time from two runs' difference on the probe
                const N: usize = 200;
                r.probe_us = 0;
                r.run(&bus.sample_steps(rise[0], 8))?;
                let t8 = r.probe_us;
                r.probe_us = 0;
                r.run(&bus.sample_steps(rise[0], N as u32 + 8))?;
                let per = r.probe_us.saturating_sub(t8) as f64 / N as f64;
                let mut lines = vec![];
                for &k in rise {
                    let (steps, bit) = bus.rise_steps(k, N as u32);
                    let got = r.run(&steps)?;
                    let words = got.last().cloned().unwrap_or_default();
                    lines.push((k, words.iter().position(|w| w >> bit & 1 == 1)));
                }
                Some((per, N, lines))
            } else {
                None
            };
            let cost = match calibrate {
                Some(pin) => {
                    let mut t = [0u64; 2];
                    for (k, n) in [20usize, 220].into_iter().enumerate() {
                        r.probe_us = 0;
                        let cal: Vec<Op> = dory_probe::bus::uart_calibration(n).into_iter().map(|o| match o { Op::Set(_, l) => Op::Set(pin, l), x => x }).collect();
                        bus.run(&mut Via::Core(&mut r), &cal)?;
                        t[k] = r.probe_us;
                    }
                    Some(((t[1].saturating_sub(t[0])) as f64 / 200.0 - 1.0).max(0.0) as u32)
                }
                None => None,
            };
            let ops: Vec<Op> = match (cost, &make) {
                (Some(c), Some(f)) => f(c),
                _ => ops.to_vec(),
            };
            r.probe_us = 0;
            let t0 = crate::clock::Instant::now();
            let s = match &cap {
                // docs/153: the capture starts at the transaction's first script (its LASTART op)
                Some(c) => {
                    c.arm_start(&mut *r.d)?;
                    let mut lr = dory_probe::la::StartRunner { d: &mut *r.d, probe_us: 0, started: false, scripts: 0 };
                    let s = bus.run(&mut Via::Core(&mut lr), &ops)?;
                    r.probe_us += lr.probe_us;
                    s
                }
                None => bus.run(&mut Via::Core(&mut r), &ops)?,
            };
            let secs = t0.elapsed().as_secs_f64();
            let probe_s = r.probe_us as f64 / 1e6;
            bus.restore(&mut Via::Core(&mut r))?;
            if cap.is_some() {
                crate::la_cli::BusCap::fetch(&mut *r.d)?;
            }
            Ok((s, secs, probe_s, cost, ops.iter().filter(|o| matches!(o, Op::Set(..))).count(), rise))
        })();
        let fin = oc.finish(ctx);
        let (s, secs, probe_s, cost, edges, rise) = x?;
        fin?;
        let edge_us = probe_s * 1e6 / (edges.max(1) as f64);
        let line = format!("core-direct: {edges} edges in {:.1} ms on the probe ({:.0} edges/s; {:.1} ms with USB)", probe_s * 1e3, edges as f64 / probe_s.max(1e-9), secs * 1e3);
        let rise = rise.map(|(per, n, lines)| {
            let ls: Vec<Value> = lines
                .iter()
                .map(|(k, at)| {
                    let words = match at {
                        Some(0) => format!("let go from low, read 1 on the first read after: it rose in under {per:.0} us, a read's time on the probe, which is as fine as the probe can time it (~40 kOhm into a few pF is a fraction of a us; a scope gives the real rise)"),
                        Some(i) => format!("let go from low, read 1 at read {} of {n} (each {per:.1} us on the probe): it rose in about {:.0} us, slow for I2C (a big bus capacitance, or something pulling against it)", i + 1, per * (*i + 1) as f64),
                        None => format!("let go from low, still 0 after {n} samples ({:.0} us): something holds it low, or there's no pull to lift it", per * n as f64),
                    };
                    json!({"pin": names[*k], "high_at_sample": at.map(|i| i + 1), "within_us": at.map(|i| per * (i + 1) as f64), "words": words})
                })
                .collect();
            // I2C rise is 30 to 70%: 0.8473 R C; standard mode allows 1000 ns, fast mode 300 ns
            let c_std = 1000e-9 / (0.8473 * PULL_UP_OHMS) * 1e12;
            let c_fast = 300e-9 / (0.8473 * PULL_UP_OHMS) * 1e12;
            let note = format!(
                "if the board has no pull-ups of its own, the GPIO's ~40 kOhm pull-up (30-50k) alone sets the rise: I2C's 1 us standard-mode rise then allows about {c_std:.0} pF of bus, and 400 kHz's 300 ns about {c_fast:.0} pF, so fit 4.7 kOhm for a real device or a longer bus. At this bit-bang's {edge_us:.0} us an edge (about {:.1} kHz SCL) the pull-up isn't what limits it.",
                1e3 / (4.0 * edge_us)
            );
            json!({"sample_us": per, "lines": ls, "note": note, "pull_up_ohms_typ": PULL_UP_OHMS, "max_bus_pf_standard": c_std, "max_bus_pf_fast": c_fast})
        });
        let pull = json!({"asked": if up { "up" } else { "none" }, "used": if up { "the GPIO's weak pull-up (~40 kOhm) on each released line" } else { "none: a released line is an input with no pull" }});
        let v = json!({"via": "core-direct", "edges": edges, "seconds": secs, "probe_s": probe_s, "edges_per_s": edges as f64 / probe_s.max(1e-9), "bit_cost_us": cost, "pull": pull, "rise": rise});
        return Ok((s, probe_s, (line, v)));
    }
    if let Some(c) = &cap {
        c.arm_edge(ctx)?;
    }
    let mut ch = on_chain(ctx, true)?;
    let x = (|| -> Result<_, Fail> {
        let pkg = package(ctx, ch.run.part.map(|l| l.file.part.name.as_str()))?;
        let lim = Limits::new(ctx, ch.run.part)?;
        for n in names {
            if let Some(why) = bus_refusal(&lim, &pkg, n, bus_input(ctx, n)) {
                return Err(Fail::from(Error::Refused(why)));
            }
        }
        let ports: Vec<String> = names.iter().map(|n| ch.run.part.map(|l| l.file.bsdl_port(n)).unwrap_or_else(|| n.to_string())).collect();
        let mut bus = BsBus::new(ch.bs.bsdl.clone(), ports).map_err(|e| Fail::new("unsupported", e))?;
        let t0 = crate::clock::Instant::now();
        let r = bus.run(&mut Via::Chain(ch.run.p()), ops);
        let secs = t0.elapsed().as_secs_f64();
        let back = bus.restore(&mut Via::Chain(ch.run.p()));
        let s = r?;
        back?;
        let line = format!(
            "bs: {} scans in {:.1} ms ({:.0} scans/s), {}",
            bus.scans,
            secs * 1e3,
            bus.scans as f64 / secs.max(1e-9),
            if bus.on_probe == Some(true) { "as a scan program on the probe" } else { "one scan at a time from the host" }
        );
        let pull = json!({"asked": if up { "up" } else { "none" }, "used": "none: boundary scan has no pull cells, a released line is the output turned off (the board's pull-ups only)"});
        let v = json!({"via": "bs", "scans": bus.scans, "seconds": secs, "scans_per_s": bus.scans as f64 / secs.max(1e-9), "on_probe": bus.on_probe == Some(true), "pull": pull});
        Ok((s, secs, (line, v)))
    })();
    let fin = ch.run.finish(ctx);
    let v = x?;
    fin?;
    if cap.is_some() {
        crate::la_cli::BusCap::fetch_ctx(ctx)?;
    }
    Ok(v)
}

/// `--via` for the bus commands: core (the routine in the target's RAM, the default), core-direct (the probe
/// bit-bangs the GPIO registers) or bs
fn bus_via(ctx: &Ctx) -> &'static str {
    match ctx.get("--via") {
        Some("bs") => "bs",
        Some("core-direct") => "core-direct",
        _ => "core",
    }
}

// ------------------------------------------------------------------ on-target routines (docs/152 W10)

/// What an on-target run gave: the routine's outcome, the JSON for `speed`, the lines to say
struct OnChip {
    out: dory_probe::busrun::Outcome,
    v: Value,
    lines: Vec<String>,
}

/// Run a bus on the target's core: `roles` (signal, pin) are the bus's pins in the routine's order (UART: TX; I2C:
/// SCL, SDA; SPI: SCK, MOSI, MISO, then `cs`), `hz` the rate asked. The peripheral when one has every role on its
/// pins (and no --bang), else the DWT bit-bang. Clocks on and everything put back by busrun::run; the core resumed
/// as found.
fn onchip(ctx: &mut Ctx, kind: parts::BusKind, roles: &[(&str, String)], cs: Option<&str>, hz: u32, mut job: dory_probe::busrun::Job) -> Result<OnChip, Fail> {
    use dory_probe::busrun::{self as br, PinUse};
    use parts::BusKind;
    let up = bus_pull(ctx)?;
    let pull = if up { 1 } else { 0 };
    let mut oc = on_core(ctx)?;
    let l = oc.part.ok_or_else(|| Fail::new("no_target", "no part file was picked, so there's no routine or peripheral table").hint("`--part NAME`, or --via core-direct with a pin list"))?;
    let bus = l.file.bus.as_ref().ok_or_else(|| Fail::new("unsupported", format!("{}: the part file has no [bus] section (no routine for its RAM)", l.file.part.name)).hint("--via core-direct: the probe bit-bangs the GPIO registers instead"))?;
    let pkg = package(ctx, Some(l.file.part.name.as_str()))?;
    let lim = Limits::new(ctx, oc.part)?;
    let all: Vec<&str> = roles.iter().map(|(_, p)| p.as_str()).chain(cs).collect();
    for n in &all {
        if let Some(why) = bus_refusal(&lim, &pkg, n, bus_input(ctx, n)) {
            return Err(Fail::from(Error::Refused(why)));
        }
    }
    let path = (l.origin == parts::Origin::External).then_some(l.path.as_str());
    let bytes = parts::routine_named(&bus.routine, path).map_err(|e| Fail::new("unsupported", e))?;
    let routine = dory_probe::flm::Routine::parse(&bytes, &["uart_tx", "i2c_xfer", "i2c_scan", "spi_xfer"]).map_err(|e| Fail::new("unsupported", format!("[bus] routine {}: {e}", bus.routine)))?;
    let gp = |n: &str| br::gpio_pin(bus, n).map_err(|e| Fail::new("unsupported", e));
    let pins: Vec<br::Gp> = roles.iter().map(|(_, p)| gp(p)).collect::<Result<_, _>>()?;
    let cs_pin = cs.map(gp).transpose()?;
    oc.halt()?;
    let x = (|| -> Result<OnChip, Fail> {
        let rcc = bus.clock.rcc;
        let cfgr = cortexm::read32(&mut oc.dap, rcc + 0x08)?;
        let pllcfgr = cortexm::read32(&mut oc.dap, rcc + 0x04)?;
        let ck = br::clocks(cfgr, pllcfgr, bus.clock.hsi_hz, ctx.num("--hse-hz")).map_err(|e| Fail::new("unsupported", e).hint("--hse-hz HZ"))?;
        let rs: Vec<(&str, &str)> = roles.iter().map(|(s, p)| (*s, p.as_str())).collect();
        let picked = if ctx.flag("--bang") { Err("--bang".to_string()) } else { br::pick(bus, kind, &rs) };
        let mut uses: Vec<(br::Gp, PinUse)> = vec![];
        let (engine, rate_v, words, plan, enable) = match &picked {
            Ok((per, afs)) => {
                let pclk = ck.pclk(&per.clock);
                let rate = match kind {
                    BusKind::Uart => br::uart_rate(pclk, hz),
                    BusKind::I2c => br::i2c_rate(pclk, hz),
                    BusKind::Spi => br::spi_rate(pclk, hz),
                }
                .map_err(|e| Fail::new("unsupported", e))?;
                if let Some(c) = &cs_pin {
                    uses.push((c.clone(), PinUse::Out { level: true }));
                    job.pins[0] = c.port;
                    job.pins[1] = c.bit;
                }
                for (k, g) in pins.iter().enumerate() {
                    let u = match kind {
                        BusKind::I2c => PinUse::Af { af: afs[k], open_drain: true, pull, fast: false },
                        BusKind::Spi => PinUse::Af { af: afs[k], open_drain: false, pull: if roles[k].0 == "MISO" { pull } else { 0 }, fast: true },
                        BusKind::Uart => PinUse::Af { af: afs[k], open_drain: false, pull: 0, fast: false },
                    };
                    uses.push((g.clone(), u));
                }
                job.base = per.base;
                let err = (rate.got_hz / hz as f64 - 1.0) * 100.0;
                let afs_s: Vec<String> = pins.iter().zip(afs).zip(roles).map(|((g, a), (s, _))| format!("{} {s} AF{a}", g.name)).collect();
                let words = format!("{} ({}), {} {} ({}): {}, {:.0} Hz ({:+.2}% of {hz})", per.name, afs_s.join(", "), per.clock.to_uppercase().replace("APB", "PCLK"), mhz(pclk), ck.source, rate.words, rate.got_hz, err);
                let plan = br::Plan::new(bus, &uses, Some((per, &rate)));
                let engine = json!({"kind": "peripheral", "periph": per.name, "af": afs, "clock": per.clock, "regs": rate.regs.iter().map(|(o, v)| json!([format!("{o:#04x}"), format!("{v:#x}")])).collect::<Vec<_>>()});
                (engine, json!({"asked_hz": hz, "got_hz": rate.got_hz, "error_pct": err, "dividers": rate.words}), words, plan, Some(per.enable))
            }
            Err(why) => {
                // a rate the user didn't name comes down to what the bit-bang can do (a UART's baud never does)
                let asked = match kind {
                    BusKind::Uart => true,
                    _ => ctx.has("--hz"),
                };
                let cyc = match br::bang_cycles(ck.hclk, kind, hz) {
                    Ok(c) => c,
                    Err(_) if !asked => br::bang_cycles(ck.hclk, kind, ck.hclk / 80).map_err(|e| Fail::new("unsupported", e))?,
                    Err(e) => return Err(Fail::new("unsupported", e)),
                };
                job.cycles = cyc;
                let mut all_pins: Vec<(br::Gp, PinUse)> = vec![];
                match kind {
                    BusKind::Uart => all_pins.push((pins[0].clone(), PinUse::Out { level: true })),
                    BusKind::I2c => {
                        for g in &pins {
                            all_pins.push((g.clone(), PinUse::OpenDrain { pull }));
                        }
                    }
                    BusKind::Spi => {
                        // the routine's order: CS, SCK, MOSI, MISO
                        let c = cs_pin.clone().ok_or_else(|| Fail::usage("spi: --cs"))?;
                        all_pins.push((c, PinUse::Out { level: true }));
                        all_pins.push((pins[0].clone(), PinUse::Out { level: false }));
                        all_pins.push((pins[1].clone(), PinUse::Out { level: false }));
                        all_pins.push((pins[2].clone(), PinUse::In { pull }));
                    }
                }
                for (k, (g, _)) in all_pins.iter().enumerate() {
                    job.pins[2 * k] = g.port;
                    job.pins[2 * k + 1] = g.bit;
                }
                uses = all_pins;
                let nominal = match kind {
                    BusKind::Uart => ck.hclk as f64 / cyc as f64,
                    _ => ck.hclk as f64 / (2.0 * cyc as f64),
                };
                let why_s = if why == "--bang" { "--bang".to_string() } else { why.clone() };
                let words = format!("a bit-bang on the core ({why_s}), {} cycles {} at HCLK {} ({}): {:.0} Hz{}", cyc, if kind == BusKind::Uart { "a bit" } else { "a half clock" }, mhz(ck.hclk), ck.source, nominal, if kind == BusKind::Uart { "" } else { " at most (each bit's own code adds to it)" });
                let plan = br::Plan::new(bus, &uses, None);
                (json!({"kind": "bit-bang", "why": why_s, "cycles": cyc}), json!({"asked_hz": hz, "nominal_hz": nominal}), words, plan, None)
            }
        };
        job.spin = (ck.hclk / 20).max(100_000);
        let bits = (job.data.len() + job.n_r as usize + 2) as f64 * if job.entry == "i2c_scan" { 112.0 * 10.0 } else { 10.0 };
        let timeout = std::time::Duration::from_secs_f64(3.0 + 3.0 * bits / hz.max(1) as f64);
        let out = br::run(&mut oc.dap, &mut *oc.d, bus, &routine, &plan, &job, enable, timeout)?;
        let secs = out.took as f64 / ck.hclk as f64;
        // the bits on the wire, against the routine's own time: the rate it really ran at, starts and stops and
        // the code between bytes included
        let bits = match job.entry {
            "uart_tx" => 10 * job.n_w,
            "spi_xfer" => 8 * (job.n_w + job.n_r),
            "i2c_scan" => 9 * 112,
            _ => 9 * (1 + job.n_w + if job.n_r > 0 { 1 + job.n_r } else { 0 }),
        };
        let measured = if secs > 0.0 && out.status == 0 { Some(bits as f64 / secs) } else { None };
        let mut lines = vec![words.clone()];
        if let Some(m) = measured {
            lines.push(format!("{bits} bits in {:.3} ms by the core's cycle counter: about {m:.0} bits/s overall, the gaps between bytes included", secs * 1e3));
        }
        let mut rate_v = rate_v;
        rate_v["measured_bits_per_s"] = json!(measured);
        lines.push(format!(
            "routine {} {} at {:#010x}: {} cycles ({:.2} ms at HCLK {}); {} bytes of RAM at {:#010x} saved and put back, the core's registers too",
            bus.routine, job.entry, out.entry_at, out.took, secs * 1e3, mhz(ck.hclk), out.ram.1, out.ram.0
        ));
        if let (Ok((per, _)), Some(was)) = (&picked, out.periph_was_on) {
            lines.push(if was {
                format!("{}'s clock was already on (the firmware's?): its {} registers were put back, but anything it was sending when dory halted the core is cut", per.name, per.save.len())
            } else {
                format!("{}'s clock was off: on for the run, its registers put back and the clock off again", per.name)
            });
        }
        let clock = json!({"sysclk_hz": ck.sysclk, "hclk_hz": ck.hclk, "pclk1_hz": ck.pclk1, "pclk2_hz": ck.pclk2, "source": ck.source, "rcc_cfgr": format!("{cfgr:#010x}"), "rcc_pllcfgr": format!("{pllcfgr:#010x}")});
        let pullv = json!({"asked": if up { "up" } else { "none" }, "used": if kind == BusKind::Uart { "none: the TX pin is driven" } else if up { "the GPIO's weak pull-up (~40 kOhm) on the open-drain or input lines" } else { "none: the board's own pull-ups only" }});
        let v = json!({
            "via": "core",
            "engine": engine,
            "clock": clock,
            "rate": rate_v,
            "routine": {"file": bus.routine, "entry": job.entry, "at": format!("{:#010x}", out.entry_at), "cycles": out.took, "seconds": secs},
            "ram": {"base": format!("{:#010x}", out.ram.0), "bytes": out.ram.1},
            "status": out.status,
            "pull": pullv,
            "periph_was_on": out.periph_was_on,
        });
        Ok(OnChip { out, v, lines })
    })();
    let fin = oc.finish(ctx);
    let r = x?;
    fin?;
    Ok(r)
}

fn mhz(hz: u32) -> String {
    let m = hz as f64 / 1e6;
    if (m - m.round()).abs() < 1e-6 {
        format!("{} MHz", m.round())
    } else {
        format!("{m:.3} MHz")
    }
}

/// The routine's status as a Fail, when it isn't one the command reports itself (a NACK is a result)
fn onchip_status(o: &dory_probe::busrun::Outcome) -> Option<Fail> {
    use dory_probe::busrun::{status_words, where_words};
    match o.status {
        0 | 2 | 3 => None,
        1 => Some(Fail::new("timeout", format!("the routine: {} (waiting for {})", status_words(1), where_words(o.at)))),
        s => Some(Fail::new("target_fault", format!("the routine: {}", status_words(s)))),
    }
}

fn hex_bytes(s: Option<&str>) -> Result<Vec<u8>, Fail> {
    let Some(s) = s else { return Ok(vec![]) };
    let t: String = s.chars().filter(|c| !c.is_whitespace() && *c != ',' && *c != ':').collect();
    let t = t.trim_start_matches("0x");
    if !t.len().is_multiple_of(2) {
        return Err(Fail::usage(format!("{s}: hex bytes, two digits each (9f, d0 or 0xd0)")));
    }
    (0..t.len()).step_by(2).map(|k| u8::from_str_radix(&t[k..k + 2], 16).map_err(|_| Fail::usage(format!("{s}: not hex")))).collect()
}

fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

pub fn i2c(ctx: &mut Ctx) -> Result<(), Fail> {
    let addr = ctx.num("ADDR").unwrap_or(0) as u8;
    if addr > 0x7F {
        return Err(Fail::usage("ADDR: a 7-bit address (0x00-0x7f)"));
    }
    let write = hex_bytes(ctx.get("--write"))?;
    let n = ctx.num_or("--read", 0) as usize;
    let i = dory_probe::bus::I2c { half_us: ctx.num_or("--half-us", 0) };
    let (scl, sda) = (ctx.req("--scl").to_string(), ctx.req("--sda").to_string());
    if bus_via(ctx) == "core" {
        let job = dory_probe::busrun::Job { entry: "i2c_xfer", n_w: write.len() as u32, n_r: n as u32, addr: addr as u32, data: write.clone(), ..Default::default() };
        let cap = crate::la_cli::BusCap::from_ctx(ctx)?;
        if let Some(c) = &cap {
            c.arm_edge(ctx)?;
        }
        let r = onchip(ctx, parts::BusKind::I2c, &[("SCL", scl.clone()), ("SDA", sda.clone())], None, ctx.num_or("--hz", 100_000), job)?;
        if let Some(f) = onchip_status(&r.out) {
            return Err(f);
        }
        if cap.is_some() {
            crate::la_cli::BusCap::fetch_ctx(ctx)?;
        }
        let named = r.out.status != 2;
        let mut acks = vec![named];
        acks.extend((0..write.len() as u32).map(|k| named && (r.out.status == 0 || k < r.out.acks)));
        let bytes = if r.out.status == 0 { r.out.read.clone() } else { vec![] };
        ctx.say(format!("i2c {addr:#04x} on SCL {scl} SDA {sda}: {}", if named { "ACK" } else { "no ACK: nothing at that address, or no pull-ups" }));
        if !write.is_empty() && named {
            ctx.say(format!("  wrote {}: {}", hexs(&write), acks.iter().skip(1).map(|a| if *a { "ACK" } else { "NACK" }).collect::<Vec<_>>().join(" ")));
        }
        if n > 0 && r.out.status == 0 {
            ctx.say(format!("  read {}", hexs(&bytes)));
        }
        for l in &r.lines {
            ctx.note(l);
        }
        say_pull(ctx, &r.v, true);
        if !named {
            ctx.findings.push(format!("no ACK from {addr:#04x}"));
        } else if r.out.status == 3 {
            ctx.findings.push(format!("{addr:#04x} NACKed write byte {}", r.out.at));
        }
        ctx.put("pull", &r.v["pull"]);
        ctx.put("addr", format!("{addr:#04x}"));
        ctx.put("acks", acks);
        ctx.put("read", hexs(&bytes));
        ctx.put("speed", &r.v);
        return crate::la_cli::report(ctx, crate::la_cli::Sent::I2c { addr, write: &write, read: &bytes });
    }
    let ops = i.transfer(addr, &write, n);
    let (s, _secs, speed) = bus_run(ctx, &[&scl, &sda], &ops, &[0, 1])?;
    let (acks, bytes) = dory_probe::bus::I2c::decode(write.len(), n, &s);
    let named = acks.first().copied().unwrap_or(false);
    ctx.say(format!("i2c {addr:#04x} on SCL {scl} SDA {sda} (bit-banged, no clock stretching): {}", if named { "ACK" } else { "no ACK: nothing at that address, or no pull-ups" }));
    if !write.is_empty() {
        ctx.say(format!("  wrote {}: {}", hexs(&write), acks.iter().skip(1).take(write.len()).map(|a| if *a { "ACK" } else { "NACK" }).collect::<Vec<_>>().join(" ")));
    }
    if n > 0 {
        ctx.say(format!("  read {}", hexs(&bytes)));
    }
    ctx.note(&speed.0);
    say_pull(ctx, &speed.1, true);
    ctx.put("pull", &speed.1["pull"]);
    if !named {
        ctx.findings.push(format!("no ACK from {addr:#04x}"));
    }
    ctx.put("addr", format!("{addr:#04x}"));
    ctx.put("acks", acks);
    ctx.put("read", hexs(&bytes));
    ctx.put("speed", &speed.1);
    crate::la_cli::report(ctx, crate::la_cli::Sent::I2c { addr, write: &write, read: &bytes })
}

pub fn i2c_scan(ctx: &mut Ctx) -> Result<(), Fail> {
    let i = dory_probe::bus::I2c { half_us: ctx.num_or("--half-us", 0) };
    let (scl, sda) = (ctx.req("--scl").to_string(), ctx.req("--sda").to_string());
    if bus_via(ctx) == "core" {
        let job = dory_probe::busrun::Job { entry: "i2c_scan", ..Default::default() };
        let r = onchip(ctx, parts::BusKind::I2c, &[("SCL", scl.clone()), ("SDA", sda.clone())], None, ctx.num_or("--hz", 100_000), job)?;
        if let Some(f) = onchip_status(&r.out) {
            return Err(f);
        }
        let found: Vec<String> = (0x08u8..0x78).filter(|a| r.out.read[*a as usize / 8] >> (a % 8) & 1 == 1).map(|a| format!("{a:#04x}")).collect();
        ctx.say(format!("i2c scan 0x08-0x77 on SCL {scl} SDA {sda}: {}", if found.is_empty() { "nothing answered".into() } else { found.join(" ") }));
        if found.len() == 0x70 {
            ctx.warn("every address answered: SDA is held low (no pull-up, or a stuck device), not 112 devices");
        }
        for l in &r.lines {
            ctx.note(l);
        }
        say_pull(ctx, &r.v, true);
        ctx.put("pull", &r.v["pull"]);
        ctx.put("found", found);
        ctx.put("speed", &r.v);
        return Ok(());
    }
    // every address in one transaction: start, the address with write, its ack, stop
    let mut ops = vec![];
    for a in 0x08u8..0x78 {
        ops.extend(i.transfer(a, &[], 0));
    }
    let (s, _, speed) = bus_run(ctx, &[&scl, &sda], &ops, &[0, 1])?;
    let found: Vec<String> = (0x08u8..0x78).zip(&s).filter(|(_, b)| !**b).map(|(a, _)| format!("{a:#04x}")).collect();
    ctx.say(format!("i2c scan 0x08-0x77 on SCL {scl} SDA {sda}: {}", if found.is_empty() { "nothing answered".into() } else { found.join(" ") }));
    if found.len() == 0x70 {
        ctx.warn("every address answered: SDA is held low (no pull-up, or a stuck device), not 112 devices");
    }
    ctx.note(&speed.0);
    say_pull(ctx, &speed.1, true);
    ctx.put("pull", &speed.1["pull"]);
    ctx.put("found", found);
    ctx.put("speed", &speed.1);
    Ok(())
}

pub fn spi(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut write = hex_bytes(ctx.get("--write"))?;
    let mut n = ctx.num_or("--read", 0) as usize;
    if ctx.flag("--jedec") {
        write = vec![0x9F];
        n = 3;
    }
    if write.is_empty() && n == 0 {
        return Err(Fail::usage("spi: --write HEX, --read N, or --jedec"));
    }
    let pins: Vec<String> = ["--cs", "--sck", "--mosi", "--miso"].iter().map(|a| ctx.req(a).to_string()).collect();
    if bus_via(ctx) == "core" {
        let job = dory_probe::busrun::Job { entry: "spi_xfer", n_w: write.len() as u32, n_r: n as u32, data: write.clone(), ..Default::default() };
        let cap = crate::la_cli::BusCap::from_ctx(ctx)?;
        if let Some(c) = &cap {
            c.arm_edge(ctx)?;
        }
        let r = onchip(ctx, parts::BusKind::Spi, &[("SCK", pins[1].clone()), ("MOSI", pins[2].clone()), ("MISO", pins[3].clone())], Some(&pins[0]), ctx.num_or("--hz", 1_000_000), job)?;
        if let Some(f) = onchip_status(&r.out) {
            return Err(f);
        }
        if cap.is_some() {
            crate::la_cli::BusCap::fetch_ctx(ctx)?;
        }
        let bytes = r.out.read.clone();
        spi_say(ctx, &pins, &write, &bytes);
        for l in &r.lines {
            ctx.note(l);
        }
        say_pull(ctx, &r.v, false);
        ctx.put("pull", &r.v["pull"]);
        ctx.put("wrote", hexs(&write));
        ctx.put("read", hexs(&bytes));
        ctx.put("speed", &r.v);
        return crate::la_cli::report(ctx, crate::la_cli::Sent::Spi { write: &write, read: &bytes });
    }
    let ops = dory_probe::bus::Spi { half_us: ctx.num_or("--half-us", 0) }.transfer(&write, n);
    let names: Vec<&str> = pins.iter().map(String::as_str).collect();
    // MISO is only read: its refusal is a pull's
    let (s, _, speed) = bus_run(ctx, &names, &ops, &[])?;
    let bytes = dory_probe::bus::Spi::decode(&s);
    spi_say(ctx, &pins, &write, &bytes);
    ctx.note(&speed.0);
    say_pull(ctx, &speed.1, false);
    ctx.put("pull", &speed.1["pull"]);
    ctx.put("wrote", hexs(&write));
    ctx.put("read", hexs(&bytes));
    ctx.put("speed", &speed.1);
    crate::la_cli::report(ctx, crate::la_cli::Sent::Spi { write: &write, read: &bytes })
}

/// What a SPI transfer read, and a flash's JEDEC ID in words
fn spi_say(ctx: &mut Ctx, pins: &[String], write: &[u8], bytes: &[u8]) {
    ctx.say(format!("spi (mode 0, CS {} SCK {} MOSI {} MISO {}): wrote {}, read {}", pins[0], pins[1], pins[2], pins[3], hexs(write), if bytes.is_empty() { "-".into() } else { hexs(bytes) }));
    if ctx.flag("--jedec") {
        let id = match bytes {
            [0xFF, 0xFF, 0xFF] => "all ones: nothing drove MISO (no flash, or MISO pulled up)".to_string(),
            [0, 0, 0] => "all zeros: MISO held low".to_string(),
            [m, t, c] => format!("manufacturer {m:#04x}, type {t:#04x}, capacity {c:#04x} ({} bytes if it's the usual 2^c)", if (10..=32).contains(c) { (1u64 << c).to_string() } else { "?".into() }),
            _ => "?".into(),
        };
        ctx.say(format!("  JEDEC ID: {id}"));
    }
}

pub fn uart(ctx: &mut Ctx) -> Result<(), Fail> {
    if bus_via(ctx) == "bs" {
        return Err(Fail::new("unsupported", "a UART by boundary scan: a scan can't be timed to a baud rate (each is as long as the chain); --via core"));
    }
    let baud = ctx.num_or("--baud", 9600);
    let text = ctx.req("--text").replace("\\r", "\r").replace("\\n", "\n").replace("\\t", "\t");
    let tx = ctx.req("PIN").to_string();
    if bus_via(ctx) == "core" {
        if baud < 50 {
            return Err(Fail::usage("--baud: 50 at least"));
        }
        let job = dory_probe::busrun::Job { entry: "uart_tx", n_w: text.len() as u32, data: text.as_bytes().to_vec(), ..Default::default() };
        let cap = crate::la_cli::BusCap::from_ctx(ctx)?;
        if let Some(c) = &cap {
            c.arm_edge(ctx)?;
        }
        let r = onchip(ctx, parts::BusKind::Uart, &[("TX", tx.clone())], None, baud, job)?;
        if let Some(f) = onchip_status(&r.out) {
            return Err(f);
        }
        if cap.is_some() {
            crate::la_cli::BusCap::fetch_ctx(ctx)?;
        }
        let got = r.v["rate"]["got_hz"].as_f64().or(r.v["rate"]["nominal_hz"].as_f64()).unwrap_or(baud as f64);
        ctx.say(format!("uart 8N1 on {tx}: {} bytes at {got:.0} baud ({:+.2}% of {baud})", text.len(), (got / baud as f64 - 1.0) * 100.0));
        for l in &r.lines {
            ctx.note(l);
        }
        ctx.put("bytes", text.len());
        ctx.put("baud", got);
        ctx.put("speed", &r.v);
        return crate::la_cli::report(ctx, crate::la_cli::Sent::Uart { bytes: text.as_bytes(), baud: got });
    }
    if !(50..=19_200).contains(&baud) {
        return Err(Fail::usage("--baud: 50 to 19200 with --via core-direct (a bit is an engine wait, and each edge is a few register writes)"));
    }
    // each bit is a register write and a wait: the write's time on the probe, timed now, comes off each wait
    let bit = 1_000_000 / baud;
    let bytes = text.as_bytes().to_vec();
    // nothing is sent when the write alone is longer than a bit
    let make = move |cost: u32| if cost >= bit { vec![] } else { dory_probe::bus::uart_tx(&bytes, baud, cost) };
    let (_, secs, speed) = bus_run_with(ctx, &[&tx], &[], Some(0), Some(&make), &[])?;
    let cost = speed.1["bit_cost_us"].as_u64().unwrap_or(0) as u32;
    if cost >= bit {
        return Err(Fail::new("unsupported", format!("a bit at {baud} baud is {bit} us, and a register write alone takes {cost} us on the probe; a lower --baud")));
    }
    ctx.note(format!("a bit's register write takes {cost} us on the probe: each wait is {} us for a {bit} us bit", bit.saturating_sub(cost)));
    let want = (text.len() * 10 + 2) as f64 / baud as f64;
    ctx.say(format!("uart 8N1 at {baud} on {tx}: {} bytes in {:.1} ms on the probe ({:.1} ms at the baud rate, with the idle before)", text.len(), secs * 1e3, want * 1e3));
    ctx.note(&speed.0);
    ctx.warn("--via core-direct's UART isn't seen to work: on the F407 board Dory's UART tap heard the right number of bytes at 4800 and 9600 but wrong values (dory-probe outbox 2026-12-02 W9); --via core, the default, runs it on the target");
    ctx.put("bit_cost_us", cost);
    ctx.put("bytes", text.len());
    ctx.put("seconds", secs);
    ctx.put("speed", &speed.1);
    crate::la_cli::report(ctx, crate::la_cli::Sent::Uart { bytes: text.as_bytes(), baud: baud as f64 })
}
