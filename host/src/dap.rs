//! CMSIS-DAP commands, as bytes (Arm CMSIS-DAP v2 command reference). The probe is reached through
//! a [`Transport`], which sends one command and returns its response; [`Dap`] builds the commands
//! and checks the responses. Nothing here knows about any CPU.

use std::fmt;

/// One CMSIS-DAP command out, one response back. USB, or the fake probe in tests.
pub trait Transport {
    fn command(&mut self, request: &[u8]) -> Result<Vec<u8>, Error>;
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
}

impl<T: Transport> Dap<T> {
    pub fn new(transport: T) -> Self {
        Dap { transport, hz: 0 }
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
        let mut req = vec![ID_JTAG_SEQUENCE, seqs.len() as u8];
        for s in seqs {
            assert!((1..=64).contains(&s.tck));
            let info = (s.tck % 64) as u8 | if s.tms { 0x40 } else { 0 } | if s.capture { 0x80 } else { 0 };
            req.push(info);
            let n = (s.tck as usize).div_ceil(8);
            let mut tdi = s.tdi.to_le_bytes().to_vec();
            tdi.truncate(n);
            req.extend_from_slice(&tdi);
        }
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
    pub fn transfer(&mut self, accesses: &[Access]) -> Result<Vec<u32>, Error> {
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
}
