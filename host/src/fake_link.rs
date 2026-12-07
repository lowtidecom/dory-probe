//! A fake of Dory's own interface (firmware src/dory_engine.c), for `--fake` and the command tests: INFO, scripts
//! run by the engine model (engine_model.rs) over the same fake target the CMSIS-DAP side drives, STOP, the pad
//! reads, PADCFG, PINMAP, INSYNC, SWO, the TCK record, the LOCK op (status, show, set and a raise nobody presses)
//! and the UART tap (records from a UART's loopback, and a boot banner after RSTCAP). The target is shared ([`Shared`]) so a halt made through
//! CMSIS-DAP is seen by a script and the other way round, as on a real probe.

use crate::dap::{Error, Transport};
use crate::engine::Event;
use crate::link::Link;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// One fake target behind two handles
pub struct Shared<T: ?Sized>(pub Rc<RefCell<T>>);

impl<T: ?Sized> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared(self.0.clone())
    }
}

impl<T: Transport + ?Sized> Transport for Shared<T> {
    fn command(&mut self, request: &[u8]) -> Result<Vec<u8>, Error> {
        self.0.borrow_mut().command(request)
    }
}

pub struct FakeDory<T: Transport + ?Sized> {
    pub t: Shared<T>,
    pub serial: String,
    pub engine_version: u8,
    /// INFO's ops byte (link.rs OPS unless a test wants a stale Dory) and the build it names
    pub ops: u8,
    pub build: String,
    pub clk_sys: u32,
    pub chip_id: u32,
    /// The pins the target holds high and low (bit n is GPn); the others keep what Dory's pull left
    pub held_high: u32,
    pub held_low: u32,
    last_pull: u32,
    cache: Option<Vec<u8>>,
    out: VecDeque<Vec<u8>>,
    /// The lock's level (lock::Level as u8; 3 full, a fresh probe's)
    pub level: u8,
    raise_state: u8,
    raise_level: u8,
    /// Ports the tap is on for (bit n port n), and each UART's own loopback
    tap_mask: u8,
    loopback: [bool; 2],
    /// the logic-analyser spike (docs/153): words armed, 0 for none; the fake's pins sit idle high
    /// the last LAARM: base, count, words, trig, trig pin
    la: Option<(u8, u8, u32, u8, u8)>,
    la_div: u32,
    /// What the target prints on port 0 after RSTCAP releases its reset
    pub banner: Vec<u8>,
    /// The probe's microsecond clock: moves 100 us a request
    us: u32,
    /// Every request seen, for tests
    pub log: Vec<Vec<u8>>,
    /// A script's records go out at their own times (the model's microseconds from the script's start, against the
    /// host's clock), not all at once: a GUI sees a watch as it runs, and a STOP cuts it short (`--fake f4-live`)
    pub paced: bool,
    /// When the running script started, by the host's clock (paced only)
    script_t0: Option<crate::clock::Instant>,
}

impl<T: Transport + ?Sized> FakeDory<T> {
    pub fn new(t: Shared<T>, serial: &str) -> Self {
        // an STM32 in its reset state: SWDIO/TMS (GP3) and TDI (GP6) high, SWCLK/TCK (GP2) low, NRST (GP1) high
        FakeDory {
            t,
            serial: serial.into(),
            engine_version: 2,
            ops: crate::link::OPS,
            build: "fake".into(),
            clk_sys: 150_000_000,
            chip_id: 0x0000_4927,
            held_high: (1 << 1) | (1 << 3) | (1 << 6),
            held_low: 1 << 2,
            last_pull: 0,
            cache: None,
            out: VecDeque::new(),
            level: 3,
            raise_state: 0,
            raise_level: 0,
            tap_mask: 0,
            loopback: [false; 2],
            la: None,
            la_div: 0,
            banner: b"fake target: boot
".to_vec(),
            us: 0,
            log: vec![],
            paced: false,
            script_t0: None,
        }
    }

    /// A paced script's frame: when it is due, by the host's clock (records and Done carry the model's time)
    fn due(&self, f: &[u8]) -> Option<crate::clock::Instant> {
        let t0 = self.script_t0?;
        let us = match f {
            [0x10, a, b, c, d, ..] => u32::from_le_bytes([*a, *b, *c, *d]),
            [0x11, _, _, _, _, _, a, b, c, d, ..] => u32::from_le_bytes([*a, *b, *c, *d]),
            _ => return None,
        };
        Some(t0 + Duration::from_micros(us as u64))
    }

    /// STOP on a paced script: the records not yet due are dropped, and Done (reason 1, stopped) goes now
    fn stop_paced(&mut self) {
        let Some(t0) = self.script_t0.take() else { return };
        let now = crate::clock::Instant::now();
        let elapsed = now.duration_since(t0).as_micros() as u32;
        let mut kept = VecDeque::new();
        for f in self.out.drain(..) {
            match f.first() {
                Some(0x10) if u32::from_le_bytes([f[1], f[2], f[3], f[4]]) > elapsed => {}
                Some(0x11) => {
                    let iterations = u32::from_le_bytes([f[2], f[3], f[4], f[5]]);
                    kept.push_back(Self::encode(&Event::Done { reason: 1, iterations, us: elapsed }));
                }
                _ => kept.push_back(f),
            }
        }
        self.out = kept;
        // what's left was due already
        self.script_t0 = Some(t0);
    }

    fn encode(e: &Event) -> Vec<u8> {
        match e {
            Event::Record { ts_us, slot, data } => {
                let mut f = vec![0x10];
                f.extend(ts_us.to_le_bytes());
                f.push(*slot);
                f.extend((data.len() as u16).to_le_bytes());
                f.extend(data);
                f
            }
            Event::Done { reason, iterations, us } => {
                let mut f = vec![0x11, *reason];
                f.extend(iterations.to_le_bytes());
                f.extend(us.to_le_bytes());
                f
            }
        }
    }

    fn tap(&mut self, port: u8, data: &[u8]) {
        if self.tap_mask & (1 << port) != 0 && !data.is_empty() {
            let mut f = vec![0x12, port];
            f.extend(self.us.to_le_bytes());
            f.extend(0u32.to_le_bytes());
            f.extend(data);
            self.out.push_back(f);
        }
    }

    /// The LOCK op (firmware dory_lock.c): status, set (a lowering), raise (nobody presses on a fake), show
    fn lock(&mut self, p: &[u8]) -> Vec<u8> {
        match p.get(1) {
            Some(0) => {
                let mut f = vec![0x0B, 0x00, self.level, 0, 0, 0, 0, self.raise_state, self.raise_level, 1];
                f.extend([0u8; 30]);
                f
            }
            Some(1) => {
                let want = p.get(2).copied().unwrap_or(0xFF);
                let st = if want > 3 {
                    2
                } else if want > self.level {
                    1
                } else if want < 2 {
                    3
                } else {
                    self.level = want;
                    0
                };
                vec![0x0B, 0x01, st]
            }
            Some(2) => {
                self.raise_level = p.get(2).copied().unwrap_or(0);
                // the LED blinks and nobody is there
                self.raise_state = 3;
                vec![0x0B, 0x02, 0]
            }
            Some(3) => {
                let mut f = vec![0x0B, 0x03, self.level];
                f.extend([0u8; 32]);
                f
            }
            _ => vec![0x0B, 0xFF],
        }
    }

    fn answer(&mut self, p: &[u8]) -> Vec<u8> {
        let op = p[0];
        self.us = self.us.wrapping_add(100);
        // what the target sent on PD5 since the last request (an f4 bench's bus routine), into the tap
        let heard = crate::fake_f4periph::UART_WIRE.with(|w| std::mem::take(&mut *w.borrow_mut()));
        self.tap(0, &heard);
        match op {
            0x00 => {
                let mut f = vec![0x00, self.engine_version];
                f.extend(1024u16.to_le_bytes());
                f.push(8);
                f.extend(1040u16.to_le_bytes());
                f.extend(self.chip_id.to_le_bytes());
                f.extend(self.clk_sys.to_le_bytes());
                f.push(self.ops);
                f.extend(self.build.as_bytes());
                f
            }
            0x01 => {
                if self.paced {
                    self.script_t0 = Some(crate::clock::Instant::now());
                }
                let mut m = crate::engine_model::Model::new(self.t.clone());
                for e in m.run(&p[1..], None) {
                    let frame = Self::encode(&e);
                    self.out.push_back(frame);
                }
                vec![0x01, 0]
            }
            0x02 => {
                if self.paced {
                    self.stop_paced();
                }
                vec![0x02]
            }
            // PINDRIVE: a pin driven low is noted for the fake target (fake_bench::Wired's NRST)
            0x05 if p.len() >= 3 => {
                if p[2] == 1 && p[1] < 30 {
                    crate::fake_bench::PULLED_LOW.with(|m| m.set(m.get() | 1 << p[1]));
                }
                // the mode before, as the firmware answers it: the fake's pins start as inputs each process
                let before = crate::fake_bench::DRIVEN.with(|m| {
                    let sh = 2 * (p[1] as u64 % 30);
                    let v = m.get();
                    m.set(v & !(3 << sh) | (p[2] as u64 & 3) << sh);
                    (v >> sh & 3) as u8
                });
                vec![0x05, before]
            }

            0x03 if p.len() >= 6 => {
                let mask = u32::from_le_bytes([p[1], p[2], p[3], p[4]]);
                match p[5] {
                    1 => self.last_pull |= mask,
                    2 => self.last_pull &= !mask,
                    _ => {}
                }
                let levels = (self.last_pull & !self.held_low | self.held_high) & mask;
                let mut f = vec![0x03];
                f.extend(levels.to_le_bytes());
                f
            }
            0x06 if p.len() >= 5 => {
                // the pins for the next connect: the f4 bench's target answers only on its own (fake_bench::Wired)
                crate::fake_bench::PINMAP.with(|m| {
                    let mut v = m.get();
                    for k in 0..4 {
                        if p[1 + k] < 30 {
                            v[k] = p[1 + k];
                        }
                    }
                    m.set(v)
                });
                vec![0x06, 0]
            }
            0x04 | 0x06 | 0x07 | 0x09 => vec![op, 0],
            0x0A => match p.get(1) {
                Some(0) => {
                    let mut f = vec![0x0A];
                    match &self.cache {
                        Some(b) => {
                            f.push(b.len() as u8);
                            f.extend(b);
                        }
                        None => f.push(0),
                    }
                    f
                }
                Some(1) => {
                    self.cache = Some(p[2..].to_vec());
                    vec![0x0A, 0]
                }
                _ => {
                    self.cache = None;
                    vec![0x0A, 0]
                }
            },
            0x0B => self.lock(p),
            0x0C if p.len() >= 2 => {
                self.tap_mask = p[1] & 3;
                // port 0's baud, when set: what the f4 benches' PD5 is heard at (fake_f4periph.rs)
                if let Some(b) = p.get(2..6).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).filter(|&b| b != 0) {
                    crate::fake_f4periph::TAP_BAUD.with(|t| t.set(b));
                }
                // as the firmware: the op alone
                vec![0x0C]
            }
            0x0D if p.len() >= 2 && p[1] < 2 => {
                let n = (p.len() - 2).min(32);
                if self.loopback[p[1] as usize] {
                    let d = p[2..2 + n].to_vec();
                    self.tap(p[1], &d);
                }
                let mut f = vec![0x0D];
                f.extend((n as u16).to_le_bytes());
                f
            }
            0x0E if p.len() >= 4 => {
                self.tap_mask |= p[1] & 3;
                let low_ms = u16::from_le_bytes([p[2], p[3]]) as u32;
                self.us = self.us.wrapping_add(low_ms * 1000);
                let t = self.us;
                let mut f = vec![0x0E];
                f.extend(t.to_le_bytes());
                // the target boots and prints, a little after the release
                self.us = self.us.wrapping_add(1500);
                let b = self.banner.clone();
                self.tap(0, &b);
                f
            }
            // TRIG: one shot of the FI trigger. The fake has no pins, so it answers as a probe that fired:
            // the release's timestamp, and a shot as long as the delay and the pulse come to at this clock
            0x18 if p.len() >= 13 => {
                let w = |at: usize| u32::from_le_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]]);
                let (delay, width) = (w(4), w(8));
                let low_ms = u16::from_le_bytes([p[2], p[3]]) as u32;
                self.us = self.us.wrapping_add(low_ms * 1000);
                let ts = self.us;
                let took = ((delay as u64 + width as u64) * 1_000_000 / self.clk_sys.max(1) as u64) as u32;
                self.us = self.us.wrapping_add(took);
                let mut f = vec![0x18, if p[1] == 0 { 0 } else { 4 }];
                f.extend(ts.to_le_bytes());
                f.extend(took.to_le_bytes());
                f.extend(self.clk_sys.to_le_bytes());
                f
            }
            0x0F if p.len() >= 3 && p[1] < 2 => {
                self.loopback[p[1] as usize] = p[2] != 0;
                vec![0x0F]
            }
            // LAARM, LASTAT, LAREAD, LASTOP, LAMARKS (firmware dory_la.c): done at once, every pin high. Never
            // armed (each command's link is a new fake), it answers as if GP0-GP7 had been taken at 1 MHz.
            0x13 => {
                self.la = Some((p[1], p[2], u32::from_le_bytes([p[6], p[7], p[8], p[9]]).min(crate::la::MAX_WORDS), p[10], p[11]));
                self.la_div = (u16::from_le_bytes([p[3], p[4]]) as u32) << 8 | p[5] as u32;
                let mut f = vec![0x13, 0];
                f.extend(crate::la::MAX_WORDS.to_le_bytes());
                f
            }
            0x14 => {
                let (base, count, words, trig, tpin) = self.la.unwrap_or((0, 8, 1024, 0, 0));
                let div = if self.la.is_some() { self.la_div } else { (self.clk_sys / 1_000_000) << 8 };
                let mut f = vec![0x14, 3];
                f.extend(words.to_le_bytes());
                f.extend(self.us.to_le_bytes());
                f.extend(self.clk_sys.to_le_bytes());
                f.push(0);
                f.extend(0u32.to_le_bytes());
                f.extend(u32::MAX.to_le_bytes());
                f.extend([base, count]);
                f.extend(div.to_le_bytes());
                f.extend([trig, tpin]);
                f
            }
            0x15 if p.len() >= 7 => {
                let words = self.la.map(|l| l.2).unwrap_or(1024);
                let off = u32::from_le_bytes([p[1], p[2], p[3], p[4]]);
                let k = (u16::from_le_bytes([p[5], p[6]]) as u32).min(1024).min(words.saturating_sub(off));
                let mut f = vec![0x15];
                f.extend(off.to_le_bytes());
                f.extend(std::iter::repeat_n(0xFFu8, k as usize * 4));
                f
            }
            0x16 => vec![0x16],
            0x17 => vec![0x17, 0],
            _ => vec![op, 0xFF],
        }
    }
}

impl<T: Transport + ?Sized> Link for FakeDory<T> {
    fn send(&mut self, payload: &[u8]) -> Result<(), Error> {
        self.log.push(payload.to_vec());
        if payload.is_empty() {
            return Err(Error::Transport("an empty frame".into()));
        }
        // an answer goes out before the records its request started (a script's, the tap's), as on the probe
        let before = self.out.len();
        let a = self.answer(payload);
        let records: Vec<Vec<u8>> = self.out.drain(before..).collect();
        self.out.push_back(a);
        self.out.extend(records);
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, Error> {
        if let Some(due) = self.out.front().and_then(|f| self.due(f)) {
            let now = crate::clock::Instant::now();
            if due > now {
                let wait = due.duration_since(now);
                crate::clock::sleep(wait.min(timeout));
                if wait > timeout {
                    return Err(Error::Timeout("waiting for the Dory interface (fake: the next record isn't due)".into()));
                }
            }
        }
        let f = self.out.pop_front().ok_or_else(|| Error::Timeout("waiting for the Dory interface (fake: nothing queued)".into()))?;
        if f.first() == Some(&0x11) {
            self.script_t0 = None;
        }
        Ok(f)
    }

    fn serial(&self) -> Option<String> {
        Some(self.serial.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_mem::FakeMem;

    #[test]
    fn a_script_runs_on_the_shared_target_and_answers_first() {
        let t = Shared(Rc::new(RefCell::new(FakeMem::with(&[(0x2000_0000, 0x1234_5678)]))));
        let mut d = FakeDory::new(t, "FAKE");
        let mut s = crate::engine::Script::new();
        crate::engine::read_script(&mut s, 0, 0x2000_0000, 1, false);
        let recs = crate::doctor::run_collect(&mut d, &s.0).unwrap();
        let w = crate::engine::block_words(&recs[0]).unwrap();
        assert_eq!(w, vec![0x1234_5678]);
    }

    #[test]
    fn the_pads_follow_the_pull_unless_held() {
        let t = Shared(Rc::new(RefCell::new(FakeMem::default())));
        let mut d = FakeDory::new(t, "FAKE");
        d.held_high = 1 << 3;
        d.held_low = 1 << 2;
        let st = crate::doctor::pin_states(&mut d, &[2, 3, 7]).unwrap();
        use crate::doctor::PinState::*;
        assert_eq!(st, vec![(2, HeldLow), (3, HeldHigh), (7, Floating)]);
    }
}
