//! `dory e200 ...`: an e200 core (MPC56xx) over JTAG and OnCE (dulse-design docs/141 P5). Each command attaches
//! without a Test-Logic-Reset (so a halted core stays halted and keeps its state), does its work, and leaves the
//! core as it found it unless the command is about changing that (halt, go, step, reset). A command that needs the
//! core halted and finds it running halts it, and resumes it after. `dory flash` on an e200 is here too (flash_cli.rs picks it).

use crate::cli::{Ctx, Fail};
use crate::base_cli::DapB;
use dory_probe::dap::{Error, Port};
use dory_probe::e200::{self, Once};
use dory_probe::e200_debug as dbg;
use dory_probe::e200_watch as watch;
use dory_probe::e200_fast::EngineJtag;
use dory_probe::flash_mpc56::C90;
use dory_probe::link::Link;
use dory_probe::tck::Khz;
use serde_json::json;
use crate::clock::Instant;
use std::time::Duration;

type J = EngineJtag<Box<dyn dory_probe::dap::Transport>, Box<dyn Link>>;
type O = Once<J>;

fn hex(v: u32) -> String {
    format!("{v:#010x}")
}

/// JTAG at `--khz` (auto by default: started at tck::START_KHZ, then the cached or searched clock), then the JTAGC's
/// IDCODE and the OnCE TAP
fn connect(ctx: &mut Ctx) -> Result<(O, u32), Fail> {
    connect_with(ctx, true)
}

/// `check` false: auto TCK stays at the start clock with no check. The check stuffs instructions into the core, and a
/// core on a slow clock (H's P159 left SIU_SYSDIV at /16, 1 MHz on the IRC) can't finish them, so `reset` and `status`,
/// which only need OnCE scans and the pin, don't depend on it (overnight 2026-12-06 05:11-05:23)
fn connect_with(ctx: &mut Ctx, check: bool) -> Result<(O, u32), Fail> {
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    let aux = match ctx.num_or("--cpu", 0) {
        0 => e200::IR_ACCESS_AUX_TAP_ONCE,
        1 => e200::IR_ACCESS_AUX_ONCE_1,
        n => return Err(Fail::usage(format!("--cpu {n}: 0 or 1"))),
    };
    let mut o = Once::attach_core(j, false, aux)?;
    if o.attach_tlr {
        // the fallback (no --tlr asked): say so (G9160)
        ctx.say("(the JTAGC's IR capture was wrong, so the attach went through Test-Logic-Reset first)");
        ctx.put("attach_tlr", true);
    }
    if aux == e200::IR_ACCESS_AUX_ONCE_1 && !o.halted() {
        ncf42_arm(ctx, &mut o)?;
    }
    ncf9_check(ctx, &mut o);
    let mode = ctx.khz(dory_probe::tck::JTAG_DEFAULT);
    if let (true, false, Some(k)) = (mode.is_auto(), ctx.flag("--rescan"), ctx.bench.kept_clock("e200")) {
        // a session picked it already: no check, so no halt of a running core (dory serve)
        o.j.dap.swj_clock(k * 1000)?;
        crate::tck_cli::kept(ctx, k);
    } else if mode.is_auto() && !check {
        ctx.put("tck", json!({"khz": dory_probe::tck::START_KHZ, "source": "start clock, no check (this command needs no instruction stuffing)"}));
    } else if mode.is_auto() {
        // the clock found before for this target, checked, or a sweep (tck_cache.rs)
        let sys = dory_probe::doctor::clk_sys(&mut *o.j.runner)?;
        let mut w = dory_probe::tck_cache::Where::for_probe(&mut *o.j.runner)?;
        let mut t = dbg::E200Target { o: Some(o), clk_sys: sys, idcode: id, halted_running: false };
        let tid = t.id(id)?;
        match dory_probe::tck_cache::choose(&mut t, &mut w, dory_probe::tck_cache::Kind::E200, &tid, ctx.flag("--rescan"), mode == Khz::AutoThorough) {
            Ok(c) => {
                crate::tck_cli::report(ctx, &c);
                ctx.bench.chose_clock("e200", c.khz);
                o = t.o.take().unwrap();
            }
            // a core whose clock is too slow for the check's stuffed instructions: the command goes on at the start
            // clock rather than fail here (it may still fail on its own stuffing, but not on the check's)
            Err(e) => {
                let k = dory_probe::tck::START_KHZ;
                let why = if e.to_string().contains("bus error") {
                    // MP25 (G8765): devb_crc's MPU table refuses SIU_SYSDIV; the core is fine
                    "A refused read does this: an image's MPU table without the clock registers (SIU_SYSDIV, SIU_PCSIFR, PLLDIG) refuses the debugger too, which has Core0's rights (G8082, dulse W9341). `status` and `reset` don't check, so they're unaffected"
                } else {
                    "A core that can't run stuffed instructions does this (a slow clock, SIU_SYSDIV /16; or a hang, as P217's machine checks): `e200 reset` needs no check and recovers it (hang-reset.md)"
                };
                ctx.warn(format!("TCK check failed ({e}); going on at {k} kHz unchecked. {why}"));
                ctx.put("tck", json!({"khz": k, "source": "start clock: the check failed", "check_error": e.to_string()}));
                ctx.tck_khz = Some(k);
                o = match t.o.take() {
                    Some(o) => o,
                    None => {
                        let j = engine(ctx)?;
                        let aux = if ctx.num_or("--cpu", 0) == 1 { e200::IR_ACCESS_AUX_ONCE_1 } else { e200::IR_ACCESS_AUX_TAP_ONCE };
                        Once::attach_core(j, false, aux)?
                    }
                };
                o.j.dap.swj_clock(k * 1000)?;
            }
        }
    }
    ctx.put("idcode", hex(id));
    Ok((o, id))
}

/// `e200 status|halt|go|step --both`: an MPC5777C's two cores through ACCESS_AUX_PAR. Each core's state as the command
/// leaves it, and with `--tb` each halted core's timebase and `tb_skew` (Core0's less Core1's)
fn both(ctx: &mut Ctx, what: &str) -> Result<(), Fail> {
    use dory_probe::e200_multi as multi;
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("--both: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let tb = ctx.flag("--tb");
    // step --both wants both halted already, so only halt can halt Core1 here
    if what == "halt" {
        j = ncf42_guard_j(ctx, j)?;
    }
    let (_j, cores) = match what {
        "status" => multi::status_both(j, tb)?,
        "halt" => {
            let (j, par, v) = multi::halt_both(j, tb)?;
            ctx.put("par_osr", format!("{:#05x}", par.0));
            (j, v)
        }
        "go" => {
            let (j, par, v) = multi::go_both(j)?;
            ctx.put("par_osr", format!("{:#05x}", par.0));
            (j, v)
        }
        _ => multi::step_both(j, ctx.num_or("N", 1) as usize, tb)?,
    };
    for c in &cores {
        let pc = c.pc.map(|p| format!("  pc {}", hex(p))).unwrap_or_default();
        let t = c.tb.map(|t| format!("  tb {t}")).unwrap_or_default();
        ctx.say(format!("core {}: OSR {}{pc}{t}", c.cpu, c.osr));
    }
    if let (Some(a), Some(b)) = (cores[0].tb, cores[1].tb) {
        let d = a.wrapping_sub(b) as i64;
        ctx.say(format!("timebase, Core0 less Core1: {d}"));
        ctx.put("tb_skew", d);
    }
    let halted = cores.iter().any(|c| c.halted);
    let cj: Vec<_> = cores.iter().map(|c| json!({"cpu": c.cpu, "osr": c.osr, "halted": c.halted, "pc": c.pc.map(hex), "tb": c.tb})).collect();
    ctx.put("cores", cj);
    if halted && ctx.bench.keep_tap_enable() {
        ctx.put("tap_enable_kept", true);
    }
    Ok(())
}

/// G9535 `e200 cores`: both MPC5777C cores' state and PC FIFOs (read twice, 10 ms apart), and INTC's CPR per core,
/// with nothing halted or written ([`multi::view_core`]): no clock check either (it stuffs instructions)
pub fn cores(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_multi as multi;
    if ctx.has("--cpu") {
        return Err(Fail::usage("e200 cores reads both cores: no --cpu"));
    }
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("e200 cores: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let gap = std::time::Duration::from_millis(10);
    let (j, c0) = multi::view_core(j, 0, gap)?;
    let (j, c1) = multi::view_core(j, 1, gap)?;
    let mut cj = vec![];
    for c in [&c0, &c1] {
        let moving = match c.moving() {
            Some(true) => "branch targets moving",
            Some(false) => "the same eight targets 10 ms apart (a tight loop, or not running)",
            None => "PC FIFO not read (in reset)",
        };
        ctx.say(format!("core {}: OSR {}, {}; {moving}", c.cpu, c.osr_after, c.state()));
        if let Some((_, b)) = c.fifo {
            let newest = b[7];
            ctx.say(format!("  newest target {} ({}); oldest first: {}", hex(newest), region_by(id, newest), b.iter().map(|&v| hex(v)).collect::<Vec<_>>().join(" ")));
        }
        cj.push(json!({"cpu": c.cpu, "osr": format!("{:#05x}", c.osr_after.0), "osr_before": format!("{:#05x}", c.osr.0), "state": c.state(),
            "moving": c.moving(), "fifo": c.fifo.map(|(_, b)| b.iter().map(|&v| hex(v)).collect::<Vec<_>>()),
            "fifo_first": c.fifo.map(|(a, _)| a.iter().map(|&v| hex(v)).collect::<Vec<_>>()), "halts": c.halts}));
    }
    ctx.put("cores", cj);
    // INTC CPR_PRC0/1: two words over Core0's Nexus (a bus read), so not under --no-bus
    if let Some(why) = e200::no_bus() {
        ctx.say(format!("INTC CPR not read: {why}"));
        return Ok(());
    }
    let (_j, cpr) = multi::on_core_ro(j, 0, |o| o.nexus_read_each(&[dory_probe::e200_intc::BASE + 8, dory_probe::e200_intc::BASE + 0xC]))?;
    ctx.say(format!("INTC CPR: Core0 {}, Core1 {} (a source must be above its core's CPR to interrupt it)", cpr[0] & 0xF, cpr[1] & 0xF));
    ctx.put("cpr", json!([cpr[0] & 0xF, cpr[1] & 0xF]));
    Ok(())
}

/// G9571: when this command raised JCOMP from low (so it may just have set NCF 9, about 1 rise in 32, G9569), read
/// whether the part's FCCU reacts to NCF 9 and warn if it does: 1 Nexus read, 5 if enabled; not under --no-bus. The
/// read can only come after the rise (nothing answers before JCOMP is up)
fn ncf9_check(ctx: &mut Ctx, o: &mut O) {
    if !std::mem::take(&mut ctx.bench.tap_rose_ncf9) || !o.has_edbsr() || e200::no_bus().is_some() {
        return;
    }
    // G9575: with DORY_RISE_LOG, NCF 9 just after the rise (OP10, then NCF_S0: the read `safety` does)
    if ctx.bench.rise.is_some() {
        let s = dory_probe::e200_safety::read_ncf9_status(o, 0xC3F8_0000);
        if let Some(r) = ctx.bench.rise.as_mut() {
            r.1 = s;
        }
    }
    // the MPC5777C's FCCU (the only part with EDBSR, the z7)
    let r = dory_probe::e200_safety::read_ncf9(o, 0xC3F8_0000);
    if let Some(w) = dory_probe::e200_safety::ncf9_warning(&r) {
        ctx.warn(w);
    }
}

/// Q13: once, when this command raised the TAP-enable pin (JCOMP) from an input and leaves it up. The MPC5777C's
/// debug freeze holds from then until the pin goes (--tap-release)
fn freeze_notice(ctx: &mut Ctx) {
    if !std::mem::take(&mut ctx.bench.tap_rose) || ctx.bench.tap_release {
        return;
    }
    ctx.note("(JCOMP is up from here on. On the MPC5777C, once a core has halted (reset --halt counts), that holds the debug freeze through any go: SWT_A, PIT, STM, eMIOS channels with FREN and the other FRZ peripherals stay stopped until it goes (TR1); --tap-release lets it go at the end, which sets NCF 9 about 1 rise in 32, G9569)");
    ctx.put("freeze_started", true);
}

/// The probe, flushed, in JTAG at `--khz`, the OnCE not yet attached
fn engine(ctx: &mut Ctx) -> Result<J, Fail> {
    // a script left running by an earlier host would share the wire (as main.rs's connect)
    let mut iface = ctx.bench.link()?;
    crate::base_cli::settle(&mut ctx.bench, &mut *iface)?;
    let mut dap: DapB = ctx.bench.dap()?;
    freeze_notice(ctx);
    let _ = dap.disconnect();
    dap.connect(Port::Jtag)?;
    // auto: start at 1 MHz; connect() picks the clock once the OnCE is attached
    let khz: u32 = match ctx.khz(dory_probe::tck::JTAG_DEFAULT) {
        Khz::Fixed(k) => k,
        Khz::Auto | Khz::AutoThorough => dory_probe::tck::START_KHZ,
    };
    ctx.tck_khz = Some(khz);
    dap.swj_clock(khz * 1000)?;
    if ctx.flag("--tlr") {
        dory_probe::jtag::reset_to_idle(&mut dap)?;
    }
    Ok(EngineJtag { dap, runner: iface, off: ctx.flag("--slow") })
}

fn finish(ctx: &mut Ctx, mut o: O) -> Result<(), Fail> {
    if o.halts > 0 {
        if let Some(n) = ctx.core1_ncf42.take() {
            ncf42_halted(ctx, n);
        }
    }
    if o.redone > 0 {
        ctx.note(format!("({} words went the slow way: the fast path saw a late or failed instruction)", o.redone));
        ctx.put("redone_slowly", o.redone);
    }
    o.park()?;
    let halted = o.halted();
    o.release()?;
    // a halt outlasts the command only while the TAP stays enabled: the pin isn't let go then
    if halted && ctx.bench.keep_tap_enable() {
        ctx.put("tap_enable_kept", true);
    }
    Ok(())
}

/// G7398: the words that say what the FCCU does when NCF 42 sets, as a result field
fn ncf42_json(n: &dory_probe::e200_multi::Ncf42) -> serde_json::Value {
    json!({"lockstep": n.lockstep, "enabled": n.enabled, "reaction": n.reaction(), "words": n.words.iter().map(|w| hex(*w)).collect::<Vec<_>>()})
}

fn ncf42_refusal(n: &dory_probe::e200_multi::Ncf42) -> String {
    format!("Core1 runs in lockstep and the FCCU has NCF 42 enabled: halting Core1 sets NCF 42 (G7398), and the FCCU would react: {}. --force halts it anyway", n.reaction())
}

/// After a command halted a running Core1 in lockstep: the warning (with `--force` and NCF 42 armed), or the plain
/// G7398 one, once a bench
fn ncf42_halted(ctx: &mut Ctx, n: dory_probe::e200_multi::Ncf42) {
    ctx.put("ncf42", ncf42_json(&n));
    if !n.lockstep {
        return;
    }
    if n.enabled {
        ctx.warn(format!("--force: this halt of Core1 set NCF 42 (G7398), and the FCCU reacts: {}", n.reaction()));
    } else if !ctx.bench.ncf42_warned {
        ctx.bench.ncf42_warned = true;
        ctx.warn("halting Core1 in lockstep sets NCF 42 (G7398); no reaction is armed, so it only latches in NCF_S1");
    }
}

/// A command on a running Core1's OnCE: the NCF 42 words read through Core0's Nexus (no halt), and the gate set
/// in the OnCE so any halt the command would make is refused when the FCCU would react (G7398). Run 1 of
/// lockstep-guard.md: `clear --cpu 1` halts the core for a moment too (while_halted), and set NCF 42 and ALARM.
fn ncf42_arm(ctx: &mut Ctx, o: &mut O) -> Result<(), Fail> {
    let n = o.detour(|j| dory_probe::e200_multi::on_core(j, 0, dory_probe::e200_multi::read_ncf42).map(|(_, n)| n))?;
    if n.armed() && !ctx.flag("--force") {
        o.halt_gate = Some(ncf42_refusal(&n));
        ctx.put("ncf42", ncf42_json(&n));
    }
    ctx.core1_ncf42 = Some(n);
    Ok(())
}

/// Before an MPC5777C command halts both cores through ACCESS_AUX_PAR (`halt --both`, gdbserver), if Core1 is
/// running: refused when the FCCU would react, else the warning as [`ncf42_halted`]
fn ncf42_guard_j(ctx: &mut Ctx, j: J) -> Result<J, Fail> {
    let (j, halted, n) = dory_probe::e200_multi::core1_ncf42(j)?;
    if !halted {
        if n.armed() && !ctx.flag("--force") && !ctx.flag("--allow-ncf42") {
            ctx.put("ncf42", ncf42_json(&n));
            return Err(Fail::new("refused_by_policy", ncf42_refusal(&n)));
        }
        ncf42_halted(ctx, n);
    }
    Ok(j)
}

/// Halt if running; true if this command did, so it resumes after
fn ensure_halted(o: &mut O) -> Result<bool, Fail> {
    if o.halted() {
        return Ok(false);
    }
    o.halt()?;
    Ok(true)
}

fn done_with(ctx: &mut Ctx, mut o: O, was_running: bool) -> Result<(), Fail> {
    if was_running {
        o.resume()?;
        ctx.say("(the core was running: halted for this and resumed)");
    }
    ctx.put("was_running", was_running);
    finish(ctx, o)
}

/// Run `f` for a memory read: on a running e200z7 over Nexus with the core left running (`nexus` true), else
/// with the core halted as [`halted`] does
fn for_read<T>(ctx: &mut Ctx, nexus_ok: bool, f: impl FnOnce(&mut Ctx, &mut O, bool) -> Result<T, Fail>) -> Result<T, Fail> {
    let (mut o, _) = connect(ctx)?;
    if nexus_ok && o.has_edbsr() && !o.halted() {
        let r = f(ctx, &mut o, true);
        ctx.say("(the core running: read over Nexus)");
        ctx.put("was_running", true);
        ctx.put("nexus", true);
        let d = finish(ctx, o);
        let v = r?;
        d?;
        return Ok(v);
    }
    let was = ensure_halted(&mut o)?;
    let r = f(ctx, &mut o, false);
    let d = done_with(ctx, o, was);
    let v = r?;
    d?;
    Ok(v)
}

/// Run `f` with the core halted (halted here if it was running, and resumed after), then let the OnCE go
fn halted<T>(ctx: &mut Ctx, f: impl FnOnce(&mut Ctx, &mut O) -> Result<T, Fail>) -> Result<T, Fail> {
    let (mut o, _) = connect(ctx)?;
    let was = ensure_halted(&mut o)?;
    let r = f(ctx, &mut o);
    let d = done_with(ctx, o, was);
    let v = r?;
    d?;
    Ok(v)
}

/// Run `f` on the attached OnCE, then let it go whatever happened
fn attached<T>(ctx: &mut Ctx, f: impl FnOnce(&mut Ctx, &mut O, u32) -> Result<T, Fail>) -> Result<T, Fail> {
    attached_with(ctx, true, f)
}

fn attached_with<T>(ctx: &mut Ctx, check: bool, f: impl FnOnce(&mut Ctx, &mut O, u32) -> Result<T, Fail>) -> Result<T, Fail> {
    let (mut o, id) = connect_with(ctx, check)?;
    let r = f(ctx, &mut o, id);
    let d = finish(ctx, o);
    let v = r?;
    d?;
    Ok(v)
}

fn print_cpuscr(ctx: &Ctx, c: &e200::Cpuscr) {
    ctx.say(format!(
        "pc {:#010x}  ir {:#010x}  msr {:#010x}  ctl {:#010x}{}  wbbr {:#010x} {:#010x}",
        c.pc,
        c.ir,
        c.msr,
        c.ctl,
        if c.ctl & e200::ctl::PCINV != 0 { " (PC/IR invalid)" } else { "" },
        c.wbbr_lo,
        c.wbbr_hi
    ));
}

fn cpuscr_json(c: &e200::Cpuscr) -> serde_json::Value {
    json!({"pc": hex(c.pc), "ir": hex(c.ir), "msr": hex(c.msr), "ctl": hex(c.ctl), "pc_invalid": c.ctl & e200::ctl::PCINV != 0, "wbbr": [hex(c.wbbr_lo), hex(c.wbbr_hi)]})
}

fn be_words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks(4)
        .map(|c| {
            let mut w = [0u8; 4];
            w[..c.len()].copy_from_slice(c);
            u32::from_be_bytes(w)
        })
        .collect()
}

pub fn clocks(ctx: &mut Ctx) -> Result<(), Fail> {
    let secs = ctx.float_or("--seconds", 1.0);
    attached(ctx, |ctx, o, idcode| {
        let c = dbg::measure_clocks(o, idcode, secs)?;
        let mhz = |h: u32| format!("{:.2} MHz", h as f64 / 1e6);
        let regs: Vec<String> = c.registers.iter().map(|(n, v)| format!("{n} {v}")).collect();
        ctx.say(format!("{}: the core runs on {}", regs.join(", "), c.source));
        let per = if c.stm_div == 1 { String::new() } else { format!(", {} core clocks a count", c.stm_div) };
        ctx.say(format!("measured (STM over {:.2} s{per}): {}", c.seconds, mhz(c.measured_hz)));
        if let Some(r) = c.from_registers_hz {
            ctx.say(format!("from the registers, the crystal taken as {}: {}", mhz(c.fxosc_assumed_hz), mhz(r)));
        }
        match c.fxosc_measured_hz {
            Some(x) if c.disagrees => {
                let round = (x + 500_000) / 1_000_000 * 1_000_000;
                let f = format!("crystal: measured {}, NOT the {} taken; set DORY_FXOSC_HZ={round} for this board", mhz(x), mhz(c.fxosc_assumed_hz));
                ctx.say(&f);
                ctx.findings.push(f);
            }
            Some(x) => ctx.say(format!("crystal: measured {}, agrees with the {} taken", mhz(x), mhz(c.fxosc_assumed_hz))),
            None => ctx.say("crystal: not in the clock path now (the core is on the internal RC oscillator), so not measured"),
        }
        if let Some(how) = &c.etpu_source {
            ctx.say(format!("eTPU: {} ({how})", c.etpu_from_registers_hz.map(mhz).unwrap_or_else(|| "not worked out".into())));
        }
        ctx.put("clocks", &c);
        Ok(())
    })
}

pub fn set_break(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    attached(ctx, |ctx, o, _| {
        let k = dbg::set_break(o, a)?;
        ctx.say(format!("breakpoint {k} (IAC{k}) at {a:#010x}"));
        ctx.say("(kept by every dory e200 command until dory e200 clear)");
        ctx.put("breakpoint", json!({"n": k, "addr": hex(a)}));
        Ok(())
    })
}

pub fn watchpoint(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    if ctx.flag("--read") && ctx.flag("--write") {
        return Err(Fail::usage("--read and --write together: give neither for any access"));
    }
    let acc = if ctx.flag("--read") {
        dbg::Access::Read
    } else if ctx.flag("--write") {
        dbg::Access::Write
    } else {
        dbg::Access::Any
    };
    if let Some(v) = ctx.num("--value") {
        let size = ctx.num("--size").unwrap_or(4);
        return attached(ctx, |ctx, o, _| {
            let (k, d2, dvc) = dbg::set_watch_value(o, a, acc, size, v)?;
            ctx.say(format!("watchpoint {k} (DAC{k}) on {acc:?} accesses at {a:#010x}, only a {size}-byte value of {v:#x} (DVC{k} {dvc:#018x}, DBCR2 {d2:#010x})"));
            ctx.say("(kept by every dory e200 command until dory e200 clear)");
            ctx.put("watchpoint", json!({"n": k, "addr": hex(a), "access": format!("{acc:?}"), "value": hex(v), "size": size, "dbcr2": hex(d2), "dvc": format!("{dvc:#018x}")}));
            Ok(())
        });
    }
    if ctx.get("--size").is_some() {
        return Err(Fail::usage("--size goes with --value"));
    }
    attached(ctx, |ctx, o, _| {
        let k = dbg::set_watch(o, a, acc)?;
        ctx.say(format!("watchpoint {k} (DAC{k}) on {acc:?} accesses at {a:#010x}"));
        ctx.say("(kept by every dory e200 command until dory e200 clear)");
        ctx.put("watchpoint", json!({"n": k, "addr": hex(a), "access": format!("{acc:?}")}));
        Ok(())
    })
}

/// DBERC0's set bits by name (CRM Rev. 2 Table 12-15), the ones Dory sets
fn dberc0_names(v: u32) -> String {
    use e200::dberc0 as d;
    let mut n: Vec<String> = [(d::IDM, "IDM"), (d::DAC1, "DAC1"), (d::DAC2, "DAC2")].iter().filter(|(b, _)| v & b != 0).map(|(_, s)| s.to_string()).collect();
    let rest = v & !(d::IDM | d::DAC1 | d::DAC2);
    if rest != 0 {
        n.push(format!("{rest:#010x}"));
    }
    n.join(", ")
}

/// DBERC0 for a run (G8876): `want` hands DAC1, DAC2 and IDM to software (H's PB31: a probe that owns a DAC as its
/// stack limit while EDM stays set for --stop); otherwise anything a run left there goes back to the debugger. The
/// CRM says only power-on or a TAP reset clears it, but on the DEVB it read 0 again after `e200 reset` (SD35, 3 of
/// 3), so the give-back matters only between a run and the next reset
fn dberc0(ctx: &mut Ctx, o: &mut Once<impl e200::Jtag>, want: bool) -> Result<(), Fail> {
    use e200::{dberc0 as d, rs};
    if !o.has_edbsr() {
        return if want { Err(Fail::usage("--sw-dacs: an e200z7 (DBERC0)")) } else { Ok(()) };
    }
    let was = o.read32(rs::DBERC0)?;
    let to = if want { d::SW_DACS } else { 0 };
    if was == to {
        if want {
            ctx.say(format!("DBERC0 {to:#010x} already: DAC1, DAC2 and IDM are the software's"));
            ctx.put("dberc0", hex(to));
        }
        return Ok(());
    }
    o.write32(rs::DBERC0, to)?;
    let now = o.read32(rs::DBERC0)?;
    if now != to {
        return Err(Fail::new("target_fault", format!("DBERC0 wrote {to:#010x}, read back {now:#010x}")));
    }
    if want {
        ctx.say(format!("DBERC0 {to:#010x}: DAC1, DAC2 and IDM are the software's for this run (EDM stays set, so --stop still halts; their hits are the software's Debug interrupt, in DBSR)"));
        ctx.note("(`e200 clear` or the next run-ram without --sw-dacs gives DAC1/DAC2 back; `e200 reset` did too on the DEVB, SD35)");
    } else {
        ctx.say(format!("DBERC0 was {was:#010x} (a --sw-dacs run): given back to the debugger"));
    }
    ctx.put("dberc0", hex(to));
    Ok(())
}

pub fn clear(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = match ctx.get("WHAT") {
        None | Some("all") => None,
        Some(x) => Some(crate::cli::num(x).map_err(|e| Fail::usage(format!("WHAT: {e}, or all")))?),
    };
    attached(ctx, |ctx, o, _| {
        dberc0(ctx, o, false)?;
        let n = dbg::clear(o, a)?;
        ctx.say(format!("{n} cleared"));
        ctx.put("cleared", n);
        Ok(())
    })
}

pub fn breaks(ctx: &mut Ctx) -> Result<(), Fail> {
    attached(ctx, |ctx, o, _| {
        let p = dbg::points(o)?;
        for (k, a) in &p.breaks {
            ctx.say(format!("breakpoint {k} (IAC{k}) {a}"));
        }
        for (k, a, acc) in &p.watches {
            ctx.say(format!("watchpoint {k} (DAC{k}) {a} on {acc:?}"));
        }
        if p.breaks.is_empty() && p.watches.is_empty() {
            ctx.say("none");
        }
        ctx.put("points", &p);
        // the z7's DBERC0 (G8876): which debug events are the software's, read over the OnCE, running or not
        if o.has_edbsr() {
            let v = o.read32(e200::rs::DBERC0)?;
            if v != 0 {
                ctx.say(format!("DBERC0 {v:#010x}: {} the software's (a --sw-dacs run; e200 clear gives them back)", dberc0_names(v)));
            }
            ctx.put("dberc0", hex(v));
        }
        Ok(())
    })
}

pub fn wait(ctx: &mut Ctx) -> Result<(), Fail> {
    let secs = ctx.float_or("--seconds", 10.0);
    attached(ctx, |ctx, o, _| match dbg::wait(o, Duration::from_secs_f64(secs))? {
        Some(st) => {
            ctx.say(format!("halted at {:#010x}: {} (DBSR {:#010x})", st.pc, st.why.join(", "), st.dbsr));
            // a DAC hit that ran on (G8872): where the access was, straight-line code assumed
            let dac = e200::dbsr::DAC1R | e200::dbsr::DAC1W | e200::dbsr::DAC2R | e200::dbsr::DAC2W;
            let k = e200::dbsr::dac_offset(st.dbsr);
            if st.dbsr & dac != 0 && k > 0 {
                ctx.say(format!("  DAC_OFST {k}: the core ran {k} instruction{} past the access before halting (at {:#010x} if the code between is straight 32-bit instructions)", if k == 1 { "" } else { "s" }, st.pc.wrapping_sub(4 * (k + 1))));
                ctx.put("dac_offset", k);
            }
            ctx.put("halted", &st);
            Ok(())
        }
        None => {
            ctx.say(format!("still running after {secs} s"));
            ctx.put("running", true);
            Err(Fail::new("timeout", format!("still running after {secs} s")))
        }
    })
}

pub fn faults(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut o, id) = connect(ctx)?;
    let was = ensure_halted(&mut o)?;
    let r = (|| -> Result<(), Fail> {
        let f = dbg::faults(&mut o)?;
        // the PC's region by the part file (G9531: the MPC5606BK's map named MPC5777C flash "somewhere unmapped")
        ctx.say(format!("pc {:#010x} ({}), msr {:#010x}", f.pc, region_by(id, f.pc), f.msr));
        ctx.say(format!("srr0 {:#010x} srr1 {:#010x}  csrr0 {:#010x} csrr1 {:#010x}", f.srr0, f.srr1, f.csrr0, f.csrr1));
        ctx.say(format!("esr {:#010x} [{}]  dear {:#010x}  mcsr {:#010x}  ivpr {:#010x}", f.esr, f.esr_bits.join(" "), f.dear, f.mcsr, f.ivpr));
        let why = if f.resets.is_empty() { "no flags".to_string() } else { f.resets.join(", ") };
        match (f.siu_rsr, f.rgm_fes, f.rgm_des) {
            (Some(v), _, _) => ctx.say(format!("SIU_RSR {v:#010x}: {}", if f.resets.is_empty() { "no reset source flagged".to_string() } else { format!("last reset {why}") })),
            (None, Some(fes), Some(des)) => ctx.say(format!("RGM_FES {fes:#06x} RGM_DES {des:#06x}: {why}")),
            _ => {}
        }
        ctx.put("faults", &f);
        Ok(())
    })();
    let d = done_with(ctx, o, was);
    r?;
    d
}

/// A PC's region by the part file the IDCODE picks
fn region_by(id: u32, pc: u32) -> String {
    dbg::region_of(dory_probe::parts::active().by_idcode(id).map(|l| &l.file), pc)
}

/// Where a probe-looped script's time went (G8472), when the firmware says
fn say_split(ctx: &mut Ctx, sp: &crate::engine::Split) {
    let each = |us: u32, n: u32| if n == 0 { 0.0 } else { us as f64 / n as f64 };
    let rest = sp.us.saturating_sub(sp.dap_us + sp.emit_us);
    ctx.say(format!(
        "on the probe: {:.2} s, {} DAP commands {:.2} s ({:.0} us each), {} records {:.2} s ({:.0} us each), the rest {:.2} s",
        sp.us as f64 / 1e6,
        sp.daps,
        sp.dap_us as f64 / 1e6,
        each(sp.dap_us, sp.daps),
        sp.emits,
        sp.emit_us as f64 / 1e6,
        each(sp.emit_us, sp.emits),
        rest as f64 / 1e6
    ));
    ctx.put("probe_split", sp);
}

pub fn profile(ctx: &mut Ctx) -> Result<(), Fail> {
    let n = ctx.num_or("--samples", 200) as usize;
    attached(ctx, |ctx, o, id| {
        let t = Instant::now();
        if o.has_edbsr() && !ctx.flag("--halt") {
            // the z7's PC FIFO, read with the core running (e200_watch.rs)
            if o.halted() {
                return Err(Fail::new("target_fault", "the core is halted: profile samples a running core (dory e200 go)"));
            }
            let gap = Duration::from_millis(ctx.num_or("--gap-ms", 2) as u64);
            // the loop on the probe's engine unless asked not to (G8364); a probe without one loops here
            let on_probe = if ctx.flag("--host-loop") { None } else { watch::fifo_profile_engine(o, n as u32, gap.as_micros().min(u32::MAX as u128) as u32) };
            let looped = if on_probe.is_some() { "probe" } else { "host" };
            let on_probe_ran = on_probe.is_some();
            let p = match on_probe {
                Some(r) => r?,
                None => watch::fifo_profile(o, n, gap)?,
            };
            let secs = t.elapsed().as_secs_f64();
            let fresh = p.reads;
            ctx.say(format!("{} PC FIFO reads in {secs:.2} s, looped on the {looped}, the core never halted; {} the same as the read before", p.reads, p.unchanged));
            ctx.put("loop", looped);
            if let Some(sp) = crate::engine::take_split().filter(|_| on_probe_ran) {
                say_split(ctx, &sp);
            }
            ctx.say("the latest branch target at each read (where the core last branched to, not the PC):");
            for (a, c) in p.newest.iter().take(20) {
                ctx.say(format!("  {a:#010x} {c:>6}  {:5.1}%  {}", 100.0 * *c as f64 / fresh.max(1) as f64, region_by(id, *a)));
            }
            if p.halted_reads > 0 {
                ctx.note(format!("{} reads found the core in debug mode: something else halted it", p.halted_reads));
            }
            ctx.put("method", "pcfifo");
            ctx.put("samples", p.reads);
            ctx.put("unchanged", p.unchanged);
            ctx.put("halted_reads", p.halted_reads);
            ctx.put("seconds", secs);
            ctx.put("targets", p.newest.iter().map(|(a, c)| json!({"target": hex(*a), "count": c, "region": region_by(id, *a)})).collect::<Vec<_>>());
            ctx.put("anywhere", p.anywhere.iter().take(64).map(|(a, c)| json!({"target": hex(*a), "reads": c})).collect::<Vec<_>>());
            return Ok(());
        }
        // G9560: this way samples by halting the core, which --no-bus forbids: said here, before any halt
        if let Some(why) = e200::no_bus() {
            return Err(Fail::new("refused_by_policy", format!("profile: a halt for each sample ({}): refused under --no-bus: {why}", if o.has_edbsr() { "--halt" } else { "no PC FIFO on this core" })));
        }
        let (h, total) = dbg::profile(o, n, Duration::from_millis(2))?;
        let secs = t.elapsed().as_secs_f64();
        ctx.say(format!("{total} PC samples in {secs:.2} s (each one halts the core for a few ms):"));
        for (p, c) in h.iter().take(20) {
            ctx.say(format!("  {p:#010x} {c:>6}  {:5.1}%  {}", 100.0 * *c as f64 / total as f64, region_by(id, *p)));
        }
        ctx.put("method", "halt");
        ctx.put("samples", total);
        ctx.put("seconds", secs);
        ctx.put("pcs", h.iter().map(|(p, c)| json!({"pc": hex(*p), "count": c, "region": region_by(id, *p)})).collect::<Vec<_>>());
        Ok(())
    })
}

/// `dory e200 pcfifo`: the z7's last eight change-of-flow targets, oldest first; the core isn't stopped
pub fn pcfifo(ctx: &mut Ctx) -> Result<(), Fail> {
    attached(ctx, |ctx, o, id| {
        if !o.has_edbsr() {
            return Err(Fail::new("unsupported", "the PC FIFO is the e200z759n3's (MPC5777C); this core's OnCE ID isn't one"));
        }
        let f = watch::pcfifo(o)?;
        let state = if o.last_osr.debug() { "halted" } else { "running" };
        ctx.say(format!("the last eight branch targets, oldest first (the core {state}, not stopped for this):"));
        for a in f {
            ctx.say(format!("  {a:#010x}  {}", region_by(id, a)));
        }
        ctx.put("core", state);
        ctx.put("targets", f.iter().map(|a| hex(*a)).collect::<Vec<_>>());
        Ok(())
    })
}

/// `dory e200 count`: one kind of event counted by the debug counter while the core runs
pub fn count(ctx: &mut Ctx) -> Result<(), Fail> {
    let kinds = [ctx.has("--dac"), ctx.has("--iac"), ctx.flag("--insns"), ctx.flag("--irqs")];
    if kinds.iter().filter(|&&k| k).count() != 1 {
        return Err(Fail::usage("one of --dac ADDR, --iac ADDR, --insns, --irqs"));
    }
    if (ctx.flag("--read") || ctx.flag("--write") || ctx.has("--end")) && !ctx.has("--dac") {
        return Err(Fail::usage("--read, --write and --end go with --dac"));
    }
    let ev = if let Some(a) = ctx.num("--dac") {
        let (r, w) = match (ctx.flag("--read"), ctx.flag("--write")) {
            (false, false) => (true, true),
            x => x,
        };
        watch::Event::Data { addr: a, end: ctx.num("--end"), read: r, write: w }
    } else if let Some(a) = ctx.num("--iac") {
        if a & 1 != 0 {
            return Err(Fail::usage(format!("--iac {a:#010x}: instructions are halfword aligned")));
        }
        watch::Event::Insn { addr: a }
    } else if ctx.flag("--insns") {
        watch::Event::Instructions
    } else {
        watch::Event::Interrupts
    };
    let secs = ctx.float_or("--seconds", 1.0);
    let every = Duration::from_secs_f64(ctx.float_or("--every", 0.25));
    let words: Vec<u32> = ctx.num("--word").into_iter().collect();
    attached(ctx, |ctx, o, _| {
        if o.halted() {
            return Err(Fail::new("target_fault", "the core is halted: count needs it running (dory e200 go)"));
        }
        let events = ctx.events.clone();
        let c = watch::count(o, ev, secs, every, &words, &mut |r| {
            if let Some(f) = &events {
                f(json!({"kind": "reading", "t_s": r.t_s, "count": r.count}));
            }
        })?;
        for r in &c.readings {
            ctx.say(format!("{:8.3} s  {:>12}  (read with the core running)", r.t_s, r.count));
        }
        ctx.say(format!("{} events in {:.3} s ({:.0} a second), the core halted only to set up and to read the end", c.count, c.seconds, c.count as f64 / c.seconds.max(1e-9)));
        if c.saturated {
            ctx.note("the counter reached 0 and stopped: 2^32 events or more");
        }
        if let (Some(b), Some(a)) = (c.before.first(), c.after.first()) {
            ctx.say(format!("--word {:#010x}: {b:#010x} before, {a:#010x} after ({} more)", words[0], a.wrapping_sub(*b)));
            ctx.put("word", json!({"addr": hex(words[0]), "before": hex(*b), "after": hex(*a), "delta": a.wrapping_sub(*b)}));
        }
        ctx.put("event", ev);
        ctx.put("count", c.count);
        ctx.put("seconds", c.seconds);
        ctx.put("saturated", c.saturated);
        ctx.put("reread", c.reread);
        ctx.put("readings", &c.readings);
        Ok(())
    })
}

/// `dory e200 pmc`: the performance monitor registers, or a count of up to four events (e200_pmc.rs)
pub fn pmc(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_pmc as pm;
    let events = match ctx.get("--events").map(str::to_string) {
        Some(l) => l.split(',').filter(|x| !x.is_empty()).map(|x| pm::event_number(x).ok_or_else(|| Fail::usage(format!("--events {x}: not an event (a name `dory e200 pmc --help` lists, or a number 0-255)")))).collect::<Result<Vec<_>, _>>()?,
        None => vec![],
    };
    if events.len() > 4 {
        return Err(Fail::usage(format!("--events: {} given, the core has four counters", events.len())));
    }
    if events.is_empty() && (ctx.has("--seconds") || ctx.has("--word")) {
        return Err(Fail::usage("--seconds and --word go with --events"));
    }
    let secs = ctx.float_or("--seconds", 1.0);
    let words: Vec<u32> = ctx.num("--word").into_iter().collect();
    let latch = ctx.num("--latch");
    if latch.is_some() && (events.len() != 1 || !words.is_empty()) {
        return Err(Fail::usage("--latch counts one event on PMC0: give one in --events, and no --word"));
    }
    if latch.is_none() && ctx.has("--every-ms") {
        return Err(Fail::usage("--every-ms goes with --latch"));
    }
    if let Some(n) = latch {
        if n == 0 || n > 1 << 31 {
            return Err(Fail::usage(format!("--latch {n}: 1 to 2^31 (2147483648)")));
        }
    }
    let every = Duration::from_millis(ctx.num_or("--every-ms", 10) as u64);
    attached(ctx, |ctx, o, _| {
        if !o.has_edbsr() {
            return Err(Fail::new("target_fault", "the performance monitor is the e200z759n3's (MPC5777C): this core hasn't one"));
        }
        if let Some(n) = latch {
            if o.halted() {
                return Err(Fail::new("target_fault", "the core is halted: a latch needs it running (dory e200 go)"));
            }
            let l = pm::latch(o, events[0], n, secs, every)?;
            let ev = pm::event_name(l.event);
            match l.hit_s {
                Some(s) => ctx.say(format!("{ev}: number {n} came within {:.1} ms of the start (DC1 polled every {} ms, {} polls)", s * 1000.0, every.as_millis(), l.polls)),
                None => ctx.say(format!("{ev}: no latch in {:.3} s ({} polls)", l.seconds, l.polls)),
            }
            ctx.say(format!(
                "{} counted from the resume to the halt at the end ({:.3} s); PMC0 started at {:#010x}, its watchpoint (#23) on counter bit {} (from the LSB); the core halted only to set up and to read the end, PMRs, WT, DTSTC and DC1 put back",
                l.counted, l.seconds, l.start, l.bit
            ));
            if l.saw_halt {
                ctx.say("something else halted the core during the polls (OSR)");
            }
            ctx.put("event", &ev);
            ctx.put("n", n);
            ctx.put("hit_ms", l.hit_s.map(|s| s * 1000.0));
            ctx.put("polls", l.polls);
            ctx.put("counted", l.counted);
            ctx.put("seconds", l.seconds);
            ctx.put("counter_bit", l.bit);
            ctx.put("start", hex(l.start));
            ctx.put("saw_halt", l.saw_halt);
            if l.hit_s.is_none() {
                return Err(Fail::new("timeout", format!("{ev} number {n} not latched in {:.3} s", l.seconds)));
            }
            return Ok(());
        }
        if events.is_empty() {
            let was = ensure_halted(o)?;
            let p = match pm::read_all(o) {
                Ok(p) => p,
                Err(e) => {
                    if was {
                        o.resume()?;
                    }
                    return Err(e.into());
                }
            };
            ctx.say(format!("PMGC0 {:#010x}{}", p.pmgc0, if p.pmgc0 & pm::FAC != 0 { " (frozen)" } else { "" }));
            for k in 0..4 {
                let ev = p.pmlca[k] >> 16 & 0xFF;
                ctx.say(format!("PMC{k} {:>10}  PMLCa{k} {:#010x} (event {}{})  PMLCb{k} {:#010x}", p.pmc[k], p.pmlca[k], pm::event_name(ev), if p.pmlca[k] & pm::FC != 0 { ", frozen" } else { "" }, p.pmlcb[k]));
            }
            ctx.put("pmgc0", hex(p.pmgc0));
            ctx.put("pmc", p.pmc.to_vec());
            ctx.put("pmlca", p.pmlca.iter().map(|&x| hex(x)).collect::<Vec<_>>());
            ctx.put("pmlcb", p.pmlcb.iter().map(|&x| hex(x)).collect::<Vec<_>>());
            if was {
                o.resume()?;
                ctx.say("(the core was running: halted for this and resumed)");
            }
            ctx.put("was_running", was);
            return Ok(());
        }
        if o.halted() {
            return Err(Fail::new("target_fault", "the core is halted: a count needs it running (dory e200 go)"));
        }
        let c = pm::count(o, &events, secs, &words)?;
        for (e, n) in &c.counts {
            ctx.say(format!("{:>12}  {} ({:.0} a second)", n, pm::event_name(*e), *n as f64 / c.seconds.max(1e-9)));
        }
        ctx.say(format!("in {:.3} s, the core halted only to set up and to read the end; the registers put back", c.seconds));
        if let (Some(b), Some(a)) = (c.before.first(), c.after.first()) {
            ctx.say(format!("--word {:#010x}: {b:#010x} before, {a:#010x} after ({} more)", words[0], a.wrapping_sub(*b)));
            ctx.put("word", json!({"addr": hex(words[0]), "before": hex(*b), "after": hex(*a), "delta": a.wrapping_sub(*b)}));
        }
        ctx.put("counts", c.counts.iter().map(|(e, n)| json!({"event": pm::event_name(*e), "number": e, "count": n})).collect::<Vec<_>>());
        ctx.put("seconds", c.seconds);
        Ok(())
    })
}

/// `dory e200 nexus watch`: a data-trace range as a watchpoint, latched in DC1, the core never stopped
pub fn nexus_watch(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    let end = ctx.num_or("--end", a | 3);
    if ctx.flag("--read") && ctx.flag("--write") {
        return Err(Fail::usage("--read and --write together: give neither for any access"));
    }
    let (r, w) = match (ctx.flag("--read"), ctx.flag("--write")) {
        (false, false) => (true, true),
        x => x,
    };
    let secs = ctx.float_or("--seconds", 5.0);
    attached(ctx, |ctx, o, _| {
        let l = watch::dtc_latch(o, a, end, r, w, secs, Duration::from_millis(ctx.num_or("--every-ms", 10) as u64))?;
        let what = match (r, w) {
            (true, true) => "an access",
            (true, false) => "a load",
            _ => "a store",
        };
        match l.hit_s {
            Some(t) => ctx.say(format!("{what} in {a:#010x}..={end:#010x} within {t:.3} s of arming (poll {} of DC1, {:#010x})", l.polls, l.dc1)),
            None => ctx.say(format!("no {} in {a:#010x}..={end:#010x} in {secs} s ({} polls of DC1)", what.trim_start_matches("a ").trim_start_matches("an "), l.polls)),
        }
        if l.saw_halt {
            ctx.note("the core was in debug mode at some poll: something else halted it");
        }
        ctx.put("hit", l.hit_s.is_some());
        ctx.put("latch", &l);
        ctx.put("range", json!({"start": hex(a), "end": hex(end), "read": r, "write": w}));
        if l.hit_s.is_none() {
            return Err(Fail::new("timeout", format!("no hit in {secs} s")));
        }
        Ok(())
    })
}

pub fn bus_watch(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_client as cl;
    let a = ctx.num("ADDR").unwrap();
    let name = ctx.get("--client").unwrap_or("nxdm").to_string();
    let Some(ir) = cl::client_ir(&name) else {
        return Err(Fail::usage(format!("--client {name}: nxdm, nxdm-b or sipi")));
    };
    let acc = match (ctx.flag("--read"), ctx.flag("--write")) {
        (true, true) => return Err(Fail::usage("--read and --write together: give neither for any access")),
        (true, false) => cl::Access::Read,
        (false, true) => cl::Access::Write,
        _ => cl::Access::Any,
    };
    let secs = ctx.float_or("--seconds", 5.0);
    let every = Duration::from_millis(ctx.num_or("--every-ms", 10) as u64);
    attached(ctx, |ctx, o, id| {
        if id & 0x0FFF_FFFF != 0x0837_701D {
            return Err(Fail::usage("bus-watch: the MPC5777C's NXDM/NXSI clients; this isn't one"));
        }
        let w = cl::bus_watch(&mut o.j, ir, a, acc, secs, every);
        // the OnCE back, whatever happened
        {
            use dory_probe::e200::Jtag;
            o.j.pause_dr()?;
            o.j.scans(&[e200::Scan::ir(o.aux_ir as u64, e200::JTAGC_IR_LEN)])?;
        }
        let w = w?;
        ctx.say(format!("{}: IR captured {:#06b}; watchpoint #1 on {acc:?} accesses at {a:#010x}, WT DTS 0b101", w.client, w.ir_capture));
        let show = |v: &Vec<(String, u32)>| v.iter().map(|(n, x)| format!("{n} {x:#010x}")).collect::<Vec<_>>().join(" ");
        ctx.say(format!("before: {}", show(&w.before)));
        ctx.say(format!("armed:  {}", show(&w.armed)));
        match w.changed_s {
            Some(t) => {
                let moved: Vec<String> = w.at_end.iter().zip(&w.expected).filter(|(x, e)| x.1 != e.1).map(|(x, e)| format!("{} {:#010x} -> {:#010x}", x.0, e.1, x.1)).collect();
                ctx.say(format!("moved within {t:.3} s (poll {}): {}", w.polls, moved.join(", ")));
            }
            None => ctx.say(format!("nothing moved in {secs} s ({} polls)", w.polls)),
        }
        ctx.say("(disarmed: WT, BWC1, DC1 0)");
        ctx.put("hit", w.changed_s.is_some());
        ctx.put("watch", json!({"addr": hex(a), "access": format!("{acc:?}"), "client": name}));
        let hexes = |v: &Vec<(String, u32)>| v.iter().map(|(n, x)| (n.clone(), json!(hex(*x)))).collect::<serde_json::Map<_, _>>();
        ctx.put("client", w.client);
        ctx.put("ir_capture", format!("{:#06b}", w.ir_capture));
        ctx.put("before", hexes(&w.before));
        ctx.put("expected", hexes(&w.expected));
        ctx.put("armed", hexes(&w.armed));
        ctx.put("at_end", hexes(&w.at_end));
        ctx.put("changed_s", w.changed_s);
        ctx.put("polls", w.polls);
        if w.changed_s.is_none() {
            return Err(Fail::new("timeout", format!("nothing moved in {secs} s")));
        }
        Ok(())
    })
}

pub fn capture(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    let count = ctx.num_or("--count", 10) as usize;
    let secs = ctx.float_or("--seconds", 5.0);
    let quiet = ctx.flag("--quiet");
    let read = ctx.flag("--read");
    let w = match ctx.num("--end") {
        None => dbg::Watch::Word(a),
        Some(e) if e > a => dbg::Watch::Range(a, e),
        Some(e) => return Err(Fail::usage(format!("--end {e:#010x}: past ADDR {a:#010x}"))),
    };
    attached(ctx, |ctx, o, _| {
        let events = ctx.events.clone();
        let h = dbg::capture(o, w, read, count, Duration::from_secs_f64(secs), quiet, &mut |h| {
            if let Some(f) = &events {
                let mut e = serde_json::to_value(h).unwrap_or_default();
                e["kind"] = json!("hit");
                f(e);
            }
        })?;
        for x in &h {
            match w {
                dbg::Watch::Word(_) => ctx.say(format!("{:8.3} s  hit: pc={:#010x} lr={:#010x} [{a:#010x}] = {:#010x}", x.t_s, x.pc, x.lr, x.value)),
                dbg::Watch::Range(..) => ctx.say(format!("{:8.3} s  hit: pc={:#010x} lr={:#010x} code before pc {}", x.t_s, x.pc, x.lr, x.code.as_deref().unwrap_or("?"))),
            }
        }
        if let dbg::Watch::Range(lo, hi) = w {
            ctx.put("range", [hex(lo), hex(hi)]);
        }
        ctx.put("access", if read { "load" } else { "store" });
        ctx.put("hits", &h);
        Ok(())
    })
}

pub fn sample(ctx: &mut Ctx) -> Result<(), Fail> {
    let addrs = ctx.nums("ADDR");
    let count = ctx.num_or("--count", 10) as usize;
    if count == 0 {
        return Err(Fail::usage("--count 0"));
    }
    let ms = ctx.get("--seconds").map(|_| 1000.0 * ctx.float_or("--seconds", 0.0) / count as f64).unwrap_or(100.0);
    attached(ctx, |ctx, o, _| {
        let events = ctx.events.clone();
        let r = dbg::sample(o, &addrs, Duration::from_secs_f64(ms / 1000.0), count, &mut |t, v| {
            if let Some(f) = &events {
                f(json!({"kind": "sample", "t_s": t, "values": v.iter().map(|x| hex(*x)).collect::<Vec<_>>()}));
            }
        })?;
        let mut rows = vec![];
        for (t, v) in r {
            ctx.say(format!("{t:8.3} s  {}", v.iter().map(|x| format!("{x:#010x}")).collect::<Vec<_>>().join("  ")));
            rows.push(json!({"t_s": t, "values": v.iter().map(|x| hex(*x)).collect::<Vec<_>>()}));
        }
        ctx.put("addrs", addrs.iter().map(|a| hex(*a)).collect::<Vec<_>>());
        ctx.put("samples", rows);
        Ok(())
    })
}

pub fn id(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut o, idcode) = connect(ctx)?;
    let core_id = o.read32(e200::rs::JTAG_ID)?;
    let osr = o.status()?;
    let known = dory_probe::jtag::known_part(idcode);
    ctx.say(format!(
        "JTAGC IDCODE {idcode:#010x} (PRN {}, design centre {:#x}, part {:#x}, manufacturer {:#x}){}",
        idcode >> 28,
        idcode >> 22 & 0x3F,
        idcode >> 12 & 0x3FF,
        idcode >> 1 & 0x7FF,
        known.as_deref().map(|n| format!(": {n}")).unwrap_or_default()
    ));
    ctx.say(format!("OnCE JTAG ID {core_id:#010x}, OSR {osr}"));
    ctx.put("known_part", &known);
    ctx.put("once_jtag_id", hex(core_id));
    ctx.put("osr", format!("{:#05x}", osr.0));
    // the MPC5777C: one SIU_MIDR and PFLASH_PFCR1, read over Nexus with the core running (halting latched the debug
    // freeze, TR1, G9523); it has no MIDR2 or PFCR0 where the MPC560xB has them (G9529)
    if known.as_deref().is_some_and(|n| n.contains("MPC5777C")) && o.has_edbsr() {
        let w = o.nexus_read_each(&[e200::SIU_MIDR_5777, e200::PFLASH_PFCR1_5777])?;
        let m = e200::decode_midr_5777(w[0]);
        ctx.say(format!("SIU MIDR {:#010x}: {}, {} package, mask {} (major {} minor {})", w[0], m.part, m.package, m.mask.unwrap_or("not named in the RM"), m.major_mask, m.minor_mask));
        ctx.say(format!("PFLASH PFCR1 {:#010x}", w[1]));
        ctx.put("midr", &m);
        ctx.put("pfcr1", hex(w[1]));
        return done_with(ctx, o, false);
    }
    let was = ensure_halted(&mut o)?;
    let r = (|| -> Result<_, Error> { Ok((o.read32_mem(e200::SIUL_MIDR1)?, o.read32_mem(e200::SIUL_MIDR2)?, o.read32_mem(e200::PFLASH_PFCR0)?)) })();
    let (m1, m2, pfcr0) = match r {
        Ok(v) => v,
        Err(e) => {
            let _ = done_with(ctx, o, was);
            return Err(e.into());
        }
    };
    let m = e200::decode_midr(m1, m2);
    ctx.say(format!("SIUL MIDR1 {m1:#010x} MIDR2 {m2:#010x}: {}, {}, {} KB flash{}, major mask {} minor mask {}", m.part, m.package, m.flash_kb, if m.data_flash { " + data flash" } else { "" }, m.major_mask, m.minor_mask));
    ctx.say(format!("PFLASH PFCR0 {pfcr0:#010x}"));
    ctx.put("midr", &m);
    ctx.put("pfcr0", hex(pfcr0));
    done_with(ctx, o, was)
}

pub fn status(ctx: &mut Ctx) -> Result<(), Fail> {
    if ctx.flag("--both") {
        return both(ctx, "status");
    }
    attached_with(ctx, false, |ctx, o, idcode| {
        let s = o.status()?;
        ctx.say(format!("IDCODE {idcode:#010x}  OSR {s}"));
        ctx.put("osr", format!("{:#05x}", s.0));
        ctx.put("halted", o.halted());
        if let Some(e) = o.entry {
            print_cpuscr(ctx, &e);
            ctx.put("cpuscr", cpuscr_json(&e));
        }
        Ok(())
    })
}

pub fn halt(ctx: &mut Ctx) -> Result<(), Fail> {
    if ctx.flag("--both") {
        return both(ctx, "halt");
    }
    attached(ctx, |ctx, o, _| {
        let e = o.halt()?;
        print_cpuscr(ctx, &e);
        ctx.put("cpuscr", cpuscr_json(&e));
        Ok(())
    })
}

pub fn go(ctx: &mut Ctx) -> Result<(), Fail> {
    if ctx.flag("--both") {
        return both(ctx, "go");
    }
    attached(ctx, |ctx, o, _| {
        if !o.halted() {
            ctx.say("already running");
            ctx.put("already_running", true);
        } else {
            o.resume()?;
            let s = o.status()?;
            ctx.say(format!("resumed (OSR {s})"));
            ctx.put("osr", format!("{:#05x}", s.0));
        }
        Ok(())
    })
}

pub fn step(ctx: &mut Ctx) -> Result<(), Fail> {
    if ctx.flag("--both") {
        return both(ctx, "step");
    }
    let n = ctx.num_or("N", 1);
    // MSR EE/CE off for each instruction unless --ints, as the ARM `step` (Q12): otherwise a timer that kept
    // running while halted has its interrupt taken, and the step lands in the handler
    let ints = ctx.flag("--ints");
    attached(ctx, |ctx, o, _| {
        ensure_halted(o)?;
        let mut steps = vec![];
        for _ in 0..n {
            let c = if ints { o.step()? } else { o.step_masked()? };
            print_cpuscr(ctx, &c);
            steps.push(cpuscr_json(&c));
        }
        ctx.put("steps", steps);
        Ok(())
    })
}

fn spr_arg(ctx: &Ctx) -> Result<(String, u32), Fail> {
    let name = ctx.get("NAME").unwrap_or_default().to_ascii_lowercase();
    let n = crate::e200_trace::spr_number(&name).ok_or_else(|| Fail::usage(format!("NAME {name}: not an SPR name or a number below 1024")))?;
    Ok((name, n))
}

pub fn spr(ctx: &mut Ctx) -> Result<(), Fail> {
    let (name, n) = spr_arg(ctx)?;
    halted(ctx, |ctx, o| {
        let v = o.read_spr(n)?;
        ctx.say(format!("{name} (SPR {n}) {v:#010x}"));
        ctx.put("spr", n);
        ctx.put("value", hex(v));
        Ok(())
    })
}

pub fn set_spr(ctx: &mut Ctx) -> Result<(), Fail> {
    let (name, n) = spr_arg(ctx)?;
    let v = ctx.num("VALUE").unwrap();
    halted(ctx, |ctx, o| {
        o.write_spr(n, v)?;
        let back = o.read_spr(n)?;
        ctx.say(format!("{name} (SPR {n}) written {v:#010x}, reads {back:#010x}"));
        ctx.put("spr", n);
        ctx.put("written", hex(v));
        ctx.put("value", hex(back));
        Ok(())
    })
}

/// The debug resource registers `e200 dreg` reads and writes, through the OnCE (e200z759n3 CRM Rev. 2 Table
/// 12-24): IAC5-8 and DBCR1/4/5/6 have no other way in (`break` uses IAC1-4 exact, `watchpoint` DAC1-2 and DBCR2's
/// DVC and range fields). DBCR0 keeps EDM whatever is written; DBERC0 and EDBCR0 are read-only here (what the
/// debugger hands to software isn't this command's to change); a DBSR write clears the bits written
const DREGS: [(&str, u16); 21] = {
    use e200::rs::*;
    [
        ("iac1", IAC1),
        ("iac2", IAC2),
        ("iac3", IAC3),
        ("iac4", IAC4),
        ("iac5", IAC5),
        ("iac6", IAC6),
        ("iac7", IAC7),
        ("iac8", IAC8),
        ("dac1", DAC1),
        ("dac2", DAC2),
        ("dbcr0", DBCR0),
        ("dbcr1", DBCR1),
        ("dbcr2", DBCR2),
        ("dbcr3", DBCR3),
        ("dbcr4", DBCR4),
        ("dbcr5", DBCR5),
        ("dbcr6", DBCR6),
        ("dbsr", DBSR),
        ("dbcnt", DBCNT),
        ("dberc0", DBERC0),
        ("edbcr0", EDBCR0),
    ]
};

pub fn dreg(ctx: &mut Ctx) -> Result<(), Fail> {
    use e200::rs;
    let name = ctx.get("NAME").unwrap_or_default().to_ascii_lowercase();
    let Some(&(_, r)) = DREGS.iter().find(|(n, _)| *n == name) else {
        let all: Vec<&str> = DREGS.iter().map(|(n, _)| *n).collect();
        return Err(Fail::usage(format!("NAME {name}: not a debug register here ({})", all.join(", "))));
    };
    let v = ctx.num("VALUE");
    if v.is_some() && (r == rs::DBERC0 || r == rs::EDBCR0) {
        return Err(Fail::usage(format!("{name} is read-only here: it decides what the debugger keeps")));
    }
    halted(ctx, |ctx, o| {
        if let Some(v) = v {
            if r == rs::DBCR0 {
                o.set_dbcr0(v & !e200::dbcr0::EDM)?;
            } else {
                o.write32(r, v)?;
            }
            let back = o.read32(r)?;
            ctx.say(format!("{name} (OnCE {r:#04x}) written {v:#010x}, reads {back:#010x}"));
            ctx.put("written", hex(v));
            ctx.put("value", hex(back));
        } else {
            let back = o.read32(r)?;
            ctx.say(format!("{name} (OnCE {r:#04x}) {back:#010x}"));
            ctx.put("value", hex(back));
        }
        ctx.put("reg", name.as_str());
        Ok(())
    })
}

pub fn set_pc(ctx: &mut Ctx) -> Result<(), Fail> {
    let pc = ctx.num("ADDR").unwrap();
    attached(ctx, |ctx, o, _| {
        ensure_halted(o)?;
        o.set_pc(pc)?;
        ctx.say(format!("pc {pc:#010x} (a no-op at pc - 4 runs first, then fetch resumes at pc)"));
        ctx.put("pc", hex(pc));
        Ok(())
    })
}

pub fn regs(ctx: &mut Ctx) -> Result<(), Fail> {
    halted(ctx, |ctx, o| {
        let r = e200::read_core_regs(o)?;
        print_cpuscr(ctx, &r.cpuscr);
        for row in 0..8 {
            let line: Vec<String> = (0..4).map(|c| format!("r{:<2} {:#010x}", row * 4 + c, r.gpr[row * 4 + c])).collect();
            ctx.say(line.join("  "));
        }
        ctx.say(format!("cr {:#010x}  lr {:#010x}  ctr {:#010x}  xer {:#010x}", r.cr, r.lr, r.ctr, r.xer));
        ctx.say(format!("srr0 {:#010x}  srr1 {:#010x}  esr {:#010x}  pvr {:#010x}  svr {:#010x}", r.srr0, r.srr1, r.esr, r.pvr, r.svr));
        ctx.put("regs", &r);
        Ok(())
    })
}

pub fn exec(ctx: &mut Ctx) -> Result<(), Fail> {
    let w = ctx.num("WORD").unwrap();
    let wbbr = ctx.num_or("--wbbr", 0);
    let (ffra, booke) = (ctx.flag("--ffra"), ctx.flag("--booke"));
    halted(ctx, |ctx, o| {
        let r = o.exec_word(w, wbbr, ffra, booke);
        let osr = o.last_osr;
        match r {
            Ok(c) => {
                ctx.say(format!("{w:#010x} ({}) ran: WBBRlow {:#010x}, pc {:#010x}, ctl {:#010x} (OSR {osr})", if booke { "Book E" } else { "VLE" }, c.wbbr_lo, c.pc, c.ctl));
                ctx.put("ran", true);
                ctx.put("wbbr_lo", hex(c.wbbr_lo));
            }
            Err(e) => {
                ctx.say(format!("{w:#010x} ({}) didn't run: {e}", if booke { "Book E" } else { "VLE" }));
                ctx.put("ran", false);
                ctx.put("error", e.to_string());
            }
        }
        ctx.put("osr", osr.to_string());
        ctx.put("booke", booke);
        Ok(())
    })
}

pub fn once_reg(ctx: &mut Ctx) -> Result<(), Fail> {
    let rs = ctx.num("RS").unwrap();
    if rs > 0x7F {
        return Err(Fail::usage(format!("RS {rs:#x}: a register select is 7 bits")));
    }
    let n = ctx.num_or("--bits", 32) as usize;
    if n == 0 || n > 128 {
        return Err(Fail::usage("--bits: 1 to 128"));
    }
    let v = match ctx.get("VALUE") {
        Some(x) => Some(crate::cli::num(x).map_err(|e| Fail::usage(format!("VALUE: {e}")))?),
        None => None,
    };
    let f = move |ctx: &mut Ctx, o: &mut O| -> Result<(), Fail> {
        if let Some(v) = v {
            o.write_reg(rs as u16, e200::bits(v as u128, n))?;
            ctx.put("wrote", format!("{v:#x}"));
        }
        let r = e200::value(&o.read_reg(rs as u16, n)?);
        ctx.say(format!("RS {rs:#04x}: {r:#0w$x}{} (OSR {})", v.map(|v| if v as u128 != r { format!(" (wrote {v:#x})") } else { String::new() }).unwrap_or_default(), o.last_osr, w = 2 + n.div_ceil(4)));
        ctx.put("rs", format!("{rs:#04x}"));
        ctx.put("value", format!("{r:#x}"));
        ctx.put("osr", o.last_osr.to_string());
        Ok(())
    };
    if ctx.flag("--halted") {
        halted(ctx, f)
    } else {
        attached(ctx, |ctx, o, _| f(ctx, o))
    }
}

fn nexus_size(ctx: &Ctx) -> crate::e200_nexus::Size {
    if ctx.flag("--double") {
        crate::e200_nexus::Size::Double
    } else {
        crate::e200_nexus::Size::Word
    }
}

pub fn nexus_reg(ctx: &mut Ctx) -> Result<(), Fail> {
    let idx = ctx.num("INDEX").unwrap();
    if idx > 0x7F {
        return Err(Fail::usage(format!("INDEX {idx:#x}: a Nexus register index is 7 bits")));
    }
    let v = match ctx.get("VALUE") {
        Some(x) => Some(crate::cli::num(x).map_err(|e| Fail::usage(format!("VALUE: {e}")))?),
        None => None,
    };
    attached(ctx, |ctx, o, _| {
        if let Some(v) = v {
            o.nexus_write(idx as u8, v)?;
            ctx.put("wrote", hex(v));
        }
        let r = o.nexus_read(idx as u8)?;
        ctx.say(format!("Nexus register {idx:#04x}: {r:#010x}{} (OSR {})", v.map(|v| if v != r { format!(" (wrote {v:#010x})") } else { String::new() }).unwrap_or_default(), o.last_osr));
        ctx.put("index", format!("{idx:#04x}"));
        ctx.put("value", hex(r));
        ctx.put("osr", o.last_osr.to_string());
        Ok(())
    })
}

/// An MPC5777C read that reaches eTPU SDM (either module's 6 KB, or its sign-extended mirror 16 KB up): a word whose
/// ECC is bad, as never-written SDM is after power-on (P297: 1425 of ETPU_AB's 1536 words on the DEVB), bus-errors
/// the read and raises FCCU NCF 20 PER_UCE, which a clear won't take while MESR still has DNCERR (EC50b, G9526)
fn warn_sdm(ctx: &mut Ctx, o: &O, a: u32, n: usize) {
    let end = a as u64 + n.max(1) as u64;
    let hit = [crate::e200_etpu::SDM_AB, crate::e200_etpu::SDM_C]
        .iter()
        .flat_map(|&s| [s, s + 0x4000])
        .any(|s| (a as u64) < s as u64 + 0x1800 && end > s as u64);
    if hit && o.has_edbsr() {
        ctx.warn("eTPU SDM: a word never written since power-on can have bad ECC; reading one bus-errors and sets MESR DNCERR and FCCU NCF 20 PER_UCE, which stays set until MESR is cleared (w1c 0x8000) and then the NCF (`e200 safety --clear-ncf 20`), or a power cycle (EC50b, G9526)");
    }
}

pub fn nexus_read(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    let n = ctx.num("BYTES").unwrap() as usize;
    let size = nexus_size(ctx);
    if a & 3 != 0 || !n.is_multiple_of(4) {
        return Err(Fail::usage("ADDR and BYTES: whole words"));
    }
    attached(ctx, |ctx, o, _| {
        warn_sdm(ctx, o, a, n);
        let running = !o.status()?.debug();
        let t = Instant::now();
        let w = o.nexus_read_words(a, n / 4, size)?;
        let secs = t.elapsed().as_secs_f64();
        let b: Vec<u8> = w.iter().flat_map(|x| x.to_be_bytes()).collect();
        ctx.put("addr", hex(a));
        ctx.put("bytes", n);
        ctx.put("core_running", running);
        ctx.put("redone", o.redone);
        let how = if running { "the core running" } else { "the core halted" };
        match ctx.get("--out").map(str::to_string) {
            Some(f) => {
                ctx.write_file(&f, &b)?;
                ctx.say(format!("{n} bytes from {a:#010x} to {f} in {secs:.2} s ({:.0} B/s), {how}", n as f64 / secs));
                ctx.put("out", f);
            }
            None => {
                for (i, x) in w.iter().enumerate() {
                    ctx.say(format!("{:#010x}: {x:#010x}", a + 4 * i as u32));
                }
                ctx.say(format!("({how})"));
                ctx.put("words", w.iter().map(|x| hex(*x)).collect::<Vec<_>>());
            }
        }
        Ok(())
    })
}

/// `e200 nexus sub` (G9167): one 8/16-bit Nexus access, RWD raw, with the word around it read before and after as
/// 32-bit accesses, so a run can see where the byte went
pub fn nexus_sub(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_nexus::Size;
    let a = ctx.num("ADDR").unwrap();
    let bits: u32 = ctx.get("--size").unwrap_or("8").parse().unwrap_or(8);
    let n = bits / 8;
    let raw_w = ctx.num("--write");
    let val = ctx.num("--value");
    if raw_w.is_some() && val.is_some() {
        return Err(Fail::usage("--write (RWD as given) or --value (laid out as SW37 found), not both"));
    }
    if let Some(v) = val {
        if v >> bits != 0 {
            return Err(Fail::usage(format!("--value {v:#x}: more than {bits} bits")));
        }
    }
    let write = raw_w.or(val.map(|v| dory_probe::e200_nexus::sub_rwd(v, n)));
    attached(ctx, |ctx, o, _| {
        let w = a & !3;
        let before = o.nexus_read_words(w, 1, Size::Word)?[0];
        if let Some(v) = write {
            o.nexus_sub_raw(a, n, Some(v))?;
        }
        let raw = o.nexus_sub_raw(a, n, None)?;
        let after = o.nexus_read_words(w, 1, Size::Word)?[0];
        let lane = (after >> (8 * (4 - n - (a & 3)))) & if n == 1 { 0xFF } else { 0xFFFF };
        let value = dory_probe::e200_nexus::sub_value(raw, n);
        ctx.say(format!(
            "{a:#010x} {bits}-bit: {}RWD read {raw:#010x} (value {value:#x}); the word at {w:#010x} {before:#010x}{}, so the {bits} bits there are {lane:#x}",
            write.map(|v| format!("RWD written {v:#010x}, ")).unwrap_or_default(),
            if after != before { format!(" --> {after:#010x}") } else { " (unchanged)".into() }
        ));
        ctx.put("addr", hex(a));
        ctx.put("bits", bits);
        ctx.put("rwd_read", hex(raw));
        ctx.put("value", hex(value));
        if let Some(v) = write {
            ctx.put("rwd_written", hex(v));
        }
        ctx.put("word_before", hex(before));
        ctx.put("word_after", hex(after));
        ctx.put("lane_value", hex(lane));
        Ok(())
    })
}

pub fn nexus_write(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    let vals = ctx.nums("VALUE");
    let size = nexus_size(ctx);
    attached(ctx, |ctx, o, _| {
        o.nexus_write_words(a, &vals, size)?;
        ctx.put("addr", hex(a));
        if ctx.flag("--no-readback") {
            ctx.say(format!("{} words written at {a:#010x} (not read back)", vals.len()));
            ctx.put("written", vals.len());
            return Ok(());
        }
        let back = o.nexus_read_words(a, vals.len(), size)?;
        for (i, x) in back.iter().enumerate() {
            ctx.say(format!("{:#010x}: {x:#010x}{}", a + 4 * i as u32, if *x != vals[i] { format!(" (wrote {:#010x})", vals[i]) } else { String::new() }));
            if *x != vals[i] {
                ctx.warnings.push(format!("{:#010x} reads {x:#010x} after writing {:#010x}", a + 4 * i as u32, vals[i]));
            }
        }
        ctx.put("addr", hex(a));
        ctx.put("words", back.iter().map(|x| hex(*x)).collect::<Vec<_>>());
        Ok(())
    })
}

/// `peek --view`: which path a read takes on an e200z7 (the default: Nexus if the core runs, else `bypass`)
fn peek_view(ctx: &mut Ctx, a: u32, n: usize, view: &str) -> Result<(), Fail> {
    let (mut o, _) = connect(ctx)?;
    if !o.has_edbsr() {
        let _ = finish(ctx, o);
        return Err(Fail::usage("--view: an e200z7's paths (Nexus, the OCR's debug MMU bypass); this core has one way"));
    }
    let say = |ctx: &mut Ctx, w: &[u32], how: &str| {
        for (i, x) in w.iter().enumerate() {
            ctx.say(format!("{:#010x}: {x:#010x}", (a & !3) + 4 * i as u32));
        }
        ctx.say(how);
        ctx.put("addr", hex(a & !3));
        ctx.put("words", w.iter().map(|x| hex(*x)).collect::<Vec<_>>());
        ctx.put("view", view);
    };
    if view == "nexus" {
        let r = o.nexus_read_words(a & !3, n, crate::e200_nexus::Size::Word).map_err(Fail::from);
        if let Ok(w) = &r {
            say(ctx, w, "(Nexus RWA: the system bus, past the core's cache; the core not stopped)");
        }
        let d = finish(ctx, o);
        r?;
        return d;
    }
    // G9566: a stuffed load from a reserved word can machine-check the core; these views read one block, so refuse
    if !ctx.flag("--raw") {
        let holes = holes_for(&o, a & !3, n, false);
        let skipped: Vec<String> = holes.iter().enumerate().filter_map(|(i, h)| h.map(|b| format!("{:#010x} ({b})", (a & !3) + 4 * i as u32))).collect();
        if !skipped.is_empty() {
            let _ = finish(ctx, o);
            let what = if holes.iter().flatten().all(|b| is_rxfir(b)) {
                "FlexCAN RAM-backed words (a host read machine-checks while the ECC RAM word is unwritten since power-on, P514, G9831, G9845)"
            } else {
                "reserved words (no register in the SVD; a halted core's load from one can machine-check it, P461, G9566)"
            };
            return Err(Fail::new("refused_by_policy", format!("peek --view {view}: the range holds {what}: {}; read around them, or --raw", skipped.join(" "))));
        }
    }
    let was = ensure_halted(&mut o)?;
    let session = o.ocr_session();
    let (ocr, how) = match view {
        "bypass" => (session, "(stuffed load, OCR D_DMDIS + D_DI + D_DG: 1:1, cache inhibited, guarded; dory's usual way)"),
        "cached" => (session & !(e200::ocr::D_DI | e200::ocr::D_DG), "(stuffed load, OCR D_DMDIS with D_DI and D_DG clear: 1:1 and cacheable, so it sees the core's D-cache)"),
        _ => (session & !(e200::ocr::DMDIS | e200::ocr::D_DI | e200::ocr::D_DG), "(stuffed load through the program's own TLB entries: the address is an EA, the attributes the program's)"),
    };
    let r = (|| -> Result<Vec<u32>, Fail> {
        o.write32(e200::rs::OCR, ocr)?;
        let w = o.read_words(a & !3, n);
        o.write32(e200::rs::OCR, session)?;
        Ok(w?)
    })();
    if let Ok(w) = &r {
        say(ctx, w, how);
        ctx.put("ocr", hex(ocr));
    }
    let d = done_with(ctx, o, was);
    r?;
    d
}

/// G9566, G9831: on the MPC5777C, which of `n` words from `a` aren't read unless `raw`: the reserved offsets (no
/// register in the SVD, FlexCAN's RXFIR RAM window among them, G9830), named by their block, and FlexCAN's RXFIR
/// words, as "FLEXCAN_x RXFIR" ([`is_rxfir`])
fn holes_for(o: &O, a: u32, n: usize, raw: bool) -> Vec<Option<&'static str>> {
    if raw || !o.has_edbsr() {
        return vec![None; n];
    }
    let mut h = e200::reserved_words_5777c(a, n);
    for (k, x) in h.iter_mut().enumerate() {
        if let Some((_, b, w, _)) = e200::flexcan_no_read_5777c(a.wrapping_add(4 * k as u32), 4).filter(|x| e200::flexcan_ram_part(x.2)) {
            *x = Some(match (b, w == "RXFIR") {
                ("FLEXCAN_A", true) => "FLEXCAN_A RXFIR",
                ("FLEXCAN_B", true) => "FLEXCAN_B RXFIR",
                ("FLEXCAN_C", true) => "FLEXCAN_C RXFIR",
                (_, true) => "FLEXCAN_D RXFIR",
                ("FLEXCAN_A", false) => "FLEXCAN_A RAM",
                ("FLEXCAN_B", false) => "FLEXCAN_B RAM",
                ("FLEXCAN_C", false) => "FLEXCAN_C RAM",
                _ => "FLEXCAN_D RAM",
            });
        }
    }
    h
}

/// A [`holes_for`] word (its label, or a line naming it) that's one of FlexCAN's RAM-backed words, RXFIR among them
/// (G9831, G9845), not a reserved offset
fn is_rxfir(label: &str) -> bool {
    label.contains(" RXFIR") || label.contains(" RAM")
}

/// G9566: `n` words from `a`, each run of documented words read as one block, the reserved ones left out (None),
/// with a note naming them. `nexus`: over the Nexus, else the halted core
fn words_around(ctx: &mut Ctx, o: &mut O, a: u32, n: usize, nexus: bool, raw: bool) -> Result<Vec<Option<u32>>, Fail> {
    let holes = holes_for(o, a, n, raw);
    let mut out = vec![None; n];
    let mut k = 0;
    while k < n {
        if holes[k].is_some() {
            k += 1;
            continue;
        }
        let e = (k..n).find(|i| holes[*i].is_some()).unwrap_or(n);
        let at = a + 4 * k as u32;
        let w = if nexus { o.nexus_read_words(at, e - k, crate::e200_nexus::Size::Word)? } else { o.read_words(at, e - k)? };
        for (i, x) in w.into_iter().enumerate() {
            out[k + i] = Some(x);
        }
        k = e;
    }
    let skipped: Vec<String> = holes.iter().enumerate().filter_map(|(i, h)| h.filter(|b| !is_rxfir(b)).map(|b| format!("{:#010x} ({b})", a + 4 * i as u32))).collect();
    if !skipped.is_empty() {
        ctx.note(format!(
            "read around {} reserved word{} (no register there in the SVD; a halted core's load from one can machine-check it, P461): {}; --raw reads them anyway",
            skipped.len(),
            if skipped.len() == 1 { "" } else { "s" },
            skipped.join(" ")
        ));
        ctx.put("reserved", skipped.iter().map(|s| s.split(' ').next().unwrap_or_default().to_string()).collect::<Vec<_>>());
    }
    // G9831
    let rx: Vec<String> = holes.iter().enumerate().filter_map(|(i, h)| h.filter(|b| is_rxfir(b)).map(|b| format!("{:#010x} ({b})", a + 4 * i as u32))).collect();
    if !rx.is_empty() {
        ctx.note(format!(
            "read around {}: FlexCAN RAM-backed words (RXFIR, the masks, MBs, RXIMRs), whose host read machine-checks while the ECC RAM word is unwritten since power-on (P514, G9831, G9845); --raw reads them anyway",
            rx.join(" ")
        ));
        ctx.put("flexcan_ram", rx.iter().map(|s| s.split(' ').next().unwrap_or_default().to_string()).collect::<Vec<_>>());
    }
    Ok(out)
}

pub fn peek(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    let n = ctx.num_or("WORDS", 1) as usize;
    if let Some(v) = ctx.get("--view").map(str::to_string) {
        return peek_view(ctx, a, n, &v);
    }
    let raw = ctx.flag("--raw");
    for_read(ctx, true, |ctx, o, nexus| {
        warn_sdm(ctx, o, a & !3, 4 * n);
        let w = words_around(ctx, o, a & !3, n, nexus, raw)?;
        for (i, x) in w.iter().enumerate() {
            ctx.say(match x {
                Some(x) => format!("{:#010x}: {x:#010x}", (a & !3) + 4 * i as u32),
                None if e200::flexcan_no_read_5777c((a & !3) + 4 * i as u32, 4).is_some_and(|x| x.2 == "RXFIR") => format!("{:#010x}: (FlexCAN RXFIR, not read: G9831)", (a & !3) + 4 * i as u32),
                None if e200::flexcan_no_read_5777c((a & !3) + 4 * i as u32, 4).is_some_and(|x| e200::flexcan_ram_part(x.2)) => format!("{:#010x}: (FlexCAN RAM, not read: G9845)", (a & !3) + 4 * i as u32),
                None => format!("{:#010x}: (reserved, not read)", (a & !3) + 4 * i as u32),
            });
        }
        ctx.put("addr", hex(a & !3));
        ctx.put("words", w.iter().map(|x| x.map(hex)).collect::<Vec<_>>());
        Ok(())
    })
}

/// G9568: on the MPC5777C, refuse a write range that holds a reserved word (no register in the SVD) unless --raw: the
/// write is the core's store, and its read-back the core's load, which can machine-check it there (P461)
fn refuse_holes(ctx: &Ctx, o: &O, what: &str, a: u32, n: usize) -> Result<(), Fail> {
    let skipped: Vec<String> = holes_for(o, a, n, ctx.flag("--raw")).iter().enumerate().filter_map(|(i, h)| h.map(|b| format!("{:#010x} ({b})", a + 4 * i as u32))).collect();
    if skipped.is_empty() {
        return Ok(());
    }
    let more = if skipped.len() > 4 { format!(" and {} more", skipped.len() - 4) } else { String::new() };
    let why = if skipped.iter().all(|s| is_rxfir(s)) {
        "FlexCAN RAM-backed, and the write's read-back would read it (a host read machine-checks while the ECC RAM word is unwritten, P514, G9831, G9845)"
    } else {
        "reserved (no register there in the SVD; a core access to one can machine-check it, P461, G9568)"
    };
    Err(Fail::new("refused_by_policy", format!("{what}: {} is {why}{more}; --raw writes it anyway", skipped[..skipped.len().min(4)].join(" "))))
}

/// G9837 (H's P518): an NCF clears only when NCFK's key and the NCF_S write come back to back. Two pokes leave it set
/// (NCF 14 stayed set with the FCCU in FAULT, 3 of 3; G8362 saw the same), so a poke there gets a note. None when the
/// words written miss FCCU NCFK and NCF_S0/S1
fn fccu_ncf_note(a: u32, words: usize) -> Option<String> {
    let f = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.as_ref().map(|s| s.fccu))?;
    let hit = (0..words as u32).map(|i| (a & !3) + 4 * i).find(|w| *w == f + 0x80 || *w == f + 0x84 || *w == f + 0x90)?;
    let what = if hit == f + 0x90 { "FCCU_NCFK" } else { "FCCU_NCF_S" };
    Some(format!("{what} ({hit:#010x}): a poke doesn't clear an NCF. The key and the NCF_S write have to come back to back, and two pokes leave the NCF set (G9837, P518); `e200 safety --clear-ncf N` does it"))
}

pub fn poke(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    let vals = ctx.nums("VALUE");
    halted(ctx, |ctx, o| {
        refuse_holes(ctx, o, "poke", a & !3, vals.len())?;
        if o.has_edbsr() {
            if let Some(n) = fccu_ncf_note(a, vals.len()) {
                ctx.warn(n);
            }
        }
        o.write_words(a, &vals)?;
        zero_padded(ctx, o);
        let back = o.read_words(a, vals.len())?;
        for (i, x) in back.iter().enumerate() {
            ctx.say(format!("{:#010x}: {x:#010x}{}", a + 4 * i as u32, if *x != vals[i] { format!(" (wrote {:#010x})", vals[i]) } else { String::new() }));
            if *x != vals[i] {
                ctx.warnings.push(format!("{:#010x} reads {x:#010x} after writing {:#010x}", a + 4 * i as u32, vals[i]));
            }
        }
        ctx.put("addr", hex(a));
        ctx.put("read_back", back.iter().map(|x| hex(*x)).collect::<Vec<_>>());
        Ok(())
    })
}

pub fn read(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    let n = ctx.num("BYTES").unwrap() as usize;
    let raw = ctx.flag("--raw");
    let aligned = a & 3 == 0 && n.is_multiple_of(4);
    for_read(ctx, aligned, |ctx, o, nexus| {
        warn_sdm(ctx, o, a, n);
        let t = Instant::now();
        // G9566: whole reserved words in the range aren't read (zeros in the output, named in a note), unless --raw
        let (w0, nw) = (a & !3, (((a + n as u32 + 3) & !3) - (a & !3)) as usize / 4);
        let holes = holes_for(o, w0, nw, raw);
        let b: Vec<u8> = if holes.iter().all(Option::is_none) {
            if nexus {
                let size = if a & 7 == 0 && n.is_multiple_of(8) { crate::e200_nexus::Size::Double } else { crate::e200_nexus::Size::Word };
                o.nexus_read_words(a, n / 4, size)?.iter().flat_map(|x| x.to_be_bytes()).collect()
            } else {
                o.read_bytes(a, n)?
            }
        } else {
            let w = words_around(ctx, o, w0, nw, nexus, raw)?;
            let all: Vec<u8> = w.iter().flat_map(|x| x.unwrap_or(0).to_be_bytes()).collect();
            all[(a - w0) as usize..(a - w0) as usize + n].to_vec()
        };
        let secs = t.elapsed().as_secs_f64();
        ctx.put("addr", hex(a));
        ctx.put("bytes", n);
        match ctx.get("--out").map(str::to_string) {
            Some(f) => {
                ctx.write_file(&f, &b)?;
                ctx.say(format!("{n} bytes from {a:#010x} to {f} in {secs:.2} s ({:.0} B/s)", n as f64 / secs));
                ctx.put("out", f);
            }
            None => {
                for (i, c) in b.chunks(16).enumerate() {
                    let hex: Vec<String> = c.iter().map(|x| format!("{x:02x}")).collect();
                    ctx.say(format!("{:#010x}: {}", a + 16 * i as u32, hex.join(" ")));
                }
                ctx.put("hex", b.iter().map(|x| format!("{x:02x}")).collect::<String>());
            }
        }
        Ok(())
    })
}

pub fn reset(ctx: &mut Ctx) -> Result<(), Fail> {
    attached_with(ctx, false, |ctx, o, _| {
        if ctx.flag("--entry") && !ctx.flag("--halt") {
            return Err(Fail::usage("--entry goes with --halt"));
        }
        // a --sw-dacs run's DBERC0 (G8876, G9160): read on both sides of the pulse in this one attach, so no
        // Test-Logic-Reset comes between (the JTAGC resets only on power-on, JCOMP or TMS high, RM Rev. 8 §55.2.3.1)
        let before = if o.has_edbsr() { o.read32(e200::rs::DBERC0).ok().filter(|&v| v != 0) } else { None };
        if ctx.flag("--catch") {
            return catch_reset(ctx, o);
        }
        if ctx.get("--seconds").is_some() || ctx.get("--write").is_some() {
            return Err(Fail::usage("--seconds and --write go with --catch"));
        }
        if ctx.flag("--halt") {
            let e = o.reset_halt(Duration::from_millis(20))?;
            dberc0_across(ctx, o, before);
            if ctx.flag("--entry") {
                if !o.has_edbsr() {
                    return Err(Fail::usage("--entry: an MPC5777C (its BAM's RCHW search); this core isn't an e200z7"));
                }
                // the BAM's search (RM Rev. 8 Table 51-6), read over Nexus: BOOTID 0x5A in the RCHW's low byte
                let mut found = None;
                for a in [0x0080_0000u32, 0x0002_0000, 0x0003_0000, 0x0000_0000, 0x0001_0000] {
                    let w = o.nexus_read_words(a, 2, dory_probe::e200_nexus::Size::Word)?;
                    if w[0] >> 16 & 0xFF == 0x5A {
                        found = Some((a, w[0] >> 16, w[1]));
                        break;
                    }
                }
                let Some((at, rchw, entry)) = found else {
                    return Err(Fail::new("target_fault", "no RCHW (BOOTID 0x5A) at any of the BAM's five places: it would go to serial boot"));
                };
                ctx.say(format!("RCHW {rchw:#06x} at {at:#010x}: the image starts at {entry:#010x}"));
                ctx.put("rchw", json!({"at": hex(at), "rchw": format!("{rchw:#06x}"), "entry": hex(entry)}));
                let h = o.run_until(e.pc, entry, Duration::from_secs(2))?;
                ctx.say("stopped on the image's first instruction, the BAM run (its MMU map and SWT settings in place)");
                print_cpuscr(ctx, &h);
                ctx.put("cpuscr", cpuscr_json(&h));
                return Ok(());
            }
            ctx.say("reset into debug mode");
            print_cpuscr(ctx, &e);
            ctx.put("cpuscr", cpuscr_json(&e));
            // the z7 now stops at the reset vector, before the BAM has mapped anything (G7376): its map, so a load
            // through the core finds the flash, SRAM and the bridges as it did when the BAM had run
            if o.has_edbsr() && !ctx.flag("--keep-mmu") {
                o.bam_mmu()?;
                ctx.say("MMU: the BAM's map in TLB1 entries 0-4 (flash, EBI and SRAM VLE; SRAM and the bridges cache inhibited)");
                ctx.put("bam_mmu", true);
            }
        } else {
            o.reset_run(Duration::from_millis(20))?;
            crate::clock::sleep(Duration::from_millis(20));
            let s = o.status()?;
            ctx.say(format!("reset, running (OSR {s})"));
            ctx.put("osr", format!("{:#05x}", s.0));
            dberc0_across(ctx, o, before);
        }
        Ok(())
    })
}

/// `reset --catch` (G9209): nothing pulsed; wait for the part's own reset and halt at its vector. SIU_RSR before and
/// after says which reset it was (it holds the last reset only, so one of the same kind as before reads the same)
fn catch_reset<J: dory_probe::e200::Jtag>(ctx: &mut Ctx, o: &mut Once<J>) -> Result<(), Fail> {
    if ctx.flag("--halt") || ctx.flag("--entry") {
        return Err(Fail::usage("--catch halts at the vector itself: no --halt or --entry"));
    }
    if !o.has_edbsr() {
        return Err(Fail::usage("--catch: an MPC5777C (e200z7); this core isn't one"));
    }
    let rsr_at = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.as_ref().map(|s| s.siu_rsr)).ok_or_else(|| Fail::new("unsupported", "no [safety] siu_rsr in the mpc5777c part file"))?;
    let rsr = |o: &mut Once<J>| o.nexus_read_words(rsr_at, 1, dory_probe::e200_nexus::Size::Word).ok().map(|w| w[0]);
    let within = Duration::from_secs_f64(ctx.float_or("--seconds", 30.0));
    let mut writes = vec![];
    for t in ctx.get("--write").unwrap_or_default().split(',').map(str::trim).filter(|t| !t.is_empty()) {
        let (a, v) = t.split_once('=').ok_or_else(|| Fail::usage(format!("--write {t}: ADDR=VALUE[,ADDR=VALUE..]")))?;
        let (a, v) = (crate::cli::num(a.trim()).map_err(|e| Fail::usage(format!("--write {t}: {e}")))?, crate::cli::num(v.trim()).map_err(|e| Fail::usage(format!("--write {t}: {e}")))?);
        if a % 4 != 0 {
            return Err(Fail::usage(format!("--write {a:#x}: a word address")));
        }
        writes.push((a, v));
    }
    let was = rsr(o);
    ctx.say(format!("waiting up to {:.1} s for the part's own reset (nothing pulsed); SIU_RSR {}", within.as_secs_f64(), rsr_words(was)));
    ctx.put("rsr_before", was.map(hex));
    if !writes.is_empty() {
        ctx.say(format!("writing {} from the probe's script, then waiting", writes.iter().map(|(a, v)| format!("{v:#010x} to {a:#010x}")).collect::<Vec<_>>().join(", ")));
        ctx.put("writes", writes.iter().map(|(a, v)| json!({"addr": hex(*a), "value": hex(*v)})).collect::<Vec<_>>());
    }
    let r = o.catch_reset(within, &writes);
    let now = rsr(o);
    ctx.put("rsr_after", now.map(hex));
    let e = match r {
        Ok(e) => e,
        Err(e) => {
            let st = o.status().map(|s| s.to_string()).unwrap_or_else(|e| format!("not read ({e})"));
            let what = match (was, now) {
                (Some(a), Some(b)) if a != b => "SIU_RSR changed, so a reset came, but the halt didn't land",
                (Some(_), Some(_)) => "SIU_RSR the same, so most likely no reset came (one of the same kind as the last would read the same)",
                _ => "SIU_RSR not read on both sides, so whether a reset came isn't known",
            };
            ctx.say(format!("no halt: OSR {st}, SIU_RSR {}: {what}", rsr_words(now)));
            return Err(Fail::new("timeout", e.to_string().trim_start_matches("transport: ").to_string()));
        }
    };
    ctx.say(format!("caught a reset at the vector (nothing pulsed); SIU_RSR {}", rsr_words(now)));
    print_cpuscr(ctx, &e);
    ctx.put("cpuscr", cpuscr_json(&e));
    ctx.put("caught", true);
    if !ctx.flag("--keep-mmu") {
        o.bam_mmu()?;
        ctx.say("MMU: the BAM's map in TLB1 entries 0-4 (flash, EBI and SRAM VLE; SRAM and the bridges cache inhibited)");
        ctx.put("bam_mmu", true);
    }
    Ok(())
}

/// SIU_RSR with its reset sources named
fn rsr_words(v: Option<u32>) -> String {
    match v {
        None => "not read".to_string(),
        Some(v) => {
            let n = crate::e200_safety::rsr_sources(v);
            format!("{v:#010x}{}", if n.is_empty() { String::new() } else { format!(" ({})", n.join(", ")) })
        }
    }
}

/// What a reset did to a DBERC0 that was set before it (G9160)
fn dberc0_across<J: dory_probe::e200::Jtag>(ctx: &mut Ctx, o: &mut Once<J>, before: Option<u32>) {
    let Some(b) = before else { return };
    // after a plain pulse the OnCE doesn't answer in the same attach (OSR 0, DB36): a read there means nothing
    let after = match o.status() {
        Ok(st) if st.valid() => o.read32(e200::rs::DBERC0),
        Ok(st) => Err(Error::Fault(format!("the OnCE stopped answering with the reset, OSR {st}"))),
        Err(e) => Err(e),
    };
    let a = match &after {
        Ok(v) => format!("{v:#010x}"),
        Err(e) => format!("no read ({e})"),
    };
    ctx.say(format!("DBERC0 {b:#010x} before the reset, {a} after it (one attach: the TAP didn't pass Test-Logic-Reset)"));
    ctx.put("dberc0_across", json!({"before": hex(b), "after": after.ok().map(hex)}));
}

/// Say which words a z7 SRAM write filled with 0 to finish a doubleword (G8367), once
fn zero_padded<J: dory_probe::e200::Jtag>(ctx: &mut Ctx, o: &mut Once<J>) {
    if o.zero_padded.is_empty() {
        return;
    }
    let w: Vec<String> = o.zero_padded.drain(..).map(hex).collect();
    ctx.note(format!(
        "SRAM keeps ECC per doubleword and {} next to the write had never been written (it read as an ECC error), so {} written as 0 to finish the doubleword",
        w.join(", "),
        if w.len() == 1 { "it was" } else { "they were" }
    ));
    ctx.put("zero_padded", w);
}

pub fn load(ctx: &mut Ctx) -> Result<(), Fail> {
    let path = ctx.req("FILE").to_string();
    let at = ctx.num("--at").unwrap();
    let bytes = ctx.read_file(&path)?;
    let words = be_words(&bytes);
    halted(ctx, |ctx, o| {
        refuse_holes(ctx, o, "load", at & !3, words.len())?;
        let t = Instant::now();
        o.write_words(at, &words)?;
        let ws = t.elapsed().as_secs_f64();
        zero_padded(ctx, o);
        let t = Instant::now();
        let back = o.read_words(at, words.len())?;
        let rs = t.elapsed().as_secs_f64();
        if back != words {
            let k = back.iter().zip(&words).position(|(a, b)| a != b).unwrap_or(0);
            return Err(Fail::new("target_fault", format!("{:#010x} reads {:#010x}, wrote {:#010x}", at + 4 * k as u32, back[k], words[k])));
        }
        ctx.say(format!(
            "{} bytes at {at:#010x}: written in {ws:.2} s ({:.0} B/s), read back in {rs:.2} s ({:.0} B/s), same{}",
            bytes.len(),
            bytes.len() as f64 / ws,
            bytes.len() as f64 / rs,
            if o.redone > 0 { format!(" ({} word(s) the fast path couldn't vouch for, read again slowly)", o.redone) } else { String::new() }
        ));
        ctx.put("bytes", bytes.len());
        ctx.put("at", hex(at));
        ctx.put("same", true);
        Ok(())
    })
}

pub fn run_ram(ctx: &mut Ctx) -> Result<(), Fail> {
    let path = ctx.req("FILE").to_string();
    let at = ctx.num("--at").unwrap();
    let entry = ctx.num_or("--entry", at);
    if ctx.has("--seconds") && !ctx.has("--stop") {
        return Err(Fail::usage("--seconds goes with --stop"));
    }
    let bytes = ctx.read_file(&path)?;
    let words = be_words(&bytes);
    attached(ctx, |ctx, o, _| {
        ensure_halted(o)?;
        if ctx.flag("--swt-off") {
            let cr = e200::swt_off(o)?;
            ctx.say(format!("SWT off (SWT_CR {cr:#010x})"));
        }
        if o.has_edbsr() && !ctx.flag("--keep-mmu") {
            o.bam_mmu()?;
            ctx.say("MMU: the BAM's map in TLB1 entries 0-4 (flash, EBI and SRAM VLE; SRAM and the bridges cache inhibited)");
            ctx.put("bam_mmu", true);
        }
        let t = Instant::now();
        o.write_words(at, &words)?;
        zero_padded(ctx, o);
        let back = o.read_words(at, words.len())?;
        if back != words {
            return Err(Fail::new("target_fault", format!("{path} didn't read back at {at:#010x}")));
        }
        ctx.say(format!("{} bytes at {at:#010x}, read back ({:.2} s)", bytes.len(), t.elapsed().as_secs_f64()));
        ctx.put("bytes", bytes.len());
        ctx.put("at", hex(at));
        ctx.put("entry", hex(entry));
        dberc0(ctx, o, ctx.flag("--sw-dacs"))?;
        match ctx.num("--stop") {
            Some(stop) => {
                let secs = ctx.float_or("--seconds", 2.0);
                let h = o.run_until(entry, stop, Duration::from_secs_f64(secs))?;
                ctx.say(format!("ran from {entry:#010x}, halted at the stop"));
                print_cpuscr(ctx, &h);
                ctx.put("halted", cpuscr_json(&h));
            }
            None => {
                o.set_pc(entry)?;
                o.resume()?;
                ctx.say(format!("running from {entry:#010x}"));
                ctx.put("running", true);
            }
        }
        Ok(())
    })
}

pub fn stub(ctx: &mut Ctx) -> Result<(), Fail> {
    let img = crate::arm_cli::read_image(ctx, ctx.req("--image"))?;
    let calls = ctx.all("CALL").iter().map(|c| crate::arm_cli::stub_call(c).map(|x| (c.to_string(), x))).collect::<Result<Vec<_>, _>>()?;
    crate::arm_cli::known_calls(&img, &calls)?;
    attached(ctx, |ctx, o, _| {
        ensure_halted(o)?;
        if ctx.flag("--swt-off") {
            let cr = e200::swt_off(o)?;
            ctx.say(format!("SWT off (SWT_CR {cr:#010x})"));
        }
        if o.has_edbsr() && !ctx.flag("--keep-mmu") {
            o.bam_mmu()?;
            ctx.say("MMU: the BAM's map in TLB1 entries 0-4 (flash, EBI and SRAM VLE; SRAM and the bridges cache inhibited)");
            ctx.put("bam_mmu", true);
        }
        let t = Instant::now();
        e200::load_stub(o, &img)?;
        zero_padded(ctx, o);
        ctx.say(format!("{}: {} bytes at {:#010x} ({} ms)", img.part, img.bytes.len() / 2, img.load, t.elapsed().as_millis()));
        let mut out = vec![];
        for (c, (name, a)) in &calls {
            let t = Instant::now();
            match e200::call_stub(o, &img, name, a, Duration::from_secs(2)) {
                Ok(r) => {
                    ctx.say(format!("  {c} -> {r:#010x} ({r}) in {} ms", t.elapsed().as_millis()));
                    out.push(json!({"call": c, "r3": hex(r)}));
                }
                Err(e) => {
                    ctx.say(format!("  {c}: {e}"));
                    ctx.put("calls", &out);
                    return Err(Fail::from(e).hint(format!("in {c}")));
                }
            }
        }
        ctx.put("part", img.part.clone());
        ctx.put("calls", out);
        Ok(())
    })
}

pub fn trace(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_trace as tr;
    let path = ctx.req("FILE").to_string();
    let out = ctx.req("--out").to_string();
    let at = ctx.num("--at").unwrap();
    let regions = |name: &str| -> Result<Vec<(u32, u32)>, Fail> { ctx.all(name).iter().map(|s| crate::cli::pair(s, "ADDR:BYTES")).collect() };
    let opts = tr::Opts {
        image: ctx.read_file(&path)?,
        at,
        entry: ctx.num_or("--entry", at),
        steps: ctx.num("--steps").unwrap() as usize,
        fills: regions("--fill")?,
        windows: regions("--window")?,
        sprs: tr::Opts::sprs(ctx.get("--spr")).map_err(Fail::usage)?,
        through_exceptions: ctx.flag("--through-exceptions"),
    };
    attached(ctx, |ctx, o, _| {
        let r = tr::run(o, &opts)?;
        let khz = o.j.dap.hz / 1000;
        let doc = tr::document(&opts, &r, &path, ctx.bench.opened.as_deref().unwrap_or(""), khz);
        ctx.write_file(&out, serde_json::to_string_pretty(&doc).unwrap())?;
        ctx.say(format!(
            "{} steps recorded to {out}: {} ({:.1} ms a step{})",
            r.steps.len() - 1,
            r.stop,
            r.ms_per_step,
            if r.slow_reads > 0 { format!(", {} state reads the slow way", r.slow_reads) } else { String::new() }
        ));
        ctx.say("(the part was reset and left running)");
        ctx.put("steps", r.steps.len() - 1);
        ctx.put("stop", r.stop.to_string());
        ctx.put("out", &out);
        Ok(())
    })
}

pub fn doctor(ctx: &mut Ctx) -> Result<(), Fail> {
    let khz = ctx.num_or("--khz", 1000);
    ctx.tck_khz = Some(khz);
    let j = engine(ctx)?;
    let (mut checks, mut o) = dbg::doctor(j, khz);
    // the speed finder (dory tck-scan), two repeats a step: what --khz auto would pick
    if let Some(mut x) = o.take() {
        let sys = dory_probe::doctor::clk_sys(&mut *x.j.runner);
        let r = sys.and_then(|sys| dbg::tck_sweep(x, sys, &dory_probe::tck::STEPS_KHZ, 2, 4096, dbg::TCK_RAM));
        match r {
            Ok((s, mut back)) => {
                let _ = back.j.dap.swj_clock(khz * 1000);
                checks.push(dbg::Check { check: "tck", status: if s.chosen_khz.is_some() { "ok" } else { "fail" }, detail: format!("{} (--khz auto would use it; this run stays at {khz} kHz)", s.summary()) });
                o = Some(back);
            }
            Err(e) => checks.push(dbg::Check { check: "tck", status: "fail", detail: format!("the speed sweep: {e}") }),
        }
    }
    for (i, c) in checks.iter().enumerate() {
        ctx.say(format!("{}. {:<10} {:<4}  {}", i + 1, c.check, c.status, c.detail));
    }
    for c in checks.iter().filter(|c| c.status == "fail") {
        ctx.findings.push(format!("{}: {}", c.check, c.detail));
    }
    ctx.put("checks", &checks);
    if let Some(o) = o {
        finish(ctx, o)?;
    }
    if let Some(c) = checks.iter().find(|c| c.status == "fail") {
        return Err(Fail::new("no_target", format!("{} failed: {}", c.check, c.detail)));
    }
    Ok(())
}

// ---- dory flash on an e200 (flash_mpc56.rs, the part file's [flash]) ------------------------------------------

fn allow(ctx: &Ctx) -> dory_probe::flash_mpc56::Allow {
    dory_probe::flash_mpc56::Allow {
        shadow: ctx.flag("--shadow"),
        censorship: ctx.flag("--i-understand-censorship"),
        otp: ctx.flag("--i-understand-otp"),
        lockout: ctx.flag("--i-accept-debug-lockout"),
    }
}

/// Write and erase start from a reset into debug, SWT off, unless --no-reset
fn fresh(ctx: &mut Ctx, o: &mut O) -> Result<(), Fail> {
    if ctx.flag("--no-reset") {
        ensure_halted(o)?;
    } else {
        o.reset_halt(Duration::from_millis(20))?;
    }
    let cr = e200::swt_off(o)?;
    ctx.say(format!("core halted at reset, SWT off (SWT_CR {cr:#010x})"));
    Ok(())
}

/// Before a write that reaches the shadow sector: the censorship state now and after it, in RM Table 5-4's terms,
/// and whether the sector is erased (flash_with refuses what the flags don't cover)
fn show_shadow(ctx: &mut Ctx, o: &mut O, c90: &C90, at: u32, img: &[u8]) -> Result<(), Fail> {
    use dory_probe::flash_mpc56 as fm;
    if let Some(c) = fm::shadow_change(o, c90, at, img)? {
        ctx.say(format!("shadow sector, censorship words now:  {}", c.before.describe()));
        ctx.say(format!("               after this write:      {}{}", c.after.describe(), if c.before == c.after { " (unchanged)" } else { "  <- CHANGED" }));
        ctx.say(format!("               {}", if c.erases { "the sector is ERASED and programmed whole, its censorship words with it" } else { "new data only in erased double words: programmed in place, no erase" }));
        if !c.before.debug_open() {
            // read over JTAG just now, so whatever the RM says of these words isn't in force on this part
            ctx.say("               (the RM's reading of the words now; JTAG is open on this part all the same, as on the TRK-MPC5606B with them erased: G6773)");
        }
        if c.before != c.after {
            ctx.warnings.push(format!("the shadow sector's censorship words change: {} -> {}", c.before.describe(), c.after.describe()));
        }
        ctx.put("shadow_change", c);
    }
    Ok(())
}

/// `--reset-after`: a reset with the core running (the lock enables clear, G6779); with J17 at FAB the core starts
/// in the BAM, not the image
fn reset_after(ctx: &mut Ctx, o: &mut O) -> Result<(), Fail> {
    if !ctx.flag("--reset-after") {
        return Ok(());
    }
    o.reset_run(Duration::from_millis(20))?;
    crate::clock::sleep(Duration::from_millis(20));
    let s = o.status()?;
    ctx.say(format!("reset, running (OSR {s})"));
    ctx.put("reset_after", format!("{:#05x}", s.0));
    Ok(())
}

fn refused(e: impl std::fmt::Display) -> Fail {
    Fail::new("refused_by_policy", e.to_string())
}

/// `dory flash FILE ADDR` on an e200
pub fn flash_write(ctx: &mut Ctx, c90: &C90) -> Result<(), Fail> {
    use dory_probe::flash_mpc56 as fm;
    let path = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let img = ctx.read_file(&path)?;
    let allow = allow(ctx);
    fm::check_range_allow(c90, at, img.len() as u32, allow).map_err(refused)?;
    attached(ctx, |ctx, o, _| {
        fresh(ctx, o)?;
        show_shadow(ctx, o, c90, at, &img)?;
        let t = Instant::now();
        let r = fm::flash_with(o, c90, at, &img, fm::Opts { read_verify: ctx.flag("--read-verify"), allow })?;
        let secs = t.elapsed().as_secs_f64();
        ctx.say(format!("{}: {} bytes at {at:#010x} in {secs:.1} s", r.module, img.len()));
        ctx.say(format!("  sectors: same {:?}, erased {:?}, programmed {:?} ({} bytes not blank)", r.sectors_same, r.sectors_erased, r.sectors_programmed, r.bytes_programmed));
        ctx.say(format!(
            "  read {:.2} s (partial sectors {:?}), target CRCs {:.2} s, erase {:?} s, buffer loads {:.2} s, programming {:.2} s{}",
            r.read_s,
            r.sectors_read,
            r.crc_s,
            r.erase_s.iter().map(|(n, s)| format!("{n}:{s:.3}")).collect::<Vec<_>>(),
            r.load_s,
            r.program_s,
            if r.verify_s > 0.0 { format!(", read-back {:.2} s", r.verify_s) } else { String::new() }
        ));
        let whole = r.shadow.is_some() || r.module.contains("TestFlash");
        ctx.say(format!(
            "  verified ({}){}",
            if whole { "every byte read back" } else if r.verify_s > 0.0 { "target CRC-32 per sector and every byte read back" } else { "target CRC-32 per sector" },
            if ctx.flag("--reset-after") { "" } else { "; the core is halted (to run it: dory e200 set-pc ADDR, dory e200 go)" }
        ));
        ctx.put("report", &r);
        ctx.put("seconds", secs);
        reset_after(ctx, o)
    })
}

/// `dory flash verify FILE ADDR` on an e200: read back, the core halted for it
pub fn flash_verify(ctx: &mut Ctx, c90: &C90) -> Result<(), Fail> {
    let path = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let img = ctx.read_file(&path)?;
    dory_probe::flash_mpc56::areas(c90, at, img.len() as u32).map_err(refused)?;
    halted(ctx, |ctx, o| {
        let t = Instant::now();
        let got = o.read_bytes(at, img.len())?;
        let secs = t.elapsed().as_secs_f64();
        let diffs = got.iter().zip(&img).filter(|(a, b)| a != b).count();
        ctx.put("same", diffs == 0);
        ctx.put("bytes_differ", diffs);
        match got.iter().zip(&img).position(|(a, b)| a != b) {
            None => {
                ctx.say(format!("{} bytes at {at:#010x} are the file's ({secs:.1} s, {:.0} B/s)", img.len(), img.len() as f64 / secs.max(1e-9)));
                Ok(())
            }
            Some(k) => {
                ctx.say(format!("{diffs} of {} bytes differ, the first at {:#010x} ({:#04x}, the file {:#04x})", img.len(), at + k as u32, got[k], img[k]));
                ctx.findings.push(format!("the flash at {at:#010x} isn't {path}"));
                Ok(())
            }
        }
    })
}

/// `dory flash crc BYTES --at ADDR [--file F]`: the target's CRC-32 of a range (the routine in SRAM). A reset into
/// debug first, as `dory flash` does (G7205): run on a core an earlier command left halted, with no reset, the routine
/// ran into the program exception on the TRK
pub fn flash_crc(ctx: &mut Ctx, c90: &C90) -> Result<(), Fail> {
    use dory_probe::flash_mpc56 as fm;
    let at = ctx.num("--at").unwrap();
    let len = ctx.num("BYTES").unwrap();
    let file = match ctx.get("--file") {
        Some(f) => Some((f.to_string(), ctx.read_file(f)?)),
        None => None,
    };
    attached(ctx, |ctx, o, _| {
        // the routine runs for seconds on a big range, longer than the SWT's period: fresh() turns it off
        fresh(ctx, o)?;
        ctx.put("reset_first", !ctx.flag("--no-reset"));
        let t = Instant::now();
        let c = fm::target_crc_range(o, c90, at, len)?;
        let secs = t.elapsed().as_secs_f64();
        let mut line = format!("CRC-32 of {len} bytes at {at:#010x} on the target: {c:#010x} ({secs:.2} s)");
        ctx.put("crc", hex(c));
        ctx.put("bytes", len);
        ctx.put("at", hex(at));
        if let Some((f, b)) = &file {
            let fc = fm::crc32(&b[..(len as usize).min(b.len())]);
            line.push_str(&format!("; {f}: {fc:#010x} {}", if fc == c { "SAME" } else { "DIFFERENT" }));
            ctx.say(line);
            ctx.put("file_crc", hex(fc));
            ctx.put("same", fc == c);
            if fc != c {
                return Err(Fail::new("target_fault", format!("CRC-32 {c:#010x} on the target, {fc:#010x} in {f}")));
            }
        } else {
            ctx.say(line);
        }
        reset_after(ctx, o)
    })
}

/// `dory flash erase ADDR..` on an e200: sectors by their first addresses, all in one module; the shadow sector's
/// base erases it alone, through the same checks as a write of all ones
pub fn flash_erase(ctx: &mut Ctx, c90: &C90) -> Result<(), Fail> {
    use dory_probe::flash_mpc56 as fm;
    let addrs = ctx.nums("ADDR");
    let (m, sectors) = fm::sectors_at(c90, &addrs).map_err(refused)?;
    if sectors[0].n == fm::SHADOW_N {
        // the whole shadow sector, its censorship words with it: all ones is RM Table 5-4's lockout state
        let sh = c90.shadow;
        let img = vec![0xFFu8; sh.size as usize];
        let allow = allow(ctx);
        fm::check_range_allow(c90, sh.base, sh.size, allow).map_err(refused)?;
        return attached(ctx, |ctx, o, _| {
            fresh(ctx, o)?;
            show_shadow(ctx, o, c90, sh.base, &img)?;
            let r = fm::flash_with(o, c90, sh.base, &img, fm::Opts { read_verify: false, allow })?;
            ctx.say(format!("shadow sector: {}", if r.sectors_erased.is_empty() { "already blank" } else { "erased, reads blank" }));
            ctx.put("shadow", if r.sectors_erased.is_empty() { "already blank" } else { "erased" });
            reset_after(ctx, o)
        });
    }
    attached(ctx, |ctx, o, _| {
        fresh(ctx, o)?;
        let r = fm::erase(o, c90, &m, &sectors)?;
        let mut done = vec![];
        for ((n, s), x) in r.iter().zip(&sectors) {
            ctx.say(format!("{:#010x} ({} sector {n}) erased in {s:.3} s, reads blank", x.addr, m.name));
            done.push(json!({"addr": hex(x.addr), "sector": n, "erase_s": s}));
        }
        ctx.put("module", &m.name);
        ctx.put("erased", done);
        reset_after(ctx, o)
    })
}

/// `dory flash FILE ADDR` on a C55 (the MPC5777C): a reset into debug first unless --no-reset, then
/// flash_c55::flash: read, erase only the blocks that need it, program, every touched block read back
pub fn c55_flash_write(ctx: &mut Ctx, c: &crate::flash_c55::C55) -> Result<(), Fail> {
    let path = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let img = ctx.read_file(&path)?;
    c.blocks_in(at, img.len() as u32).map_err(refused)?;
    attached(ctx, |ctx, o, _| {
        fresh(ctx, o)?;
        let t = Instant::now();
        let r = crate::flash_c55::flash(o, c, at, &img, Duration::from_secs(1))?;
        let secs = t.elapsed().as_secs_f64();
        ctx.say(format!("{}: {} bytes at {at:#010x} in {secs:.1} s", c.part, img.len()));
        for b in &r.blocks {
            ctx.say(format!("  {:#010x} {:>4} KB  {:<9} {}", b.base, b.size / 1024, format!("{:?}", b.action).to_lowercase(), b.name));
        }
        ctx.say(format!("  read {:.2} s, erase {:.2} s, program {:.2} s ({} bytes, {} quad pages), read back {:.2} s ({} bytes read in all)", r.read_s, r.erase_s, r.program_s, r.bytes_programmed, r.quad_pages, r.verify_s, r.bytes_read));
        ctx.say(format!("  verified (the image read back, and an erased block whole){}", if ctx.flag("--reset-after") { "" } else { "; the core is halted (dory e200 reset to boot it)" }));
        ctx.put("report", serde_json::to_value(&r).unwrap_or_default());
        ctx.put("seconds", secs);
        reset_after(ctx, o)
    })
}

/// `dory flash verify FILE ADDR` on a C55: read over Nexus, the core left as it is
pub fn c55_flash_verify(ctx: &mut Ctx, c: &crate::flash_c55::C55) -> Result<(), Fail> {
    let path = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let img = ctx.read_file(&path)?;
    c.blocks_in(at, img.len() as u32).map_err(refused)?;
    attached(ctx, |ctx, o, _| {
        let t = Instant::now();
        let start = at & !7;
        let n = ((at as usize + img.len() + 7) & !7) - start as usize;
        let w = o.nexus_read_words(start, n / 4, crate::e200_nexus::Size::Double)?;
        let got: Vec<u8> = w.iter().flat_map(|x| x.to_be_bytes()).skip((at - start) as usize).take(img.len()).collect();
        let secs = t.elapsed().as_secs_f64();
        let diffs = got.iter().zip(&img).filter(|(a, b)| a != b).count();
        ctx.put("same", diffs == 0);
        ctx.put("bytes_differ", diffs);
        match got.iter().zip(&img).position(|(a, b)| a != b) {
            None => ctx.say(format!("{} bytes at {at:#010x} are the file's ({secs:.1} s, over Nexus)", img.len())),
            Some(k) => {
                ctx.say(format!("{diffs} of {} bytes differ, the first at {:#010x} ({:#04x}, the file {:#04x})", img.len(), at + k as u32, got[k], img[k]));
                ctx.findings.push(format!("the flash at {at:#010x} isn't {path}"));
            }
        }
        Ok(())
    })
}

/// `dory flash erase ADDR..` on a C55: whole blocks by their first addresses, read back blank
pub fn c55_flash_erase(ctx: &mut Ctx, c: &crate::flash_c55::C55) -> Result<(), Fail> {
    let addrs = ctx.nums("ADDR");
    for &a in &addrs {
        c.block_at(a).map_err(refused)?;
    }
    attached(ctx, |ctx, o, _| {
        fresh(ctx, o)?;
        let r = crate::flash_c55::erase(o, c, &addrs, Duration::from_secs(10))?;
        ctx.say(format!("erased {} in {:.2} s, reads blank (MCR {})", r.erased.join(", "), r.seconds, r.mcr_after));
        ctx.put("erased", &r.erased);
        ctx.put("seconds", r.seconds);
        reset_after(ctx, o)
    })
}

/// The flash and ERM status `e200 ecc-inject` reads around each step, over Nexus
fn ecc_snap(o: &mut O, c: &crate::flash_c55::C55) -> serde_json::Value {
    let rd = |o: &mut O, a: u32| o.nexus_read_words(a, 1, crate::e200_nexus::Size::Word).map(|w| hex(w[0])).unwrap_or_else(|e| format!("error: {e}"));
    let mcr = rd(o, c.regs);
    let adr = rd(o, c.regs + 0x50);
    let sr: Vec<String> = (0..3).map(|k| rd(o, 0xFFF6_0010 + 4 * k)).collect();
    let pfcr3 = rd(o, 0xFFF6_8008);
    json!({"c55_mcr": mcr, "c55_adr": adr, "erm_sr": sr, "pfcr3": pfcr3})
}

/// C55FMC_MCR's error bits (SVD bit offsets): EER uncorrectable, RWE read-while-write, SBC single-bit corrected
fn mcr_ecc(v: &serde_json::Value) -> String {
    let Some(m) = v["c55_mcr"].as_str().and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()) else { return "MCR not read".into() };
    let f: Vec<&str> = [(15, "EER"), (14, "RWE"), (13, "SBC"), (9, "PEG"), (10, "DONE")].iter().filter(|(b, _)| m >> b & 1 != 0).map(|(_, n)| *n).collect();
    format!("MCR {m:#010x} [{}], ADR {}", f.join(" "), v["c55_adr"].as_str().unwrap_or("?"))
}

fn dw64(ctx: &Ctx, name: &str) -> Result<[u32; 2], Fail> {
    let s = ctx.get(name).ok_or_else(|| Fail::usage(format!("ecc-inject: {name} DW is needed")))?.replace('_', "");
    let v = u64::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| Fail::usage(format!("{name} {s}: a 64-bit hex doubleword")))?;
    Ok([(v >> 32) as u32, v as u32])
}

/// `dory e200 ecc-inject ADDR --first DW --second DW`: an ECC error in code flash on purpose. The doubleword at ADDR
/// (a blank scratch block, Large 1-31 only) is programmed with --first, then --second over it without an erase, so
/// the cells hold the AND of the two, data and ECC alike. Then it's read over Nexus and from Core0 (a stuffed load,
/// MSR[ME] set for it so a machine check is an exception, not a checkstop), with the C55, ERM and FCCU read around
/// each step. Refused if an FCCU flash or ERM fault would reset the part. The block is left as it is: `flash erase`.
pub fn ecc_inject(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_safety as sf;
    let addr = ctx.num("ADDR").unwrap();
    let (first, second) = (dw64(ctx, "--first")?, dw64(ctx, "--second")?);
    let c = crate::flash_c55::C55::named("mpc5777c").map_err(Fail::usage)?;
    let b = c.block_at(addr).map_err(refused)?.clone();
    if addr & 7 != 0 {
        return Err(Fail::usage(format!("ecc-inject: {addr:#010x} isn't a doubleword")));
    }
    if !b.name.starts_with("Large") || b.base == 0x0080_0000 {
        return Err(Fail::new("refused_by_policy", format!("ecc-inject: {addr:#010x} is in {}; scratch blocks only (Large 1-31, not Large 0, which holds the boot image)", b.name)));
    }
    let sfp = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.clone()).ok_or_else(|| Fail::new("unsupported", "no [safety] in the mpc5777c part file"))?;
    // the FCCU faults a flash or ERM ECC error raises
    let names = ["FLASH_INIT", "FLS_CE", "FLS_UCE", "EDC_ECC_FLASH", "EDC_ECC_FLASH_C", "ENC_ERR_FLASH", "ADDR_FDBK_ECC_ERR (flash)", "PER_CE", "PER_UCE", "ERM_CE", "ERM_UCE"];
    let ncfs: Vec<u32> = names.iter().filter_map(|n| sfp.ncf.iter().position(|x| x == n).map(|i| i as u32)).collect();
    attached(ctx, |ctx, o, id| {
        if id & 0x0FFF_FFFF != 0x0837_701D {
            return Err(Fail::usage(format!("ecc-inject: an MPC5777C (IDCODE {id:#010x} isn't one)")));
        }
        ensure_halted(o)?;
        // 1. the FCCU: no reset for any of these
        let r0 = sf::read(o, &sfp)?;
        let bit = |a: &[Option<u32>; 2], n: u32| a[(n / 32) as usize].is_some_and(|v| v >> (n % 32) & 1 != 0);
        let mut reactions = vec![];
        for &n in &ncfs {
            let en = bit(&r0.ncf_e, n);
            let reset = en && r0.ncfs_cfg.get((n / 16) as usize).copied().flatten().is_some_and(|v| v >> (2 * (n % 16)) & 3 != 0);
            if reset {
                return Err(Fail::new("refused_by_policy", format!("ecc-inject: FCCU NCF {n} ({}) is enabled with a reset reaction; it would reset the part", sfp.ncf[n as usize])));
            }
            reactions.push(json!({"ncf": n, "name": sfp.ncf[n as usize], "enabled": en, "alarm_irq": bit(&r0.irq_alarm_en, n), "nmi": bit(&r0.nmi_en, n)}));
        }
        ctx.say(format!("FCCU: none of the {} flash/ERM faults resets the part ({} enabled)", ncfs.len(), reactions.iter().filter(|r| r["enabled"] == true).count()));
        ctx.put("fccu_reactions", &reactions);
        // 2. the block blank (a scratch block), the doubleword included
        let words = o.nexus_read_words(b.base, (b.size / 4) as usize, crate::e200_nexus::Size::Double)?;
        if let Some(k) = words.iter().position(|&w| w != 0xFFFF_FFFF) {
            return Err(Fail::new("refused_by_policy", format!("ecc-inject: {} isn't blank ({:#010x} at {:#010x}); erase it first, scratch blocks only", b.name, words[k], b.base + 4 * k as u32)));
        }
        let mut steps = vec![];
        let snap = |o: &mut O, what: &str, steps: &mut Vec<serde_json::Value>| {
            let mut v = ecc_snap(o, &c);
            v["step"] = json!(what);
            steps.push(v);
        };
        snap(o, "before", &mut steps);
        // 3. the two programs
        let m1 = crate::flash_c55::overprogram(o, &c, addr, first, Duration::from_secs(1))?;
        // the C55 can refuse the second (PEG clear: X1 on the DEVB, 2026-12-06); what the cells hold then is
        // part of the answer, so the reads go on
        let (m2, refused) = match crate::flash_c55::overprogram(o, &c, addr, second, Duration::from_secs(1)) {
            Ok(m) => (format!("{m:#010x}"), None),
            Err(e) if e.to_string().contains("PEG clear") => {
                let m = o.nexus_read_words(c.regs, 1, crate::e200_nexus::Size::Word).map(|w| hex(w[0])).unwrap_or_default();
                (m, Some(e.to_string()))
            }
            Err(e) => return Err(e.into()),
        };
        ctx.say(format!(
            "{} {addr:#010x}: programmed {:08x}_{:08x} (MCR {m1:#010x}), then {:08x}_{:08x} over it ({})",
            b.name,
            first[0],
            first[1],
            second[0],
            second[1],
            match &refused { None => format!("MCR {m2}"), Some(e) => format!("REFUSED: {e}") }
        ));
        ctx.put("second_program", json!({"mcr_after": m2, "refused": refused}));
        // the blank check read this block through the PFLASH line buffers: another part of it read now, so the
        // reads below come from the array
        let away = if addr - b.base < b.size / 2 { b.base + b.size / 2 } else { b.base };
        o.nexus_read_words(away, 1024, crate::e200_nexus::Size::Double)?;
        snap(o, "programmed", &mut steps);
        // 4. over Nexus
        let nx = o.nexus_read_words(addr, 2, crate::e200_nexus::Size::Double);
        let nx_s = match &nx {
            Ok(w) => format!("{:08x}_{:08x}", w[0], w[1]),
            Err(e) => format!("error: {e}"),
        };
        snap(o, "after the Nexus read", &mut steps);
        // 5. from the core, MSR[ME] set for the load
        let msr0 = o.entry.as_ref().map(|e| e.msr).unwrap_or(0);
        if let Some(e) = o.entry.as_mut() {
            e.msr |= 0x1000;
        }
        let core = o.read_words_slow(addr, 2);
        let osr = o.last_osr.to_string();
        let core_s = match &core {
            Ok(w) => format!("{:08x}_{:08x}", w[0], w[1]),
            Err(e) => format!("error: {e}"),
        };
        let mut spr = serde_json::Map::new();
        for (n, k) in [("mcsr", 572), ("mcar", 573), ("mcsrr0", 570), ("mcsrr1", 571), ("esr", 62), ("dear", 61)] {
            spr.insert(n.into(), json!(o.read_spr(k).map(hex).unwrap_or_else(|e| format!("error: {e}"))));
        }
        if let Some(e) = o.entry.as_mut() {
            e.msr = msr0;
        }
        snap(o, "after the core read", &mut steps);
        let r1 = sf::read(o, &sfp)?;
        let (lines, sv) = sf::report(&r1, &sfp);
        // 6. the flags this run set, cleared, so the part is as it was for whoever reads the FCCU next: the C55
        // MCR's EER/RWE/SBC (write 1), the ERM's SR (write 1), MCSR (mtspr clears the bits written), and the FCCU
        // NCF status bits that weren't set before (NCFK key, then write 1). NCF bits set before are left alone
        let mut cleared = vec![];
        let nx1 = |o: &mut O, a: u32| o.nexus_read_words(a, 1, crate::e200_nexus::Size::Word).map(|w| w[0]);
        let nxw = |o: &mut O, a: u32, v: u32| o.nexus_write_words(a, &[v], crate::e200_nexus::Size::Word);
        if let Ok(m) = nx1(o, c.regs) {
            if m & 0xE000 != 0 {
                nxw(o, c.regs, m & 0xE000)?;
                cleared.push(format!("C55 MCR {:#06x}", m & 0xE000));
            }
        }
        for k in 0..3 {
            if let Ok(v) = nx1(o, 0xFFF6_0010 + 4 * k) {
                if v != 0 {
                    nxw(o, 0xFFF6_0010 + 4 * k, v)?;
                    cleared.push(format!("ERM SR{k} {v:#010x}"));
                }
            }
        }
        if let Ok(m) = o.read_spr(572) {
            if m != 0 {
                o.write_spr(572, m)?;
                cleared.push(format!("MCSR {m:#010x}"));
            }
        }
        for k in 0..2 {
            let new = r1.ncf_s[k].unwrap_or(0) & !r0.ncf_s[k].unwrap_or(0);
            if new != 0 {
                nxw(o, sfp.fccu + 0x90, 0xAB34_98FE)?;
                nxw(o, sfp.fccu + 0x80 + 4 * k as u32, new)?;
                cleared.push(format!("FCCU NCF_S{k} {new:#010x}"));
            }
        }
        let r2 = sf::read(o, &sfp)?;
        let left: Vec<String> = (0..2).filter_map(|k| {
            let v = r2.ncf_s[k].unwrap_or(0) & !r0.ncf_s[k].unwrap_or(0);
            (v != 0).then(|| format!("NCF_S{k} {v:#010x}"))
        }).collect();
        let mut v = ecc_snap(o, &c);
        v["step"] = json!("after clearing");
        steps.push(v);
        let expect = [first[0] & second[0], first[1] & second[1]];
        ctx.say(format!("cells should hold {:08x}_{:08x}{}", expect[0], expect[1], if refused.is_some() { " if the second program had been taken" } else { "" }));
        ctx.say(format!("Nexus read: {nx_s}"));
        ctx.say(format!("core read:  {core_s} (OSR {osr}); MCSR {}, MCAR {}, MCSRR0 {}", spr["mcsr"].as_str().unwrap_or(""), spr["mcar"].as_str().unwrap_or(""), spr["mcsrr0"].as_str().unwrap_or("")));
        for s in &steps {
            ctx.say(format!("  {:<22} {}, ERM SR {}, PFCR3 {}", s["step"].as_str().unwrap_or(""), mcr_ecc(s), s["erm_sr"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" ")).unwrap_or_default(), s["pfcr3"].as_str().unwrap_or("")));
        }
        ctx.say("after:");
        for l in lines {
            ctx.say(format!("  {l}"));
        }
        ctx.say(format!("cleared: {}", if cleared.is_empty() { "nothing was set".to_string() } else { cleared.join(", ") }));
        if !left.is_empty() {
            ctx.say(format!("still set after the clear (new this run): {}", left.join(", ")));
            ctx.findings.push(format!("FCCU status this run set didn't clear: {}", left.join(", ")));
        }
        ctx.say(format!("{} left as it is (dory flash erase {:#010x} to clean it)", b.name, b.base));
        ctx.put("cleared", &cleared);
        ctx.put("ncf_left", &left);
        ctx.put("addr", hex(addr));
        ctx.put("block", &b.name);
        ctx.put("first", format!("{:08x}_{:08x}", first[0], first[1]));
        ctx.put("second", format!("{:08x}_{:08x}", second[0], second[1]));
        ctx.put("cells", format!("{:08x}_{:08x}", expect[0], expect[1]));
        ctx.put("nexus_read", nx_s);
        ctx.put("core_read", core_s);
        ctx.put("core_osr", osr);
        ctx.put("spr", serde_json::Value::Object(spr));
        ctx.put("steps", steps);
        ctx.put("safety_after", sv);
        Ok(())
    })
}

/// `dory flash plan FILE ADDR` on a C55: what a write would do to each block, read over Nexus with the core left
/// as it is; nothing written
pub fn c55_flash_plan(ctx: &mut Ctx, c: &crate::flash_c55::C55) -> Result<(), Fail> {
    let path = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let img = ctx.read_file(&path)?;
    c.blocks_in(at, img.len() as u32).map_err(refused)?;
    attached(ctx, |ctx, o, _| {
        let p = crate::flash_c55::plan(o, c, at, &img)?;
        ctx.say(format!("{}: {} bytes at {at:#010x}", c.part, img.len()));
        for b in &p {
            ctx.say(format!("  {:#010x} {:>4} KB  {:<9} {} ({} doublewords to program)", b.base, b.size / 1024, format!("{:?}", b.action).to_lowercase(), b.name, b.doublewords));
        }
        ctx.say(format!("nothing written; to write it: dory flash {path} {at:#010x}"));
        ctx.put("blocks", serde_json::to_value(&p).unwrap_or_default());
        Ok(())
    })
}

// ---- the eTPU Nexus (NDEDI/NSEDI), e200_etpu.rs

fn etpu_pick(ctx: &Ctx) -> Result<dory_probe::e200_etpu::Engine, Fail> {
    let n = ctx.get("--engine").unwrap_or("a").to_string();
    dory_probe::e200_etpu::engine(&n).ok_or_else(|| Fail::usage(format!("--engine {n}: a, b or c")))
}

/// The OnCE back on the JTAGC, whatever the eTPU access did
fn etpu_back(o: &mut O) -> Result<(), Fail> {
    use dory_probe::e200::Jtag;
    o.j.pause_dr()?;
    o.j.scans(&[e200::Scan::ir(o.aux_ir as u64, e200::JTAGC_IR_LEN)])?;
    Ok(())
}

/// Run `f` on engine `e`'s interface (entered, CSC set), then hand the TAP back to the OnCE
fn etpu_on<T>(o: &mut O, e: dory_probe::e200_etpu::Engine, f: impl FnOnce(&mut O) -> Result<T, Fail>) -> Result<T, Fail> {
    let r = (|| -> Result<T, Fail> {
        dory_probe::e200_etpu::open(&mut o.j, e)?;
        f(o)
    })();
    let b = etpu_back(o);
    let v = r?;
    b?;
    Ok(v)
}

/// The lines of `e200 etpu status` (and gdb's `monitor etpu status`)
fn etpu_lines(e: &dory_probe::e200_etpu::Engine, s: &dory_probe::e200_etpu::Status) -> Vec<String> {
    use dory_probe::e200_etpu as et;
    let mut v = vec![
        format!("{}: {}", e.name, et::state_word(s)),
        format!("DC {:#010x} {}", s.dc, et::dc_names(s.dc).join(" ")),
        format!("DS {:#010x} {}", s.ds, et::ds_names(s.ds).join(" ")),
    ];
    if s.halted {
        v.push(format!("microPC {:#06x}", s.mpc));
        let f = et::cfsr_fields(s.cfsr);
        let line = f.iter().map(|(n, v)| format!("{n} {v}")).collect::<Vec<_>>().join(" ");
        v.push(format!("CFSR {:#010x}: {line}", s.cfsr));
    } else {
        v.push("(microPC and CFSR read 0 unless halted)".into());
    }
    v
}

/// G9662: `--map FILE` (ETEC's .map) and its .lst files (`--lst DIR`, else the map's own lst folder): None without
/// --map. Read once a process
fn etpu_map(ctx: &Ctx) -> Result<Option<std::rc::Rc<dory_probe::etpu_map::Map>>, Fail> {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(String, std::rc::Rc<dory_probe::etpu_map::Map>)>> = const { std::cell::RefCell::new(None) };
    }
    let Some(path) = ctx.get("--map").map(str::to_string) else { return Ok(None) };
    if let Some(m) = CACHE.with(|c| c.borrow().as_ref().filter(|(p, _)| *p == path).map(|(_, m)| m.clone())) {
        return Ok(Some(m));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| Fail::usage(format!("--map {path}: {e}")))?;
    let mut m = dory_probe::etpu_map::Map::parse_map(&text);
    if m.syms.is_empty() {
        return Err(Fail::usage(format!("--map {path}: no etpu_thread, etpu_fragment or c_function lines (ETEC's .map?)")));
    }
    let dir = match ctx.get("--lst") {
        Some(d) => Some(std::path::PathBuf::from(d)),
        None => std::path::Path::new(&path).parent().map(|p| p.join("lst")).filter(|p| p.is_dir()),
    };
    if let Some(d) = dir {
        let rd = std::fs::read_dir(&d).map_err(|e| Fail::usage(format!("--lst {}: {e}", d.display())))?;
        for f in rd.flatten().filter(|f| f.path().extension().is_some_and(|x| x == "lst")) {
            if let Ok(t) = std::fs::read_to_string(f.path()) {
                m.add_lst(&t);
            }
        }
    }
    let m = std::rc::Rc::new(m);
    CACHE.with(|c| *c.borrow_mut() = Some((path, m.clone())));
    Ok(Some(m))
}

/// G9664 (NB59, G9662): halting an engine that runs an angle-mode function loses the engine's sync. Said once a
/// process (a batch or serve session), when --map shows CRANK or CAM in the image; without --map it's in the help and
/// docs/mpc5777c.md only, no guess at what the engine runs
fn angle_mode_warning(ctx: &mut Ctx) -> Result<(), Fail> {
    thread_local! {
        static SAID: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    let Some(m) = etpu_map(ctx)? else { return Ok(()) };
    let angle: Vec<&str> = m.funcs.values().map(String::as_str).filter(|f| matches!(*f, "CRANK" | "CAM")).collect();
    if angle.is_empty() || SAID.with(|s| s.replace(true)) {
        return Ok(());
    }
    ctx.warn(format!(
        "this map's image runs {} (angle mode): while the engine is halted it serves no tooth, so CRANK loses sync and doesn't get it back on go by itself. NB59 on AN4907's rig (G9662): eng_pos_state 3 before a halt under a second, 1 two seconds after go (CRANK error TIMEOUT|STALL), 2 at five seconds. TCR1 keeps counting through the halt (NB61, G9670), so time-based channels see the halt as lost time: a match due in it is served late, after go. TCR2 through a halt is untested (on that rig its teeth come from the halted engine)",
        angle.join(" and ")
    ));
    Ok(())
}

/// `  SPARK.INIT+0x8: alu p = p+0x8` after a microPC, with --map; "" without, or where the map has nothing
fn mpc_name(ctx: &Ctx, mpc: u32) -> String {
    match etpu_map(ctx) {
        Ok(Some(m)) => m.describe(mpc).map(|d| format!("  {d}")).unwrap_or_default(),
        _ => String::new(),
    }
}

/// A microPC from MPC (or --to) or, with --map, --at SYM
fn etpu_target(ctx: &Ctx, key: &str) -> Result<Option<u32>, Fail> {
    let Some(sym) = ctx.get("--at") else { return Ok(ctx.num(key)) };
    if ctx.num(key).is_some() {
        return Err(Fail::usage(format!("--at {sym}: or {key}, not both")));
    }
    let m = etpu_map(ctx)?.ok_or_else(|| Fail::usage(format!("--at {sym}: needs --map FILE")))?;
    m.resolve(sym).map(Some).ok_or_else(|| Fail::usage(format!("--at {sym}: not in the map (names as FUNCTION.THREAD, e.g. SPARK.INIT, +OFFSET allowed)")))
}

fn etpu_say(ctx: &mut Ctx, e: &dory_probe::e200_etpu::Engine, s: &dory_probe::e200_etpu::Status) {
    use dory_probe::e200_etpu as et;
    let name = if s.halted { mpc_name(ctx, s.mpc) } else { String::new() };
    for l in etpu_lines(e, s) {
        let l = if l.starts_with("microPC ") { format!("{l}{name}") } else { l };
        ctx.say(l);
    }
    if !name.is_empty() {
        ctx.put("mpc_name", name.trim());
    }
    ctx.put("engine", e.name);
    ctx.put("halted", s.halted);
    ctx.put("dc", hex(s.dc));
    ctx.put("dc_fields", et::dc_names(s.dc));
    ctx.put("ds", hex(s.ds));
    ctx.put("ds_fields", et::ds_names(s.ds));
    ctx.put("mpc", hex(s.mpc));
    ctx.put("cfsr", hex(s.cfsr));
    ctx.put("cfsr_fields", et::cfsr_fields(s.cfsr).into_iter().map(|(n, v)| (n.to_string(), json!(v))).collect::<serde_json::Map<_, _>>());
}

fn etpu_check(id: u32) -> Result<(), Fail> {
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage("etpu: the MPC5777C's NDEDI/NSEDI; this isn't one"));
    }
    Ok(())
}

/// `e200 etpu id`: each candidate JTAGC instruction's client DID (which one is the eTPU's)
pub fn etpu_id(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_etpu as et;
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        let mut rows = Vec::new();
        for (ir, what) in [(0b10010u32, "ACCESS_AUX_eTPU"), (0b10011, "ACCESS_AUX_NXDM"), (0b10110, "ACCESS_AUX_eTPU_Secondary"), (0b10111, "ACCESS_AUX_NXDM_B")] {
            let r = (|| -> Result<(u32, u32), Fail> {
                let cap = et::enter(&mut o.j, ir)?;
                Ok((cap, et::read(&mut o.j, et::reg::DID)?))
            })();
            etpu_back(o)?;
            let (cap, did) = r?;
            let says = match did {
                et::DID_NDEDI => "NDEDI (eTPU_A/B)",
                et::DID_NSEDI => "NSEDI (eTPU_C)",
                _ => "not an eTPU Nexus",
            };
            ctx.say(format!("IR {ir:#07b} {what:26} client IR captured {cap:#06b}, DID {did:#010x}: {says}"));
            rows.push(json!({"ir": format!("{ir:#07b}"), "name": what, "ir_capture": format!("{cap:#06b}"), "did": hex(did), "is": says}));
        }
        ctx.put("clients", rows);
        Ok(())
    })
}

pub fn etpu_status(ctx: &mut Ctx) -> Result<(), Fail> {
    let e = etpu_pick(ctx)?;
    let tcr = ctx.flag("--tcr");
    let k = ctx.get("--engine").unwrap_or("a").to_string();
    if tcr {
        if let Some(why) = e200::no_bus() {
            return Err(Fail::new("refused_by_policy", format!("etpu status --tcr reads TB1R/TB2R over the bus: {why}")));
        }
    }
    let count = ctx.num("--count").unwrap_or(1).clamp(1, 10_000) as usize;
    let every = std::time::Duration::from_millis(ctx.num("--every").unwrap_or(100) as u64);
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        // the time bases first, over the OnCE's own Nexus, as `etpu regs` reads them: a bus read after the TAP has
        // been on the eTPU's Nexus client and handed back didn't finish (the fake with --tap-enable)
        let tb = if tcr { Some(etpu_tcr_read(o, &k, count, every)?) } else { None };
        let (did, s) = etpu_on(o, e, |o| Ok((dory_probe::e200_etpu::read(&mut o.j, dory_probe::e200_etpu::reg::DID)?, dory_probe::e200_etpu::status(&mut o.j)?)))?;
        ctx.say(format!("DID {did:#010x}"));
        ctx.put("did", hex(did));
        etpu_say(ctx, &e, &s);
        if let Some(samples) = tb {
            etpu_tcr_say(ctx, &samples);
        }
        Ok(())
    })
}

/// G9669: an engine's TCR1/TCR2 from the host-visible TB1R/TB2R, over Core0's Nexus, nothing halted. Offsets from the
/// pinned SVD (hw/svd f374af8: ETPU_AB TB1R_ENG1 +0x24, TB2R_ENG1 +0x28, TB1R_ENG2 +0x44, TB2R_ENG2 +0x48; ETPU_C
/// +0x24/+0x28), as RM Rev. 8 has them (Table 37-5, PDF page 1515; §37.8.2). A text extract of that table shows them a
/// row later (+0x2C/+0x30): the extraction slide, not the manual (and `etpu regs` reads them there too). The time bases are 24 bits. SIU_HLT1 first: a halted
/// eTPU block bus-errors a read
fn etpu_tcr_read(o: &mut O, k: &str, count: usize, every: std::time::Duration) -> Result<Vec<(f64, u32, u32)>, Fail> {
    use dory_probe::e200_nexus::Size;
    let (tb1, name) = match k {
        "a" => (0xC3FC_0024u32, "eTPU_A"),
        "b" => (0xC3FC_0044, "eTPU_B"),
        _ => (0xFFE0_0024, "eTPU_C"),
    };
    let (hbit, hname) = etpu_hlt_bit(k);
    let h = o.nexus_read_words(SIU_HLT1, 1, Size::Word)?[0];
    if h & hbit != 0 {
        return Err(Fail::new("target_fault", format!("etpu status --tcr: {name} halted by SIU_HLT1 ({h:#010x}, {hname} set; stock sets it): TB1R/TB2R not read, as a read there bus-errors")));
    }
    let t0 = Instant::now();
    let mut samples = vec![];
    for i in 0..count {
        if i > 0 && !every.is_zero() {
            crate::clock::sleep(every);
        }
        let w = o.nexus_read_words(tb1, 2, Size::Word)?;
        samples.push((t0.elapsed().as_secs_f64(), w[0] & 0xFF_FFFF, w[1] & 0xFF_FFFF));
    }
    Ok(samples)
}

fn etpu_tcr_say(ctx: &mut Ctx, samples: &[(f64, u32, u32)]) {
    for (t, a, b) in samples {
        ctx.say(format!("{:>9.3} ms  TCR1 {a:#08x}  TCR2 {b:#08x}", t * 1000.0));
    }
    if samples.len() > 1 {
        let moved = |f: fn(&(f64, u32, u32)) -> u32| samples.windows(2).filter(|x| f(&x[0]) != f(&x[1])).count();
        let (m1, m2) = (moved(|s| s.1), moved(|s| s.2));
        let n = samples.len() - 1;
        ctx.say(format!("TCR1 moved between {m1} of {n} pairs of reads, TCR2 between {m2} of {n}"));
        ctx.put("tcr1_moved", m1);
        ctx.put("tcr2_moved", m2);
    }
    ctx.put("tcr", samples.iter().map(|(t, a, b)| json!({"ms": (t * 1e6).round() / 1000.0, "tcr1": hex(*a), "tcr2": hex(*b)})).collect::<Vec<_>>());
}

pub fn etpu_halt(ctx: &mut Ctx) -> Result<(), Fail> {
    let e = etpu_pick(ctx)?;
    angle_mode_warning(ctx)?;
    let secs = ctx.float_or("--seconds", 1.0);
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        let s = etpu_on(o, e, |o| {
            dory_probe::e200_etpu::halt(&mut o.j, secs)?;
            Ok(dory_probe::e200_etpu::status(&mut o.j)?)
        })?;
        etpu_say(ctx, &e, &s);
        Ok(())
    })
}

/// `e200 etpu step N`: halt if running, N microcycles, the microPC after each; halted at the end unless --go
pub fn etpu_step(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_etpu as et;
    let e = etpu_pick(ctx)?;
    let n = ctx.num_or("N", 1) as usize;
    let secs = ctx.float_or("--seconds", 1.0);
    let resume = ctx.flag("--go");
    angle_mode_warning(ctx)?;
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        let (first, trail, s, after) = etpu_on(o, e, |o| {
            let was = et::status(&mut o.j)?;
            if !was.halted {
                et::halt(&mut o.j, secs)?;
            }
            let first = et::read(&mut o.j, et::reg::MPC)?;
            let mut trail = Vec::with_capacity(n);
            for _ in 0..n {
                let (d, m) = et::step(&mut o.j, secs)?;
                trail.push((m, d, et::read(&mut o.j, et::reg::CFSR)?));
            }
            let s = et::status(&mut o.j)?;
            let after = if resume { Some(et::go(&mut o.j, false)?) } else { None };
            Ok((first, trail, s, after))
        })?;
        ctx.say(format!("from microPC {first:#06x}{}", mpc_name(ctx, first)));
        for (i, (m, d, c)) in trail.iter().enumerate() {
            ctx.say(format!("step {:4}: microPC {m:#06x}  DS {d:#010x}  CFSR {c:#010x}{}", i + 1, mpc_name(ctx, *m)));
        }
        etpu_say(ctx, &e, &s);
        ctx.put("from_mpc", hex(first));
        ctx.put("steps", trail.iter().map(|(m, d, c)| json!({"mpc": hex(*m), "ds": hex(*d), "cfsr": hex(*c)})).collect::<Vec<_>>());
        if let Some(d) = after {
            ctx.say(format!("resumed: DS {d:#010x}"));
            ctx.put("resumed_ds", hex(d));
        }
        Ok(())
    })
}

pub fn etpu_go(ctx: &mut Ctx) -> Result<(), Fail> {
    let e = etpu_pick(ctx)?;
    let keep = ctx.flag("--keep-debug");
    let data = etpu_data(ctx, &e)?;
    let to = etpu_target(ctx, "--to")?;
    if to.is_some() && data.is_some() {
        return Err(Fail::usage("go: --to MPC or --data ADDR, not both"));
    }
    let wait = ctx.get("--wait").map_or(1.0, |v| v.parse::<f64>().expect("checked by the parser"));
    if let Some(to) = to {
        return etpu_run_to(ctx, e, Stop::Insn(to), wait, keep, true);
    }
    if let Some(d) = data {
        return etpu_run_to(ctx, e, Stop::Data(d), wait, keep, true);
    }
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        let s = etpu_on(o, e, |o| {
            dory_probe::e200_etpu::go(&mut o.j, keep)?;
            Ok(dory_probe::e200_etpu::status(&mut o.j)?)
        })?;
        etpu_say(ctx, &e, &s);
        Ok(())
    })
}

/// `e200 etpu go --to MPC` / `--data ADDR` and `etpu break --data`: a breakpoint in a free slot (2, else 1; refused
/// if both are set), resumed with DBE when `resume` (go), the halt waited for, then the slot cleared whatever happened.
/// Exit 3 if it doesn't halt in time; DBE is then put back off unless --keep-debug, so the engine runs on as after a
/// plain `go`
fn etpu_run_to(ctx: &mut Ctx, e: dory_probe::e200_etpu::Engine, stop: Stop, wait: f64, keep: bool, resume: bool) -> Result<(), Fail> {
    use dory_probe::e200_etpu as et;
    if let Stop::Insn(to) = stop {
        if to & 3 != 0 || to > 0x3FFF {
            return Err(Fail::usage(format!("--to {to:#x}: a microinstruction's byte address (a multiple of 4, below 0x4000)")));
        }
    }
    if let Stop::Data(d) = &stop {
        et::data_break(d).map_err(|e| Fail::usage(e.to_string()))?;
    }
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        let (slot, armed, hit, s) = etpu_on(o, e, |o| {
            let used = |o: &mut O, r| et::read(&mut o.j, r).map(|v| v & (0b11 << 30) != 0);
            let slot = if !used(o, et::reg::BWC2)? {
                2
            } else if !used(o, et::reg::BWC1)? {
                1
            } else {
                return Err(Fail::new("refused_by_policy", "both eTPU breakpoint slots are set (`e200 etpu break --clear --slot N` frees one)"));
            };
            let armed = match &stop {
                Stop::Insn(to) => {
                    let (c, a) = et::set_break(&mut o.j, slot, Some(*to))?;
                    (c, a, 0)
                }
                Stop::Data(d) => et::set_data_break(&mut o.j, slot, Some(d))?,
            };
            if resume {
                et::go(&mut o.j, true)?;
            }
            let hit = et::wait_dbs(&mut o.j, true, wait).ok();
            et::set_break(&mut o.j, slot, None)?;
            if hit.is_none() && !keep {
                let d = et::read(&mut o.j, et::reg::DC)?;
                et::write(&mut o.j, et::reg::DC, d & !(et::dc::DBE | et::dc::CBR))?;
            }
            Ok((slot, armed, hit, et::status(&mut o.j)?))
        })?;
        let what = match &stop {
            Stop::Insn(to) => format!("microPC {to:#06x}"),
            Stop::Data(d) => {
                let rw = match d.rw {
                    et::Rw::Read => "a read of",
                    et::Rw::Write => "a write to",
                    et::Rw::Any => "an access to",
                };
                let v = d.value.map(|v| format!(" of {v:#010x}")).unwrap_or_default();
                format!("{rw} SDM {:#06x}{v}", d.addr & 0x3FFC)
            }
        };
        ctx.put("slot", slot);
        ctx.put("bwc", hex(armed.0));
        ctx.put("bwa", hex(armed.1));
        if let Stop::Data(_) = stop {
            ctx.put("bwd", hex(armed.2));
        }
        ctx.put("hit", hit.is_some());
        // a run-to says where it stopped; a data breakpoint says where, then what it stopped before
        let (at, none, fail) = match &stop {
            Stop::Insn(to) => (String::new(), format!("at {to:#06x}"), format!("at {what}")),
            Stop::Data(_) => (format!(", before {what}"), format!("for {what}"), format!("for {what}")),
        };
        match hit {
            Some(_) => ctx.say(format!("halted at microPC {:#06x}{at} (breakpoint {slot}, cleared){}", s.mpc, mpc_name(ctx, s.mpc))),
            None => ctx.say(format!("no halt {none} in {wait} s (breakpoint {slot} cleared, the engine left running)")),
        }
        etpu_say(ctx, &e, &s);
        if hit.is_none() {
            return Err(Fail::new("timeout", format!("no halt {fail} in {wait} s")));
        }
        Ok(())
    })
}

/// `e200 etpu cbi on|off`: DC CBI, an engine's halt on the device's debug request (RM 37.15.11.2); DC read back
pub fn etpu_cbi(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_etpu as et;
    let e = etpu_pick(ctx)?;
    let on = match ctx.get("STATE") {
        Some("on") => true,
        Some("off") => false,
        _ => return Err(Fail::usage("cbi: on or off")),
    };
    // --dbe: DBE with it (on), or both off; DBE alone halts nothing without a breakpoint or DBR
    let bits = if ctx.flag("--dbe") { dory_probe::e200_etpu::dc::CBI | dory_probe::e200_etpu::dc::DBE } else { dory_probe::e200_etpu::dc::CBI };
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        let (before, after, s) = etpu_on(o, e, |o| {
            // CBR is write-only (reads 0), so a read-modify-write never writes it
            let before = et::read(&mut o.j, et::reg::DC)?;
            let v = if on { before | bits } else { before & !bits };
            et::write(&mut o.j, et::reg::DC, v & !et::dc::CBR)?;
            let after = et::read(&mut o.j, et::reg::DC)?;
            Ok((before, after, et::status(&mut o.j)?))
        })?;
        let took = if on { after & bits == bits } else { after & bits == 0 };
        ctx.say(format!("DC {before:#010x} --> {after:#010x}: CBI {}{}", if after & et::dc::CBI != 0 { "on" } else { "off" }, if took { "" } else { " (didn't take)" }));
        ctx.put("dc_before", hex(before));
        ctx.put("dc_after", hex(after));
        ctx.put("took", took);
        etpu_say(ctx, &e, &s);
        Ok(())
    })
}

/// `e200 etpu force WORD`: one microinstruction through INST on a halted engine; the microPC before and after
pub fn etpu_force(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_etpu as et;
    let e = etpu_pick(ctx)?;
    let word = ctx.num("WORD").ok_or_else(|| Fail::usage("force: WORD, the microinstruction"))?;
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        let (before, s) = etpu_on(o, e, |o| {
            let before = et::read(&mut o.j, et::reg::MPC)?;
            Ok((before, et::force(&mut o.j, word)?))
        })?;
        ctx.say(format!("forced {word:#010x}: microPC {before:#06x} --> {:#06x}{}", s.mpc, mpc_name(ctx, s.mpc)));
        ctx.put("word", hex(word));
        ctx.put("from_mpc", hex(before));
        etpu_say(ctx, &e, &s);
        Ok(())
    })
}

/// `e200 etpu break [MPC]`: an instruction breakpoint (BWC1/BWA1, or 2), DC DBE on; with --wait, poll for the halt.
/// --clear turns the slot off. Exit 3 (timeout) if --wait sees no halt.
pub fn etpu_break(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_etpu as et;
    let e = etpu_pick(ctx)?;
    let slot = ctx.num_or("--slot", 1) as u8;
    let clear = ctx.flag("--clear");
    let mpc = etpu_target(ctx, "MPC")?;
    let data = etpu_data(ctx, &e)?;
    let wait = ctx.get("--wait").map(|v| v.parse::<f64>().expect("checked by the parser"));
    if [clear, mpc.is_some(), data.is_some()].iter().filter(|&&b| b).count() != 1 {
        return Err(Fail::usage("break: MPC (a byte address, e.g. 0x80c for word 0x203), --data ADDR or --clear, one of them"));
    }
    if !clear {
        angle_mode_warning(ctx)?;
    }
    if let Some(d) = data {
        // a data breakpoint lasts only while the command waits for it: cleared at the end, hit or not
        let w = wait.ok_or_else(|| Fail::usage("break --data: give --wait S (the breakpoint is cleared when the command ends)"))?;
        return etpu_run_to(ctx, e, Stop::Data(d), w, true, false);
    }
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        let (bwc, bwa, hit, s) = etpu_on(o, e, |o| {
            let (bwc, bwa) = et::set_break(&mut o.j, slot, mpc)?;
            let hit = match wait {
                Some(w) => et::wait_dbs(&mut o.j, true, w).ok(),
                None => None,
            };
            Ok((bwc, bwa, hit, et::status(&mut o.j)?))
        })?;
        ctx.say(format!("breakpoint {slot}: BWC {bwc:#010x} BWA {bwa:#010x}{}", if clear { " (off)" } else { "" }));
        ctx.put("slot", slot);
        ctx.put("bwc", hex(bwc));
        ctx.put("bwa", hex(bwa));
        etpu_say(ctx, &e, &s);
        if let Some(w) = wait {
            ctx.put("hit", hit.is_some());
            if hit.is_none() {
                return Err(Fail::new("timeout", format!("no halt in {w} s")));
            }
        }
        Ok(())
    })
}

/// `--data ADDR [--rw read|write|any] [--value V]` as a data breakpoint: ADDR an SDM offset (below 0x4000) or the
/// engine's SDM on the bus (eTPU_A/B 0xC3FC_8000, eTPU_C 0xFFE0_8000), turned into the offset
fn etpu_data(ctx: &Ctx, e: &dory_probe::e200_etpu::Engine) -> Result<Option<dory_probe::e200_etpu::DataBreak>, Fail> {
    use dory_probe::e200_etpu as et;
    let Some(a) = ctx.num("--data") else {
        if ctx.get("--rw").is_some() || ctx.get("--value").is_some() || ctx.get("--mask").is_some() {
            return Err(Fail::usage("--rw, --value and --mask go with --data"));
        }
        return Ok(None);
    };
    let sdm = if e.ir == et::IR_NSEDI { et::SDM_C } else { et::SDM_AB };
    let off = if a >= sdm && a < sdm + 0x4000 {
        a - sdm
    } else if a < 0x4000 {
        a
    } else {
        return Err(Fail::usage(format!("--data {a:#x}: an SDM offset below 0x4000, or {sdm:#010x} up for this engine")));
    };
    let value = ctx.num("--value");
    let rw = match ctx.get("--rw") {
        Some("read") => et::Rw::Read,
        Some("any") => et::Rw::Any,
        Some("write") | None => et::Rw::Write,
        Some(o) => return Err(Fail::usage(format!("--rw {o}: read, write or any"))),
    };
    if value.is_some() && rw != et::Rw::Write {
        return Err(Fail::usage("--value matches a write's data, so it goes with --rw write (the default)"));
    }
    Ok(Some(et::DataBreak { addr: off, rw, value, mask: ctx.num("--mask") }))
}

/// Where `etpu go --to` / `--data` and `etpu break --data` stop
enum Stop {
    Insn(u32),
    Data(dory_probe::e200_etpu::DataBreak),
}

/// The program's next instruction from a debug-entry image: the CPUSCR PC with PCOFST 0 (2026-11-30, e200_trace.rs);
/// with a PC offset, where [`e200::Cpuscr::resume_image`]'s no-op hands on to (its PC + 4)
fn gdb_pc(c: &e200::Cpuscr) -> u32 {
    if c.ctl & e200::ctl::PCOFST == 0 {
        return c.pc;
    }
    c.resume_image().map(|i| i.pc.wrapping_add(4)).unwrap_or(c.pc)
}

/// `e200 gdbserver`'s cores. The JTAG engine is held for the whole session (the TAP enable kept), each access on one
/// core's OnCE ([`dory_probe::e200_multi::on_core`]); an MPC5777C's two cores halt and resume together through
/// ACCESS_AUX_PAR.
struct GdbCores {
    j: Option<J>,
    cores: usize,
    /// Core1 served read-only (the default on an MPC5777C with Core1 running): it's thread 2 but never halted,
    /// stepped or written, its pc from the PC FIFO and its memory over its Nexus, as `--cpu 1` alone
    c1_ro: bool,
    breaks: Vec<u32>,
    /// gdb's watchpoints, Core0's DACs: (Z kind 2 write, 3 read, 4 access; address; length)
    watches: Vec<(u8, u32, u32)>,
    /// A pc gdb set, and the jump image that holds it (a no-op at pc - 4): reported while the core still holds
    /// that image, since the image's own PC is the no-op's
    set_pc: [Option<(u32, e200::Cpuscr)>; 2],
    /// The part's code flash (an MPC5777C): `load` programs it through vFlash*, done at vFlashDone through
    /// flash_c55::flash (only the blocks that change are erased; every touched block read back)
    c55: Option<crate::flash_c55::C55>,
    /// What gdb erased and wrote since the last vFlashDone
    erased: Vec<(u32, u32)>,
    written: Vec<(u32, Vec<u8>)>,
    /// What the last vFlashDone did, for `monitor flash`
    flashed: Vec<String>,
}

fn gs<T>(r: Result<T, Error>) -> Result<T, String> {
    r.map_err(|e| e.to_string())
}

impl GdbCores {
    /// Take one of gdb's watches off Core0's DACs: a range clears both
    fn unwatch(&mut self, kind: u8, addr: u32, len: u32) -> Result<(), String> {
        if watch_is_range(addr, len) {
            self.on(0, |o| dbg::clear_watch_range(o, None))
        } else {
            self.on(0, |o| dbg::clear_watch(o, addr, z_access(kind)).map(|_| ()))
        }
    }

    /// As `on_core`, but the engine comes back whatever `f` did: a refused load (an unmapped address gdb asked for)
    /// mustn't end the session
    fn on<T>(&mut self, cpu: usize, f: impl FnOnce(&mut O) -> Result<T, Error>) -> Result<T, String> {
        let j = self.j.take().ok_or("the JTAG engine was lost on an earlier error")?;
        let mut o = gs(Once::attach_core(j, false, dory_probe::e200_multi::CORES[cpu]))?;
        if cpu == 1 && self.c1_ro {
            o.halt_gate = Some(CORE1_RO.into());
        }
        let r = f(&mut o);
        let parked = o.park();
        self.j = Some(gs(o.release())?);
        let v = gs(r)?;
        gs(parked)?;
        Ok(v)
    }

    fn both<T>(&mut self, f: impl FnOnce(J) -> Result<(J, T), Error>) -> Result<T, String> {
        let j = self.j.take().ok_or("the JTAG engine was lost on an earlier error")?;
        let (j, v) = gs(f(j))?;
        self.j = Some(j);
        Ok(v)
    }

    /// The cores this session halts, steps and sets breakpoints on: Core0 alone when Core1 is read-only
    fn halting(&self) -> usize {
        if self.c1_ro { 1 } else { self.cores }
    }

    fn refuse_c1(&self, t: usize) -> Result<(), String> {
        if t == 1 && self.c1_ro {
            return Err(CORE1_RO.into());
        }
        Ok(())
    }
}

/// A gdb watch of `len` bytes at `addr` needs both DACs as a range: wider than a word, or crossing one
fn watch_is_range(addr: u32, len: u32) -> bool {
    (addr & 3) as u64 + len as u64 > 4
}

/// gdb's Z kind (2 write, 3 read, 4 access) as a DAC's
fn z_access(kind: u8) -> dbg::Access {
    match kind {
        3 => dbg::Access::Read,
        4 => dbg::Access::Any,
        _ => dbg::Access::Write,
    }
}

/// A core halted on one of its own IACs is stepped past it alone, that IAC off for the step (as Once::resume does),
/// since a resume through ACCESS_AUX_PAR refuses it. ERR009856: with the other core halted this starts both SWTs.
fn step_off_iac(o: &mut O) -> Result<(), Error> {
    use e200::{dbcr0, rs};
    let Some(e) = o.entry else { return Ok(()) };
    let Ok(img) = e.resume_image() else { return Ok(()) };
    let en = o.read32(rs::DBCR0)? & dbcr0::USER;
    let mut at = 0;
    for (r, bit) in [(rs::IAC1, dbcr0::IAC1), (rs::IAC2, dbcr0::IAC2), (rs::IAC3, dbcr0::IAC3), (rs::IAC4, dbcr0::IAC4)] {
        if en & bit != 0 && o.read32(r)? == img.pc {
            at |= bit;
        }
    }
    if at != 0 {
        o.set_dbcr0(en & !at)?;
        let r = o.step_masked();
        o.set_dbcr0(en)?;
        match r {
            Ok(_) | Err(Error::Fault(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

impl dory_probe::gdb_rsp::Target for GdbCores {
    fn threads(&self) -> usize {
        self.cores
    }

    fn thread_name(&self, t: usize) -> String {
        if t == 1 && self.c1_ro { "Core1, read-only".into() } else { format!("Core{t}") }
    }

    fn halt_all(&mut self) -> Result<(), String> {
        if self.halting() == 2 {
            return self.both(|j| dory_probe::e200_multi::halt_both(j, false).map(|(j, _, _)| (j, ())));
        }
        self.on(0, |o| o.halt().map(|_| ()))
    }

    fn resume_all(&mut self) -> Result<(), String> {
        for cpu in 0..self.halting() {
            self.on(cpu, step_off_iac)?;
        }
        if self.halting() == 2 {
            return self.both(|j| dory_probe::e200_multi::go_both(j).map(|(j, _, _)| (j, ())));
        }
        self.on(0, |o| o.resume())
    }

    fn stopped(&mut self) -> Result<Option<usize>, String> {
        for cpu in 0..self.halting() {
            if self.on(cpu, |o| Ok(o.halted()))? {
                return Ok(Some(cpu));
            }
        }
        Ok(None)
    }

    fn step(&mut self, t: usize) -> Result<(), String> {
        self.refuse_c1(t)?;
        self.on(t, |o| match o.step_masked() {
            // an exception taken instead: the core is in its handler, which is where a step goes
            Ok(_) | Err(Error::Fault(_)) => Ok(()),
            Err(e) => Err(e),
        })
    }

    fn read_regs(&mut self, t: usize) -> Result<[u32; dory_probe::gdb_rsp::NREGS], String> {
        use dory_probe::gdb_rsp as g;
        if t == 1 && self.c1_ro {
            return Err("only the pc can be read without a halt".into());
        }
        let (mut r, e) = self.on(t, |o| {
            let e = o.entry.ok_or_else(|| Error::Transport("the core isn't halted".into()))?;
            let mut r = [0u32; g::NREGS];
            for n in 0..32 {
                r[n] = o.read_gpr(n as u32)?;
            }
            r[g::REG_PC] = gdb_pc(&e);
            r[g::REG_MSR] = e.msr;
            r[g::REG_CR] = o.read_cr()?;
            r[g::REG_LR] = o.read_spr(e200::spr::LR)?;
            r[g::REG_CTR] = o.read_spr(e200::spr::CTR)?;
            r[g::REG_XER] = o.read_spr(e200::spr::XER)?;
            Ok((r, e))
        })?;
        if let Some((pc, img)) = self.set_pc[t] {
            if img == e {
                r[g::REG_PC] = pc;
            }
        }
        Ok(r)
    }

    /// A read-only Core1: the newest PC FIFO entry as the pc, the rest unavailable
    fn read_regs_opt(&mut self, t: usize) -> Result<[Option<u32>; dory_probe::gdb_rsp::NREGS], String> {
        if t == 1 && self.c1_ro {
            let f = self.on(1, watch::pcfifo)?;
            let mut r = [None; dory_probe::gdb_rsp::NREGS];
            r[dory_probe::gdb_rsp::REG_PC] = Some(f[7]);
            return Ok(r);
        }
        self.read_regs(t).map(|r| r.map(Some))
    }

    fn write_reg(&mut self, t: usize, n: usize, v: u32) -> Result<(), String> {
        use dory_probe::gdb_rsp as g;
        self.refuse_c1(t)?;
        let mut set = None;
        self.on(t, |o| match n {
            0..=31 => o.write_gpr(n as u32, v),
            g::REG_PC => o.set_pc(v).map(|()| set = o.entry.map(|e| (v, e))),
            g::REG_MSR => {
                let mut e = o.entry.ok_or_else(|| Error::Transport("the core isn't halted".into()))?;
                e.msr = v;
                o.entry = Some(e);
                Ok(())
            }
            g::REG_CR => o.write_cr(v),
            g::REG_LR => o.write_spr(e200::spr::LR, v),
            g::REG_CTR => o.write_spr(e200::spr::CTR, v),
            g::REG_XER => o.write_spr(e200::spr::XER, v),
            _ => Err(Error::Transport(format!("register {n}: no such register"))),
        })?;
        if set.is_some() {
            self.set_pc[t] = set;
        }
        Ok(())
    }

    fn read_mem(&mut self, t: usize, addr: u32, len: usize) -> Result<Vec<u8>, String> {
        if t == 1 && self.c1_ro {
            return self.on(1, |o| nexus_bytes(o, addr, len));
        }
        // a core left running (non-stop) is read over its Nexus, never halted for it
        self.on(t, |o| {
            if !o.halted() {
                return nexus_bytes(o, addr, len);
            }
            // G9566: the halted core's load from a reserved word can machine-check it (P461), so GDB gets an error
            // for a range that holds one (an `x` that stays inside the registers reads)
            if o.has_edbsr() {
                let h = e200::reserved_5777c(addr, len as u32);
                if let Some((a, b)) = h.first() {
                    return Err(crate::dap::Error::Refused(format!("{a:#010x}-{b:#010x} is reserved (no register there in the SVD; a halted core's load from one can machine-check it, P461, G9566)")));
                }
            }
            o.read_bytes(addr, len)
        })
    }

    fn non_stop(&self) -> Result<(), String> {
        if self.halting() == 2 {
            return Err("both cores are writable here, and they halt and resume together: all-stop only (non-stop with Core1 read-only, the default)".into());
        }
        Ok(())
    }

    fn can_stop(&self, t: usize) -> bool {
        !(t == 1 && self.c1_ro)
    }

    fn resume_thread(&mut self, t: usize) -> Result<(), String> {
        self.refuse_c1(t)?;
        self.resume_all()
    }

    fn halt_thread(&mut self, t: usize) -> Result<(), String> {
        self.refuse_c1(t)?;
        self.halt_all()
    }

    fn thread_halted(&mut self, t: usize) -> Result<bool, String> {
        self.on(t, |o| Ok(o.halted()))
    }

    /// Whole words written as they are; a part word is read, merged and written back
    fn write_mem(&mut self, t: usize, addr: u32, data: &[u8]) -> Result<(), String> {
        self.refuse_c1(t)?;
        self.on(t, |o| {
            let start = addr & !3;
            let end = (addr as u64 + data.len() as u64 + 3) & !3;
            let n = ((end - start as u64) / 4) as usize;
            let mut b: Vec<u8> = if start == addr && data.len().is_multiple_of(4) { vec![0; n * 4] } else { o.read_bytes(start, n * 4)? };
            let off = (addr - start) as usize;
            b[off..off + data.len()].copy_from_slice(data);
            o.write_words(start, &be_words(&b))
        })
    }

    /// An IAC on each core this session halts (Core0 alone when Core1 is read-only: an IAC hit would halt it)
    fn set_break(&mut self, addr: u32) -> Result<(), String> {
        for cpu in 0..self.halting() {
            self.on(cpu, |o| dbg::set_break(o, addr).map(|_| ()))?;
        }
        if !self.breaks.contains(&addr) {
            self.breaks.push(addr);
        }
        Ok(())
    }

    fn clear_break(&mut self, addr: u32) -> Result<(), String> {
        for cpu in 0..self.halting() {
            self.on(cpu, |o| dbg::clear_break(o, addr).map(|_| ()))?;
        }
        self.breaks.retain(|&a| a != addr);
        Ok(())
    }

    /// Core0's DACs (two), whatever this session does with Core1. The DAC compares the access's exact address, so a
    /// watch on a word sees word accesses to it and a byte or halfword access only at its first byte. Anything
    /// wider than a word, or crossing one, is a range on both DACs (DAC1 <= address < DAC2): every access that
    /// starts inside it, but only one such watch and nothing else watched beside it.
    fn set_watch(&mut self, kind: u8, addr: u32, len: u32) -> Option<Result<(), String>> {
        Some((|| {
            if len == 0 {
                return Err("0 bytes: nothing to watch".into());
            }
            if self.watches.contains(&(kind, addr, len)) {
                return Ok(());
            }
            if watch_is_range(addr, len) {
                let hi = addr.checked_add(len).ok_or_else(|| format!("{addr:#010x}+{len} runs past the address space"))?;
                if !self.watches.is_empty() {
                    return Err(format!("{len} bytes at {addr:#010x} needs both DACs as one range: delete the other watchpoints first"));
                }
                self.on(0, |o| dbg::set_watch_range(o, addr, hi, z_access(kind)).map(|_| ()))?;
            } else {
                if self.watches.iter().any(|w| watch_is_range(w.1, w.2)) {
                    return Err("both DACs are one range watch already: delete it first".into());
                }
                self.on(0, |o| dbg::set_watch(o, addr, z_access(kind)).map(|_| ()))?;
            }
            self.watches.push((kind, addr, len));
            Ok(())
        })())
    }

    fn clear_watch(&mut self, kind: u8, addr: u32, len: u32) -> Option<Result<(), String>> {
        Some((|| {
            self.unwatch(kind, addr, len)?;
            self.watches.retain(|&w| w != (kind, addr, len));
            Ok(())
        })())
    }

    fn stop_watch(&mut self, t: usize) -> Option<(u8, u32)> {
        if t != 0 || self.watches.is_empty() {
            return None;
        }
        let (_, a, acc) = self.on(0, dbg::watch_hit).ok()??;
        // gdb's own kind for that address (an access watch hit by a store is still gdb's 'awatch')
        let kind = self.watches.iter().find(|w| w.1 == a).map(|w| w.0).unwrap_or(match acc {
            dbg::Access::Read => 3,
            dbg::Access::Write => 2,
            dbg::Access::Any => 4,
        });
        Some((kind, a))
    }

    fn memory_map(&mut self) -> Option<String> {
        let c = self.c55.as_ref()?;
        let (mut fl, mut rom) = (vec![], vec![]);
        for b in &c.blocks {
            if c.block_at(b.base).is_ok() {
                fl.push((b.base, b.size, b.size));
            } else {
                rom.push((b.base, b.size));
            }
        }
        Some(dory_probe::gdb_rsp::memory_map_xml(&fl, &rom))
    }

    fn flash_erase(&mut self, addr: u32, len: u32) -> Result<(), String> {
        let c = self.c55.as_ref().ok_or("no flash")?;
        c.blocks_in(addr, len).map_err(|e| e.to_string())?;
        self.erased.push((addr, len));
        Ok(())
    }

    fn flash_write(&mut self, addr: u32, data: &[u8]) -> Result<(), String> {
        let c = self.c55.as_ref().ok_or("no flash")?;
        c.blocks_in(addr, data.len() as u32).map_err(|e| e.to_string())?;
        self.written.push((addr, data.to_vec()));
        Ok(())
    }

    /// Each run of erased (or written) bytes as one image: 0xFF where gdb erased and wrote nothing, gdb's bytes
    /// where it wrote; flash_c55::flash on Core0's OnCE, the cores halted as they are
    fn flash_done(&mut self) -> Result<(), String> {
        let c = self.c55.clone().ok_or("no flash")?;
        let erased = std::mem::take(&mut self.erased);
        let written = std::mem::take(&mut self.written);
        let mut runs: Vec<(u64, u64)> = erased.iter().map(|&(a, l)| (a as u64, a as u64 + l as u64)).chain(written.iter().map(|(a, d)| (*a as u64, *a as u64 + d.len() as u64))).collect();
        runs.sort();
        let mut merged: Vec<(u64, u64)> = vec![];
        for (a, e) in runs {
            match merged.last_mut() {
                Some(m) if a <= m.1 => m.1 = m.1.max(e),
                _ => merged.push((a, e)),
            }
        }
        self.flashed.clear();
        for (a, e) in merged {
            let mut img = vec![0xFFu8; (e - a) as usize];
            for (wa, d) in &written {
                let wa = *wa as u64;
                if wa >= a && wa + d.len() as u64 <= e {
                    img[(wa - a) as usize..(wa - a) as usize + d.len()].copy_from_slice(d);
                }
            }
            let r = self.on(0, |o| crate::flash_c55::flash(o, &c, a as u32, &img, Duration::from_secs(1)))?;
            for b in &r.blocks {
                self.flashed.push(format!("{:#010x} {:>4} KB {:?} {}", b.base, b.size / 1024, b.action, b.name));
            }
            self.flashed.push(format!("{} bytes at {a:#010x}: erase {:.2} s, program {:.2} s, read back {:.2} s", img.len(), r.erase_s, r.program_s, r.verify_s));
        }
        Ok(())
    }

    fn detach(&mut self) -> Result<(), String> {
        for a in std::mem::take(&mut self.breaks) {
            for cpu in 0..self.halting() {
                self.on(cpu, |o| dbg::clear_break(o, a).map(|_| ()))?;
            }
        }
        for (k, a, n) in std::mem::take(&mut self.watches) {
            self.unwatch(k, a, n)?;
        }
        self.resume_all()
    }

    fn monitor(&mut self, cmd: &str) -> Result<String, String> {
        match cmd.trim() {
            "status" | "" => {
                let mut out = String::new();
                for cpu in 0..self.cores {
                    if cpu == 1 && self.c1_ro {
                        let (osr, f) = self.on(1, |o| Ok((o.status()?.to_string(), watch::pcfifo(o)?)))?;
                        out += &format!("core 1: OSR {osr}, read-only (never halted here), last branch target {:#010x}\n", f[7]);
                        continue;
                    }
                    let (osr, pc) = self.on(cpu, |o| Ok((o.status()?.to_string(), o.entry.map(|e| gdb_pc(&e)))))?;
                    out += &format!("core {cpu}: OSR {osr}{}\n", pc.map(|p| format!(" pc {p:#010x}")).unwrap_or_default());
                }
                out += &format!("breakpoints (IAC, on {}): {}\n", if self.c1_ro { "Core0" } else { "every core" }, self.breaks.iter().map(|a| format!("{a:#010x}")).collect::<Vec<_>>().join(" "));
                if !self.watches.is_empty() {
                    let w: Vec<String> = self
                        .watches
                        .iter()
                        .map(|(k, a, n)| {
                            let kind = ["write", "read", "access"][(*k as usize).clamp(2, 4) - 2];
                            if watch_is_range(*a, *n) {
                                format!("{a:#010x}-{:#010x} {kind} (range, both DACs)", a.wrapping_add(*n))
                            } else {
                                format!("{a:#010x} {kind}")
                            }
                        })
                        .collect();
                    out += &format!("watchpoints (DAC, on Core0): {}\n", w.join(", "));
                }
                Ok(out)
            }
            "flash" => Ok(if self.flashed.is_empty() { "no flash written this session
".into() } else { self.flashed.join("
") + "
" }),
            "reset" | "reset halt" => {
                // Core0 into debug at the vector (G7376), the BAM's MMU map and the SWTs off, as `e200 reset --halt`;
                // Core1 is held in reset until software starts it. The reset itself at the start clock (1 MHz), as a
                // core on a slow clock (SIU_SYSDIV /16, sick.md K1) may not keep up with the session's; the part
                // comes out of reset on its own clock, so the session's goes back on for the rest
                let cr = self.on(0, |o| {
                    let hz = o.j.dap.hz;
                    o.j.dap.swj_clock(dory_probe::tck::START_KHZ * 1000)?;
                    let r = o.reset_halt(Duration::from_millis(20));
                    o.j.dap.swj_clock(hz)?;
                    r?;
                    o.bam_mmu()?;
                    e200::swt_off(o)
                })?;
                self.set_pc = [None, None];
                // a two-core session: Core1 is in reset now (the part's own reset holds it), so gdb gets Core0 alone,
                // as when gdbserver starts on a part with Core1 in reset; if something did start it, it's halted
                let mut c1 = String::new();
                if self.cores == 2 {
                    if self.on(1, |o| Ok(o.status()?.0 & e200::osr::RESET != 0))? {
                        self.cores = 1;
                        c1 = " (gdb's thread 2 is gone: Core1 is in reset)".into();
                    } else if self.c1_ro {
                        c1 = " (Core1 isn't in reset here: left running, read-only)".into();
                    } else {
                        self.on(1, |o| o.halt().map(|_| ()))?;
                        c1 = " (Core1 isn't in reset here: halted)".into();
                    }
                }
                Ok(format!("reset into debug: Core0 at the reset vector, the BAM's MMU map, SWT_CR {cr:#010x}; Core1 held in reset until software starts it{c1}
"))
            }
            c if c == "dis" || c.starts_with("dis ") => {
                // `dis` (core 0's pc), `dis 1` (core 1's), `dis 0xADDR`: VLE by objdump, 12 instructions
                let arg = c[3..].trim();
                let cmd = crate::vle_dis::find(None).ok_or("no powerpc objdump on this host (binutils-powerpc-linux-gnu, or DORY_OBJDUMP)")?;
                let (cpu, addr) = match arg {
                    "" | "0" => (0, None),
                    "1" if self.cores == 2 => (1, None),
                    a => (0, Some(u32::from_str_radix(a.trim_start_matches("0x"), 16).map_err(|_| format!("monitor dis {a}: a core (0 or 1) or a hex address"))?)),
                };
                let (at, words) = self.on(cpu, |o| {
                    let at = match addr {
                        Some(a) => a,
                        None if cpu == 1 && o.entry.is_none() && o.halt_gate.is_some() => watch::pcfifo(o)?[7],
                        None => o.entry.map(|e| gdb_pc(&e)).ok_or_else(|| Error::Transport("the core isn't halted".into()))?,
                    };
                    Ok((at, o.nexus_read_words(at & !3, 13, dory_probe::e200_nexus::Size::Word)?))
                })?;
                let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).skip((at & 3) as usize).collect();
                let v = crate::vle_dis::run(&cmd, at, &bytes, false)?;
                Ok(v.iter().take(12).map(|i| format!("{} {:#010x}  {}
", if i.addr == at { "=>" } else { "  " }, i.addr, i.text)).collect())
            }
            "safety" => {
                let sf = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.clone()).ok_or("no [safety] in the mpc5777c part file")?;
                let r = self.on(0, |o| dory_probe::e200_safety::read(o, &sf))?;
                Ok(dory_probe::e200_safety::report(&r, &sf).0.join("
") + "
")
            }
            c if c == "edma" || c.starts_with("edma ") => {
                // `edma` (both instances' active channels), `edma a` / `edma b`
                let e = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.edma.clone()).ok_or("no [edma] in the mpc5777c part file")?;
                let w = c[4..].trim().to_ascii_uppercase();
                let inst: Vec<_> = e.instances.iter().filter(|(n, _)| w.is_empty() || n.to_ascii_uppercase().ends_with(&format!("_{w}"))).cloned().collect();
                if inst.is_empty() {
                    return Err(format!("monitor {c}: 'edma', 'edma a' or 'edma b'"));
                }
                let mut out = String::new();
                for (name, base) in inst {
                    let r = self.on(0, |o| dory_probe::e200_edma::read(o, base, e.channels as usize))?;
                    out += &(dory_probe::e200_edma::report(&name, base, &r, None).0.join("
") + "
");
                }
                Ok(out)
            }
            c if c == "etpu" || c.starts_with("etpu ") => {
                // `etpu status [a|b|c]` (a by default)
                use dory_probe::e200_etpu as et;
                let mut w = c.split_whitespace().skip(1);
                let (what, n) = (w.next().unwrap_or("status"), w.next().unwrap_or("a"));
                let e = match (what, et::engine(n), w.next()) {
                    ("status", Some(e), None) => e,
                    _ => return Err(format!("monitor {c}: 'etpu status [a|b|c]'")),
                };
                let (did, st) = self.on(0, |o| {
                    use dory_probe::e200::Jtag;
                    let r = (|| {
                        et::open(&mut o.j, e)?;
                        Ok((et::read(&mut o.j, et::reg::DID)?, et::status(&mut o.j)?))
                    })();
                    // the TAP back to the OnCE whatever happened
                    o.j.pause_dr()?;
                    o.j.scans(&[e200::Scan::ir(o.aux_ir as u64, e200::JTAGC_IR_LEN)])?;
                    r
                })?;
                Ok(format!("DID {did:#010x}
") + &etpu_lines(&e, &st).join("
") + "
")
            }
            c => Err(format!("monitor {c}: 'status', 'flash', 'reset [halt]', 'dis [0|1|ADDR]', 'safety', 'edma [a|b]' or 'etpu status [a|b|c]'")),
        }
    }
}

/// LEN bytes at ADDR over the core's Nexus read access, whole words read, the core never stopped
fn nexus_bytes(o: &mut O, addr: u32, len: usize) -> Result<Vec<u8>, Error> {
    let start = addr & !3;
    let end = (addr as u64 + len as u64 + 3) & !3;
    let n = ((end - start as u64) / 4) as usize;
    let w = o.nexus_read_words(start, n, dory_probe::e200_nexus::Size::Word)?;
    let b: Vec<u8> = w.iter().flat_map(|x| x.to_be_bytes()).collect();
    let off = (addr - start) as usize;
    Ok(b[off..off + len].to_vec())
}

/// What a read-only Core1 session says when gdb asks for anything that would stop the core or change it
const CORE1_RO: &str = "read-only: this session never halts Core1 (a Core1 halt in lockstep sets NCF 42, G7398); start it with --allow-ncf42 for one that halts";

/// `e200 safety --watch`: the report once, then a poll every --interval-ms with only what changed, each line with the
/// time of day (UTC) and the seconds since the start. A poll that fails (or reads nothing, as in a reset) is one line
/// when it starts failing and one when reads come back; the words are then set against the last good poll.
/// `safety --panel` (G8474): the whole state each poll, redrawn in place on a terminal, else one stamped block a
/// poll. Reads only; the OP3/OP10 FCCU_CTRL writes that latch the state and NCF status are the same as `safety`'s
fn safety_panel(ctx: &mut Ctx, mut j: J, s: &dory_probe::parts::Safety, first: dory_probe::e200_safety::Raw) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_safety as sf;
    use std::io::IsTerminal;
    let secs = ctx.float_or("--seconds", 0.0);
    let gap = Duration::from_millis(ctx.num_or("--interval-ms", 1000).max(10) as u64);
    let redraw = !ctx.json && std::io::stdout().is_terminal();
    let _ctrl_c = dory_probe::interrupt::arm();
    let t = Instant::now();
    let (mut polls, mut failed) = (0usize, 0usize);
    let mut prev: Option<(f64, Vec<sf::Swt>)> = None;
    let mut r = Some(first);
    let mut last = vec![];
    let mut counted = [0usize; 2];
    let mut next = t + gap; // polls start every --interval-ms, as `--watch` (G9402)
    loop {
        let el = t.elapsed().as_secs_f64();
        let got = match r.take() {
            Some(r) => on_core(&mut j, 0, |o| Ok(sf::read_swt(o))).map(|(_, w)| (r, w)),
            None => on_core(&mut j, 0, |o| {
                let r = sf::read(o, s)?;
                Ok((r, sf::read_swt(o)))
            })
            .map(|(_, x)| x),
        };
        polls += 1;
        let head = format!("safety panel  +{el:.1} s  poll {polls}{}", if failed > 0 { format!(" ({failed} failed)") } else { String::new() });
        match got {
            Ok((r, (w, _))) if sf::watched(&r).iter().any(|(_, v)| v.is_some()) => {
                let dt = prev.as_ref().map(|(t0, _)| el - t0).unwrap_or(0.0);
                let lines = sf::panel(&r, &w, prev.as_ref().map(|(_, p)| p.as_slice()), dt, s);
                for (k, x) in w.iter().enumerate() {
                    if x.cr.map(|c| c & 1 == 0).unwrap_or(false) && prev.as_ref().and_then(|(_, p)| p[k].co).zip(x.co).map(|(a, b)| a != b).unwrap_or(false) {
                        counted[k] += 1;
                    }
                }
                if redraw {
                    print!("\x1b[H\x1b[2J");
                }
                ctx.say(&head);
                for l in &lines {
                    ctx.say(l);
                }
                if !redraw {
                    ctx.say("");
                }
                last = lines;
                prev = Some((el, w));
            }
            Ok((r, _)) => {
                failed += 1;
                ctx.say(format!("{head}: no word read ({})", r.errors.first().cloned().unwrap_or_default()));
            }
            Err(e) => {
                failed += 1;
                ctx.say(format!("{head}: {e}"));
            }
        }
        crate::clock::sleep(next.saturating_duration_since(Instant::now()));
        let now = Instant::now();
        next = if next + gap > now { next + gap } else { now + gap };
        if dory_probe::interrupt::hit() || (secs > 0.0 && t.elapsed().as_secs_f64() >= secs) {
            break;
        }
    }
    let el = t.elapsed().as_secs_f64();
    ctx.say(format!("{el:.1} s, {polls} polls ({failed} failed); SWT_A counter moved in {} polls, SWT_B in {}", counted[0], counted[1]));
    ctx.put("seconds", (el * 10.0).round() / 10.0);
    ctx.put("polls", polls);
    ctx.put("failed", failed);
    ctx.put("swt_counter_moved", json!({"SWT_A": counted[0], "SWT_B": counted[1]}));
    ctx.put("panel", last);
    Ok(())
}

fn safety_watch(ctx: &mut Ctx, mut j: J, s: &dory_probe::parts::Safety, first: dory_probe::e200_safety::Raw) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_safety as sf;
    let secs = ctx.float_or("--seconds", 0.0);
    let gap = Duration::from_millis(ctx.num_or("--interval-ms", 1000).max(10) as u64);
    let _ctrl_c = dory_probe::interrupt::arm();
    // --until-ncf N (G8870): stop at the poll where NCF N goes from clear to set
    let until = ctx.get("--until-ncf").map(|v| v.parse::<u32>().ok().filter(|n| *n < 64).ok_or_else(|| Fail::usage("--until-ncf: an NCF number, 0-63"))).transpose()?;
    for l in sf::report(&first, s).0 {
        ctx.say(l);
    }
    if let Some(n) = until {
        if sf::ncf_set(&first, n) == Some(true) {
            ctx.say(format!("(NCF {n} is set already: --until-ncf waits for it to be cleared and set again)"));
        }
    }
    let mut latched = None::<f64>;
    ctx.say(format!("watching every {} ms{}; only changes from here", gap.as_millis(), if secs > 0.0 { format!(" for {secs} s") } else { " until Ctrl-C".into() }));
    let t = Instant::now();
    let stamp = |el: f64| {
        let ms = crate::clock::unix_secs() * 1000 + crate::clock::unix_subsec_nanos() as u64 / 1_000_000;
        let d = ms % 86_400_000;
        format!("{:02}:{:02}:{:02}.{:03}Z +{el:.1} s", d / 3_600_000, d / 60_000 % 60, d / 1000 % 60, d % 1000)
    };
    let mut good = first;
    let (mut polls, mut failed, mut failing) = (1usize, 0usize, None::<String>);
    let mut seen = vec![];
    // polls start every --interval-ms from the watch's start, not --interval-ms after the last poll ended: a poll on
    // the DEVB takes ~115 ms, so P286's 100 ms came out ~215 (m77-etpu, G9402). A poll longer than the interval
    // starts the next at once, and the end says the interval it got
    let mut next = t + gap;
    let mut read_time = Duration::ZERO;
    let mut last_poll = 0.0f64; // when the last poll started: the interval is over polls, not the run's tail
    loop {
        crate::clock::sleep(next.saturating_duration_since(Instant::now()));
        let now = Instant::now();
        next = if next + gap > now { next + gap } else { now + gap };
        let el = t.elapsed().as_secs_f64();
        if dory_probe::interrupt::hit() || (secs > 0.0 && el >= secs) {
            break;
        }
        polls += 1;
        last_poll = el;
        let r0 = Instant::now();
        let r = on_core(&mut j, 0, |o| sf::read(o, s)).map(|(_, r)| r);
        read_time += r0.elapsed();
        // a poll that read none of the words is a failed one (the part in reset, the probe gone), not a change
        let bad = match &r {
            Ok(r) if r.errors.is_empty() => None,
            Ok(r) if sf::watched(r).iter().any(|(_, v)| v.is_some()) => None,
            Ok(r) => Some(r.errors.first().cloned().unwrap_or_default()),
            Err(e) => Some(e.to_string()),
        };
        if let Some(e) = bad {
            failed += 1;
            if failing.is_none() {
                let l = format!("{} reads failing: {e}", stamp(el));
                ctx.say(&l);
                seen.push(json!({"seconds": (el * 10.0).round() / 10.0, "line": l}));
                failing = Some(e);
            }
            continue;
        }
        let r = r.map_err(Fail::from)?;
        if failing.take().is_some() {
            let l = format!("{} reads back", stamp(el));
            ctx.say(&l);
            seen.push(json!({"seconds": (el * 10.0).round() / 10.0, "line": l}));
        }
        for c in sf::changes(&good, &r, s) {
            let l = format!("{} {c}", stamp(el));
            ctx.say(&l);
            seen.push(json!({"seconds": (el * 10.0).round() / 10.0, "line": l}));
        }
        let rose = until.is_some_and(|n| sf::ncf_rose(&good, &r, n));
        good = r;
        if rose {
            ctx.say(format!("{} NCF {} latched: stopping (--until-ncf)", stamp(el), until.unwrap_or(0)));
            latched = Some(el);
            break;
        }
    }
    if until.is_some() {
        ctx.put("ncf_latched_s", latched.map(|el| (el * 1000.0).round() / 1000.0));
        if latched.is_none() {
            ctx.say(format!("NCF {} didn't latch", until.unwrap_or(0)));
        }
    }
    let el = t.elapsed().as_secs_f64();
    // WP48: el / (polls - 1) counted the last sleep, which ends the run without a poll (316 ms at 300)
    let every_ms = if polls > 1 { 1000.0 * last_poll / (polls - 1) as f64 } else { 0.0 };
    let read_ms = if polls > 1 { 1000.0 * read_time.as_secs_f64() / (polls - 1) as f64 } else { 0.0 };
    ctx.say(format!(
        "{el:.1} s, {polls} polls ({failed} failed), {} change lines; a poll every {every_ms:.0} ms (asked {}), a read {read_ms:.0} ms{}",
        seen.len(),
        gap.as_millis(),
        if read_ms > gap.as_millis() as f64 { ": the reads are longer than --interval-ms, so the polls ran back to back" } else { "" }
    ));
    ctx.put("seconds", (el * 10.0).round() / 10.0);
    ctx.put("polls", polls);
    ctx.put("failed_polls", failed);
    ctx.put("poll_every_ms", (every_ms * 10.0).round() / 10.0);
    ctx.put("read_ms", (read_ms * 10.0).round() / 10.0);
    ctx.put("changes", seen);
    if let serde_json::Value::Object(m) = sf::report(&good, s).1 {
        ctx.put("last", serde_json::Value::Object(m));
    }
    Ok(())
}

/// `safety --timeline` (G8873, H's list 35 ask): the FCCU's fault words as fast as the probe reads them, each sample
/// between two reads of STM_CNT so a change lines up with a probe's own STM stamps. No FCCU operation unless --ops
/// (a probe driving FCCU_CTRL itself would have its OP3/OP17 split by ours). A line only when a word changes
fn safety_timeline(ctx: &mut Ctx, mut j: J, s: &dory_probe::parts::Safety, first_raw: &dory_probe::e200_safety::Raw) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_safety as sf;
    let stm = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.clocks.as_ref().map(|c| c.stm)).ok_or_else(|| Fail::new("unsupported", "no STM in the mpc5777c part file"))?;
    let secs = ctx.float_or("--seconds", 0.0);
    let count = ctx.num_or("--count", 0) as usize;
    let (ops, cmu) = (ctx.flag("--ops"), ctx.flag("--cmu"));
    let until = ctx.get("--until-ncf").map(|v| v.parse::<u32>().ok().filter(|n| *n < 64).ok_or_else(|| Fail::usage("--until-ncf: an NCF number, 0-63"))).transpose()?;
    if let Some(n) = until {
        if sf::ncf_set(first_raw, n) == Some(true) {
            ctx.say(format!("(NCF {n} is set already: --until-ncf waits for it to be cleared and set again)"));
        }
    }
    if !ops {
        // G8875 (RN35, 6 of 6): NCF_S read raw is the snapshot the last OP10 took, not the live status
        ctx.note("(NCF_S without --ops is what the last OP10 left, a probe's or Dory's: it only moves when something sends OP10)");
    }
    ctx.say(format!(
        "timeline: STM_CNT, NCF_S0/1, EINOUT, IRQ_STAT{}{} a sample, over Core0's Nexus, nothing halted; {}",
        if ops { ", STAT and XTMR (OP10, OP3, OP17 to FCCU_CTRL)" } else { "" },
        if cmu { ", CMU ISRs" } else { "" },
        match (count, secs > 0.0) {
            (0, false) => "until Ctrl-C".to_string(),
            (0, true) => format!("for {secs} s"),
            (c, _) => format!("{c} samples"),
        }
    ));
    let _ctrl_c = dory_probe::interrupt::arm();
    struct Run {
        cr: u32,
        first: sf::Tick,
        last: sf::Tick,
        seen: Vec<(f64, sf::Tick, Vec<String>)>,
        n: usize,
        spans: Vec<u32>,
        gaps: Vec<u32>,
        ms: f64,
        latched: Option<(u32, u32)>,
        error: Option<String>,
        redone: u32,
        dwell: usize,
    }
    let (_, run) = on_core(&mut j, 0, |o| {
        let cr = o.nexus_read_words(stm, 1, dory_probe::e200_nexus::Size::Word)?[0];
        let t = Instant::now();
        let first = sf::tick(o, s, stm + 4, ops, cmu)?;
        let redone0 = o.redone;
        let mut r = Run { cr, first: first.clone(), last: first.clone(), seen: vec![], n: 1, spans: vec![first.stm1.wrapping_sub(first.stm0)], gaps: vec![], ms: 0.0, latched: None, error: None, redone: 0, dwell: 0 };
        loop {
            if dory_probe::interrupt::hit() || (secs > 0.0 && t.elapsed().as_secs_f64() >= secs) || (count > 0 && r.n >= count) {
                break;
            }
            let x = match sf::tick(o, s, stm + 4, ops, cmu) {
                Ok(x) => x,
                Err(e) => {
                    r.error = Some(e.to_string());
                    break;
                }
            };
            r.n += 1;
            r.spans.push(x.stm1.wrapping_sub(x.stm0));
            r.gaps.push(x.stm0.wrapping_sub(r.last.stm0));
            if x.key() != r.last.key() {
                r.seen.push((t.elapsed().as_secs_f64() * 1000.0, x.clone(), sf::tick_changes(&r.last, &x, s)));
            }
            let rose = until.is_some_and(|n| {
                let (k, b) = ((n / 32) as usize, 1u32 << (n % 32));
                r.last.ncf_s[k] & b == 0 && x.ncf_s[k] & b != 0
            });
            if rose {
                // set somewhere after the clear sample's first STM read and before this one's last
                r.latched = Some((r.last.stm0, x.stm1));
            }
            r.last = x;
            if rose {
                break;
            }
        }
        r.ms = t.elapsed().as_secs_f64() * 1000.0;
        (r.redone, r.dwell) = (o.redone - redone0, o.each_dwell);
        Ok(r)
    })?;
    let words = |x: &sf::Tick| {
        let mut l = format!("NCF_S {:#010x} {:#010x}, EINOUT {:#x}, IRQ_STAT {:#x}", x.ncf_s[0], x.ncf_s[1], x.einout, x.irq_stat);
        if let (Some(st), Some(xt)) = (x.stat, x.xtmr) {
            l += &format!(", STAT {st:#x} {}, XTMR {xt}", sf::fccu_state(st));
        }
        if !x.cmu_isr.is_empty() {
            l += &format!(", CMU ISR {}", x.cmu_isr.iter().map(|v| format!("{v:#x}")).collect::<Vec<_>>().join(" "));
        }
        l
    };
    let js = |x: &sf::Tick| json!({"stm0": x.stm0, "stm1": x.stm1, "ncf_s": x.ncf_s.map(hex), "einout": hex(x.einout), "irq_stat": hex(x.irq_stat), "stat": x.stat.map(hex), "xtmr": x.xtmr, "cmu_isr": x.cmu_isr.iter().map(|v| hex(*v)).collect::<Vec<_>>()});
    ctx.say(format!("STM_CR {:#010x}{}", run.cr, if run.cr & 1 == 0 { " (TEN 0: the STM isn't counting, so the counts below don't move)" } else { "" }));
    ctx.say(format!("stm {}..{} start: {}", run.first.stm0, run.first.stm1, words(&run.first)));
    let mut changes = vec![];
    for (ms, x, l) in &run.seen {
        ctx.say(format!("stm {}..{} +{ms:.1} ms: {}", x.stm0, x.stm1, l.join("; ")));
        let mut v = js(x);
        v["ms"] = json!((ms * 10.0).round() / 10.0);
        v["lines"] = json!(l);
        changes.push(v);
    }
    if let Some(e) = &run.error {
        ctx.say(format!("stopped: a read failed ({e})"));
    }
    if let Some(n) = until {
        match run.latched {
            Some((a, b)) => ctx.say(format!("NCF {n} latched between stm {a} and {b} ({} counts): stopping (--until-ncf)", b.wrapping_sub(a))),
            None => ctx.say(format!("NCF {n} didn't latch")),
        }
        ctx.put("ncf_latched", run.latched.map(|(a, b)| json!({"after_stm": a, "by_stm": b})));
    }
    let med = |v: &[u32]| {
        let mut v = v.to_vec();
        v.sort_unstable();
        v.get(v.len() / 2).copied()
    };
    let (span, gap) = (med(&run.spans), med(&run.gaps));
    ctx.say(format!(
        "{} samples in {:.1} ms ({:.0} us apart), {} with a change; median STM counts: {} within a sample, {} between sample starts",
        run.n,
        run.ms,
        run.ms * 1000.0 / run.n.max(1) as f64,
        run.seen.len(),
        span.map(|v| v.to_string()).unwrap_or("-".into()),
        gap.map(|v| v.to_string()).unwrap_or("-".into())
    ));
    if run.redone > 0 {
        ctx.say(format!("{} words read again alone (RWCS without DV when read back); the wait before reading it back ended at {} TCKs", run.redone, run.dwell));
    }
    ctx.put("words_redone", run.redone);
    ctx.put("each_dwell_tcks", run.dwell);
    ctx.put("stm_cr", hex(run.cr));
    ctx.put("sample_count", run.n);
    ctx.put("ms", (run.ms * 10.0).round() / 10.0);
    ctx.put("span_median", span);
    ctx.put("gap_median", gap);
    ctx.put("first", js(&run.first));
    ctx.put("last", js(&run.last));
    ctx.put("changes", changes);
    if let Some(e) = run.error {
        return Err(Fail::new("read", e));
    }
    Ok(())
}

/// `e200 gdbserver --cpu 1`: an MPC5777C's Core1 seen and never stopped. Memory over Core1's Nexus read access,
/// the pc as the newest PC FIFO entry (the last branch target, so a little behind), every other register
/// unavailable. Halts, steps, breakpoints and writes are refused, and the OnCE's halt gate is set as well, so nothing
/// here can halt the core by mistake (core1-nohalt.md: these reads leave NCF 42 clear)
struct GdbCore1Ro {
    j: Option<J>,
}

impl GdbCore1Ro {
    fn on<T>(&mut self, f: impl FnOnce(&mut O) -> Result<T, Error>) -> Result<T, String> {
        let j = self.j.take().ok_or("the JTAG engine was lost on an earlier error")?;
        let mut o = gs(Once::attach_core(j, false, e200::IR_ACCESS_AUX_ONCE_1))?;
        o.halt_gate = Some(CORE1_RO.into());
        let r = f(&mut o);
        self.j = Some(gs(o.release())?);
        gs(r)
    }
}

impl dory_probe::gdb_rsp::Target for GdbCore1Ro {
    fn threads(&self) -> usize {
        1
    }
    fn thread_name(&self, _t: usize) -> String {
        "Core1, read-only".into()
    }
    fn halt_all(&mut self) -> Result<(), String> {
        Err(CORE1_RO.into())
    }
    fn resume_all(&mut self) -> Result<(), String> {
        Err(CORE1_RO.into())
    }
    fn stopped(&mut self) -> Result<Option<usize>, String> {
        Ok(None)
    }
    fn step(&mut self, _t: usize) -> Result<(), String> {
        Err(CORE1_RO.into())
    }
    fn read_regs(&mut self, _t: usize) -> Result<[u32; dory_probe::gdb_rsp::NREGS], String> {
        Err("only the pc can be read without a halt".into())
    }
    fn read_regs_opt(&mut self, _t: usize) -> Result<[Option<u32>; dory_probe::gdb_rsp::NREGS], String> {
        let f = self.on(watch::pcfifo)?;
        let mut r = [None; dory_probe::gdb_rsp::NREGS];
        r[dory_probe::gdb_rsp::REG_PC] = Some(f[7]);
        Ok(r)
    }
    fn write_reg(&mut self, _t: usize, _n: usize, _v: u32) -> Result<(), String> {
        Err(CORE1_RO.into())
    }
    fn read_mem(&mut self, _t: usize, addr: u32, len: usize) -> Result<Vec<u8>, String> {
        self.on(|o| nexus_bytes(o, addr, len))
    }
    fn write_mem(&mut self, _t: usize, _addr: u32, _data: &[u8]) -> Result<(), String> {
        Err(CORE1_RO.into())
    }
    fn set_break(&mut self, _addr: u32) -> Result<(), String> {
        Err(CORE1_RO.into())
    }
    fn clear_break(&mut self, _addr: u32) -> Result<(), String> {
        Err(CORE1_RO.into())
    }
    /// Nothing was set and nothing was stopped, so nothing to undo
    fn detach(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn monitor(&mut self, cmd: &str) -> Result<String, String> {
        match cmd.trim() {
            "status" | "" => {
                let (osr, f) = self.on(|o| Ok((o.status()?.to_string(), watch::pcfifo(o)?)))?;
                Ok(format!(
                    "core 1: OSR {osr}, read-only (never halted here)\nlast eight branch targets, oldest first: {}\n",
                    f.iter().map(|a| format!("{a:#010x}")).collect::<Vec<_>>().join(" ")
                ))
            }
            c => Err(format!("monitor {c}: 'status' (a read-only Core1 session has only that)")),
        }
    }
}

/// `e200 gdbserver --cpu 1` without --allow-ncf42: [`GdbCore1Ro`], gdb told the core is stopped (it has to be, for
/// gdb) though it never is
fn gdbserver_core1_ro(ctx: &mut Ctx, port: u16, log: bool) -> Result<(), Fail> {
    use dory_probe::gdb_rsp as g;
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("--cpu 1: an MPC5777C's Core1 (IDCODE {id:#010x} isn't one)")));
    }
    let (j, osr) = dory_probe::e200_multi::on_core(j, 1, |o| o.status())?;
    if osr.0 & e200::osr::RESET != 0 {
        let why = format!("Core1 is held in reset (OSR {osr}): nothing running to look at");
        return gdb_refuse(ctx, port, log, why);
    }
    let l = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| Fail::usage(format!("127.0.0.1:{port}: {e}")))?;
    let port = l.local_addr().map(|a| a.port()).unwrap_or(port);
    eprintln!("dory: gdbserver on 127.0.0.1:{port}, Core1 read-only: memory and pc only, never halted (target remote :{port})");
    let (mut c, peer) = l.accept().map_err(|e| Fail::new("wire_error", format!("accept: {e}")))?;
    c.set_nodelay(true).ok();
    let mut s = g::Session::new(GdbCore1Ro { j: Some(j) }, "powerpc:common");
    if log {
        s.log = Some(Box::new(|m: &str| eprintln!("{m}")));
    }
    let served = s.serve(&mut c).map_err(|e| Fail::new("wire_error", format!("gdb connection: {e}")));
    ctx.put("peer", peer.to_string());
    ctx.put("port", port);
    ctx.put("cores", 1);
    ctx.put("cpu", 1);
    ctx.put("read_only", true);
    served
}

/// A gdbserver that can't serve what was asked: it still listens, for --wait-s (10 s by default; 0 doesn't listen), so
/// the gdb started next gets the reason as an error reply to its first question rather than a connect time-out; then
/// it fails with the same reason
fn gdb_refuse(ctx: &mut Ctx, port: u16, log: bool, why: String) -> Result<(), Fail> {
    use dory_probe::gdb_rsp as g;
    let wait = ctx.float_or("--wait-s", 10.0);
    if wait > 0.0 {
        let l = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| Fail::usage(format!("127.0.0.1:{port}: {e}")))?;
        let port = l.local_addr().map(|a| a.port()).unwrap_or(port);
        l.set_nonblocking(true).ok();
        eprintln!("dory: gdbserver on 127.0.0.1:{port}, refusing: {why} (gdb gets this; waiting {wait} s for it)");
        let t = Instant::now();
        let conn = loop {
            match l.accept() {
                Ok(c) => break Some(c),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && t.elapsed().as_secs_f64() < wait => crate::clock::sleep(Duration::from_millis(20)),
                Err(_) => break None,
            }
        };
        if let Some((mut c, peer)) = conn {
            c.set_nonblocking(false).ok();
            c.set_nodelay(true).ok();
            let mut s = g::Session::new(GdbCore1Ro { j: None }, "powerpc:common");
            s.refuse = Some(why.clone());
            if log {
                s.log = Some(Box::new(|m: &str| eprintln!("{m}")));
            }
            // gdb hangs up after the error, which ends the serve; either way it's the refusal that's reported
            let _ = s.serve(&mut c);
            ctx.put("peer", peer.to_string());
        }
        ctx.put("port", port);
    }
    Err(Fail::new("target_fault", why))
}

/// `e200 gdbserver`: GDB's remote protocol on 127.0.0.1:PORT for one connection. The cores are halted when gdb
/// connects; `detach` clears the breakpoints this session set and resumes them, `kill` clears them and leaves the
/// cores halted.
pub fn gdbserver(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::gdb_rsp::{self as g, Target as _};
    let port = ctx.num_or("--port", 3333);
    let Ok(port) = u16::try_from(port) else {
        return Err(Fail::usage(format!("--port {port}: 0 to 65535")));
    };
    let log = ctx.flag("--log");
    match ctx.num_or("--cpu", 0) {
        0 => {}
        1 if !ctx.flag("--allow-ncf42") => return gdbserver_core1_ro(ctx, port, log),
        1 => {}
        n => return Err(Fail::usage(format!("--cpu {n}: 0 or 1"))),
    }
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    let mpc5777c = id & 0x0FFF_FFFF == 0x0837_701D;
    let mut cores = if mpc5777c { 2 } else { 1 };
    // Core1 read-only unless --allow-ncf42 asks for a session that halts it too
    let mut c1_ro = mpc5777c && !ctx.flag("--allow-ncf42");
    if mpc5777c {
        // Core1 held in reset (the stock image never starts it) can't be halted: serve Core0 alone
        let (j1, c1_reset) = dory_probe::e200_multi::on_core(j, 1, |o| Ok(o.status()?.0 & e200::osr::RESET != 0))?;
        j = j1;
        if c1_reset {
            cores = 1;
            c1_ro = false;
            ctx.put("core1", "held in reset");
            ctx.note("Core1 is held in reset (OSR RESET), so only Core0 is served (thread 1)");
        } else if c1_ro {
            ctx.put("core1", "read-only");
        } else {
            j = ncf42_guard_j(ctx, j)?;
        }
    }
    // an MPC5777C: its code flash in gdb's memory map, so `load` programs it
    let c55 = if mpc5777c { crate::flash_c55::C55::named("mpc5777c").ok() } else { None };
    let l = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| Fail::usage(format!("127.0.0.1:{port}: {e}")))?;
    let port = l.local_addr().map(|a| a.port()).unwrap_or(port);
    // on stderr at once, so a script can wait for it (stdout is the result at the end)
    let what = match (cores, c1_ro) {
        (2, true) => "Core0 as thread 1, Core1 read-only as thread 2 (never halted)",
        (2, false) => "2 cores as threads 1 and 2",
        _ => "1 core",
    };
    eprintln!("dory: gdbserver on 127.0.0.1:{port}, {what} (target remote :{port})");
    let (mut c, peer) = l.accept().map_err(|e| Fail::new("wire_error", format!("accept: {e}")))?;
    c.set_nodelay(true).ok();
    let mut s = g::Session::new(GdbCores { j: Some(j), cores, c1_ro, breaks: vec![], watches: vec![], set_pc: [None, None], c55, erased: vec![], written: vec![], flashed: vec![] }, "powerpc:common");
    if log {
        s.log = Some(Box::new(|m: &str| eprintln!("{m}")));
    }
    let start = s.t.halt_all().map_err(|m| Fail::new("wire_error", format!("halting at the start: {m}")));
    let served = start.and_then(|()| s.serve(&mut c).map_err(|e| Fail::new("wire_error", format!("gdb connection: {e}"))));
    // whatever happened: our breakpoints off; a detach resumed (it answered OK), a kill or a dropped line leaves them
    let mut t = s.t;
    for a in t.breaks.clone() {
        let _ = dory_probe::gdb_rsp::Target::clear_break(&mut t, a);
    }
    ctx.put("peer", peer.to_string());
    ctx.put("port", port);
    ctx.put("cores", cores);
    if !t.flashed.is_empty() {
        ctx.put("flashed", t.flashed.clone());
    }
    served?;
    Ok(())
}

/// `e200 etpu regs`: the microengine's registers, each forced into the serviced channel's frame (chan_prm[AID + i])
/// and read back from SDM through the halted core; P[23:0] put back after (A1 `p = imm`). Engine halted inside a
/// thread (DS HAT) only: forced channel accesses in halt_idle are unspecified. The frame is found, not guessed (run 4
/// read the wrong one): P is stored first, then a nonce loaded into P and stored in slot AID + 20, and the frame
/// holding the nonce is the serviced one (the enabled channels' frames searched first, then every other
/// channel's: a disabled channel's thread can still be running). `--cpba` skips the search.
/// TB1R/TB2R read just before and after, as a check on TCR1/TCR2.
pub fn etpu_regs(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_etpu as et;
    let e = etpu_pick(ctx)?;
    let given = ctx.num("--cpba");
    let aid = ctx.num_or("--aid", 0x20);
    let n = et::DUMP.len() as u32;
    if aid + n + 1 > 128 {
        return Err(Fail::usage(format!("--aid {aid:#x}: the {} slots must fit below AID 0x80", n + 1)));
    }
    let (sdm, base) = if e.ir == et::IR_NSEDI { (et::SDM_C, 0xFFE0_0000u32) } else { (et::SDM_AB, 0xC3FC_0000u32) };
    // channel n's CnCR: +0x400 + 0x10n; engine 2's channels at +0x800 more
    let cncr0 = base + 0x400 + if e.src == 3 { 0x800 } else { 0 };
    attached(ctx, |ctx, o, id| {
        etpu_check(id)?;
        if !o.halted() {
            return Err(Fail::usage("regs: halt the core first (the SDM is read with the core's loads)"));
        }
        let tb = if e.src == 3 { base + 0x44 } else { base + 0x24 };
        let tb_before = o.read_words(tb, 2)?;
        let ns = crate::clock::unix_subsec_nanos();
        let nonce = 0xA5_0000 | ((ns >> 8) ^ tb_before[0]) & 0xFFFF;
        let st = etpu_on(o, e, |o| {
            let st = et::status(&mut o.j)?;
            if !st.halted || st.ds & et::ds::HAT == 0 {
                return Err(Fail::usage(format!("regs: the engine must be halted inside a thread (DS {:#010x}: {})", st.ds, et::ds_names(st.ds).join(" "))));
            }
            let (_, p_word) = et::DUMP[0];
            // DBR held for the forced words (G7706), DC put back after them all
            let dc0 = et::hold(&mut o.j)?;
            et::write(&mut o.j, et::reg::INST, p_word | aid)?;
            et::write(&mut o.j, et::reg::INST, et::a1_p(nonce))?;
            et::write(&mut o.j, et::reg::INST, p_word | (aid + n))?;
            for (i, (_, w)) in et::DUMP.iter().enumerate().skip(1) {
                et::write(&mut o.j, et::reg::INST, w | (aid + i as u32))?;
            }
            Ok((st, dc0))
        })?;
        let (st, dc0) = st;
        let tb_after = o.read_words(tb, 2)?;
        // the frame: given, or the enabled channel whose slot AID + 20 holds the nonce
        // each CnCR on its own: +0xC of every channel's 16 bytes is reserved, and a halted core's load from a
        // reserved word can machine-check it (P461, G9568)
        let cncr: Vec<u32> = (0..32u32).map(|c| o.read_words(cncr0 + 0x10 * c, 1).map(|w| w[0])).collect::<Result<_, _>>()?;
        let cpba = match given {
            Some(c) => c,
            None => {
                let mut seen = vec![];
                let mut found = None;
                // the enabled channels first; then the rest, since a disabled channel's thread can still be the one
                // running (P104's WMO 1 trial, run 7)
                let mut order: Vec<(usize, &u32)> = cncr.iter().enumerate().filter(|(_, cr)| *cr >> 28 & 3 != 0).collect();
                order.extend(cncr.iter().enumerate().filter(|(_, cr)| *cr >> 28 & 3 == 0));
                for (ch, cr) in order {
                    let c = cr & 0x7FF;
                    if seen.contains(&c) {
                        continue;
                    }
                    seen.push(c);
                    if let Ok(w) = o.read_words(sdm + c * 8 + (aid + n) * 4, 1) {
                        if w[0] & 0xFF_FFFF == nonce {
                            found = Some((ch, c));
                            break;
                        }
                    }
                }
                match found {
                    Some((_, c)) => c,
                    None => {
                        // P is the nonce now: back to what the frame-less read can't give, so DC only (the engine
                        // stays halted); P's old value is lost with the frame
                        let _ = etpu_on(o, e, |o| Ok(et::write(&mut o.j, et::reg::DC, dc0)?));
                        return Err(Fail::new("target_fault", format!("the nonce {nonce:#08x} isn't in any channel's frame (CPBAs {}); P holds it now", seen.iter().map(|c| format!("{c:#x}")).collect::<Vec<_>>().join(" "))).hint("give --cpba, the serviced channel's"))
                    }
                }
            }
        };
        let slot0 = sdm + cpba * 8 + aid * 4;
        let words = o.read_words(slot0, n as usize + 1)?;
        if words[n as usize] & 0xFF_FFFF != nonce {
            // the slots aren't the ones the forced stores wrote (a --cpba that isn't the thread's frame), so they
            // hold somebody's parameters, not the registers: no table. As when no frame has the nonce, P keeps it and
            // only DC goes back (the engine stays halted)
            let _ = etpu_on(o, e, |o| Ok(et::write(&mut o.j, et::reg::DC, dc0)?));
            ctx.put("cpba", format!("{cpba:#x}"));
            ctx.put("nonce", format!("{nonce:#08x}"));
            ctx.put("words", words.iter().map(|w| hex(*w)).collect::<Vec<_>>());
            ctx.put("cncr", cncr.iter().map(|w| hex(*w)).collect::<Vec<_>>());
            return Err(Fail::new(
                "target_fault",
                format!(
                    "the nonce slot at CPBA {cpba:#x} reads {:#010x}, not {nonce:#08x}: that isn't the halted thread's frame (or the stores didn't land), so its words aren't the registers; P holds the nonce now",
                    words[n as usize]
                ),
            )
            .hint(if given.is_some() { "leave --cpba out: the frame is found by the nonce" } else { "a second try, with the engine still halted" }));
        }
        let p0 = words[0] & 0xFF_FFFF;
        let after = etpu_on(o, e, |o| {
            et::hold(&mut o.j)?;
            et::write(&mut o.j, et::reg::INST, et::a1_p(p0))?;
            et::write(&mut o.j, et::reg::DC, dc0)?;
            Ok(et::status(&mut o.j)?)
        })?;
        let chan = words[17] & 0x1F;
        let chan_cpba = cncr[chan as usize] & 0x7FF;
        ctx.say(format!(
            "{}: frame CPBA {cpba:#x}{} (channel {chan}'s CnCR CPBA {chan_cpba:#x}{}), slots AID {aid:#x}.. at {slot0:#010x}; P[23:0] put back",
            e.name,
            if given.is_some() { " as given" } else { ", found by the nonce" },
            if chan_cpba == cpba { "" } else { ": NOT the frame used" }
        ));
        let mut m = serde_json::Map::new();
        for ((name, _), w) in et::DUMP.iter().zip(&words) {
            ctx.say(format!("{name:12} {:#08x}{}", w & 0xFF_FFFF, if w >> 24 != 0 { format!("   (word {w:#010x})") } else { String::new() }));
            m.insert(name.to_string(), json!(format!("{:#08x}", w & 0xFF_FFFF)));
        }
        ctx.say(format!("TB1R {:#08x} --> {:#08x}, TB2R {:#08x} --> {:#08x} (bus, before and after)", tb_before[0], tb_after[0], tb_before[1], tb_after[1]));
        ctx.say(format!("CFSR {:#010x} before, {:#010x} after (flags should be untouched)", st.cfsr, after.cfsr));
        ctx.put("regs", m);
        ctx.put("cpba", format!("{cpba:#x}"));
        ctx.put("cpba_given", given.is_some());
        ctx.put("chan_cncr_cpba", format!("{chan_cpba:#x}"));
        ctx.put("cncr", cncr.iter().map(|w| hex(*w)).collect::<Vec<_>>());
        ctx.put("nonce", format!("{nonce:#08x}"));
        ctx.put("nonce_ok", true);
        ctx.put("words", words.iter().map(|w| hex(*w)).collect::<Vec<_>>());
        ctx.put("slot0", hex(slot0));
        ctx.put("tb_before", tb_before.iter().map(|w| hex(*w)).collect::<Vec<_>>());
        ctx.put("tb_after", tb_after.iter().map(|w| hex(*w)).collect::<Vec<_>>());
        ctx.put("cfsr_before", hex(st.cfsr));
        ctx.put("cfsr_after", hex(after.cfsr));
        ctx.put("mpc", hex(after.mpc));
        ctx.put("ds_after", hex(after.ds));
        Ok(())
    })
}

/// `e200 top`: an MPC5777C's two cores and eTPU engine A sampled together, nothing halted. Each sample reads
/// Core0's and Core1's PC FIFO (the newest branch target, as `profile`) and, over Core0's Nexus, ETPU_AB's
/// engine-1 channel service status: CSSR (the channel being serviced), CPSSR (channels waiting) and IDLER. The
/// eTPU's microPC reads 0 unless the engine is halted (etpu-nexus.md), so the channel stands in for it.
pub fn top(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    use std::collections::BTreeMap;
    const CPSSR: u32 = 0xC3FC_0280;
    const CSSR: u32 = 0xC3FC_0290;
    const IDLER: u32 = 0xC3FC_0068;
    let n = ctx.num_or("--samples", 200) as usize;
    let gap = Duration::from_millis(ctx.num_or("--gap-ms", 2) as u64);
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("top: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let word = |o: &mut Once<&mut J>, a: u32| o.nexus_read_words(a, 1, dory_probe::e200_nexus::Size::Word).map(|w| w[0]);
    let mut pcs: [BTreeMap<u32, usize>; 2] = Default::default();
    let mut halted = [0usize; 2];
    // a core held in reset still answers its OnCE, but its PC FIFO is whatever it held before (a stale target)
    let mut in_reset = [0usize; 2];
    let mut c1_err: Option<String> = None;
    let (mut serviced, mut pending): (BTreeMap<String, usize>, BTreeMap<u32, usize>) = Default::default();
    let mut etpu_err: Option<String> = None;
    let mut idle: Vec<u32> = vec![];
    let t = Instant::now();
    let mut reads = 0;
    // G9539: eTPU A's words only when SIU_HLT1.ETPUA is clear (stock sets it): a halted eTPU bus-errors a read
    let h = hlt1_now(&mut j)?;
    let with_etpu = h & etpu_hlt_bit("a").0 == 0;
    if !with_etpu {
        etpu_err = Some(format!("halted by SIU_HLT1 ({h:#010x}, ETPUA set)"));
    }
    // the probe's own loop (as `profile`'s, G8364): both FIFOs and the eTPU words in one script pass each
    let mut looped: Option<String> = None;
    if !ctx.flag("--host-loop") {
        let gap_us = gap.as_micros().min(u32::MAX as u128) as u32;
        match on_core(&mut j, 0, |o| Ok(watch::top_engine(o, n as u32, gap_us, with_etpu))) {
            Ok((_, Some(Ok(passes)))) => {
                for p in &passes {
                    for cpu in 0..2 {
                        if p.osr[cpu].0 & e200::osr::RESET != 0 {
                            in_reset[cpu] += 1;
                        } else {
                            *pcs[cpu].entry(p.fifo[cpu][7]).or_insert(0) += 1;
                            halted[cpu] += p.osr[cpu].debug() as usize;
                        }
                    }
                    match &p.etpu {
                        Some(Ok([ss, ps, idl])) => {
                            let k = if *ss == 0 { "idle".to_string() } else { (0..32).filter(|b| ss >> b & 1 != 0).map(|b| format!("ch{b}")).collect::<Vec<_>>().join("+") };
                            *serviced.entry(k).or_insert(0) += 1;
                            for b in (0..32).filter(|b| ps >> b & 1 != 0) {
                                *pending.entry(b).or_insert(0) += 1;
                            }
                            idle.push(*idl);
                        }
                        Some(Err(m)) => etpu_err = etpu_err.or(Some(m.clone())),
                        None => {}
                    }
                }
                reads = passes.len();
                looped = Some(format!("looped on the probe ({:.0} us a pass)", 1e6 * t.elapsed().as_secs_f64() / n.max(1) as f64));
            }
            Ok((_, Some(Err(m)))) => ctx.note(format!("the probe's top loop failed ({m}); the host loop instead")),
            Ok((_, None)) => {}
            Err(m) => ctx.note(format!("the probe's top loop failed ({m}); the host loop instead")),
        }
    }
    for _ in 0..if looped.is_some() { 0 } else { n } {
        if dory_probe::interrupt::hit() {
            break;
        }
        let (_, (f0, d0, e)) = on_core(&mut j, 0, |o| {
            let f = watch::pcfifo(o)?;
            let d = (o.last_osr.debug(), o.last_osr.0 & e200::osr::RESET != 0);
            let e = with_etpu.then(|| (|| -> Result<(u32, u32, u32), Error> { Ok((word(o, CSSR)?, word(o, CPSSR)?, word(o, IDLER)?)) })());
            Ok((f[7], d, e))
        })?;
        if d0.1 {
            in_reset[0] += 1;
        } else {
            *pcs[0].entry(f0).or_insert(0) += 1;
            halted[0] += d0.0 as usize;
        }
        match e {
            None => {}
            Some(Ok((ss, ps, idl))) => {
                let k = if ss == 0 { "idle".to_string() } else { (0..32).filter(|b| ss >> b & 1 != 0).map(|b| format!("ch{b}")).collect::<Vec<_>>().join("+") };
                *serviced.entry(k).or_insert(0) += 1;
                for b in (0..32).filter(|b| ps >> b & 1 != 0) {
                    *pending.entry(b).or_insert(0) += 1;
                }
                idle.push(idl);
            }
            Some(Err(m)) => etpu_err = etpu_err.or(Some(m.to_string())),
        }
        if c1_err.is_none() {
            match on_core(&mut j, 1, |o| Ok((watch::pcfifo(o)?[7], o.last_osr.debug(), o.last_osr.0 & e200::osr::RESET != 0))) {
                Ok((_, (_, _, true))) => in_reset[1] += 1,
                Ok((_, (f1, d1, false))) => {
                    *pcs[1].entry(f1).or_insert(0) += 1;
                    halted[1] += d1 as usize;
                }
                Err(m) => c1_err = Some(m.to_string()),
            }
        }
        reads += 1;
        if !gap.is_zero() {
            crate::clock::sleep(gap);
        }
    }
    let secs = t.elapsed().as_secs_f64();
    let sorted = |m: &BTreeMap<u32, usize>| {
        let mut v: Vec<(u32, usize)> = m.iter().map(|(a, c)| (*a, *c)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    };
    ctx.say(format!("{reads} samples in {secs:.2} s, {}, nothing halted for them", looped.as_deref().unwrap_or("looped on the host")));
    ctx.put("loop", if looped.is_some() { "probe" } else { "host" });
    let mut cores = vec![];
    for (cpu, m) in pcs.iter().enumerate() {
        let v = sorted(m);
        let got: usize = v.iter().map(|x| x.1).sum();
        if cpu == 1 {
            if let Some(e) = &c1_err {
                ctx.say(format!("Core1: no PC FIFO ({e}){}", if got > 0 { format!(", after {got} reads") } else { String::new() }));
            }
        }
        if in_reset[cpu] > 0 {
            ctx.say(format!("Core{cpu}: held in reset (OSR RESET) in {} reads; its PC FIFO is left from before, so those aren't counted", in_reset[cpu]));
        }
        if got > 0 {
            ctx.say(format!("Core{cpu} (latest branch target):"));
            for (a, c) in v.iter().take(10) {
                ctx.say(format!("  {a:#010x} {c:>6}  {:5.1}%  {}", 100.0 * *c as f64 / got as f64, region_by(id, *a)));
            }
            if halted[cpu] > 0 {
                ctx.note(format!("Core{cpu}: {} reads found it in debug mode (halted by something else)", halted[cpu]));
            }
        }
        cores.push(json!({"cpu": cpu, "reads": got, "halted_reads": halted[cpu], "reset_reads": in_reset[cpu], "error": if cpu == 1 { c1_err.clone() } else { None },
            "targets": v.iter().map(|(a, c)| json!({"target": hex(*a), "count": c, "region": region_by(id, *a)})).collect::<Vec<_>>()}));
    }
    let got: usize = serviced.values().sum();
    if got > 0 {
        let mut v: Vec<(&String, &usize)> = serviced.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        ctx.say("eTPU engine A (CSSR, the channel in service; its microPC can't be read while it runs):");
        for (k, c) in v.iter().take(10) {
            ctx.say(format!("  {k:<10} {c:>6}  {:5.1}%", 100.0 * **c as f64 / got as f64));
        }
        if let (Some(a), Some(b)) = (idle.first(), idle.last()) {
            ctx.say(format!("  IDLER {a:#010x} --> {b:#010x}"));
        }
    }
    if let Some(e) = &etpu_err {
        ctx.say(format!("eTPU engine A: not read ({e})"));
    }
    ctx.put("samples", reads);
    ctx.put("seconds", secs);
    ctx.put("cores", cores);
    ctx.put("etpu_a", json!({"reads": got, "error": etpu_err, "serviced": serviced, "pending": pending.iter().map(|(b, c)| (format!("ch{b}"), *c)).collect::<BTreeMap<_, _>>(),
        "idler_first": idle.first().map(|w| hex(*w)), "idler_last": idle.last().map(|w| hex(*w))}));
    Ok(())
}

/// One eTPU engine's registers as `etpu profile` reads them over Core0's Nexus: CSSR (the channel in service, a bit
/// each), CPSSR (channels waiting) and channel 0's CnCR (the rest 16 bytes apart). Engine B's are ETPU_AB's second
/// set (CSSR_B right after CSSR_A, its channels at CHAN[64], NXP's etpu_struct.h); eTPU_C is P116's ETPU_C at
/// 0xFFE0_0000, laid out as ETPU_AB's engine 1.
const ETPU_PROFILE: [(&str, &str, u32, u32, u32); 3] = [
    ("a", "eTPU_A", 0xC3FC_0290, 0xC3FC_0280, 0xC3FC_0400),
    ("b", "eTPU_B", 0xC3FC_0294, 0xC3FC_0284, 0xC3FC_0800),
    ("c", "eTPU_C", 0xFFE0_0290, 0xFFE0_0280, 0xFFE0_0400),
];

/// `e200 etpu params CH` (G8866): a running channel's parameter frame from SDM over Core0's Nexus, nothing halted. The
/// CnCR first (CPBA, CFS), then the frame at SDM + CPBA * 8, then the CnCR again: a channel moved to another frame or
/// function between them is said so
/// `e200 results [PROBE]` (G8874, H's list 35 ask): a probe's results block at RES read over Core0's Nexus with
/// nothing halted, each slot named from the probe's `#@ n | name |` lines; with --count, read again and a line for
/// each slot that moves
pub fn results(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_nexus::Size;
    use dory_probe::e200_results as rr;
    let slots = match ctx.get("PROBE").map(str::to_string) {
        Some(p) => {
            let s = rr::parse(&ctx.read_text(&p)?);
            if s.count.is_none() {
                return Err(Fail::usage(format!("results: {p} has no `#@ n | name |` or `#@slots` lines")));
            }
            s
        }
        None => rr::Slots::default(),
    };
    let at = ctx.num("--at").unwrap_or(rr::RES);
    if at & 3 != 0 {
        return Err(Fail::usage(format!("results: --at {at:#x} isn't word aligned")));
    }
    let n = ctx.num("--slots").or(slots.count).unwrap_or(rr::DEFAULT_SLOTS).clamp(1, 4096);
    let count = ctx.num("--count").unwrap_or(1).clamp(1, 100_000);
    let every = Duration::from_millis(ctx.num("--every").unwrap_or(100) as u64);
    let all = ctx.flag("--all");
    let mut j = engine(ctx)?;
    let _ctrl_c = dory_probe::interrupt::arm();
    let t0 = Instant::now();
    let (_, (reads, halted)) = on_core(&mut j, 0, |o| {
        let mut reads: Vec<(f64, Vec<u32>)> = vec![];
        for i in 0..count {
            if i > 0 {
                if dory_probe::interrupt::hit() {
                    break;
                }
                if !every.is_zero() {
                    crate::clock::sleep(every);
                }
            }
            let w = o.nexus_read_words(at, 4 + n as usize, Size::Word)?;
            reads.push((t0.elapsed().as_secs_f64(), w));
        }
        let halted = o.status().map(|s| s.debug()).unwrap_or(false);
        Ok((reads, halted))
    })
    .map_err(|e| Fail::new("target_fault", format!("results: {e} (an SRAM block not written since power-up reads as an ECC error: has the probe run?)")))?;
    let (first, last) = (&reads[0].1, &reads[reads.len() - 1].1);
    let (magic, id, status, spare) = rr::header(first);
    ctx.say(format!("results at {at:#010x}, {n} slots, over Core0's Nexus, nothing halted for it (Core0 {})", if halted { "halted already" } else { "running" }));
    ctx.say(format!(
        "{}, probe {id:#x}, status {status}{}, spare {spare:#x}",
        if magic { "magic 0x48373737".to_string() } else { format!("no magic ({:#010x}): not a probe's block, or not written yet", first[0]) },
        if status == 1 { " (done)" } else { "" }
    ));
    let name = |i: u32| slots.name(i);
    let mut hidden = 0;
    for i in 0..n {
        let v = first[4 + i as usize];
        let nm = name(i);
        if nm.is_none() && v == 0 && !all {
            hidden += 1;
            continue;
        }
        ctx.say(format!("  {i:>4}  {v:#010x} {v:>11}  {}", nm.unwrap_or_default()));
    }
    if hidden > 0 {
        ctx.say(format!("({hidden} unnamed slots read 0, not shown: --all shows them)"));
    }
    let mut changes = vec![];
    if reads.len() > 1 {
        let label = |k: usize| match k {
            0 => "magic".to_string(),
            1 => "probe id".to_string(),
            2 => "status".to_string(),
            3 => "spare".to_string(),
            _ => format!("slot {}{}", k - 4, name((k - 4) as u32).map(|x| format!(" {x}")).unwrap_or_default()),
        };
        for w in reads.windows(2) {
            let (ms, a, b) = (w[1].0 * 1000.0, &w[0].1, &w[1].1);
            for k in 0..a.len() {
                if a[k] != b[k] {
                    ctx.say(format!("  {ms:>9.3} ms  {} {:#x} -> {:#x}", label(k), a[k], b[k]));
                    changes.push(json!({"ms": (ms * 1000.0).round() / 1000.0, "word": k, "what": label(k), "from": hex(a[k]), "to": hex(b[k])}));
                }
            }
        }
        let span = reads[reads.len() - 1].0 - reads[0].0;
        ctx.say(format!("{} reads in {:.1} ms ({:.0} us apart), {} changes", reads.len(), span * 1000.0, span * 1e6 / (reads.len() - 1) as f64, changes.len()));
    }
    let (_, _, st_last, _) = rr::header(last);
    ctx.put("at", hex(at));
    ctx.put("magic", magic);
    ctx.put("probe", hex(id));
    ctx.put("status", st_last);
    ctx.put("slots", (0..n).map(|i| json!({"slot": i, "name": name(i), "value": last[4 + i as usize]})).collect::<Vec<_>>());
    ctx.put("reads", reads.len());
    ctx.put("changes", changes);
    Ok(())
}

/// `e200 etpu set` (G9165): named parameters of a running channel written over Core0's Nexus, read back. For m77-etpu's
/// registered runs; nothing halted
pub fn etpu_set(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_etpu_params as ep;
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_nexus::Size;
    let ch = ctx.num("CH").ok_or_else(|| Fail::usage("set: CH, a channel 0-31"))?;
    if ch > 31 {
        return Err(Fail::usage(format!("set: channel {ch}: 0-31")));
    }
    let k = ctx.get("--engine").unwrap_or("a").to_string();
    let e = ETPU_PROFILE.iter().find(|e| e.0 == k).ok_or_else(|| Fail::usage(format!("--engine {k}: a, b or c")))?;
    let sdm = if k == "c" { dory_probe::e200_etpu::SDM_C } else { dory_probe::e200_etpu::SDM_AB };
    let mut f = ep::Funcs::default();
    for p in ctx.all("--names").iter().map(|s| s.to_string()).collect::<Vec<_>>() {
        let t = ctx.read_text(&p)?;
        f.add(&t);
    }
    for q in ctx.all("--param").iter().map(|s| s.to_string()).collect::<Vec<_>>() {
        f.add_inline(&q).map_err(Fail::usage)?;
    }
    for q in ctx.all("--global").iter().map(|s| s.to_string()).collect::<Vec<_>>() {
        f.add_globals_inline(&q).map_err(Fail::usage)?;
    }
    if f.names.is_empty() && f.globals.is_empty() {
        return Err(Fail::usage("set: the parameters go by name: give the function's etpu_<fn>_auto.h with --names, or name them with --param"));
    }
    let mut sets = vec![];
    for s in ctx.req("SETS").split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (n, v) = s.split_once('=').ok_or_else(|| Fail::usage(format!("set: {s}: NAME=VALUE")))?;
        let v = crate::cli::num(v.trim()).map_err(|m| Fail::usage(format!("set: {s}: {m}")))?;
        sets.push((n.trim().to_ascii_uppercase(), v));
    }
    if sets.is_empty() {
        return Err(Fail::usage("set: NAME=VALUE[,NAME=VALUE...]"));
    }
    let cncr_at = e.4 + 0x10 * ch;
    let dry = ctx.flag("--dry-run");
    let restore = ctx.flag("--restore");
    if dry && restore {
        return Err(Fail::usage("--dry-run writes nothing, so there is nothing to --restore"));
    }
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("set: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let (_, r) = on_core(&mut j, 0, |o| {
        let r = (|| -> Result<_, Fail> {
            let fail = |a: u32, err: dory_probe::dap::Error| Fail::new("target_fault", format!("set: an access at {a:#010x} failed ({err}): the eTPU off, or an MPU table"));
            let c0 = o.nexus_read_words(cncr_at, 1, Size::Word).map_err(|x| fail(cncr_at, x))?[0];
            let cpba = c0 & 0x7FF;
            let cfs = c0 >> 16 & 0x1F;
            let fname = f.names.get(&cfs).cloned();
            let ps = fname.as_ref().and_then(|n| f.params.get(n)).cloned().unwrap_or_default();
            let at = sdm + cpba * 8;
            // every name checked before anything is written
            let mut plan = vec![];
            for (n, v) in &sets {
                let (p, base) = if let Some(p) = ps.iter().find(|p| p.name == *n) {
                    (p.clone(), at)
                } else if let Some(p) = f.globals.iter().find(|p| p.name == *n) {
                    (p.clone(), sdm)
                } else {
                    return Err(Fail::usage(match fname.as_deref() {
                        Some(f) => format!("set: {n}: not one of {f}'s parameters or a global in --names"),
                        None => format!("set: {n}: ch{ch} runs function {cfs}, which no header in --names (or --param) has (another engine?), and it isn't a global"),
                    }));
                };
                let t = ep::set_target(base, &p, *v).map_err(|m| Fail::usage(format!("set: {m}")))?;
                plan.push((p, base, *v, t));
            }
            let mut done = vec![];
            let mut planned = vec![];
            for (p, base, v, t) in plan {
                let word = base + p.offset / 4 * 4;
                let was = o.nexus_read_words(word, 1, Size::Word).map_err(|x| fail(word, x))?[0];
                if dry {
                    // --dry-run (G9170): what would go where, from the frame as it reads now; nothing written
                    planned.push((p, v, (was & t.mask) >> t.mask.trailing_zeros(), t));
                    continue;
                }
                if t.bytes == 4 {
                    o.nexus_write_words(t.addr, &[t.rwd], Size::Word).map_err(|x| fail(t.addr, x))?;
                } else {
                    o.nexus_sub_raw(t.addr, t.bytes, Some(t.rwd)).map_err(|x| fail(t.addr, x))?;
                }
                let now = o.nexus_read_words(word, 1, Size::Word).map_err(|x| fail(word, x))?[0];
                let sh = t.mask.trailing_zeros();
                done.push((p, v, (was & t.mask) >> sh, (now & t.mask) >> sh, was & !t.mask, now & !t.mask, t.addr, None, base, t.mask));
            }
            // --restore (G9175, G9204): every write in first, so several parameters are in place together, the words read
            // with all of them in; then each old value written back the same way, last first, and read again
            let mut all_in = vec![];
            if restore {
                let mut words: Vec<u32> = done.iter().map(|d| d.8 + d.0.offset / 4 * 4).collect();
                words.sort_unstable();
                words.dedup();
                for w in words {
                    all_in.push((w, o.nexus_read_words(w, 1, Size::Word).map_err(|x| fail(w, x))?[0]));
                }
                for d in done.iter_mut().rev() {
                    let (p, base, mask) = (&d.0, d.8, d.9);
                    let word = base + p.offset / 4 * 4;
                    let r = ep::set_target(base, p, d.2).map_err(|m| Fail::usage(format!("set: {m}")))?;
                    if r.bytes == 4 {
                        o.nexus_write_words(r.addr, &[r.rwd], Size::Word).map_err(|x| fail(r.addr, x))?;
                    } else {
                        o.nexus_sub_raw(r.addr, r.bytes, Some(r.rwd)).map_err(|x| fail(r.addr, x))?;
                    }
                    let w2 = o.nexus_read_words(word, 1, Size::Word).map_err(|x| fail(word, x))?[0];
                    d.7 = Some(((w2 & mask) >> mask.trailing_zeros(), w2 & !mask));
                }
            }
            let c1 = o.nexus_read_words(cncr_at, 1, Size::Word).map_err(|x| fail(cncr_at, x))?[0];
            Ok((c0, c1, cfs, fname, at, done, planned, all_in))
        })();
        Ok(r)
    })?;
    let (c0, c1, cfs, fname, at, done, planned, all_in) = r?;
    ctx.say(format!("{} ch{ch}: CnCR {c0:#010x}, CFS {cfs}{}, frame at {at:#010x}; over Core0's Nexus, nothing halted", e.1, fname.as_ref().map(|n| format!(" {n}")).unwrap_or_default()));
    if dry {
        let mut out = vec![];
        for (p, v, was, t) in &planned {
            let how = match t.bytes {
                4 if t.mask == 0x00FF_FFFF => "a 32-bit write through PSE (top byte not written)",
                4 => "a 32-bit write",
                2 => "a 16-bit Nexus write",
                _ => "an 8-bit Nexus write",
            };
            ctx.say(format!("  {:<32} +{:#04x} {:2}  {was:#x} --> {v:#x}: {how} at {:#010x}, RWD {:#010x}, the word's bytes {:#010x}", p.name, p.offset, p.bits, t.addr, t.rwd, t.mask));
            out.push(json!({"name": p.name, "offset": p.offset, "bits": p.bits, "now": was, "value": v, "at": hex(t.addr), "rwd": hex(t.rwd), "bytes": t.bytes, "mask": hex(t.mask)}));
        }
        ctx.say("(--dry-run: nothing written)");
        ctx.put("dry_run", out);
        return Ok(());
    }
    let mut out = vec![];
    for (p, v, was, now, rest0, rest1, to, back, _, _) in &done {
        let same = now == v;
        ctx.say(format!("  {:<32} +{:#04x} {:2}  {was:#x} --> {v:#x}, reads {now:#x}{}", p.name, p.offset, p.bits, if same { "" } else { " (not what was written: the eTPU may have written it since)" }));
        if rest0 != rest1 {
            ctx.say(format!("    the rest of the word moved too ({rest0:#010x} --> {rest1:#010x}): another parameter the eTPU updates"));
        }
        if !same {
            ctx.findings.push(format!("{} read back {now:#x} after writing {v:#x}", p.name));
        }
        let mut j = json!({"name": p.name, "offset": p.offset, "bits": p.bits, "was": was, "written": v, "reads": now, "at": hex(*to)});
        if let Some((b, rest2)) = back {
            let ok = b == was;
            ctx.say(format!("    restored {was:#x}, reads {b:#x}{}", if ok { "" } else { " (not the old value)" }));
            if rest2 != rest0 {
                ctx.say(format!("    the rest of the word reads {rest2:#010x} after the restore (was {rest0:#010x})"));
            }
            if !ok {
                ctx.findings.push(format!("{} read {b:#x} after restoring {was:#x}", p.name));
            }
            j["restored"] = json!(b);
        }
        out.push(j);
    }
    for (w, x) in &all_in {
        ctx.say(format!("  with every write in, {w:#010x} read {x:#010x} (before the restores)"));
    }
    if !all_in.is_empty() {
        ctx.put("all_in", all_in.iter().map(|(w, x)| json!({"at": hex(*w), "reads": hex(*x)})).collect::<Vec<_>>());
    }
    if c1 != c0 {
        ctx.say(format!("the CnCR changed during the writes ({c0:#010x} --> {c1:#010x})"));
        ctx.findings.push(format!("ch{ch} CnCR changed during the writes"));
    }
    ctx.put("set", out);
    Ok(())
}

/// SIU_HLT1: halt requests to the modules (MPC5777CRM Rev. 8 §8.2.38)
const SIU_HLT1: u32 = 0xC3F9_09A4;

/// The SIU_HLT1 bit that halts an `ETPU_PROFILE` engine: ETPUA for A and B, ETPUC for C (and REACM2, RM §38.1)
fn etpu_hlt_bit(engine: &str) -> (u32, &'static str) {
    if engine == "c" {
        (0x0800_0000, "ETPUC")
    } else {
        (0x0400_0000, "ETPUA")
    }
}

/// G9539: SIU_HLT1 over Core0's Nexus, read before any eTPU word. A halted eTPU bus-errors a Nexus read (EC50) and
/// machine-checks a core load (G7605), so where its bit is set Dory doesn't read it at all
fn hlt1_now(j: &mut J) -> Result<u32, Fail> {
    let (_, h) = dory_probe::e200_multi::on_core(j, 0, |o| o.nexus_read_words(SIU_HLT1, 1, dory_probe::e200_nexus::Size::Word).map(|w| w[0]))?;
    Ok(h)
}

/// "; left out ...: CSE" for a model that had blocks taken out (`e200_audit::NEVER_5777C`, G9564), else nothing
fn left_out(m: &dory_probe::e200_audit::Model) -> String {
    if m.never.is_empty() {
        String::new()
    } else {
        format!("; left out, never read on this part (G4, G9564, G9840): {}", m.never.keys().cloned().collect::<Vec<_>>().join(" "))
    }
}

pub fn etpu_params(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_etpu_params as ep;
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_nexus::Size;
    let ch = ctx.num("CH").ok_or_else(|| Fail::usage("params: CH, a channel 0-31"))?;
    if ch > 31 {
        return Err(Fail::usage(format!("params: channel {ch}: 0-31")));
    }
    let k = ctx.get("--engine").unwrap_or("a").to_string();
    let e = ETPU_PROFILE.iter().find(|e| e.0 == k).ok_or_else(|| Fail::usage(format!("--engine {k}: a, b or c")))?;
    let sdm = if k == "c" { dory_probe::e200_etpu::SDM_C } else { dory_probe::e200_etpu::SDM_AB };
    let mut f = ep::Funcs::default();
    for p in ctx.all("--names").iter().map(|s| s.to_string()).collect::<Vec<_>>() {
        let t = ctx.read_text(&p)?;
        let before = f.params.len() + f.names.len();
        f.add(&t);
        if f.params.len() + f.names.len() == before {
            return Err(Fail::usage(format!("--names {p}: no FS_ETPU_<FN>_FUNCTION_NUMBER or parameter offsets in it")));
        }
    }
    if let Some(m) = etpu_map(ctx)? {
        // G9665: ETEC's .map names the frame and globals itself, signed fields included
        f.add_map(&m);
    }
    for q in ctx.all("--param").iter().map(|s| s.to_string()).collect::<Vec<_>>() {
        f.add_inline(&q).map_err(Fail::usage)?;
    }
    for q in ctx.all("--global").iter().map(|s| s.to_string()).collect::<Vec<_>>() {
        f.add_globals_inline(&q).map_err(Fail::usage)?;
    }
    let count = ctx.num("--count").unwrap_or(1).clamp(1, 10_000);
    let every = std::time::Duration::from_millis(ctx.num("--every").unwrap_or(100) as u64);
    let cncr_at = e.4 + 0x10 * ch;
    let want_globals = ctx.flag("--globals");
    let watch: Vec<String> = ctx.get("--watch").map(|w| w.split(',').map(|n| n.trim().to_ascii_uppercase()).filter(|n| !n.is_empty()).collect()).unwrap_or_default();
    if (want_globals || !watch.is_empty()) && f.names.is_empty() && f.globals.is_empty() {
        return Err(Fail::usage("params: --globals and --watch name parameters: give the headers with --names, or ETEC's .map with --map"));
    }
    let glen = f.globals.iter().map(|p| p.offset - p.offset % 4 + 4).max().unwrap_or(0);
    {
        // G9463 (m77-etpu, P285 against P280): a watch ~6 ms apart moved AN4907's post-sync edges. WS46 (G9406): at
        // 10 ms apart as often as unpaced. WS47 (G9410): one or two one-shot reads moved it in 3 of 4 boots, and a
        // watch of six SIU words (no SDM) in 2 of 4, none with no Dory command at all: so it isn't the SDM reads,
        // and no params read, one-shot or watched, is known to leave the eTPU's timing alone. Said once, here
        ctx.warn(format!(
            "an eTPU timing-sensitive function can move under this command, one-shot or --watch (G9463, G9406; WS47, G9410: AN4907 moved in 3 of 4 boots with one or two one-shot reads, 2 of 4 with SIU reads and no SDM at all, 0 of 4 with no Dory command){}",
            if watch.is_empty() { String::new() } else { format!("; this run --every {} ms", every.as_millis()) }
        ));
    }
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("params: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    // ETPUA halts eTPU A/B, ETPUC eTPU C and the Reaction Module (MPC5777CRM Rev. 8 §8.2.38); stock sets both, so on
    // stock every read here bus-errors (EC50, G9525): say so rather than leave a bare bus error
    let (hbit, hname) = etpu_hlt_bit(&k);
    let h = hlt1_now(&mut j)?;
    if h & hbit != 0 {
        return Err(Fail::new("target_fault", format!("params: eTPU halted by SIU_HLT1 ({h:#010x}, {hname} set; stock sets it): not read, as a read there bus-errors until the bit is clear (G9539), e.g. from `e200 reset --halt` before stock runs")));
    }
    let word = |o: &mut Once<&mut J>, a: u32, n: usize| {
        o.nexus_read_words(a, n, Size::Word).map_err(|err| match o.nexus_read_words(SIU_HLT1, 1, Size::Word).map(|w| w[0]) {
            Ok(h) if h & hbit != 0 => Fail::new("target_fault", format!("params: eTPU halted by SIU_HLT1 ({h:#010x}, {hname} set; stock sets it): a read at {a:#010x} bus-errors ({err}) until the bit is clear, e.g. from `e200 reset --halt` before stock runs")),
            _ => match o.nexus_read_words(sdm - 0x8000 + 0x120, 1, Size::Word).map(|w| w[0]) {
                // MESR DNCERR: an uncorrectable SDM word, so FCCU NCF 20 is set now (EC50b, G9526)
                Ok(m) if m & 0x8000 != 0 => Fail::new("target_fault", format!("params: a read at {a:#010x} failed ({err}) and MESR is {m:#010x}, DNCERR: an SDM word with bad ECC (never written since power-on?); FCCU NCF 20 PER_UCE is set now, and stays set until MESR is cleared (w1c 0x8000) and then `e200 safety --clear-ncf 20` (EC50b, G9526)")),
                _ => Fail::new("target_fault", format!("params: a read at {a:#010x} failed ({err}): the eTPU off (MDIS), or an MPU table")),
            },
        })
    };
    let t0 = Instant::now();
    let (_, r) = on_core(&mut j, 0, |o| {
        let r = (|| -> Result<_, Fail> {
            let c0 = word(o, cncr_at, 1)?[0];
            let cpba = c0 & 0x7FF;
            let cfs = c0 >> 16 & 0x1F;
            let fname = f.names.get(&cfs).cloned();
            let len = f.frame_len(fname.as_deref());
            let at = sdm + cpba * 8;
            let mut frames = vec![];
            let mut samples = vec![];
            if watch.is_empty() {
                for i in 0..count {
                    if i > 0 {
                        crate::clock::sleep(every);
                    }
                    frames.push(ep::bytes(&word(o, at, (len / 4) as usize)?));
                }
            } else {
                // --watch: only the words holding the named parameters (the channel's, else a global's), each
                // sample stamped from the first
                let ps = fname.as_ref().and_then(|n| f.params.get(n)).cloned().unwrap_or_default();
                let mut picks = vec![];
                for n in &watch {
                    if let Some(p) = ps.iter().find(|p| p.name == *n) {
                        picks.push((p.clone(), at));
                    } else if let Some(p) = f.globals.iter().find(|p| p.name == *n) {
                        picks.push((p.clone(), sdm));
                    } else {
                        return Err(Fail::usage(format!("--watch {n}: not one of {}'s parameters or a global in --names", fname.as_deref().unwrap_or("this channel"))));
                    }
                }
                frames.push(ep::bytes(&word(o, at, (len / 4) as usize)?));
                let t = Instant::now();
                for i in 0..count {
                    if i > 0 && !every.is_zero() {
                        crate::clock::sleep(every);
                    }
                    // each word once a sample, however many of the parameters share it
                    let mut got: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
                    let mut vs = vec![];
                    for (p, base) in &picks {
                        let a = base + p.offset / 4 * 4;
                        let w = match got.get(&a) {
                            Some(w) => *w,
                            None => {
                                let w = word(o, a, 1)?[0];
                                got.insert(a, w);
                                w
                            }
                        };
                        let q = ep::Param { offset: p.offset % 4, ..p.clone() };
                        vs.push(ep::value(&w.to_be_bytes(), &q).unwrap_or(0));
                    }
                    samples.push((t.elapsed().as_secs_f64(), vs));
                }
            }
            let gl = if want_globals && glen > 0 { ep::bytes(&word(o, sdm, (glen / 4) as usize)?) } else { vec![] };
            let c1 = word(o, cncr_at, 1)?[0];
            let halted = o.status().map(|s| s.debug()).unwrap_or(false);
            Ok((c0, c1, cpba, cfs, fname, at, frames, halted, gl, samples))
        })();
        Ok(r)
    })?;
    let (c0, c1, cpba, cfs, fname, at, frames, halted, gl, samples) = r?;
    let secs = t0.elapsed().as_secs_f64();
    ctx.say(format!(
        "{} ch{ch}: CnCR {c0:#010x}, CFS {cfs}{}, frame CPBA {cpba:#x} at {at:#010x} ({} bytes); over Core0's Nexus, nothing halted for it (Core0 {})",
        e.1,
        fname.as_ref().map(|n| format!(" {n}")).unwrap_or_else(|| if f.names.is_empty() { String::new() } else { " (not in --names)".into() }),
        frames[0].len(),
        if halted { "halted already" } else { "running" }
    ));
    if c1 != c0 {
        ctx.say(format!("the CnCR changed during the reads ({c0:#010x} --> {c1:#010x}): the frame may not be this channel's any more"));
        ctx.findings.push(format!("ch{ch} CnCR changed during the reads"));
    }
    let ps: Vec<ep::Param> = fname.as_ref().and_then(|n| f.params.get(n)).cloned().unwrap_or_default();
    let mut out = vec![];
    if ps.is_empty() {
        for (i, w) in frames[0].chunks(4).enumerate() {
            ctx.say(format!("  +{:#04x}  {:#010x}", 4 * i, u32::from_be_bytes([w[0], w[1], w[2], w[3]])));
        }
        if fname.is_none() {
            ctx.say(if f.names.is_empty() { "(raw words: --names with the function's etpu_<fn>_auto.h names them)".to_string() } else { format!("(raw words: no header in --names has function {cfs})") });
        }
    } else {
        // with the frame's words no named parameter touches, raw, in offset order (G9207: a /LEN or NUM_PARMS
        // past the last name)
        let mut lines = vec![];
        for p in &ps {
            let v = ep::value(&frames[0], p);
            let vs = v.map(|v| p.show(v)).unwrap_or_else(|| "past the frame".into());
            lines.push((p.offset, format!("  {:<32} +{:#04x} {:2}  {vs}", p.name, p.offset, p.bits)));
            let mut pj = json!({"name": p.name, "offset": p.offset, "bits": p.bits, "value": v});
            if p.signed {
                pj["signed"] = json!(true);
            }
            out.push(pj);
        }
        let mut raw = vec![];
        for (i, w) in frames[0].chunks(4).enumerate() {
            let (lo, hi) = (4 * i as u32, 4 * i as u32 + 4);
            if ps.iter().any(|p| p.offset < hi && p.offset + p.bits / 8 > lo) {
                continue;
            }
            let v = u32::from_be_bytes([w[0], w[1], w[2], w[3]]);
            lines.push((lo, format!("  {:<32} +{lo:#04x} 32  {v:#010x} (no name)", "")));
            raw.push(json!({"offset": lo, "value": v}));
        }
        lines.sort_by_key(|l| l.0);
        for (_, l) in lines {
            ctx.say(l);
        }
        if !raw.is_empty() {
            ctx.put("unnamed", raw);
        }
    }
    if !gl.is_empty() {
        ctx.say(format!("globals at {sdm:#010x} + offset ({} bytes):", gl.len()));
        let mut gs = vec![];
        for p in &f.globals {
            let v = ep::value(&gl, p);
            ctx.say(format!("  {:<40} +{:#04x} {:2}  {}", p.name, p.offset, p.bits, v.map(|v| p.show(v)).unwrap_or_default()));
            let mut pj = json!({"name": p.name, "offset": p.offset, "bits": p.bits, "value": v});
            if p.signed {
                pj["signed"] = json!(true);
            }
            gs.push(pj);
        }
        ctx.put("globals", gs);
    }
    if !samples.is_empty() {
        // a line for the first sample and each one after where a value moved
        let mut lines = vec![];
        let mut last: Option<&Vec<u32>> = None;
        for (t, vs) in &samples {
            if last != Some(vs) {
                let l = format!("  {:>9.3} ms  {}", t * 1000.0, watch.iter().zip(vs).map(|(n, v)| format!("{n} {v:#x}")).collect::<Vec<_>>().join("  "));
                ctx.say(&l);
                lines.push(json!({"ms": (t * 1e6).round() / 1000.0, "values": vs}));
            }
            last = Some(vs);
        }
        let span = samples.last().map(|s| s.0).unwrap_or(0.0);
        ctx.say(format!("{} samples in {:.1} ms ({:.0} us apart), {} with a change", samples.len(), span * 1000.0, if samples.len() > 1 { span * 1e6 / (samples.len() - 1) as f64 } else { 0.0 }, lines.len().saturating_sub(1)));
        ctx.put("watch", &watch);
        ctx.put("samples", lines);
        ctx.put("sample_count", samples.len());
    }
    if count > 1 && samples.is_empty() {
        let changed: Vec<String> = if ps.is_empty() {
            (0..frames[0].len() / 4)
                .filter_map(|i| {
                    let w = |fr: &Vec<u8>| u32::from_be_bytes(fr[4 * i..4 * i + 4].try_into().unwrap());
                    let n = frames.windows(2).filter(|x| w(&x[0]) != w(&x[1])).count();
                    (n > 0).then(|| format!("+{:#04x} {:#x} --> {:#x} ({n} changes)", 4 * i, w(&frames[0]), w(frames.last().unwrap())))
                })
                .collect()
        } else {
            ps.iter()
                .filter_map(|p| {
                    let n = frames.windows(2).filter(|x| ep::value(&x[0], p) != ep::value(&x[1], p)).count();
                    (n > 0).then(|| format!("{} {:#x} --> {:#x} ({n} changes)", p.name, ep::value(&frames[0], p).unwrap_or(0), ep::value(frames.last().unwrap(), p).unwrap_or(0)))
                })
                .collect()
        };
        ctx.say(format!("{count} reads in {secs:.2} s: {}", if changed.is_empty() { "nothing changed".to_string() } else { format!("{} changed", changed.len()) }));
        for c in &changed {
            ctx.say(format!("  {c}"));
        }
        ctx.put("changed", &changed);
    }
    ctx.put("cncr", hex(c0));
    ctx.put("cfs", cfs);
    ctx.put("function", fname);
    ctx.put("cpba", format!("{cpba:#x}"));
    ctx.put("frame_addr", hex(at));
    ctx.put("params", out);
    ctx.put("core_halted", halted);
    Ok(())
}

/// Function numbers to names: NXP's `*_auto.h` lines (`#define FS_ETPU_CRANK_FUNCTION_NUMBER  1`) or plain `1 CRANK`
/// lines; anything else is skipped
pub(crate) fn etpu_names(text: &str) -> std::collections::BTreeMap<u32, String> {
    let mut m = std::collections::BTreeMap::new();
    for l in text.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        let num = |t: &str| if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) { u32::from_str_radix(h, 16).ok() } else { t.parse().ok() };
        match w.as_slice() {
            ["#define", id, n, ..] if id.ends_with("_FUNCTION_NUMBER") => {
                if let Some(n) = num(n.trim_end_matches(['u', 'U'])) {
                    let name = id.trim_end_matches("_FUNCTION_NUMBER").trim_start_matches("FS_ETPU_").trim_start_matches("FS_");
                    m.insert(n, name.to_string());
                }
            }
            [n, name] => {
                if let Some(n) = num(n) {
                    m.insert(n, name.to_string());
                }
            }
            _ => {}
        }
    }
    m
}

/// `e200 etpu profile`: where each eTPU engine spends its time, sampled over Core0's Nexus with nothing halted (not the
/// eTPU, not the core). The microPC reads 0 while an engine runs (etpu-nexus.md run 1), so each sample is the channel
/// in service (CSSR), and the channel's function (CnCR CFS, read before and after) gives the name from `--names`.
pub fn etpu_profile(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_nexus::Size;
    use std::collections::BTreeMap;
    let want = ctx.get("--engine").unwrap_or("a,b,c").to_string();
    let mut engines = vec![];
    for k in want.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        let e = ETPU_PROFILE.iter().find(|e| e.0 == k).ok_or_else(|| Fail::usage(format!("--engine {k}: a, b or c (or a list: a,b,c)")))?;
        if !engines.contains(e) {
            engines.push(*e);
        }
    }
    let mut names = BTreeMap::new();
    for f in ctx.all("--names").iter().map(|s| s.to_string()).collect::<Vec<_>>() {
        let got = etpu_names(&ctx.read_text(&f)?);
        if got.is_empty() {
            return Err(Fail::usage(format!("--names {f}: no function numbers in it (`#define FS_ETPU_<NAME>_FUNCTION_NUMBER n` or `n NAME` lines)")));
        }
        names.extend(got);
    }
    let n = ctx.num_or("--samples", 1000).max(1) as usize;
    let gap = Duration::from_micros(ctx.num_or("--gap-us", 0) as u64);
    let burst = !ctx.flag("--no-burst");
    let host_loop = ctx.flag("--host-loop") || !burst;
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("etpu profile: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    // G9539: an engine its SIU_HLT1 bit halts isn't read at all (stock halts all three)
    let h = hlt1_now(&mut j)?;
    let mut halted = vec![];
    engines.retain(|e| {
        let (b, nm) = etpu_hlt_bit(e.0);
        let off = h & b != 0;
        if off {
            halted.push((e.1, nm));
        }
        !off
    });
    if !halted.is_empty() {
        ctx.put("halted", halted.iter().map(|(e, nm)| (e.to_string(), format!("SIU.HLT1.{nm}"))).collect::<BTreeMap<_, _>>());
        let m = format!("not read, halted by SIU_HLT1 ({h:#010x}): {}", halted.iter().map(|(e, nm)| format!("{e} ({nm})")).collect::<Vec<_>>().join(", "));
        if engines.is_empty() {
            return Err(Fail::new("target_fault", format!("etpu profile: every engine asked for is {m}; stock sets them, and a read there bus-errors until the bit is clear (G9539)")));
        }
        ctx.note(m);
    }
    struct Eng {
        cncr0: Result<Vec<u32>, String>,
        cncr1: Result<Vec<u32>, String>,
        reads: usize,
        busy: usize,
        multi: usize,
        chans: BTreeMap<u32, usize>,
        pending: BTreeMap<u32, usize>,
        err: Option<String>,
    }
    let cncr = |o: &mut Once<&mut J>, a: u32| -> Result<Vec<u32>, String> {
        // each CnCR on its own: +0xC of every channel is reserved (G9568)
        o.nexus_read_each(&(0..32u32).map(|c| a + 0x10 * c).collect::<Vec<_>>()).map_err(|e| e.to_string())
    };
    let t = Instant::now();
    let (_, (st, osr, burst_note, probe)) = on_core(&mut j, 0, |o| {
        let mut st: Vec<Eng> = engines
            .iter()
            .map(|e| Eng { cncr0: cncr(o, e.4), cncr1: Err(String::new()), reads: 0, busy: 0, multi: 0, chans: BTreeMap::new(), pending: BTreeMap::new(), err: None })
            .collect();
        let (mut burst_off, mut burst_note): (Vec<u32>, Vec<String>) = (vec![], vec![]);
        // the probe's own loop (G8364): every block's 6-word burst, n passes, one script; the host only decodes
        let mut blks: Vec<u32> = vec![];
        for e in &engines {
            if !blks.contains(&(e.2 & !0xFFF)) {
                blks.push(e.2 & !0xFFF);
            }
        }
        let mut probe: Option<(Vec<Vec<u32>>, usize, f64)> = None;
        // one CSSR read each first: a switched-off eTPU (the stock image) bus-errors on every read, and then
        // neither loop is worth starting, so the refusal below comes alone rather than after two fallbacks
        for (e, s) in engines.iter().zip(st.iter_mut()) {
            if let Err(m) = o.nexus_read_words(e.2, 1, Size::Word) {
                s.err = Some(m.to_string());
            }
        }
        if st.iter().all(|s| s.err.is_some()) {
            return Ok((st, o.status()?.to_string(), burst_note, None));
        }
        for s in st.iter_mut() {
            s.err = None;
        }
        if !host_loop {
            let tp = Instant::now();
            let want: Vec<(u32, usize)> = blks.iter().map(|b| (b + 0x280, 6)).collect();
            match o.nexus_sample_engine(&want, n as u32, gap.as_micros().min(u32::MAX as u128) as u32) {
                Some(Ok(sm)) => probe = Some((sm.rows, sm.stale, tp.elapsed().as_secs_f64())),
                Some(Err(m)) => burst_note.push(format!("the probe's sample loop failed ({m}); the host loop instead")),
                None => burst_note.push("this probe has no engine: the host loop".into()),
            }
        }
        let passes = probe.as_ref().map_or(n, |p| p.0.len());
        for i in 0..passes {
            if dory_probe::interrupt::hit() {
                break;
            }
            // one burst a block (ETPU_AB, ETPU_C): CPSSR_A, CPSSR_B, two reserved words, CSSR_A, CSSR_B
            let mut got: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
            if let Some((rows, _, _)) = &probe {
                for (k, b) in blks.iter().enumerate() {
                    got.insert(*b, rows[i][6 * k..6 * k + 6].to_vec());
                }
            } else if burst {
                for e in &engines {
                    let blk = e.2 & !0xFFF;
                    if got.contains_key(&blk) || burst_off.contains(&blk) {
                        continue;
                    }
                    match o.nexus_read_words(blk + 0x280, 6, Size::Word) {
                        Ok(w) => {
                            got.insert(blk, w);
                        }
                        Err(m) => {
                            burst_off.push(blk);
                            burst_note.push(format!("{blk:#010x}: the 6-word burst failed ({m}); single reads from here"));
                        }
                    }
                }
            }
            for (e, s) in engines.iter().zip(st.iter_mut()) {
                if s.err.is_some() {
                    continue;
                }
                let blk = e.2 & !0xFFF;
                let r = match got.get(&blk) {
                    Some(w) => {
                        let k = ((e.2 - blk - 0x290) / 4) as usize;
                        Ok((w[4 + k], w[k]))
                    }
                    None => o.nexus_read_words(e.2, 1, Size::Word).and_then(|a| Ok((a[0], o.nexus_read_words(e.3, 1, Size::Word)?[0]))),
                };
                match r {
                    Ok((ss, ps)) => {
                        s.reads += 1;
                        if ss != 0 {
                            s.busy += 1;
                            s.multi += (ss.count_ones() > 1) as usize;
                        }
                        for b in (0..32).filter(|b| ss >> b & 1 != 0) {
                            *s.chans.entry(b).or_insert(0) += 1;
                        }
                        for b in (0..32).filter(|b| ps >> b & 1 != 0) {
                            *s.pending.entry(b).or_insert(0) += 1;
                        }
                    }
                    Err(m) => s.err = Some(m.to_string()),
                }
            }
            if !gap.is_zero() && probe.is_none() {
                crate::clock::sleep(gap);
            }
        }
        for (e, s) in engines.iter().zip(st.iter_mut()) {
            s.cncr1 = cncr(o, e.4);
        }
        Ok((st, o.status()?.to_string(), burst_note, probe.map(|p| (p.1, p.2))))
    })?;
    let secs = t.elapsed().as_secs_f64();
    // RWCS 0x1000_0006 is a block that's halted or switched off (G8065), as the stock DEVB image leaves the eTPU
    let refuse = |st: &[Eng]| {
        let off = st.iter().all(|s| s.err.as_deref().is_some_and(|m| m.contains("RWCS 0x10000006")));
        Fail::new(
            "target_fault",
            if off { "no engine's CSSR could be read: each read bus-errors as a halted or disabled block does (RWCS 0x1000_0006), so the eTPU looks switched off (MDIS, or no clock)" } else { "no engine's CSSR could be read" },
        )
    };
    if probe.is_none() && st.iter().all(|s| s.reads == 0 && s.err.is_some()) {
        // the first CSSR reads all failed: no loop ran, and the refusal is the whole answer
        ctx.put("errors", engines.iter().zip(&st).map(|(e, s)| (e.1.to_string(), s.err.clone())).collect::<BTreeMap<_, _>>());
        return Err(refuse(&st));
    }
    for m in &burst_note {
        ctx.note(m.clone());
    }
    let fname = |cfs: u32| names.get(&cfs).cloned().unwrap_or_else(|| format!("function {cfs}"));
    let done = st.iter().map(|s| s.reads).max().unwrap_or(0);
    ctx.say(format!(
        "{done} samples per engine in {secs:.2} s over Core0's Nexus, {}, nothing halted (Core0 OSR {osr} after)",
        match probe {
            Some((0, ps)) => format!("looped on the probe ({:.0} us a pass)", 1e6 * ps / n as f64),
            Some((k, ps)) => format!("looped on the probe ({:.0} us a pass; {k} passes dropped, a word read before its data came)", 1e6 * ps / n as f64),
            None => "looped on the host".into(),
        }
    ));
    let mut out = vec![];
    for (e, s) in engines.iter().zip(&st) {
        if let Some(m) = &s.err {
            ctx.say(format!("{}: not read after {} samples ({m})", e.1, s.reads));
        }
        let (c0, c1) = (s.cncr0.as_ref().ok(), s.cncr1.as_ref().ok());
        let cfs = |ch: u32| c0.map(|c| c[ch as usize] >> 16 & 0x1F);
        let changed: Vec<u32> = match (c0, c1) {
            (Some(a), Some(b)) => (0..32).filter(|&k| a[k as usize] >> 16 & 0x1F != b[k as usize] >> 16 & 0x1F).collect(),
            _ => vec![],
        };
        let mut rows = vec![];
        if s.reads > 0 {
            ctx.say(format!(
                "{}: {} samples, a thread running in {} ({:.1}%){}",
                e.1,
                s.reads,
                s.busy,
                100.0 * s.busy as f64 / s.reads as f64,
                if s.multi > 0 { format!("; {} with more than one CSSR bit", s.multi) } else { String::new() }
            ));
            let mut v: Vec<(u32, usize)> = s.chans.iter().map(|(a, b)| (*a, *b)).collect();
            v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let mut by_fn: BTreeMap<String, usize> = BTreeMap::new();
            for (ch, c) in &v {
                let f = cfs(*ch);
                let nm = f.map(fname).unwrap_or_else(|| "?".into());
                ctx.say(format!("  ch{ch:<3} {:<22} {c:>7}  {:5.1}% of samples", match f { Some(f) => format!("CFS {f:<2} {nm}"), None => "CFS ?".into() }, 100.0 * *c as f64 / s.reads as f64));
                *by_fn.entry(nm.clone()).or_insert(0) += c;
                rows.push(json!({"channel": ch, "cfs": f, "function": nm, "count": c}));
            }
            if by_fn.len() > 1 && by_fn.len() < v.len() {
                let mut f: Vec<(&String, &usize)> = by_fn.iter().collect();
                f.sort_by(|a, b| b.1.cmp(a.1));
                ctx.say(format!("  by function: {}", f.iter().map(|(k, c)| format!("{k} {:.1}%", 100.0 * **c as f64 / s.reads as f64)).collect::<Vec<_>>().join(", ")));
            }
            if !s.pending.is_empty() {
                let mut p: Vec<(&u32, &usize)> = s.pending.iter().collect();
                p.sort_by(|a, b| b.1.cmp(a.1));
                ctx.say(format!("  waiting (CPSSR): {}", p.iter().take(8).map(|(k, c)| format!("ch{k} {:.1}%", 100.0 * **c as f64 / s.reads as f64)).collect::<Vec<_>>().join(", ")));
            }
            if !changed.is_empty() {
                ctx.note(format!("{}: CnCR CFS changed during the sampling on ch{}: names are from before", e.1, changed.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(", ch")));
            }
        }
        if let Err(m) = &s.cncr0 {
            ctx.note(format!("{}: CnCR not read ({m}): no function names", e.1));
        }
        out.push(json!({
            "engine": e.1, "reads": s.reads, "busy": s.busy, "multi": s.multi, "error": s.err, "channels": rows,
            "pending": s.pending.iter().map(|(b, c)| (format!("ch{b}"), *c)).collect::<BTreeMap<_, _>>(),
            "cfs_changed": changed,
            "cncr": c0.map(|c| c.iter().map(|w| hex(*w)).collect::<Vec<_>>()),
        }));
    }
    ctx.put("samples", n);
    ctx.put("seconds", secs);
    ctx.put("burst", burst && !burst_note.iter().any(|m| m.contains("6-word burst failed")));
    ctx.put("loop", if probe.is_some() { "probe" } else { "host" });
    if let Some((stale, ps)) = probe {
        ctx.put("stale", stale);
        ctx.put("probe_s", (ps * 1000.0).round() / 1000.0);
    }
    ctx.put("engines", out);
    ctx.put("names", names.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<BTreeMap<_, _>>());
    if st.iter().all(|s| s.reads == 0) {
        return Err(refuse(&st));
    }
    Ok(())
}

/// `e200 dis`: VLE (or Book E) disassembly by objdump, of bytes read over Nexus, around the pc or ADDR
pub fn dis(ctx: &mut Ctx) -> Result<(), Fail> {
    use crate::vle_dis;
    let cmd = vle_dis::find(ctx.get("--objdump")).ok_or_else(|| {
        Fail::new("unsupported", "no powerpc objdump: install binutils-powerpc-linux-gnu (user-space works: apt download + dpkg -x), or give --objdump PATH / DORY_OBJDUMP")
    })?;
    let count = ctx.num_or("--count", 16).clamp(1, 1024) as usize;
    let before = ctx.num_or("--before", 0) & !1;
    let booke = ctx.flag("--booke");
    let given = ctx.num("ADDR");
    attached(ctx, |ctx, o, id| {
        let (at, from) = match given {
            Some(a) => (a, "given"),
            None if o.last_osr.debug() => (o.read_cpuscr()?.pc, "the pc (halted)"),
            None if o.has_edbsr() => (watch::pcfifo(o)?[7], "the newest PC FIFO target (running, not stopped for this)"),
            None => return Err(Fail::usage("the core is running and has no PC FIFO: give ADDR, or halt it")),
        };
        let start = at.wrapping_sub(before) & !1;
        let a0 = start & !3;
        let len = (start - a0) as usize + before as usize + count * 4;
        let words = o.nexus_read_words(a0, len.div_ceil(4), dory_probe::e200_nexus::Size::Word)?;
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).skip((start - a0) as usize).collect();
        let v = vle_dis::run(&cmd, start, &bytes, booke).map_err(|m| Fail::new("unsupported", m))?;
        let mut shown = vec![];
        let mut after = 0;
        for i in v {
            if i.addr >= at {
                after += 1;
                if after > count {
                    break;
                }
            }
            shown.push(i);
        }
        ctx.say(format!("{at:#010x}, {from}; {} by {}:", if booke { "Book E" } else { "VLE" }, cmd.join(" ")));
        if before > 0 && !shown.iter().any(|i| i.addr == at) {
            ctx.note(format!("no instruction starts at {at:#010x} counting from {start:#010x}: the start is mid-instruction, try another --before"));
        }
        for i in &shown {
            let b: String = i.bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
            ctx.say(format!("{} {:#010x}  {b:<12} {}", if i.addr == at { "=>" } else { "  " }, i.addr, i.text));
        }
        ctx.put("addr", hex(at));
        ctx.put("from", from);
        ctx.put("region", region_by(id, at));
        ctx.put("objdump", cmd.join(" "));
        ctx.put("insns", shown.iter().map(|i| json!({"addr": hex(i.addr), "bytes": i.bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(), "text": i.text, "at": i.addr == at})).collect::<Vec<_>>());
        Ok(())
    })
}

/// `e200 safety`: the safety blocks in one read (e200_safety.rs), over Core0's Nexus
pub fn coverage(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_cov as cov;
    use dory_probe::e200_multi::on_core;
    use std::collections::{BTreeMap, BTreeSet};
    let read = |p: &str| std::fs::read(p).map_err(|e| Fail::usage(format!("{p}: {e}")));
    let funcs = match ctx.get("--elf").map(str::to_string) {
        Some(p) => cov::elf_funcs(&read(&p)?).map_err(|e| Fail::usage(format!("--elf {p}: {e}")))?,
        None => vec![],
    };
    let walk = match ctx.get("--walk").map(str::to_string) {
        Some(_) if funcs.is_empty() => return Err(Fail::usage("coverage: --walk needs --elf (the walk names functions; the ELF says where they are)")),
        Some(p) => {
            let v: serde_json::Value = serde_json::from_slice(&read(&p)?).map_err(|e| Fail::usage(format!("--walk {p}: {e}")))?;
            Some(cov::walk_from_json(&v).map_err(|e| Fail::usage(format!("--walk {p}: {e}")))?)
        }
        None => None,
    };
    let mut stepped = BTreeSet::new();
    if let Some(p) = ctx.get("--trace").map(str::to_string) {
        let v: serde_json::Value = serde_json::from_slice(&read(&p)?).map_err(|e| Fail::usage(format!("--trace {p}: {e}")))?;
        for s in v["steps"].as_array().ok_or_else(|| Fail::usage(format!("--trace {p}: no steps (an `e200 trace --out` file)")))? {
            if let Some(pc) = s["pc"].as_u64() {
                stepped.insert(pc as u32);
            }
        }
    }
    let secs = ctx.float_or("--seconds", 10.0);
    let gap = Duration::from_millis(ctx.num_or("--gap-ms", 0) as u64);
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("coverage: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let mut seen: [BTreeMap<u32, usize>; 2] = Default::default();
    let (mut reads, mut halted, mut in_reset) = ([0usize; 2], [0usize; 2], [0usize; 2]);
    let mut errs: [Option<String>; 2] = [None, None];
    let t = Instant::now();
    while t.elapsed().as_secs_f64() < secs && !dory_probe::interrupt::hit() {
        for cpu in 0..2 {
            if errs[cpu].is_some() {
                continue;
            }
            match on_core(&mut j, cpu, |o| Ok((watch::pcfifo(o)?, o.last_osr.debug(), o.last_osr.0 & e200::osr::RESET != 0))) {
                // a core held in reset keeps a stale FIFO, a halted one a frozen one: neither is running code
                Ok((_, (_, _, true))) => in_reset[cpu] += 1,
                Ok((_, (_, true, _))) => halted[cpu] += 1,
                Ok((_, (f, false, false))) => {
                    reads[cpu] += 1;
                    for a in f.iter().copied().filter(|&a| a != 0 && a != u32::MAX).collect::<BTreeSet<_>>() {
                        *seen[cpu].entry(a).or_insert(0) += 1;
                    }
                }
                Err(e) => errs[cpu] = Some(e.to_string()),
            }
        }
        if !gap.is_zero() {
            crate::clock::sleep(gap);
        }
    }
    let el = t.elapsed().as_secs_f64();
    ctx.say(format!(
        "{el:.1} s: Core0 {} reads ({} halted, {} in reset), Core1 {} reads ({} halted, {} in reset); nothing halted for them",
        reads[0], halted[0], in_reset[0], reads[1], halted[1], in_reset[1]
    ));
    for (cpu, e) in errs.iter().enumerate() {
        if let Some(e) = e {
            ctx.say(format!("Core{cpu}: {e}"));
        }
    }
    ctx.put("seconds", (el * 10.0).round() / 10.0);
    ctx.put("reads", json!(reads));
    ctx.put("halted_reads", json!(halted));
    ctx.put("reset_reads", json!(in_reset));
    ctx.put("errors", json!(errs));
    let funcs = match &walk {
        Some(w) => cov::with_walk_names(&funcs, w),
        None => funcs,
    };
    let (lines, v) = cov::compare(&funcs, walk.as_ref(), &seen, &stepped);
    if funcs.is_empty() {
        for (cpu, m) in seen.iter().enumerate() {
            let mut t: Vec<_> = m.iter().collect();
            t.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            ctx.say(format!("Core{cpu}: {} distinct targets", t.len()));
            for (a, c) in t.iter().take(40) {
                ctx.say(format!("  {:#010x} {c}", a));
            }
        }
    } else {
        for l in lines {
            ctx.say(l);
        }
    }
    if let serde_json::Value::Object(m) = v {
        for (k, v) in m {
            ctx.put(&k, v);
        }
    }
    Ok(())
}

pub fn edma(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    let e = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.edma.clone()).ok_or_else(|| Fail::new("unsupported", "no [edma] in the mpc5777c part file"))?;
    let n = e.channels as usize;
    let inst: Vec<(String, u32)> = match ctx.get("--instance").map(|s| s.to_ascii_uppercase()) {
        None => e.instances.clone(),
        Some(w) => {
            let v: Vec<_> = e.instances.iter().filter(|(name, _)| name.to_ascii_uppercase().ends_with(&format!("_{w}")) || name.eq_ignore_ascii_case(&w)).cloned().collect();
            if v.is_empty() {
                return Err(Fail::usage(format!("edma: --instance {w}: one of {}", e.instances.iter().map(|i| i.0.as_str()).collect::<Vec<_>>().join(", "))));
            }
            v
        }
    };
    let only: Option<Vec<usize>> = if ctx.flag("--all") {
        Some((0..n).collect())
    } else if let Some(c) = ctx.get("--channel") {
        let mut v = vec![];
        for s in c.split(',') {
            match crate::cli::num(s.trim()) {
                Ok(x) if (x as usize) < n => v.push(x as usize),
                _ => return Err(Fail::usage(format!("edma: --channel {s}: 0 to {}", n - 1))),
            }
        }
        Some(v)
    } else {
        None
    };
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("edma: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let mut out = serde_json::Map::new();
    for (name, base) in inst {
        let (_, r) = on_core(&mut j, 0, |o| dory_probe::e200_edma::read(o, base, n))?;
        let (lines, v) = dory_probe::e200_edma::report(&name, base, &r, only.as_deref());
        for l in lines {
            ctx.say(l);
        }
        out.insert(name, v);
    }
    ctx.put("edma", serde_json::Value::Object(out));
    Ok(())
}

/// `e200 stcu` (G9215): what the STCU2 recorded, for H's PB2 design: SIU_RSR's sources, whether this command found
/// JCOMP already up, every STCU2 status word and a verdict per side (off-line, on-line). Stock halts the STCU2
/// (SIU_HLT2), so without `--unhalt` it says so and reads none of it
pub fn stcu(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_nexus::Size;
    use dory_probe::e200_safety as sf;
    let s = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.clone()).ok_or_else(|| Fail::new("unsupported", "no [safety] in the mpc5777c part file"))?;
    let base = sf::stcu_base(&s).ok_or_else(|| Fail::new("unsupported", "no STCU2 RUN word in the part file's [[safety.status]]"))?;
    let gate = s.status_gates.iter().find(|g| g.block == "STCU2").cloned().ok_or_else(|| Fail::new("unsupported", "no STCU2 gate in the part file"))?;
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("stcu: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let unhalt = ctx.flag("--unhalt");
    let read_all = |o: &mut Once<_>| -> Result<Vec<(&'static str, Option<u32>)>, Error> { Ok(sf::STCU_WORDS.iter().map(|(n, off)| (*n, o.nexus_read_words(base + off, 1, Size::Word).ok().map(|w| w[0]))).collect()) };
    let (_, (rsr, hlt, words, u)) = on_core(&mut j, 0, |o| {
        let rsr = o.nexus_read_words(s.siu_rsr, 1, Size::Word).ok().map(|w| w[0]);
        let hlt = o.nexus_read_words(gate.addr, 1, Size::Word).ok().map(|w| w[0]);
        if unhalt {
            let (w, u) = sf::with_stcu_unhalted(o, &s, read_all)?;
            Ok((rsr, hlt, Some(w), Some(u)))
        } else if hlt.is_some_and(|h| h & gate.mask == 0) {
            Ok((rsr, hlt, Some(read_all(o)?), None))
        } else {
            Ok((rsr, hlt, None, None))
        }
    })?;
    // `engine` gave the freeze notice (and took tap_rose) if this command raised the pin
    let rose = ctx.result.get("freeze_started").is_some_and(|v| v == &json!(true));
    let jcomp = match ctx.bench.tap_enable {
        None => "no --tap-enable: whether JCOMP is up isn't Dory's to say",
        Some(_) if rose => "raised by this command (it wasn't up before)",
        Some(_) => "already up when this command started",
    };
    let hx = |v: Option<u32>| v.map(|v| format!("{v:#010x}")).unwrap_or_else(|| "not read".into());
    let srcs = rsr.map(sf::rsr_sources).unwrap_or_default();
    ctx.say(format!("SIU_RSR {}{}", hx(rsr), if srcs.is_empty() { String::new() } else { format!(": {}", srcs.join(", ")) }));
    ctx.say(format!("JCOMP: {jcomp}"));
    ctx.put("rsr", rsr.map(hex));
    ctx.put("rsr_sources", srcs);
    ctx.put("jcomp", if ctx.bench.tap_enable.is_none() { "unknown" } else if rose { "raised" } else { "already_up" });
    ctx.put("hlt2", hlt.map(hex));
    if let Some(u) = &u {
        ctx.say(format!(
            "SIU_HLT2 {}: {}",
            hx(u.hlt),
            if u.lifted {
                format!(
                    "the STCU bit lifted for the read (HLTACK2 cleared after {} reads), then put back (acked after {} reads, HLT2 {})",
                    u.acked_after.map(|n| n.to_string()).unwrap_or_else(|| "no".into()),
                    u.reacked_after.map(|n| n.to_string()).unwrap_or_else(|| "NO".into()),
                    hx(u.hlt_after)
                )
            } else {
                "the STCU2 isn't halted, nothing lifted".to_string()
            }
        ));
        if u.lifted && (u.reacked_after.is_none() || u.hlt_after != u.hlt) {
            ctx.warn(format!("SIU_HLT2 isn't back as found: {} then {}", hx(u.hlt), hx(u.hlt_after)));
        }
        ctx.put("unhalt", serde_json::to_value(u).unwrap_or_default());
    }
    let Some(words) = words else {
        ctx.say(format!("STCU2 not read: SIU_HLT2 {} halts it (stock sets the bit) and a halted STCU2 bus-errors; --unhalt lifts it for the read", hx(hlt)));
        ctx.put("read", false);
        return Ok(());
    };
    ctx.put("read", true);
    let mut line = vec![];
    let mut wj = serde_json::Map::new();
    for (n, v) in &words {
        let flags = v.map(|v| sf::status_flags("STCU2", n, v)).unwrap_or_default();
        line.push(format!("{n} {}{}", hx(*v), if flags.is_empty() { String::new() } else { format!(" ({})", flags.join(", ")) }));
        wj.insert(n.to_string(), json!(v.map(hex)));
    }
    for c in line.chunks(6) {
        ctx.say(format!("  {}", c.join("  ")));
    }
    let failed: Vec<&str> = words.iter().filter(|(_, v)| v.is_none()).map(|(n, _)| *n).collect();
    let got: Vec<(&str, u32)> = words.iter().filter_map(|(n, v)| v.map(|v| (*n, v))).collect();
    let (off, on) = sf::stcu_verdict(&got);
    ctx.say(format!("off-line self-test: {off}"));
    ctx.say(format!("on-line self-test: {on}"));
    if !failed.is_empty() {
        ctx.warn(format!("not read (bus error): {}", failed.join(" ")));
    }
    ctx.put("words", serde_json::Value::Object(wj));
    ctx.put("offline", off.clone());
    ctx.put("online", on.clone());
    ctx.put("offline_nothing", off == "nothing recorded" && failed.is_empty());
    ctx.put("online_nothing", on == "nothing recorded" && failed.is_empty());
    let e = got.iter().find(|(n, _)| *n == "ERR_STAT").map(|(_, v)| *v);
    ctx.put("err_stat_flags", e.map(|e| sf::status_flags("STCU2", "ERR_STAT", e)).unwrap_or_default());
    Ok(())
}

/// `e200 periph` (G9210): registers by SVD name, read over Core0's Nexus with the core running, decoded by field.
/// The audit's model: halted blocks (SIU_HLTn) and registers with a read side effect are named, not read.
/// --survey (G9214): every block, one line each
pub fn periph(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_audit as au;
    use dory_probe::e200_safety as sf;
    use dory_probe::e200_multi::on_core;
    use std::collections::{BTreeMap, BTreeSet};
    let hw = ctx.get("--model").map(std::path::PathBuf::from).or_else(|| std::env::var_os("DULSE_HW").map(std::path::PathBuf::from)).ok_or_else(|| Fail::usage("periph: --model DULSE/hw (or DULSE_HW): a dulse checkout's hw directory, for the SVD"))?;
    let mut m = au::load(&hw, "mpc5777c").map_err(|e| Fail::new("unsupported", format!("periph: {e}")))?;
    let names = ctx.get("NAMES").unwrap_or_default().to_string();
    let survey = ctx.flag("--survey");
    let skip: BTreeSet<String> = ctx.get("--skip").unwrap_or_default().split(',').map(|x| x.trim().to_ascii_uppercase()).filter(|x| !x.is_empty()).collect();
    if survey && !names.trim().is_empty() {
        return Err(Fail::usage("periph: --survey reads every block, so no NAMES (--skip leaves blocks out)"));
    }
    if !skip.is_empty() && !survey {
        return Err(Fail::usage("periph: --skip goes with --survey"));
    }
    let at_reset = ctx.flag("--at-reset");
    if at_reset != ctx.get("--expect").is_some() || at_reset && !survey {
        return Err(Fail::usage("periph: --at-reset and --expect FILE go together, with --survey"));
    }
    let mut regs: BTreeSet<String> = BTreeSet::new();
    let mut asked_rxfir: BTreeSet<String> = BTreeSet::new();
    if survey {
        let known: BTreeSet<String> = m.regs.keys().map(|k| au::block_of(k).to_ascii_uppercase()).collect();
        if let Some(b) = skip.iter().find(|b| !known.contains(*b)) {
            return Err(Fail::usage(format!("periph: --skip {b}: no such block in the SVD")));
        }
        regs.extend(m.regs.keys().filter(|k| !skip.contains(&au::block_of(k).to_ascii_uppercase()) && !SURVEY_LEFT_OUT.contains(&au::block_of(k))).cloned());
        for (b, why) in &m.never {
            ctx.say(format!("{b}: left out, {why}"));
        }
        for b in SURVEY_LEFT_OUT.iter().filter(|b| m.regs.keys().any(|k| au::block_of(k) == **b)) {
            ctx.say(format!("{b}: left out, the password block (SV43 read PASS_CIN0 and got a bus error); `periph {b}` reads it by name"));
        }
    }
    for n in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let u = n.to_ascii_uppercase();
        if let Some((k, why)) = m.never.get_key_value(au::block_of(&u)).or_else(|| m.never.get_key_value(&u)) {
            return Err(Fail::new("refused_by_policy", format!("periph: {n}: {k} is left out on this part, {why}")));
        }
        let hit: Vec<String> = m.regs.keys().filter(|k| k.to_ascii_uppercase() == u || au::block_of(k).to_ascii_uppercase() == u).cloned().collect();
        if hit.is_empty() {
            let blocks: BTreeSet<&str> = m.regs.keys().map(|k| au::block_of(k)).filter(|b| b.to_ascii_uppercase().contains(u.split('.').next().unwrap_or(""))).collect();
            let near = blocks.iter().take(12).copied().collect::<Vec<_>>().join(", ");
            return Err(Fail::usage(format!("periph: no block or register {n} in the SVD{}", if near.is_empty() { String::new() } else { format!(" (blocks with that in the name: {near})") })));
        }
        // G9831, G9845: a FlexCAN RAM-backed register asked for by its own name is read, with a warning; in a block or a
        // survey it's left out
        for q in hit.iter().filter(|q| q.eq_ignore_ascii_case(&u) && m.no_read.contains_key(*q)) {
            ctx.warn(format!("{q} read because you named it: {}", m.no_read[q.as_str()]));
            asked_rxfir.insert(q.clone());
        }
        regs.extend(hit);
    }
    if !asked_rxfir.is_empty() {
        for q in &asked_rxfir {
            m.no_read.remove(q);
        }
        e200::set_raw_reads(true);
    }
    if regs.is_empty() && !survey {
        return Err(Fail::usage("periph: NAMES, e.g. SIU.HLT2 or STM_A, or --survey"));
    }
    let blocks: BTreeSet<String> = regs.iter().map(|q| au::block_of(q).to_string()).collect();
    if at_reset {
        let mut j = engine(ctx)?;
        let id = e200::idcode(&mut j)?;
        ctx.put("idcode", hex(id));
        if id & 0x0FFF_FFFF != 0x0837_701D {
            return Err(Fail::usage(format!("periph: an MPC5777C (IDCODE {id:#010x} isn't one)")));
        }
        return periph_survey_at_reset(ctx, &m, j, &blocks);
    }
    // --hold SIU.HLTn.X (G9401, the coordinator's G6 terms): one block field, never a core's or the NPC's, never with
    // REACM2 (it machine-checks under the eTPU's halt, G7605/G7606), not with --survey
    let hold: Option<(String, u32, u32)> = match ctx.get("--hold") {
        None => None,
        Some(h) => {
            let h = h.trim().to_ascii_uppercase();
            let (reg, field) = h.rsplit_once('.').ok_or_else(|| Fail::usage("periph: --hold SIU.HLT1.X or SIU.HLT2.X"))?;
            if survey || h.contains(',') || !(reg == "SIU.HLT1" || reg == "SIU.HLT2") {
                return Err(Fail::usage("periph: --hold takes one field of SIU.HLT1 or SIU.HLT2, and not with --survey"));
            }
            if ["CORE0", "CORE1", "NPC", "HLT1", "HLT2"].contains(&field) {
                return Err(Fail::usage(format!("periph: --hold {h}: never a core's bit or the NPC's")));
            }
            if blocks.iter().any(|b| b == "REACM2") {
                return Err(Fail::usage("periph: --hold isn't for REACM2, which machine-checks under the eTPU's halt (G7605/G7606)"));
            }
            let r = m.regs.get(reg).ok_or_else(|| Fail::usage(format!("periph: no {reg} in the SVD")))?;
            let f = r.fields.get(field).filter(|f| f.width == 1).ok_or_else(|| Fail::usage(format!("periph: {reg} has no one-bit field {field}")))?;
            Some((h.clone(), r.addr, 1u32 << f.lsb))
        }
    };
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("periph: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    if !survey && blocks.contains("PASS") {
        ctx.say("PASS: the password and life-cycle block, next to the censorship words; read only, and Dory has no write path to it");
    }
    let read = |j: J, ws: Vec<u32>| -> Result<(J, (BTreeMap<u32, u32>, Vec<(u32, String)>, bool)), Error> {
        on_core(j, 0, |o| {
            let (mut got, mut failed) = (BTreeMap::new(), vec![]);
            for w in ws {
                match o.nexus_read_words(w, 1, dory_probe::e200_nexus::Size::Word) {
                    Ok(v) => {
                        got.insert(w, v[0]);
                    }
                    Err(e) => failed.push((w, e.to_string().trim_start_matches("transport: ").to_string())),
                }
            }
            Ok((got, failed, o.status()?.debug()))
        })
    };
    let mut held = None;
    if let Some((h, a, mask)) = &hold {
        let (j2, mut x) = on_core(j, 0, |o| sf::halt_set(o, *a, *mask))?;
        j = j2;
        if x.already {
            ctx.say(format!("{h} was already 1 ({:#010x}): nothing written", x.hlt));
        } else if x.acked_after.is_none() {
            let (_j, ()) = on_core(j, 0, |o| sf::halt_release(o, *a, *mask, &mut x))?;
            return Err(Fail::new("timeout", format!("periph: --hold {h}: the ack never came in {} reads; the request cleared, {} now {}", sf::HLTACK_READS, h.rsplit_once('.').map_or(h.as_str(), |x| x.0), x.hlt_after.map(hex).unwrap_or_else(|| "not read".into()))));
        } else {
            ctx.say(format!("{h} set ({:#010x} -> {:#010x}), acked after {} reads", x.hlt, x.hlt | mask, x.acked_after.unwrap_or(0)));
        }
        held = Some(x);
    }
    // the halt gates first, as the audit does: a halted block's accesses aren't served
    let gates: BTreeSet<String> = blocks.iter().filter_map(|b| m.halt_gate.get(b)).flat_map(|g| m.gate_regs(g)).collect();
    let (gate_words, _) = m.words_for(&gates);
    let (j2, (gw, _, _)) = read(j, gate_words.into_iter().collect())?;
    j = j2;
    let halted: BTreeMap<String, String> = blocks.iter().filter_map(|b| m.halt_gate.get(b).filter(|g| m.gate_closed(g, &gw)).map(|g| (b.clone(), g.clone()))).collect();
    if survey {
        return periph_survey(ctx, &m, j, &blocks, &halted);
    }
    let want: BTreeSet<String> = regs.iter().filter(|q| !halted.contains_key(au::block_of(q))).cloned().collect();
    let present: BTreeSet<String> = want.iter().filter(|q| !m.absent.contains(*q)).cloned().collect();
    let (words, refused) = m.words_for(&present);
    let (j, (got, failed, core_halted)) = read(j, words.into_iter().collect())?;
    if let (Some((h, a, mask)), Some(mut x)) = (&hold, held) {
        let (_j, ()) = on_core(j, 0, |o| sf::halt_release(o, *a, *mask, &mut x))?;
        if !x.already {
            let back = x.hlt_after == Some(x.hlt) && x.released_after.is_some();
            ctx.say(format!(
                "{h} cleared: ack gone after {}, HLT {} and HLTACK {} after{}",
                x.released_after.map(|n| format!("{n} reads")).unwrap_or_else(|| format!("never ({} reads)", sf::HLTACK_READS)),
                x.hlt_after.map(hex).unwrap_or_else(|| "not read".into()),
                x.ack_after.map(hex).unwrap_or_else(|| "not read".into()),
                if back { " (as found)" } else { ": NOT as found" }
            ));
            if !back {
                ctx.warn(format!("{h}: SIU_HLTn not back as found ({:#010x})", x.hlt));
            }
        }
        ctx.put("held", serde_json::to_value(&x).unwrap_or_default());
    }
    let all = ctx.flag("--all-fields");
    for (b, g) in &halted {
        ctx.say(format!("{b}: not read, halted by {g} ({}); a halted block's reads bus-error{}", if g.contains("&&") { "each 1" } else { "1" }, if m.name_gates.contains(b) { " (the gate from the field's name; the model has none)" } else if m.rm_gates.contains(b) { " (the RM's: no SIU_HLTn bit of its own, it runs on that block's clock)" } else { "" }));
    }
    let mut out = vec![];
    let mut order: Vec<&String> = want.iter().collect();
    order.sort_by_key(|q| (m.regs[*q].addr, (*q).clone()));
    for q in order {
        let r = &m.regs[q];
        let digits = (r.size.div_ceil(4).max(1)) as usize;
        if m.absent.contains(q) {
            ctx.say(format!("{q:<28} {:#010x}  not read: absent in the model (a read bus-errors)", r.addr));
            out.push(json!({"name": q, "addr": hex(r.addr), "skipped": "absent"}));
            continue;
        }
        if let Some(why) = m.no_read.get(q) {
            ctx.say(format!("{q:<28} {:#010x}  not read: {why}; `periph {q}` reads it by name", r.addr));
            out.push(json!({"name": q, "addr": hex(r.addr), "skipped": "not read on this part", "why": why}));
            continue;
        }
        if refused.contains(q) {
            ctx.say(format!("{q:<28} {:#010x}  not read: a read has a side effect", r.addr));
            out.push(json!({"name": q, "addr": hex(r.addr), "skipped": "read side effect"}));
            continue;
        }
        let Some(v) = m.reg_value(q, &got) else {
            let why = failed.iter().find(|(w, _)| *w == r.addr & !3).map(|(_, e)| e.clone()).unwrap_or_else(|| "not read".into());
            ctx.say(format!("{q:<28} {:#010x}  {why}", r.addr));
            out.push(json!({"name": q, "addr": hex(r.addr), "error": why}));
            continue;
        };
        let reset = if v == r.reset as u64 { " (the reset value)".to_string() } else { format!(" (reset {:#0w$x})", r.reset, w = digits + 2) };
        ctx.say(format!("{q:<28} {:#010x}  {:#0w$x}{reset}", r.addr, v, w = digits + 2));
        let mut fields: Vec<(&String, &au::Field)> = r.fields.iter().collect();
        fields.sort_by_key(|(_, f)| std::cmp::Reverse(f.lsb));
        let mut fj = serde_json::Map::new();
        for (n, f) in fields {
            let mask = if f.width >= 64 { u64::MAX } else { (1u64 << f.width) - 1 };
            let x = v >> f.lsb & mask;
            fj.insert(n.clone(), json!(x));
            if x != 0 || all {
                let bits = if f.width == 1 { format!("[{}]", f.lsb) } else { format!("[{}:{}]", f.lsb + f.width - 1, f.lsb) };
                ctx.say(format!("    {:<20} {:<8} {x:#x}", n, bits));
            }
        }
        out.push(json!({"name": q, "addr": hex(r.addr), "value": format!("{v:#x}"), "reset": format!("{:#x}", r.reset), "fields": fj}));
    }
    ctx.say(format!("over Core0's Nexus, the core {}", if core_halted { "halted" } else { "running" }));
    ctx.put("registers", out);
    ctx.put("halted_blocks", halted.keys().cloned().collect::<Vec<_>>());
    Ok(())
}

/// SIU_RSR after a pin reset: ERS and nothing else (RM §8.2.2; PORS would mean power-on, the rest an internal reset)
const RSR_PIN_ONLY: u32 = 1 << 30;
const RSR_SOURCES: u32 = 1 << 31 | 1 << 30 | 1 << 22 | 1 << 20 | 1 << 19 | 1 << 18 | 1 << 17 | 1 << 16 | 1;
const AT_RESET_BLOCKS: usize = 10;
/// Resets into debug a block gets before it's refused: one that lands past the vector reads nothing, so another try
/// costs only time (the bench has seen the halt land in the image, 3 of 9)
const AT_RESET_TRIES: usize = 3;

/// One expected value from `--expect` (M's table, G9842): the register compares when `read & mask == value`
struct Expect {
    value: u64,
    mask: u64,
    from: String,
}

fn expect_file(path: &str) -> Result<std::collections::BTreeMap<String, Expect>, Fail> {
    let text = std::fs::read_to_string(path).map_err(|e| Fail::usage(format!("periph: --expect {path}: {e}")))?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| Fail::usage(format!("periph: --expect {path}: {e}")))?;
    let regs = v["registers"].as_object().ok_or_else(|| Fail::usage(format!("periph: --expect {path}: no \"registers\" object")))?;
    let num = |x: &serde_json::Value, k: &str, q: &str| -> Result<u64, Fail> {
        let s = x[k].as_str().ok_or_else(|| Fail::usage(format!("periph: --expect: {q} has no \"{k}\"")))?;
        u64::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| Fail::usage(format!("periph: --expect: {q} {k} {s} isn't hex")))
    };
    let mut out = std::collections::BTreeMap::new();
    for (q, x) in regs {
        out.insert(q.to_ascii_uppercase(), Expect { value: num(x, "value", q)?, mask: num(x, "mask", q)?, from: x["from"].as_str().unwrap_or_default().to_string() });
    }
    Ok(out)
}

fn misses_json(m: &[(u32, Option<u32>)]) -> Vec<serde_json::Value> {
    m.iter().map(|(pc, rsr)| json!({"pc": hex(*pc), "siu_rsr": rsr.map(hex)})).collect()
}

/// What one at-reset block saw: the halt (PC, SIU_RSR), NCF_S after the reset and after the reads, the words read
struct AtReset {
    pc: u32,
    rsr: Option<u32>,
    ncf0: [Option<u32>; 2],
    ncf1: [Option<u32>; 2],
    got: std::collections::BTreeMap<u32, u32>,
    /// G9848: registers read on their own bytes, beside a read-effect register in the same word
    subs: std::collections::BTreeMap<String, u64>,
    err: Option<(String, String)>,
    off: bool,
    refused: bool,
    /// (PC, SIU_RSR) of each reset that didn't land at the vector after a pin reset alone, before the one used
    misses: Vec<(u32, Option<u32>)>,
}

/// `periph --survey --at-reset --expect FILE` (G9841, N list 11): each block read straight after its own reset into
/// debug, and compared with the expected reset values in FILE (M's table, `read & mask == value`). The coordinator's
/// terms: a fresh reset before each block, refused unless it stopped at the reset vector (PC 0xFFFFFFFC) with SIU_RSR
/// saying a pin reset and nothing else, since a reset that let the BAM or the image run first isn't the reset state;
/// FCCU NCF_S read after each reset and after each block; the whole batch stops at the first new NCF or bus error;
/// at most 10 blocks a run unless --max-blocks; the board reset to run its image at the end. Reads over Nexus only, no
/// MMU set up, nothing written but the FCCU's status operations
fn periph_survey_at_reset(ctx: &mut Ctx, m: &dory_probe::e200_audit::Model, mut j: J, blocks: &std::collections::BTreeSet<String>) -> Result<(), Fail> {
    use dory_probe::e200_audit as au;
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_safety as sf;
    use std::collections::{BTreeMap, BTreeSet};
    let path = ctx.get("--expect").unwrap_or_default().to_string();
    // M's names are upper case and the SVD's aren't always (SEMA4.Gate00): each to the SVD's spelling, where it has one
    let svd: BTreeMap<String, &String> = m.regs.keys().map(|k| (k.to_ascii_uppercase(), k)).collect();
    let want: BTreeMap<String, Expect> = expect_file(&path)?.into_iter().map(|(q, x)| (svd.get(&q).map_or(q, |k| (*k).clone()), x)).collect();
    let s = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.clone()).ok_or_else(|| Fail::new("unsupported", "no [safety] in the mpc5777c part file"))?;
    // the expected registers Dory doesn't know or won't read, said once
    let unknown: Vec<&String> = want.keys().filter(|q| !m.regs.contains_key(*q) && !m.never.contains_key(au::block_of(q)) && !m.never.contains_key(*q)).collect();
    let dory_skip = |q: &str| -> Option<&'static str> {
        if m.never.contains_key(au::block_of(q)) || m.never.contains_key(q) {
            Some("never read (G4)")
        } else if m.absent.contains(q) {
            Some("absent in the model")
        } else if m.read_effects.contains(q) {
            Some("a read has a side effect")
        } else if m.no_read.contains_key(q) {
            Some("FlexCAN RAM-backed, not read (G9831, G9845)")
        } else {
            None
        }
    };
    let skipped: BTreeMap<&String, &str> = want.keys().filter_map(|q| dory_skip(q).map(|w| (q, w))).collect();
    ctx.say(format!("--expect {path}: {} registers, {} not in the SVD, {} Dory doesn't read", want.len(), unknown.len(), skipped.len()));
    let have: BTreeSet<&str> = want.keys().filter(|q| m.regs.contains_key(*q) && !skipped.contains_key(q)).map(|q| au::block_of(q)).collect();
    let all: Vec<&String> = blocks.iter().filter(|b| have.contains(b.as_str())).collect();
    let from = ctx.get("--from").map(|x| x.trim().to_ascii_uppercase());
    let max = ctx.get("--max-blocks").map(|x| x.parse::<usize>()).transpose().map_err(|_| Fail::usage("periph: --max-blocks N"))?.unwrap_or(AT_RESET_BLOCKS);
    if max == 0 {
        return Err(Fail::usage("periph: --max-blocks is at least 1"));
    }
    let start = match &from {
        Some(f) => all.iter().position(|b| b.to_ascii_uppercase() >= *f).ok_or_else(|| Fail::usage(format!("periph: --from {f}: no block at or after it with an expected value")))?,
        None => 0,
    };
    let chunk: Vec<&String> = all[start..].iter().take(max).copied().collect();
    let next = all.get(start + chunk.len()).map(|b| b.to_string());
    let hold = Duration::from_millis(20);
    let mut refused_at = false;
    let (mut out, mut stopped, mut first_ncf): (Vec<serde_json::Value>, Option<String>, Option<[Option<u32>; 2]>) = (vec![], None, None);
    let (mut n_read, mut n_match, mut n_miss, mut done) = (0usize, 0usize, 0usize, 0usize);
    for b in &chunk {
        let b = b.to_string();
        let mut rs: Vec<&String> = want.keys().filter(|q| au::block_of(q) == b.as_str() && m.regs.contains_key(*q) && !skipped.contains_key(q)).collect();
        rs.sort_by_key(|q| (m.regs[*q].addr, (*q).clone()));
        let mdis = rs.iter().position(|q| m.regs[*q].fields.contains_key("MDIS"));
        if let Some(i) = mdis {
            let q = rs.remove(i);
            rs.insert(0, q);
        }
        let mdis = mdis.map(|_| rs[0].clone());
        let words: Vec<(String, Vec<u32>)> = rs.iter().map(|q| ((*q).clone(), m.words_for(&BTreeSet::from([(*q).clone()])).0.into_iter().collect())).collect();
        let subs = m.sub_reads(&rs.iter().map(|q| (*q).clone()).collect());
        let (j2, r) = on_core(j, 0, |o| {
            let mut misses = vec![];
            let (e, raw0) = loop {
                let e = o.reset_halt(hold)?;
                let raw0 = sf::read(o, &s)?;
                if e.pc == 0xFFFF_FFFC && raw0.rsr.map(|v| v & RSR_SOURCES) == Some(RSR_PIN_ONLY) || misses.len() + 1 == AT_RESET_TRIES {
                    break (e, raw0);
                }
                misses.push((e.pc, raw0.rsr));
            };
            let mut r = AtReset { pc: e.pc, rsr: raw0.rsr, ncf0: raw0.ncf_s, ncf1: [None, None], got: BTreeMap::new(), subs: BTreeMap::new(), err: None, off: false, refused: false, misses };
            if e.pc != 0xFFFF_FFFC || raw0.rsr.map(|v| v & RSR_SOURCES) != Some(RSR_PIN_ONLY) {
                r.refused = true;
                return Ok(r);
            }
            'regs: for (q, ws) in &words {
                if let Some((a, n)) = subs.get(q) {
                    match o.nexus_sub_raw(*a, *n, None) {
                        Ok(v) => {
                            r.subs.insert(q.clone(), dory_probe::e200_nexus::sub_value(v, *n) as u64);
                        }
                        Err(e) => {
                            r.err = Some((q.clone(), e.to_string().trim_start_matches("transport: ").to_string()));
                            break 'regs;
                        }
                    }
                }
                for w in ws {
                    if r.got.contains_key(w) {
                        continue;
                    }
                    match o.nexus_read_words(*w, 1, dory_probe::e200_nexus::Size::Word) {
                        Ok(v) => {
                            r.got.insert(*w, v[0]);
                        }
                        Err(e) => {
                            r.err = Some((q.clone(), e.to_string().trim_start_matches("transport: ").to_string()));
                            break 'regs;
                        }
                    }
                }
                if Some(q) == mdis.as_ref() && m.field_value(&format!("{q}.MDIS"), &r.got) == Some(1) {
                    r.off = true;
                    break;
                }
            }
            r.ncf1 = sf::read(o, &s)?.ncf_s;
            Ok(r)
        })?;
        j = j2;
        done += 1;
        let rsr = r.rsr.map(|v| format!("{v:#010x}")).unwrap_or_else(|| "not read".into());
        if r.refused {
            ctx.say(format!("{b:<12} refused: {AT_RESET_TRIES} resets into debug, the last stopped at {:#010x}, SIU_RSR {}; the reset state needs PC 0xfffffffc and a pin reset alone (ERS), so the BAM or the image may have run: nothing read", r.pc, rsr_words(r.rsr)));
            out.push(json!({"block": b, "refused": true, "pc": hex(r.pc), "siu_rsr": rsr, "missed_resets": misses_json(&r.misses)}));
            stopped = Some(format!("{b}: the reset into debug didn't stop at the vector after a pin reset alone"));
            refused_at = true;
            break;
        }
        // NCFs: none new over the block's reads, and none after its reset that the batch's first reset didn't have
        let base = *first_ncf.get_or_insert(r.ncf0);
        let rose = |a: [Option<u32>; 2], z: [Option<u32>; 2]| -> Option<Vec<u32>> {
            let mut n = vec![];
            for i in 0..2 {
                let (Some(x), Some(y)) = (a[i], z[i]) else { return None };
                n.extend((0..32).filter(|k| y & !x & 1 << k != 0).map(|k| 32 * i as u32 + k));
            }
            Some(n)
        };
        let over_reads = rose(r.ncf0, r.ncf1);
        let over_resets = rose(base, r.ncf0);
        let (mut matched, mut miss) = (0usize, vec![]);
        for q in &rs {
            let Some(v) = m.reg_value(q, &r.got).or_else(|| r.subs.get(*q).copied()) else { continue };
            let x = &want[*q];
            if v & x.mask == x.value & x.mask {
                matched += 1;
            } else {
                miss.push(json!({"name": q, "addr": hex(m.regs[*q].addr), "read": format!("{v:#x}"), "expect": format!("{:#x}", x.value), "mask": format!("{:#x}", x.mask), "differs": format!("{:#x}", (v ^ x.value) & x.mask), "from": x.from}));
            }
        }
        let read = matched + miss.len();
        (n_read, n_match, n_miss) = (n_read + read, n_match + matched, n_miss + miss.len());
        let names: Vec<&str> = miss.iter().filter_map(|d| d["name"].as_str()).map(|n| n.split_once('.').map_or(n, |x| x.1)).collect();
        let shown = if names.is_empty() { String::new() } else { format!(": {}{}", names.iter().take(6).copied().collect::<Vec<_>>().join(" "), if names.len() > 6 { format!(" +{}", names.len() - 6) } else { String::new() }) };
        let mut extra = vec![];
        if r.off {
            extra.push(format!("{} MDIS 1, the rest not read", mdis.as_deref().map_or("", |q| q.split_once('.').map_or(q, |x| x.1))));
        }
        if let Some((q, e)) = &r.err {
            extra.push(format!("BUS ERROR at {q} ({e})"));
            stopped = Some(format!("{b}: a bus error at {q}"));
        }
        match (&over_reads, &over_resets) {
            (Some(a), Some(z)) if a.is_empty() && z.is_empty() => {}
            (Some(a), Some(z)) => {
                let all: Vec<String> = a.iter().chain(z).map(|n| n.to_string()).collect();
                extra.push(format!("NEW NCF {} ({})", all.join(" "), if a.is_empty() { "after the reset" } else { "over the reads" }));
                stopped = Some(format!("{b}: NCF {} new", all.join(" ")));
            }
            _ => {
                extra.push("NCF_S not read".into());
                stopped = Some(format!("{b}: NCF_S not read, so a new NCF can't be ruled out"));
            }
        }
        if !r.misses.is_empty() {
            extra.push(format!("{} reset{} past the vector first ({})", r.misses.len(), if r.misses.len() == 1 { "" } else { "s" }, r.misses.iter().map(|(pc, _)| hex(*pc)).collect::<Vec<_>>().join(" ")));
        }
        let extra = if extra.is_empty() { String::new() } else { format!("; {}", extra.join(", ")) };
        ctx.say(format!("{b:<12} {read:>3} read, {matched:>3} as expected, {:>3} not{shown}{extra}", miss.len()));
        out.push(json!({"block": b, "pc": hex(r.pc), "siu_rsr": rsr, "ncf_s_after_reset": r.ncf0.map(|v| v.map(hex)), "ncf_s_after_reads": r.ncf1.map(|v| v.map(hex)), "read": read, "as_expected": matched, "mismatch": miss, "mdis_off": r.off, "bus_error": r.err.as_ref().map(|(q, e)| json!({"register": q, "error": e})), "expected_not_read": rs.len() - read, "missed_resets": misses_json(&r.misses)}));
        if stopped.is_some() {
            break;
        }
    }
    // the board back on its image, as the batch's terms say
    let (_j, osr) = on_core(j, 0, |o| {
        o.reset_run(hold)?;
        crate::clock::sleep(hold);
        o.status()
    })?;
    ctx.say(format!("{done} blocks; {n_read} registers read, {n_match} as expected, {n_miss} not; reset to run the image at the end (OSR {osr})"));
    ctx.put("expect", path);
    ctx.put("not_in_svd", unknown);
    ctx.put("dory_skips", skipped.iter().map(|(q, w)| ((*q).clone(), json!(w))).collect::<serde_json::Map<_, _>>());
    ctx.put("blocks", out);
    ctx.put("stopped", stopped.clone());
    ctx.put("next", if stopped.is_none() { next.clone() } else { None });
    match stopped {
        Some(why) => {
            ctx.warn(format!("the batch stopped: {why}"));
            Err(Fail::new(if refused_at { "refused_by_policy" } else { "target_fault" }, format!("periph: --at-reset: stopped, {why}")))
        }
        None => {
            if let Some(n) = &next {
                ctx.say(format!("next chunk: --from {n}"));
            }
            Ok(())
        }
    }
}

/// Blocks --survey leaves out unless named: PASS is the password and life-cycle block (no passwords touched)
const SURVEY_LEFT_OUT: &[&str] = &["PASS"];

/// The OSR bits that say Core0 has stopped running the image (WAIT isn't one: an image can wait for an interrupt)
const SURVEY_STOPPED: u16 = e200::osr::DEBUG | e200::osr::CHKSTOP | e200::osr::HALT | e200::osr::STOP | e200::osr::RESET;
const SURVEY_PC_EVERY: usize = 10;

/// `periph --survey` (G9214) with the coordinator's limits (H's P403 / G8530: a read of a halted module machine-checked
/// the core): halted and MDIS=1 blocks skipped, a block's reads stop at its first bus error, and Core0's PC FIFO
/// sampled at the start, every 10 blocks and at the end; a core that stops ends the survey
fn periph_survey(ctx: &mut Ctx, m: &dory_probe::e200_audit::Model, mut j: J, blocks: &std::collections::BTreeSet<String>, halted: &std::collections::BTreeMap<String, String>) -> Result<(), Fail> {
    use dory_probe::e200_audit as au;
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_watch as watch;
    use std::collections::{BTreeMap, BTreeSet};
    let from = ctx.get("--from").map(|x| x.trim().to_ascii_uppercase());
    let max = ctx.get("--max-blocks").map(|x| x.parse::<usize>()).transpose().map_err(|_| Fail::usage("periph: --max-blocks N"))?.unwrap_or(usize::MAX);
    if max == 0 {
        return Err(Fail::usage("periph: --max-blocks is at least 1"));
    }
    let all: Vec<&String> = blocks.iter().collect();
    let start = match &from {
        Some(f) => all.iter().position(|b| b.to_ascii_uppercase() >= *f).ok_or_else(|| Fail::usage(format!("periph: --from {f}: no block at or after it")))?,
        None => 0,
    };
    let chunk: Vec<&String> = all[start..].iter().take(max).copied().collect();
    let next = all.get(start + chunk.len()).map(|b| b.to_string());
    // a PC check: a few PC FIFO reads and the OSR; `base` is the start's set of newest targets
    let check = |j: J, n: usize| -> Result<(J, (Vec<u32>, e200::Osr)), Error> {
        on_core(j, 0, |o| {
            let mut pcs = vec![];
            for _ in 0..n {
                pcs.push(watch::pcfifo(o)?[7]);
            }
            Ok((pcs, o.status()?))
        })
    };
    let mut checks = vec![];
    let (j2, (pcs, osr)) = check(j, 50)?;
    j = j2;
    let base: BTreeSet<u32> = pcs.iter().copied().collect();
    let say_check = |ctx: &mut Ctx, at: &str, pcs: &[u32], osr: e200::Osr, base: &BTreeSet<u32>| -> bool {
        let seen: BTreeSet<u32> = pcs.iter().copied().collect();
        let new: Vec<String> = seen.difference(base).map(|p| hex(*p)).collect();
        let stuck = seen.len() == 1 && !new.is_empty();
        let stopped = osr.0 & SURVEY_STOPPED != 0 || stuck;
        let list: Vec<String> = seen.iter().take(6).map(|p| hex(*p)).collect();
        ctx.say(format!(
            "PC check {at}: {} reads, {} targets ({}{}), OSR {osr}{}",
            pcs.len(),
            seen.len(),
            list.join(" "),
            if seen.len() > 6 { " .." } else { "" },
            if stopped { if stuck { ": every read at one target not seen at the start, so the core looks stuck" } else { ": the core isn't running the image" } } else { "" }
        ));
        stopped
    };
    let stopped0 = say_check(ctx, "at the start", &pcs, osr, &base);
    checks.push(json!({"at": "start", "pcs": pcs.iter().map(|p| hex(*p)).collect::<Vec<_>>(), "osr": format!("{:#05x}", osr.0), "stopped": stopped0}));
    if stopped0 {
        return Err(Fail::new("refused_by_policy", "periph: --survey: Core0 isn't running the image at the start, so there's nothing to check the reads against"));
    }
    let mut out = vec![];
    let (mut n_read, mut n_diff, mut n_err, mut done) = (0usize, 0usize, 0usize, 0usize);
    let mut stopped_after: Option<String> = None;
    for (k, b) in chunk.iter().enumerate() {
        let b = b.to_string();
        if let Some(g) = halted.get(&b) {
            let by_name = m.name_gates.contains(&b);
            ctx.say(format!("{b:<12} halted by {g} ({}): not read{}", if g.contains("&&") { "each 1" } else { "1" }, if by_name { " (the gate from the field's name; the model has none)" } else { "" }));
            out.push(json!({"block": b, "halted_by": g, "gate_from_name": by_name}));
        } else {
            let mut rs: Vec<&String> = m.regs.keys().filter(|q| au::block_of(q) == b.as_str()).collect();
            rs.sort_by_key(|q| (m.regs[*q].addr, (*q).clone()));
            // MDIS first, where the block has one: a disabled module's other registers aren't served
            let mdis = rs.iter().find(|q| m.regs[**q].fields.contains_key("MDIS")).map(|q| q.to_string());
            if let Some(q) = &mdis {
                rs.retain(|r| *r != q);
                rs.insert(0, m.regs.keys().find(|k| *k == q).unwrap());
            }
            let effects: BTreeSet<String> = rs.iter().filter(|q| m.read_effects.contains(**q)).map(|q| q.to_string()).collect();
            // registers the model says aren't there (EQADC_TST, XBAR PRS5, M's sweep R): a read would bus-error
            let gone: BTreeSet<String> = rs.iter().filter(|q| m.absent.contains(**q)).map(|q| q.to_string()).collect();
            // registers Dory doesn't read on this part (FlexCAN RXFIR, G9831)
            let kept: BTreeSet<String> = rs.iter().filter(|q| m.no_read.contains_key(**q)).map(|q| q.to_string()).collect();
            let order: Vec<String> = rs.iter().filter(|q| !effects.contains(**q) && !gone.contains(**q) && !kept.contains(**q)).map(|q| q.to_string()).collect();
            let words: Vec<(String, Vec<u32>)> = order.iter().map(|q| (q.clone(), m.words_for(&BTreeSet::from([q.clone()])).0.into_iter().collect())).collect();
            let mdis_name = mdis.clone();
            let (j2, (got, err, off)) = on_core(j, 0, |o| {
                let mut got: BTreeMap<u32, u32> = BTreeMap::new();
                for (q, ws) in &words {
                    for w in ws {
                        if got.contains_key(w) {
                            continue;
                        }
                        match o.nexus_read_words(*w, 1, dory_probe::e200_nexus::Size::Word) {
                            Ok(v) => {
                                got.insert(*w, v[0]);
                            }
                            Err(e) => return Ok((got, Some((q.clone(), e.to_string().trim_start_matches("transport: ").to_string())), false)),
                        }
                    }
                    if Some(q) == mdis_name.as_ref() && m.field_value(&format!("{q}.MDIS"), &got) == Some(1) {
                        return Ok((got, None, true));
                    }
                }
                Ok((got, None, false))
            })?;
            j = j2;
            let (mut at_reset, mut differ) = (0usize, vec![]);
            for q in &order {
                match m.reg_value(q, &got) {
                    Some(v) if v == m.regs[q].reset as u64 => at_reset += 1,
                    Some(v) => differ.push(json!({"name": q, "value": format!("{v:#x}"), "reset": format!("{:#x}", m.regs[q].reset)})),
                    None => {}
                }
            }
            let read = at_reset + differ.len();
            let left = order.len() - read;
            (n_read, n_diff) = (n_read + read, n_diff + differ.len());
            if off {
                ctx.say(format!("{b:<12} {} MDIS 1: the module is disabled, the rest not read", mdis.as_deref().unwrap_or("")));
                out.push(json!({"block": b, "mdis": mdis, "disabled": true, "read": read}));
            } else {
                let names: Vec<&str> = differ.iter().filter_map(|d| d["name"].as_str()).map(|n| n.split_once('.').map_or(n, |x| x.1)).collect();
                let shown = if names.is_empty() { String::new() } else { format!(": {}{}", names.iter().take(6).copied().collect::<Vec<_>>().join(" "), if names.len() > 6 { format!(" +{}", names.len() - 6) } else { String::new() }) };
                let mut extra = vec![];
                if let Some((q, e)) = &err {
                    n_err += 1;
                    extra.push(format!("stopped at the first bus error, {q} ({e}), {left} not read"));
                }
                if !effects.is_empty() {
                    extra.push(format!("{} skipped (read side effect)", effects.len()));
                }
                if !gone.is_empty() {
                    extra.push(format!("{} absent in the model", gone.len()));
                }
                for q in &kept {
                    if kept.len() <= 4 {
                        extra.push(format!("{} not read (its host read can machine-check, G9831)", q.split_once('.').map_or(q.as_str(), |x| x.1)));
                    }
                }
                if kept.len() > 4 {
                    extra.push(format!("{} FlexCAN RAM-backed registers not read (a host read can machine-check, G9831, G9845)", kept.len()));
                }
                let extra = if extra.is_empty() { String::new() } else { format!("; {}", extra.join(", ")) };
                ctx.say(format!("{b:<12} {read:>3} read, {at_reset:>3} at reset, {:>3} not{shown}{extra}", differ.len()));
                out.push(json!({"block": b, "read": read, "at_reset": at_reset, "differ": differ, "bus_error": err.as_ref().map(|(q, e)| json!({"register": q, "error": e})), "not_read": left, "side_effect_skipped": effects.into_iter().collect::<Vec<_>>(), "absent": gone.into_iter().collect::<Vec<_>>(), "kept_out": kept.into_iter().collect::<Vec<_>>()}));
            }
        }
        done = k + 1;
        let last = done == chunk.len();
        if done % SURVEY_PC_EVERY == 0 || last {
            let (j2, (pcs, osr)) = check(j, 20)?;
            j = j2;
            let at = if last { format!("at the end, after {b}") } else { format!("after {done} blocks, the last {b}") };
            let st = say_check(ctx, &at, &pcs, osr, &base);
            checks.push(json!({"at": b, "blocks": done, "pcs": pcs.iter().map(|p| hex(*p)).collect::<Vec<_>>(), "osr": format!("{:#05x}", osr.0), "stopped": st}));
            if st {
                stopped_after = Some(b.clone());
                break;
            }
        }
    }
    let halted_here = chunk.iter().take(done).filter(|b| halted.contains_key(b.as_str())).count();
    ctx.say(format!("{done} blocks, {halted_here} halted; {n_read} registers read, {n_diff} not at reset, {n_err} blocks stopped at a bus error; over Core0's Nexus, the core left running"));
    if let Some(n) = &next {
        if stopped_after.is_none() {
            ctx.say(format!("next chunk: --from {n}"));
        }
    }
    ctx.put("blocks", out);
    ctx.put("halted_blocks", chunk.iter().take(done).filter(|b| halted.contains_key(b.as_str())).map(|b| b.to_string()).collect::<Vec<_>>());
    ctx.put("pc_checks", checks);
    ctx.put("next", next.clone());
    if let Some(b) = stopped_after {
        ctx.put("stopped_after", b.clone());
        return Err(Fail::new("stopped", format!("periph: --survey: Core0 stopped running the image; the survey ended, the last block read {b}")));
    }
    Ok(())
}

/// `e200 audit` (G8473): dulse's field rules against a running image's registers, read over Nexus
pub fn audit(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_audit as au;
    use dory_probe::e200_multi::on_core;
    use std::collections::{BTreeMap, BTreeSet};
    let hw = ctx.get("--model").map(std::path::PathBuf::from).or_else(|| std::env::var_os("DULSE_HW").map(std::path::PathBuf::from)).ok_or_else(|| Fail::usage("audit: --model DULSE/hw (or DULSE_HW): a dulse checkout's hw directory, for the SVD and the protocols files"))?;
    let t0 = Instant::now();
    let m = au::load(&hw, "mpc5777c").map_err(|e| Fail::new("unsupported", format!("audit: {e}")))?;
    let want: Vec<String> = ctx.get("--block").map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    let (judged, kinds) = au::plan(&m, &want);
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("audit: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let blocks: BTreeSet<String> = judged.iter().flat_map(|(_, need)| need.iter().map(|q| au::block_of(q).to_string())).collect();
    // the halt gates first: a halted block's accesses aren't served, so it isn't read
    let gates: BTreeSet<String> = blocks.iter().filter_map(|b| m.halt_gate.get(b)).flat_map(|g| m.gate_regs(g)).collect();
    let (gate_words, _) = m.words_for(&gates);
    // the words, and whether Core0 was halted after them (AU25 run 1 audited a core `reset --halt` left halted, and
    // the line said "running")
    let read = |j: J, ws: Vec<u32>| -> Result<(J, (BTreeMap<u32, u32>, Vec<u32>, bool)), Error> {
        on_core(j, 0, |o| {
            let (mut got, mut failed) = (BTreeMap::new(), vec![]);
            for w in ws {
                match o.nexus_read_words(w, 1, dory_probe::e200_nexus::Size::Word) {
                    Ok(v) => {
                        got.insert(w, v[0]);
                    }
                    Err(_) => failed.push(w),
                }
            }
            let halted = o.status()?.debug();
            Ok((got, failed, halted))
        })
    };
    let (j2, (gw, _, _)) = read(j, gate_words.into_iter().collect())?;
    j = j2;
    let halted: BTreeSet<String> = blocks.iter().filter(|b| m.halt_gate.get(*b).is_some_and(|g| m.gate_closed(g, &gw))).cloned().collect();
    // G9218: how often the field-name safety net decided a block, so it shows when M's gates make it unneeded
    let by_name: Vec<String> = halted.iter().filter(|b| m.name_gates.contains(*b)).cloned().collect();
    if !by_name.is_empty() {
        ctx.say(format!("halted by a gate from the SIU field's name, not the model: {} ({})", by_name.len(), by_name.join(" ")));
    }
    ctx.put("name_gates_used", by_name);
    let regs: BTreeSet<String> = judged.iter().flat_map(|(_, need)| need.iter()).filter(|q| !halted.contains(au::block_of(q))).map(|q| au::reg_of(q)).collect();
    let (words, refused) = m.words_for(&regs);
    let n_words = words.len();
    let (_j, (mut got, failed, core_halted)) = read(j, words.into_iter().collect())?;
    got.extend(gw);
    let mut fb = BTreeMap::new();
    for w in &failed {
        for b in m.blocks_at(*w) {
            *fb.entry(b).or_insert(0usize) += 1;
        }
    }
    let mut rep = au::Report { rules: kinds.values().sum(), by_kind: kinds, judged: judged.len(), words_read: n_words - failed.len(), words_failed: failed.len(), failed_blocks: fb, halted_blocks: halted.iter().cloned().collect(), refused_registers: refused.iter().cloned().collect(), ..Default::default() };
    au::judge(&m, &judged, &got, &halted, &mut rep);
    let secs = t0.elapsed().as_secs_f64();
    let k = |n: &str| rep.by_kind.get(n).copied().unwrap_or(0);
    ctx.say(format!(
        "{} field rules{}: {} judged on the registers as they stand; {} are about the order of stores, {} on fields that don't hold what was stored, {} enforced by the hardware or keys, {} name something this can't read",
        rep.rules,
        if want.is_empty() { String::new() } else { format!(" for {}", want.join(", ")) },
        rep.judged,
        k("StoreOrder"),
        k("NotStored"),
        k("Hardware"),
        k("Unreadable")
    ));
    ctx.say(format!(
        "read {} words over Nexus ({} bus errors), the core {}; {:.1} s{}{}",
        rep.words_read,
        rep.words_failed,
        if core_halted { "halted" } else { "running" },
        secs,
        if rep.halted_blocks.is_empty() { String::new() } else { format!("; not read, halted by their SIU_HLTn bit: {}", rep.halted_blocks.join(" ")) },
        left_out(&m)
    ));
    if !rep.failed_blocks.is_empty() {
        ctx.say(format!("bus errors by block: {}", rep.failed_blocks.iter().map(|(b, n)| format!("{b} {n}")).collect::<Vec<_>>().join(", ")));
    }
    // A Dulse image's `__reset` MPU table is the debugger's too (Nexus reads go with Core0's rights, G8082): AU25 read
    // 68-195 of 896 words under one. Stock, with no table, bus-errors on 83 of 573 (blocks it leaves off)
    let likely_mpu = rep.words_failed > rep.words_read;
    if likely_mpu {
        ctx.say("most of it bus-errored: an MPU table on the core is the likely reason (Nexus reads have Core0's rights). For a Dulse image, `[debug] mpu = \"audit\"` in its dulse.toml gives the debugger a read of every peripheral the image stores to (dulse G8783)");
    }
    ctx.put("likely_mpu", likely_mpu);
    let (now, reset): (Vec<_>, Vec<_>) = rep.findings.iter().partition(|f| !f.at_reset);
    let (errs, warns): (Vec<_>, Vec<_>) = now.into_iter().partition(|f| !f.warning);
    ctx.say(format!(
        "{} passed, {} failed ({} errors, {} warnings), {} unknown (a value not read), {} at the field's reset value (listed last)",
        rep.passed,
        errs.len() + warns.len(),
        errs.len(),
        warns.len(),
        rep.unknown,
        rep.at_reset
    ));
    let rs = reset.len();
    for (k, f) in errs.iter().chain(warns.iter()).chain(reset.iter()).enumerate() {
        if k == errs.len() + warns.len() && rs > 0 {
            ctx.say("at the SVD's reset value (nothing seen stored it: a block not set up, or a value the boot or the hardware put there):");
        }
        let w = m.field(&f.rule).map(|(r, _)| format!(" at {:#010x}", r.addr)).unwrap_or_default();
        ctx.say(format!("  {} {}{w}: {}", if f.warning { "warning" } else { "error" }, f.rule, f.what));
        if !f.fix.is_empty() {
            ctx.say(format!("    fix: {}", f.fix));
        }
        if !f.cite.is_empty() {
            ctx.say(format!("    {}", f.cite));
        }
        if !f.at_reset {
            ctx.findings.push(format!("{} {}: {}", if f.warning { "warning" } else { "error" }, f.rule, f.what));
        }
    }
    if ctx.flag("--passed") {
        for (i, _) in &judged {
            let r = &m.rules[*i];
            if !rep.findings.iter().any(|f| f.rule == r.key) {
                ctx.say(format!("  judged: {}", r.key));
            }
        }
    }
    ctx.put("audit", &rep);
    ctx.put("seconds", secs);
    Ok(())
}

/// `e200 intc` (G8865): the INTC as it stands, read over Core0's Nexus with nothing halted or written. IACKR and EOIR
/// are never read. With dulse's model (--model or DULSE_HW) the vectors are named and their enables read
pub fn intc(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_audit as au;
    use dory_probe::e200_intc as ic;
    use dory_probe::e200_multi::on_core;
    use std::collections::{BTreeMap, BTreeSet};
    let hw = ctx.get("--model").map(std::path::PathBuf::from).or_else(|| std::env::var_os("DULSE_HW").map(std::path::PathBuf::from));
    let model = match &hw {
        Some(h) => {
            let m = au::load(h, "mpc5777c").map_err(|e| Fail::new("unsupported", format!("intc: {e}")))?;
            let v = ic::load_vectors(h, "mpc5777c").map_err(|e| Fail::new("unsupported", format!("intc: {e}")))?;
            Some((m, v))
        }
        None => None,
    };
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("intc: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    // the enables' registers, less halted blocks (their gates read first) and read effects
    let (mut gate_words, mut want) = (BTreeSet::new(), BTreeSet::new());
    if let Some((m, v)) = &model {
        let regs: BTreeSet<String> = v.enables.values().flatten().map(|f| au::reg_of(f)).collect();
        let blocks: BTreeSet<String> = regs.iter().map(|r| au::block_of(r).to_string()).collect();
        let gates: BTreeSet<String> = blocks.iter().filter_map(|b| m.halt_gate.get(b)).flat_map(|g| m.gate_regs(g)).collect();
        gate_words = m.words_for(&gates).0;
        want = regs;
    }
    let read = |j: J, ws: Vec<u32>, runs: Vec<(u32, usize)>| -> Result<(J, (BTreeMap<u32, u32>, Vec<u32>, bool)), Error> {
        on_core(j, 0, |o| {
            let (mut got, mut failed) = (BTreeMap::new(), vec![]);
            for (a, n) in runs {
                match o.nexus_read_words(a, n, dory_probe::e200_nexus::Size::Word) {
                    Ok(v) => got.extend(v.into_iter().enumerate().map(|(k, w)| (a + 4 * k as u32, w))),
                    Err(_) => failed.push(a),
                }
            }
            for w in ws {
                if ic::NEVER.contains(&w) {
                    continue;
                }
                match o.nexus_read_words(w, 1, dory_probe::e200_nexus::Size::Word) {
                    Ok(v) => {
                        got.insert(w, v[0]);
                    }
                    Err(_) => failed.push(w),
                }
            }
            let halted = o.status()?.debug();
            Ok((got, failed, halted))
        })
    };
    let (j2, (gw, _, _)) = read(j, gate_words.into_iter().collect(), vec![])?;
    j = j2;
    let mut halted_blocks = BTreeSet::new();
    let mut refused = BTreeSet::new();
    let mut words = BTreeSet::new();
    let mut never_read: BTreeSet<String> = BTreeSet::new();
    if let Some((m, _)) = &model {
        halted_blocks = want.iter().map(|r| au::block_of(r).to_string()).filter(|b| m.halt_gate.get(b).is_some_and(|g| m.gate_closed(g, &gw))).collect();
        let regs: BTreeSet<String> = want.iter().filter(|r| !halted_blocks.contains(au::block_of(r))).cloned().collect();
        let (w, r) = m.words_for(&regs);
        // IACKR/EOIR are never read, whatever the model says (an IACKR read acknowledges)
        never_read = regs.iter().filter(|q| m.regs.get(*q).is_some_and(|x| ic::NEVER.contains(&(x.addr & !3)))).cloned().collect();
        words = w.into_iter().filter(|a| !ic::NEVER.contains(a)).collect();
        refused = r;
    }
    let n_enable_words = words.len();
    let (_j, (got, failed, core_halted)) = read(j, words.into_iter().collect(), ic::runs().to_vec())?;
    let Some(i) = ic::Intc::decode(&got) else {
        return Err(Fail::new("transport", format!("intc: the INTC's words didn't all read (bus errors at {}): an MPU table, or the INTC off", failed.iter().map(|a| format!("{a:#010x}")).collect::<Vec<_>>().join(" "))));
    };
    let mode = |c: u32| if i.hven(c) { "hardware vector mode".to_string() } else { format!("software vector mode ({}-byte entries)", if i.vtes(c) { 8 } else { 4 }) };
    ctx.say(format!("INTC MCR {:#010x}: Core0 {}, Core1 {}; CPR Core0 {}, Core1 {} (the core {})", i.mcr, mode(0), mode(1), i.cpr[0] & 0xF, i.cpr[1] & 0xF, if core_halted { "halted" } else { "running" }));
    ctx.say("(IACKR and EOIR not read: an IACKR read acknowledges in software vector mode)");
    let empty = ic::Vectors::default();
    let v = model.as_ref().map(|(_, v)| v).unwrap_or(&empty);
    let en = |f: &str| model.as_ref().and_then(|(m, _)| m.field_value(f, &got));
    let srcs = ic::sources(&i, v, &en);
    let with_pri: Vec<&ic::Source> = srcs.iter().filter(|s| s.pri > 0).collect();
    let count = |sel: u8| with_pri.iter().filter(|s| s.sel == sel).count();
    ctx.say(format!("{} sources with a priority: {} Core0, {} Core1, {} both{}", with_pri.len(), count(0), count(1), count(3), if count(2) > 0 { format!(", {} PRC_SEL 2 (reserved)", count(2)) } else { String::new() }));
    let line = |s: &ic::Source| {
        // up to four fields by name, more by register (FCCU's alarm enables are 48)
        let brief = |fs: Vec<&String>| -> String {
            if fs.len() <= 4 {
                return fs.iter().map(|f| f.as_str()).collect::<Vec<_>>().join(", ");
            }
            let mut by: BTreeMap<String, usize> = BTreeMap::new();
            for f in fs {
                *by.entry(au::reg_of(f)).or_insert(0) += 1;
            }
            by.iter().map(|(r, n)| format!("{r} ({n} fields)")).collect::<Vec<_>>().join(", ")
        };
        let on: Vec<&String> = s.enables.iter().filter(|(_, x)| x.is_some_and(|x| x != 0)).map(|(f, _)| f).collect();
        let unread: Vec<&String> = s.enables.iter().filter(|(_, x)| x.is_none()).map(|(f, _)| f).collect();
        let what = match s.verdict {
            ic::Verdict::Live if s.enables.is_empty() => "no enable field in the model".to_string(),
            ic::Verdict::Live => format!("enabled: {}", brief(on)),
            ic::Verdict::NotEnabled => format!("not enabled at the source ({} enable{} read 0)", s.enables.len(), if s.enables.len() == 1 { "" } else { "s" }),
            ic::Verdict::Unread => format!("enables not read: {}", brief(unread)),
            ic::Verdict::EnabledPri0 => format!("enabled at the source, PRI 0: {}", brief(on)),
        };
        format!("  vec {:3} {:<20} PRI {:2} {:<6} {what}", s.vector, s.name.as_deref().unwrap_or("?"), s.pri, ic::sel_name(s.sel))
    };
    for s in &with_pri {
        ctx.say(line(s));
    }
    let pri0: Vec<&ic::Source> = srcs.iter().filter(|s| s.verdict == ic::Verdict::EnabledPri0).collect();
    if !pri0.is_empty() {
        ctx.say(format!("{} enabled at the source with PRI 0 (the INTC never takes these: polled, a DMA request, or no PSR write):", pri0.len()));
        for s in &pri0 {
            ctx.say(line(s));
        }
    }
    let sw: Vec<String> = (0..8).filter(|k| i.sscir[*k] & 1 != 0).map(|k| k.to_string()).collect();
    if !sw.is_empty() {
        ctx.say(format!("software interrupts pending (SSCIR CLR set): {}", sw.join(" ")));
    }
    if model.is_none() {
        ctx.say("no model: vectors by number only (--model DULSE/hw or DULSE_HW names them and reads their enables)");
    } else {
        let mut fb: BTreeMap<String, usize> = BTreeMap::new();
        if let Some((m, _)) = &model {
            for w in failed.iter().filter(|a| !(ic::BASE..ic::BASE + 0x240).contains(*a)) {
                for b in m.blocks_at(*w) {
                    *fb.entry(b).or_insert(0) += 1;
                }
            }
        }
        let n_failed = failed.iter().filter(|a| !(ic::BASE..ic::BASE + 0x240).contains(*a)).count();
        ctx.say(format!(
            "enables: {} words read{}{}{}{}{}",
            n_enable_words - n_failed,
            model.as_ref().map(|(m, _)| left_out(m)).unwrap_or_default(),
            if halted_blocks.is_empty() { String::new() } else { format!("; not read, halted by their SIU_HLTn bit: {}", halted_blocks.iter().cloned().collect::<Vec<_>>().join(" ")) },
            if fb.is_empty() { String::new() } else { format!("; bus errors: {}", fb.iter().map(|(b, n)| format!("{b} {n}")).collect::<Vec<_>>().join(", ")) },
            if refused.is_empty() { String::new() } else { format!("; not read, a read has side effects: {}", refused.iter().cloned().collect::<Vec<_>>().join(" ")) },
            if never_read.is_empty() { String::new() } else { format!("; never read here (an IACKR read acknowledges): {}", never_read.iter().cloned().collect::<Vec<_>>().join(" ")) },
        ));
    }
    for s in &srcs {
        match s.verdict {
            ic::Verdict::NotEnabled => ctx.findings.push(format!("vector {} {}: PRI {} but not enabled at the source", s.vector, s.name.as_deref().unwrap_or("?"), s.pri)),
            ic::Verdict::EnabledPri0 => ctx.findings.push(format!("vector {} {}: enabled at the source with PRI 0", s.vector, s.name.as_deref().unwrap_or("?"))),
            _ => {}
        }
        if s.sel == 2 && s.pri > 0 {
            ctx.findings.push(format!("vector {}: PRC_SEL 2, reserved", s.vector));
        }
    }
    ctx.put("intc", &i);
    ctx.put("sources", &srcs);
    ctx.put("core_halted", core_halted);
    Ok(())
}

/// The SIU_IMUX registers the MPC5777C has (SVD: 0x1200 + 4n, no 6, 8, 9 or 11)
const IMUX: [u32; 9] = [0, 1, 2, 3, 4, 5, 7, 10, 12];

/// A pad by number, or by a pin name from the part file: its GPDI byte (0xE00 + n) is where `read` and `bit` point
fn pad_of(name: &str) -> Result<u32, Fail> {
    if let Ok(n) = crate::cli::num(name) {
        return if n < 512 { Ok(n) } else { Err(Fail::usage(format!("pad {n}: the SIU has pads 0-511"))) };
    }
    let p = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.pins.clone());
    let d = p.as_ref().and_then(|p| p.pin.iter().find(|d| d.name.eq_ignore_ascii_case(name)));
    match d {
        Some(d) if (0xC3F9_0E00..0xC3F9_1000).contains(&d.read) => Ok(d.read - 0xC3F9_0E00 + 3 - d.bit as u32 / 8),
        _ => Err(Fail::usage(format!("{name}: not a pad number or a pin name in the mpc5777c part file"))),
    }
}

pub fn pins(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_nexus::Size;
    let names: Vec<String> = ctx.get("PADS").unwrap_or_default().split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
    let mut pads = names.iter().map(|n| pad_of(n)).collect::<Result<Vec<_>, _>>()?;
    // a pad asked for twice (its number and its name, say) gets one row
    let mut seen = std::collections::HashSet::new();
    pads.retain(|p| seen.insert(*p));
    attached(ctx, |ctx, o, id| {
        if id & 0x0FFF_FFFF != 0x0837_701D {
            return Err(Fail::usage(format!("pins: an MPC5777C (IDCODE {id:#010x} isn't one)")));
        }
        let mut rd = |a: u32| -> Result<u32, Fail> { Ok(o.nexus_read_words(a & !3, 1, Size::Word)?[0]) };
        let mut rows = vec![];
        ctx.say("pad  name       PCR     PA OBE IBE ODE pull       GPDO GPDI");
        let part = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.pins.clone());
        let known = |n: u32| part.as_ref().and_then(|p| p.pin.iter().find(|d| (0xC3F9_0E00..0xC3F9_1000).contains(&d.read) && d.read - 0xC3F9_0E00 + 3 - d.bit as u32 / 8 == n)).map(|d| d.name.clone());
        for (given, &n) in names.iter().zip(&pads) {
            let name = known(n).unwrap_or_else(|| if crate::cli::num(given).is_ok() { "-".into() } else { given.clone() });
            let a = 0xC3F9_0040 + 2 * n;
            let w = rd(a)?;
            let pcr = if a & 2 == 0 { w >> 16 } else { w & 0xFFFF };
            let byte = |a: u32, w: u32| (w >> (8 * (3 - (a & 3)))) & 0xFF;
            let (go, gi) = (0xC3F9_0600 + n, 0xC3F9_0E00 + n);
            let gpdo = byte(go, rd(go)?) & 1;
            let gpdi = byte(gi, rd(gi)?) & 1;
            let pa = (pcr >> 10) & 0xF;
            let bit = |b: u32| (pcr >> b) & 1;
            let pull = match (bit(1), bit(0)) {
                (0, _) => "none",
                (_, 1) => "up",
                _ => "down",
            };
            ctx.say(format!("{n:<4} {name:<10} {pcr:#06x} {pa:<2} {:<3} {:<3} {:<3} {pull:<10} {gpdo:<4} {gpdi}", bit(9), bit(8), bit(5)));
            rows.push(serde_json::json!({"pad": n, "name": name, "pcr": format!("{pcr:#06x}"), "pa": pa, "obe": bit(9) == 1, "ibe": bit(8) == 1, "ode": bit(5) == 1, "pull": pull, "gpdo": gpdo, "gpdi": gpdi}));
        }
        let mut imux = serde_json::Map::new();
        let mut line = vec![];
        for n in IMUX {
            let v = rd(0xC3F9_1200 + 4 * n)?;
            imux.insert(format!("imux{n}"), hex(v).into());
            line.push(format!("IMUX{n} {v:#010x}"));
        }
        ctx.say(line.join("  "));
        ctx.put("pads", rows);
        ctx.put("imux", imux);
        Ok(())
    })
}

/// `e200 powercycle pre|post`: the steps around an owner's power cycle with Dory left on the header (G8863)
pub fn powercycle(ctx: &mut Ctx) -> Result<(), Fail> {
    let step = ctx.get("STEP").unwrap_or_default().to_string();
    if step != "pre" && step != "post" {
        return Err(Fail::usage(format!("powercycle {step}: pre or post")));
    }
    let Some((pin, _)) = ctx.bench.tap_enable else {
        return Err(Fail::usage("powercycle: needs --tap-enable (the Dory pin on JCOMP), so pre can let it go and post raise it"));
    };
    let s = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.clone()).ok_or_else(|| Fail::new("unsupported", "no [safety] in the mpc5777c part file"))?;
    // the firmware and this dory: the pairing `info` checks
    let i = dory_probe::link::Info::read(&mut *ctx.bench.link_unchecked()?)?;
    let (lo, hi) = (dory_probe::link::OPS_MIN, dory_probe::link::OPS);
    let paired = (lo..=hi).contains(&i.ops);
    let build = i.build_name();
    ctx.say(format!("firmware {build}, op table {}: {}", i.ops, if paired { "this dory drives it" } else { "this dory doesn't drive it (dory info)" }));
    ctx.put("firmware", json!({"build": build, "ops": i.ops, "paired": paired}));
    if !paired {
        return Err(Fail::new("firmware_mismatch", format!("op table {} outside this dory's {lo}..{hi}: `dory info` says what to do", i.ops)));
    }
    let pre: Option<serde_json::Value> = match (step.as_str(), ctx.get("--state").map(str::to_string)) {
        ("post", Some(f)) => Some(serde_json::from_str(&ctx.read_text(&f)?).map_err(|e| Fail::usage(format!("--state {f}: {e}")))?),
        _ => None,
    };
    // pre lets JCOMP go at the end (cli.rs Bench's drop; not while Core0 is halted, finish() keeps it then), so no
    // freeze notice either
    ctx.bench.tap_release |= step == "pre";
    let (halted, r) = attached_with(ctx, false, |_, o, id| {
        if id & 0x0FFF_FFFF != 0x0837_701D {
            return Err(Fail::usage(format!("powercycle: an MPC5777C (IDCODE {id:#010x} isn't one)")));
        }
        Ok((o.halted(), dory_probe::e200_safety::read(o, &s)?))
    })?;
    let (lines, v) = dory_probe::e200_safety::report(&r, &s);
    let rsr = lines.iter().find(|l| l.starts_with("SIU_RSR")).cloned().unwrap_or_default();
    let set: Vec<u32> = (0..64).filter(|n| r.ncf_s[(n / 32) as usize].is_some_and(|w| w >> (n % 32) & 1 != 0)).collect();
    ctx.say(format!("Core0 {}; {rsr}; NCFs set: {}", if halted { "halted" } else { "running" }, if set.is_empty() { "none".into() } else { set.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ") }));
    ctx.put("halted", halted);
    ctx.put("siu_rsr", v["siu_rsr"].clone());
    ctx.put("ncf_set", &set);
    if step == "pre" {
        if halted {
            return Err(Fail::new("refused_by_policy", "Core0 is halted: JCOMP stays up while a core is halted (go first, or power-cycle with it up)"));
        }
        if let Some(f) = ctx.get("--state").map(str::to_string) {
            let st = json!({"firmware": build, "ops": i.ops, "siu_rsr": v["siu_rsr"], "ncf_set": set});
            ctx.write_file(&f, serde_json::to_string_pretty(&st).unwrap_or_default())?;
            ctx.put("state", f);
        }
        // the JTAG pins are inputs after every command already (DAP_Disconnect)
        ctx.say(format!("JCOMP (GP{pin}) let go: an input now, and TCK, TMS, TDI, TDO and RESET_B are inputs too. Power the board off and on, then `dory e200 powercycle post`"));
        ctx.put("released", true);
        return Ok(());
    }
    // post
    let rsr_v = r.rsr.unwrap_or(0);
    let power_on = rsr_v & (1 << 31 | 1 << 18) != 0;
    ctx.say(if power_on {
        "a power-on: SIU_RSR has PORS or STCURS (on this board a power-on shows as STCURS: the off-line self-test's watchdog reset follows it)".to_string()
    } else {
        "no power-on in SIU_RSR (neither PORS nor STCURS): the part may not have lost power".to_string()
    });
    ctx.put("power_on", power_on);
    if halted {
        ctx.say("Core0 is halted (expected running after a power cycle)");
    }
    if let Some(p) = pre {
        let fw = p["firmware"].as_str().unwrap_or("");
        let same = fw == build;
        ctx.say(if same { format!("firmware as before ({fw})") } else { format!("firmware changed: {fw} before, {build} now") });
        ctx.put("firmware_same", same);
        let before: Vec<u32> = p["ncf_set"].as_array().into_iter().flatten().filter_map(|x| x.as_u64().map(|x| x as u32)).collect();
        let new: Vec<u32> = set.iter().copied().filter(|n| !before.contains(n)).collect();
        let gone: Vec<u32> = before.iter().copied().filter(|n| !set.contains(n)).collect();
        let l = |v: &[u32]| if v.is_empty() { "none".to_string() } else { v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ") };
        ctx.say(format!("NCFs new since pre: {}; gone: {}", l(&new), l(&gone)));
        ctx.put("ncf_new", &new);
        ctx.put("ncf_gone", &gone);
    }
    Ok(())
}

/// The part file's pads: every pin whose GPDI byte the list gives
fn part_pads() -> Vec<(u32, String)> {
    let p = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.pins.clone());
    p.map(|p| p.pin.iter().filter(|d| (0xC3F9_0E00..0xC3F9_1000).contains(&d.read)).map(|d| (d.read - 0xC3F9_0E00 + 3 - d.bit as u32 / 8, d.name.clone())).collect()).unwrap_or_default()
}

/// `e200 pins follow PAD` (src/e200_follow.rs): drive one pad, say which follow
pub fn pins_follow(ctx: &mut Ctx) -> Result<(), Fail> {
    let pad = pad_of(ctx.get("PAD").unwrap_or_default())?;
    let named = part_pads();
    let pads: Vec<u32> = match ctx.get("--pads") {
        Some(t) => t.split(',').map(|x| x.trim()).filter(|x| !x.is_empty()).map(pad_of).collect::<Result<_, _>>()?,
        None => named.iter().map(|p| p.0).collect(),
    };
    if pads.is_empty() {
        return Err(Fail::usage("follow: no pads to read (the part file has no [pins] list; give --pads)"));
    }
    let n = ctx.num("--toggles").unwrap_or(4).clamp(1, 100);
    let levels: Vec<u8> = (0..2 * n).map(|i| if i % 2 == 0 { 1 } else { 0 }).collect();
    let name = |p: u32| named.iter().find(|q| q.0 == p).map(|q| q.1.clone()).unwrap_or_else(|| "-".into());
    let r = attached(ctx, |_, o, id| {
        if id & 0x0FFF_FFFF != 0x0837_701D {
            return Err(Fail::usage(format!("pins follow: an MPC5777C (IDCODE {id:#010x} isn't one)")));
        }
        Ok(dory_probe::e200_follow::follow(o, pad, &pads, &levels)?)
    })?;
    let r = r.map_err(|why| Fail::new("refused_by_policy", why))?;
    let others: Vec<u32> = r.follow.iter().copied().filter(|&p| p != pad).collect();
    ctx.say(format!("drove pad {pad} ({}) {} times high and low; read {} pads", name(pad), n, pads.len()));
    if !r.follow.contains(&pad) {
        ctx.say(format!("pad {pad} didn't read its own drive back: something holds it (a short to a supply, or a stronger driver)"));
    }
    if others.is_empty() {
        ctx.say("no other pad follows it");
    }
    for p in &others {
        ctx.say(format!("follows: pad {p} ({})", name(*p)));
    }
    for p in &r.inverse {
        ctx.say(format!("reads the opposite: pad {p} ({})", name(*p)));
    }
    for (p, col) in &r.moved {
        ctx.say(format!("moved, but not with it: pad {p} ({}) read {}", name(*p), col.iter().map(|c| c.to_string()).collect::<String>()));
    }
    ctx.say(if r.restored { "every PCR and GPDO word put back as found" } else { "NOT put back: a PCR or GPDO word reads other than as found" });
    let js = |v: &[u32]| v.iter().map(|&p| json!({"pad": p, "name": name(p)})).collect::<Vec<_>>();
    ctx.put("pad", json!({"pad": pad, "name": name(pad)}));
    ctx.put("levels", &r.levels);
    ctx.put("pads_read", pads.len());
    ctx.put("follow", js(&others));
    ctx.put("self_follows", r.follow.contains(&pad));
    ctx.put("inverse", js(&r.inverse));
    ctx.put("moved", r.moved.iter().map(|(p, c)| json!({"pad": p, "name": name(*p), "read": c})).collect::<Vec<_>>());
    ctx.put("restored", r.restored);
    if !r.restored {
        return Err(Fail::new("not_restored", "a PCR or GPDO word reads other than as found; check `e200 pins` on the pads"));
    }
    Ok(())
}

/// `e200 safety inject NCF [--reaction alarm|none]` (src/e200_safety.rs `inject`)
pub fn safety_inject(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_safety::inject::{self as inj, Reaction};
    let s = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.clone()).ok_or_else(|| Fail::new("unsupported", "no [safety] in the mpc5777c part file"))?;
    let n = ctx.num("NCF").ok_or_else(|| Fail::usage("inject: NCF"))?;
    let r = match ctx.get("--reaction") {
        Some("alarm") => Reaction::Alarm,
        Some("irq") => {
            return Err(Fail::usage(
                "--reaction irq: the FCCU's interrupts are the alarm one (--reaction alarm, which needs the ALARM state) and the NMI, which this doesn't set; an enabled fault without either would have the FOSU reset the part",
            ))
        }
        _ => Reaction::None,
    };
    if !inj::exists(n) {
        return Err(Fail::usage(format!("inject {n}: no such NCF (0-46, not 44)")));
    }
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("safety inject: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let (_, rep) = on_core(&mut j, 0, |o| inj::run(o, s.fccu, n, r))?;
    let rep = rep.map_err(|why| Fail::new("refused_by_policy", why))?;
    let stat_name = |v: u32| ["Normal", "Config", "Alarm", "Fault"].get((v & 7) as usize).copied().unwrap_or("?");
    let b = 1u32 << (n % 32);
    let cfg = |c: &inj::Cfg| json!({"ncf_e": hex(c.ncf_e), "ncf_toe": hex(c.ncf_toe), "irq_alarm_en": hex(c.irq_alarm_en), "ncfs_cfg": hex(c.ncfs_cfg), "ncf_to": c.ncf_to});
    ctx.put("ncf", n);
    ctx.put("reaction", if r == Reaction::Alarm { "alarm" } else { "none" });
    ctx.put("before", cfg(&rep.before));
    if let Some(d) = &rep.during {
        ctx.put("during", cfg(d));
    }
    ctx.put("after", cfg(&rep.after));
    ctx.put("stat", rep.stat.map(hex));
    ctx.put("irq_stat", rep.irq_stat.map(hex));
    ctx.put("ncf_s", rep.ncf_s.map(hex));
    ctx.put("ncf_s_after", hex(rep.ncf_s_after));
    ctx.put("stat_after", hex(rep.stat_after));
    ctx.put("polls_to_normal", rep.polls_to_normal);
    ctx.put("irq_stat_after", hex(rep.irq_stat_after));
    ctx.put("ctrl_in", rep.ctrl_in.map(hex));
    ctx.put("ctrl_out", rep.ctrl_out.map(hex));
    let trip = |t: &Option<inj::Trip>| t.map(|t| json!({"ctrl": t.ctrl.map(hex), "stat": hex(t.stat), "irq_stat": hex(t.irq_stat), "writes": t.writes, "us": t.us}));
    ctx.put("cfg_to_cleared", rep.cfg_to_cleared);
    ctx.put("fake_us", rep.fake_us);
    ctx.put("config_in", trip(&rep.cfg_in));
    ctx.put("config_out", trip(&rep.cfg_out));
    ctx.put("fake_ctrl", rep.fake_ctrl.map(hex));
    ctx.put("n2af", rep.n2af.map(hex));
    ctx.put("a2ff", rep.a2ff.map(hex));
    ctx.put("n2ff", rep.n2ff.map(hex));
    ctx.put("xtmr", rep.xtmr);
    ctx.put("fccu_cfg_before", hex(rep.fccu_cfg_before));
    ctx.put("fccu_cfg_after", hex(rep.fccu_cfg_after));
    ctx.put("irq_stat_before", hex(rep.irq_stat_before));
    ctx.put("irq_stat_end", hex(rep.irq_stat_end));
    let put_back = rep.after == rep.before;
    ctx.put("put_back", put_back);
    let latched = rep.ncf_s.map(|v| v & b != 0);
    let st = rep.stat.map_or("not read".to_string(), |v| format!("{} (STAT {v:#x})", stat_name(v)));
    let irq = rep.irq_stat.map_or("not read".into(), |v| if v & 2 != 0 { format!("ALRM_STAT ({v:#x})") } else { format!("no alarm interrupt ({v:#x})") });
    ctx.say(format!(
        "NCF {n} faked ({}): {st}, {irq}, its status bit {}",
        if r == Reaction::Alarm { "the alarm reaction for the run" } else { "no reaction" },
        match latched {
            Some(true) => "set",
            Some(false) => "NOT set",
            None => "not read",
        }
    ));
    // the bank read with no OP10 first (G8875): whether `safety --timeline`'s raw NCF_S reads can be trusted
    let bit = |v: Option<u32>| v.map_or("not read", |v| if v & b != 0 { "set" } else { "clear" });
    ctx.say(format!("read raw (no OP10 first): {} after the fake, {} after the clear", bit(rep.ncf_s_raw), bit(rep.ncf_s_raw_cleared)));
    ctx.put("ncf_s_raw", rep.ncf_s_raw.map(hex));
    ctx.put("ncf_s_raw_cleared", rep.ncf_s_raw_cleared.map(hex));
    let o = |v: Option<u32>| v.map_or("-".to_string(), |v| format!("{v:#x}"));
    // on the DEVB these read 0 even after an Alarm-to-Fault move (2026-12-07, 9 of 9), so they're said only when set
    if [rep.n2af, rep.a2ff, rep.n2ff].iter().any(|v| v.is_some_and(|v| v != 0)) {
        ctx.say(format!("freeze registers: N2AF {} A2FF {} N2FF {}, XTMR {}", o(rep.n2af), o(rep.a2ff), o(rep.n2ff), o(rep.xtmr)));
    }
    match rep.polls_to_normal {
        Some(k) => ctx.say(format!("cleared: Normal after {k} STAT read{}, the bit {}", if k == 1 { "" } else { "s" }, if rep.ncf_s_after & b == 0 { "clear" } else { "still set" })),
        None => ctx.say(format!("cleared, but the FCCU is still {} (STAT {:#x})", stat_name(rep.stat_after), rep.stat_after)),
    }
    if rep.during.is_some() {
        ctx.say(format!("configuration {} (NCF_E, NCF_TOE, IRQ_ALARM_EN, NCFS_CFG, NCF_TO)", if put_back { "put back as found" } else { "NOT as found" }));
        ctx.note("(FCCU_TRANS_LOCK was written with its unlock key, 0xBC, to get into CONFIG; it resets locked and stays unlocked until the next reset)");
    }
    let mut bad = vec![];
    if latched != Some(true) {
        bad.push("the fake didn't show in the status bit");
    }
    // NCF_TO is held below FOSU_COUNT (~0.49 ms) and Dory's fake-to-clear batch takes milliseconds, so the alarm
    // runs out into FAULT (no reaction there: the field 00, NMI and EOUT off) before the clear: ALRM_STAT shows the
    // Alarm was entered, A2FF names the move
    let alarmed = rep.irq_stat.is_some_and(|v| v & 2 != 0);
    let st7 = rep.stat.map(|v| v & 7);
    if r == Reaction::Alarm {
        if st7 == Some(3) && alarmed {
            ctx.say(format!("the alarm ran out into Fault before Dory's clear (NCF_TO {} IRC cycles, ~0.49 ms; the fake-to-clear batch took {} us)", inj::ALARM_TO, rep.fake_us));
        } else if st7 != Some(2) {
            bad.push("the FCCU wasn't in Alarm after the fake (nor Fault after one)");
        }
    } else if st7 != Some(0) {
        bad.push("the FCCU left Normal with the NCF disabled");
    }
    if rep.polls_to_normal.is_none() || rep.ncf_s_after & b != 0 {
        bad.push("it didn't clear");
    }
    if !put_back {
        bad.push("the configuration isn't as found");
    }
    for (t, which) in [(&rep.cfg_in, "in"), (&rep.cfg_out, "out")] {
        if let Some(t) = t {
            if t.stat & 7 != 0 {
                bad.push(if which == "in" { "the FCCU wasn't back in Normal after the CONFIG round trip in" } else { "the FCCU wasn't back in Normal after the CONFIG round trip out" });
            }
        }
    }
    // a CONFIG timeout puts every configuration register to its reset value (which can look like "as found") and
    // FCCU_CFG to 0x8, and sets CFG_TO_STAT
    if rep.fccu_cfg_after != rep.fccu_cfg_before {
        bad.push("FCCU_CFG changed (a CONFIG timeout?)");
    }
    if rep.cfg_to_cleared {
        bad.push("CFG_TO_STAT came up: a CONFIG window ran out (cleared again)");
    }
    if !bad.is_empty() {
        return Err(Fail::new("target_fault", bad.join("; ")));
    }
    Ok(())
}

/// G9661: the BAM's five RCHW places in its search order (MPC5777CRM Rev. 8 Table 51-6)
pub const RCHW_PLACES: [u32; 5] = [0x0080_0000, 0x0002_0000, 0x0003_0000, 0x0000_0000, 0x0001_0000];

/// G9661: an RCHW's fields (RM §51.5.3, bit 0 the MSB of the halfword): BOOTID 0x5A makes it valid
pub fn rchw_fields(rchw: u32) -> Vec<(&'static str, u32)> {
    vec![("SWT", rchw >> 11 & 1), ("WTE", rchw >> 10 & 1), ("PS0", rchw >> 9 & 1), ("VLE", rchw >> 8 & 1), ("BOOTID", rchw & 0xFF)]
}

/// `e200 boot` (G9661): how this MPC5777C booted, read only over Core0's Nexus with nothing halted: SIU_RSR's
/// reset sources and BOOTCFG, the five RCHW places in the BAM's order, and the words at the start address of the
/// first valid one. SSCM_LCSTAT stays unread, so with no valid RCHW the BAM's next move isn't said
pub fn boot(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    use dory_probe::e200_nexus::Size;
    let s = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.clone()).ok_or_else(|| Fail::new("unsupported", "no [safety] in the mpc5777c part file"))?;
    // G9663: --dis N decodes N instructions at the start by `e200 dis`'s objdump; up to 4 bytes each
    let dis_n = ctx.num("--dis").map(|n| n.clamp(1, 64) as usize);
    let nwords = dis_n.unwrap_or(2).max(2);
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("boot: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    let (_, (rsr, places, first)) = on_core(&mut j, 0, |o| {
        let rsr = o.nexus_read_words(s.siu_rsr, 1, Size::Word)?[0];
        let mut places = vec![];
        let mut first = None;
        for a in RCHW_PLACES {
            let w = o.nexus_read_words(a, 2, Size::Word)?;
            let rchw = w[0] >> 16;
            if first.is_none() && rchw & 0xFF == 0x5A {
                first = Some((a, rchw, w[1], o.nexus_read_words(w[1] & !3, nwords, Size::Word)?));
            }
            places.push((a, rchw, w[1]));
        }
        Ok((rsr, places, first))
    })?;
    let cfg = dory_probe::e200_safety::rsr_config(rsr);
    let bootcfg = cfg.iter().find(|(n, _)| *n == "BOOTCFG").map_or(0, |c| c.1);
    let mode = ["internal (the BAM searches flash for an RCHW)", "serial (the BAM loads over CAN or SCI)", "non-muxed EBI", "muxed EBI"][bootcfg as usize];
    let why = dory_probe::e200_safety::rsr_sources(rsr);
    ctx.say(format!("SIU_RSR {rsr:#010x}: BOOTCFG {bootcfg:02b}, {mode}; reset by {}", if why.is_empty() { "nothing flagged".to_string() } else { why.join(", ") }));
    let mut pj = vec![];
    for (i, (a, rchw, start)) in places.iter().enumerate() {
        let f = rchw_fields(*rchw);
        let valid = rchw & 0xFF == 0x5A;
        let taken = first.as_ref().is_some_and(|x| x.0 == *a);
        let flags: Vec<String> = f[..4].iter().filter(|(_, v)| *v != 0).map(|(n, _)| n.to_string()).collect();
        let what = if taken {
            format!("valid, the one the BAM takes; {}; start {start:#010x}", if flags.is_empty() { "no flags".into() } else { flags.join(" ") })
        } else if valid {
            format!("valid but after the one taken; start {start:#010x}")
        } else if *rchw == 0xFFFF {
            "erased".into()
        } else {
            format!("no BOOTID ({:#04x})", rchw & 0xFF)
        };
        ctx.say(format!("  {i}  {a:#010x}  RCHW {rchw:#06x}  {what}"));
        pj.push(json!({"priority": i, "at": hex(*a), "rchw": format!("{rchw:#06x}"), "valid": valid, "taken": taken, "start": hex(*start), "fields": f.iter().map(|(n, v)| (n.to_string(), json!(v))).collect::<serde_json::Map<_, _>>()}));
    }
    ctx.put("siu_rsr", hex(rsr));
    ctx.put("bootcfg", bootcfg);
    ctx.put("reset_sources", why);
    ctx.put("rchw", pj);
    match first {
        Some((a, rchw, start, w)) => {
            let vle = rchw >> 8 & 1 != 0;
            let isa = if vle { "VLE" } else { "Book E" };
            match dis_n {
                None => ctx.say(format!("the image at {a:#010x} starts at {start:#010x} as {isa}: {:08x} {:08x} (raw; --dis N decodes)", w[0], w[1])),
                Some(n) => {
                    // `e200 dis` again, by the same objdump, so the user can run it by itself
                    let again = format!("dory e200 dis {start:#010x} --count {n}{}", if vle { "" } else { " --booke" });
                    let found = crate::vle_dis::find(ctx.get("--objdump"));
                    // the words were read from start & !3: a VLE start can be halfword aligned
                    let bytes: Vec<u8> = w.iter().flat_map(|x| x.to_be_bytes()).skip((start & 3) as usize).collect();
                    match found.map(|cmd| (crate::vle_dis::run(&cmd, start, &bytes, !vle), cmd)) {
                        Some((Ok(v), cmd)) => {
                            ctx.say(format!("the image at {a:#010x} starts at {start:#010x} as {isa}; by {}:", cmd.join(" ")));
                            let v: Vec<_> = v.into_iter().take(n).collect();
                            for i in &v {
                                let b: String = i.bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
                                ctx.say(format!("   {:#010x}  {b:<12} {}", i.addr, i.text));
                            }
                            ctx.put("insns", v.iter().map(|i| json!({"addr": hex(i.addr), "bytes": i.bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(), "text": i.text})).collect::<Vec<_>>());
                            ctx.put("objdump", cmd.join(" "));
                        }
                        r => {
                            let why = match r {
                                Some((Err(e), _)) => e,
                                _ => "no powerpc objdump on this host (binutils-powerpc-linux-gnu, or --objdump PATH / DORY_OBJDUMP)".into(),
                            };
                            ctx.say(format!("the image at {a:#010x} starts at {start:#010x} as {isa}: {} (raw: {why})", w.iter().map(|x| format!("{x:08x}")).collect::<Vec<_>>().join(" ")));
                            ctx.say(format!("to decode them where there is one: {again} --objdump PATH, with this command's --probe, --tap-enable and --khz"));
                        }
                    }
                    ctx.put("dis_again", again);
                }
            }
            ctx.put("start", json!({"at": hex(start), "vle": vle, "words": w.iter().map(|x| hex(*x)).collect::<Vec<_>>()}));
        }
        None => {
            ctx.say("no valid RCHW at any of the five: the BAM's next move depends on the life cycle (SSCM_LCSTAT, which Dory doesn't read)");
            ctx.put("start", serde_json::Value::Null);
        }
    }
    drop(j);
    Ok(())
}

pub fn safety(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::e200_multi::on_core;
    let s = dory_probe::parts::active().get("mpc5777c").and_then(|p| p.file.safety.clone()).ok_or_else(|| Fail::new("unsupported", "no [safety] in the mpc5777c part file"))?;
    let mut j = engine(ctx)?;
    let id = e200::idcode(&mut j)?;
    ctx.put("idcode", hex(id));
    if id & 0x0FFF_FFFF != 0x0837_701D {
        return Err(Fail::usage(format!("safety: an MPC5777C (IDCODE {id:#010x} isn't one)")));
    }
    if ctx.flag("--armed") {
        // G9563: plain reads only, so nothing that writes or polls goes with it
        if let Some(f) = ["--watch", "--panel", "--timeline", "--ops", "--clear-ncf", "--unhalt-stcu", "--until-ncf"].iter().find(|f| ctx.flag(f) || ctx.get(f).is_some()) {
            return Err(Fail::usage(format!("--armed is one read with no writes: not with {f}")));
        }
        let (_, a) = on_core(&mut j, 0, |o| dory_probe::e200_safety::read_armed(o, &s))?;
        let (lines, v) = dory_probe::e200_safety::armed_report(&a, &s);
        for x in lines {
            ctx.say(x);
        }
        ctx.put("armed", v);
        return Ok(());
    }
    let clear: Vec<u32> = match ctx.get("--clear-ncf") {
        Some(t) => t
            .split(',')
            .map(|x| x.trim().parse::<u32>().ok().filter(|n| *n < 64).ok_or_else(|| Fail::usage(format!("--clear-ncf {t}: NCF numbers 0-63, comma separated"))))
            .collect::<Result<_, _>>()?,
        None => vec![],
    };
    let unhalt = ctx.flag("--unhalt-stcu");
    if unhalt && (ctx.flag("--watch") || ctx.flag("--panel") || ctx.flag("--timeline")) {
        return Err(Fail::usage("--unhalt-stcu is for one read: not with --watch, --panel or --timeline"));
    }
    if unhalt && !clear.is_empty() {
        return Err(Fail::usage("--unhalt-stcu and --clear-ncf: one or the other (the read after the clear would find the STCU2 halted again)"));
    }
    let (_, r) = on_core(&mut j, 0, |o| {
        if !unhalt {
            return dory_probe::e200_safety::read(o, &s).map(|r| (r, None));
        }
        dory_probe::e200_safety::with_stcu_unhalted(o, &s, |o| dory_probe::e200_safety::read(o, &s)).map(|(r, u)| (r, Some(u)))
    })?;
    let (r, u) = r;
    // G9575: the rise log's NCF 9 is this first read's, before any --clear-ncf
    if let Some(x) = ctx.bench.rise.as_mut() {
        x.1 = r.ncf_s[0].map(|v| v & 1 << 9 != 0);
    }
    if let Some(u) = u {
        let hx = |v: Option<u32>| v.map(|v| format!("{v:#010x}")).unwrap_or_else(|| "not read".into());
        if u.lifted {
            ctx.say(format!(
                "SIU_HLT2 {}: the STCU bit lifted for the read (HLTACK2 cleared after {} reads), then put back (acked after {} reads, HLT2 {})",
                hx(u.hlt),
                u.acked_after.map(|n| n.to_string()).unwrap_or_else(|| "no".into()),
                u.reacked_after.map(|n| n.to_string()).unwrap_or_else(|| "NO".into()),
                hx(u.hlt_after)
            ));
            if u.reacked_after.is_none() || u.hlt_after != u.hlt {
                ctx.warn(format!("SIU_HLT2 isn't back as found: {} then {}", hx(u.hlt), hx(u.hlt_after)));
            }
        } else {
            ctx.say(format!("SIU_HLT2 {}: the STCU2 isn't halted, nothing lifted", hx(u.hlt)));
        }
        ctx.put("unhalt_stcu", serde_json::to_value(&u).unwrap_or_default());
    }
    let r = if clear.is_empty() {
        r
    } else {
        // the NCF status bits asked for, cleared: the NCFK key, then 1 to the bit (RM §62.10), and read again. Only
        // those bits; one that comes straight back is still being raised
        let (_, (r2, was)) = on_core(&mut j, 0, |o| {
            let mut was = vec![];
            for &n in &clear {
                let (k, b) = ((n / 32) as usize, 1u32 << (n % 32));
                was.push((n, r.ncf_s[k].map(|v| v & b != 0)));
                o.nexus_write_words(s.fccu + 0x90, &[0xAB34_98FE], dory_probe::e200_nexus::Size::Word)?;
                o.nexus_write_words(s.fccu + dory_probe::e200_safety::fccu::NCF_S0 + 4 * k as u32, &[b], dory_probe::e200_nexus::Size::Word)?;
            }
            Ok((dory_probe::e200_safety::read(o, &s)?, was))
        })?;
        let mut out = vec![];
        for (n, before) in was {
            let after = r2.ncf_s[(n / 32) as usize].map(|v| v >> (n % 32) & 1 != 0);
            let say = match (before, after) {
                (Some(false), Some(false)) => "was clear",
                (Some(true), Some(false)) => "cleared",
                (_, Some(true)) => "still set after the clear (something keeps raising it)",
                _ => "not read",
            };
            ctx.say(format!("NCF {n}: {say}"));
            out.push(json!({"ncf": n, "before": before, "after": after}));
        }
        ctx.put("cleared", out);
        r2
    };
    let tl = ctx.flag("--timeline");
    if ctx.get("--until-ncf").is_some() && !ctx.flag("--watch") && !tl {
        return Err(Fail::usage("safety: --until-ncf goes with --watch or --timeline"));
    }
    if [ctx.flag("--watch"), ctx.flag("--panel"), tl].iter().filter(|x| **x).count() > 1 {
        return Err(Fail::usage("safety: one of --watch, --panel, --timeline"));
    }
    if !tl && (ctx.flag("--ops") || ctx.flag("--cmu") || ctx.get("--count").is_some()) {
        return Err(Fail::usage("safety: --ops, --cmu and --count go with --timeline"));
    }
    if tl {
        return safety_timeline(ctx, j, &s, &r);
    }
    if ctx.flag("--watch") {
        return safety_watch(ctx, j, &s, r);
    }
    if ctx.flag("--panel") {
        return safety_panel(ctx, j, &s, r);
    }
    // M's per-NCF ledger (G8009): --ncf-table, else DORY_NCF_TABLE
    let table = ctx.get("--ncf-table").map(str::to_string).or_else(|| std::env::var("DORY_NCF_TABLE").ok().filter(|p| !p.is_empty()));
    let facts = match &table {
        Some(p) => {
            let f = dory_probe::e200_safety::ncf_facts(&ctx.read_text(p)?).map_err(|e| Fail::usage(format!("--ncf-table {p}: {e}")))?;
            ctx.put("ncf_table", json!({"path": p, "entries": f.len()}));
            Some(f)
        }
        None => None,
    };
    let (lines, v) = dory_probe::e200_safety::report_with(&r, &s, facts.as_ref());
    for l in lines {
        ctx.say(l);
    }
    if let serde_json::Value::Object(m) = v {
        for (k, v) in m {
            ctx.put(&k, v);
        }
    }
    Ok(())
}

#[cfg(test)]
mod boot_tests {
    /// G9661: the RCHW's bits as RM Table 51-5 numbers them (bit 0 the MSB): 0x015A is VLE with BOOTID 0x5A, as the
    /// fake's; 0x0F5A has SWT, WTE, PS0 and VLE
    #[test]
    fn rchw_fields_by_the_rm() {
        assert_eq!(super::rchw_fields(0x015A), vec![("SWT", 0), ("WTE", 0), ("PS0", 0), ("VLE", 1), ("BOOTID", 0x5A)]);
        assert_eq!(super::rchw_fields(0x0F5A), vec![("SWT", 1), ("WTE", 1), ("PS0", 1), ("VLE", 1), ("BOOTID", 0x5A)]);
        assert_eq!(super::RCHW_PLACES[0], 0x0080_0000, "priority 0 first");
    }
}
