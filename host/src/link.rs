//! Dory's own interface (firmware src/dory_engine.c, dulse-design docs/142) as a trait: frames out, frames back.
//! The USB one is [`crate::usb::DoryIface`]; [`crate::fake_link::FakeDory`] answers the same ops from the engine
//! model over a fake target, so every command runs with no probe.

use crate::dap::Error;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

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
