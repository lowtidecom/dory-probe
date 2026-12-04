//! The `usb` module for wasm builds: the same `UsbProbe` and `DoryIface` the native module has, with
//! the USB done by the page through WebUSB (dulse-design docs/148 §148.3, step W0).
//!
//! The crate's calls are blocking and WebUSB's are promises. The page bridges the two with JSPI (the
//! owner's pick after W0, 2026-12-01): the imports below are `WebAssembly.Suspending` functions and the
//! export that calls them is wrapped in `WebAssembly.promising`, so wasm stops at the import until the
//! transfer's promise settles. `web/` in the repository has the page.
//!
//! The page has already opened the device and claimed the two interfaces (the chooser needs a click), and
//! says which device that is with [`set_granted`]. `open` is that device; nothing else can be opened from
//! here, so `list` is that one too, and the commands that re-enumerate the probe (`bootsel`, `reboot`) say
//! they need the native `dory`.
//! `Iface` numbers below are the bridge's, not USB interface numbers: the page finds the interfaces by
//! class, subclass and protocol, as the native module does.

use crate::dap::{Error, Transport};
use std::time::Duration;

/// Which of the probe's two vendor interfaces a transfer is for
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Iface {
    /// CMSIS-DAP v2: vendor class, subclass 0, protocol 0
    Dap = 0,
    /// Dory's own interface: vendor class, subclass 0x44, protocol 0x01
    Dory = 1,
}

#[link(wasm_import_module = "dory_usb")]
extern "C" {
    /// Send `len` bytes on the interface's bulk OUT endpoint. 0, or a negative error code.
    fn transfer_out(iface: u32, ptr: *const u8, len: u32) -> i32;
    /// One bulk IN transfer of up to `cap` bytes into `ptr`, waiting at most `timeout_ms`. The number of
    /// bytes, -1 for a timeout (the transfer stays pending and the next call takes its data: WebUSB can't
    /// cancel one), or another negative error code.
    fn transfer_in(iface: u32, ptr: *mut u8, cap: u32, timeout_ms: u32) -> i32;
    /// The text of the last error, copied into `ptr` (at most `cap` bytes); its length. Never suspends.
    fn last_error(ptr: *mut u8, cap: u32) -> u32;
}

const TIMEOUT_MS: u32 = 5000;

fn bridge_error(what: &str, code: i32) -> Error {
    let mut b = [0u8; 512];
    let n = unsafe { last_error(b.as_mut_ptr(), b.len() as u32) } as usize;
    let text = String::from_utf8_lossy(&b[..n.min(b.len())]).into_owned();
    if code == -1 {
        Error::Transport(format!("{what}: no answer within {TIMEOUT_MS} ms"))
    } else if text.is_empty() {
        Error::Transport(format!("{what}: WebUSB error {code}"))
    } else {
        Error::Transport(format!("{what}: {text}"))
    }
}

fn out(iface: Iface, data: &[u8]) -> Result<(), Error> {
    let r = unsafe { transfer_out(iface as u32, data.as_ptr(), data.len() as u32) };
    if r < 0 {
        return Err(bridge_error("bulk OUT", r));
    }
    Ok(())
}

fn inp(iface: Iface, cap: usize, timeout_ms: u32) -> Result<Vec<u8>, Error> {
    let mut b = vec![0u8; cap];
    let r = unsafe { transfer_in(iface as u32, b.as_mut_ptr(), cap as u32, timeout_ms) };
    if r < 0 {
        return Err(bridge_error("bulk IN", r));
    }
    b.truncate(r as usize);
    Ok(b)
}

/// The device as the page's WebUSB `USBDevice` describes it (same fields as the native `Found`)
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub vendor_id: u16,
    pub product_id: u16,
    /// `productName`
    pub product: String,
    /// `serialNumber`
    pub serial: Option<String>,
    /// bcdDevice, from `deviceVersionMajor/Minor/Subminor`
    pub device_version: u16,
}

thread_local! {
    static GRANTED: std::cell::RefCell<Option<Found>> = const { std::cell::RefCell::new(None) };
}

/// The device the page opened (None: none)
pub fn set_granted(found: Option<Found>) {
    GRANTED.with(|g| *g.borrow_mut() = found);
}

fn granted_device(serial: Option<&str>) -> Result<Found, Error> {
    let f = GRANTED.with(|g| g.borrow().clone()).ok_or_else(|| Error::Transport("no Dory: the page hasn't been granted one (click Connect)".into()))?;
    match serial {
        Some(s) if f.serial.as_deref() != Some(s) => {
            Err(Error::Transport(format!("no Dory with serial {s}: the page has {}", f.serial.as_deref().unwrap_or("one with no serial"))))
        }
        _ => Ok(f),
    }
}

/// The probes there are: from the page, only the one it was granted
pub fn list() -> Result<Vec<Found>, Error> {
    Ok(GRANTED.with(|g| g.borrow().clone()).into_iter().collect())
}

fn native_only(what: &str) -> Error {
    Error::Transport(format!("{what} re-enumerates the probe, which the page can't follow (a new device needs a new grant): use the native dory"))
}

/// Boot ROMs on the bus: the page can't see any (it sees only what it was granted)
pub fn boot_roms() -> Result<Vec<Found>, Error> {
    Err(native_only("looking for boot ROMs"))
}

pub fn bootsel(_serial: Option<&str>, _wait: Duration) -> Result<(Found, Found), Error> {
    Err(native_only("bootsel"))
}

pub fn reboot(_serial: Option<&str>, _wait: Duration) -> Result<Found, Error> {
    Err(native_only("reboot"))
}

/// The empty DAP_Info strings from the USB descriptor, as natively
pub fn fill_from_usb(info: &mut crate::ProbeInfo, usb: &Found) {
    info.fill_from_descriptor(&usb.product, usb.serial.as_deref(), usb.device_version);
}

/// CMSIS-DAP v2 over the page's WebUSB device
pub struct UsbProbe {
    pub found: Found,
}

impl UsbProbe {
    /// The device the page was granted ([`set_granted`]), checked against `serial`, synced
    pub fn open(serial: Option<&str>) -> Result<Self, Error> {
        UsbProbe::granted(granted_device(serial)?)
    }

    /// The probe the page was granted and has opened. Drops answers left unread by an earlier host first,
    /// the way the native `UsbProbe::open` does (a DAP_Delay of 1 us; everything before its answer goes).
    pub fn granted(found: Found) -> Result<Self, Error> {
        let mut p = UsbProbe { found };
        p.sync()?;
        Ok(p)
    }

    /// How many stale answers were dropped
    pub fn sync(&mut self) -> Result<usize, Error> {
        let mut stale = 0;
        let mut last = self.command(&[0x09, 0x01, 0x00])?;
        while last.first() != Some(&0x09) {
            stale += 1;
            if stale > 64 {
                return Err(Error::Transport("the probe's CMSIS-DAP answers never came back in step (64 stale answers dropped)".into()));
            }
            last = inp(Iface::Dap, 512, TIMEOUT_MS)?;
        }
        Ok(stale)
    }
}

impl Transport for UsbProbe {
    fn command(&mut self, request: &[u8]) -> Result<Vec<u8>, Error> {
        out(Iface::Dap, request)?;
        inp(Iface::Dap, 512, TIMEOUT_MS)
    }
}

/// Dory's own interface: frames of a u16 length and the payload, as in the native module
pub struct DoryIface {
    rx: Vec<u8>,
    pub found: Found,
}

const IN_SIZE: usize = 4096;

impl DoryIface {
    /// The device the page was granted ([`set_granted`]), checked against `serial`
    pub fn open(serial: Option<&str>) -> Result<Self, Error> {
        Ok(DoryIface::granted(granted_device(serial)?))
    }

    pub fn granted(found: Found) -> Self {
        DoryIface { rx: vec![], found }
    }

    pub fn send(&mut self, payload: &[u8]) -> Result<(), Error> {
        let mut f = (payload.len() as u16).to_le_bytes().to_vec();
        f.extend_from_slice(payload);
        out(Iface::Dory, &f)
    }

    /// The next frame from the probe, waiting at most `timeout` in all
    pub fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, Error> {
        let end = crate::clock::Instant::now() + timeout;
        loop {
            let left = end.duration_since(crate::clock::Instant::now());
            let ms = left.as_millis().clamp(1, u32::MAX as u128) as u32;
            if self.rx.len() >= 2 {
                let n = u16::from_le_bytes([self.rx[0], self.rx[1]]) as usize;
                if self.rx.len() >= n + 2 {
                    let f = self.rx[2..n + 2].to_vec();
                    self.rx.drain(..n + 2);
                    return Ok(f);
                }
            }
            let data = inp(Iface::Dory, IN_SIZE, ms).map_err(|e| match e {
                // a timeout, as the native module says it (usb.rs): live::run and the UART listen wait in short
                // slices and go on after one (G7262: a Transport error here ended a live watch at its first quiet 20 ms)
                Error::Transport(s) if s.contains("no answer") => Error::Timeout("timed out waiting for the Dory interface".into()),
                e => e,
            })?;
            self.rx.extend_from_slice(&data);
        }
    }
}

impl crate::link::Link for DoryIface {
    fn send(&mut self, payload: &[u8]) -> Result<(), Error> {
        DoryIface::send(self, payload)
    }
    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, Error> {
        DoryIface::recv(self, timeout)
    }
    fn serial(&self) -> Option<String> {
        self.found.serial.clone()
    }
    // `request` is the trait's, as natively: it knows the lock's refusal (op | 0x80)
}
