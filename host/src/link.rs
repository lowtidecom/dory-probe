//! Dory's own interface (firmware src/dory_engine.c, dulse-design docs/142) as a trait: frames out, frames back.
//! The USB one is [`crate::usb::DoryIface`]; [`crate::fake_link::FakeDory`] answers the same ops from the engine
//! model over a fake target, so every command runs with no probe.

use crate::dap::Error;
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
