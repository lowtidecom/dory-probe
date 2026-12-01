//! A simulated CMSIS-DAP probe and target, for tests and for `dory scan --fake`: a JTAG chain of
//! TAPs run through the IEEE 1149.1 state machine bit by bit, and an ADIv5 DP with APs over SWD.
//! It refuses any request longer than the 64-byte packet a Dory takes, so batching is tested too.

use crate::dap::*;

#[derive(Debug, Clone)]
pub struct FakeTap {
    pub ir_len: usize,
    /// The Capture-IR value; 1149.1 needs its two LSBs to be 0b01.
    pub ir_capture: u64,
    /// None: the TAP has no IDCODE and resets to BYPASS.
    pub idcode: Option<u32>,
    pub idcode_opcode: u64,
}

#[derive(Debug, Clone)]
pub struct FakeDp {
    pub dpidr: u32,
    /// (AP index, IDR)
    pub aps: Vec<(u8, u32)>,
    /// false: power-up requests are never acknowledged.
    pub powers_up: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TapState {
    Reset,
    Idle,
    SelectDr,
    CaptureDr,
    ShiftDr,
    Exit1Dr,
    PauseDr,
    Exit2Dr,
    UpdateDr,
    SelectIr,
    CaptureIr,
    ShiftIr,
    Exit1Ir,
    PauseIr,
    Exit2Ir,
    UpdateIr,
}

impl TapState {
    pub(crate) fn next(self, tms: bool) -> TapState {
        use TapState::*;
        match (self, tms) {
            (Reset, true) => Reset,
            (Reset, false) => Idle,
            (Idle, true) => SelectDr,
            (Idle, false) => Idle,
            (SelectDr, true) => SelectIr,
            (SelectDr, false) => CaptureDr,
            (CaptureDr, true) => Exit1Dr,
            (CaptureDr, false) => ShiftDr,
            (ShiftDr, true) => Exit1Dr,
            (ShiftDr, false) => ShiftDr,
            (Exit1Dr, true) => UpdateDr,
            (Exit1Dr, false) => PauseDr,
            (PauseDr, true) => Exit2Dr,
            (PauseDr, false) => PauseDr,
            (Exit2Dr, true) => UpdateDr,
            (Exit2Dr, false) => ShiftDr,
            (UpdateDr, true) => SelectDr,
            (UpdateDr, false) => Idle,
            (SelectIr, true) => Reset,
            (SelectIr, false) => CaptureIr,
            (CaptureIr, true) => Exit1Ir,
            (CaptureIr, false) => ShiftIr,
            (ShiftIr, true) => Exit1Ir,
            (ShiftIr, false) => ShiftIr,
            (Exit1Ir, true) => UpdateIr,
            (Exit1Ir, false) => PauseIr,
            (PauseIr, true) => Exit2Ir,
            (PauseIr, false) => PauseIr,
            (Exit2Ir, true) => UpdateIr,
            (Exit2Ir, false) => ShiftIr,
            (UpdateIr, true) => SelectDr,
            (UpdateIr, false) => Idle,
        }
    }
}

pub struct FakeProbe {
    pub product: String,
    pub serial: String,
    pub caps: u8,
    pub chain: Vec<FakeTap>,
    pub dp: Option<FakeDp>,
    port: u8,
    state: TapState,
    ir: Vec<u64>,
    regs: Vec<Vec<bool>>,
    select: u32,
    ctrl_stat: u32,
    /// Every request seen, for tests.
    pub log: Vec<Vec<u8>>,
    /// The last DAP_SWJ_Clock asked, in Hz
    pub hz: u32,
    /// TDO stuck at a level (an open or shorted wire), for the speed finder's tests
    pub stuck_tdo: Option<bool>,
    /// Above this clock, every `n`th TDO bit comes back inverted: bits lost on the wire (tck.rs tests)
    pub flip_tdo_above_hz: Option<(u32, usize)>,
    tdo_n: usize,
    /// Above this clock, a DAP_Transfer read's data phase fails its parity check (ACK OK with the protocol
    /// error bit, as CMSIS-DAP reports it): the wire-error step-down's tests (dap.rs)
    pub parity_above_hz: Option<u32>,
}

impl FakeProbe {
    pub fn new(chain: Vec<FakeTap>, dp: Option<FakeDp>) -> Self {
        let n = chain.len();
        let mut p = FakeProbe {
            product: "Dory fake (CMSIS-DAP)".into(),
            serial: "FAKE0001".into(),
            caps: 0x03,
            chain,
            dp,
            port: 0,
            state: TapState::Reset,
            ir: vec![0; n],
            regs: vec![vec![]; n],
            select: 0,
            ctrl_stat: 0,
            log: vec![],
            hz: 1_000_000,
            stuck_tdo: None,
            flip_tdo_above_hz: None,
            tdo_n: 0,
            parity_above_hz: None,
        };
        p.tap_reset();
        p
    }

    /// An STM32F4-like chain and DP: a boundary-scan TAP (IR 5) and an Arm JTAG-DP (IR 4), with
    /// the DP nearest TDO, and one AHB-AP. The IDCODEs are for illustration, not a claim about
    /// any part.
    pub fn stm32f4_like() -> Self {
        FakeProbe::new(
            vec![
                FakeTap { ir_len: 4, ir_capture: 0b0001, idcode: Some(0x4BA0_0477), idcode_opcode: 0b1110 },
                FakeTap { ir_len: 5, ir_capture: 0b00001, idcode: Some(0x0641_9041), idcode_opcode: 0b00001 },
            ],
            Some(FakeDp { dpidr: 0x2BA0_1477, aps: vec![(0, 0x2477_0011)], powers_up: true }),
        )
    }

    /// The port connected: 0 none, 1 SWD, 2 JTAG
    pub fn port(&self) -> u8 {
        self.port
    }

    fn tap_reset(&mut self) {
        for (k, t) in self.chain.iter().enumerate() {
            self.ir[k] = if t.idcode.is_some() { t.idcode_opcode } else { (1u64 << t.ir_len) - 1 };
        }
    }

    fn bits(v: u64, n: usize) -> Vec<bool> {
        (0..n).map(|k| v >> k & 1 != 0).collect()
    }

    fn tck(&mut self, tms: bool, tdi: bool) -> bool {
        let t = self.tck_chain(tms, tdi);
        if let Some(l) = self.stuck_tdo {
            return l;
        }
        match self.flip_tdo_above_hz {
            Some((hz, n)) if self.hz > hz => {
                self.tdo_n += 1;
                if self.tdo_n.is_multiple_of(n) { !t } else { t }
            }
            _ => t,
        }
    }

    fn tck_chain(&mut self, tms: bool, tdi: bool) -> bool {
        use TapState::*;
        let n = self.chain.len();
        let mut tdo = true; // TDO is high-impedance outside Shift, and Dory pulls it up
        match self.state {
            CaptureDr => {
                for k in 0..n {
                    let t = &self.chain[k];
                    self.regs[k] = match (t.idcode, self.ir[k] == t.idcode_opcode) {
                        (Some(id), true) => Self::bits(id as u64, 32),
                        _ => vec![false],
                    };
                }
            }
            CaptureIr => {
                for k in 0..n {
                    self.regs[k] = Self::bits(self.chain[k].ir_capture, self.chain[k].ir_len);
                }
            }
            ShiftDr | ShiftIr => {
                if n == 0 {
                    tdo = tdi;
                } else {
                    let lsbs: Vec<bool> = self.regs.iter().map(|r| r.first().copied().unwrap_or(true)).collect();
                    tdo = lsbs[0];
                    for k in 0..n {
                        let input = if k == n - 1 { tdi } else { lsbs[k + 1] };
                        let r = &mut self.regs[k];
                        if !r.is_empty() {
                            r.remove(0);
                        }
                        r.push(input);
                    }
                }
            }
            _ => {}
        }
        self.state = self.state.next(tms);
        match self.state {
            Reset => self.tap_reset(),
            UpdateIr => {
                for k in 0..n {
                    self.ir[k] = self.regs[k].iter().enumerate().fold(0, |w, (i, &b)| if b { w | 1 << i } else { w });
                }
            }
            _ => {}
        }
        tdo
    }

    fn transfer(&mut self, req: &[u8]) -> Vec<u8> {
        let count = req[2] as usize;
        let mut i = 3;
        let mut data = vec![];
        let mut done = 0u8;
        let mut ack = 0x01u8;
        for _ in 0..count {
            let r = req[i];
            i += 1;
            let ap = r & 1 != 0;
            let read = r & 2 != 0;
            let addr = r & 0x0C;
            let value = if !read {
                let v = u32::from_le_bytes(req[i..i + 4].try_into().unwrap());
                i += 4;
                v
            } else {
                0
            };
            let Some(dp) = self.dp.clone().filter(|_| self.port == 1) else {
                ack = 0x07;
                break;
            };
            if read && self.parity_above_hz.is_some_and(|h| self.hz > h) {
                ack = 0x09;
                break;
            }
            match (ap, read, addr) {
                (false, true, 0x0) => data.extend(dp.dpidr.to_le_bytes()),
                (false, false, 0x0) => {}
                (false, false, 0x4) => {
                    self.ctrl_stat = value;
                }
                (false, true, 0x4) => {
                    let mut cs = self.ctrl_stat;
                    if dp.powers_up {
                        if cs & (1 << 28) != 0 {
                            cs |= 1 << 29;
                        }
                        if cs & (1 << 30) != 0 {
                            cs |= 1 << 31;
                        }
                    }
                    data.extend(cs.to_le_bytes());
                }
                (false, false, 0x8) => self.select = value,
                (true, true, 0xC) => {
                    let apsel = (self.select >> 24) as u8;
                    let bank = (self.select >> 4) & 0xF;
                    let idr = if bank == 0xF { dp.aps.iter().find(|a| a.0 == apsel).map(|a| a.1).unwrap_or(0) } else { 0 };
                    data.extend(idr.to_le_bytes());
                }
                (true, true, _) => data.extend(0u32.to_le_bytes()),
                _ => {}
            }
            done += 1;
        }
        let mut out = vec![ID_TRANSFER, done, ack];
        out.extend(data);
        out
    }
}

impl Transport for FakeProbe {
    fn command(&mut self, req: &[u8]) -> Result<Vec<u8>, Error> {
        self.log.push(req.to_vec());
        if req.len() > 64 {
            return Err(Error::Transport(format!("request of {} bytes, the packet is 64", req.len())));
        }
        let id = req[0];
        let s = |v: &str| {
            let mut out = vec![ID_INFO, v.len() as u8 + 1];
            out.extend(v.as_bytes());
            out.push(0);
            out
        };
        Ok(match id {
            ID_INFO => match req[1] {
                info::VENDOR => s("Dulse"),
                info::PRODUCT => s(&self.product.clone()),
                info::SERIAL => s(&self.serial.clone()),
                info::FIRMWARE_VERSION => s("fake"),
                info::PROTOCOL_VERSION => s("2.1.0"),
                info::CAPABILITIES => vec![ID_INFO, 1, self.caps],
                info::PACKET_SIZE => vec![ID_INFO, 2, 64, 0],
                info::PACKET_COUNT => vec![ID_INFO, 1, 8],
                _ => vec![ID_INFO, 0],
            },
            ID_CONNECT => {
                let want = if req[1] == 0 { 1 } else { req[1] };
                let ok = (want == 1 && self.caps & 1 != 0) || (want == 2 && self.caps & 2 != 0);
                self.port = if ok { want } else { 0 };
                vec![ID_CONNECT, self.port]
            }
            ID_DISCONNECT => {
                self.port = 0;
                vec![ID_DISCONNECT, DAP_OK]
            }
            ID_SWJ_CLOCK => {
                self.hz = u32::from_le_bytes([req[1], req[2], req[3], req[4]]);
                vec![id, DAP_OK]
            }
            ID_TRANSFER_CONFIGURE | ID_JTAG_CONFIGURE => vec![id, DAP_OK],
            ID_SWJ_SEQUENCE => {
                let bits = if req[1] == 0 { 256 } else { req[1] as usize };
                if self.port == 2 {
                    for k in 0..bits {
                        let tms = req[2 + k / 8] >> (k % 8) & 1 != 0;
                        self.tck(tms, true);
                    }
                }
                vec![ID_SWJ_SEQUENCE, DAP_OK]
            }
            ID_JTAG_SEQUENCE => {
                if self.port != 2 {
                    return Ok(vec![ID_JTAG_SEQUENCE, DAP_ERROR]);
                }
                let n = req[1] as usize;
                let mut i = 2;
                let mut out = vec![ID_JTAG_SEQUENCE, DAP_OK];
                for _ in 0..n {
                    let info = req[i];
                    i += 1;
                    let tck = if info & 0x3F == 0 { 64 } else { (info & 0x3F) as usize };
                    let tms = info & 0x40 != 0;
                    let capture = info & 0x80 != 0;
                    let nbytes = tck.div_ceil(8);
                    let tdi = &req[i..i + nbytes].to_vec();
                    i += nbytes;
                    let mut cap = vec![0u8; nbytes];
                    for k in 0..tck {
                        let bit = tdi[k / 8] >> (k % 8) & 1 != 0;
                        if self.tck(tms, bit) {
                            cap[k / 8] |= 1 << (k % 8);
                        }
                    }
                    if capture {
                        out.extend(cap);
                    }
                }
                out
            }
            ID_TRANSFER => self.transfer(req),
            _ => vec![0xFF],
        })
    }
}
