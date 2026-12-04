//! Buses on pins (dulse-design docs/152 W9): I2C, SPI and a UART transmitter, bit-banged on any pins through either
//! of [`crate::pinstate`]'s back ends. A bus transaction is a list of [`Op`]s (a pin low, high or let go, a sample,
//! a wait), and a [`PinBus`] runs the whole list in one go:
//!
//! - [`CoreBus`]: each op is the part file's field writes and an input register read, so a transaction is one engine
//!   script on the probe (src/pins.rs `scripts`), a few microseconds an edge on SWD. Waits are the engine's.
//! - [`BsBus`]: each edge is one EXTEST scan of the boundary register, and a sample is the next scan's capture (a
//!   scan sees the pins as the one before left them). Run on the probe as a scan program (src/bscan/spi.rs), or one
//!   scan at a time from the host where the probe has none. A scan of a few hundred cells is the bus's clock, so waits
//!   are left out: a bus run by boundary scan is as slow as the chain.
//!
//! Open drain (I2C) is "low" or "let go": let go is the pull-up on the core (the part's own weak pull-up, so a bus with
//! no board pull-ups still works, slowly) and the output turned off on boundary scan (which needs the board's
//! pull-ups). No clock stretching: a device that holds SCL low is read wrong, and the result says the bus is
//! bit-banged with no stretch.

use crate::bscan::bsdl::Bsdl;
use crate::bscan::target::J;
use crate::bscan::{safe_image, set_pin, Drive};
use crate::dap::Error;
use crate::pins::{FieldOp, PinList, Runner, Saved, Step};
use crate::pinstate::Via;
use std::collections::BTreeMap;

/// A line's level, as the master sets it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Low,
    High,
    /// an input: open drain's 'high', and the pin the master reads
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// pin (an index into the bus's pins), level
    Set(usize, Line),
    Sample(usize),
    WaitUs(u32),
    /// a 3 ms wait that lets the probe do its other work (the core only): the engine busy-waits a wait under 2 ms and
    /// sleeps a longer one, and Dory's own UART receiver isn't read while it busy-waits (G-note in the W9 outbox)
    Gap,
}

pub trait PinBus {
    fn name(&self) -> &'static str;
    /// The ops run in order, in one go; the samples' levels, in order
    fn run(&mut self, via: &mut Via, ops: &[Op]) -> Result<Vec<bool>, Error>;
    /// The pins as they were before the first run
    fn restore(&mut self, via: &mut Via) -> Result<(), Error>;
}

// ------------------------------------------------------------------ the core

pub struct CoreBus {
    list: PinList,
    /// the bus's pins as indexes into the list
    pins: Vec<usize>,
    saved: Option<Saved>,
    cur: BTreeMap<u32, u32>,
    /// a released line: the GPIO's weak pull-up (true, the default) or an input with no pull (the board's pull-ups
    /// only)
    pub pull_up: bool,
}

impl CoreBus {
    /// The bus's pins, by name, from the part's pin list; Err names one that isn't in it, or has no writes for a level
    pub fn new(list: PinList, names: &[&str]) -> Result<CoreBus, String> {
        let mut pins = vec![];
        for n in names {
            let k = list.pins.iter().position(|p| p.name.eq_ignore_ascii_case(n)).ok_or_else(|| format!("{n} is not a pin of {}'s part file", list.part))?;
            if let Some(s) = &list.pins[k].skip {
                return Err(format!("{n}: {s}"));
            }
            pins.push(k);
        }
        Ok(CoreBus { list, pins, saved: None, cur: BTreeMap::new(), pull_up: true })
    }

    fn ops(&self, pin: usize, l: Line) -> &[FieldOp] {
        let p = &self.list.pins[self.pins[pin]];
        match l {
            Line::Low => &p.ops.drive_low,
            Line::High => &p.ops.drive_high,
            Line::Release if self.pull_up => &p.ops.pull_up,
            Line::Release => &p.ops.float,
        }
    }

    /// A line driven low, let go onto its pull, then its input read `n` times back to back in one engine transfer
    /// (the rise check): the steps, and the input's bit. The pins must be saved first ([`PinBus::run`] with no ops).
    pub fn rise_steps(&mut self, k: usize, n: u32) -> (Vec<Step>, u8) {
        let (mut steps, _) = self.steps(&[Op::Set(k, Line::Low), Op::Set(k, Line::Release)]);
        let p = &self.list.pins[self.pins[k]];
        steps.push(Step::Sample(vec![p.read], n));
        (steps, p.bit)
    }

    /// One pin's input register, `n` reads back to back
    pub fn sample_steps(&self, k: usize, n: u32) -> Vec<Step> {
        vec![Step::Sample(vec![self.list.pins[self.pins[k]].read], n)]
    }

    /// The ops as pin-check steps: a Set writes the registers its field writes change, in the part file's order
    pub fn steps(&mut self, ops: &[Op]) -> (Vec<Step>, Vec<(u32, u8)>) {
        let mut steps = vec![];
        let mut samples = vec![];
        for op in ops {
            match *op {
                Op::Set(k, l) => {
                    let before = self.cur.clone();
                    for o in self.ops(k, l).to_vec() {
                        let v = self.cur.entry(o.addr).or_default();
                        *v = (*v & !o.mask) | o.value;
                    }
                    for a in &self.list.registers {
                        if self.cur.get(a) != before.get(a) {
                            steps.push(Step::Write(*a, self.cur[a]));
                        }
                    }
                }
                Op::Sample(k) => {
                    let p = &self.list.pins[self.pins[k]];
                    steps.push(Step::Sample(vec![p.read], 1));
                    samples.push((p.read, p.bit));
                }
                // a zero wait would split the engine's batch of writes for nothing
                Op::WaitUs(0) => {}
                Op::Gap => steps.push(Step::Delay(3000)),
                Op::WaitUs(us) => steps.push(Step::Delay(us)),
            }
        }
        (steps, samples)
    }
}

impl PinBus for CoreBus {
    fn name(&self) -> &'static str {
        "core"
    }

    fn run(&mut self, via: &mut Via, ops: &[Op]) -> Result<Vec<bool>, Error> {
        if self.saved.is_none() {
            let s = crate::pins::save(&self.list, &mut crate::pinstate::ViaRunner(via))?;
            self.cur = self.list.registers.iter().filter_map(|&a| s.value(a).map(|v| (a, v))).collect();
            self.saved = Some(s);
        }
        let (steps, samples) = self.steps(ops);
        if steps.is_empty() {
            return Ok(vec![]);
        }
        let res = crate::pinstate::ViaRunner(via).run(&steps)?;
        Ok(res.iter().zip(&samples).map(|(w, &(_, bit))| w.first().is_some_and(|w| w >> bit & 1 == 1)).collect())
    }

    fn restore(&mut self, via: &mut Via) -> Result<(), Error> {
        if let Some(s) = self.saved.take() {
            crate::pins::restore(&self.list, &mut crate::pinstate::ViaRunner(via), &s, Some(&self.cur))?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ boundary scan

pub struct BsBus {
    bsdl: Bsdl,
    /// the bus's pins as the BSDL's ports
    ports: Vec<String>,
    safe: Vec<bool>,
    img: Vec<bool>,
    extest: bool,
    /// scans run, for the speed line
    pub scans: usize,
    /// ran on the probe (a scan program) or from the host, one scan at a time
    pub on_probe: Option<bool>,
}

impl BsBus {
    pub fn new(bsdl: Bsdl, ports: Vec<String>) -> Result<BsBus, String> {
        for p in &ports {
            let c = bsdl.pin(p);
            if c.input.is_none() || c.output.is_none() || c.control.is_none() {
                return Err(format!("{p}: a bus pin needs an input, an output and a control cell in {} (it has {:?})", bsdl.entity, c));
            }
        }
        let safe = safe_image(&bsdl);
        Ok(BsBus { img: safe.clone(), safe, bsdl, ports, extest: false, scans: 0, on_probe: None })
    }

    /// The scans for the ops: (image, the cell to keep), and for each sample which scan keeps it
    pub fn scans(&mut self, ops: &[Op]) -> Result<Vec<(Vec<bool>, Option<usize>)>, Error> {
        let mut out = vec![];
        for op in ops {
            match *op {
                Op::Set(k, l) => {
                    let d = match l {
                        Line::Low => Drive::Low,
                        Line::High => Drive::High,
                        Line::Release => Drive::Off,
                    };
                    set_pin(&self.bsdl, &mut self.img, &self.ports[k], d).map_err(|e| Error::Refused(e.to_string()))?;
                    out.push((self.img.clone(), None));
                }
                // this scan's capture is the pins as the last scan left them
                Op::Sample(k) => out.push((self.img.clone(), self.bsdl.pin(&self.ports[k]).input)),
                Op::WaitUs(_) | Op::Gap => {}
            }
        }
        Ok(out)
    }
}

impl PinBus for BsBus {
    fn name(&self) -> &'static str {
        "bs"
    }

    fn run(&mut self, via: &mut Via, ops: &[Op]) -> Result<Vec<bool>, Error> {
        let start = self.img.clone();
        let scans = self.scans(ops)?;
        let safe = self.safe.clone();
        let t = match via {
            Via::Chain(t) => &mut **t,
            Via::Core(_) => return Err(Error::Unsupported("a bus by boundary scan needs the JTAG chain".into())),
        };
        if !self.extest {
            let (pre, ext) = (t.ops().preload, t.ops().extest);
            t.extest_begin()?;
            if let Err(e) = t.tap(&[J::Ir(pre), J::Dr(safe.clone()), J::Ir(ext), J::Dr(start.clone())]) {
                let _ = t.extest_end();
                return Err(e);
            }
            self.extest = true;
        }
        self.scans += scans.len();
        if self.on_probe != Some(false) {
            match t.probe_program(&start, &scans) {
                Ok(bits) => {
                    self.on_probe = Some(true);
                    return Ok(bits);
                }
                Err(Error::Unsupported(_)) => self.on_probe = Some(false),
                Err(e) => return Err(e),
            }
        }
        let caps = t.tap(&scans.iter().map(|(i, _)| J::Dr(i.clone())).collect::<Vec<_>>())?;
        Ok(scans.iter().zip(caps).filter_map(|((_, k), c)| k.map(|k| c[k])).collect())
    }

    fn restore(&mut self, via: &mut Via) -> Result<(), Error> {
        if !self.extest {
            return Ok(());
        }
        let safe = self.safe.clone();
        let Via::Chain(t) = via else { return Ok(()) };
        let id = t.ops().idcode;
        let r = t.tap(&[J::Dr(safe.clone()), J::Ir(id)]);
        let e = t.extest_end();
        self.extest = false;
        self.img = safe;
        r?;
        e
    }
}

// ------------------------------------------------------------------ I2C

/// I2C master on two pins of a bus: SCL is pin 0, SDA pin 1. `half_us`: half a clock period (the core waits it; boundary
/// scan's scans are slower than any of these anyway)
pub struct I2c {
    pub half_us: u32,
}
// Note the waits are minimums: on the core each edge is an engine transfer of its own around a wait (about 100 us a
// transfer on a Dory over SWD, measured on the F429 2026-12-02), so the clock is far below any I2C limit anyway.

const SCL: usize = 0;
const SDA: usize = 1;

impl I2c {
    pub fn start(&self, o: &mut Vec<Op>) {
        o.extend([Op::Set(SDA, Line::Release), Op::Set(SCL, Line::Release), Op::WaitUs(self.half_us), Op::Set(SDA, Line::Low), Op::WaitUs(self.half_us), Op::Set(SCL, Line::Low)]);
    }

    pub fn stop(&self, o: &mut Vec<Op>) {
        o.extend([Op::Set(SDA, Line::Low), Op::WaitUs(self.half_us), Op::Set(SCL, Line::Release), Op::WaitUs(self.half_us), Op::Set(SDA, Line::Release), Op::WaitUs(self.half_us)]);
    }

    /// A byte out MSB first, then the ACK bit sampled (one sample: 0 is ACK)
    pub fn write(&self, o: &mut Vec<Op>, b: u8) {
        for k in (0..8).rev() {
            o.push(Op::Set(SDA, if b >> k & 1 == 1 { Line::Release } else { Line::Low }));
            o.extend([Op::WaitUs(self.half_us), Op::Set(SCL, Line::Release), Op::WaitUs(self.half_us), Op::Set(SCL, Line::Low)]);
        }
        o.extend([Op::Set(SDA, Line::Release), Op::WaitUs(self.half_us), Op::Set(SCL, Line::Release), Op::WaitUs(self.half_us), Op::Sample(SDA), Op::Set(SCL, Line::Low)]);
    }

    /// A byte in MSB first (eight samples), then ACK (more to come) or NACK (the last)
    pub fn read(&self, o: &mut Vec<Op>, ack: bool) {
        o.push(Op::Set(SDA, Line::Release));
        for _ in 0..8 {
            o.extend([Op::WaitUs(self.half_us), Op::Set(SCL, Line::Release), Op::WaitUs(self.half_us), Op::Sample(SDA), Op::Set(SCL, Line::Low)]);
        }
        o.extend([Op::Set(SDA, if ack { Line::Low } else { Line::Release }), Op::WaitUs(self.half_us), Op::Set(SCL, Line::Release), Op::WaitUs(self.half_us), Op::Set(SCL, Line::Low), Op::Set(SDA, Line::Release)]);
    }

    /// Write `reg` (if any) then read `n` bytes from 7-bit `addr`, with a repeated start between: (acks of the address
    /// and register writes, the bytes)
    pub fn transfer(&self, addr: u8, write: &[u8], n: usize) -> Vec<Op> {
        let mut o = vec![];
        if !write.is_empty() || n == 0 {
            self.start(&mut o);
            self.write(&mut o, addr << 1);
            for &b in write {
                self.write(&mut o, b);
            }
        }
        if n > 0 {
            self.start(&mut o);
            self.write(&mut o, addr << 1 | 1);
            for k in 0..n {
                self.read(&mut o, k + 1 < n);
            }
        }
        self.stop(&mut o);
        o
    }

    /// The samples of [`I2c::transfer`] as (acks, bytes)
    pub fn decode(write: usize, n: usize, s: &[bool]) -> (Vec<bool>, Vec<u8>) {
        let first = if write > 0 || n == 0 { 1 + write } else { 0 };
        let acks_n = first + usize::from(n > 0);
        let acks: Vec<bool> = s.iter().take(acks_n).map(|b| !b).collect();
        let bytes = s[acks_n.min(s.len())..].chunks(8).filter(|c| c.len() == 8).map(|c| c.iter().fold(0u8, |a, &b| a << 1 | b as u8)).collect();
        (acks, bytes)
    }
}

// ------------------------------------------------------------------ SPI

/// SPI master, mode 0, MSB first, on four pins of a bus: CS 0, SCK 1, MOSI 2, MISO 3
pub struct Spi {
    pub half_us: u32,
}

impl Spi {
    /// CS low, `tx` out then `n` bytes in (MOSI low while reading), CS high; `n * 8` samples
    pub fn transfer(&self, tx: &[u8], n: usize) -> Vec<Op> {
        let mut o = vec![Op::Set(1, Line::Low), Op::Set(3, Line::Release), Op::Set(0, Line::Low), Op::WaitUs(self.half_us)];
        let bits = tx.iter().flat_map(|b| (0..8).rev().map(move |k| Some(b >> k & 1 == 1))).chain((0..n * 8).map(|_| None));
        for b in bits {
            o.push(Op::Set(2, if b == Some(true) { Line::High } else { Line::Low }));
            o.extend([Op::WaitUs(self.half_us), Op::Set(1, Line::High)]);
            if b.is_none() {
                // MISO changes on the falling edge, so read it while SCK is high
                o.push(Op::Sample(3));
            }
            o.extend([Op::WaitUs(self.half_us), Op::Set(1, Line::Low)]);
        }
        o.extend([Op::WaitUs(self.half_us), Op::Set(0, Line::High), Op::Set(2, Line::Low)]);
        o
    }

    pub fn decode(s: &[bool]) -> Vec<u8> {
        s.chunks(8).filter(|c| c.len() == 8).map(|c| c.iter().fold(0u8, |a, &b| a << 1 | b as u8)).collect()
    }
}

// ------------------------------------------------------------------ UART transmit

/// 8N1 on one pin (pin 0), idle high. Only the core can time it (a wait per bit); boundary scan refuses. `cost_us`:
/// what one register write costs on this probe and wire ([`uart_calibration`]), taken off the wait after it.
///
/// A Set to the level the pin already has writes nothing ([`CoreBus::steps`] writes only the registers that change),
/// so it costs nothing either: the cost comes off once a run of equal bits, not once a bit. Taking it off every bit
/// made each run of k equal bits k-1 writes short, 55 us a bit on the F407 (docs/153's capture of PD5, 2026-12-03).
/// A run's wait comes from its edges in whole microseconds from the frame's start, so rounding doesn't add up.
pub fn uart_tx(bytes: &[u8], baud: u32, cost_us: u32) -> Vec<Op> {
    let baud = baud.max(1) as u64;
    let edge = |i: usize| ((i as u64 * 1_000_000 + baud / 2) / baud) as u32;
    let mut o = vec![Op::Set(0, Line::High), Op::WaitUs(edge(2).saturating_sub(cost_us).max(1))];
    for &b in bytes {
        let mut bits = vec![false];
        bits.extend((0..8).map(|k| b >> k & 1 == 1));
        bits.push(true);
        let mut i = 0;
        while i < bits.len() {
            let mut j = i + 1;
            while j < bits.len() && bits[j] == bits[i] {
                j += 1;
            }
            let us = edge(j) - edge(i);
            o.extend([Op::Set(0, if bits[i] { Line::High } else { Line::Low }), Op::WaitUs(us.saturating_sub(cost_us).max(1))]);
            i = j;
        }
        o.push(Op::Gap);
    }
    o
}

/// For the UART's bit time: `n` writes on the pin each followed by a 1 us wait (so each is its own engine transfer,
/// as a UART bit is), timed on the probe for two `n`; the difference over the difference in `n` is one write's cost.
/// The pin goes between driven high and its pull-up, so the line stays high throughout: a receiver that autobauds
/// (Dory's does) never sees an edge to lock onto.
pub fn uart_calibration(n: usize) -> Vec<Op> {
    let mut o = vec![Op::Set(0, Line::High)];
    for k in 0..n {
        o.extend([Op::Set(0, if k % 2 == 0 { Line::Release } else { Line::High }), Op::WaitUs(1)]);
    }
    o.push(Op::Set(0, Line::High));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_i2c_read_decodes_its_acks_and_bytes() {
        let i = I2c { half_us: 5 };
        let ops = i.transfer(0x76, &[0xD0], 1);
        let samples = ops.iter().filter(|o| matches!(o, Op::Sample(_))).count();
        // address+write ack, register ack, address+read ack, 8 data bits
        assert_eq!(samples, 3 + 8);
        let mut s = vec![false, false, false];
        s.extend([false, true, false, true, true, false, false, false]); // 0x58
        assert_eq!(I2c::decode(1, 1, &s), (vec![true, true, true], vec![0x58]));
        // a scan: the address alone, its ack only
        assert_eq!(I2c::transfer(&i, 0x50, &[], 0).iter().filter(|o| matches!(o, Op::Sample(_))).count(), 1);
    }

    #[test]
    fn spi_samples_only_the_read_bytes() {
        let ops = Spi { half_us: 1 }.transfer(&[0x9F], 3);
        assert_eq!(ops.iter().filter(|o| matches!(o, Op::Sample(_))).count(), 24);
        assert_eq!(Spi::decode(&[true; 8]), [0xFF]);
    }

    #[test]
    fn uart_frames_lsb_first_with_start_and_stop() {
        // one Set a run of equal bits, its wait the run's length less one write's cost
        let ops = uart_tx(&[0x41], 9600, 10);
        let runs: Vec<(Line, u32)> = ops.chunks(2).filter_map(|c| match c { [Op::Set(_, l), Op::WaitUs(us)] => Some((*l, *us)), _ => None }).collect();
        use Line::*;
        // idle, start, 1, 00000, 1, 0, stop (0x41 LSB first); 104.17 us a bit, edges rounded from the frame's start
        assert_eq!(runs, [(High, 198), (Low, 94), (High, 94), (Low, 511), (High, 94), (Low, 95), (High, 94)]);
        assert!(matches!(ops.last(), Some(Op::Gap)));
    }
}
