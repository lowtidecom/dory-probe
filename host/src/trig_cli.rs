//! `dory trigger`: the FI trigger (DORY-NEXT.md "FI trigger", Q1-Q3 decided 2026-12-03). One shot is nRESET held
//! low, released, and GP14 asserted a given number of probe clocks later. Both edges come from PIO state machines
//! started on the same cycle (firmware src/trig.pio), so the delay is exact in `clk_sys` cycles; the engine's own
//! `DELAY` runs in a FreeRTOS task with USB interrupts live and could not be.
//!
//! The campaign loop is not Dory's (Q3): `--shots` repeats the shot so a sweep can be scripted around it, but
//! reading back whether the glitch landed belongs to the bench tooling with the ChipWhisperer.
//!
//! `--on-pin` is T2: the shot counted from an edge the target itself raises on GP15 (trigger in), so the glitch
//! can be placed against something the target's firmware signals rather than against reset or against a
//! transaction Dory sends. `--measure` has the probe count its own wait for that edge, which is the target's
//! variability; the trigger's own jitter is not measurable from here and still wants a scope.
//!
//! `--at` instead of `--after-reset` is the command trigger (Q4-Q6, decided 2026-12-04): the pin asserted on a
//! chosen bit of a chosen SWD transaction, counted in rising edges of SWCLK by a state machine of its own, so
//! the shot lands on the ACK, the data phase or the parity bit of an unlock write rather than somewhere in the
//! hundreds of nanoseconds a CPU write would. It runs as an engine script - arm, the transaction, wait - so
//! nothing host-side is in the timing path, and a `--shots` sweep loops on the probe.

use crate::cli::{Ctx, Fail};

/// TRIG, firmware op 0x18 (0x13-0x17 are the logic analyser's)
pub fn trig_request(mode: u8, low_ms: u16, delay_cyc: u32, width_cyc: u32, active_low: bool) -> Vec<u8> {
    let mut r = vec![0x18, mode];
    r.extend_from_slice(&low_ms.to_le_bytes());
    r.extend_from_slice(&delay_cyc.to_le_bytes());
    r.extend_from_slice(&width_cyc.to_le_bytes());
    r.push(active_low as u8);
    r
}

/// status, the release's timestamp, how long the shot took by the probe's clock, and the probe's clock
pub fn trig_reply(f: &[u8]) -> Option<(u8, u32, u32, u32)> {
    if f.len() < 14 || f[0] != 0x18 {
        return None;
    }
    let w = |at: usize| u32::from_le_bytes([f[at], f[at + 1], f[at + 2], f[at + 3]]);
    Some((f[1], w(2), w(6), w(10)))
}

/// The kind for a status, from cli.rs KINDS: 1 and 4 are the firmware's doing, 2 the lock's, 3 the shot's,
/// 5 a logic-analyser capture holding pio2
pub fn status_kind(s: u8) -> &'static str {
    match s {
        1 | 4 => "unsupported",
        2 => "refused_by_level",
        5 => "probe_busy",
        _ => "timeout",
    }
}

pub fn status_words(s: u8) -> &'static str {
    match s {
        0 => "fired",
        1 => "no PIO room on the probe for two state machines and both programs",
        2 => "refused by the probe's lock (it drives nRESET)",
        3 => "the pulse never finished",
        4 => "the firmware does not know that trigger mode",
        5 => "a logic-analyser capture holds pio2: `dory la read` takes it and stops it, then try again",
        _ => "an unknown status",
    }
}

/// The probe's clock, from INFO
fn clk_sys_hz(ctx: &mut Ctx) -> Result<u32, Fail> {
    let f = ctx.bench.link()?.request(&[0x00])?;
    if f.len() < 15 {
        return Err(Fail::new("unsupported", format!("INFO answer {f:02x?}: firmware without clk_sys?")));
    }
    Ok(u32::from_le_bytes([f[11], f[12], f[13], f[14]]))
}

/// Where on the wire the trigger lands: rising edges after the arm, raw, or a phase of the transfer that
/// follows the arm. The phases are a constant and not a negotiation because the lock pins the SWD turnaround at
/// 1 (DAP.c's default, dory_lock_filter.h refuses any other), so, counting from 1: 1-8 the request, 9 the
/// turnaround, 10-12 the ACK, then a read has 13-44 data and 45 parity, a write 13 turnaround, 14-45 data and
/// 46 parity. `data+5` is an offset into the word.
pub fn point(s: &str, is_read: bool) -> Result<u32, String> {
    let (name, off) = match s.split_once('+') {
        Some((n, o)) => (n.trim(), crate::cli::num(o.trim())?),
        None => (s.trim(), 0),
    };
    let base = match name {
        "request" | "start" => 1,
        "ack" => 10,
        "data" => {
            if is_read {
                13
            } else {
                14
            }
        }
        "parity" => {
            if is_read {
                45
            } else {
                46
            }
        }
        "end" => 46,
        n => crate::cli::num(n)?,
    };
    if base == 0 {
        return Err("edge 0 is not a shot: the first edge of the transaction is 1".into());
    }
    Ok(base + off)
}

/// The transaction the shot is counted against: one SWD transfer, named three ways
enum Watched {
    Dp(u8),
    Peek(u32),
    Poke(u32, u32),
}

/// The command trigger: an engine script of arm, the transaction, wait
fn command_mode(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::dap::Access;
    use dory_probe::engine::{self, transfer, Script, CSW_WORD, NO_EMIT};

    let at_s = ctx.get("--at").unwrap_or("ack").to_string();
    let until_s = ctx.get("--until").map(str::to_string);
    let poke = ctx.get("--poke").map(str::to_string);
    let (peek, dp) = (ctx.num("--peek"), ctx.num("--dp"));
    let active_low = ctx.get("--active") == Some("low");
    let shots = ctx.num_or("--shots", 1).clamp(1, 10_000);
    let bad = |m: String| Fail::usage(m);

    let watched = match (&poke, peek, dp) {
        (Some(s), None, None) => {
            let (a, v) = s.split_once('=').ok_or_else(|| bad(format!("--poke {s}: it wants ADDR=VALUE")))?;
            Watched::Poke(crate::cli::num(a.trim()).map_err(bad)?, crate::cli::num(v.trim()).map_err(bad)?)
        }
        (None, Some(a), None) => Watched::Peek(a),
        // the DP's own IDCODE by default: one transfer, and the one that still answers on a locked part
        (None, None, r) => Watched::Dp(r.unwrap_or(0) as u8),
        _ => return Err(Fail::usage("--dp, --peek and --poke are three ways to name one transaction: give one")),
    };
    let is_read = !matches!(watched, Watched::Poke(..));

    let at = point(&at_s, is_read).map_err(|e| bad(format!("--at {at_s}: {e}")))?;
    let until = match &until_s {
        Some(s) => Some(point(s, is_read).map_err(|e| bad(format!("--until {s}: {e}")))?),
        None => None,
    };
    if let Some(u) = until {
        if u < at {
            return Err(bad(format!("--until is edge {u} and --at edge {at}: the release cannot be before the assert")));
        }
    }
    let hz = clk_sys_hz(ctx)?;
    let width_cyc = ((ctx.float_or("--width", 1.0) * 1e-6 * hz as f64).round()).clamp(1.0, u32::MAX as f64) as u32;

    let what = match &watched {
        Watched::Dp(r) => format!("a DP read of register {:#x}", r * 4),
        Watched::Peek(a) => format!("a word read from {a:#010x}"),
        Watched::Poke(a, v) => format!("a write of {v:#010x} to {a:#010x}"),
    };
    ctx.put(
        "trigger",
        serde_json::json!({
            "pin": 14, "active_low": active_low, "clk_sys_hz": hz, "shots": shots,
            "at_edge": at, "at": at_s, "until_edge": until, "until": until_s,
            "width_cycles": until.map_or(Some(width_cyc), |_| None),
            "watched": what, "read": is_read,
        }),
    );

    // the setup goes before the arm, so the only edges counted are the access itself
    let access = match &watched {
        Watched::Dp(r) => Access::DpRead(*r),
        Watched::Peek(_) => Access::ApRead(0xC),
        Watched::Poke(_, v) => Access::ApWrite(0xC, *v),
    };
    let mut s = Script::new();
    match &watched {
        Watched::Dp(_) => {}
        Watched::Peek(a) | Watched::Poke(a, _) => {
            // CSW without auto-increment, so TAR stays put and the setup is outside the loop
            s.dap(
                NO_EMIT,
                &transfer(&[Access::DpWrite(dory_probe::adi::DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD), Access::ApWrite(0x4, *a)]),
            );
        }
    }
    if shots > 1 {
        s.repeat(shots);
    }
    s.trig_arm(at, until.unwrap_or(width_cyc), until.is_none(), active_low);
    s.dap(0, &transfer(&[access]));
    s.trig_wait(1, 1_000_000);
    if shots > 1 {
        s.end();
    }

    let (_dap, mut d) = crate::base_cli::connect(ctx)?;
    ctx.say(format!(
        "trigger on GP14, {} on edge {at} of {what}, released {}",
        if active_low { "low" } else { "high" },
        match until {
            Some(u) => format!("on edge {u} ({} edges of SWCLK later)", u - at),
            None => format!("after {width_cyc} cycles of {hz} Hz ({:.0} ns)", width_cyc as f64 * 1e9 / hz as f64),
        }
    ));

    let mut rows: Vec<serde_json::Value> = vec![];
    let mut lines = vec![];
    let mut answer: Option<Vec<u8>> = None;
    let mut fired = 0u32;
    let done = dory_probe::live::run(&mut *d, &s, std::time::Duration::from_secs(5), |ev| {
        if let engine::Event::Record { slot, data, .. } = ev {
            if *slot == 0 {
                answer = Some(data.clone());
            } else if let Some((state, waited, _)) = engine::trig_record(data) {
                if state == 0 {
                    fired += 1;
                }
                let word = answer.as_deref().and_then(|a| engine::transfer_words(a).ok()).and_then(|w| w.first().copied());
                rows.push(serde_json::json!({
                    "shot": rows.len() + 1, "state": state, "state_words": engine::trig_state_words(state),
                    "waited_us": waited, "answer": word.map(|v| format!("{v:#010x}")),
                }));
                if rows.len() <= 8 {
                    lines.push(format!(
                        "shot {}: {}{}",
                        rows.len(),
                        engine::trig_state_words(state),
                        match word {
                            Some(v) => format!(", the transaction answered {v:#010x}"),
                            None => String::new(),
                        }
                    ));
                }
            }
        }
        true
    })
    .map_err(|e| Fail::new("wire_error", format!("the trigger script: {e}")))?;
    drop(d);
    for l in lines {
        ctx.say(l);
    }
    ctx.put("shots_fired", rows.clone());
    if let engine::Event::Done { reason, .. } = done {
        if reason == 4 {
            return Err(Fail::new("refused_by_level", "the probe's lock refuses the trigger pins (GP14 and GP15)"));
        }
        // the arm's own refusals all come back as DONE 2, and a capture holding pio2 is the one worth naming:
        // a script with a trigger op in it is not a script the engine does not understand
        if reason == 2 {
            return Err(Fail::new("probe_busy", "the probe refused the arm: pio2 has no room for the trigger - a logic-analyser capture is armed in it (`dory la read` takes it and stops it) - or firmware older than this op"));
        }
        if reason != 0 {
            return Err(Fail::new("timeout", format!("the script ended: {}", engine::done_reason(reason))));
        }
    }
    ctx.note(format!("{fired} of {} shot(s) fired", rows.len()));
    if fired as usize != rows.len() || rows.is_empty() {
        let state = rows.first().and_then(|r| r["state"].as_u64()).unwrap_or(3) as u8;
        return Err(Fail::new(
            "timeout",
            format!("{fired} of {shots} shot(s) fired: {}", engine::trig_state_words(state)),
        ));
    }
    Ok(())
}

/// T2: the shot counted from an edge the target raises on GP15, not from anything Dory does. Runs as an engine
/// script of arm-and-wait, so the wait for the edge happens on the probe and `--shots` loops there too.
fn pin_mode(ctx: &mut Ctx) -> Result<(), Fail> {
    use dory_probe::engine::{self, Script};

    let edge = ctx.get("--on-pin").unwrap_or("rising").to_string();
    let falling = match edge.as_str() {
        "rising" => false,
        "falling" => true,
        e => return Err(Fail::usage(format!("--on-pin {e}: rising or falling"))),
    };
    for f in ["--at", "--until", "--dp", "--peek", "--poke", "--after-reset", "--cycles"] {
        if ctx.has(f) {
            return Err(Fail::usage(format!("{f} is for the other two triggers: --on-pin counts from an edge on GP15, so --delay is its delay")));
        }
    }
    let active_low = ctx.get("--active") == Some("low");
    let measure = ctx.flag("--measure");
    let shots = ctx.num_or("--shots", 1).clamp(1, 10_000);
    let hz = clk_sys_hz(ctx)?;
    let per_cycle_ns = 1e9 / hz as f64;
    let cyc = |us: f64| ((us * 1e-6 * hz as f64).round()).clamp(1.0, u32::MAX as f64) as u32;
    let delay_cyc = match ctx.get("--delay-cycles") {
        Some(_) => ctx.num_or("--delay-cycles", 1).max(1),
        None => cyc(ctx.float_or("--delay", 0.0)),
    };
    let width_cyc = cyc(ctx.float_or("--width", 1.0));
    // the wait is the probe's, so the host's own timeout has to be the longer of the two
    let wait_us = (ctx.float_or("--seconds", 2.0) * 1e6).clamp(1000.0, 3.6e9) as u32;

    ctx.put(
        "trigger",
        serde_json::json!({
            "pin": 14, "watched_pin": 15, "edge": edge, "active_low": active_low, "clk_sys_hz": hz,
            "delay_cycles": delay_cyc, "delay_ns": delay_cyc as f64 * per_cycle_ns,
            "width_cycles": width_cyc, "width_ns": width_cyc as f64 * per_cycle_ns,
            "measure": measure, "wait_seconds": wait_us as f64 / 1e6, "shots": shots,
        }),
    );
    ctx.say(format!(
        "trigger on GP14, {} for {:.0} ns, {delay_cyc} cycles of {hz} Hz ({:.1} ns) after the {edge} edge on GP15",
        if active_low { "low" } else { "high" },
        width_cyc as f64 * per_cycle_ns,
        delay_cyc as f64 * per_cycle_ns,
    ));

    let mut s = Script::new();
    if shots > 1 {
        s.repeat(shots);
    }
    s.trig_pin(delay_cyc, width_cyc, falling, active_low, measure);
    s.trig_wait(1, wait_us);
    if shots > 1 {
        s.end();
    }

    let mut d = ctx.bench.link()?;
    let mut rows: Vec<serde_json::Value> = vec![];
    let mut lines = vec![];
    let mut fired = 0u32;
    let budget = std::time::Duration::from_millis((wait_us as u64 / 1000) * shots as u64 + 2000);
    let done = dory_probe::live::run(&mut *d, &s, budget, |ev| {
        if let engine::Event::Record { slot, data, .. } = ev {
            if *slot == 1 {
                if let Some((state, waited, measured)) = engine::trig_record(data) {
                    if state == 0 {
                        fired += 1;
                    }
                    let ns = measured as f64 * per_cycle_ns;
                    rows.push(serde_json::json!({
                        "shot": rows.len() + 1, "state": state, "state_words": engine::trig_pin_state_words(state),
                        "waited_us": waited,
                        "measured_cycles": if measure { Some(measured) } else { None },
                        "measured_ns": if measure { Some(ns) } else { None },
                    }));
                    if rows.len() <= 8 {
                        lines.push(format!(
                            "shot {}: {}{}",
                            rows.len(),
                            engine::trig_pin_state_words(state),
                            // 0 means nothing counted it (the fake, or firmware without the measuring program)
                            if measure && state == 0 && measured > 0 { format!(", the edge came {measured} cycles ({ns:.0} ns) after the arm") } else { String::new() }
                        ));
                    }
                }
            }
        }
        true
    })
    .map_err(|e| Fail::new("wire_error", format!("the trigger script: {e}")))?;
    drop(d);
    for l in lines {
        ctx.say(l);
    }
    ctx.put("shots_fired", rows.clone());
    if let engine::Event::Done { reason, .. } = done {
        if reason == 4 {
            return Err(Fail::new("refused_by_level", "the probe's lock refuses the trigger pins (GP14 and GP15)"));
        }
        if reason == 2 {
            return Err(Fail::new("unsupported", "the probe refused the arm: pio2 has no room for the trigger - a logic-analyser capture is armed in it (`dory la read` takes it and stops it) - or firmware older than this op"));
        }
        if reason != 0 {
            return Err(Fail::new("timeout", format!("the script ended: {}", engine::done_reason(reason))));
        }
    }
    if measure {
        // what a jitter histogram is built from, so it is worth having in one line rather than per shot
        let m: Vec<u32> = rows.iter().filter_map(|r| r["measured_cycles"].as_u64().map(|v| v as u32)).filter(|v| *v > 0).collect();
        if let (Some(lo), Some(hi)) = (m.iter().min(), m.iter().max()) {
            ctx.note(format!(
                "the arm to the edge: {lo} to {hi} cycles ({:.0} to {:.0} ns), spread {} cycles over {} shot(s)",
                *lo as f64 * per_cycle_ns,
                *hi as f64 * per_cycle_ns,
                hi - lo,
                m.len()
            ));
        }
    }
    ctx.note(format!("{fired} of {} shot(s) fired", rows.len()));
    if fired as usize != rows.len() || rows.is_empty() {
        let state = rows.first().and_then(|r| r["state"].as_u64()).unwrap_or(3) as u8;
        return Err(Fail::new("timeout", format!("{fired} of {shots} shot(s) fired: {}", engine::trig_pin_state_words(state))));
    }
    Ok(())
}

pub fn trigger(ctx: &mut Ctx) -> Result<(), Fail> {
    // --on-pin names an edge the target raises, --at a bit of a transaction, --after-reset (or --cycles) a
    // delay from nRESET's release. Three reference edges, one flag each, and the mode is whichever is there.
    if ctx.has("--on-pin") || ctx.flag("--measure") {
        return pin_mode(ctx);
    }
    if ctx.get("--at").is_some() || ctx.get("--poke").is_some() || ctx.get("--peek").is_some() || ctx.get("--dp").is_some() {
        return command_mode(ctx);
    }
    let hz = clk_sys_hz(ctx)?;
    let per_cycle_ns = 1e9 / hz as f64;
    let cyc = |us: f64| -> u32 {
        let c = (us * 1e-6 * hz as f64).round();
        c.clamp(1.0, u32::MAX as f64) as u32
    };
    // the delay in probe clocks is the honest unit: --cycles says it exactly, --after-reset in microseconds
    let delay_cyc = match ctx.get("--cycles") {
        Some(_) => ctx.num_or("--cycles", 1).max(1),
        None => cyc(ctx.float_or("--after-reset", 0.0)),
    };
    let width_cyc = cyc(ctx.float_or("--width", 1.0));
    let low_ms = ctx.num_or("--low-ms", 20).min(65535) as u16;
    let active_low = ctx.get("--active") == Some("low");
    let shots = ctx.num_or("--shots", 1).max(1);

    ctx.say(format!(
        "trigger on GP14, {} for {:.0} ns, {:.3} us ({delay_cyc} cycles of {hz} Hz = {:.1} ns) after nRESET's release",
        if active_low { "low" } else { "high" },
        width_cyc as f64 * per_cycle_ns,
        delay_cyc as f64 * per_cycle_ns / 1000.0,
        delay_cyc as f64 * per_cycle_ns,
    ));
    ctx.put(
        "trigger",
        serde_json::json!({
            "pin": 14, "active_low": active_low, "clk_sys_hz": hz,
            "delay_cycles": delay_cyc, "delay_ns": delay_cyc as f64 * per_cycle_ns,
            "width_cycles": width_cyc, "width_ns": width_cyc as f64 * per_cycle_ns,
            "low_ms": low_ms, "shots": shots,
        }),
    );

    let mut rows = vec![];
    let mut lines = vec![];
    let mut d = ctx.bench.link()?;
    for shot in 0..shots {
        let req = trig_request(0, low_ms, delay_cyc, width_cyc, active_low);
        let f = d.request(&req)?;
        let (status, ts_us, elapsed_us, _) =
            trig_reply(&f).ok_or_else(|| Fail::new("unsupported", format!("TRIG answer {f:02x?}: firmware without it?")))?;
        if status != 0 {
            return Err(Fail::new(status_kind(status), format!("shot {}: {}", shot + 1, status_words(status))));
        }
        // the probe's own microsecond clock, so this is a sanity check and not the jitter: a scope on GP14
        // against the glitcher's trigger-in is the only thing that measures that (DORY-NEXT.md, measurement 1)
        rows.push(serde_json::json!({"shot": shot + 1, "ts_us": ts_us, "elapsed_us": elapsed_us}));
        if shots <= 8 {
            lines.push(format!("shot {}: released at {ts_us} us, the shot took {elapsed_us} us by the probe's clock", shot + 1));
        }
    }
    drop(d);
    for l in lines {
        ctx.say(l);
    }
    if shots > 8 {
        ctx.say(format!("{shots} shots fired"));
    }
    ctx.put("shots_fired", rows);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_the_op_the_firmware_reads() {
        assert_eq!(trig_request(0, 20, 1500, 150, false), vec![0x18, 0, 20, 0, 0xDC, 0x05, 0, 0, 150, 0, 0, 0, 0]);
        assert_eq!(trig_request(0, 1, 1, 1, true)[12], 1);
        // 13 bytes is what the firmware's length check wants
        assert_eq!(trig_request(0, 0, 1, 1, false).len(), 13);
    }

    /// The transfer layout Q6 decided, which is a constant because the lock pins the turnaround at 1: a
    /// wrong number here puts the glitch on the wrong bit, and nothing downstream would notice
    #[test]
    fn the_phase_names_are_where_the_bits_are() {
        // the request is 8 bits, then one turnaround, so the ACK starts at edge 10 either way
        assert_eq!(point("ack", true), Ok(10));
        assert_eq!(point("ack", false), Ok(10));
        // a read turns the line round before the data, a write after the ACK: one edge apart
        assert_eq!(point("data", true), Ok(13));
        assert_eq!(point("data", false), Ok(14));
        assert_eq!(point("parity", true), Ok(45));
        assert_eq!(point("parity", false), Ok(46));
        assert_eq!(point("request", true), Ok(1));
        // 32 data bits, so the last one is 31 edges past the first
        assert_eq!(point("data+31", true), Ok(44));
        assert_eq!(point("data+5", false), Ok(19));
        // a raw count is an edge count, hex or decimal
        assert_eq!(point("7", true), Ok(7));
        assert_eq!(point("0x10", true), Ok(16));
        assert!(point("0", true).is_err(), "edge 0 is not a shot");
        assert!(point("squid", true).is_err());
    }

    #[test]
    fn a_short_or_foreign_answer_is_not_a_reply() {
        assert_eq!(trig_reply(&[0x18, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]), Some((0, 1, 2, 3)));
        assert_eq!(trig_reply(&[0x18, 0, 1, 0, 0, 0]), None);
        assert_eq!(trig_reply(&[0x0E, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), None);
    }
}
