//! Dory as a logic analyser (dulse-design docs/153): the probe's own pins sampled by a PIO state machine into its
//! RAM by DMA (firmware src/dory_la.c, ops 0x13-0x17, engine ops LASTART/LAMARK), and what the host does with a
//! capture: the decoders (UART, I2C, SPI), VCD and sigrok `.sr` files, and reading them back. Nothing here needs
//! USB, so the page's wasm `dory` has all of it.
//!
//! A capture is `count` pins from `base`, one sample every 1/rate s; sample k is bits k*count.. of the words read
//! as a little-endian bit stream, the lowest bit pin `base`.

use crate::dap::Error;
use crate::link::Link;
use crate::pins::{Runner, Step};
use std::time::Duration;

/// The probe's buffer: 288 KB, LA_WORDS in dory_la.c (code in flash, hot paths in RAM, since 2026-12-04)
pub const MAX_WORDS: u32 = 72 * 1024;
/// The rate promised, by pins in the block (docs/153 Q3, the owner's numbers); faster is refused. Measured
/// 2026-12-03 on the D862 Dory with SWD block reads streaming over USB alongside (bench/la-2026-12-03/rates): no
/// lost samples at 150 MHz (the PIO's top rate) with 1, 4, 8 or 16 pins; 32 pins at 150 MHz does lose them.
pub const MAX_RATE_8: f64 = 50e6;
pub const MAX_RATE_16: f64 = 25e6;
/// Pins in a block at most (Q2)
pub const MAX_PINS: u8 = 16;

pub use crate::engine::{OP_LAMARK, OP_LASTART};

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// A Dory GPIO by name: GP5, gp5 or 5
pub fn gpio(s: &str) -> Result<u8, String> {
    let t = s.trim();
    let t = t.strip_prefix("GP").or_else(|| t.strip_prefix("gp")).unwrap_or(t);
    t.parse::<u8>().ok().filter(|&n| n < 30).ok_or_else(|| format!("{s}: a Dory GPIO, GP0-GP29"))
}

/// A rate: 1000000, 1M, 2.5M, 500k
pub fn parse_rate(s: &str) -> Result<f64, String> {
    let t = s.trim().trim_end_matches("Hz").trim_end_matches("hz");
    let (n, m) = match t.chars().last() {
        Some('k' | 'K') => (&t[..t.len() - 1], 1e3),
        Some('M') => (&t[..t.len() - 1], 1e6),
        _ => (t, 1.0),
    };
    n.parse::<f64>().ok().filter(|v| *v > 0.0).map(|v| v * m).ok_or_else(|| format!("{s}: a rate, e.g. 1M, 500k or 2000000"))
}

/// What fits the pins: a block from a base with 1, 2, 4, 8 or 16 pins, the smallest that holds them all, from
/// GP0 when that's as small (Q2: one block, `in pins` takes a contiguous run)
pub fn block(pins: &[u8]) -> Result<(u8, u8), String> {
    let (lo, hi) = (*pins.iter().min().ok_or("no pins")?, *pins.iter().max().ok_or("no pins")?);
    let fit = |span: u32| [1u8, 2, 4, 8, 16].into_iter().find(|&c| c as u32 >= span);
    let from0 = fit(hi as u32 + 1);
    let fromlo = fit((hi - lo) as u32 + 1);
    match (from0, fromlo) {
        (Some(a), Some(b)) if a <= b => Ok((0, a)),
        (_, Some(b)) => Ok((lo, b)),
        _ => Err(format!("GP{lo} to GP{hi} is {} pins: a capture takes one block of {MAX_PINS} at most", hi - lo + 1)),
    }
}

/// The fastest rate promised for this many pins, None past 16
pub fn max_rate(count: u8) -> Option<f64> {
    match count {
        0..=8 => Some(MAX_RATE_8),
        9..=16 => Some(MAX_RATE_16),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trig {
    /// as the arm request arrives
    Now,
    /// a level on a pin
    Low(u8),
    High(u8),
    /// when the engine's next script starts
    Script,
    /// at the engine's LASTART op
    Start,
}

impl Trig {
    pub fn parse(s: &str) -> Result<Trig, String> {
        match s {
            "now" => Ok(Trig::Now),
            "script" => Ok(Trig::Script),
            "start" => Ok(Trig::Start),
            _ => match s.split_once(':') {
                Some(("low", p)) => Ok(Trig::Low(gpio(p)?)),
                Some(("high", p)) => Ok(Trig::High(gpio(p)?)),
                _ => Err(format!("--trigger {s}: now, script, start, low:GPn or high:GPn")),
            },
        }
    }
    fn code(self) -> (u8, u8) {
        match self {
            Trig::Now => (0, 0),
            Trig::Low(p) => (1, p),
            Trig::High(p) => (2, p),
            Trig::Script => (3, 0),
            Trig::Start => (4, 0),
        }
    }
    pub fn name(self) -> String {
        match self {
            Trig::Now => "now".into(),
            Trig::Low(p) => format!("low:GP{p}"),
            Trig::High(p) => format!("high:GP{p}"),
            Trig::Script => "script".into(),
            Trig::Start => "start".into(),
        }
    }
    fn pin_level(self) -> Option<(u8, bool)> {
        match self {
            Trig::Low(p) => Some((p, false)),
            Trig::High(p) => Some((p, true)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub base: u8,
    pub count: u8,
    pub rate_hz: f64,
    pub words: u32,
    pub trig: Trig,
    /// words kept from before a pin trigger (the ring), 0 for none
    pub pre_words: u32,
}

#[derive(Debug, Clone)]
pub struct Stat {
    pub state: u8,
    pub words: u32,
    pub t0: u32,
    pub clk: u32,
    pub stalled: bool,
    pub wrapped: bool,
    pub first: u32,
    pub trig_word: Option<u32>,
    pub base: u8,
    pub count: u8,
    pub div256: u32,
    /// what it was armed with (Now for an RP2040 Dory, which never arms)
    pub trig: Trig,
}

pub const STATES: [&str; 5] = ["idle", "armed", "running", "done", "stopping"];

pub fn stat(d: &mut dyn Link) -> Result<Stat, Error> {
    let f = d.request(&[0x14])?;
    if f.len() < 31 {
        return Err(Error::Unsupported(format!("LASTAT answered {f:02x?}: firmware without docs/153's logic analyser")));
    }
    let b = &f[1..];
    let tw = le32(&b[18..]);
    Ok(Stat {
        state: b[0],
        words: le32(&b[1..]),
        t0: le32(&b[5..]),
        clk: le32(&b[9..]),
        stalled: b[13] & 1 != 0,
        wrapped: b[13] & 2 != 0,
        first: le32(&b[14..]),
        trig_word: (tw != u32::MAX).then_some(tw),
        base: b[22],
        count: b[23],
        div256: le32(&b[24..]),
        trig: match b[28] {
            1 => Trig::Low(b[29]),
            2 => Trig::High(b[29]),
            3 => Trig::Script,
            4 => Trig::Start,
            _ => Trig::Now,
        },
    })
}

/// clk_sys / rate in 16.8 fixed point, as the PIO's divider takes it
pub fn div256(clk: u32, rate: f64) -> u32 {
    ((clk as f64 * 256.0 / rate).round() as u64).clamp(256, 65535 * 256 + 255) as u32
}

pub fn rate_of(clk: u32, div256: u32) -> f64 {
    clk as f64 * 256.0 / div256.max(1) as f64
}

/// Why the probe wouldn't arm
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotOnChip,
    /// pio2 has no instruction room left: the FI trigger is holding it (firmware dory_trig.c)
    PioTaken,
    Bad(Vec<u8>),
}

/// Arm a capture; the rate it really runs at (clk_sys over a 16.8 divider)
pub fn arm(d: &mut dyn Link, a: &Arm) -> Result<Result<f64, Refusal>, Error> {
    let f = d.request(&[0x14])?;
    // an RP2040 Dory's LASTAT is all zeros: clk_sys 0
    let clk = if f.len() >= 14 { le32(&f[10..]) } else { 0 };
    let div = div256(clk.max(1), a.rate_hz);
    let (t, tp) = a.trig.code();
    let mut r = vec![0x13, a.base, a.count, (div >> 8) as u8, (div >> 16) as u8, div as u8];
    r.extend_from_slice(&a.words.to_le_bytes());
    r.extend_from_slice(&[t, tp]);
    r.extend_from_slice(&a.pre_words.to_le_bytes());
    let f = d.request(&r)?;
    Ok(match f.get(1) {
        Some(0) => Ok(rate_of(clk, div)),
        Some(1) => Err(Refusal::NotOnChip),
        Some(3) => Err(Refusal::PioTaken),
        _ => Err(Refusal::Bad(f)),
    })
}

pub fn stop(d: &mut dyn Link) -> Result<(), Error> {
    d.request(&[0x16]).map(|_| ())
}

/// The LAMARK side log: (tag, words taken then, the probe's us)
pub fn marks(d: &mut dyn Link) -> Result<Vec<(u8, u32, u32)>, Error> {
    let f = d.request(&[0x17])?;
    let n = *f.get(1).unwrap_or(&0) as usize;
    Ok((0..n).filter(|i| f.len() >= 2 + (i + 1) * 9).map(|i| {
        let m = &f[2 + i * 9..];
        (m[0], le32(&m[1..]), le32(&m[5..]))
    }).collect())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub tag: u8,
    pub sample: u64,
    pub t_us: u32,
}

#[derive(Debug, Clone)]
pub struct Capture {
    pub base: u8,
    pub count: u8,
    pub rate_hz: f64,
    pub words: Vec<u32>,
    /// samples in it (the words can hold a few more)
    pub len: u64,
    /// the trigger's sample (0 when sampling started at it)
    pub trigger: Option<u64>,
    pub marks: Vec<Mark>,
    /// the FIFO overflowed: samples were lost
    pub stalled: bool,
    /// it ran to its length (not stopped early)
    pub complete: bool,
    /// the probe's clock when sampling started (0 if it doesn't know: a pin trigger)
    pub t_start_us: u32,
}

/// Wait for the capture (at most `wait`), stop it if it hasn't finished, and bring it back. A ring capture's
/// trigger the probe knows to a word or so; the samples say exactly where, when the pin is in the capture.
pub fn fetch(d: &mut dyn Link, wait: Duration) -> Result<Capture, Error> {
    let t = crate::clock::Instant::now();
    let mut s = stat(d)?;
    while !(s.state == 3 || s.state == 0) && t.elapsed() < wait {
        crate::clock::sleep(Duration::from_millis(10));
        s = stat(d)?;
    }
    let complete = s.state == 3;
    if !complete {
        stop(d)?;
        s = stat(d)?;
    }
    let count = s.count.max(1);
    let mut words = Vec::with_capacity(s.words as usize);
    let ranges: Vec<(u32, u32)> = if s.wrapped && s.first > 0 { vec![(s.first, s.words - s.first), (0, s.first)] } else { vec![(0, s.words)] };
    for (start, n) in ranges {
        let mut off = 0u32;
        while off < n {
            let k = (n - off).min(1024);
            let mut r = vec![0x15];
            r.extend_from_slice(&(start + off).to_le_bytes());
            r.extend_from_slice(&(k as u16).to_le_bytes());
            let f = d.request(&r)?;
            if f.len() < 5 + 4 * k as usize {
                return Err(Error::Transport(format!("LAREAD at {}: {} bytes", start + off, f.len())));
            }
            words.extend(f[5..5 + 4 * k as usize].chunks_exact(4).map(le32));
            off += k;
        }
    }
    let spw = 32 / count as u64;
    let len = words.len() as u64 * spw;
    let mut cap = Capture { base: s.base, count, rate_hz: rate_of(s.clk, s.div256), words, len, trigger: None, marks: vec![], stalled: s.stalled, complete, t_start_us: s.t0 };
    cap.trigger = match (s.trig_word, s.trig) {
        (Some(w), tr) => Some(cap.refine_trigger(w as u64 * spw, tr)),
        // a capture that waited for its trigger starts at it
        (None, Trig::Low(_) | Trig::High(_) | Trig::Script | Trig::Start) if s.t0 != 0 || matches!(s.trig, Trig::Low(_) | Trig::High(_)) => Some(0),
        _ => None,
    };
    cap.marks = marks(d)?.into_iter().map(|(tag, w, us)| Mark { tag, sample: w as u64 * spw, t_us: us }).collect();
    Ok(cap)
}

impl Capture {
    pub fn samples(&self) -> u64 {
        self.len
    }
    pub fn has(&self, pin: u8) -> bool {
        pin >= self.base && pin < self.base + self.count
    }
    pub fn pins(&self) -> Vec<u8> {
        (self.base..self.base + self.count).collect()
    }
    /// Pin `pin`'s level at sample k
    pub fn level(&self, k: u64, pin: u8) -> bool {
        let bit = k * self.count as u64 + (pin - self.base) as u64;
        self.words[(bit / 32) as usize] >> (bit % 32) & 1 == 1
    }
    /// The level at sample 0, and every sample where the pin changes (the first sample of its new level)
    pub fn edges(&self, pin: u8) -> (bool, Vec<u64>) {
        let n = self.samples();
        if n == 0 {
            return (false, vec![]);
        }
        let first = self.level(0, pin);
        let mut last = first;
        let mut e = vec![];
        for k in 1..n {
            let v = self.level(k, pin);
            if v != last {
                e.push(k);
                last = v;
            }
        }
        (first, e)
    }
    pub fn us(&self, samples: f64) -> f64 {
        samples * 1e6 / self.rate_hz
    }
    /// A ring trigger: the start of the trigger level's run at or before where the probe said
    fn refine_trigger(&self, approx: u64, trig: Trig) -> u64 {
        let Some((pin, lvl)) = trig.pin_level() else { return approx };
        let n = self.samples();
        if !self.has(pin) || n == 0 {
            return approx;
        }
        // the probe notes it a word, an interrupt's latency and the FIFO late: look back that far and a bit
        let spw = 32 / self.count as u64;
        let window = spw * 12 + (self.rate_hz * 5e-6) as u64 + 8;
        let hi = (approx + spw).min(n - 1);
        let lo = approx.saturating_sub(window);
        let mut k = hi;
        while k > lo {
            if self.level(k, pin) == lvl && self.level(k - 1, pin) != lvl {
                return k;
            }
            k -= 1;
        }
        approx
    }
}

// ------------------------------------------------------------------ the engine runner that starts a capture

/// [`crate::pins::TimedEngine`] that starts a capture armed with [`Trig::Start`] at the very start of the first
/// script it runs (an LASTART op before anything else), and puts an LAMARK at the start of every script (tag: its
/// number), so the capture's timeline lines up with the transaction's own
pub struct StartRunner<'a> {
    pub d: &'a mut dyn Link,
    pub probe_us: u64,
    pub started: bool,
    pub scripts: u8,
}

impl Runner for StartRunner<'_> {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        let mut res: Vec<Vec<u32>> = vec![];
        for (s, owners) in crate::pins::scripts(steps) {
            let mut b = vec![];
            if !self.started {
                b.push(OP_LASTART);
                self.started = true;
            }
            b.extend([OP_LAMARK, self.scripts]);
            self.scripts = self.scripts.wrapping_add(1);
            b.extend(s);
            let (recs, us) = crate::doctor::run_collect_timed(self.d, &b)?;
            self.probe_us += us as u64;
            if recs.len() != owners.len() {
                return Err(Error::Transport(format!("a pin script gave {} records, {} expected", recs.len(), owners.len())));
            }
            for (o, r) in owners.iter().zip(recs) {
                while res.len() <= *o {
                    res.push(vec![]);
                }
                res[*o].extend(crate::engine::transfer_words(&r)?);
            }
        }
        res.resize(steps.iter().filter(|s| matches!(s, Step::Sample(..))).count(), vec![]);
        Ok(res)
    }
}

// ------------------------------------------------------------------ decoders

#[derive(Debug, Clone, PartialEq)]
pub struct UartByte {
    /// the start bit's falling edge
    pub at: u64,
    pub value: u8,
    /// the stop bit read 1
    pub stop_ok: bool,
}

const BAUDS: [f64; 16] = [300.0, 600.0, 1200.0, 2400.0, 4800.0, 9600.0, 14400.0, 19200.0, 28800.0, 38400.0, 57600.0, 115200.0, 230400.0, 460800.0, 921600.0, 1e6];

/// The baud, from the low pulses (a high one can have idle in it): the lowest usual baud that nine in ten of them
/// are a whole number of bits of, within a quarter bit, none over a frame's 9 low bits. A pulse under 3 samples
/// is a glitch.
pub fn measure_baud(cap: &Capture, pin: u8) -> Option<f64> {
    let (first, e) = cap.edges(pin);
    // the level after edge i is !first when i is even
    let lows: Vec<f64> = e.windows(2).enumerate().filter(|(i, _)| (i % 2 == 0) == first).map(|(_, w)| (w[1] - w[0]) as f64).filter(|&l| l >= 3.0).collect();
    if lows.len() < 4 {
        return None;
    }
    BAUDS.iter().copied().filter(|b| cap.rate_hz / b >= 3.0).find(|&b| {
        let bit = cap.rate_hz / b;
        let off = lows.iter().map(|r| r / bit).filter(|&x| !(0.75..=9.25).contains(&x) || (x - x.round()).abs() > 0.25).count();
        off * 10 <= lows.len()
    })
}

/// 8N1, idle high: each falling edge after the last stop bit starts a byte, each bit read at its middle
pub fn uart(cap: &Capture, pin: u8, baud: f64) -> Vec<UartByte> {
    let bit = cap.rate_hz / baud;
    let n = cap.samples() as f64;
    let (first, e) = cap.edges(pin);
    let mut out = vec![];
    let mut after = 0f64;
    let mut level = first;
    // a capture that starts low (a trigger on the start bit's edge, say) starts in a start bit
    let starts: Vec<(u64, bool)> = (!first).then_some((0, false)).into_iter().chain(e.iter().map(|&k| {
        level = !level;
        (k, level)
    })).collect();
    for (k, high) in starts {
        if high || (k as f64) < after {
            continue;
        }
        let mid = k as f64 + bit / 2.0;
        if mid + 9.0 * bit >= n {
            break;
        }
        if cap.level(mid as u64, pin) {
            continue; // a glitch, not a start bit
        }
        let mut v = 0u8;
        for b in 0..8 {
            v |= (cap.level((mid + (b + 1) as f64 * bit) as u64, pin) as u8) << b;
        }
        let stop_ok = cap.level((mid + 9.0 * bit) as u64, pin);
        out.push(UartByte { at: k, value: v, stop_ok });
        after = mid + 9.0 * bit;
    }
    out
}

/// The worst edge in a UART's bytes against where the baud puts it, from each byte's own start edge: (byte,
/// bit name, error in us, + late)
pub fn uart_timing(cap: &Capture, pin: u8, baud: f64, bytes: &[UartByte]) -> Option<(usize, String, f64)> {
    let bit = cap.rate_hz / baud;
    let (_, e) = cap.edges(pin);
    let mut worst: Option<(usize, String, f64)> = None;
    for (i, b) in bytes.iter().enumerate() {
        let bits: Vec<bool> = std::iter::once(false).chain((0..8).map(|k| b.value >> k & 1 == 1)).chain(std::iter::once(true)).collect();
        for j in 1..bits.len() {
            if bits[j] == bits[j - 1] {
                continue;
            }
            let want = b.at as f64 + j as f64 * bit;
            let near = e.iter().filter(|&&x| (x as f64 - want).abs() < bit / 2.0).min_by(|a, c| (**a as f64 - want).abs().total_cmp(&(**c as f64 - want).abs()));
            let Some(&x) = near else { continue };
            let err = cap.us(x as f64 - want);
            let name = match j {
                9 => "the stop bit".to_string(),
                k => format!("bit {}", k - 1),
            };
            if worst.as_ref().is_none_or(|w| err.abs() > w.2.abs()) {
                worst = Some((i, name, err));
            }
        }
    }
    worst
}

#[derive(Debug, Clone, PartialEq)]
pub enum I2c {
    Start { at: u64, repeated: bool },
    Stop { at: u64 },
    /// `addr`: the first byte after a start (address and R/W)
    Byte { at: u64, value: u8, ack: bool, addr: bool },
}

/// Change points of several pins, in order, with every pin's level just after
fn changes(cap: &Capture, pins: &[u8]) -> Vec<(u64, Vec<bool>)> {
    let mut at: Vec<u64> = pins.iter().flat_map(|&p| cap.edges(p).1).collect();
    at.sort_unstable();
    at.dedup();
    at.into_iter().map(|k| (k, pins.iter().map(|&p| cap.level(k, p)).collect())).collect()
}

pub fn i2c(cap: &Capture, scl: u8, sda: u8) -> Vec<I2c> {
    let mut out = vec![];
    if cap.samples() == 0 {
        return out;
    }
    let (mut c, mut d) = (cap.level(0, scl), cap.level(0, sda));
    let mut busy = false;
    let (mut bits, mut nbits, mut first, mut at) = (0u16, 0u8, false, 0u64);
    for (k, l) in changes(cap, &[scl, sda]) {
        let (c2, d2) = (l[0], l[1]);
        if c && c2 && d && !d2 {
            out.push(I2c::Start { at: k, repeated: busy });
            busy = true;
            nbits = 0;
            first = true;
        } else if c && c2 && !d && d2 {
            out.push(I2c::Stop { at: k });
            busy = false;
            nbits = 0;
        } else if !c && c2 && busy {
            if nbits == 0 {
                at = k;
            }
            bits = bits << 1 | d2 as u16;
            nbits += 1;
            if nbits == 9 {
                out.push(I2c::Byte { at, value: (bits >> 1) as u8, ack: bits & 1 == 0, addr: first });
                first = false;
                nbits = 0;
                bits = 0;
            }
        }
        c = c2;
        d = d2;
    }
    out
}

pub fn i2c_words(ev: &[I2c]) -> String {
    ev.iter()
        .map(|e| match e {
            I2c::Start { repeated: false, .. } => "start".to_string(),
            I2c::Start { repeated: true, .. } => "repeated start".to_string(),
            I2c::Stop { .. } => "stop".to_string(),
            I2c::Byte { value, ack, addr: true, .. } => format!("{:#04x} {} {}", value >> 1, if value & 1 == 1 { "read" } else { "write" }, if *ack { "ACK" } else { "NACK" }),
            I2c::Byte { value, ack, .. } => format!("{value:02x} {}", if *ack { "ACK" } else { "NACK" }),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpiFrame {
    /// CS fell
    pub at: u64,
    pub mosi: Vec<u8>,
    pub miso: Vec<u8>,
}

/// SPI, MSB first, framed by CS low; `mode` 0-3 (CPOL, CPHA). A frame without a whole last byte keeps the whole
/// bytes only.
pub fn spi(cap: &Capture, cs: u8, sck: u8, mosi: u8, miso: Option<u8>, mode: u8) -> Vec<SpiFrame> {
    let (cpol, cpha) = (mode >> 1 & 1 == 1, mode & 1 == 1);
    let on_rise = cpol == cpha;
    let mut pins = vec![cs, sck, mosi];
    pins.extend(miso);
    let mut out = vec![];
    if cap.samples() == 0 {
        return out;
    }
    let (mut s_cs, mut s_ck) = (cap.level(0, cs), cap.level(0, sck));
    let mut cur: Option<SpiFrame> = None;
    let (mut bo, mut bi, mut nb) = (0u8, 0u8, 0u8);
    for (k, l) in changes(cap, &pins) {
        let (c, ck) = (l[0], l[1]);
        if s_cs && !c {
            cur = Some(SpiFrame { at: k, mosi: vec![], miso: vec![] });
            nb = 0;
        } else if !s_cs && c {
            out.extend(cur.take());
        } else if !c && ck != s_ck && ck == on_rise {
            bo = bo << 1 | l[2] as u8;
            bi = bi << 1 | l.get(3).copied().unwrap_or(false) as u8;
            nb += 1;
            if nb == 8 {
                if let Some(f) = cur.as_mut() {
                    f.mosi.push(bo);
                    if miso.is_some() {
                        f.miso.push(bi);
                    }
                }
                nb = 0;
            }
        }
        s_cs = c;
        s_ck = ck;
    }
    out.extend(cur.take());
    out
}

// ------------------------------------------------------------------ files

fn rate_words(hz: f64) -> String {
    let h = hz.round() as u64;
    if h.is_multiple_of(1_000_000) {
        format!("{} MHz", h / 1_000_000)
    } else if h.is_multiple_of(1000) {
        format!("{} kHz", h / 1000)
    } else {
        format!("{h} Hz")
    }
}

fn vcd_id(i: usize) -> String {
    let mut s = String::new();
    let mut n = i;
    loop {
        s.push((b'!' + (n % 94) as u8) as char);
        n /= 94;
        if n == 0 {
            return s;
        }
    }
}

/// VCD: the pins as 1-bit wires named GPn, only their changes, one time unit a sample's time in ns (ps when a
/// sample isn't a whole number of ns). A comment says what `from_vcd` needs to rebuild the capture exactly.
pub fn to_vcd(cap: &Capture, pins: &[u8]) -> String {
    let ns = 1e9 / cap.rate_hz;
    let (unit, per) = if (ns - ns.round()).abs() < 1e-9 { ("1 ns", ns.round()) } else { ("1 ps", 1e12 / cap.rate_hz) };
    let t = |k: u64| (k as f64 * per).round() as u64;
    let mut s = String::new();
    s.push_str("$version dory la (dory-probe, docs/153) $end\n");
    let marks: Vec<String> = cap.marks.iter().map(|m| format!("{}@{}", m.tag, m.sample)).collect();
    s.push_str(&format!(
        "$comment dory base={} count={} rate_hz={} samples={} trigger={} marks={} stalled={} $end\n",
        cap.base,
        cap.count,
        cap.rate_hz,
        cap.samples(),
        cap.trigger.map(|t| t.to_string()).unwrap_or("-".into()),
        if marks.is_empty() { "-".into() } else { marks.join(",") },
        cap.stalled
    ));
    s.push_str(&format!("$timescale {unit} $end\n$scope module dory $end\n"));
    for (i, p) in pins.iter().enumerate() {
        s.push_str(&format!("$var wire 1 {} GP{p} $end\n", vcd_id(i)));
    }
    s.push_str("$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\n");
    let mut ev: Vec<(u64, usize, bool)> = vec![];
    for (i, &p) in pins.iter().enumerate() {
        let (l0, e) = cap.edges(p);
        s.push_str(&format!("{}{}\n", l0 as u8, vcd_id(i)));
        let mut l = l0;
        for k in e {
            l = !l;
            ev.push((k, i, l));
        }
    }
    s.push_str("$end\n");
    ev.sort_unstable();
    let mut last = u64::MAX;
    for (k, i, l) in ev {
        if k != last {
            s.push_str(&format!("#{}\n", t(k)));
            last = k;
        }
        s.push_str(&format!("{}{}\n", l as u8, vcd_id(i)));
    }
    s.push_str(&format!("#{}\n", t(cap.samples())));
    s
}

/// Words from per-sample pin values: (pin, value) changes at samples, rebuilt into a block
fn build(base: u8, count: u8, samples: u64, init: &[(u8, bool)], ev: &mut [(u64, u8, bool)]) -> Vec<u32> {
    let mut words = vec![0u32; (samples * count as u64).div_ceil(32) as usize];
    let mut cur: Vec<bool> = vec![false; count as usize];
    for &(p, v) in init {
        if p >= base && p < base + count {
            cur[(p - base) as usize] = v;
        }
    }
    ev.sort_unstable();
    let mut j = 0;
    for k in 0..samples {
        while j < ev.len() && ev[j].0 <= k {
            let (_, p, v) = ev[j];
            if p >= base && p < base + count {
                cur[(p - base) as usize] = v;
            }
            j += 1;
        }
        for (i, &v) in cur.iter().enumerate() {
            if v {
                let bit = k * count as u64 + i as u64;
                words[(bit / 32) as usize] |= 1 << (bit % 32);
            }
        }
    }
    words
}

fn block_of(pins: &[u8]) -> Result<(u8, u8), String> {
    let (lo, hi) = (*pins.iter().min().ok_or("no GPn wires")?, *pins.iter().max().ok_or("no GPn wires")?);
    let c = [1u8, 2, 4, 8, 16, 32].into_iter().find(|&c| c as u32 > (hi - lo) as u32).ok_or("pins span more than 32")?;
    Ok((lo, c))
}

/// A VCD back into a capture: its wires named GPn (others are left out), sampled at the rate dory's comment
/// gives, or at the shortest time between two changes when there's no comment (another tool's file)
pub fn from_vcd(text: &str) -> Result<Capture, String> {
    let mut ids: Vec<(String, u8)> = vec![];
    let mut scale_ps = 1000.0;
    let (mut rate, mut samples, mut trigger, mut marks) = (None::<f64>, None::<u64>, None, vec![]);
    let mut toks = text.split_whitespace().peekable();
    let mut changes: Vec<(u64, String, bool)> = vec![];
    let mut now = 0u64;
    let mut defs = true;
    while let Some(t) = toks.next() {
        if defs {
            match t {
                "$comment" => {
                    for w in toks.by_ref() {
                        if w == "$end" {
                            break;
                        }
                        if let Some((k, v)) = w.split_once('=') {
                            match k {
                                "rate_hz" => rate = v.parse().ok(),
                                "samples" => samples = v.parse().ok(),
                                "trigger" => trigger = v.parse().ok(),
                                "marks" if v != "-" => {
                                    marks = v.split(',').filter_map(|m| m.split_once('@')).filter_map(|(a, b)| Some(Mark { tag: a.parse().ok()?, sample: b.parse().ok()?, t_us: 0 })).collect()
                                }
                                _ => {}
                            }
                        }
                    }
                }
                "$timescale" => {
                    let mut v = String::new();
                    for w in toks.by_ref() {
                        if w == "$end" {
                            break;
                        }
                        v.push_str(w);
                    }
                    let (n, u) = v.split_at(v.find(|c: char| c.is_alphabetic()).unwrap_or(v.len()));
                    let n: f64 = n.parse().unwrap_or(1.0);
                    let mul = match u {
                        "s" => 1e12,
                        "ms" => 1e9,
                        "us" => 1e6,
                        "ns" => 1e3,
                        "ps" => 1.0,
                        "fs" => 1e-3,
                        _ => return Err(format!("$timescale {v}: not a unit I know")),
                    };
                    scale_ps = n * mul;
                }
                "$var" => {
                    let w: Vec<&str> = toks.by_ref().take_while(|w| *w != "$end").collect();
                    if w.len() >= 4 && w[1] == "1" {
                        if let Ok(p) = gpio(w[3]) {
                            ids.push((w[2].to_string(), p));
                        }
                    }
                }
                "$enddefinitions" => {
                    toks.next();
                    defs = false;
                }
                _ => {}
            }
            continue;
        }
        if let Some(n) = t.strip_prefix('#') {
            now = n.parse().map_err(|_| format!("{t}: not a time"))?;
        } else if t == "$dumpvars" || t == "$end" || t == "$dumpall" {
        } else if let Some(c) = t.chars().next() {
            if (c == '0' || c == '1' || c == 'x' || c == 'z') && t.len() > 1 {
                changes.push((now, t[1..].to_string(), c == '1'));
            }
        }
    }
    if ids.is_empty() {
        return Err("no 1-bit wires named GPn in the VCD".into());
    }
    let pins: Vec<u8> = ids.iter().map(|(_, p)| *p).collect();
    let (base, count) = block_of(&pins)?;
    let end_ps = now as f64 * scale_ps;
    let rate = match rate {
        Some(r) => r,
        None => {
            let mut ts: Vec<u64> = changes.iter().map(|c| c.0).collect();
            ts.sort_unstable();
            ts.dedup();
            let d = ts.windows(2).map(|w| w[1] - w[0]).min().ok_or("too few changes to tell the sample rate (and no dory comment)")?;
            1e12 / (d as f64 * scale_ps)
        }
    };
    let samples = samples.unwrap_or((end_ps * rate / 1e12).round() as u64);
    let pin_of = |id: &str| ids.iter().find(|(i, _)| i == id).map(|(_, p)| *p);
    let mut init = vec![];
    let mut ev = vec![];
    for (t, id, v) in &changes {
        let Some(p) = pin_of(id) else { continue };
        let k = (*t as f64 * scale_ps * rate / 1e12).round() as u64;
        if k == 0 {
            init.push((p, *v));
        } else {
            ev.push((k, p, *v));
        }
    }
    let words = build(base, count, samples, &init, &mut ev);
    Ok(Capture { base, count, rate_hz: rate, words, len: samples, trigger, marks, stalled: false, complete: true, t_start_us: 0 })
}

fn zip_stored(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![];
    let mut central = vec![];
    for (name, data) in files {
        let crc = crate::flashplan::crc32(data);
        let off = out.len() as u32;
        let head = |sig: u32, central: bool| {
            let mut h = sig.to_le_bytes().to_vec();
            if central {
                h.extend(20u16.to_le_bytes());
            }
            h.extend(20u16.to_le_bytes()); // version needed
            h.extend(0u16.to_le_bytes()); // flags
            h.extend(0u16.to_le_bytes()); // stored
            h.extend(0u32.to_le_bytes()); // time, date
            h.extend(crc.to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend(0u16.to_le_bytes());
            h
        };
        out.extend(head(0x04034b50, false));
        out.extend(name.as_bytes());
        out.extend(data);
        let mut c = head(0x02014b50, true);
        c.extend([0u8; 6]); // comment length, disk, internal attributes
        c.extend(0u32.to_le_bytes()); // external attributes
        c.extend(off.to_le_bytes());
        c.extend(name.as_bytes());
        central.push(c);
    }
    let cd_off = out.len() as u32;
    let cd: Vec<u8> = central.concat();
    out.extend(&cd);
    out.extend(0x06054b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((cd.len() as u32).to_le_bytes());
    out.extend(cd_off.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// The stored (not deflated) files of a zip, by name
fn unzip_stored(z: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = vec![];
    let mut i = 0;
    while i + 30 <= z.len() && le32(&z[i..]) == 0x04034b50 {
        let u16_at = |o: usize| u16::from_le_bytes([z[i + o], z[i + o + 1]]) as usize;
        let (method, size, nlen, xlen) = (u16_at(8), le32(&z[i + 18..]) as usize, u16_at(26), u16_at(28));
        if u16_at(6) & 8 != 0 {
            return Err("a zip entry with a data descriptor (sizes after the data): not read".into());
        }
        let name = String::from_utf8_lossy(&z[i + 30..i + 30 + nlen]).to_string();
        let start = i + 30 + nlen + xlen;
        if start + size > z.len() {
            return Err(format!("{name}: past the end of the zip"));
        }
        if method != 0 {
            return Err(format!("{name} is deflated (PulseView's own save): dory reads its own .sr (stored) and VCD; export VCD from PulseView"));
        }
        out.push((name, z[start..start + size].to_vec()));
        i = start + size;
    }
    Ok(out)
}

/// sigrok's session file (version 2): a zip of `version`, `metadata` and the raw samples, one to four bytes a
/// sample with probe n in bit n-1. Every pin in the block goes in, named GPn.
pub fn to_sr(cap: &Capture) -> Vec<u8> {
    let unit = (cap.count as usize).div_ceil(8);
    let mut raw = Vec::with_capacity(cap.samples() as usize * unit);
    let mask = if cap.count >= 32 { u32::MAX } else { (1u32 << cap.count) - 1 };
    for k in 0..cap.samples() {
        let bit = k * cap.count as u64;
        let (w, b) = ((bit / 32) as usize, bit % 32);
        let v = cap.words[w] >> b & mask;
        raw.extend(&v.to_le_bytes()[..unit]);
    }
    let mut meta = format!("[global]\nsigrok version=0.5.2\n\n[device 1]\ncapturefile=logic-1\ntotal probes={}\nsamplerate={}\ntotal analog=0\n", cap.count, rate_words(cap.rate_hz));
    for i in 0..cap.count {
        meta.push_str(&format!("probe{}=GP{}\n", i + 1, cap.base + i));
    }
    meta.push_str(&format!("unitsize={unit}\n"));
    zip_stored(&[("version", b"2".to_vec()), ("metadata", meta.into_bytes()), ("logic-1-1", raw)])
}

fn parse_rate_words(s: &str) -> Option<f64> {
    let t = s.trim();
    let (n, m) = if let Some(n) = t.strip_suffix("GHz") {
        (n, 1e9)
    } else if let Some(n) = t.strip_suffix("MHz") {
        (n, 1e6)
    } else if let Some(n) = t.strip_suffix("kHz") {
        (n, 1e3)
    } else if let Some(n) = t.strip_suffix("Hz") {
        (n, 1.0)
    } else {
        (t, 1.0)
    };
    n.trim().parse::<f64>().ok().map(|v| v * m)
}

/// A `.sr` back into a capture: its probes named GPn (or numbered from GP0 if they aren't)
pub fn from_sr(z: &[u8]) -> Result<Capture, String> {
    let files = unzip_stored(z)?;
    let get = |n: &str| files.iter().find(|(f, _)| f == n).map(|(_, d)| d.clone());
    let meta = String::from_utf8_lossy(&get("metadata").ok_or("no metadata in the .sr")?).to_string();
    let mut rate = None;
    let mut unit = 1usize;
    let mut probes: Vec<(usize, String)> = vec![];
    let mut file = "logic-1".to_string();
    for l in meta.lines() {
        if let Some((k, v)) = l.split_once('=') {
            match k.trim() {
                "samplerate" => rate = parse_rate_words(v),
                "unitsize" => unit = v.trim().parse().unwrap_or(1),
                "capturefile" => file = v.trim().to_string(),
                k if k.starts_with("probe") => {
                    if let Ok(n) = k[5..].parse::<usize>() {
                        probes.push((n, v.trim().to_string()));
                    }
                }
                _ => {}
            }
        }
    }
    let rate = rate.ok_or("no samplerate in the .sr's metadata")?;
    let mut raw = vec![];
    for (name, d) in &files {
        if name == &file || name.starts_with(&format!("{file}-")) {
            raw.push((name.clone(), d.clone()));
        }
    }
    raw.sort_by_key(|(n, _)| n.rsplit('-').next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0));
    let raw: Vec<u8> = raw.into_iter().flat_map(|(_, d)| d).collect();
    let pins: Vec<(usize, u8)> = probes.iter().map(|(n, name)| (*n - 1, gpio(name).unwrap_or((*n - 1) as u8))).collect();
    let gp: Vec<u8> = pins.iter().map(|p| p.1).collect();
    let (base, count) = block_of(&gp)?;
    let samples = (raw.len() / unit.max(1)) as u64;
    let mut words = vec![0u32; (samples * count as u64).div_ceil(32) as usize];
    for k in 0..samples as usize {
        let mut v = 0u32;
        for (i, b) in raw[k * unit..(k + 1) * unit].iter().enumerate() {
            v |= (*b as u32) << (8 * i);
        }
        for &(bitno, p) in &pins {
            if v >> bitno & 1 == 1 {
                let bit = k as u64 * count as u64 + (p - base) as u64;
                words[(bit / 32) as usize] |= 1 << (bit % 32);
            }
        }
    }
    Ok(Capture { base, count, rate_hz: rate, words, len: samples, trigger: None, marks: vec![], stalled: false, complete: true, t_start_us: 0 })
}

/// Raw words (`.bin`) as the probe holds them: no rate or pins in the file
pub fn to_bin(cap: &Capture) -> Vec<u8> {
    cap.words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A capture of these pins from per-sample levels
    fn cap(base: u8, count: u8, rate: f64, rows: &[(u8, Vec<bool>)]) -> Capture {
        // whole words, each row held at its last level to the end, as a capture always is
        let spw = 32 / count as usize;
        let n = rows[0].1.len().div_ceil(spw) * spw;
        let rows: Vec<(u8, Vec<bool>)> = rows.iter().map(|(p, v)| (*p, v.iter().copied().chain(std::iter::repeat(*v.last().unwrap())).take(n).collect())).collect();
        let n = n as u64;
        let mut ev = vec![];
        let mut init = vec![];
        for (p, v) in &rows {
            init.push((*p, v[0]));
            for k in 1..v.len() {
                if v[k] != v[k - 1] {
                    ev.push((k as u64, *p, v[k]));
                }
            }
        }
        Capture { base, count, rate_hz: rate, words: build(base, count, n, &init, &mut ev), len: n, trigger: Some(0), marks: vec![], stalled: false, complete: true, t_start_us: 0 }
    }

    fn uart_wave(bytes: &[u8], spb: usize, idle: usize) -> Vec<bool> {
        let mut v = vec![true; idle];
        for b in bytes {
            v.extend(std::iter::repeat_n(false, spb));
            for k in 0..8 {
                v.extend(std::iter::repeat_n(b >> k & 1 == 1, spb));
            }
            v.extend(std::iter::repeat_n(true, spb * 2));
        }
        v.extend(std::iter::repeat_n(true, idle));
        v
    }

    #[test]
    fn a_block_from_gp0_when_its_as_small() {
        assert_eq!(block(&[5]), Ok((5, 1)));
        assert_eq!(block(&[5, 7]), Ok((5, 4)));
        assert_eq!(block(&[1, 7]), Ok((0, 8)));
        assert_eq!(block(&[5, 13]), Ok((0, 16)));
        assert_eq!(block(&[20, 21]), Ok((20, 2)));
        assert!(block(&[0, 20]).is_err());
    }

    #[test]
    fn uart_bytes_and_the_baud_from_the_shortest_pulse() {
        // 9600 baud at 1 MHz: 104.17 samples a bit, rounded to 104 here
        let w = uart_wave(b"hello\r\n", 104, 300);
        let c = cap(5, 1, 1e6, &[(5, w)]);
        let b = measure_baud(&c, 5).unwrap();
        assert_eq!(b, 9600.0);
        let got: Vec<u8> = uart(&c, 5, b).iter().map(|x| x.value).collect();
        assert_eq!(got, b"hello\r\n");
        let (_, _, err) = uart_timing(&c, 5, 9600.0, &uart(&c, 5, 9600.0)).unwrap();
        assert!(err.abs() < 3.0, "{err}");
    }

    #[test]
    fn i2c_write_then_read_with_a_repeated_start() {
        // SCL, SDA as (scl, sda) per half-bit
        let mut s: Vec<(bool, bool)> = vec![(true, true); 4];
        let start = |s: &mut Vec<(bool, bool)>| s.extend([(true, true), (true, false), (false, false)]);
        let byte = |s: &mut Vec<(bool, bool)>, b: u8, ack: bool| {
            for k in (0..8).rev() {
                let d = b >> k & 1 == 1;
                s.extend([(false, d), (true, d), (true, d), (false, d)]);
            }
            s.extend([(false, !ack), (true, !ack), (true, !ack), (false, !ack)]);
        };
        start(&mut s);
        byte(&mut s, 0x76 << 1, true);
        byte(&mut s, 0xd0, true);
        s.push((false, true));
        start(&mut s);
        byte(&mut s, 0x76 << 1 | 1, true);
        byte(&mut s, 0x60, false);
        s.extend([(false, false), (true, false), (true, true), (true, true)]);
        let c = cap(8, 2, 1e6, &[(8, s.iter().map(|x| x.0).collect()), (9, s.iter().map(|x| x.1).collect())]);
        let ev = i2c(&c, 8, 9);
        assert_eq!(i2c_words(&ev), "start, 0x76 write ACK, d0 ACK, repeated start, 0x76 read ACK, 60 NACK, stop");
    }

    #[test]
    fn spi_mode0_frames() {
        let mut cs = vec![true; 4];
        let mut sck = vec![false; 4];
        let mut mo = vec![false; 4];
        let mut mi = vec![false; 4];
        let mut push = |c: bool, k: bool, o: bool, i: bool| {
            cs.push(c);
            sck.push(k);
            mo.push(o);
            mi.push(i);
        };
        push(false, false, false, false);
        for (o, i) in [(0x9fu8, 0x00u8), (0x00, 0xef)] {
            for k in (0..8).rev() {
                push(false, false, o >> k & 1 == 1, i >> k & 1 == 1);
                push(false, true, o >> k & 1 == 1, i >> k & 1 == 1);
            }
        }
        push(false, false, false, false);
        push(true, false, false, false);
        let c = cap(0, 4, 1e6, &[(0, cs), (1, sck), (2, mo), (3, mi)]);
        let f = spi(&c, 0, 1, 2, Some(3), 0);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].mosi, vec![0x9f, 0x00]);
        assert_eq!(f[0].miso, vec![0x00, 0xef]);
    }

    #[test]
    fn vcd_and_sr_give_the_same_capture_back() {
        let w = uart_wave(b"hi", 10, 30);
        let n = w.len();
        let other: Vec<bool> = (0..n).map(|k| k % 7 < 3).collect();
        let mut c = cap(0, 8, 2.5e6, &[(5, w), (2, other)]);
        c.trigger = Some(17);
        c.marks = vec![Mark { tag: 0, sample: 3, t_us: 0 }];
        let v = to_vcd(&c, &c.pins());
        let back = from_vcd(&v).unwrap();
        assert_eq!((back.base, back.count, back.rate_hz, back.trigger), (0, 8, 2.5e6, Some(17)));
        assert_eq!(back.words, c.words);
        assert_eq!(back.marks, c.marks);
        let s = to_sr(&c);
        let back = from_sr(&s).unwrap();
        assert_eq!((back.base, back.count, back.rate_hz), (0, 8, 2.5e6));
        assert_eq!(back.words, c.words);
        // a sample that isn't a whole ns: ps
        let c3 = cap(5, 1, 3e6, &[(5, uart_wave(b"a", 10, 10))]);
        assert!(to_vcd(&c3, &[5]).contains("$timescale 1 ps $end"));
        assert_eq!(from_vcd(&to_vcd(&c3, &[5])).unwrap().words, c3.words);
    }

    #[test]
    fn a_vcd_without_dorys_comment_samples_at_its_shortest_step() {
        let v = "$timescale 1us $end\n$var wire 1 ! GP3 $end\n$enddefinitions $end\n#0\n1!\n#2\n0!\n#5\n1!\n#9\n";
        let c = from_vcd(v).unwrap();
        assert_eq!((c.base, c.count, c.rate_hz, c.samples()), (3, 1, 1e6 / 2.0, 5));
        assert!(c.level(0, 3) && !c.level(1, 3) && c.level(3, 3));
    }

    #[test]
    fn a_ring_trigger_moves_back_to_its_edge() {
        let mut v = vec![true; 200];
        v.extend(vec![false; 100]);
        let c = cap(5, 1, 1e6, &[(5, v)]);
        assert_eq!(c.refine_trigger(230, Trig::Low(5)), 200);
        assert_eq!(c.refine_trigger(230, Trig::Low(6)), 230);
    }
}
