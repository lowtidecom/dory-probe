//! `dory la arm` / `dory la read`: the docs/153 spike, Dory's own pins sampled by a PIO state machine into the
//! probe's RAM by DMA (firmware src/dory_la.c, ops 0x13-0x16). Inspect: it only reads pins. Arm in a `dory serve`
//! session, run the transaction (`bus uart`, an engine script), then read: the probe holds one capture.

use crate::cli::{Ctx, Fail};
use crate::clock::Instant;
use crate::link::Link;
use std::time::Duration;

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn gpio(s: &str) -> Result<u8, Fail> {
    let t = s.trim().trim_start_matches("GP").trim_start_matches("gp");
    t.parse::<u8>().ok().filter(|&n| n < 30).ok_or_else(|| Fail::new("usage", format!("{s}: a Dory GPIO, GP0-GP29")))
}

struct Stat {
    state: u8,
    words: u32,
    t0: u32,
    clk: u32,
}

fn stat(d: &mut dyn Link) -> Result<Stat, Fail> {
    let f = d.request(&[0x14])?;
    if f.len() < 14 {
        return Err(Fail::new("unsupported", format!("LASTAT answer {f:02x?}: firmware without the logic-analyser spike?")));
    }
    Ok(Stat { state: f[1], words: le32(&f[2..]), t0: le32(&f[6..]), clk: le32(&f[10..]) })
}

const STATES: [&str; 4] = ["idle", "armed", "running", "done"];

pub fn arm(ctx: &mut Ctx) -> Result<(), Fail> {
    let base = gpio(ctx.get("--pin").unwrap_or("GP5"))?;
    let count = ctx.num_or("--count", 1);
    let rate = ctx.num_or("--rate", 1_000_000).max(1);
    let trig = ctx.get("--trigger").unwrap_or("now").to_string();
    let tpin = match ctx.get("--trigger-pin") {
        Some(p) => gpio(p)?,
        None => base,
    };
    let mut d = ctx.bench.link()?;
    let s = stat(&mut *d)?;
    // one PIO instruction a sample: clk_sys / div, div in 16.8 fixed point
    let div256 = ((s.clk as u64 * 256 + rate as u64 / 2) / rate as u64).clamp(256, 65535 * 256 + 255);
    let real_rate = s.clk as f64 * 256.0 / div256 as f64;
    let max_words = 48 * 1024u32;
    let samples = ctx.num_or("--samples", max_words * 32 / count.max(1));
    let words = ((samples as u64 * count as u64).div_ceil(32)).min(max_words as u64) as u32;
    let t = match trig.as_str() {
        "now" => 0u8,
        "low" => 1,
        "high" => 2,
        "script" => 3,
        _ => return Err(Fail::new("usage", "--trigger now|low|high|script")),
    };
    let mut r = vec![0x13, base, count as u8, (div256 >> 8) as u8, (div256 >> 16) as u8, div256 as u8];
    r.extend_from_slice(&words.to_le_bytes());
    r.extend_from_slice(&[t, tpin]);
    let f = d.request(&r)?;
    match f.get(1) {
        Some(0) => {}
        Some(1) => return Err(Fail::new("unsupported", "no pio2 on this chip: the capture needs an RP2350 (Pico 2) Dory")),
        _ => return Err(Fail::new("usage", format!("the probe refused the capture ({f:02x?}): pins, count or depth out of range"))),
    }
    let secs = words as f64 * 32.0 / count as f64 / real_rate;
    ctx.say(format!("armed: GP{base}..GP{} at {real_rate:.0} Hz, {} samples ({secs:.3} s), trigger {trig}", base as u32 + count - 1, words as u64 * 32 / count as u64));
    ctx.put("base", base);
    ctx.put("count", count);
    ctx.put("rate_hz", real_rate);
    ctx.put("words", words);
    ctx.put("seconds", secs);
    ctx.put("trigger", trig);
    Ok(())
}

pub fn read(ctx: &mut Ctx) -> Result<(), Fail> {
    let wait = ctx.float_or("--wait", 5.0);
    let out = ctx.get("--out").map(str::to_string);
    let mut d = ctx.bench.link()?;
    let t = Instant::now();
    let mut s = stat(&mut *d)?;
    while s.state != 3 && s.state != 0 && t.elapsed() < Duration::from_secs_f64(wait) {
        std::thread::sleep(Duration::from_millis(10));
        s = stat(&mut *d)?;
    }
    let complete = s.state == 3;
    if !complete {
        d.request(&[0x16])?;
        s = stat(&mut *d)?;
    }
    let mut data = Vec::with_capacity(s.words as usize * 4);
    let mut off = 0u32;
    while off < s.words {
        let k = (s.words - off).min(1024);
        let mut r = vec![0x15];
        r.extend_from_slice(&off.to_le_bytes());
        r.extend_from_slice(&(k as u16).to_le_bytes());
        let f = d.request(&r)?;
        if f.len() < 5 + 4 * k as usize {
            return Err(Fail::new("wire_error", format!("LAREAD at {off}: {} bytes", f.len())));
        }
        data.extend_from_slice(&f[5..5 + 4 * k as usize]);
        off += k;
    }
    if let Some(p) = &out {
        std::fs::write(p, &data).map_err(|e| Fail::new("usage", format!("{p}: {e}")))?;
    }
    ctx.say(format!("{} words ({}), {}", s.words, if complete { "complete" } else { "stopped early" }, STATES[s.state.min(3) as usize]));
    ctx.put("words", s.words);
    ctx.put("complete", complete);
    ctx.put("t_start_us", s.t0);
    ctx.put("clk_sys_hz", s.clk);
    ctx.put("out", out);
    Ok(())
}
