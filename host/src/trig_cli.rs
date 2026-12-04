//! `dory trigger`: the FI trigger (DORY-NEXT.md "FI trigger", Q1-Q3 decided 2026-12-03). One shot is nRESET held
//! low, released, and GP14 asserted a given number of probe clocks later. Both edges come from PIO state machines
//! started on the same cycle (firmware src/trig.pio), so the delay is exact in `clk_sys` cycles; the engine's own
//! `DELAY` runs in a FreeRTOS task with USB interrupts live and could not be.
//!
//! The campaign loop is not Dory's (Q3): `--shots` repeats the shot so a sweep can be scripted around it, but
//! reading back whether the glitch landed belongs to the bench tooling with the ChipWhisperer.

use crate::cli::{Ctx, Fail};

/// TRIG, firmware op 0x13
pub fn trig_request(mode: u8, low_ms: u16, delay_cyc: u32, width_cyc: u32, active_low: bool) -> Vec<u8> {
    let mut r = vec![0x13, mode];
    r.extend_from_slice(&low_ms.to_le_bytes());
    r.extend_from_slice(&delay_cyc.to_le_bytes());
    r.extend_from_slice(&width_cyc.to_le_bytes());
    r.push(active_low as u8);
    r
}

/// status, the release's timestamp, how long the shot took by the probe's clock, and the probe's clock
pub fn trig_reply(f: &[u8]) -> Option<(u8, u32, u32, u32)> {
    if f.len() < 14 || f[0] != 0x13 {
        return None;
    }
    let w = |at: usize| u32::from_le_bytes([f[at], f[at + 1], f[at + 2], f[at + 3]]);
    Some((f[1], w(2), w(6), w(10)))
}

pub fn status_words(s: u8) -> &'static str {
    match s {
        0 => "fired",
        1 => "no PIO room on the probe for two state machines and both programs",
        2 => "refused by the probe's lock (it drives nRESET)",
        3 => "the pulse never finished",
        4 => "the firmware does not know that trigger mode",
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

pub fn trigger(ctx: &mut Ctx) -> Result<(), Fail> {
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
            return Err(Fail::new("trigger_failed", format!("shot {}: {}", shot + 1, status_words(status))));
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
        assert_eq!(trig_request(0, 20, 1500, 150, false), vec![0x13, 0, 20, 0, 0xDC, 0x05, 0, 0, 150, 0, 0, 0, 0]);
        assert_eq!(trig_request(0, 1, 1, 1, true)[12], 1);
        // 13 bytes is what the firmware's length check wants
        assert_eq!(trig_request(0, 0, 1, 1, false).len(), 13);
    }

    #[test]
    fn a_short_or_foreign_answer_is_not_a_reply() {
        assert_eq!(trig_reply(&[0x13, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]), Some((0, 1, 2, 3)));
        assert_eq!(trig_reply(&[0x13, 0, 1, 0, 0, 0]), None);
        assert_eq!(trig_reply(&[0x0E, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), None);
    }
}
