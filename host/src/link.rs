//! Dory's own interface (firmware src/dory_engine.c, dulse-design docs/142) as a trait: frames out, frames back.
//! The USB one is [`crate::usb::DoryIface`]; [`crate::fake_link::FakeDory`] answers the same ops from the engine
//! model over a fake target, so every command runs with no probe.

use crate::dap::Error;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// The highest level of INFO's ops byte this host knows (firmware dory_engine.h DORY_OPS). Bump both together with
/// any change to an op's number or layout, or anything else a host has to allow for; a Dory above it is refused
/// before anything else is sent to it, as its answers would be nonsense rather than errors (or, for 2, a write
/// that fails half-way). Firmware from before the byte reads as 0.
///  1: the op table as at 5f98696.
///  2: the same ops; JTAG sequences run as one PIO stream (G8478), which the batched OnCE writes pace for (G8760).
///     Hosts before this one take only their own level, so they refuse 2 (G8766).
pub const OPS: u8 = 2;
/// The lowest level this host still drives: 1's ops are 2's, so a Dory not reflashed since 5f98696 still works
pub const OPS_MIN: u8 = 1;

/// INFO (op 0x00), as much of it as the firmware sends
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub engine: u8,
    pub script_max: u16,
    pub slots: u8,
    pub response_buffer: u16,
    pub chip_id: Option<u32>,
    pub clk_sys_hz: Option<u32>,
    /// 0 for firmware from before the ops byte
    pub ops: u8,
    /// The commit the firmware was built from (PROBE_VERSION), when it says
    pub build: Option<String>,
}

impl Info {
    pub fn parse(f: &[u8]) -> Result<Info, Error> {
        if f.len() < 7 || f[0] != 0x00 {
            return Err(Error::Malformed { command: 0x00, response: f.to_vec() });
        }
        let w32 = |i: usize| (f.len() >= i + 4).then(|| u32::from_le_bytes([f[i], f[i + 1], f[i + 2], f[i + 3]]));
        let build = (f.len() > 16).then(|| String::from_utf8_lossy(&f[16..]).into_owned());
        Ok(Info {
            engine: f[1],
            script_max: u16::from_le_bytes([f[2], f[3]]),
            slots: f[4],
            response_buffer: u16::from_le_bytes([f[5], f[6]]),
            chip_id: w32(7),
            clk_sys_hz: w32(11),
            ops: f.get(15).copied().unwrap_or(0),
            build,
        })
    }

    pub fn read(d: &mut dyn Link) -> Result<Info, Error> {
        Info::parse(&d.request(&[0x00])?)
    }

    /// The firmware's build, for a message: its commit, or what's known without one
    pub fn build_name(&self) -> String {
        match (&self.build, self.ops) {
            (Some(b), _) if !b.is_empty() => b.clone(),
            (_, 0) => "a build from before the ops byte".into(),
            _ => "a build that doesn't say its commit".into(),
        }
    }

    /// Err when this host can't drive this Dory's firmware: a level above OPS (the firmware is newer than this
    /// dory) or below OPS_MIN (older than any this dory knows)
    pub fn check(&self) -> Result<(), Error> {
        if (OPS_MIN..=OPS).contains(&self.ops) {
            return Ok(());
        }
        if self.ops > OPS {
            return Err(Error::Firmware(format!(
                "this Dory's firmware ({}) needs a newer dory: it's at level {} and this dory knows up to {OPS}. Update dory (dory-probe master) and rebuild it; don't reflash the Dory back, others may use it. `dory info` shows what it runs",
                self.build_name(),
                self.ops
            )));
        }
        Err(Error::Firmware(format!(
            "this Dory's firmware speaks op table {} ({}) and this dory drives {OPS_MIN} to {OPS}: reflash this Dory with firmware from the same commit as this dory (scripts/reflash.ps1 -Probe SERIAL), or `dory info` to see what it runs",
            self.ops,
            self.build_name()
        )))
    }
}

pub trait Link {
    /// One frame out
    fn send(&mut self, payload: &[u8]) -> Result<(), Error>;
    /// The next frame from the probe, waiting at most `timeout`
    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, Error>;
    /// The probe's serial number, from USB
    fn serial(&self) -> Option<String>;
    /// Send a command and wait for the frame that answers it (its first byte is the command's)
    fn request(&mut self, payload: &[u8]) -> Result<Vec<u8>, Error> {
        self.send(payload)?;
        loop {
            let f = self.recv(Duration::from_secs(2))?;
            if f.first() == payload.first() {
                return Ok(f);
            }
            // the lock refused it (firmware dory_engine.c: PADS and PINDRIVE answer op | 0x80 below full)
            if payload.first().is_some_and(|&op| op < 0x80 && f.first() == Some(&(op | 0x80))) {
                return Err(Error::Transport(format!(
                    "the probe's lock refused Dory op {:#04x} (a pin op on a debug pin below full: dory lock status)",
                    payload[0]
                )));
            }
        }
    }
}

impl<L: Link + ?Sized> Link for Box<L> {
    fn send(&mut self, payload: &[u8]) -> Result<(), Error> {
        (**self).send(payload)
    }
    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, Error> {
        (**self).recv(timeout)
    }
    fn serial(&self) -> Option<String> {
        (**self).serial()
    }
    fn request(&mut self, payload: &[u8]) -> Result<Vec<u8>, Error> {
        (**self).request(payload)
    }
}

/// One interface behind several handles: a session (serve.rs) keeps Dory's interface open across commands, and
/// each command gets a handle to it
#[derive(Clone)]
pub struct SharedLink(pub Rc<RefCell<Box<dyn Link>>>);

impl SharedLink {
    pub fn new(l: Box<dyn Link>) -> SharedLink {
        SharedLink(Rc::new(RefCell::new(l)))
    }
}

impl Link for SharedLink {
    fn send(&mut self, payload: &[u8]) -> Result<(), Error> {
        self.0.borrow_mut().send(payload)
    }
    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, Error> {
        self.0.borrow_mut().recv(timeout)
    }
    fn serial(&self) -> Option<String> {
        self.0.borrow().serial()
    }
    fn request(&mut self, payload: &[u8]) -> Result<Vec<u8>, Error> {
        self.0.borrow_mut().request(payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ops: Option<u8>, build: &str) -> Vec<u8> {
        let mut f = vec![0x00, 2, 0x00, 0x50, 8, 0x10, 0x04];
        f.extend(0x2000_4927u32.to_le_bytes());
        f.extend(150_000_000u32.to_le_bytes());
        if let Some(o) = ops {
            f.push(o);
            f.extend(build.as_bytes());
        }
        f
    }

    #[test]
    fn a_dory_on_this_op_table_passes_and_says_its_commit() {
        let i = Info::parse(&frame(Some(OPS), "5f98696")).unwrap();
        assert_eq!((i.ops, i.build.as_deref(), i.clk_sys_hz), (OPS, Some("5f98696"), Some(150_000_000)));
        assert!(i.check().is_ok());
    }

    #[test]
    fn firmware_from_before_the_ops_byte_is_refused_with_reflash() {
        let i = Info::parse(&frame(None, "")).unwrap();
        assert_eq!((i.ops, i.build.as_deref()), (0, None));
        let e = i.check().unwrap_err();
        assert_eq!(e.kind(), "firmware_mismatch");
        let m = e.to_string();
        assert!(m.contains("reflash this Dory") && m.contains("before the ops byte"), "{m}");
    }

    #[test]
    fn a_newer_firmware_is_refused_with_update_dory_not_reflash() {
        let e = Info::parse(&frame(Some(OPS + 1), "abc1234")).unwrap().check().unwrap_err();
        assert_eq!(e.kind(), "firmware_mismatch");
        let m = e.to_string();
        assert!(m.contains("abc1234") && m.contains("needs a newer dory") && !m.contains("reflash this Dory"), "{m}");
    }

    #[test]
    fn every_level_from_ops_min_passes() {
        // control for the refusals above: 1 (every Dory but the MPC one, G8766) and 2 both run
        for o in OPS_MIN..=OPS {
            assert!(Info::parse(&frame(Some(o), "x")).unwrap().check().is_ok(), "level {o}");
        }
        assert_eq!(OPS_MIN, 1);
    }

    #[test]
    fn the_fake_dory_answers_this_op_table_and_a_stale_one_is_refused() {
        let t = crate::fake_bench::bench("f4").map(|t| crate::fake_link::Shared(Rc::new(RefCell::new(t)))).unwrap();
        let mut d = crate::fake_link::FakeDory::new(t, "X");
        assert!(Info::read(&mut d).unwrap().check().is_ok());
        d.ops = 0;
        assert_eq!(Info::read(&mut d).unwrap().check().unwrap_err().kind(), "firmware_mismatch");
    }
}
