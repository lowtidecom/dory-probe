//! `dory lock ...` (the probe's level, docs/148 §148.4; firmware dory_lock.c) and `dory uart ...` (the UART tap,
//! docs/148 Q6; firmware ops 0x0C-0x0F). Both are Dory's own interface only: no target connection.

use crate::cli::{Ctx, Fail};
use crate::link::Link;
use crate::lock::{self, Level, List};
use crate::uart_tap::*;
use serde_json::json;
use crate::clock::Instant;
use std::time::Duration;

const RAISE_WORDS: [&str; 5] = ["none", "waiting for the button", "granted", "timed out", "the flash write failed"];

fn status_json(s: &lock::Status) -> serde_json::Value {
    let raise = RAISE_WORDS[s.raise_state.min(4) as usize];
    json!({
        "level": s.level.map(Level::name),
        "list": if s.has_list { Some(s.name.clone()) } else { None },
        "ranges": s.n_ranges,
        "kept_in_flash": s.kept,
        "refusals": s.refusals,
        "last_refusal": s.last_refusal(),
        "raise": raise,
        "words": s.words(),
    })
}

/// `dory lock status`
pub fn status(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut d = ctx.bench.link()?;
    let s = lock::usb::status(&mut *d).map_err(no_lock)?;
    ctx.say(s.words());
    if let Some(l) = s.last_refusal() {
        ctx.say(l);
    }
    ctx.put("lock", status_json(&s));
    Ok(())
}

fn no_lock(e: crate::dap::Error) -> Fail {
    let f: Fail = e.into();
    if f.message.contains("LOCK") || f.message.contains("lock status") {
        Fail::new("unsupported", f.message).hint("firmware with the lock: docs/148 L1 (out/dory_on_pico2.e5-*.uf2)")
    } else {
        f
    }
}

/// `dory lock show`
pub fn show(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut d = ctx.bench.link()?;
    let s = lock::usb::show(&mut *d).map_err(no_lock)?;
    ctx.say(format!(
        "level {}, list {} (DPIDR {:#010x}), MEM-APs {:#04x}, TAR wrap {} B, raw JTAG {}, chain {:?}",
        s.level.map(Level::name).unwrap_or("?"),
        if s.has_list { s.name.as_str() } else { "none" },
        s.dpidr,
        s.mem_ap_mask,
        1u32 << if s.wrap_log2 == 0 { 10 } else { s.wrap_log2 },
        if s.jtag_raw_ok { "allowed" } else { "refused" },
        s.jtag_ir
    ));
    for (b, n) in &s.ranges {
        ctx.say(format!("  {b:#010x} +{n:#x}"));
    }
    ctx.put(
        "show",
        json!({
            "level": s.level.map(Level::name),
            "list": if s.has_list { Some(s.name.clone()) } else { None },
            "dpidr": format!("{:#010x}", s.dpidr),
            "mem_ap_mask": s.mem_ap_mask,
            "jtag_raw_ok": s.jtag_raw_ok,
            "jtag_ir": s.jtag_ir,
            "wrap_bytes": 1u32 << if s.wrap_log2 == 0 { 10 } else { s.wrap_log2 },
            "ranges": s.ranges.iter().map(|(b, n)| json!({"base": format!("{b:#010x}"), "size": format!("{n:#x}")})).collect::<Vec<_>>(),
        }),
    );
    Ok(())
}

fn level_and_blob(ctx: &Ctx) -> Result<(Level, Vec<u8>), Fail> {
    let level = Level::parse(ctx.req("LEVEL")).expect("checked by the parser");
    let blob = match ctx.get("--list") {
        None | Some("none") => {
            if level == Level::Full {
                vec![]
            } else {
                lock::no_list()
            }
        }
        Some(n) => List::by_name(n).expect("checked by the parser").encode(),
    };
    Ok((level, blob))
}

/// `dory lock set LEVEL`: a lowering, no button
pub fn set(ctx: &mut Ctx) -> Result<(), Fail> {
    let (level, blob) = level_and_blob(ctx)?;
    let mut d = ctx.bench.link()?;
    let st = lock::usb::change(&mut *d, false, level, &blob).map_err(no_lock)?;
    ctx.put("answer", lock::set_words(st));
    if st != 0 {
        let kind = if st == 1 { "refused_by_level" } else { "refused_by_policy" };
        return Err(Fail::new(kind, format!("set {}: {}", level.name(), lock::set_words(st))).hint(if st == 1 { "dory lock raise LEVEL, and press the probe's button" } else { "dory lock status" }));
    }
    crate::clock::sleep(Duration::from_millis(300));
    let s = lock::usb::status(&mut *d)?;
    ctx.say(format!("set {}: done; {}", level.name(), s.words()));
    ctx.put("lock", status_json(&s));
    Ok(())
}

/// `dory lock raise LEVEL`: asks; somebody presses the probe's BOOTSEL button within 10 s
pub fn raise(ctx: &mut Ctx) -> Result<(), Fail> {
    let (level, blob) = level_and_blob(ctx)?;
    let mut d = ctx.bench.link()?;
    let st = lock::usb::change(&mut *d, true, level, &blob).map_err(no_lock)?;
    if st != 0 {
        return Err(Fail::new("refused_by_policy", format!("raise {}: {}", level.name(), lock::set_words(st))));
    }
    // on stderr even with --json: it is for the person at the probe
    crate::cli::emit(true, &format!("press the button on probe {} within 10 s (the LED blinks three times a second)", ctx.bench.opened.as_deref().unwrap_or("?")));
    let t = Instant::now();
    loop {
        crate::clock::sleep(Duration::from_millis(250));
        let s = lock::usb::status(&mut *d)?;
        if s.raise_state != 1 || t.elapsed() > Duration::from_secs(13) {
            ctx.put("lock", status_json(&s));
            return match s.raise_state {
                2 => {
                    ctx.say(format!("raise: granted; {}", s.words()));
                    Ok(())
                }
                3 | 1 => Err(Fail::new("timeout", "raise: nobody pressed the button in 10 s")),
                _ => Err(Fail::new("wire_error", format!("raise: {}", RAISE_WORDS[s.raise_state.min(4) as usize]))),
            };
        }
    }
}

// ---- the UART tap

fn port_baud(ctx: &Ctx) -> (u8, u32) {
    (ctx.num_or("--port", 0) as u8, ctx.num_or("--baud", 115_200))
}

fn tap_on(d: &mut dyn Link, port: u8, baud: u32) -> Result<(), Fail> {
    let (b0, b1) = if port == 0 { (baud, 0) } else { (0, baud) };
    let f = d.request(&tap_request(1 << port, b0, b1))?;
    // the firmware answers 0x0C alone (dory_engine.c)
    if f.len() > 1 && f[1] != 0 {
        return Err(Fail::new("unsupported", format!("the probe didn't take the tap request ({f:02x?}): firmware without the UART tap?")).hint("firmware with docs/148 U1 (out/dory_on_pico2.e5-*.uf2)"));
    }
    Ok(())
}

fn tap_off(d: &mut dyn Link) {
    let _ = d.request(&tap_request(0, 0, 0));
}

/// What came in, until a deadline or a pattern
struct Heard {
    data: Vec<u8>,
    /// (probe us, bytes) per record
    records: Vec<(u32, Vec<u8>)>,
    drops: u32,
    matched: bool,
}

fn listen(d: &mut dyn Link, port: u8, secs: f64, until: Option<&str>) -> Heard {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    let mut h = Heard { data: vec![], records: vec![], drops: 0, matched: false };
    while Instant::now() < end {
        let Ok(f) = d.recv(Duration::from_millis(50)) else { continue };
        let Some(r) = TapRecord::decode(&f) else { continue };
        if r.port != port {
            continue;
        }
        h.drops = r.drops;
        h.data.extend_from_slice(&r.data);
        h.records.push((r.ts_us, r.data));
        if let Some(p) = until {
            if String::from_utf8_lossy(&h.data).contains(p) {
                h.matched = true;
                break;
            }
        }
    }
    h
}

/// Lines with the probe's time of the record each began in, from `t0`
fn lines(h: &Heard, t0: u32) -> Vec<serde_json::Value> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut start: Option<u32> = None;
    for (ts, bytes) in &h.records {
        for &b in bytes {
            start.get_or_insert(*ts);
            if b == b'\n' {
                out.push(json!({"us": start.unwrap().wrapping_sub(t0), "text": cur.trim_end_matches('\r')}));
                cur.clear();
                start = None;
            } else {
                cur.push(b as char);
            }
        }
    }
    if let Some(s) = start {
        out.push(json!({"us": s.wrapping_sub(t0), "text": cur, "partial": true}));
    }
    out
}

fn report(ctx: &mut Ctx, h: &Heard, t0: u32, from: &str) {
    let ls = lines(h, t0);
    for l in &ls {
        ctx.say(format!("+{:>9} us  {}", l["us"], l["text"].as_str().unwrap_or("")));
    }
    ctx.note(format!("{} bytes, {} dropped by the probe{}", h.data.len(), h.drops, if h.matched { "; the pattern came" } else { "" }));
    if h.drops > 0 {
        ctx.warn(format!("the probe dropped {} bytes on this port (its tap buffer was full)", h.drops));
    }
    ctx.put("bytes", h.data.len());
    ctx.put("drops", h.drops);
    ctx.put("time_from", from);
    ctx.put("lines", ls);
    ctx.put("text", String::from_utf8_lossy(&h.data));
}

/// `dory uart read`
pub fn read(ctx: &mut Ctx) -> Result<(), Fail> {
    let (port, baud) = port_baud(ctx);
    let secs = ctx.float_or("--seconds", 1.0);
    let until = ctx.get("--until").map(str::to_string);
    let mut d = ctx.bench.link()?;
    tap_on(&mut *d, port, baud)?;
    let h = listen(&mut *d, port, secs, until.as_deref());
    tap_off(&mut *d);
    let t0 = h.records.first().map(|r| r.0).unwrap_or(0);
    report(ctx, &h, t0, "the first byte");
    if let (Some(p), false) = (&until, h.matched) {
        return Err(Fail::new("timeout", format!("{p:?} didn't come in {secs} s")));
    }
    Ok(())
}

fn unescape(s: &str) -> Vec<u8> {
    s.replace("\\r", "\r").replace("\\n", "\n").replace("\\t", "\t").into_bytes()
}

/// `dory uart send TEXT`
pub fn send(ctx: &mut Ctx) -> Result<(), Fail> {
    let (port, baud) = port_baud(ctx);
    let data = unescape(ctx.req("TEXT"));
    let mut d = ctx.bench.link()?;
    tap_on(&mut *d, port, baud)?;
    let mut sent = 0;
    let t = Instant::now();
    while sent < data.len() {
        let n = (data.len() - sent).min(32);
        let f = d.request(&send_request(port, &data[sent..sent + n]))?;
        sent += send_taken(&f).ok_or_else(|| Fail::new("wire_error", format!("UARTTX answer {f:02x?}")))?;
        if t.elapsed() > Duration::from_secs(10) {
            tap_off(&mut *d);
            return Err(Fail::new("timeout", format!("the UART took {sent} of {} bytes in 10 s", data.len())));
        }
    }
    tap_off(&mut *d);
    ctx.say(format!("sent {sent} bytes on port {port}"));
    ctx.put("sent", sent);
    Ok(())
}

/// `dory uart reset-capture`: the tap armed on the probe, then nRESET pulsed by the probe itself, so the first
/// byte the board prints after reset is never lost to a round trip
pub fn reset_capture(ctx: &mut Ctx) -> Result<(), Fail> {
    let (port, baud) = port_baud(ctx);
    let secs = ctx.float_or("--seconds", 2.0);
    let low_ms = ctx.num_or("--low-ms", 20).min(65535) as u16;
    let until = ctx.get("--until").map(str::to_string);
    let mut d = ctx.bench.link()?;
    tap_on(&mut *d, port, baud)?;
    let f = d.request(&reset_capture_request(1 << port, low_ms))?;
    let t0 = reset_capture_ts(&f).ok_or_else(|| Fail::new("unsupported", format!("RSTCAP answer {f:02x?}: firmware without it?")))?;
    let h = listen(&mut *d, port, secs, until.as_deref());
    tap_off(&mut *d);
    report(ctx, &h, t0, "the reset's release");
    if let (Some(p), false) = (&until, h.matched) {
        return Err(Fail::new("timeout", format!("{p:?} didn't come in {secs} s after the reset")));
    }
    Ok(())
}

/// `dory uart selftest`: the UART's own loopback inside the probe (nothing wired): N bytes out, all back in the tap?
pub fn selftest(ctx: &mut Ctx) -> Result<(), Fail> {
    let (port, baud) = port_baud(ctx);
    let n = ctx.num_or("--bytes", 1024) as usize;
    let want: Vec<u8> = (0..n).map(|i| (i * 7 + i / 251) as u8).collect();
    let mut d = ctx.bench.link()?;
    tap_on(&mut *d, port, baud)?;
    d.request(&loopback_request(port, true))?;
    while d.recv(Duration::from_millis(50)).is_ok() {}
    let (mut sent, mut asked, mut got, mut drops) = (0, 0, vec![], 0);
    let t0 = Instant::now();
    // 10 bits a byte at the baud, twice over, and a second
    let limit = Duration::from_secs_f64(2.0 * n as f64 * 10.0 / baud as f64 + 1.0);
    while got.len() < n && t0.elapsed() < limit {
        if sent < n && asked == 0 {
            asked = (n - sent).min(32);
            d.send(&send_request(port, &want[sent..sent + asked]))?;
        }
        while let Ok(f) = d.recv(Duration::from_millis(if sent < n { 1 } else { 100 })) {
            if let Some(k) = send_taken(&f) {
                sent += k;
                asked = 0;
            } else if let Some(r) = TapRecord::decode(&f).filter(|r| r.port == port) {
                drops = r.drops;
                got.extend_from_slice(&r.data);
            }
            if sent < n && asked == 0 {
                break;
            }
        }
    }
    let _ = d.request(&loopback_request(port, false));
    tap_off(&mut *d);
    let same = got == want;
    let first_bad = got.iter().zip(&want).position(|(x, y)| x != y);
    ctx.say(format!("port {port} loopback: sent {sent}, the tap got {} back, {} dropped: {}", got.len(), drops, if same { "every byte, in order" } else { "DIFFERENT" }));
    ctx.put("sent", sent);
    ctx.put("got", got.len());
    ctx.put("drops", drops);
    ctx.put("same", same);
    ctx.put("seconds", t0.elapsed().as_secs_f64());
    if !same {
        return Err(Fail::new("wire_error", format!("loopback: {} of {n} bytes back, first difference at {first_bad:?}", got.len())));
    }
    Ok(())
}
