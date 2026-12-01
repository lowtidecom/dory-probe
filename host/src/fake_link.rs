//! A fake of Dory's own interface (firmware src/dory_engine.c), for `--fake` and the command tests: INFO, scripts
//! run by the engine model (engine_model.rs) over the same fake target the CMSIS-DAP side drives, STOP, the pad
//! reads, PADCFG, PINMAP, INSYNC, SWO and the TCK record. The target is shared ([`Shared`]) so a halt made through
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
    pub clk_sys: u32,
    pub chip_id: u32,
    /// The pins the target holds high and low (bit n is GPn); the others keep what Dory's pull left
    pub held_high: u32,
    pub held_low: u32,
    last_pull: u32,
    cache: Option<Vec<u8>>,
    out: VecDeque<Vec<u8>>,
    /// Every request seen, for tests
    pub log: Vec<Vec<u8>>,
}

impl<T: Transport + ?Sized> FakeDory<T> {
    pub fn new(t: Shared<T>, serial: &str) -> Self {
        // an STM32 in its reset state: SWDIO/TMS (GP3) and TDI (GP6) high, SWCLK/TCK (GP2) low, NRST (GP1) high
        FakeDory {
            t,
            serial: serial.into(),
            engine_version: 2,
            clk_sys: 150_000_000,
            chip_id: 0x0000_4927,
            held_high: (1 << 1) | (1 << 3) | (1 << 6),
            held_low: 1 << 2,
            last_pull: 0,
            cache: None,
            out: VecDeque::new(),
            log: vec![],
        }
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

    fn answer(&mut self, p: &[u8]) -> Vec<u8> {
        let op = p[0];
        match op {
            0x00 => {
                let mut f = vec![0x00, self.engine_version];
                f.extend(1024u16.to_le_bytes());
                f.push(8);
                f.extend(1040u16.to_le_bytes());
                f.extend(self.chip_id.to_le_bytes());
                f.extend(self.clk_sys.to_le_bytes());
                f
            }
            0x01 => {
                let mut m = crate::engine_model::Model::new(self.t.clone());
                for e in m.run(&p[1..], None) {
                    let frame = Self::encode(&e);
                    self.out.push_back(frame);
                }
                vec![0x01, 0]
            }
            0x02 => vec![0x02],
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
        let a = self.answer(payload);
        // a script's answer goes out before its records, as on the probe
        if payload[0] == 0x01 {
            let records = std::mem::take(&mut self.out);
            self.out.push_back(a);
            self.out.extend(records);
        } else {
            self.out.push_back(a);
        }
        Ok(())
    }

    fn recv(&mut self, _timeout: Duration) -> Result<Vec<u8>, Error> {
        self.out.pop_front().ok_or_else(|| Error::Timeout("waiting for the Dory interface (fake: nothing queued)".into()))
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
