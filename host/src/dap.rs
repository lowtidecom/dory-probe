//! CMSIS-DAP commands, as bytes (Arm CMSIS-DAP v2 command reference). The probe is reached through
//! a [`Transport`], which sends one command and returns its response; [`Dap`] builds the commands
//! and checks the responses. Nothing here knows about any CPU.

use std::fmt;

/// One CMSIS-DAP command out, one response back. USB, or the fake probe in tests.
pub trait Transport {
    fn command(&mut self, request: &[u8]) -> Result<Vec<u8>, Error>;
}

impl<T: Transport + ?Sized> Transport for Box<T> {
    fn command(&mut self, request: &[u8]) -> Result<Vec<u8>, Error> {
        (**self).command(request)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The transport failed (USB, or no probe).
    Transport(String),
    /// The probe answered with a different command ID, or too few bytes.
    Malformed { command: u8, response: Vec<u8> },
    /// The probe answered DAP_ERROR (0xFF) for a command that has a status byte.
    Status { command: u8 },
    /// A DAP_Transfer stopped early: how many of the requests ran, and the last ACK.
    Transfer { done: u8, ack: Ack },
    /// The probe doesn't support what was asked (e.g. JTAG on an SWD-only probe).
    Unsupported(String),
    /// Wire errors (parity, a garbled ACK) went on after the clock was halved twice (Dap::transfer)
    Wire(String),
    /// No probe attached, or not the one asked for, or several and none picked
    NoProbe(String),
    /// The probe is there but another program holds its interface
    ProbeBusy(String),
    /// The probe or the target didn't answer in time
    Timeout(String),
    /// Refused before anything was sent: a guarded area, or a pin the board's policy doesn't allow driving
    Refused(String),
    /// The target took the access and refused it (an e200 load or store pre-empted by an exception)
    Fault(String),
    /// The probe's firmware speaks another op table than this host (link.rs OPS): reflash it
    Firmware(String),
}

impl Error {
    /// The `kind` an agent branches on (dulse-design docs/148 §148.2): one of a fixed list
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NoProbe(_) => "no_probe",
            Error::ProbeBusy(_) => "probe_busy",
            Error::Timeout(_) => "timeout",
            Error::Unsupported(_) => "unsupported",
            Error::Refused(_) => "refused_by_policy",
            Error::Fault(_) => "target_fault",
            Error::Firmware(_) => "firmware_mismatch",
            // FAULT: the target answered and refused the access; no ACK at all: nothing there
            Error::Transfer { ack, .. } if ack.0 & 0x0F == 0x04 => "target_fault",
            Error::Transfer { ack, .. } if ack.0 & 0x0F == 0x07 => "no_target",
            Error::Transfer { ack, .. } if ack.0 & 0x0F == 0x02 => "timeout",
            Error::Transfer { .. } | Error::Wire(_) | Error::Malformed { .. } | Error::Status { .. } | Error::Transport(_) => "wire_error",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Transport(s) => write!(f, "transport: {s}"),
            Error::Malformed { command, response } => {
                write!(f, "malformed response to command {command:#04x}: {response:02x?}")
            }
            Error::Status { command } => write!(f, "probe returned DAP_ERROR for command {command:#04x}"),
            Error::Transfer { done, ack } => write!(f, "transfer stopped after {done} request(s): {ack}"),
            Error::Unsupported(s) => write!(f, "unsupported: {s}"),
            Error::Wire(s) => write!(f, "wire errors: {s}"),
            Error::NoProbe(s) | Error::ProbeBusy(s) | Error::Timeout(s) | Error::Fault(s) => write!(f, "transport: {s}"),
            Error::Refused(s) | Error::Firmware(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for Error {}

pub const ID_INFO: u8 = 0x00;
pub const ID_CONNECT: u8 = 0x02;
pub const ID_DISCONNECT: u8 = 0x03;
pub const ID_TRANSFER_CONFIGURE: u8 = 0x04;
pub const ID_TRANSFER: u8 = 0x05;
pub const ID_SWJ_PINS: u8 = 0x10;
pub const ID_SWJ_CLOCK: u8 = 0x11;
pub const ID_SWJ_SEQUENCE: u8 = 0x12;
pub const ID_JTAG_SEQUENCE: u8 = 0x14;
pub const ID_JTAG_CONFIGURE: u8 = 0x15;
pub const ID_JTAG_IDCODE: u8 = 0x16;

pub const DAP_OK: u8 = 0x00;
pub const DAP_ERROR: u8 = 0xFF;

/// DAP_Info IDs used here.
pub mod info {
    pub const VENDOR: u8 = 0x01;
    pub const PRODUCT: u8 = 0x02;
    pub const SERIAL: u8 = 0x03;
    pub const PROTOCOL_VERSION: u8 = 0x04;
    pub const FIRMWARE_VERSION: u8 = 0x09;
    pub const CAPABILITIES: u8 = 0xF0;
    pub const PACKET_COUNT: u8 = 0xFE;
    pub const PACKET_SIZE: u8 = 0xFF;
}

/// The DAP_Info capabilities byte 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct Capabilities {
    pub swd: bool,
    pub jtag: bool,
    pub swo_uart: bool,
    pub swo_manchester: bool,
    pub atomic: bool,
    pub test_domain_timer: bool,
    pub swo_streaming: bool,
}

impl Capabilities {
    pub fn from_byte(b: u8) -> Self {
        Capabilities {
            swd: b & 0x01 != 0,
            jtag: b & 0x02 != 0,
            swo_uart: b & 0x04 != 0,
            swo_manchester: b & 0x08 != 0,
            atomic: b & 0x10 != 0,
            test_domain_timer: b & 0x20 != 0,
            swo_streaming: b & 0x40 != 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Port {
    Swd,
    Jtag,
}

/// The ACK field of a DAP_Transfer response (bits 0-2), plus its error bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ack(pub u8);

impl Ack {
    pub fn ok(self) -> bool {
        self.0 == 0x01
    }

    /// An error of the wire, not an answer of the target: a parity or protocol error (bit 3), or an ACK that
    /// is none of OK, WAIT, FAULT and "nothing answered". "Nothing answered" (0x07) counts too once the link
    /// has worked in this session (`linked`): before that it's how a scan finds no SWD target.
    pub fn wire_error(self, linked: bool) -> bool {
        self.0 & 0x08 != 0 || !matches!(self.0 & 0x07, 0x01 | 0x02 | 0x04 | 0x07) || (linked && self.0 & 0x07 == 0x07)
    }
}

/// Whether a DAP_Transfer can run again from its start without changing what it does: every access to a
/// MEM-AP's DRW (AP address 0xC) comes after a TAR write (AP 0x4) in the same batch, so an auto-increment that
/// happened before the error is undone by the TAR write. DP accesses and the other AP registers are plain
/// writes and reads. (A retried write writes the same values again.)
pub fn retry_safe(accesses: &[Access]) -> bool {
    let mut tar = false;
    for a in accesses {
        match a {
            Access::ApWrite(0x4, _) => tar = true,
            Access::ApWrite(0xC, _) | Access::ApRead(0xC) if !tar => return false,
            _ => {}
        }
    }
    true
}

/// What the step-down did in this session, for doctor and `--json`
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct WireLog {
    /// Transfers that ended in a wire error (each retry that failed counts again)
    pub errors: u32,
    /// Each step down: (Hz before, Hz after)
    pub steps: Vec<(u32, u32)>,
    /// The last wire error's ACK, as text
    pub last: Option<String>,
    /// The clock went below [`WIRE_SLOW_HZ`] and the user was told the link is slow
    pub slow: bool,
}

/// Where a step-down is noted so the next `--khz auto` starts from it (tck_cache.rs reads it)
#[derive(Debug, Clone)]
pub struct StepNote {
    pub serial: String,
    pub kind: u8,
    pub id: String,
}

impl fmt::Display for Ack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.0 & 0x07 {
            0x01 => "OK",
            0x02 => "WAIT",
            0x04 => "FAULT",
            0x07 => "no ACK",
            _ => "unknown ACK",
        };
        write!(f, "{what} ({:#04x})", self.0)?;
        if self.0 & 0x08 != 0 {
            write!(f, ", protocol error")?;
        }
        if self.0 & 0x10 != 0 {
            write!(f, ", value mismatch")?;
        }
        Ok(())
    }
}

/// A DP or AP register access for DAP_Transfer. `addr` is the register's byte address (0x0, 0x4,
/// 0x8 or 0xC); only bits 3:2 go on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    DpRead(u8),
    DpWrite(u8, u32),
    ApRead(u8),
    ApWrite(u8, u32),
}

impl Access {
    /// The DAP_Transfer request byte: bit 0 APnDP, bit 1 RnW, bits 3:2 A[3:2].
    pub fn request_byte(self) -> u8 {
        let (ap, read, addr) = match self {
            Access::DpRead(a) => (0, 1, a),
            Access::DpWrite(a, _) => (0, 0, a),
            Access::ApRead(a) => (1, 1, a),
            Access::ApWrite(a, _) => (1, 0, a),
        };
        ap | (read << 1) | (addr & 0x0C)
    }
}

/// CMSIS-DAP over any [`Transport`].
pub struct Dap<T: Transport> {
    pub transport: T,
    /// The last DAP_SWJ_Clock asked, in Hz (0: not set by this host). The clock run is at or below it.
    pub hz: u32,
    /// Halve the clock and retry on a wire error (on by default; the speed sweeps turn it off, because there
    /// the errors are the measurement)
    pub wire_retry: bool,
    pub wire: WireLog,
    /// Where to note a step-down for the TCK cache (set by `--khz auto`)
    pub step_note: Option<StepNote>,
    port: Option<Port>,
    /// A transfer has gone through whole in this session
    linked: bool,
}

/// The lowest clock a step-down goes to (the owner, 2026-11-30: 100 kHz is fine, if slow)
pub const WIRE_FLOOR_HZ: u32 = 100_000;
/// Below this a step-down says plainly that the link is slow
pub const WIRE_SLOW_HZ: u32 = 1_000_000;

impl<T: Transport> Dap<T> {
    pub fn new(transport: T) -> Self {
        Dap { transport, hz: 0, wire_retry: true, wire: WireLog::default(), step_note: None, port: None, linked: false }
    }

    fn run(&mut self, request: &[u8], min_len: usize) -> Result<Vec<u8>, Error> {
        let r = self.transport.command(request)?;
        if r.len() < min_len || r[0] != request[0] {
            return Err(Error::Malformed { command: request[0], response: r });
        }
        Ok(r)
    }

    fn run_status(&mut self, request: &[u8]) -> Result<Vec<u8>, Error> {
        let r = self.run(request, 2)?;
        if r[1] != DAP_OK {
            return Err(Error::Status { command: request[0] });
        }
        Ok(r)
    }

    /// DAP_Info: the raw bytes of one item.
    pub fn info(&mut self, id: u8) -> Result<Vec<u8>, Error> {
        let r = self.run(&[ID_INFO, id], 2)?;
        let n = r[1] as usize;
        if r.len() < 2 + n {
            return Err(Error::Malformed { command: ID_INFO, response: r });
        }
        Ok(r[2..2 + n].to_vec())
    }

    /// DAP_Info as a string (vendor, product, serial, versions), without the trailing NUL.
    pub fn info_string(&mut self, id: u8) -> Result<String, Error> {
        let b = self.info(id)?;
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        Ok(String::from_utf8_lossy(&b[..end]).into_owned())
    }

    pub fn capabilities(&mut self) -> Result<Capabilities, Error> {
        let b = self.info(info::CAPABILITIES)?;
        Ok(Capabilities::from_byte(b.first().copied().unwrap_or(0)))
    }

    pub fn connect(&mut self, port: Port) -> Result<(), Error> {
        let want = match port {
            Port::Swd => 1,
            Port::Jtag => 2,
        };
        let r = self.run(&[ID_CONNECT, want], 2)?;
        if r[1] != want {
            return Err(Error::Unsupported(format!("probe would not connect {port:?} (answered port {})", r[1])));
        }
        self.port = Some(port);
        self.linked = false;
        Ok(())
    }

    pub fn disconnect(&mut self) -> Result<(), Error> {
        self.run_status(&[ID_DISCONNECT]).map(|_| ())
    }

    pub fn swj_clock(&mut self, hz: u32) -> Result<(), Error> {
        let mut req = vec![ID_SWJ_CLOCK];
        req.extend_from_slice(&hz.to_le_bytes());
        self.run_status(&req)?;
        self.hz = hz;
        Ok(())
    }

    /// DAP_TransferConfigure: idle cycles, WAIT retries, match retries.
    pub fn transfer_configure(&mut self, idle: u8, wait_retry: u16, match_retry: u16) -> Result<(), Error> {
        let mut req = vec![ID_TRANSFER_CONFIGURE, idle];
        req.extend_from_slice(&wait_retry.to_le_bytes());
        req.extend_from_slice(&match_retry.to_le_bytes());
        self.run_status(&req).map(|_| ())
    }

    /// DAP_SWJ_Pins: drive the pins in `select` to their bits in `output` (bit 0 SWCLK/TCK, 1 SWDIO/TMS,
    /// 2 TDI, 3 TDO, 5 nTRST, 7 nRESET), wait up to `wait_us` for them to read back, and return the pin
    /// levels read after.
    pub fn swj_pins(&mut self, output: u8, select: u8, wait_us: u32) -> Result<u8, Error> {
        let mut req = vec![ID_SWJ_PINS, output, select];
        req.extend_from_slice(&wait_us.to_le_bytes());
        Ok(self.run(&req, 2)?[1])
    }

    /// nRESET low (`asserted`) or released (Dory drives it open drain); returns the pin's level after.
    pub fn set_reset(&mut self, asserted: bool) -> Result<bool, Error> {
        let pins = self.swj_pins(if asserted { 0 } else { 0x80 }, 0x80, 0)?;
        Ok(pins & 0x80 != 0)
    }

    /// DAP_SWJ_Sequence: `bits` bits of `data`, LSB first, on SWDIO/TMS (1..=256 bits).
    pub fn swj_sequence(&mut self, bits: usize, data: &[u8]) -> Result<(), Error> {
        assert!((1..=256).contains(&bits) && data.len() * 8 >= bits);
        let mut req = vec![ID_SWJ_SEQUENCE, (bits % 256) as u8];
        req.extend_from_slice(&data[..bits.div_ceil(8)]);
        self.run_status(&req).map(|_| ())
    }

    /// The SWD-to-JTAG switch (ADIv5 §B5.2.1): 51 ones (a line reset), 0xE73C, then 8 ones (Test-Logic-Reset).
    /// A part whose SWJ-DP was left in SWD (by an SWD session, say) answers JTAG only after this.
    pub fn jtag_from_swd(&mut self) -> Result<(), Error> {
        self.swj_sequence(51, &[0xFF; 7])?;
        self.swj_sequence(16, &[0x3C, 0xE7])?;
        self.swj_sequence(8, &[0xFF])
    }

    /// The SWD line reset and JTAG-to-SWD switch (ADIv5 §B5.2.2): 51 ones, 0xE79E, 51 ones, then
    /// idle low.
    pub fn swd_line_reset_from_jtag(&mut self) -> Result<(), Error> {
        let ones = [0xFFu8; 7];
        self.swj_sequence(51, &ones)?;
        self.swj_sequence(16, &[0x9E, 0xE7])?;
        self.swj_sequence(51, &ones)?;
        self.swj_sequence(8, &[0x00])
    }

    /// DAP_JTAG_Sequence. Each sequence is (TCK count 1..=64, TMS, TDI bits LSB first, capture
    /// TDO). Returns the captured TDO bits, concatenated per sequence, LSB first.
    pub fn jtag_sequence(&mut self, seqs: &[JtagSeq]) -> Result<Vec<u8>, Error> {
        let req = jtag_sequence_request(seqs);
        let r = self.run_status(&req)?;
        Ok(r[2..].to_vec())
    }

    /// DAP_JTAG_Configure: the IR length of each device on the chain, TDI first.
    pub fn jtag_configure(&mut self, ir_lengths: &[u8]) -> Result<(), Error> {
        let mut req = vec![ID_JTAG_CONFIGURE, ir_lengths.len() as u8];
        req.extend_from_slice(ir_lengths);
        self.run_status(&req).map(|_| ())
    }

    /// DAP_Transfer on DAP index 0. Returns the value of each read, in order.
    ///
    /// On a wire error ([`Ack::wire_error`]: parity, a garbled ACK; not the target's WAIT or FAULT) the clock is
    /// halved, the line resynced, and the transfer run again if [`retry_safe`], halving again on each error down
    /// to [`WIRE_FLOOR_HZ`]; clean, the session carries on at the lower clock (a line on stderr says so, a plain
    /// warning below [`WIRE_SLOW_HZ`], and `--khz auto`'s record is lowered to it). Errors at the floor end in
    /// [`Error::Wire`]. Off with `wire_retry` false, or when this host never set the clock.
    pub fn transfer(&mut self, accesses: &[Access]) -> Result<Vec<u32>, Error> {
        let mut r = self.transfer_once(accesses);
        let mut halvings = 0u32;
        loop {
            let ack = match &r {
                Err(Error::Transfer { ack, .. }) if self.wire_retry && self.hz > 0 && ack.wire_error(self.linked) => *ack,
                _ => break,
            };
            self.wire.errors += 1;
            self.wire.last = Some(ack.to_string());
            let from = self.hz;
            if from <= WIRE_FLOOR_HZ {
                return Err(Error::Wire(format!(
                    "{ack} at {}, the lowest clock tried, after {halvings} step(s) down: the link fails even there. \
                     Check the wiring, ground and the target's power (`dory doctor`)",
                    show_hz(from)
                )));
            }
            halvings += 1;
            let to = (from / 2).max(WIRE_FLOOR_HZ);
            self.swj_clock(to)?;
            self.wire.steps.push((from, to));
            if let Some(n) = &self.step_note {
                crate::tck_cache::note_step(n, to / 1000);
            }
            let safe = retry_safe(accesses);
            crate::cli::emit(true, &format!(
                "dory: wire error at {} ({ack}): clock halved to {}{}",
                show_hz(from),
                show_hz(to),
                if safe { ", transfer retried" } else { "; this transfer can't be retried (DRW without its TAR write)" }
            ));
            if to < WIRE_SLOW_HZ && !self.wire.slow {
                self.wire.slow = true;
                crate::cli::emit(true, &format!(
                    "dory: warning: the debug link is slow now, {}, after wire errors at every faster clock tried. \
                     Everything still works, more slowly. Look at the wiring (length, ground, a loose lead), or run \
                     `dory doctor` to see where the errors start.",
                    show_hz(to)
                ));
            }
            self.resync()?;
            if !safe {
                return r;
            }
            r = self.transfer_once(accesses);
        }
        if r.is_ok() {
            self.linked = true;
        }
        r
    }

    /// After a wire error: SWD gets its port set up again (DAP_Disconnect, DAP_Connect: the probe's pins and
    /// state machine from scratch), a line reset and a DPIDR read (the protocol's way back into step); both
    /// ports clear the sticky error flags through ABORT. Errors here are the retry's to find. (G6796: on the
    /// F429's Dory, after a read at 37.5 MHz failed with ACK 0x00, a line reset sent straight away hung the
    /// probe's CMSIS-DAP side until a reboot, at 20 MHz and at 1 MHz alike.)
    fn resync(&mut self) -> Result<(), Error> {
        if self.port == Some(Port::Swd) {
            let hz = self.hz;
            let _ = self.disconnect();
            self.connect(Port::Swd)?;
            self.linked = true;
            self.swj_clock(hz)?;
            self.swj_sequence(51, &[0xFF; 7])?;
            self.swj_sequence(8, &[0x00])?;
            let _ = self.transfer_once(&[Access::DpRead(0x0)]);
        }
        let _ = self.transfer_once(&[Access::DpWrite(0x0, 0x1E)]);
        Ok(())
    }

    fn transfer_once(&mut self, accesses: &[Access]) -> Result<Vec<u32>, Error> {
        let mut req = vec![ID_TRANSFER, 0, accesses.len() as u8];
        for a in accesses {
            req.push(a.request_byte());
            if let Access::DpWrite(_, v) | Access::ApWrite(_, v) = a {
                req.extend_from_slice(&v.to_le_bytes());
            }
        }
        let r = self.run(&req, 3)?;
        let done = r[1];
        let ack = Ack(r[2]);
        if done as usize != accesses.len() || !ack.ok() {
            return Err(Error::Transfer { done, ack });
        }
        let reads = accesses.iter().filter(|a| matches!(a, Access::DpRead(_) | Access::ApRead(_))).count();
        if r.len() < 3 + 4 * reads {
            return Err(Error::Malformed { command: ID_TRANSFER, response: r });
        }
        Ok((0..reads).map(|i| u32::from_le_bytes(r[3 + 4 * i..7 + 4 * i].try_into().unwrap())).collect())
    }
}

fn show_hz(hz: u32) -> String {
    if hz >= 1_000_000 { format!("{:.3} MHz", hz as f64 / 1e6) } else { format!("{} kHz", hz / 1000) }
}

/// The DAP_JTAG_Sequence request for `seqs` (each 1..=64 TCKs)
pub fn jtag_sequence_request(seqs: &[JtagSeq]) -> Vec<u8> {
    let mut req = vec![ID_JTAG_SEQUENCE, seqs.len() as u8];
    for s in seqs {
        assert!((1..=64).contains(&s.tck));
        let info = (s.tck % 64) | if s.tms { 0x40 } else { 0 } | if s.capture { 0x80 } else { 0 };
        req.push(info);
        let n = (s.tck as usize).div_ceil(8);
        req.extend_from_slice(&s.tdi.to_le_bytes()[..n]);
    }
    req
}

/// One DAP_JTAG_Sequence entry: up to 64 TCK cycles with TMS held, TDI from `tdi` LSB first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JtagSeq {
    pub tck: u8,
    pub tms: bool,
    pub tdi: u64,
    pub capture: bool,
}

impl JtagSeq {
    pub fn tms(tck: u8, tms: bool) -> Self {
        JtagSeq { tck, tms, tdi: u64::MAX, capture: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_request_bytes() {
        // DP read DPIDR (A=0x0): RnW only. AP read IDR at 0xFC: APnDP, RnW, A[3:2]=0b11.
        assert_eq!(Access::DpRead(0x0).request_byte(), 0x02);
        assert_eq!(Access::DpWrite(0x8, 0).request_byte(), 0x08);
        assert_eq!(Access::ApRead(0xC).request_byte(), 0x0F);
        assert_eq!(Access::ApWrite(0x4, 0).request_byte(), 0x05);
    }

    #[test]
    fn capabilities_byte() {
        let c = Capabilities::from_byte(0x03);
        assert!(c.swd && c.jtag && !c.swo_uart);
        assert!(!Capabilities::from_byte(0x01).jtag);
    }

    #[test]
    fn ack_display() {
        assert_eq!(Ack(0x01).to_string(), "OK (0x01)");
        assert_eq!(Ack(0x0A).to_string(), "WAIT (0x0a), protocol error");
    }

    use crate::fake::FakeProbe;

    fn swd_fake(parity_above: u32) -> Dap<FakeProbe> {
        let mut f = FakeProbe::stm32f4_like();
        f.parity_above_hz = Some(parity_above);
        let mut d = Dap::new(f);
        d.connect(Port::Swd).unwrap();
        d
    }

    #[test]
    fn what_counts_as_a_wire_error() {
        assert!(Ack(0x09).wire_error(false), "parity");
        assert!(Ack(0x03).wire_error(false), "an ACK that isn't one");
        assert!(!Ack(0x02).wire_error(true) && !Ack(0x04).wire_error(true), "WAIT and FAULT are the target's");
        assert!(!Ack(0x07).wire_error(false), "nothing answering, before the link worked: a scan finding no SWD target");
        assert!(Ack(0x07).wire_error(true), "nothing answering after it worked");
        assert!(!Ack(0x11).wire_error(true), "a value mismatch is the target's");
    }

    #[test]
    fn retry_safe_needs_the_tar_write_before_drw() {
        assert!(retry_safe(&[Access::DpRead(0), Access::DpWrite(0x8, 0)]));
        assert!(retry_safe(&[Access::ApWrite(0x4, 0x2000_0000), Access::ApRead(0xC), Access::ApRead(0xC)]));
        assert!(!retry_safe(&[Access::ApRead(0xC)]), "DRW with auto-increment and no TAR: a retry reads the next word");
        assert!(!retry_safe(&[Access::ApRead(0xC), Access::ApWrite(0x4, 0)]));
    }

    #[test]
    fn a_parity_error_halves_the_clock_and_the_transfer_goes_through() {
        // errors above 10 MHz, asked 18.75: one halving to 9.375 MHz is clean
        let mut d = swd_fake(10_000_000);
        d.swj_clock(18_750_000).unwrap();
        let v = d.transfer(&[Access::DpRead(0x0)]).unwrap();
        assert_eq!(v, vec![0x2BA0_1477]);
        assert_eq!(d.hz, 9_375_000);
        assert_eq!(d.wire.errors, 1);
        assert_eq!(d.wire.steps, vec![(18_750_000, 9_375_000)]);
        assert!(d.wire.last.as_deref().unwrap().contains("protocol error"));
        // and it carries on at the lower clock
        d.transfer(&[Access::DpRead(0x0)]).unwrap();
        assert_eq!((d.hz, d.wire.errors), (9_375_000, 1));
    }

    #[test]
    fn it_keeps_halving_until_clean_and_says_when_the_link_is_slow() {
        // errors above 300 kHz, asked 8 MHz: 4, 2, 1, 0.5, 0.25 MHz, clean at the fifth
        let mut d = swd_fake(300_000);
        d.swj_clock(8_000_000).unwrap();
        d.transfer(&[Access::DpRead(0x0)]).unwrap();
        assert_eq!(d.hz, 250_000);
        assert_eq!(d.wire.steps.len(), 5);
        assert_eq!(d.wire.errors, 5);
        assert!(d.wire.slow, "below 1 MHz the user is told");
        // errors at 2 MHz only: no warning
        let mut d = swd_fake(2_500_000);
        d.swj_clock(4_000_000).unwrap();
        d.transfer(&[Access::DpRead(0x0)]).unwrap();
        assert_eq!((d.hz, d.wire.slow), (2_000_000, false));
    }

    #[test]
    fn errors_at_the_floor_stop_with_a_clear_error() {
        let mut d = swd_fake(50_000);
        d.swj_clock(1_000_000).unwrap();
        let e = d.transfer(&[Access::DpRead(0x0)]).unwrap_err();
        assert!(matches!(e, Error::Wire(_)), "{e}");
        assert!(e.to_string().contains("100 kHz, the lowest clock tried"), "{e}");
        // 1 MHz, 500, 250, 125, then the floor (not 62.5)
        assert_eq!(d.wire.steps.last(), Some(&(125_000, 100_000)));
        assert_eq!(d.hz, WIRE_FLOOR_HZ);
    }

    #[test]
    fn no_retry_when_off_or_when_the_batch_cant_rerun() {
        let mut d = swd_fake(1_000_000);
        d.swj_clock(8_000_000).unwrap();
        d.wire_retry = false;
        assert!(matches!(d.transfer(&[Access::DpRead(0x0)]), Err(Error::Transfer { .. })));
        assert_eq!((d.hz, d.wire.errors), (8_000_000, 0));
        // a DRW read with no TAR write in the batch: the clock steps down, the error comes back
        d.wire_retry = true;
        d.parity_free_below(4_000_001);
        assert!(matches!(d.transfer(&[Access::ApRead(0xC)]), Err(Error::Transfer { .. })));
        assert_eq!(d.hz, 4_000_000);
        // the next transfer, at the lower clock, is clean
        d.transfer(&[Access::DpRead(0x0)]).unwrap();
    }

    #[test]
    fn a_scan_finding_no_swd_target_doesnt_step_down() {
        let mut f = FakeProbe::stm32f4_like();
        f.dp = None;
        let mut d = Dap::new(f);
        d.connect(Port::Swd).unwrap();
        d.swj_clock(4_000_000).unwrap();
        assert!(matches!(d.transfer(&[Access::DpRead(0x0)]), Err(Error::Transfer { ack: Ack(0x07), .. })));
        assert_eq!((d.hz, d.wire.errors), (4_000_000, 0));
    }

    impl Dap<FakeProbe> {
        fn parity_free_below(&mut self, hz: u32) {
            self.transport.parity_above_hz = Some(hz);
        }
    }
}
