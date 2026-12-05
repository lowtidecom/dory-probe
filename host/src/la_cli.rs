//! `dory la capture/arm/read/decode` and `--capture` on the bus commands (dulse-design docs/153): Dory's own pins
//! sampled by a PIO state machine into the probe's RAM (firmware src/dory_la.c), brought back, decoded, written
//! as VCD or sigrok `.sr`. Inspect: it only reads pins. The capture and its decoders are in la.rs.

use crate::cli::{Ctx, Fail};
use dory_probe::la::{self, Capture, Trig};
use dory_probe::link::Link;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::time::Duration;

fn usage(m: impl Into<String>) -> Fail {
    Fail::new("usage", m)
}

/// Pins: GP5,GP13 or GP0-GP15
fn pin_list(s: &str) -> Result<Vec<u8>, Fail> {
    let mut v = vec![];
    for part in s.split(',').filter(|p| !p.trim().is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b) = (la::gpio(a).map_err(usage)?, la::gpio(b).map_err(usage)?);
                v.extend(a.min(b)..=a.max(b));
            }
            None => v.push(la::gpio(part).map_err(usage)?),
        }
    }
    v.sort_unstable();
    v.dedup();
    if v.is_empty() {
        return Err(usage(format!("--pins {s}: no pins")));
    }
    Ok(v)
}

fn pin_list_ordered(s: &str) -> Result<Vec<u8>, Fail> {
    s.split(',').map(|x| la::gpio(x).map_err(usage)).collect()
}

/// --depth: a time (200ms, 2s, 500us) or a number of samples (100k, 4096); None: the whole buffer
fn depth(s: Option<&str>, rate: f64) -> Result<Option<u64>, Fail> {
    let Some(s) = s else { return Ok(None) };
    let t = s.trim();
    let secs = if let Some(n) = t.strip_suffix("ms") {
        n.parse::<f64>().ok().map(|v| v / 1e3)
    } else if let Some(n) = t.strip_suffix("us") {
        n.parse::<f64>().ok().map(|v| v / 1e6)
    } else if let Some(n) = t.strip_suffix('s') {
        n.parse::<f64>().ok()
    } else {
        None
    };
    if let Some(x) = secs {
        return Ok(Some((x * rate).ceil() as u64));
    }
    la::parse_rate(t).map(|v| Some(v as u64)).map_err(|_| usage(format!("--depth {s}: a time (200ms, 2s) or samples (100k)")))
}

pub fn mhz(hz: f64) -> String {
    let (v, u) = if hz >= 1e6 { (hz / 1e6, "MHz") } else if hz >= 1e3 { (hz / 1e3, "kHz") } else { (hz, "Hz") };
    let s = format!("{v:.3}");
    format!("{} {u}", s.trim_end_matches('0').trim_end_matches('.'))
}

/// What `la arm` and `la capture` take: the rows, and the block, rate (checked against what's been measured),
/// depth, trigger and pre-trigger part
struct Plan {
    rows: Vec<u8>,
    arm: la::Arm,
}

fn plan(ctx: &Ctx) -> Result<Plan, Fail> {
    let rows = pin_list(ctx.get("--pins").unwrap_or("GP0-GP15"))?;
    let (base, count) = la::block(&rows).map_err(usage)?;
    let rate = la::parse_rate(ctx.get("--rate").unwrap_or("1M")).map_err(usage)?;
    let max = la::max_rate(count).expect("block() gives 16 at most");
    if rate > max {
        return Err(usage(format!("{count} pins at {} is past what's been checked ({}): a lower --rate, or fewer pins ({} at 8 at most, {} at 16)", mhz(rate), mhz(max), mhz(la::MAX_RATE_8), mhz(la::MAX_RATE_16))));
    }
    let spw = 32 / count as u64;
    let max_samples = la::MAX_WORDS as u64 * spw;
    let samples = depth(ctx.get("--depth"), rate)?.unwrap_or(max_samples);
    if samples > max_samples {
        return Err(usage(format!("--depth: {samples} samples of {count} pins is more than the probe's {} KB holds ({max_samples}, {:.3} s at {})", la::MAX_WORDS / 256, max_samples as f64 / rate, mhz(rate))));
    }
    let words = samples.div_ceil(spw).max(1) as u32;
    let trig = Trig::parse(ctx.get("--trigger").unwrap_or("now")).map_err(usage)?;
    let pre_words = match ctx.get("--pre") {
        None => 0,
        Some(p) => {
            if !matches!(trig, Trig::Low(_) | Trig::High(_)) {
                return Err(usage("--pre: with a pin trigger (--trigger low:GPn or high:GPn), the only kind that has a 'before'"));
            }
            let pc: f64 = p.trim().trim_end_matches('%').parse().map_err(|_| usage(format!("--pre {p}: a percentage, e.g. 10%")))?;
            if !(0.0..100.0).contains(&pc) {
                return Err(usage("--pre: 0% to 99%"));
            }
            ((words as f64 * pc / 100.0).round() as u32).min(words - 1)
        }
    };
    Ok(Plan { rows, arm: la::Arm { base, count, rate_hz: rate, words, trig, pre_words } })
}

fn do_arm(d: &mut dyn Link, a: &la::Arm) -> Result<f64, Fail> {
    match la::arm(d, a)? {
        Ok(r) => Ok(r),
        Err(la::Refusal::NotOnChip) => Err(Fail::new("unsupported", "no pio2 on this chip: the capture needs an RP2350 (Pico 2) Dory")),
        Err(la::Refusal::PioTaken) => Err(Fail::new("probe_busy", "pio2 has no room left for the capture: an FI trigger is running in it (dory trigger). The two cannot share the block; let the trigger's shots finish and ask again")),
        Err(la::Refusal::Bad(f)) => Err(Fail::new("unsupported", format!("the probe refused the capture ({f:02x?}): pins, depth or rate out of range, or firmware older than docs/153's"))),
    }
}

fn say_armed(ctx: &mut Ctx, p: &Plan, real: f64) {
    let a = &p.arm;
    let samples = a.words as u64 * 32 / a.count as u64;
    let secs = samples as f64 / real;
    let pre = if a.pre_words > 0 { format!(", {:.0}% before it", a.pre_words as f64 * 100.0 / a.words as f64) } else { String::new() };
    ctx.say(format!("armed: GP{}-GP{} at {}, {samples} samples ({secs:.4} s), trigger {}{pre}", a.base, a.base + a.count - 1, mhz(real), a.trig.name()));
    ctx.put("base", a.base);
    ctx.put("count", a.count);
    ctx.put("rate_hz", real);
    ctx.put("samples", samples);
    ctx.put("seconds", secs);
    ctx.put("trigger", a.trig.name());
    ctx.put("pre_words", a.pre_words);
}

pub fn arm(ctx: &mut Ctx) -> Result<(), Fail> {
    let p = plan(ctx)?;
    let mut d = ctx.bench.link()?;
    let real = do_arm(&mut *d, &p.arm)?;
    say_armed(ctx, &p, real);
    Ok(())
}

/// A capture that lost samples is an error: nothing written, nothing decoded (Q3)
fn check_stall(c: &Capture) -> Result<(), Fail> {
    if c.stalled {
        return Err(Fail::new(
            "wire_error",
            format!("samples were lost: the PIO's FIFO overflowed (DMA didn't keep up) at {} with {} pins; a lower --rate", mhz(c.rate_hz), c.count),
        ));
    }
    Ok(())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

fn need(c: &Capture, pins: &[u8]) -> Result<(), Fail> {
    match pins.iter().find(|p| !c.has(**p)) {
        Some(p) => Err(usage(format!("GP{p} isn't in the capture (GP{}-GP{})", c.base, c.base + c.count - 1))),
        None => Ok(()),
    }
}

fn file_bytes(c: &Capture, path: &str, rows: &[u8]) -> Result<Vec<u8>, Fail> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".vcd") {
        let pins: Vec<u8> = rows.iter().copied().filter(|p| c.has(*p)).collect();
        Ok(la::to_vcd(c, &pins).into_bytes())
    } else if lower.ends_with(".sr") {
        Ok(la::to_sr(c))
    } else if lower.ends_with(".bin") {
        Ok(la::to_bin(c))
    } else {
        Err(usage(format!("--out {path}: .vcd, .sr or .bin")))
    }
}

/// What a capture is, its rows, then the file and the decoders asked for
fn show(ctx: &mut Ctx, c: &Capture, rows: &[u8]) -> Result<(), Fail> {
    let n = c.samples();
    let secs = n as f64 / c.rate_hz;
    let trig = match c.trigger {
        Some(t) => format!(", trigger at sample {t} ({:.1} us)", c.us(t as f64)),
        None => String::new(),
    };
    ctx.say(format!("{n} samples of GP{}-GP{} at {} ({secs:.4} s){}{trig}", c.base, c.base + c.count - 1, mhz(c.rate_hz), if c.complete { "" } else { ", stopped early" }));
    let mut rv = vec![];
    for &p in rows {
        if !c.has(p) {
            continue;
        }
        let (l0, e) = c.edges(p);
        let first = e.first().map(|&k| c.us(k as f64));
        ctx.say(format!("  GP{p:<2} starts {}, {:>6} edges{}", l0 as u8, e.len(), first.map(|u| format!(", the first at {u:.1} us")).unwrap_or_default()));
        rv.push(json!({"pin": format!("GP{p}"), "start": l0 as u8, "edges": e.len(), "first_edge_us": first}));
    }
    ctx.put("base", c.base);
    ctx.put("count", c.count);
    ctx.put("rate_hz", c.rate_hz);
    ctx.put("samples", n);
    ctx.put("seconds", secs);
    ctx.put("complete", c.complete);
    ctx.put("trigger_sample", c.trigger);
    ctx.put("t_start_us", c.t_start_us);
    ctx.put("rows", rv);
    ctx.put("marks", c.marks.iter().map(|m| json!({"tag": m.tag, "sample": m.sample, "t_us": m.t_us})).collect::<Vec<_>>());
    if let Some(path) = ctx.get("--out").map(str::to_string) {
        let bytes = file_bytes(c, &path, rows)?;
        ctx.write_file(&path, &bytes)?;
        ctx.say(format!("wrote {path} ({} bytes)", bytes.len()));
        ctx.put("out", path);
    }
    decode(ctx, c)
}

/// The decoders asked for (--uart, --i2c, --spi), each said and put in the result
fn decode(ctx: &mut Ctx, c: &Capture) -> Result<(), Fail> {
    let mut out = serde_json::Map::new();
    if let Some(u) = ctx.get("--uart").map(str::to_string) {
        let (p, b) = match u.split_once(':') {
            Some((p, b)) => (la::gpio(p).map_err(usage)?, Some(b.parse::<f64>().map_err(|_| usage(format!("--uart {u}: GPn[:BAUD]")))?)),
            None => (la::gpio(&u).map_err(usage)?, None),
        };
        need(c, &[p])?;
        let baud = match b {
            Some(b) => b,
            None => la::measure_baud(c, p).ok_or_else(|| Fail::new("unsupported", format!("GP{p}: no usual baud fits its pulses (or there are too few); give one (--uart GP{p}:9600)")))?,
        };
        let bytes = la::uart(c, p, baud);
        let v: Vec<u8> = bytes.iter().map(|b| b.value).collect();
        let bad = bytes.iter().filter(|b| !b.stop_ok).count();
        ctx.say(format!(
            "uart GP{p} at {baud:.0}{}: {} bytes {:?}{}",
            if b.is_none() { " (measured)" } else { "" },
            v.len(),
            String::from_utf8_lossy(&v),
            if bad > 0 { format!(", {bad} with a bad stop bit") } else { String::new() }
        ));
        out.insert("uart".into(), json!({"pin": format!("GP{p}"), "baud": baud, "measured": b.is_none(), "hex": hex(&v), "text": String::from_utf8_lossy(&v), "bad_stop": bad, "at": bytes.iter().map(|b| b.at).collect::<Vec<_>>()}));
    }
    if let Some(i) = ctx.get("--i2c").map(str::to_string) {
        let p = pin_list_ordered(&i)?;
        if p.len() != 2 {
            return Err(usage("--i2c SCL,SDA"));
        }
        need(c, &p)?;
        let ev = la::i2c(c, p[0], p[1]);
        let words = la::i2c_words(&ev);
        ctx.say(format!("i2c SCL GP{} SDA GP{}: {}", p[0], p[1], if words.is_empty() { "nothing" } else { &words }));
        // each event at its sample, for a view to draw over the trace
        let events: Vec<Value> = ev
            .iter()
            .map(|e| match e {
                la::I2c::Start { at, repeated } => json!({"at": at, "text": if *repeated { "Sr" } else { "S" }}),
                la::I2c::Stop { at } => json!({"at": at, "text": "P"}),
                la::I2c::Byte { at, value, ack, addr: true } => json!({"at": at, "text": format!("{:02x}{}{}", value >> 1, if value & 1 == 1 { "R" } else { "W" }, if *ack { "+" } else { "-" })}),
                la::I2c::Byte { at, value, ack, .. } => json!({"at": at, "text": format!("{value:02x}{}", if *ack { "+" } else { "-" })}),
            })
            .collect();
        out.insert("i2c".into(), json!({"scl": format!("GP{}", p[0]), "sda": format!("GP{}", p[1]), "words": words, "events": events}));
    }
    if let Some(s) = ctx.get("--spi").map(str::to_string) {
        let mut parts: Vec<&str> = s.split(',').collect();
        let mode = match parts.last() {
            Some(m) if m.len() == 1 && m.chars().all(|c| c.is_ascii_digit()) => parts.pop().unwrap().parse::<u8>().unwrap(),
            _ => 0,
        };
        if mode > 3 || !(3..=4).contains(&parts.len()) {
            return Err(usage("--spi CS,SCK,MOSI[,MISO][,MODE 0-3]"));
        }
        let p = parts.iter().map(|x| la::gpio(x).map_err(usage)).collect::<Result<Vec<u8>, Fail>>()?;
        need(c, &p)?;
        let f = la::spi(c, p[0], p[1], p[2], p.get(3).copied(), mode);
        for (k, fr) in f.iter().enumerate() {
            ctx.say(format!("spi mode {mode} frame {k}: MOSI {}{}", hex(&fr.mosi), if p.len() == 4 { format!(", MISO {}", hex(&fr.miso)) } else { String::new() }));
        }
        if f.is_empty() {
            ctx.say("spi: no frame (CS never went low)");
        }
        out.insert("spi".into(), json!({"mode": mode, "frames": f.iter().map(|fr| json!({"at": fr.at, "mosi": hex(&fr.mosi), "miso": hex(&fr.miso)})).collect::<Vec<_>>()}));
    }
    if !out.is_empty() {
        ctx.put("decoded", Value::Object(out));
    }
    Ok(())
}

pub fn read(ctx: &mut Ctx) -> Result<(), Fail> {
    let wait = ctx.float_or("--wait", 5.0);
    let rows = match ctx.get("--pins") {
        Some(p) => Some(pin_list(p)?),
        None => None,
    };
    let mut d = ctx.bench.link()?;
    let c = la::fetch(&mut *d, Duration::from_secs_f64(wait))?;
    drop(d);
    check_stall(&c)?;
    let rows = rows.unwrap_or_else(|| c.pins());
    show(ctx, &c, &rows)
}

pub fn capture(ctx: &mut Ctx) -> Result<(), Fail> {
    let p = plan(ctx)?;
    let mut d = ctx.bench.link()?;
    let real = do_arm(&mut *d, &p.arm)?;
    // the capture's own time and then some; a trigger that never comes ends it at --wait
    let secs = p.arm.words as f64 * 32.0 / p.arm.count as f64 / real;
    let wait = ctx.float_or("--wait", secs + 5.0);
    let c = la::fetch(&mut *d, Duration::from_secs_f64(wait))?;
    drop(d);
    check_stall(&c)?;
    if !c.complete {
        ctx.warn(format!("the capture didn't finish in {wait:.1} s (its trigger, {}, didn't come?): what was taken is below", p.arm.trig.name()));
    }
    show(ctx, &c, &p.rows)
}

pub fn decode_file(ctx: &mut Ctx) -> Result<(), Fail> {
    let path = ctx.req("FILE").to_string();
    if ctx.get("--out").is_some_and(|o| o == path) {
        return Err(usage("--out: not the file being read"));
    }
    let bytes = ctx.read_file(&path)?;
    let lower = path.to_ascii_lowercase();
    let c = if lower.ends_with(".sr") {
        la::from_sr(&bytes)
    } else if lower.ends_with(".vcd") {
        la::from_vcd(&String::from_utf8_lossy(&bytes))
    } else if lower.ends_with(".bin") {
        // the raw words hold no pins or rate: --pins is the block, --rate the rate
        let (Some(p), Some(r)) = (ctx.get("--pins"), ctx.get("--rate")) else {
            return Err(usage("a .bin has no pins or rate in it: --pins (the block it was, GP0-GP7) and --rate"));
        };
        let pins = pin_list(p)?;
        let (base, count) = (pins[0], pins.len() as u8);
        if ![1u8, 2, 4, 8, 16, 32].contains(&count) || pins.windows(2).any(|w| w[1] != w[0] + 1) {
            return Err(usage("--pins: the .bin's block, 1, 2, 4, 8, 16 or 32 pins in a row (GP0-GP7)"));
        }
        let words: Vec<u32> = bytes.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
        let len = words.len() as u64 * 32 / count as u64;
        Ok(Capture { base, count, rate_hz: la::parse_rate(r).map_err(usage)?, words, len, trigger: None, marks: vec![], stalled: false, complete: true, t_start_us: 0 })
    } else {
        Err(format!("{path}: a .vcd, .sr or .bin"))
    }
    .map_err(|e| Fail::new("unsupported", e))?;
    let rows = match ctx.get("--pins") {
        Some(p) => pin_list(p)?,
        None => c.pins(),
    };
    show(ctx, &c, &rows)
}

// ------------------------------------------------------------------ --capture on the bus commands

/// `--capture GPn[,..]` on `bus uart/i2c/spi`: Dory's GPIOs wired to the bus's pins, in the bus's own order (TX;
/// SCL,SDA; CS,SCK,MOSI[,MISO]), at `--rate` (1M); `--capture-out FILE` keeps it
pub struct BusCap {
    pub pins: Vec<u8>,
    pub rate: f64,
}

thread_local! {
    static LAST: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

impl BusCap {
    pub fn from_ctx(ctx: &Ctx) -> Result<Option<BusCap>, Fail> {
        let Some(s) = ctx.get("--capture") else { return Ok(None) };
        let pins = pin_list_ordered(s)?;
        let rate = la::parse_rate(ctx.get("--rate").unwrap_or("1M")).map_err(usage)?;
        Ok(Some(BusCap { pins, rate }))
    }
    fn arm_of(&self, trig: Trig, pre: bool) -> Result<la::Arm, Fail> {
        let (base, count) = la::block(&self.pins).map_err(usage)?;
        let max = la::max_rate(count).expect("16 at most");
        if self.rate > max {
            return Err(usage(format!("--rate: {count} pins at {} is past what's been checked ({})", mhz(self.rate), mhz(max))));
        }
        let words = la::MAX_WORDS;
        Ok(la::Arm { base, count, rate_hz: self.rate, words, trig, pre_words: if pre { words / 10 } else { 0 } })
    }
    /// The pin whose first fall starts the transaction: SDA for I2C (its start condition), else the first
    fn trigger_pin(&self) -> u8 {
        if self.pins.len() == 2 {
            self.pins[1]
        } else {
            self.pins[0]
        }
    }
    /// Armed to start at the engine's LASTART op ([`la::StartRunner`]): core-direct, where the probe runs the bus
    pub fn arm_start(&self, d: &mut dyn Link) -> Result<(), Fail> {
        LAST.with(|l| *l.borrow_mut() = None);
        do_arm(d, &self.arm_of(Trig::Start, false)?).map(|_| ())
    }
    /// Armed on the transaction's first falling edge with 10% kept from before it: the routine on the target, or
    /// boundary scan, whose start the probe doesn't see
    pub fn arm_edge(&self, ctx: &mut Ctx) -> Result<(), Fail> {
        LAST.with(|l| *l.borrow_mut() = None);
        let a = self.arm_of(Trig::Low(self.trigger_pin()), true)?;
        let mut d = ctx.bench.link()?;
        do_arm(&mut *d, &a).map(|_| ())
    }
    /// The capture back, stopped now (the transaction is over), kept for [`report`]
    pub fn fetch(d: &mut dyn Link) -> Result<(), Fail> {
        let c = la::fetch(d, Duration::ZERO)?;
        LAST.with(|l| *l.borrow_mut() = Some(c));
        Ok(())
    }
    pub fn fetch_ctx(ctx: &mut Ctx) -> Result<(), Fail> {
        let mut d = ctx.bench.link()?;
        BusCap::fetch(&mut *d)
    }
}

/// What the bus command meant to put on the wire, to set against the capture
pub enum Sent<'a> {
    Uart { bytes: &'a [u8], baud: f64 },
    I2c { addr: u8, write: &'a [u8], read: &'a [u8] },
    Spi { write: &'a [u8], read: &'a [u8] },
}

/// The capture [`BusCap::fetch`] kept, decoded with the bus's own decoder and set against what was meant
pub fn report(ctx: &mut Ctx, sent: Sent) -> Result<(), Fail> {
    let Some(cap) = BusCap::from_ctx(ctx)? else { return Ok(()) };
    let Some(c) = LAST.with(|l| l.borrow_mut().take()) else {
        return Err(Fail::new("wire_error", "--capture: no capture came back"));
    };
    check_stall(&c)?;
    let p = &cap.pins;
    let mut v = json!({"pins": p.iter().map(|x| format!("GP{x}")).collect::<Vec<_>>(), "rate_hz": c.rate_hz, "samples": c.samples(), "trigger_sample": c.trigger});
    let lines: Vec<String> = match sent {
        Sent::Uart { bytes, baud } => {
            let got = la::uart(&c, p[0], baud);
            let wire: Vec<u8> = got.iter().map(|b| b.value).collect();
            // after the bytes sent, a byte with no stop bit is a glitch or a held-low line, not another byte
            let extra = got.get(bytes.len()..).unwrap_or(&[]);
            let right = wire.starts_with(bytes) && extra.iter().all(|b| !b.stop_ok);
            let verdict = if right && !extra.is_empty() {
                format!("the bytes sent, then {} with no stop bit (a glitch or the line held low after)", extra.len())
            } else if right {
                "the bytes sent".to_string()
            } else {
                match wire.iter().zip(bytes).position(|(a, b)| a != b) {
                    Some(i) => format!("NOT the bytes sent: byte {i} is {:#04x}, sent {:#04x}", wire[i], bytes[i]),
                    None => format!("NOT the bytes sent ({} sent)", bytes.len()),
                }
            };
            let mut l = vec![format!("capture GP{}: the wire has {} bytes {:?}, {verdict}", p[0], wire.len(), String::from_utf8_lossy(&wire))];
            if let Some((i, name, err)) = la::uart_timing(&c, p[0], baud, &got) {
                l.push(format!("  worst edge: {name} of byte {i}, {:.1} us {} (a bit is {:.1} us)", err.abs(), if err >= 0.0 { "late" } else { "early" }, 1e6 / baud));
                v["worst_edge"] = json!({"byte": i, "bit": name, "us": err});
            }
            v["wire_hex"] = json!(hex(&wire));
            v["right"] = json!(right);
            l
        }
        Sent::I2c { addr, write, read } => {
            if p.len() != 2 {
                return Err(usage("--capture SCL,SDA for i2c"));
            }
            let ev = la::i2c(&c, p[0], p[1]);
            let words = la::i2c_words(&ev);
            let addr_ok = ev.iter().any(|e| matches!(e, la::I2c::Byte { value, addr: true, .. } if value >> 1 == addr));
            let data: Vec<u8> = ev.iter().filter_map(|e| match e { la::I2c::Byte { value, addr: false, .. } => Some(*value), _ => None }).collect();
            let right = addr_ok && data.starts_with(write) && data[write.len().min(data.len())..].ends_with(read);
            v["words"] = json!(words);
            v["right"] = json!(right);
            vec![format!("capture SCL GP{} SDA GP{}: {}; {}", p[0], p[1], if words.is_empty() { "nothing" } else { &words }, if right { "as meant" } else { "NOT what was meant" })]
        }
        Sent::Spi { write, read } => {
            if !(3..=4).contains(&p.len()) {
                return Err(usage("--capture CS,SCK,MOSI[,MISO] for spi"));
            }
            let f = la::spi(&c, p[0], p[1], p[2], p.get(3).copied(), 0);
            let mosi: Vec<u8> = f.iter().flat_map(|x| x.mosi.clone()).collect();
            let miso: Vec<u8> = f.iter().flat_map(|x| x.miso.clone()).collect();
            let right = mosi.starts_with(write) && (p.len() < 4 || miso.ends_with(read));
            v["mosi"] = json!(hex(&mosi));
            v["miso"] = json!(hex(&miso));
            v["right"] = json!(right);
            vec![format!("capture: {} frame(s), MOSI {}{}; {}", f.len(), hex(&mosi), if p.len() == 4 { format!(", MISO {}", hex(&miso)) } else { String::new() }, if right { "as meant" } else { "NOT what was meant" })]
        }
    };
    for l in lines {
        ctx.say(l);
    }
    if !v["right"].as_bool().unwrap_or(true) {
        ctx.findings.push("the capture doesn't match what the bus command meant to send".into());
    }
    if let Some(path) = ctx.get("--capture-out").map(str::to_string) {
        let bytes = file_bytes(&c, &path, p)?;
        ctx.write_file(&path, &bytes)?;
        v["out"] = json!(path);
    }
    ctx.put("capture", v);
    Ok(())
}
