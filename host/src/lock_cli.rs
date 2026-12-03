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

/// The tap on for `port` at `baud`. In a session that holds the tap, its other port stays on (the session's
/// mask grows, the baud is the session's from now on).
fn tap_on(ctx: &mut Ctx, d: &mut dyn Link, port: u8, baud: u32) -> Result<(), Fail> {
    let (mask, b0, b1) = match &mut ctx.bench.tap {
        Some(t) => {
            t.mask |= 1 << port;
            t.baud[port as usize & 1] = baud;
            (t.mask, t.baud[0], t.baud[1])
        }
        None if port == 0 => (1, baud, 0),
        None => (2, 0, baud),
    };
    let f = d.request(&tap_request(mask, b0, b1))?;
    // the firmware answers 0x0C alone (dory_engine.c)
    if f.len() > 1 && f[1] != 0 {
        return Err(Fail::new("unsupported", format!("the probe didn't take the tap request ({f:02x?}): firmware without the UART tap?")).hint("firmware with docs/148 U1 (out/dory_on_pico2.e5-*.uf2)"));
    }
    Ok(())
}

/// The tap off, unless a session holds it (then it stays on to the session's end)
fn tap_off(ctx: &Ctx, d: &mut dyn Link) {
    if ctx.bench.tap.is_none() {
        let _ = d.request(&tap_request(0, 0, 0));
    }
}

/// What came in, until a deadline or a pattern
struct Heard {
    data: Vec<u8>,
    /// (probe us, bytes) per record
    records: Vec<(u32, Vec<u8>)>,
    drops: u32,
    matched: bool,
}

impl Heard {
    fn take(&mut self, r: TapRecord) {
        self.drops = r.drops;
        self.data.extend_from_slice(&r.data);
        self.records.push((r.ts_us, r.data));
    }
}

/// A record as a session's event: sent as it comes
fn uart_event(ctx: &Ctx, r: &TapRecord) {
    ctx.event(json!({"kind": "uart", "port": r.port, "ts_us": r.ts_us, "text": String::from_utf8_lossy(&r.data), "drops": r.drops}));
}

/// What comes on `port` for `secs` (or until `until` comes). In a session that holds the tap every record is
/// in its buffer, whoever read it off the wire (a request in between skips them): there, `from` is where in the
/// buffer this listen starts (sequence number), and what's already there from it counts too.
fn listen(ctx: &Ctx, d: &mut dyn Link, port: u8, secs: f64, until: Option<&str>, h: &mut Heard, from: u64) {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    let take = |r: TapRecord, h: &mut Heard| -> bool {
        uart_event(ctx, &r);
        h.take(r);
        let m = until.is_some_and(|p| String::from_utf8_lossy(&h.data).contains(p));
        h.matched |= m;
        m
    };
    let Some(buf) = ctx.bench.tap.as_ref().map(|t| t.buf.clone()) else {
        while Instant::now() < end && !dory_probe::interrupt::hit() {
            let Ok(f) = d.recv(Duration::from_millis(20)) else { continue };
            let Some(r) = TapRecord::decode(&f) else { continue };
            if r.port == port && take(r, h) {
                return;
            }
        }
        return;
    };
    let mut cursor = from;
    loop {
        let got = {
            let b = buf.borrow();
            let rs = b.since(port, cursor);
            cursor = b.next();
            rs
        };
        for r in got {
            if take(r, h) {
                return;
            }
        }
        if Instant::now() >= end || dory_probe::interrupt::hit() {
            return;
        }
        // whatever comes (a TAP record lands in the buffer on the way)
        let _ = d.recv(Duration::from_millis(20));
    }
}

/// Where a listen that starts now begins in a session's buffer (0 outside one: unused)
fn now_mark(ctx: &Ctx) -> u64 {
    ctx.bench.tap.as_ref().map(|t| t.buf.borrow().next()).unwrap_or(0)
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

/// `--since`: where in a session's tap buffer a read starts
enum Since {
    Start,
    Last,
}

fn since(ctx: &Ctx) -> Result<Option<Since>, Fail> {
    let Some(w) = ctx.get("--since") else { return Ok(None) };
    let s = match w.trim().to_ascii_lowercase().replace(['-', '_'], " ").as_str() {
        "session start" | "start" => Since::Start,
        "last" | "last read" => Since::Last,
        _ => return Err(Fail::usage(format!("--since {w}: \"session start\" or \"last read\""))),
    };
    if ctx.bench.tap.is_none() {
        return Err(Fail::usage("--since reads a session's tap buffer: only in dory serve or dory mcp, on firmware with the tap"));
    }
    Ok(Some(s))
}

/// `dory uart read`
pub fn read(ctx: &mut Ctx) -> Result<(), Fail> {
    let (port, baud) = port_baud(ctx);
    let from = since(ctx)?;
    let secs = ctx.float_or("--seconds", if from.is_some() { 0.0 } else { 1.0 });
    let until = ctx.get("--until").map(str::to_string);
    let mut d = ctx.bench.link()?;
    let mut start = now_mark(ctx);
    tap_on(ctx, &mut *d, port, baud)?;
    if let Some(f) = &from {
        // what's still on the interface goes into the buffer first
        ctx.bench.drain_tap();
        let buf = ctx.bench.tap.as_ref().expect("checked by since()").buf.clone();
        start = match f {
            Since::Start => 0,
            Since::Last => buf.borrow().mark[port as usize & 1],
        };
    }
    let mut h = Heard { data: vec![], records: vec![], drops: 0, matched: false };
    listen(ctx, &mut *d, port, secs, until.as_deref(), &mut h, start);
    tap_off(ctx, &mut *d);
    let t0 = h.records.first().map(|r| r.0).unwrap_or(0);
    report(ctx, &h, t0, "the first byte");
    if let Some(t) = &ctx.bench.tap {
        let (next, lost) = {
            let b = t.buf.borrow();
            (b.next(), b.host_dropped_bytes)
        };
        t.buf.borrow_mut().mark[port as usize & 1] = next;
        if let Some(f) = &from {
            ctx.put("since", match f {
                Since::Start => "session start",
                Since::Last => "last read",
            });
            if lost > 0 && matches!(f, Since::Start) {
                ctx.warn(format!("the host buffer let go of the oldest {lost} bytes (it keeps {} MB)", crate::uart_tap::TapBuffer::CAP >> 20));
            }
            ctx.put("host_dropped_bytes", lost);
        }
    }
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
    tap_on(ctx, &mut *d, port, baud)?;
    let mut sent = 0;
    let t = Instant::now();
    while sent < data.len() {
        let n = (data.len() - sent).min(32);
        let f = d.request(&send_request(port, &data[sent..sent + n]))?;
        sent += send_taken(&f).ok_or_else(|| Fail::new("wire_error", format!("UARTTX answer {f:02x?}")))?;
        if t.elapsed() > Duration::from_secs(10) {
            tap_off(ctx, &mut *d);
            return Err(Fail::new("timeout", format!("the UART took {sent} of {} bytes in 10 s", data.len())));
        }
    }
    tap_off(ctx, &mut *d);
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
    tap_on(ctx, &mut *d, port, baud)?;
    let start = now_mark(ctx);
    let f = d.request(&reset_capture_request(1 << port, low_ms))?;
    let t0 = reset_capture_ts(&f).ok_or_else(|| Fail::new("unsupported", format!("RSTCAP answer {f:02x?}: firmware without it?")))?;
    // RSTCAP arms the tap for its own port: a session's other port goes back on
    if ctx.bench.tap.is_some() {
        tap_on(ctx, &mut *d, port, baud)?;
    }
    let mut h = Heard { data: vec![], records: vec![], drops: 0, matched: false };
    listen(ctx, &mut *d, port, secs, until.as_deref(), &mut h, start);
    tap_off(ctx, &mut *d);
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
    tap_on(ctx, &mut *d, port, baud)?;
    // a session's buffer is what the target sent: the loopback's bytes aren't
    ctx.bench.drain_tap();
    let pause = |ctx: &Ctx, on: bool| {
        if let Some(t) = &ctx.bench.tap {
            let mut b = t.buf.borrow_mut();
            b.paused = if on { b.paused | 1 << port } else { b.paused & !(1 << port) };
        }
    };
    pause(ctx, true);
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
    while d.recv(Duration::from_millis(20)).is_ok() {}
    pause(ctx, false);
    tap_off(ctx, &mut *d);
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
