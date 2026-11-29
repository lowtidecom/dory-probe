//! CMSIS-DAP v2 over USB bulk endpoints (nusb, no libusb). Finds probes by the "CMSIS-DAP" in
//! their product string, as pyocd and OpenOCD do, then the vendor-class interface with two bulk
//! endpoints.
//!
//! Not yet run against a probe: the bulk calls have no timeout (nusb 0.1 has none), so a probe that
//! stops answering hangs the call.

use crate::dap::{Error, Transport};
use futures_lite::future::block_on;
use nusb::transfer::{Control, ControlType, Direction, EndpointType, Recipient, RequestBuffer};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Found {
    pub vendor_id: u16,
    pub product_id: u16,
    pub product: String,
    pub serial: Option<String>,
    /// bcdDevice
    pub device_version: u16,
}

fn usb_err(e: impl std::fmt::Display) -> Error {
    Error::Transport(e.to_string())
}

/// Every attached device whose product string says CMSIS-DAP.
pub fn list() -> Result<Vec<Found>, Error> {
    Ok(nusb::list_devices()
        .map_err(usb_err)?
        .filter_map(|d| {
            let product = d.product_string()?.to_string();
            if !product.contains("CMSIS-DAP") {
                return None;
            }
            Some(Found {
                vendor_id: d.vendor_id(),
                product_id: d.product_id(),
                product,
                serial: d.serial_number().map(str::to_string),
                device_version: d.device_version(),
            })
        })
        .collect())
}

/// The probe with this serial, or the only CMSIS-DAP probe attached when `serial` is None.
fn pick(serial: Option<&str>) -> Result<nusb::DeviceInfo, Error> {
    let mut matches: Vec<nusb::DeviceInfo> = nusb::list_devices()
        .map_err(usb_err)?
        .filter(|d| d.product_string().is_some_and(|p| p.contains("CMSIS-DAP")))
        .filter(|d| serial.is_none_or(|s| d.serial_number() == Some(s)))
        .collect();
    match matches.len() {
        0 => Err(Error::Transport(match serial {
            Some(s) => format!("no CMSIS-DAP probe with serial {s}"),
            None => "no CMSIS-DAP probe attached".into(),
        })),
        1 => Ok(matches.remove(0)),
        n => Err(Error::Transport(format!("{n} CMSIS-DAP probes attached: pick one with --probe SERIAL (dory list)"))),
    }
}

fn found(info: &nusb::DeviceInfo) -> Found {
    Found {
        vendor_id: info.vendor_id(),
        product_id: info.product_id(),
        product: info.product_string().unwrap_or_default().to_string(),
        serial: info.serial_number().map(str::to_string),
        device_version: info.device_version(),
    }
}

/// Raspberry Pi's boot ROM on USB: RP2040 is 2E8A:0003, RP2350 is 2E8A:000F.
pub const BOOT_ROM_IDS: [(u16, u16); 2] = [(0x2E8A, 0x0003), (0x2E8A, 0x000F)];

/// Every attached Raspberry Pi boot ROM (a Pico in BOOTSEL mode).
pub fn boot_roms() -> Result<Vec<Found>, Error> {
    Ok(nusb::list_devices().map_err(usb_err)?.filter(|d| BOOT_ROM_IDS.contains(&(d.vendor_id(), d.product_id()))).map(|d| found(&d)).collect())
}

/// Restart a running Dory into its boot ROM (BOOTSEL mode, with its UF2 drive) through the pico-sdk reset
/// interface (vendor class, subclass 0x00, protocol 0x01; pico/usb_reset_interface.h, request 0x01, sent
/// class-type to the interface: TinyUSB hands every vendor-type request to tud_vendor_control_xfer_cb,
/// which stalls it, as picotool found;
/// RESET_REQUEST_BOOTSEL, wValue 0 keeps both the drive and PICOBOOT). Returns the probe, and the boot ROM
/// that appeared within `wait`. The probe resets inside the request, so the request itself may fail;
/// the boot ROM appearing is what says it worked.
pub fn bootsel(serial: Option<&str>, wait: Duration) -> Result<(Found, Found), Error> {
    let before = boot_roms()?;
    if !before.is_empty() {
        return Err(Error::Transport(format!(
            "{} Pico(s) already in BOOTSEL mode: with more than one, the new drive could not be told apart",
            before.len()
        )));
    }
    let info = pick(serial)?;
    let probe = found(&info);
    let dev = info.open().map_err(usb_err)?;
    let cfg = dev.active_configuration().map_err(usb_err)?;
    let n = cfg
        .interface_alt_settings()
        .find(|a| a.class() == 0xFF && a.subclass() == 0x00 && a.protocol() == 0x01 && a.num_endpoints() == 0)
        .map(|a| a.interface_number())
        .ok_or_else(|| Error::Transport("no reset interface on the probe (not a Dory or pico-sdk firmware?)".into()))?;
    let iface = dev.claim_interface(n).map_err(usb_err)?;
    let control = Control { control_type: ControlType::Class, recipient: Recipient::Interface, request: 0x01, value: 0, index: n as u16 };
    let sent = iface.control_out_blocking(control, &[], Duration::from_millis(500));
    if std::env::var_os("DORY_DEBUG").is_some() {
        eprintln!("bootsel: interface {n}, control_out: {sent:?}");
    }
    drop(iface);
    drop(dev);
    let start = Instant::now();
    while start.elapsed() < wait {
        let roms = boot_roms()?;
        if let Some(rom) = roms.into_iter().next() {
            return Ok((probe, rom));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(Error::Transport(format!("sent the BOOTSEL request; no boot ROM appeared within {} s", wait.as_secs())))
}

/// CMSIS-DAP lets a probe answer the DAP_Info strings empty and leave them to USB, and debugprobe does: fill
/// those from the USB descriptor (the firmware version from bcdDevice).
pub fn fill_from_usb(info: &mut crate::ProbeInfo, usb: &Found) {
    if info.product.is_empty() {
        info.product = usb.product.clone();
    }
    if info.serial.is_empty() {
        info.serial = usb.serial.clone().unwrap_or_default();
    }
    if info.firmware.is_empty() {
        let v = usb.device_version;
        info.firmware = format!("{:x}.{:02x} (USB bcdDevice)", v >> 8, v & 0xff);
    }
}

pub struct UsbProbe {
    iface: nusb::Interface,
    ep_out: u8,
    ep_in: u8,
    pub found: Found,
}

impl UsbProbe {
    /// Open the probe with this serial, or the only CMSIS-DAP probe attached when `serial` is None.
    pub fn open(serial: Option<&str>) -> Result<Self, Error> {
        let info = pick(serial)?;
        let found = found(&info);
        let dev = info.open().map_err(usb_err)?;
        let cfg = dev.active_configuration().map_err(usb_err)?;
        // The CMSIS-DAP v2 interface: vendor class, one bulk OUT and one bulk IN endpoint.
        let mut pick = None;
        for alt in cfg.interface_alt_settings() {
            // CMSIS-DAP v2 is vendor class, subclass 0, protocol 0; Dory's own interface (0x44, 0x01) and
            // the reset interface (0, 1) are not it
            if alt.class() != 0xFF || alt.subclass() != 0 || alt.protocol() != 0 {
                continue;
            }
            let bulk = |dir| alt.endpoints().find(|e| e.transfer_type() == EndpointType::Bulk && e.direction() == dir).map(|e| e.address());
            if let (Some(o), Some(i)) = (bulk(Direction::Out), bulk(Direction::In)) {
                pick = Some((alt.interface_number(), o, i));
                break;
            }
        }
        let (n, ep_out, ep_in) = pick.ok_or_else(|| Error::Transport("no CMSIS-DAP v2 (bulk) interface on the probe".into()))?;
        let iface = dev.claim_interface(n).map_err(usb_err)?;
        Ok(UsbProbe { iface, ep_out, ep_in, found })
    }
}

impl Transport for UsbProbe {
    fn command(&mut self, request: &[u8]) -> Result<Vec<u8>, Error> {
        // DORY_TRACE=1: every CMSIS-DAP request and response on stderr
        let trace = std::env::var_os("DORY_TRACE").is_some();
        if trace {
            eprintln!("> {request:02x?}");
        }
        block_on(self.iface.bulk_out(self.ep_out, request.to_vec())).into_result().map_err(usb_err)?;
        let r = block_on(self.iface.bulk_in(self.ep_in, RequestBuffer::new(512))).into_result().map_err(usb_err);
        if trace {
            eprintln!("< {r:02x?}");
        }
        r
    }
}

/// Dory's own interface (firmware src/dory_engine.c, dulse-design docs/142): vendor class, subclass 0x44,
/// protocol 0x01, two bulk endpoints, frames of a u16 length then the payload.
pub struct DoryIface {
    iface: nusb::Interface,
    ep_out: u8,
    /// IN transfers kept in flight, so the probe never waits on the host to ask for more
    queue: nusb::transfer::Queue<RequestBuffer>,
    rx: Vec<u8>,
    pub found: Found,
}

const IN_FLIGHT: usize = 8;
const IN_SIZE: usize = 4096;

impl DoryIface {
    pub fn open(serial: Option<&str>) -> Result<Self, Error> {
        let info = pick(serial)?;
        let found = found(&info);
        let dev = info.open().map_err(usb_err)?;
        let cfg = dev.active_configuration().map_err(usb_err)?;
        let mut pick = None;
        for alt in cfg.interface_alt_settings() {
            if alt.class() == 0xFF && alt.subclass() == 0x44 && alt.protocol() == 0x01 {
                let bulk = |dir| alt.endpoints().find(|e| e.transfer_type() == EndpointType::Bulk && e.direction() == dir).map(|e| e.address());
                if let (Some(o), Some(i)) = (bulk(Direction::Out), bulk(Direction::In)) {
                    pick = Some((alt.interface_number(), o, i));
                }
            }
        }
        let (n, ep_out, ep_in) = pick.ok_or_else(|| Error::Transport("no Dory interface on the probe (firmware before Dory 0.2, or not a Dory)".into()))?;
        let iface = dev.claim_interface(n).map_err(usb_err)?;
        let mut queue = iface.bulk_in_queue(ep_in);
        for _ in 0..IN_FLIGHT {
            queue.submit(RequestBuffer::new(IN_SIZE));
        }
        Ok(DoryIface { iface, ep_out, queue, rx: vec![], found })
    }

    pub fn send(&mut self, payload: &[u8]) -> Result<(), Error> {
        let mut f = (payload.len() as u16).to_le_bytes().to_vec();
        f.extend_from_slice(payload);
        block_on(self.iface.bulk_out(self.ep_out, f)).into_result().map_err(usb_err)?;
        Ok(())
    }

    /// The next frame from the probe, waiting at most `timeout`
    pub fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, Error> {
        let start = Instant::now();
        loop {
            if self.rx.len() >= 2 {
                let n = u16::from_le_bytes([self.rx[0], self.rx[1]]) as usize;
                if self.rx.len() >= n + 2 {
                    let f = self.rx[2..n + 2].to_vec();
                    self.rx.drain(..n + 2);
                    return Ok(f);
                }
            }
            let left = timeout.checked_sub(start.elapsed()).ok_or_else(|| Error::Transport("timed out waiting for the Dory interface".into()))?;
            let queue = &mut self.queue;
            match block_on(futures_lite::future::or(async { Some(queue.next_complete().await) }, async {
                async_io_sleep(left).await;
                None
            })) {
                Some(c) => {
                    let data = c.into_result().map_err(usb_err)?;
                    self.rx.extend_from_slice(&data);
                    self.queue.submit(RequestBuffer::reuse(data, IN_SIZE));
                }
                None => return Err(Error::Transport("timed out waiting for the Dory interface".into())),
            }
        }
    }

    /// Send a command and wait for the frame that answers it (its first byte is the command's)
    pub fn request(&mut self, payload: &[u8]) -> Result<Vec<u8>, Error> {
        self.send(payload)?;
        loop {
            let f = self.recv(Duration::from_secs(2))?;
            if f.first() == payload.first() {
                return Ok(f);
            }
        }
    }
}

/// A timer future with no runtime: a thread sleeps, then wakes the task
async fn async_io_sleep(d: Duration) {
    use std::sync::{Arc, Mutex};
    use std::task::Poll;
    let state: Arc<Mutex<(bool, Option<std::task::Waker>)>> = Arc::new(Mutex::new((false, None)));
    let s2 = state.clone();
    std::thread::spawn(move || {
        std::thread::sleep(d);
        let mut g = s2.lock().unwrap();
        g.0 = true;
        if let Some(w) = g.1.take() {
            w.wake();
        }
    });
    std::future::poll_fn(|cx| {
        let mut g = state.lock().unwrap();
        if g.0 {
            Poll::Ready(())
        } else {
            g.1 = Some(cx.waker().clone());
            Poll::Pending
        }
    })
    .await
}
