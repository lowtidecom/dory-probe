//! CMSIS-DAP v2 over USB bulk endpoints (nusb, no libusb). Finds probes by the "CMSIS-DAP" in
//! their product string, as pyocd and OpenOCD do, then the vendor-class interface with two bulk
//! endpoints.
//!
//! Every bulk call has a timeout (nusb 0.1 has none of its own): the transfer future races a timer
//! ([`timer`]), and a transfer that loses is dropped, which cancels it. A probe that stops answering
//! gives an error after [`UsbProbe::timeout`] (default 5 s, `DORY_USB_TIMEOUT_MS` to change it)
//! instead of hanging the command. A late answer to a cancelled request could still arrive and be
//! read as the next one's; [`crate::dap::Dap`] checks each answer's command byte, so that shows up
//! as an error, not as a wrong value.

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
        0 => Err(Error::NoProbe(match serial {
            Some(s) => format!("no CMSIS-DAP probe with serial {s}"),
            None => "no CMSIS-DAP probe attached".into(),
        })),
        1 => Ok(matches.remove(0)),
        n => Err(Error::NoProbe(format!("{n} CMSIS-DAP probes attached: pick one with --probe SERIAL (dory list)"))),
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
    let iface = dev.claim_interface(n).map_err(|e| Error::ProbeBusy(format!("{e} (another program has the probe open?)")))?;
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

/// Restart a running Dory into its own firmware (a watchdog reboot) through the same reset interface:
/// RESET_REQUEST_FLASH, request 0x02 (pico-sdk pico_usb_reset). Everything on the probe starts again, the USB
/// endpoints and debugprobe's CMSIS-DAP buffers included, with no reflash and no button. Returns once the probe
/// with the same serial has gone and come back, within `wait`.
///
/// Why it's here (bench, 2026-11-29): a DAP_Delay of 0 us left the probe spinning in DAP.c for a minute or more
/// (see [`UsbProbe::sync`]), no CMSIS-DAP request answered while Dory's own interface still was, and
/// CLEAR_FEATURE(ENDPOINT_HALT) didn't help. A reboot would have; it took `dory bootsel` and a reflash of the same
/// image instead, as this request came back with a stall. The image does take the request (its
/// usb_reset_interface_control_xfer_cb compares bRequest with 2 and calls watchdog_reboot), and the handler returns
/// without a status stage, so the stall might be how Windows reports a request the device rebooted under
/// (not checked on the bench, 2026-11-30). So a stall here isn't taken as a refusal: the probe going and coming
/// back is what counts.
pub fn reboot(serial: Option<&str>, wait: Duration) -> Result<Found, Error> {
    let info = pick(serial)?;
    let probe = found(&info);
    let dev = info.open().map_err(usb_err)?;
    let cfg = dev.active_configuration().map_err(usb_err)?;
    let n = cfg
        .interface_alt_settings()
        .find(|a| a.class() == 0xFF && a.subclass() == 0x00 && a.protocol() == 0x01 && a.num_endpoints() == 0)
        .map(|a| a.interface_number())
        .ok_or_else(|| Error::Transport("no reset interface on the probe (not a Dory or pico-sdk firmware?)".into()))?;
    let iface = dev.claim_interface(n).map_err(|e| Error::ProbeBusy(format!("{e} (another program has the probe open?)")))?;
    let control = Control { control_type: ControlType::Class, recipient: Recipient::Interface, request: 0x02, value: 0, index: n as u16 };
    let sent = iface.control_out_blocking(control, &[], Duration::from_millis(500));
    if std::env::var_os("DORY_DEBUG").is_some() {
        eprintln!("reboot: interface {n}, control_out: {sent:?}");
    }
    // pico-sdk answers a request it wasn't built to take with a stall (PICO_USB_RESET_SUPPORT_RESET_TO_FLASH_BOOT
    // off). But a Dory built with it stalls too and reboots all the same (2026-11-30, firmware 8c11ede on the
    // F429's Dory): so whether the probe leaves the bus decides, not the stall
    let stalled = matches!(sent, Err(nusb::transfer::TransferError::Stall));
    drop(iface);
    drop(dev);
    let sn = probe.serial.clone();
    let present = || nusb::list_devices().map(|mut it| it.any(|d| d.serial_number().map(str::to_string) == sn && d.product_string().is_some_and(|p| p.contains("CMSIS-DAP")))).unwrap_or(false);
    let start = Instant::now();
    let (mut gone, mut missing) = (false, 0);
    while start.elapsed() < wait {
        let p = present();
        // gone only when missing from several listings in a row: one listing can miss a device that's there
        missing = if p { 0 } else { missing + 1 };
        if missing >= 4 {
            gone = true;
        } else if p && gone {
            // enumerated again; give Windows a moment to bind the interfaces
            std::thread::sleep(Duration::from_millis(500));
            return Ok(probe);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if stalled && !gone {
        return Err(Error::Transport("the probe refused the reboot request and stayed (firmware built without reset-to-flash): dory bootsel and reflash instead".into()));
    }
    Err(Error::Transport(format!(
        "sent the reboot request{}; the probe {} within {} s",
        if stalled { " (answered with a stall)" } else { "" },
        if gone { "went and didn't come back" } else { "never went away" },
        wait.as_secs()
    )))
}

/// The probe's SWD engine state, from its USB task (firmware main.c vendor request 0x44, G6796), with `unstick` the
/// SWD state machine reset first. Works while the probe's DAP side is stuck and another process holds the CMSIS-DAP
/// interface: it goes through the reset interface, which nothing else claims. Firmware without the request stalls
/// it; that is said as such.
pub fn probe_state(serial: Option<&str>, unstick: bool) -> Result<crate::probe_state::ProbeState, Error> {
    probe_request(serial, if unstick { crate::probe_state::UNSTICK } else { crate::probe_state::READ }, 0)
}

/// The probe-state request with any wValue and wIndex ([`crate::probe_state`])
pub fn probe_request(serial: Option<&str>, value: u16, index: u16) -> Result<crate::probe_state::ProbeState, Error> {
    let info = pick(serial)?;
    let dev = info.open().map_err(usb_err)?;
    let cfg = dev.active_configuration().map_err(usb_err)?;
    let n = cfg
        .interface_alt_settings()
        .find(|a| a.class() == 0xFF && a.subclass() == 0x00 && a.protocol() == 0x01 && a.num_endpoints() == 0)
        .map(|a| a.interface_number())
        .ok_or_else(|| Error::Transport("no reset interface on the probe (not a Dory or pico-sdk firmware?)".into()))?;
    let iface = dev.claim_interface(n).map_err(usb_err)?;
    let control = Control {
        control_type: ControlType::Vendor,
        recipient: Recipient::Device,
        request: crate::probe_state::REQUEST,
        value,
        index,
    };
    let mut buf = [0u8; 256];
    match iface.control_in_blocking(control, &mut buf, Duration::from_millis(500)) {
        Ok(k) => crate::probe_state::ProbeState::decode(&buf[..k]).map_err(Error::Transport),
        Err(nusb::transfer::TransferError::Stall) => {
            Err(Error::Transport("the probe's firmware doesn't know the probe-state request (older than dory-e-firmware)".into()))
        }
        Err(e) => Err(usb_err(e)),
    }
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
    /// The IN endpoint's reads, through a queue so that a read given up on is left pending and taken by the next
    /// read, never cancelled. G6920 (2026-11-30): on the ASMedia ASM3042 controller (behind a VIA VL817 hub), a
    /// cancelled IN read on this interface, once the Dory interface had been used, left the probe's OUT endpoint
    /// taking nothing more, for that process and sometimes the next; the Intel controller didn't show it
    inq: nusb::transfer::Queue<RequestBuffer>,
    pub found: Found,
    /// How long one bulk transfer may take before the command fails
    pub timeout: Duration,
}

/// `DORY_USB_TIMEOUT_MS`, or 5 s: longer than any one CMSIS-DAP command takes (a DAP_Transfer's WAIT retries,
/// DAP_Delay's 65 ms, DAP_SWJ_Pins' wait)
pub fn default_timeout() -> Duration {
    std::env::var("DORY_USB_TIMEOUT_MS").ok().and_then(|v| v.parse().ok()).map(Duration::from_millis).unwrap_or(Duration::from_secs(5))
}

/// `fut`'s output, or None after `d`: the future is dropped then, which cancels an nusb transfer
pub fn with_timeout<F: std::future::Future>(fut: F, d: Duration) -> Option<F::Output> {
    block_on(futures_lite::future::or(async { Some(fut.await) }, async {
        timer::sleep(d).await;
        None
    }))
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
        let iface = dev.claim_interface(n).map_err(|e| Error::ProbeBusy(format!("{e} (another program has the probe open?)")))?;
        let inq = iface.bulk_in_queue(ep_in);
        let mut p = UsbProbe { iface, ep_out, ep_in, inq, found, timeout: default_timeout() };
        if let Err(e) = p.sync() {
            // a transfer cancelled on the host can leave the endpoints' data toggles out of step, and then nothing
            // more gets through either way: CLEAR_FEATURE(ENDPOINT_HALT) on both resets the toggles, then try again
            if std::env::var_os("DORY_DEBUG").is_some() {
                eprintln!("usb: sync failed ({e}); clearing both endpoints' halt and trying again");
            }
            // a read left pending by the failed sync goes too: the pipe reset would cancel it anyway
            p.inq = p.iface.bulk_in_queue(p.ep_in);
            p.iface.clear_halt(p.ep_in).map_err(usb_err)?;
            p.iface.clear_halt(p.ep_out).map_err(usb_err)?;
            p.sync()?;
        }
        Ok(p)
    }

    /// Answers left unread by an earlier host (one killed mid-command, or a request given up on by the timeout but
    /// carried out anyway) would be read as the answers to this host's requests, every one a command late, and each
    /// run that fails on that leaves one more. So the first request is a DAP_Delay of 1 us, and everything before its
    /// answer is dropped. Returns how many stale answers there were. (Found on the bench 2026-11-29: one request at
    /// a 0 ms timeout left the probe one answer out for every later run.)
    ///
    /// Not a delay of 0: ARM's DAP.c (debugprobe's too) counts PIN_DELAY_SLOW down with `--count`, so 0 wraps to
    /// 2^32 loops and the probe answers nothing for a minute or more. That's what the first version of this did.
    /// One IN read: the one left pending by an earlier read that gave up, or a new one. None when nothing came
    /// within `d`; the read then stays pending (G6920: never cancelled)
    fn read_in(&mut self, d: Duration) -> Option<Result<Vec<u8>, nusb::transfer::TransferError>> {
        if self.inq.pending() == 0 {
            self.inq.submit(RequestBuffer::new(512));
        }
        with_timeout(self.inq.next_complete(), d).map(|c| c.into_result())
    }

    pub fn sync(&mut self) -> Result<usize, Error> {
        let mut stale = 0;
        let r = self.command(&[0x09, 0x01, 0x00])?;
        let mut last = r;
        while last.first() != Some(&0x09) {
            stale += 1;
            if stale > 64 {
                return Err(Error::Transport("the probe's CMSIS-DAP answers never came back in step (64 stale answers dropped)".into()));
            }
            let ms = self.timeout.as_millis();
            last = self
                .read_in(self.timeout)
                .ok_or_else(|| Error::Timeout(format!("no answer from the probe within {ms} ms (DORY_USB_TIMEOUT_MS)")))?
                .map_err(usb_err)?;
        }
        // a stale answer can be a DAP_Delay's too (an earlier sync's): whatever else turns up in the next 10 ms is
        // stale as well, and the last of them was this request's
        while let Some(c) = self.read_in(Duration::from_millis(10)) {
            c.map_err(usb_err)?;
            stale += 1;
            if stale > 64 {
                return Err(Error::Transport("the probe's CMSIS-DAP answers never came back in step (64 stale answers dropped)".into()));
            }
        }
        if stale > 0 && std::env::var_os("DORY_DEBUG").is_some() {
            eprintln!("usb: {stale} stale CMSIS-DAP answer(s) dropped");
        }
        Ok(stale)
    }
}

impl Transport for UsbProbe {
    fn command(&mut self, request: &[u8]) -> Result<Vec<u8>, Error> {
        // DORY_TRACE=1: every CMSIS-DAP request and response on stderr
        let trace = std::env::var_os("DORY_TRACE").is_some();
        if trace {
            eprintln!("> {request:02x?}");
        }
        let ms = self.timeout.as_millis();
        let late = |what: &str| Error::Timeout(format!("the probe didn't take the {what} within {ms} ms (DORY_USB_TIMEOUT_MS)"));
        with_timeout(self.iface.bulk_out(self.ep_out, request.to_vec()), self.timeout)
            .ok_or_else(|| late("request"))?
            .into_result()
            .map_err(usb_err)?;
        let ms = self.timeout.as_millis();
        let r = self
            .read_in(self.timeout)
            .ok_or_else(|| Error::Timeout(format!("no answer from the probe within {ms} ms (DORY_USB_TIMEOUT_MS)")))
            .and_then(|c| c.map_err(usb_err));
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
        let iface = dev.claim_interface(n).map_err(|e| Error::ProbeBusy(format!("{e} (another program has the probe open?)")))?;
        let mut queue = iface.bulk_in_queue(ep_in);
        for _ in 0..IN_FLIGHT {
            queue.submit(RequestBuffer::new(IN_SIZE));
        }
        Ok(DoryIface { iface, ep_out, queue, rx: vec![], found })
    }

}

impl crate::link::Link for DoryIface {
    fn serial(&self) -> Option<String> {
        self.found.serial.clone()
    }

    fn send(&mut self, payload: &[u8]) -> Result<(), Error> {
        let mut f = (payload.len() as u16).to_le_bytes().to_vec();
        f.extend_from_slice(payload);
        with_timeout(self.iface.bulk_out(self.ep_out, f), default_timeout())
            .ok_or_else(|| Error::Timeout("the probe didn't take a frame on the Dory interface (DORY_USB_TIMEOUT_MS)".into()))?
            .into_result()
            .map_err(usb_err)?;
        Ok(())
    }

    /// The next frame from the probe, waiting at most `timeout`
    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, Error> {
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
            let left = timeout.checked_sub(start.elapsed()).ok_or_else(|| Error::Timeout("timed out waiting for the Dory interface".into()))?;
            let queue = &mut self.queue;
            match with_timeout(queue.next_complete(), left) {
                Some(c) => {
                    let data = c.into_result().map_err(usb_err)?;
                    self.rx.extend_from_slice(&data);
                    self.queue.submit(RequestBuffer::reuse(data, IN_SIZE));
                }
                None => return Err(Error::Timeout("timed out waiting for the Dory interface".into())),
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

/// One timer thread for every timeout: a sleep registers its deadline and waker, the thread wakes it when the
/// deadline passes. (Before, each sleep spawned a thread of its own, which every bulk call would have paid for.)
pub mod timer {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    use std::sync::{Condvar, Mutex, OnceLock};
    use std::task::{Poll, Waker};
    use std::time::{Duration, Instant};

    struct Entry(Instant, u64, Waker);
    impl PartialEq for Entry {
        fn eq(&self, o: &Self) -> bool {
            (self.0, self.1) == (o.0, o.1)
        }
    }
    impl Eq for Entry {}
    impl PartialOrd for Entry {
        fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for Entry {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering {
            (self.0, self.1).cmp(&(o.0, o.1))
        }
    }

    struct Timer {
        heap: Mutex<(BinaryHeap<Reverse<Entry>>, u64)>,
        cv: Condvar,
    }

    fn timer() -> &'static Timer {
        static T: OnceLock<&'static Timer> = OnceLock::new();
        T.get_or_init(|| {
            let t: &'static Timer = Box::leak(Box::new(Timer { heap: Mutex::new((BinaryHeap::new(), 0)), cv: Condvar::new() }));
            std::thread::Builder::new()
                .name("dory-timer".into())
                .spawn(move || {
                    let mut g = t.heap.lock().unwrap();
                    loop {
                        let now = Instant::now();
                        while g.0.peek().is_some_and(|e| e.0 .0 <= now) {
                            g.0.pop().unwrap().0 .2.wake();
                        }
                        g = match g.0.peek().map(|e| e.0 .0) {
                            Some(at) => t.cv.wait_timeout(g, at - now).unwrap().0,
                            None => t.cv.wait(g).unwrap(),
                        };
                    }
                })
                .expect("timer thread");
            t
        })
    }

    /// Ready once `d` has passed, under any executor (futures_lite's block_on here). A sleep that is dropped
    /// early leaves its entry until the deadline, when waking it does nothing.
    pub async fn sleep(d: Duration) {
        let at = Instant::now() + d;
        let mut registered = false;
        std::future::poll_fn(|cx| {
            if Instant::now() >= at {
                return Poll::Ready(());
            }
            if !registered {
                let t = timer();
                let mut g = t.heap.lock().unwrap();
                g.1 += 1;
                let id = g.1;
                let earliest = g.0.peek().is_none_or(|e| at < e.0 .0);
                g.0.push(Reverse(Entry(at, id, cx.waker().clone())));
                if earliest {
                    t.cv.notify_one();
                }
                registered = true;
            }
            Poll::Pending
        })
        .await
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use futures_lite::future::block_on;

        #[test]
        fn sleeps_about_as_long_as_asked() {
            let t = Instant::now();
            block_on(sleep(Duration::from_millis(30)));
            let e = t.elapsed();
            assert!(e >= Duration::from_millis(30) && e < Duration::from_millis(500), "{e:?}");
        }

        #[test]
        fn a_short_sleep_after_a_long_one_is_not_held_up() {
            // the long one registers first; the thread must wake for the shorter deadline pushed after it
            let _long = std::thread::spawn(|| block_on(sleep(Duration::from_secs(3))));
            std::thread::sleep(Duration::from_millis(20));
            let t = Instant::now();
            block_on(sleep(Duration::from_millis(20)));
            assert!(t.elapsed() < Duration::from_millis(1000), "{:?}", t.elapsed());
        }

        #[test]
        fn the_timeout_wins_over_a_future_that_never_ends() {
            let t = Instant::now();
            assert!(crate::usb::with_timeout(std::future::pending::<()>(), Duration::from_millis(40)).is_none());
            assert!(t.elapsed() < Duration::from_millis(1000));
            assert_eq!(crate::usb::with_timeout(async { 7 }, Duration::from_secs(5)), Some(7));
        }
    }
}
