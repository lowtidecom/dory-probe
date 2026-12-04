//! Part files on the command line (dulse-design docs/147): `dory parts list|show`, `--parts DIR` and `--part NAME`,
//! and the pick a command makes when it connects. The pick is said once, as one line on stderr and the result's
//! `part` field, and not repeated after that (docs/148 §148.2).

use crate::cli::{Ctx, Fail};
use dory_probe::dap::{Access, Dap, Transport};
use dory_probe::parts::{self, Loaded, Rom, Set};
use serde_json::json;

/// The set this run uses: built in, with `--parts DIR` on top. Called by the parser before any command runs.
pub fn load(dir: Option<&str>) -> Result<(), Fail> {
    if let Some(d) = dir {
        let s = Set::builtin().map_err(|e| Fail::new("unsupported", e))?.with_dir(d).map_err(Fail::usage)?;
        parts::install(s).map_err(Fail::usage)?;
    }
    Ok(())
}

fn record(ctx: &mut Ctx, p: parts::Picked) {
    ctx.note(p.line());
    ctx.part = Some(p);
}

/// The error a command that needs a part gives when none matched
pub fn none(seen: &str) -> Fail {
    Fail::new("no_target", format!("no part file for {seen}")).hint("`dory parts list`, or `--parts DIR` with a file for it, or `--part NAME`")
}

/// The part for a JTAG chain's IDCODEs (or `--part`), recorded. Ok(None) when no file names any of them.
pub fn pick_jtag(ctx: &mut Ctx, ids: &[u32]) -> Result<Option<&'static Loaded>, Fail> {
    match parts::active().pick_jtag(ids, ctx.get("--part")).map_err(|e| Fail::new("no_target", e))? {
        Some((l, p)) => {
            record(ctx, p);
            Ok(Some(l))
        }
        None => Ok(None),
    }
}

/// What a Cortex-M said about itself: the DPIDR, and the outer ROM table's designer and part
pub fn swd_identity<T: Transport>(dap: &mut Dap<T>) -> Result<(u32, Option<Rom>), Fail> {
    let dpidr = dap.transfer(&[Access::DpRead(dory_probe::adi::DP_DPIDR)])?[0];
    let mut rom = None;
    if let Some(b) = dory_probe::romtable::read_base(dap, 0).ok().filter(|b| *b & 1 == 1 && *b != 0xFFFF_FFFF) {
        let c = dory_probe::romtable::identify(dap, 0, b & 0xFFFF_F000, 0);
        if c.error.is_none() {
            rom = Some(Rom { designer: c.designer, part: c.part });
        }
    }
    Ok((dpidr, rom))
}

/// The part over SWD (connected and powered up), recorded: the DPIDR and the ROM table, then the reads of the files
/// those match. Returns what was seen too, for [`none`].
pub fn pick_swd<T: Transport>(ctx: &mut Ctx, dap: &mut Dap<T>) -> Result<(Option<&'static Loaded>, String), Fail> {
    let (dpidr, rom) = swd_identity(dap)?;
    let seen = format!("DPIDR {dpidr:#010x}{}", rom.map(|r| format!(", ROM table designer {:#05x} part {:#05x}", r.designer, r.part)).unwrap_or_else(|| ", no ROM table".into()));
    let forced = ctx.get("--part").map(str::to_string);
    let r = parts::active().pick_swd(dpidr, rom, forced.as_deref(), &mut |a| dory_probe::cortexm::read32(dap, a).map_err(|e| e.to_string()));
    match r.map_err(|e| Fail::new("no_target", e))? {
        Some((l, p)) => {
            record(ctx, p);
            Ok((Some(l), seen))
        }
        None => Ok((None, seen)),
    }
}

/// What [`read_setup`] changed, to hand [`put_back`]: the words as they were, and Ctrl-C caught while it's held
/// (dory_probe::interrupt), so a Ctrl-C stops the command the normal way and the words still go back
pub struct ReadSetup {
    back: Vec<(u32, u32)>,
    _ctrl_c: dory_probe::interrupt::Guard,
}

impl ReadSetup {
    /// The words changed, as they were
    pub fn changed(&self) -> &[(u32, u32)] {
        &self.back
    }
}

/// The part picked now, then [`read_setup_for`] it. A command that has picked the part already calls that.
pub fn read_setup<T: Transport>(ctx: &mut Ctx, dap: &mut Dap<T>) -> Result<ReadSetup, Fail> {
    let l = match pick_swd(ctx, dap) {
        Ok((l, _)) => l,
        Err(e) => {
            ctx.note(format!("part not picked ({}): no read setup", e.message));
            None
        }
    };
    read_setup_for(ctx, dap, l)
}

/// The part's `[reads] setup` made (read-modify-write), for reads of target memory while the core may run (G7100:
/// the F4's DBGMCU_CR). No part file for the target: nothing set, and the reads go ahead as they would have.
pub fn read_setup_for<T: Transport>(ctx: &mut Ctx, dap: &mut Dap<T>, l: Option<&Loaded>) -> Result<ReadSetup, Fail> {
    let ops = l.and_then(|l| l.file.reads.as_ref()).map(|r| r.setup.clone()).unwrap_or_default();
    setup_ops(ctx, dap, ops)
}

/// `f` with the part's `[reads] setup` and its `[flash] setup` made (dory flash: the F4's DBG_IWDG_STOP, G7207), and
/// both put back after whatever `f` returned
pub fn with_flash<T: Transport, R>(ctx: &mut Ctx, dap: &mut Dap<T>, l: &Loaded, f: impl FnOnce(&mut Ctx, &mut Dap<T>) -> Result<R, Fail>) -> Result<R, Fail> {
    let mut ops = l.file.reads.as_ref().map(|r| r.setup.clone()).unwrap_or_default();
    ops.extend(l.file.flash.as_ref().map(|f| f.setup.clone()).unwrap_or_default());
    let s = setup_ops(ctx, dap, ops)?;
    let r = f(ctx, dap);
    let back = put_back(dap, s);
    let v = r?;
    back?;
    Ok(v)
}

fn setup_ops<T: Transport>(ctx: &mut Ctx, dap: &mut Dap<T>, ops: Vec<crate::parts::NamedOp>) -> Result<ReadSetup, Fail> {
    use dory_probe::cortexm::{read32, write32};
    let mut back = vec![];
    let mut set = vec![];
    for o in &ops {
        let v = read32(dap, o.addr)?;
        let n = (v & !o.mask) | o.value;
        if n != v {
            write32(dap, o.addr, n)?;
            back.push((o.addr, v));
            set.push(o.what.clone());
        }
    }
    if !set.is_empty() {
        ctx.put("read_setup", set);
    }
    Ok(ReadSetup { back, _ctrl_c: dory_probe::interrupt::arm() })
}

/// `f` with the part's `[reads] setup` made, and put back after whatever `f` returned. `part`: the part the command
/// picked already (`Some`), or `None` to pick it now.
pub fn with_reads<T: Transport, R>(ctx: &mut Ctx, dap: &mut Dap<T>, part: Option<Option<&Loaded>>, f: impl FnOnce(&mut Ctx, &mut Dap<T>) -> Result<R, Fail>) -> Result<R, Fail> {
    let s = match part {
        Some(l) => read_setup_for(ctx, dap, l)?,
        None => read_setup(ctx, dap)?,
    };
    let r = f(ctx, dap);
    let back = put_back(dap, s);
    let v = r?;
    back?;
    Ok(v)
}

/// The words [`read_setup`] changed, as they were; Ctrl-C is Ctrl-C again after
pub fn put_back<T: Transport>(dap: &mut Dap<T>, s: ReadSetup) -> Result<(), Fail> {
    for &(a, v) in s.back.iter().rev() {
        dory_probe::cortexm::write32(dap, a, v)?;
    }
    Ok(())
}


/// `dory parts list`: every part this run knows, where it's from, and how far each section has been checked
pub fn list(ctx: &mut Ctx) -> Result<(), Fail> {
    let s = parts::active();
    let mut out = vec![];
    for l in &s.parts {
        let f = &l.file;
        let sections = sections(f);
        ctx.say(format!("{:<10} {:<26} {:<8} {:<8} {}", f.part.name, f.part.title, f.part.arch.name(), origin(l), f.part.source));
        for (name, checked) in &sections {
            ctx.say(format!("{:<10}   [{name}] {checked}", ""));
        }
        let b = f.behaviours();
        if !b.is_empty() {
            ctx.say(format!("{:<10}   named behaviours in Rust: {}", "", b.join(", ")));
        }
        out.push(json!({
            "name": f.part.name, "title": f.part.title, "arch": f.part.arch.name(), "part_source": l.origin, "file": l.path,
            "source": f.part.source, "identify": identify_line(f),
            "sections": sections.iter().map(|(n, c)| json!({"section": n, "checked": c})).collect::<Vec<_>>(),
            "behaviours": f.behaviours(),
        }));
    }
    ctx.put("parts", out);
    Ok(())
}

/// `dory parts show NAME`: one file, as dory read it
pub fn show(ctx: &mut Ctx) -> Result<(), Fail> {
    let name = ctx.req("NAME").to_string();
    let l = parts::active().get(&name).ok_or_else(|| Fail::usage(format!("{name}: no such part (dory parts list: {})", parts::active().names().join(", "))))?;
    let f = &l.file;
    ctx.say(format!("{} ({}), arch {}, {} ({})", f.part.name, f.part.title, f.part.arch.name(), origin(l), l.path));
    ctx.say(format!("  source: {}", f.part.source));
    ctx.say(format!("  identify: {}", identify_line(f)));
    if let Some(d) = &f.debug {
        let taps: Vec<String> = d.jtag.iter().map(|t| format!("{:#010x} IR {} ({})", t.idcode, t.ir_len, t.what)).collect();
        let aps: Vec<String> = d.aps.iter().map(|a| format!("AP{} {} {}", a.index, a.kind, a.core)).collect();
        ctx.say(format!("  debug: jtag {}; {}", if taps.is_empty() { "none".into() } else { taps.join(", ") }, if aps.is_empty() { "no APs".into() } else { aps.join(", ") }));
        if let Some(t) = &d.once {
            ctx.say(format!("  debug: OnCE TAP {:#010x} IR {} ({})", t.idcode, t.ir_len, t.what));
        }
        if let Some(t) = &d.tap_enable {
            ctx.say(format!("  debug: TAP enable {} {} ({})", t.pin, t.level, t.what));
        }
    }
    if let Some(m) = &f.memory {
        for r in m.flash.iter().chain(&m.ram).chain(&m.boot_rom) {
            ctx.say(format!("  memory: {:<14} {:#010x}-{:#010x} {}", r.name, r.base, r.base as u64 + r.len() - 1, r.what));
        }
    }
    if let Some(s) = &f.survey {
        let names: Vec<&str> = s.read.iter().map(|r| r.name.as_str()).collect();
        ctx.say(format!("  survey: {}", names.join(", ")));
    }
    if let Some(t) = &f.trace {
        for o in &t.swo_enable {
            ctx.say(format!("  trace: swo {:#010x} mask {:#x} = {:#x} ({})", o.addr, o.mask, o.value, o.what));
        }
    }
    if let Some(r) = &f.reads {
        for o in &r.setup {
            ctx.say(format!("  reads: set {:#010x} mask {:#x} = {:#x} first, put back after ({})", o.addr, o.mask, o.value, o.what));
        }
    }
    if let Some(p) = &f.pins {
        let roles: Vec<String> = p.pin.iter().filter(|d| !d.roles.is_empty()).map(|d| format!("{} {}", d.name, d.roles.join("/"))).collect();
        let nopull: Vec<&str> = p.pin.iter().filter(|d| d.no_pull).map(|d| d.name.as_str()).collect();
        ctx.say(format!("  pins: {} ({} registers, {} setup writes); roles {}", p.pin.len(), p.registers.len(), p.setup.len(), roles.join(", ")));
        if !nopull.is_empty() {
            ctx.say(format!("  pins without weak pulls: {}", nopull.join(" ")));
        }
    }
    if let Some(b) = &f.bscan {
        let ops: Vec<String> = b.opcodes.iter().map(|o| format!("{} {:0w$b}", o.name, o.opcode, w = b.ir_len.unwrap_or(1))).collect();
        ctx.say(format!(
            "  bscan: {}, cells from {}{}{}",
            b.shape.name(),
            b.cells,
            if ops.is_empty() { " (opcodes from the BSDL)".into() } else { format!("; opcodes {}", ops.join(", ")) },
            if b.quirks.is_empty() { String::new() } else { format!("; {}", b.quirks.join(", ")) }
        ));
    }
    for (name, checked) in sections(f) {
        ctx.say(format!("  checked [{name}]: {checked}"));
    }
    ctx.put("part_source", &l.origin);
    ctx.put("file", &l.path);
    // the pin table is long (a hundred pins and more): in the JSON only when asked for
    let mut v = serde_json::to_value(f).unwrap_or_default();
    if !ctx.flag("--pins") {
        if let Some(p) = v.get_mut("pins").and_then(|p| p.as_object_mut()) {
            let n = p.remove("pin").and_then(|x| x.as_array().map(|a| a.len())).unwrap_or(0);
            p.insert("pin_count".into(), json!(n));
        }
    }
    ctx.put("part_file", v);
    Ok(())
}

fn origin(l: &Loaded) -> &'static str {
    match l.origin {
        parts::Origin::Builtin => "built in",
        parts::Origin::External => "external",
    }
}

fn identify_line(f: &parts::PartFile) -> String {
    let i = &f.identify;
    let mut v = vec![];
    if !i.jtag.is_empty() {
        v.push(format!("JTAG IDCODE {}", i.jtag.iter().map(|x| format!("{x:#010x}")).collect::<Vec<_>>().join(" ")));
    }
    if let Some(d) = i.dpidr {
        v.push(format!("DPIDR {d:#010x}"));
    }
    if let Some(r) = i.rom {
        v.push(format!("ROM table designer {:#05x} part {:#05x}", r.designer, r.part));
    }
    for r in &i.reads {
        v.push(format!("{} {:#x} at {:#010x}", r.what, r.value, r.addr));
    }
    v.join(", then ")
}

fn sections(f: &parts::PartFile) -> Vec<(&'static str, String)> {
    let mut v = vec![("identify", f.identify.checked.clone())];
    if let Some(x) = &f.debug {
        v.push(("debug", x.checked.clone()));
    }
    if let Some(x) = &f.memory {
        v.push(("memory", x.checked.clone()));
    }
    if let Some(x) = &f.survey {
        v.push(("survey", x.checked.clone()));
    }
    if let Some(x) = &f.trace {
        v.push(("trace", x.checked.clone()));
    }
    if let Some(x) = &f.reads {
        v.push(("reads", x.checked.clone()));
    }
    if let Some(x) = &f.pins {
        v.push(("pins", x.checked.clone()));
    }
    if let Some(x) = &f.bscan {
        v.push(("bscan", x.checked.clone()));
    }
    if let Some(x) = &f.flash {
        v.push(("flash", x.checked.clone()));
    }
    if let Some(x) = &f.clocks {
        v.push(("clocks", x.checked.clone()));
    }
    v
}

/// `dory check`'s part reads (docs/147 Q2): each `[[survey.read]]` of the picked file, decoded, findings named by the
/// file. `read` reads one word through whatever the command has open.
pub fn survey_reads(ctx: &mut Ctx, l: &Loaded, read: &mut dyn FnMut(u32) -> Result<u32, dory_probe::dap::Error>) -> Result<(), Fail> {
    let Some(s) = &l.file.survey else { return Ok(()) };
    let mut out = vec![];
    for r in &s.read {
        let w = read(r.addr)?;
        let mut parts = vec![];
        let mut fields = vec![];
        for f in &r.fields {
            let (v, meaning, finding) = f.decode(w);
            parts.push(match (&meaning, &f.unit) {
                (Some(m), _) => format!("{} {v:#x} ({m})", f.name),
                (None, Some(u)) => format!("{} {v} {u}", f.name),
                (None, None) => format!("{} {v:#x}", f.name),
            });
            if finding {
                ctx.findings.push(format!("{} {}: {}", r.name, f.name, meaning.clone().unwrap_or_default()));
            }
            fields.push(json!({"field": f.name, "value": v, "meaning": meaning, "finding": finding}));
        }
        ctx.say(format!("   {} ({:#010x} = {w:#010x}): {}", r.name, r.addr, parts.join(", ")));
        out.push(json!({"name": r.name, "addr": format!("{:#010x}", r.addr), "word": format!("{w:#010x}"), "fields": fields}));
    }
    ctx.put("part_reads", out);
    Ok(())
}

/// A finding when the PCs seen are all in the part's boot ROM (the vendor's code, not the user's image)
pub fn boot_rom(ctx: &mut Ctx, l: &Loaded, pcs: &[u32]) {
    let Some(b) = l.file.memory.as_ref().and_then(|m| m.boot_rom.as_ref()) else { return };
    if !pcs.is_empty() && pcs.iter().all(|&pc| b.contains(pc)) {
        ctx.findings.push(format!("the PC is in {} ({:#010x}-{:#010x}): {}", b.name, b.base, b.base as u64 + b.len() - 1, b.what));
    }
}

/// The pin checks' list: `--list FILE` (a list as `dulsec debug pins` writes it), or the part file's pins with the
/// board file `--board` on top, the debug wire's own pins left alone
pub fn pin_list(ctx: &mut Ctx, part: Option<&Loaded>, wire: parts::Wire) -> Result<dory_probe::pins::PinList, Fail> {
    if let Some(p) = ctx.get("--list").map(str::to_string) {
        if ctx.has("--board") {
            return Err(Fail::usage("--list or --board: a pin list already has the board's limits in it"));
        }
        let l: dory_probe::pins::PinList = serde_json::from_str(&ctx.read_text(&p)?).map_err(|e| Fail::file(&p, e))?;
        l.check().map_err(|e| Fail::file(&p, e))?;
        return Ok(l);
    }
    let l = part.ok_or_else(|| Fail::new("no_target", "no part file was picked, so there are no pins to check").hint("`--part NAME`, `--parts DIR`, or a pin list with `--list FILE`"))?;
    let board = match ctx.get("--board").map(str::to_string) {
        Some(b) => {
            let name = std::path::Path::new(&b).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            Some(parts::Board::parse(&ctx.read_text(&b)?, &name).map_err(|e| Fail::file(&b, e))?)
        }
        None => None,
    };
    let list = l.file.pin_list(board.as_ref(), Some(wire)).map_err(|e| Fail::new("unsupported", e))?;
    if board.is_none() {
        ctx.note(format!("pins: every pin of {} (no --board: nothing marked never-drive; only pins found floating are driven)", l.file.part.name));
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dory_probe::cortexm::{read32, write32};
    use dory_probe::dap::Dap;
    use dory_probe::fake_bench::FakeF4;

    const DBGMCU_CR: u32 = 0xE004_2004;

    fn ctx() -> Ctx {
        let cmd = crate::commands::TABLE.iter().find(|c| c.path == ["peek"]).unwrap();
        Ctx::new(cmd, true, Default::default(), crate::cli::Bench::new(None, None))
    }

    #[test]
    fn a_read_sets_dbg_sleep_and_puts_dbgmcu_cr_back() {
        let mut dap = Dap::new(FakeF4::new());
        dory_probe::adi::scan_swd(&mut dap).unwrap();
        write32(&mut dap, DBGMCU_CR, 0x20).unwrap(); // TRACE_IOEN left as it was
        let mut c = ctx();
        let back = read_setup(&mut c, &mut dap).unwrap();
        assert_eq!(c.part.as_ref().unwrap().name, "stm32f42x");
        assert_eq!(read32(&mut dap, DBGMCU_CR).unwrap(), 0x21);
        put_back(&mut dap, back).unwrap();
        assert_eq!(read32(&mut dap, DBGMCU_CR).unwrap(), 0x20);
    }

    #[test]
    fn a_bit_already_set_is_left_alone() {
        let mut dap = Dap::new(FakeF4::new());
        dory_probe::adi::scan_swd(&mut dap).unwrap();
        write32(&mut dap, DBGMCU_CR, 0x7).unwrap();
        let back = read_setup(&mut ctx(), &mut dap).unwrap();
        assert!(back.changed().is_empty());
        put_back(&mut dap, back).unwrap();
        assert_eq!(read32(&mut dap, DBGMCU_CR).unwrap(), 0x7);
    }

    #[test]
    fn peek_of_dbgmcu_cr_shows_what_the_target_had() {
        let cmd = crate::commands::TABLE.iter().find(|c| c.path == ["peek"]).unwrap();
        let mut vals = std::collections::BTreeMap::new();
        vals.insert("ADDR", vec!["0xE0042004".to_string()]);
        let mut c = Ctx::new(cmd, true, vals, crate::cli::Bench::new(None, Some("f4")));
        crate::arm_cli::peek(&mut c).unwrap();
        assert_eq!(c.result["value"], "0x00000000");
    }

    #[test]
    fn with_reads_puts_dbgmcu_cr_back_when_the_command_fails() {

        let mut dap = Dap::new(FakeF4::new());
        dory_probe::adi::scan_swd(&mut dap).unwrap();
        write32(&mut dap, DBGMCU_CR, 0).unwrap();
        let r: Result<(), Fail> = with_reads(&mut ctx(), &mut dap, None, |_, dap| {
            assert_eq!(read32(dap, DBGMCU_CR).unwrap(), 1);
            Err(Fail::new("no_target", "the command failed"))
        });
        assert_eq!(r.unwrap_err().message, "the command failed");
        assert_eq!(read32(&mut dap, DBGMCU_CR).unwrap(), 0);
    }

    #[test]
    fn a_part_picked_already_is_not_picked_again() {
        let mut dap = Dap::new(FakeF4::new());
        dory_probe::adi::scan_swd(&mut dap).unwrap();
        write32(&mut dap, DBGMCU_CR, 0).unwrap();
        let mut c = ctx();
        let l = parts::active().get("stm32f42x");
        with_reads(&mut c, &mut dap, Some(l), |_, dap| {
            assert_eq!(read32(dap, DBGMCU_CR).unwrap(), 1);
            Ok(())
        })
        .unwrap();
        assert!(c.part.is_none(), "no second part line");
        assert_eq!(read32(&mut dap, DBGMCU_CR).unwrap(), 0);
    }

}
