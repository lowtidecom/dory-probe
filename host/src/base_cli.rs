//! The commands about the probe itself (list, scan, info, pads, doctor, bootsel, reboot, read, commands) and the
//! helpers the other *_cli.rs files share: connecting over SWD with the clock `--khz auto` picks (or the one a
//! session kept), the pin report, the scan's lines. Was main.rs's body; main.rs now only calls cli::main.

use std::collections::BTreeMap;
use serde_json::json;
use crate::cli::{self, Ctx, Fail};
use crate::{commands, tck_cli};
use dory_probe::dap::{Dap, Error, Transport};
use dory_probe::link::Link;
use dory_probe::{scan, topology_from_scan, Scan, ScanOptions};

pub fn print_pins(ctx: &Ctx, r: &dory_probe::pins::Report, list: &dory_probe::pins::PinList, secs: f64) {
    use dory_probe::pins::Class;
    let skipped: Vec<String> = list.pins.iter().filter_map(|p| p.skip.as_ref().map(|w| format!("{} ({w})", p.name))).collect();
    ctx.say(format!("{}: {} pins tested, {} skipped, {} driven by the walking test; the core left halted, registers put back ({secs:.2} s)", r.part, r.pins.len(), skipped.len(), r.driven));
    for c in [Class::F, Class::H, Class::L, Class::A, Class::Odd] {
        let names: Vec<String> = r.pins.iter().filter(|p| p.class == c).map(|p| format!("{}{}", p.name, if p.slow { format!("(slow, {} ms)", p.settle_us / 1000) } else { String::new() })).collect();
        if !names.is_empty() {
            let what = match c {
                Class::F => "floating",
                Class::H => "held high",
                Class::L => "held low",
                Class::A => "active",
                Class::Odd => "odd",
            };
            ctx.say(format!("  {} {what:9} {:3}: {}", c.letter(), names.len(), names.join(" ")));
        }
    }
    if !skipped.is_empty() {
        ctx.say(format!("  skipped: {}", skipped.join(", ")));
    }
    if r.driven > 0 {
        if r.shorts.is_empty() {
            ctx.say("shorts: none among the floating pins");
        }
        for g in &r.shorts {
            ctx.say(format!("short: {}", g.join(" - ")));
        }
        for (d, q, why) in &r.one_way {
            ctx.say(format!("one way: {q} with {d} driven: {why}"));
        }
    }
    for f in &r.findings {
        ctx.say(format!("finding: {}", f.text));
    }
}

fn print_scan(ctx: &Ctx, s: &Scan) {
    let p = &s.probe;
    let mut wires = vec![];
    if p.capabilities.swd {
        wires.push("swd");
    }
    if p.capabilities.jtag {
        wires.push("jtag");
    }
    ctx.say(format!("probe {} ({}), firmware {}, wires: {}", p.product, p.serial, p.firmware, wires.join(" ")));
    match &s.jtag {
        None => ctx.say("jtag: not scanned"),
        Some(Err(e)) => ctx.say(format!("jtag: {e}")),
        Some(Ok(c)) if c.tdo_stuck_low => ctx.say("jtag: TDO reads all zeros (stuck low, or the target is unpowered)"),
        Some(Ok(c)) if c.taps.is_empty() => {
            ctx.say("jtag: no TAP answered");
            // a part whose TAP stays in reset until a pin is held answers nothing at all, so say which ones
            if ctx.bench.tap_enable.is_none() {
                let need: Vec<String> = dory_probe::parts::active().parts.iter().filter_map(|l| l.file.debug.as_ref()?.tap_enable.as_ref().map(|t| format!("{}'s {} {}", l.file.part.name, t.pin, t.level))).collect();
                if !need.is_empty() {
                    let h = format!("a TAP with an enable pin answers nothing until it is held ({}): wire it to a free Dory pin and pass --tap-enable GPn", need.join(", "));
                    ctx.say(format!("      {h}"));

                }
            }
        }
        Some(Ok(c)) => {
            let ids: Vec<String> = c
                .taps
                .iter()
                .map(|t| match t.idcode {
                    Some(i) => match dory_probe::jtag::known_part(i).as_deref() {
                        Some(n) => format!("{i:#010x} {n}"),
                        None => format!("{i:#010x}"),
                    },
                    None => "BYPASS".into(),
                })
                .collect();
            ctx.say(format!("jtag: {} TAP(s), nearest TDO first: {}", c.taps.len(), ids.join(", ")));
            match &c.ir {
                None => ctx.say("      IR length: not found"),
                Some(ir) => match ir.guess() {
                    Some(g) => ctx.say(format!(
                        "      IR {} bits in total, split {} (the only split the capture pattern allows; a model confirms it)",
                        ir.total,
                        g.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" + ")
                    )),
                    None => ctx.say(format!("      IR {} bits in total, {} possible splits: a model is needed", ir.total, ir.candidates.len())),
                },
            }
        }
    }
    match &s.swd {
        None => ctx.say("swd:  not scanned"),
        Some(Err(e)) if e == dory_probe::NOT_ARM => ctx.say(format!("swd:  {e} (dory scan --swd-only tries anyway)")),
        Some(Err(e)) => ctx.say(format!("swd:  {e}")),
        Some(Ok(w)) => {
            ctx.say(format!("swd:  DPIDR {:#010x} (DPv{}, designer {:#05x}, rev {})", w.dpidr.raw, w.dpidr.version, w.dpidr.designer, w.dpidr.revision));
            if !w.powered_up {
                ctx.say("      debug power-up not acknowledged: APs not read");
            }
            for ap in &w.aps {
                ctx.say(format!("      AP{} {} (IDR {:#010x})", ap.index, ap.kind, ap.idr));
            }
        }
    }
}

pub type DapB = Dap<Box<dyn Transport>>;

/// A script left running by an earlier host (killed, say) would share the wire with this one: stopped, and its
/// records drained
pub fn flush(d: &mut dyn Link) -> Result<(), Error> {
    d.request(&[0x02])?;
    crate::clock::sleep(std::time::Duration::from_millis(50));
    while d.recv(std::time::Duration::from_millis(100)).is_ok() {}
    Ok(())
}

/// [`flush`], once a session (dory serve) unless a command failed since: 150 ms a request saved
pub fn settle(bench: &mut cli::Bench, d: &mut dyn Link) -> Result<(), Error> {
    if bench.is_session() && bench.settled {
        return Ok(());
    }
    flush(d)?;
    bench.flushes += 1;
    bench.settled = bench.is_session();
    Ok(())
}

/// CMSIS-DAP connected over SWD (powered up) and Dory's interface open, at `--khz` (default tck::SWD_DEFAULT)
pub fn connect(ctx: &mut Ctx) -> Result<(DapB, Box<dyn Link>), Fail> {
    use dory_probe::tck::Khz;
    let mode = ctx.khz(dory_probe::tck::SWD_DEFAULT);
    // a session (dory serve) keeps the clock it picked: used with no check
    let kept = if mode.is_auto() && !ctx.flag("--rescan") { ctx.bench.kept_clock("swd") } else { None };
    let khz: u32 = match (kept, mode) {
        (Some(k), _) => k,
        (None, Khz::Fixed(k)) => k,
        _ => dory_probe::tck::START_KHZ,
    };
    let mut d = ctx.bench.link()?;
    settle(&mut ctx.bench, &mut *d)?;
    let sys = dory_probe::doctor::clk_sys(&mut *d)?;
    dory_probe::doctor::insync(&mut *d, dory_probe::doctor::DEFAULT_MAP.1, dory_probe::doctor::actual_swclk(sys, khz * 1000) > 20_000_000)?;
    let mut dap = ctx.bench.dap()?;
    dap.swj_clock(khz * 1000)?;
    dory_probe::adi::scan_swd(&mut dap)?;
    ctx.tck_khz = Some(khz);
    if let Some(k) = kept {
        tck_cli::kept(ctx, k);
    } else if mode.is_auto() {
        // the clock found before for this target (DPIDR, AP IDRs), checked, or a sweep (tck_cache.rs)
        let mut w = dory_probe::tck_cache::Where::for_probe(&mut *d)?;
        let mut t = dory_probe::tck_cache::SwdTarget { dap: &mut dap, clk_sys: sys, dory: Some(&mut d) };
        let id = t.id()?;
        let c = dory_probe::tck_cache::choose(&mut t, &mut w, dory_probe::tck_cache::Kind::Swd, &id, ctx.flag("--rescan"), mode == Khz::AutoThorough)?;
        tck_cli::report(ctx, &c);
        ctx.bench.chose_clock("swd", c.khz);
        dap.step_note = Some(dory_probe::dap::StepNote { serial: ctx.bench.opened.clone().unwrap_or_default(), kind: dory_probe::tck_cache::Kind::Swd as u8, id });
    }
    Ok((dap, d))
}

/// name -> address, from a file of "name 0xaddr" lines (bench/f429/build.sh writes one)
pub fn syms(ctx: &Ctx, path: &str) -> Result<Vec<(String, u32)>, Fail> {
    let text = ctx.read_text(path)?;
    let mut v: Vec<(String, u32)> = text
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.to_string(), u32::from_str_radix(it.next()?.trim_start_matches("0x"), 16).ok()?))
        })
        .collect();
    v.sort_by_key(|x| x.1);
    Ok(v)
}

/// What differs from a saved `pins --out` run of a board known to be good (docs/144 §144.3)
pub fn pins_against(ctx: &mut Ctx, g: &str, rep: &dory_probe::pins::Report) -> Result<(), Fail> {
    let good: serde_json::Value = serde_json::from_str(&ctx.read_text(g)?).map_err(|e| Fail::file(g, e))?;
    let now = serde_json::to_value(rep).unwrap();
    let classes = |v: &serde_json::Value| -> std::collections::BTreeMap<String, String> {
        v["pins"].as_array().into_iter().flatten().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p["class"].as_str().unwrap_or("").to_string())).collect()
    };
    let shorts = |v: &serde_json::Value| -> Vec<Vec<String>> { serde_json::from_value(v["shorts"].clone()).unwrap_or_default() };
    let (cg, cn) = (classes(&good), classes(&now));
    let mut diffs = vec![];
    ctx.say(format!("against {g}:"));
    for (pin, c) in &cn {
        match cg.get(pin) {
            Some(o) if o != c => diffs.push(format!("{pin}: {o} on the good board, {c} here")),
            None => ctx.say(format!("  {pin}: not in the good board's run")),
            _ => {}
        }
    }
    let (sg, sn) = (shorts(&good), shorts(&now));
    for s in sn.iter().filter(|s| !sg.contains(s)) {
        diffs.push(format!("short {} here, not on the good board", s.join(" - ")));
    }
    for s in sg.iter().filter(|s| !sn.contains(s)) {
        diffs.push(format!("{} joined on the good board, not here: open?", s.join(" - ")));
    }
    for d in &diffs {
        ctx.say(format!("  {d}"));
    }
    if diffs.is_empty() {
        ctx.say("  no differences");
    }
    ctx.put("against", serde_json::json!({"good": g, "differences": diffs}));
    ctx.findings.extend(diffs);
    Ok(())
}

// ---- the commands that are about the probe ----------------------------------------------------------------

/// One rise in a DORY_RISE_LOG line: `TIME rise cmd=C probe=P pin=GPn ncf9=set|clear|unread released=yes|no`
#[derive(Debug, PartialEq)]
pub struct Rise {
    pub time: String,
    pub fields: BTreeMap<String, String>,
}

pub fn parse_rise(l: &str) -> Option<Rise> {
    let mut w = l.split_whitespace();
    let time = w.next()?.to_string();
    if w.next()? != "rise" {
        return None;
    }
    let fields: BTreeMap<String, String> = w.filter_map(|x| x.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
    fields.contains_key("ncf9").then_some(Rise { time, fields })
}

/// Wilson's 95% interval for k in n
pub fn wilson(k: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (k, n, z) = (k as f64, n as f64, 1.96f64);
    let p = k / n;
    let d = 1.0 + z * z / n;
    let c = (p + z * z / (2.0 * n)) / d;
    let h = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt() / d;
    ((c - h).max(0.0), (c + h).min(1.0))
}

/// `1 in 33 (95%: 1 in 27-41)`, or `0 in 450 (95%: under 1 in 118)`
pub fn rate_text(k: usize, n: usize) -> String {
    let (lo, hi) = wilson(k, n);
    let one = |p: f64| if p <= 0.0 { "never".to_string() } else { format!("{:.0}", 1.0 / p) };
    if k == 0 {
        return format!("0 in {n} (95%: under 1 in {})", one(hi));
    }
    format!("{k} in {n}, 1 in {:.0} (95%: 1 in {}-{})", n as f64 / k as f64, one(hi), one(lo))
}

pub fn cmd_rises(ctx: &mut Ctx) -> Result<(), Fail> {
    let by = match ctx.get("--by") {
        None => None,
        Some(b @ ("cmd" | "probe" | "day")) => Some(b.to_string()),
        Some(b) => return Err(Fail::usage(format!("--by {b}: cmd, probe or day"))),
    };
    let mut rises = vec![];
    let mut skipped = 0;
    for f in ctx.all("FILE").into_iter().map(str::to_string).collect::<Vec<_>>() {
        let t = std::fs::read_to_string(&f).map_err(|e| Fail::usage(format!("{f}: {e}")))?;
        for l in t.lines().filter(|l| !l.trim().is_empty()) {
            match parse_rise(l) {
                Some(r) => rises.push(r),
                None => skipped += 1,
            }
        }
    }
    // (rises, set, clear) per group; the total under ""
    let mut g: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    for r in &rises {
        let key = match by.as_deref() {
            Some("day") => r.time.get(..10).unwrap_or("?").to_string(),
            Some(k) => r.fields.get(k).cloned().unwrap_or_else(|| "-".into()),
            None => String::new(),
        };
        for k in [String::new(), key] {
            let e = g.entry(k).or_default();
            e[0] += 1;
            match r.fields["ncf9"].as_str() {
                "set" => e[1] += 1,
                "clear" => e[2] += 1,
                _ => {}
            }
            if by.is_none() {
                break;
            }
        }
    }
    let mut out = vec![];
    for (k, [n, set, clear]) in &g {
        let read = set + clear;
        let name = if k.is_empty() { "all".to_string() } else { k.clone() };
        let rate = if read > 0 { rate_text(*set, read) } else { "NCF 9 never read".into() };
        ctx.say(format!("{name:<24} {n:>6} rises, NCF 9 read after {read}: {rate}"));
        out.push(json!({"group": name, "rises": n, "set": set, "clear": clear, "unread": n - read}));
    }
    if rises.is_empty() {
        ctx.say("no rises in the files");
    }
    if skipped > 0 {
        ctx.note(format!("({skipped} lines that aren't rises skipped)"));
    }
    ctx.put("groups", out);
    Ok(())
}

pub fn cmd_commands(ctx: &mut Ctx) -> Result<(), Fail> {
    if ctx.flag("--markdown") {
        print!("{}", cli::markdown(commands::TABLE));
        return Ok(());
    }
    if ctx.json {
        ctx.put("commands", cli::table_json(commands::TABLE));
        return Ok(());
    }
    for c in commands::TABLE {
        crate::cli::emit(false, &cli::help(c));
    }
    Ok(())
}

pub fn cmd_list(ctx: &mut Ctx) -> Result<(), Fail> {
    let (found, roms) = if ctx.bench.is_fake() {
        (vec![dory_probe::usb::Found { vendor_id: 0x2E8A, product_id: 0x000C, device_version: 0, product: "Dory fake (CMSIS-DAP)".into(), serial: Some(dory_probe::fake_bench::SERIAL.into()) }], vec![])
    } else {
        (dory_probe::usb::list()?, dory_probe::usb::boot_roms().unwrap_or_default())
    };
    let j = |f: &dory_probe::usb::Found| serde_json::json!({"vid": format!("{:#06x}", f.vendor_id), "pid": format!("{:#06x}", f.product_id), "product": f.product, "serial": f.serial});
    ctx.put("probes", found.iter().map(j).collect::<Vec<_>>());
    ctx.put("boot_roms", roms.iter().map(j).collect::<Vec<_>>());
    if found.is_empty() {
        ctx.say("no CMSIS-DAP probe attached");
    }
    for f in &found {
        ctx.say(format!("{:04x}:{:04x} {} {}", f.vendor_id, f.product_id, f.serial.as_deref().unwrap_or("(no serial)"), f.product));
    }
    for r in &roms {
        ctx.say(format!("{:04x}:{:04x} {} (boot ROM: a Pico in BOOTSEL mode)", r.vendor_id, r.product_id, r.serial.as_deref().unwrap_or("(no serial)")));
    }
    Ok(())
}

pub fn cmd_scan(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut opts = ScanOptions::default();
    if ctx.flag("--jtag-only") && ctx.flag("--swd-only") {
        return Err(Fail::usage("--jtag-only and --swd-only together scan nothing"));
    }
    if ctx.flag("--jtag-only") {
        opts.swd = false;
    }
    if ctx.flag("--swd-only") {
        opts.jtag = false;
    }
    if let Some(k) = ctx.num("--khz") {
        opts.clock_hz = k * 1000;
    }
    ctx.tck_khz = Some(opts.clock_hz / 1000);
    let (mut dap, usb) = ctx.bench.dap_usb()?;
    let r = scan(&mut dap, opts);
    let wire = dap.wire.clone();
    let mut s = r?;
    if let Some(u) = &usb {
        dory_probe::usb::fill_from_usb(&mut s.probe, u);
    }
    print_scan(ctx, &s);
    // the part: from the chain's IDCODEs, else over SWD from the DPIDR, the ROM table and the file's reads. Read
    // only; a part this dory has no file for isn't an error here.
    let ids: Vec<u32> = match &s.jtag {
        Some(Ok(c)) => c.taps.iter().filter_map(|t| t.idcode).collect(),
        _ => vec![],
    };
    let mut found = crate::part_cli::pick_jtag(ctx, &ids)?.is_some();
    // a lone e200 OnCE TAP: the JTAGC handed the chain over and nothing gave it back
    if let [id] = ids.as_slice() {
        if let Some(l) = dory_probe::parts::active().by_once_id(*id) {
            if dory_probe::parts::active().by_idcode(*id).is_none() {
                let f = format!(
                    "{}'s e200 OnCE TAP is left selected (OnCE JTAG ID {id:#010x}): the JTAGC isn't answering. A Test-Logic-Reset doesn't give the chain back on this part; a `dory e200` command does (a DR scan through Pause-DR), and if the core still won't answer, power-cycle the board",
                    l.file.part.name
                );
                ctx.say(format!("finding: {f}"));
                ctx.findings.push(f);
            }
        }
    }
    if !found && matches!(&s.swd, Some(Ok(w)) if w.powered_up && !w.aps.is_empty()) {
        let seen = dory_probe::adi::scan_swd(&mut dap).map_err(Fail::from).and_then(|_| crate::part_cli::pick_swd(ctx, &mut dap));
        let _ = dap.disconnect();
        match seen {
            Ok((l, seen)) => {
                found = l.is_some();
                if !found {
                    ctx.say(format!("part: no part file for {seen} (dory parts list)"));
                }
            }
            Err(e) => ctx.say(format!("part: not picked ({})", e.message)),
        }
    }
    if !found && ctx.part.is_none() && !ids.is_empty() && !matches!(&s.swd, Some(Ok(_))) {
        ctx.say(format!("part: no part file names IDCODE {} (dory parts list)", ids.iter().map(|i| format!("{i:#010x}")).collect::<Vec<_>>().join(" ")));
    }
    ctx.put("scan", &s);
    ctx.put("topology", topology_from_scan(&s));
    ctx.put("wire", wire);
    Ok(())
}

pub fn cmd_bootsel(ctx: &mut Ctx) -> Result<(), Fail> {
    if ctx.bench.is_fake() {
        return Err(Fail::new("unsupported", "the fake probe has no boot ROM"));
    }
    let (probe, rom) = dory_probe::usb::bootsel(ctx.bench.serial(), std::time::Duration::from_secs(10))?;
    ctx.bench.opened = probe.serial.clone();
    ctx.put("boot_rom", serde_json::json!({"vid": format!("{:#06x}", rom.vendor_id), "pid": format!("{:#06x}", rom.product_id), "serial": rom.serial}));
    ctx.say(format!("{} is in BOOTSEL mode: boot ROM {:04x}:{:04x} {}", probe.serial.as_deref().unwrap_or("(no serial)"), rom.vendor_id, rom.product_id, rom.serial.as_deref().unwrap_or("(no serial)")));
    Ok(())
}

pub fn cmd_reboot(ctx: &mut Ctx) -> Result<(), Fail> {
    if ctx.bench.is_fake() {
        return Err(Fail::new("unsupported", "the fake probe has no reset interface"));
    }
    let t = crate::clock::Instant::now();
    let p = dory_probe::usb::reboot(ctx.bench.serial(), std::time::Duration::from_secs(10))?;
    ctx.bench.opened = p.serial.clone();
    let s = t.elapsed().as_secs_f64();
    ctx.put("back_after_s", s);
    ctx.say(format!("{} rebooted and back in {:.1} s", p.serial.unwrap_or_default(), s));
    Ok(())
}

pub fn cmd_info(ctx: &mut Ctx) -> Result<(), Fail> {
    // the one command that talks to a Dory on another op table: INFO's layout is kept across them
    let i = dory_probe::link::Info::read(&mut *ctx.bench.link_unchecked()?)?;
    let (ver, script, slots, rbuf) = (i.engine, i.script_max, i.slots, i.response_buffer);
    ctx.say(format!("Dory engine v{ver}: script up to {script} bytes, {slots} slots, {rbuf} byte response buffer"));
    ctx.put("engine", serde_json::json!({"version": ver, "script_max": script, "slots": slots, "response_buffer": rbuf}));
    let (lo, hi) = (dory_probe::link::OPS_MIN, dory_probe::link::OPS);
    let ok = (lo..=hi).contains(&i.ops);
    ctx.say(format!(
        "firmware: {}, op table {}{}",
        i.build_name(),
        i.ops,
        if ok {
            " (this dory drives it)".to_string()
        } else if i.ops > hi {
            format!(" (this dory knows up to {hi}: update dory before anything else)")
        } else {
            format!(" (this dory drives {lo} to {hi}: reflash this Dory before anything else)")
        }
    ));
    ctx.put("firmware", serde_json::json!({"build": i.build, "ops": i.ops, "host_ops": hi, "host_ops_min": lo, "matches": ok}));
    if let Some(id) = i.chip_id {
        ctx.say(format!("chip: SYSINFO CHIP_ID {id:#010x} (part {:#06x}, revision {})", (id >> 12) & 0xFFFF, id >> 28));
        ctx.put("chip_id", format!("{id:#010x}"));
    }
    if let Some(hz) = i.clk_sys_hz {
        ctx.put("clk_sys_hz", hz);
    }
    Ok(())
}

/// Each debug pin with Dory's pull-up, then its pull-down: a pin that follows Dory's pull has nothing holding it;
/// one that stays is held by the target (docs/142 §142.3 step 1)
pub fn cmd_pads(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut d = ctx.bench.link()?;
    // GP8 and GP9: nothing of Dory's on them, the control (a pin nothing holds must follow both pulls)
    let mask: u32 = ((1 << 1) | (1 << 2) | (1 << 3) | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9)) & !ctx.bench.tap_enable.map_or(0, |t| 1u32 << t.0);
    // Pull up, release and read; pull down, release and read. A pin nothing holds keeps the level it was left
    // at (its own capacitance); a pin the target holds goes back to the target's level. Released, not fighting:
    // the target's pulls (STM32 about 40 kOhm) and Dory's (about 50) are too close for a tug of war to read cleanly.
    dory_probe::doctor::pads(&mut *d, mask, 1, 200)?;
    let after_up = dory_probe::doctor::pads(&mut *d, mask, 0, 200)?;
    dory_probe::doctor::pads(&mut *d, mask, 2, 200)?;
    let after_down = dory_probe::doctor::pads(&mut *d, mask, 0, 200)?;
    let mut held = 0;
    let mut pins = vec![];
    // a --tap-enable pin is driven by Dory for the run: named as such, its readback is Dory's own level
    let tap = ctx.bench.tap_enable;
    for (pin, name) in [(1, "nRESET"), (2, "SWCLK/TCK"), (3, "SWDIO/TMS"), (6, "TDI"), (7, "TDO"), (8, "(control)"), (9, "(control)")] {
        if let Some((tp, high)) = tap.filter(|t| t.0 == pin) {
            ctx.say(format!("GP{tp:<2} {:10} driven {} by Dory (--tap-enable): the TAP enable, not read", "(tap en)", if high { "high" } else { "low" }));
            pins.push(serde_json::json!({"gp": tp, "name": "tap enable", "state": if high { "driven_high" } else { "driven_low" }}));
            continue;
        }
        let (u, dn) = ((after_up >> pin) & 1, (after_down >> pin) & 1);
        let (state, what) = match (u, dn) {
            (1, 0) => ("floating", "keeps what Dory left: nothing holds it (unconnected, or the target unpowered)"),
            (1, 1) => ("held_high", "the target holds it high"),
            (0, 0) => ("held_low", "the target holds it low"),
            _ => ("odd", "goes opposite to what Dory left: oscillating or noisy"),
        };
        if pin < 8 && u == dn {
            held += 1;
        }
        ctx.say(format!("GP{pin:<2} {name:10} after pull-up {u}, after pull-down {dn}: {what}"));
        pins.push(serde_json::json!({"gp": pin, "name": name, "after_up": u, "after_down": dn, "state": state}));
    }
    ctx.put("pins", pins);
    if held == 0 {
        ctx.findings.push("nothing holds any debug pin: check the target's power and GND before anything else".into());
        ctx.say("nothing holds any debug pin: check the target's power and GND before anything else");
    } else {
        ctx.say("an STM32 in its reset state holds SWDIO/TMS and TDI high, SWCLK/TCK low, and NRST high");
    }
    Ok(())
}

pub fn cmd_doctor(ctx: &mut Ctx) -> Result<(), Fail> {
    let r = doctor(ctx);
    // whatever happened, the probe ends on its own pins (a --map run, or a search, moved them)
    if let Ok(mut d) = ctx.bench.link() {
        let (c, io, i, o) = dory_probe::doctor::DEFAULT_MAP;
        let _ = dory_probe::doctor::pinmap(&mut *d, c, io, i, o);
    }
    r
}

fn doctor(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::doctor::*;
    let addr = ctx.num_or("--addr", 0x0800_0000);
    let reads = ctx.num_or("--reads", 50);
    // --map SWCLK,SWDIO,TDI,TDO: the pins the board is said to be wired to (default Dory's 2,3,6,7); a wrong map
    // is how the swap and pin searches are checked on a correctly wired bench
    let (c, io, i, o) = match ctx.get("--map") {
        Some(m) => {
            let v: Vec<u8> = m.split(',').map(|x| cli::num(x).ok().and_then(|n| u8::try_from(n).ok()).ok_or_else(|| Fail::usage(format!("--map {m}: four GP numbers, SWCLK,SWDIO,TDI,TDO")))).collect::<Result<_, _>>()?;
            if v.len() != 4 {
                return Err(Fail::usage(format!("--map {m}: four GP numbers, SWCLK,SWDIO,TDI,TDO")));
            }
            (v[0], v[1], v[2], v[3])
        }
        None => DEFAULT_MAP,
    };
    let mut d = ctx.bench.link()?;
    let mut dap = ctx.bench.dap()?;
    let _ = dap.disconnect();
    // steps 1-6 measure errors: the wire-error step-down (dap.rs) stays off until step 7
    dap.wire_retry = false;
    pinmap(&mut *d, c, io, i, o)?;
    let mut steps = serde_json::Map::new();
    // 1. the pins
    ctx.say("1. pins, each pulled up then down by Dory and released:");
    // a --tap-enable pin is Dory's for this run: driven, so neither a control nor read
    let tap = ctx.bench.tap_enable;
    let controls: Vec<u8> = CONTROLS.iter().copied().filter(|c| tap.is_none_or(|t| t.0 != *c)).collect();
    let all: Vec<u8> = PINS.iter().map(|p| p.0).chain(controls.iter().copied()).collect();
    let states = pin_states(&mut *d, &all)?;
    for (p, st) in &states {
        let name = PINS.iter().find(|x| x.0 == *p).map(|x| x.1).unwrap_or("(control, nothing of Dory's)");
        ctx.say(format!("   GP{p:<2} {name:28} {}", st.words()));
    }
    if let Some((p, high)) = tap {
        ctx.say(format!("   GP{p:<2} {:28} driven {} by Dory (--tap-enable), not read", "(tap enable)", if high { "high" } else { "low" }));
    }
    steps.insert("pins".into(), serde_json::json!(states.iter().map(|(p, s)| serde_json::json!({"gp": p, "state": format!("{s:?}")})).collect::<Vec<_>>()));
    let held = states.iter().filter(|(p, s)| PINS.iter().any(|x| x.0 == *p) && *s != PinState::Floating).count();
    if held == 0 {
        ctx.findings.push("nothing holds any debug pin: the target is unpowered or not connected; check its power and GND first".into());
        ctx.say("   nothing holds any debug pin: the target is unpowered or not connected; check its power and GND first");
    }
    if states.iter().any(|(p, s)| controls.contains(p) && *s != PinState::Floating) {
        ctx.say("   a control pin is held: the readback can't be trusted on this Pico");
        ctx.warnings.push("a control pin is held: the readback can't be trusted on this Pico".into());
    }
    // 2. SWD, then swapped
    ctx.say("2. SWD at 100 kHz:");
    let swd = match try_swd(&mut dap, 100_000) {
        Ok(id) => {
            ctx.say(format!("   DPIDR {id:#010x} on SWCLK GP{c}, SWDIO GP{io}"));
            steps.insert("swd".into(), serde_json::json!({"dpidr": format!("{id:#010x}"), "swapped": false}));
            true
        }
        Err(e) => {
            ctx.say(format!("   no answer on SWCLK GP{c}, SWDIO GP{io} ({e}); trying them swapped"));
            pinmap(&mut *d, io, c, 0xFF, 0xFF)?;
            let swapped = try_swd(&mut dap, 100_000);
            pinmap(&mut *d, c, io, 0xFF, 0xFF)?;
            match swapped {
                Ok(id) => {
                    let f = format!("SWCLK and SWDIO are swapped: DPIDR {id:#010x} with SWCLK on GP{io} and SWDIO on GP{c}; swap the two wires");
                    ctx.say(format!("   {f}"));
                    ctx.findings.push(f);
                    steps.insert("swd".into(), serde_json::json!({"dpidr": format!("{id:#010x}"), "swapped": true}));
                }
                Err(_) => {
                    let f = "no answer swapped either: check power, GND, and that no other debugger drives the lines";
                    ctx.say(format!("   {f}"));
                    ctx.findings.push(format!("SWD: {f}"));
                    steps.insert("swd".into(), serde_json::Value::Null);
                }
            }
            false
        }
    };
    // 3. JTAG, then every assignment of the four pins
    ctx.say("3. JTAG at 100 kHz:");
    let taps = try_jtag(&mut dap, 100_000)?;
    if !taps.is_empty() {
        ctx.say(format!("   {} TAP(s): {}", taps.len(), taps.iter().map(|t| t.map(|i| format!("{i:#010x}")).unwrap_or("BYPASS".into())).collect::<Vec<_>>().join(", ")));
        steps.insert("jtag".into(), serde_json::json!({"taps": taps.iter().map(|t| t.map(|i| format!("{i:#010x}"))).collect::<Vec<_>>()}));
    } else {
        ctx.say(format!("   no TAP on TCK GP{c}, TMS GP{io}, TDI GP{i}, TDO GP{o}; trying the other 23 assignments of those pins"));
        let pins = [c, io, i, o];
        let mut found = None;
        for a in 0..4 {
            for b in 0..4 {
                for x in 0..4 {
                    for y in 0..4 {
                        let m = [pins[a], pins[b], pins[x], pins[y]];
                        if [a, b, x, y].iter().collect::<std::collections::BTreeSet<_>>().len() < 4 || m == pins {
                            continue;
                        }
                        pinmap(&mut *d, m[0], m[1], m[2], m[3])?;
                        if let Ok(t) = try_jtag(&mut dap, 100_000) {
                            if !t.is_empty() && found.is_none() {
                                found = Some((m, t));
                            }
                        }
                    }
                }
            }
        }
        pinmap(&mut *d, c, io, i, o)?;
        match found {
            Some((m, t)) => {
                let f = format!("a chain answers with TCK on GP{}, TMS on GP{}, TDI on GP{}, TDO on GP{} ({} TAP(s)): rewire to the expected pins", m[0], m[1], m[2], m[3], t.len());
                ctx.say(format!("   {f}"));
                ctx.findings.push(format!("JTAG: {f}"));
            }
            None => ctx.say("   no assignment answers: JTAG may not be wired, or the target is SWD only"),
        }
        steps.insert("jtag".into(), serde_json::Value::Null);
    }
    if !swd {
        ctx.put("steps", steps);
        return Ok(());
    }
    // 4. speed sweep
    ctx.say(format!("4. reads of 1 KB at {addr:#010x}, {reads} times at each clock (errors: failed transfers / wrong words):"));
    let words = 256;
    let refw = reference(&mut dap, &mut *d, addr, words)?;
    let sys = clk_sys(&mut *d)?;
    ctx.say(format!("   (the probe's SWCLK is {:.1} MHz / 4n for a whole n: those are the steps)", sys as f64 / 1e6));
    let (mut best, mut first_bad) = (0u32, None);
    let mut sweep = vec![];
    for n in [38u32, 16, 8, 6, 5, 4, 3, 2, 1] {
        let hz = sys / (4 * n);
        let p = sweep_point(&mut dap, &mut *d, hz, addr, words, reads, &refw)?;
        let ok = p.failed == 0 && p.wrong_words == 0;
        ctx.say(format!("   {:>8.3} MHz: {:>3} failed, {:>5} wrong words{}", hz as f64 / 1e6, p.failed, p.wrong_words, p.first_error.as_ref().map(|e| format!("  ({e})")).unwrap_or_default()));
        sweep.push(serde_json::json!({"hz": hz, "failed": p.failed, "wrong_words": p.wrong_words, "first_error": p.first_error}));
        if ok {
            best = hz;
        } else {
            first_bad = Some(hz);
            break;
        }
    }
    ctx.say(format!("   fastest clean clock: {:.3} MHz{}", best as f64 / 1e6, if first_bad.is_none() { " (the probe's top step)" } else { "" }));
    steps.insert("sweep".into(), serde_json::json!({"points": sweep, "fastest_clean_hz": best}));
    // 5. pad settings at the first clock that failed (or the fastest one)
    let hz = first_bad.unwrap_or(best);
    ctx.say(format!("5. pad settings on SWCLK and SWDIO at {:.3} MHz:", hz as f64 / 1e6));
    let mut pads = vec![];
    for (drive, ma) in [(0u8, 2), (1, 4), (2, 8), (3, 12)] {
        for fast in [false, true] {
            padcfg(&mut *d, &[c, io], drive, fast, true)?;
            let p = sweep_point(&mut dap, &mut *d, hz, addr, words, reads.min(20), &refw)?;
            ctx.say(format!("   {:>2} mA, {} slew: {:>3} failed, {:>5} wrong words", ma, if fast { "fast" } else { "slow" }, p.failed, p.wrong_words));
            pads.push(serde_json::json!({"ma": ma, "fast": fast, "failed": p.failed, "wrong_words": p.wrong_words}));
        }
    }
    padcfg(&mut *d, &[c, io], 1, false, true)?; // back to the reset default (4 mA, slow)
    steps.insert("pads".into(), serde_json::json!({"hz": hz, "settings": pads}));
    // 6. the sample point: with the input synchroniser bypassed, SWDIO is sampled 2 clk_sys cycles later (13 ns at
    // 150 MHz), which is margin a slow target's output needs at a fast clock
    ctx.say(format!("6. sample point at {:.3} MHz: SWDIO sampled 2 clk_sys cycles later (input synchroniser bypassed):", hz as f64 / 1e6));
    insync(&mut *d, io, true)?;
    let p = sweep_point(&mut dap, &mut *d, hz, addr, words, reads, &refw)?;
    ctx.say(format!("   {:>3} failed, {:>5} wrong words{}", p.failed, p.wrong_words, p.first_error.as_ref().map(|e| format!("  ({e})")).unwrap_or_default()));
    if p.failed == 0 && p.wrong_words == 0 && first_bad.is_some() {
        ctx.say("   clean: the limit was the sample point, not the wire; `dory read` bypasses the synchroniser above 20 MHz");
    }
    steps.insert("sample_point".into(), serde_json::json!({"hz": hz, "failed": p.failed, "wrong_words": p.wrong_words}));
    insync(&mut *d, io, false)?;
    // 7. what a command at the default clock would see: the same reads with the step-down on
    let khz = match ctx.khz(dory_probe::tck::SWD_DEFAULT) {
        dory_probe::tck::Khz::Fixed(k) => k,
        _ => dory_probe::tck::SWD_FIXED_KHZ,
    };
    ctx.say(format!("7. wire errors at {khz} kHz asked ({:.3} MHz run), the step-down on as a command has it:", actual_swclk(sys, khz * 1000) as f64 / 1e6));
    dap.wire_retry = true;
    dap.wire = Default::default();
    dap.swj_clock(khz * 1000)?;
    let mut wrong = 0;
    let mut failed = None;
    for _ in 0..reads {
        match dory_probe::cortexm::read_words(&mut dap, addr, words as usize) {
            Ok(w) => wrong += w.iter().zip(&refw).filter(|(a, b)| a != b).count(),
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }
    let w = &dap.wire;
    ctx.say(format!(
        "   {} wire error(s){}; {} step(s) down{}; {wrong} wrong words{}",
        w.errors,
        w.last.as_ref().map(|l| format!(" (last: {l})")).unwrap_or_default(),
        w.steps.len(),
        if w.steps.is_empty() { String::new() } else { format!(", now {:.3} MHz asked", dap.hz as f64 / 1e6) },
        failed.as_ref().map(|e| format!("; stopped: {e}")).unwrap_or_default()
    ));
    ctx.tck_khz = Some(khz);
    steps.insert("default_clock".into(), serde_json::json!({"wire": w, "khz_asked": khz, "hz_now": dap.hz, "wrong_words": wrong, "stopped": failed.map(|e| e.to_string())}));
    ctx.put("steps", steps);
    Ok(())
}

/// A fast read through the engine: SWD connect, then block reads of up to 254 words, split at 1 KB
pub fn cmd_read(ctx: &mut Ctx) -> Result<(), Fail> {
    let addr = ctx.num("ADDR").unwrap();
    let bytes = ctx.num("BYTES").unwrap();
    let khz = ctx.num_or("--khz", 4000);
    ctx.tck_khz = Some(khz);
    let t0 = crate::clock::Instant::now();
    // above 20 MHz the sample point needs the input synchroniser out of the way (dory doctor step 6)
    {
        let mut d = ctx.bench.link()?;
        // a script an earlier host left running (a watch the page's tab closed on) refuses ours: stopped first,
        // as connect does (G7263)
        settle(&mut ctx.bench, &mut *d)?;
        let sys = dory_probe::doctor::clk_sys(&mut *d)?;
        dory_probe::doctor::insync(&mut *d, dory_probe::doctor::DEFAULT_MAP.1, dory_probe::doctor::actual_swclk(sys, khz * 1000) > 20_000_000)?;
    }
    // connect and power up through CMSIS-DAP, as `dory scan` does
    let mut dap = ctx.bench.dap()?;
    dap.swj_clock(khz * 1000)?;
    dory_probe::adi::scan_swd(&mut dap)?;
    let setup = crate::part_cli::read_setup(ctx, &mut dap)?;
    drop(dap);
    let r = read_run(ctx, addr, bytes);
    let mut dap = ctx.bench.dap()?;
    crate::part_cli::put_back(&mut dap, setup)?;
    let (mut data, actual_hz) = r?;
    data.truncate(bytes as usize);
    let secs = t0.elapsed().as_secs_f64();
    ctx.note(format!("read {} bytes at {:#010x} in {:.3} s ({:.0} KB/s, SWD {:.3} MHz asked {} kHz)", data.len(), addr, secs, data.len() as f64 / 1024.0 / secs, actual_hz as f64 / 1e6, khz));
    ctx.put("addr", format!("{addr:#010x}"));
    ctx.put("bytes", data.len());
    ctx.put("swd_hz", actual_hz);
    if let Some(f) = ctx.get("--out").map(str::to_string) {
        ctx.write_file(&f, &data)?;
        ctx.put("out", f);
    } else {
        for (i, c) in data.chunks(16).enumerate() {
            ctx.say(format!("{:08x}: {}", addr as usize + i * 16, c.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")));
        }
        ctx.put("hex", data.iter().map(|b| format!("{b:02x}")).collect::<String>());
    }
    Ok(())
}

/// The engine's block reads of `bytes` from `addr`, and the SWD clock it ran at (0 if unknown)
fn read_run(ctx: &mut Ctx, addr: u32, bytes: u32) -> Result<(Vec<u8>, u32), Fail> {
    let khz = ctx.tck_khz.unwrap_or(4000);
    let mut d = ctx.bench.link()?;
    let mut actual_hz = 0;
    if let Ok(sys) = dory_probe::doctor::clk_sys(&mut *d) {
        actual_hz = dory_probe::doctor::actual_swclk(sys, khz * 1000);
    }
    let mut s = dory_probe::engine::Script::new();
    dory_probe::engine::read_script(&mut s, 0, addr, bytes.div_ceil(4), false);
    let mut data = vec![];
    let mut bad = None;
    let done = dory_probe::live::run(&mut *d, &s, std::time::Duration::from_secs(10), |ev| {
        if let dory_probe::engine::Event::Record { data: r, .. } = ev {
            match dory_probe::engine::block_words(r) {
                Ok(w) => data.extend(w.iter().flat_map(|w| w.to_le_bytes())),
                Err(e) => bad = Some(e),
            }
        }
        bad.is_none()
    })?;
    if let Some(e) = bad {
        return Err(e.into());
    }
    if let dory_probe::engine::Event::Done { reason, .. } = done {
        if reason != 0 {
            return Err(Error::Transport(format!("script ended: {}", dory_probe::engine::done_reason(reason))).into());
        }
    }
    Ok((data, actual_hz))
}

#[cfg(test)]
mod rises_tests {
    use super::*;

    /// G9660: the pooled NB55 + NB57 + NB58 figure, and a run with none
    #[test]
    fn rates_read_as_one_in_n_with_wilson_bounds() {
        assert_eq!(rate_text(82, 2703), "82 in 2703, 1 in 33 (95%: 1 in 27-41)");
        assert_eq!(rate_text(0, 450), "0 in 450 (95%: under 1 in 118)");
        let (lo, hi) = wilson(0, 0);
        assert_eq!((lo, hi), (0.0, 1.0));
    }

    #[test]
    fn a_rise_line_parses_and_other_lines_dont() {
        let r = parse_rise("2026-12-09T10:40:41Z rise cmd=e200_safety probe=FAKE0001 pin=GP8 ncf9=set released=yes").unwrap();
        assert_eq!(r.time, "2026-12-09T10:40:41Z");
        assert_eq!(r.fields["ncf9"], "set");
        assert_eq!(r.fields["cmd"], "e200_safety");
        assert!(parse_rise("2026-12-09T10:40:41Z fall cmd=x ncf9=set").is_none());
        assert!(parse_rise("garbage").is_none());
    }
}
