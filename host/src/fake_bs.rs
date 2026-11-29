//! A simulated probe for boundary scan: a JTAG chain whose TAPs each run their own IEEE 1149.1
//! state machine, one of them (or more) a boundary-scan device built from a BSDL, with pins that
//! the device's own logic (the "core"), the boundary register or something on the board drives.
//! A fake SPI NOR flash can sit on four of a device's pins.
//!
//! Like [`crate::fake`], it refuses a request over 64 bytes. It answers DAP_SWJ_Pins, and its
//! nRESET line holds one port of each device (the compliance pattern's): a device whose pattern
//! is not held runs EXTEST without taking the pins, as a part with its core still running would.
//! That is a model choice, not a claim about any part.

use crate::bscan::bsdl::{Bsdl, CellFunction, Disabled};
use crate::bscan::{ID_SWJ_PINS, PIN_NRESET};
use crate::dap::*;
use crate::fake::FakeTap;
use std::collections::{BTreeMap, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TapState {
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
    fn next(self, tms: bool) -> TapState {
        use TapState::*;
        match (self, tms) {
            (Reset, true) | (SelectIr, true) => Reset,
            (Reset, false) | (Idle, false) | (UpdateDr, false) | (UpdateIr, false) => Idle,
            (Idle, true) | (UpdateDr, true) | (UpdateIr, true) => SelectDr,
            (SelectDr, true) => SelectIr,
            (SelectDr, false) => CaptureDr,
            (CaptureDr, false) | (ShiftDr, false) | (Exit2Dr, false) => ShiftDr,
            (CaptureDr, true) | (ShiftDr, true) => Exit1Dr,
            (Exit1Dr, true) | (Exit2Dr, true) => UpdateDr,
            (Exit1Dr, false) | (PauseDr, false) => PauseDr,
            (PauseDr, true) => Exit2Dr,
            (SelectIr, false) => CaptureIr,
            (CaptureIr, false) | (ShiftIr, false) | (Exit2Ir, false) => ShiftIr,
            (CaptureIr, true) | (ShiftIr, true) => Exit1Ir,
            (Exit1Ir, true) | (Exit2Ir, true) => UpdateIr,
            (Exit1Ir, false) | (PauseIr, false) => PauseIr,
            (PauseIr, true) => Exit2Ir,
        }
    }
}

fn bits(v: u64, n: usize) -> Vec<bool> {
    (0..n).map(|k| v >> k & 1 != 0).collect()
}

fn word(b: &[bool]) -> u64 {
    b.iter().enumerate().fold(0, |w, (k, &x)| if x { w | 1 << k } else { w })
}

/// The part of a TAP every device shares: state, shift register, instruction.
#[derive(Debug, Clone)]
struct TapCore {
    state: TapState,
    reg: Vec<bool>,
    ir: u64,
}

impl TapCore {
    fn tdo(&self) -> bool {
        match self.state {
            TapState::ShiftDr | TapState::ShiftIr => self.reg.first().copied().unwrap_or(true),
            _ => true,
        }
    }

    fn shift(&mut self, tdi: bool) {
        if !self.reg.is_empty() {
            self.reg.remove(0);
        }
        self.reg.push(tdi);
    }
}

/// A TAP with IDCODE and BYPASS only, from the same description [`crate::fake`] uses.
#[derive(Debug, Clone)]
pub struct PlainTap {
    pub cfg: FakeTap,
    core: TapCore,
}

impl PlainTap {
    pub fn new(cfg: FakeTap) -> Self {
        let mut t = PlainTap { cfg, core: TapCore { state: TapState::Reset, reg: vec![], ir: 0 } };
        t.reset();
        t
    }

    fn reset(&mut self) {
        self.core.ir = if self.cfg.idcode.is_some() { self.cfg.idcode_opcode } else { (1u64 << self.cfg.ir_len) - 1 };
    }

    fn clock(&mut self, tms: bool, tdi: bool) {
        use TapState::*;
        match self.core.state {
            CaptureDr => {
                self.core.reg = match self.cfg.idcode {
                    Some(id) if self.core.ir == self.cfg.idcode_opcode => bits(id as u64, 32),
                    _ => vec![false],
                }
            }
            CaptureIr => self.core.reg = bits(self.cfg.ir_capture, self.cfg.ir_len),
            ShiftDr | ShiftIr => self.core.shift(tdi),
            _ => {}
        }
        self.core.state = self.core.state.next(tms);
        match self.core.state {
            Reset => self.reset(),
            UpdateIr => self.core.ir = word(&self.core.reg),
            _ => {}
        }
    }
}

/// What the device's instruction does to its pins and which register sits between TDI and TDO.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Bypass,
    Idcode,
    /// SAMPLE/PRELOAD: the boundary register, pins left to the core.
    Sample,
    /// EXTEST: the boundary register, pins from the update latches.
    Extest,
    /// HIGHZ: bypass, every output off.
    Highz,
    /// CLAMP: bypass, pins from the update latches.
    Clamp,
}

/// Four pins of a [`FakeBsDevice`] wired to a [`FakeSpiNor`].
#[derive(Debug, Clone)]
pub struct FlashWiring {
    pub cs: String,
    pub sck: String,
    pub mosi: String,
    pub miso: String,
}

/// A boundary-scan device built from a BSDL: the cells, the instructions and IDCODE it names.
#[derive(Debug, Clone)]
pub struct FakeBsDevice {
    pub bsdl: Bsdl,
    pub idcode: u32,
    core: TapCore,
    /// The update latches, by cell number.
    pub latches: Vec<bool>,
    /// Pins the device's own logic drives, and at what level, when the boundary register doesn't.
    pub core_drive: BTreeMap<String, bool>,
    /// The level a pin floats to when nothing drives it (default: pulled up).
    pub pulls: BTreeMap<String, bool>,
    /// Ports held from outside (the probe's nRESET), checked against the compliance pattern.
    pub held: BTreeMap<String, bool>,
    pub flash: Option<(FakeSpiNor, FlashWiring)>,
    /// Pins that two drivers drove to different levels, in order.
    pub contention: Vec<String>,
    /// Update-DRs in EXTEST, for tests.
    pub extest_updates: usize,
}

impl FakeBsDevice {
    pub fn new(bsdl: Bsdl) -> Self {
        // the IDCODE pattern with its X bits as 0
        let idcode = bsdl.idcode.map(|p| p.value as u32).unwrap_or(1);
        let n = bsdl.boundary_length;
        let mut d = FakeBsDevice {
            bsdl,
            idcode,
            core: TapCore { state: TapState::Reset, reg: vec![], ir: 0 },
            latches: vec![false; n],
            core_drive: BTreeMap::new(),
            pulls: BTreeMap::new(),
            held: BTreeMap::new(),
            flash: None,
            contention: vec![],
            extest_updates: 0,
        };
        d.reset();
        d.settle();
        d
    }

    pub fn with_flash(mut self, flash: FakeSpiNor, w: FlashWiring) -> Self {
        self.flash = Some((flash, w));
        self.settle();
        self
    }

    fn reset(&mut self) {
        self.core.ir = self
            .bsdl
            .opcode("IDCODE")
            .unwrap_or_else(|| self.bsdl.opcode("BYPASS").unwrap_or((1u64 << self.bsdl.instruction_length) - 1));
    }

    fn mode(&self) -> Mode {
        let name = self
            .bsdl
            .instructions
            .iter()
            .find(|i| i.opcodes.contains(&self.core.ir))
            .map(|i| i.name.to_ascii_uppercase())
            .unwrap_or_default();
        match name.as_str() {
            "EXTEST" => Mode::Extest,
            "SAMPLE" | "PRELOAD" => Mode::Sample,
            "IDCODE" => Mode::Idcode,
            "HIGHZ" => Mode::Highz,
            "CLAMP" => Mode::Clamp,
            _ => Mode::Bypass, // 1149.1: unused opcodes act as BYPASS
        }
    }

    /// The compliance pattern is held (or the part has none).
    pub fn compliant(&self) -> bool {
        self.bsdl.compliance.iter().all(|(p, l)| self.held.get(p) == Some(l))
    }

    /// The boundary register has the pins.
    fn bs_owns_pins(&self) -> bool {
        matches!(self.mode(), Mode::Extest | Mode::Clamp | Mode::Highz) && self.compliant()
    }

    /// What the boundary register drives on a pin, when it owns the pins: Some(Some(level)),
    /// or Some(None) for an output turned off.
    fn bs_drive(&self, pin: &str) -> Option<Option<bool>> {
        if !self.bs_owns_pins() {
            return None;
        }
        let c = self.bsdl.pin(pin);
        let o = c.output?;
        if self.mode() == Mode::Highz {
            return Some(None);
        }
        Some(match c.control {
            Some(r) if self.latches[r.cell] == r.disable => None,
            _ => Some(self.latches[o]),
        })
    }

    fn external(&self, pin: &str) -> Option<bool> {
        let (f, w) = self.flash.as_ref()?;
        if pin.eq_ignore_ascii_case(&w.miso) {
            f.miso
        } else {
            None
        }
    }

    /// A pin's level, from whatever drives it. Two drivers at different levels: the boundary
    /// register (or core) wins, and the pin goes in [`contention`](Self::contention).
    pub fn level(&self, pin: &str) -> bool {
        self.resolve(pin).0
    }

    fn resolve(&self, pin: &str) -> (bool, bool) {
        let driver = match self.bs_drive(pin) {
            Some(d) => d,
            None => self.core_drive.get(pin).copied(),
        };
        let ext = self.external(pin);
        match (driver, ext) {
            (Some(a), Some(b)) => (a, a != b),
            (Some(a), None) => (a, false),
            (None, Some(b)) => (b, false),
            (None, None) => {
                let c = self.bsdl.pin(pin);
                let weak = c.control.and_then(|r| match r.result {
                    Disabled::Weak0 | Disabled::Pull0 => Some(false),
                    Disabled::Weak1 | Disabled::Pull1 => Some(true),
                    _ => None,
                });
                (self.pulls.get(pin).copied().or(weak).unwrap_or(true), false)
            }
        }
    }

    /// Lets the board react to the pins: the flash sees its inputs, then its output settles.
    pub fn settle(&mut self) {
        if let Some((_, w)) = &self.flash {
            let (cs, sck, mosi) = (self.level(&w.cs.clone()), self.level(&w.sck.clone()), self.level(&w.mosi.clone()));
            self.flash.as_mut().unwrap().0.pins(cs, sck, mosi);
        }
        for p in self.bsdl.scanned_ports() {
            if self.resolve(&p).1 && self.contention.last() != Some(&p) {
                self.contention.push(p);
            }
        }
    }

    /// The core drives a pin (or lets go of it), as a GPIO write through SWD would.
    pub fn core_set(&mut self, pin: &str, level: Option<bool>) {
        match level {
            Some(l) => self.core_drive.insert(pin.to_string(), l),
            None => self.core_drive.remove(pin),
        };
        self.settle();
    }

    fn capture_bsr(&self) -> Vec<bool> {
        self.bsdl
            .cells
            .iter()
            .map(|c| match (&c.function, &c.port) {
                (f, Some(p)) if f.observes_pin() => self.level(p),
                // an output cell's parallel input is the core's data, and a control cell's the
                // core's output enable
                (CellFunction::Output2 | CellFunction::Output3, Some(p)) => self.core_drive.get(p).copied().unwrap_or(false),
                (f, None) if f.is_control() => {
                    let driving = self
                        .bsdl
                        .cells
                        .iter()
                        .filter(|o| o.control.is_some_and(|r| r.cell == c.num))
                        .any(|o| o.port.as_ref().is_some_and(|p| self.core_drive.contains_key(p)));
                    let disable = self.bsdl.cells.iter().find_map(|o| o.control.filter(|r| r.cell == c.num)).map(|r| r.disable);
                    match disable {
                        Some(d) => if driving { !d } else { d },
                        None => false,
                    }
                }
                _ => false,
            })
            .collect()
    }

    fn clock(&mut self, tms: bool, tdi: bool) {
        use TapState::*;
        match self.core.state {
            CaptureDr => {
                self.core.reg = match self.mode() {
                    Mode::Sample | Mode::Extest => self.capture_bsr(),
                    Mode::Idcode => bits(self.idcode as u64, 32),
                    _ => vec![false],
                }
            }
            CaptureIr => {
                let cap = self.bsdl.instruction_capture.map(|p| p.value).unwrap_or(1);
                self.core.reg = bits(cap, self.bsdl.instruction_length);
            }
            ShiftDr | ShiftIr => self.core.shift(tdi),
            _ => {}
        }
        let before = self.bs_owns_pins();
        self.core.state = self.core.state.next(tms);
        match self.core.state {
            Reset => self.reset(),
            UpdateIr => self.core.ir = word(&self.core.reg),
            UpdateDr if matches!(self.mode(), Mode::Sample | Mode::Extest) => {
                self.latches = self.core.reg.clone();
                if self.mode() == Mode::Extest {
                    self.extest_updates += 1;
                }
            }
            _ => {}
        }
        if (before || self.bs_owns_pins()) && matches!(self.core.state, Reset | UpdateIr | UpdateDr) {
            self.settle();
        }
    }
}

/// A 3-byte-address SPI NOR flash, mode 0: JEDEC ID, read, write enable, page program, 4 KB
/// sector erase, status. Programming ANDs into the array, as NOR does.
#[derive(Debug, Clone)]
pub struct FakeSpiNor {
    pub jedec: [u8; 3],
    pub mem: Vec<u8>,
    /// Status reads that see BUSY after a program or erase.
    pub busy_for: usize,
    busy: usize,
    wel: bool,
    /// What MISO drives (None: high impedance).
    pub miso: Option<bool>,
    cs: bool,
    sck: bool,
    rx: Vec<u8>,
    bit: u8,
    acc: u8,
    out: VecDeque<bool>,
    read_addr: Option<usize>,
    status_mode: bool,
    /// Commands seen, in order, for tests.
    pub commands: Vec<u8>,
}

impl FakeSpiNor {
    pub fn new(jedec: [u8; 3], size: usize) -> Self {
        FakeSpiNor {
            jedec,
            mem: vec![0xFF; size],
            busy_for: 2,
            busy: 0,
            wel: false,
            miso: None,
            cs: true,
            sck: false,
            rx: vec![],
            bit: 0,
            acc: 0,
            out: VecDeque::new(),
            read_addr: None,
            status_mode: false,
            commands: vec![],
        }
    }

    fn status(&self) -> u8 {
        (self.busy > 0) as u8 | (self.wel as u8) << 1
    }

    fn queue(&mut self, b: u8) {
        self.out.extend((0..8).rev().map(|k| b >> k & 1 != 0));
    }

    fn addr(&self) -> usize {
        ((self.rx[1] as usize) << 16 | (self.rx[2] as usize) << 8 | self.rx[3] as usize) % self.mem.len()
    }

    fn byte(&mut self, b: u8) {
        self.rx.push(b);
        if self.rx.len() == 1 {
            self.commands.push(b);
        }
        let busy = self.busy > 0;
        match self.rx[0] {
            0x9F if self.rx.len() == 1 && !busy => {
                let id = self.jedec;
                id.iter().for_each(|&x| self.queue(x));
            }
            0x05 if self.rx.len() == 1 => {
                self.status_mode = true;
                let s = self.status();
                self.queue(s);
            }
            0x03 if self.rx.len() == 4 && !busy => self.read_addr = Some(self.addr()),
            _ => {}
        }
    }

    /// The end of a transaction (CS high): writes take effect here.
    fn end(&mut self) {
        let busy = self.busy > 0;
        if !self.rx.is_empty() {
            match self.rx[0] {
                0x06 if !busy && self.rx.len() == 1 => self.wel = true,
                0x02 if !busy && self.wel && self.rx.len() > 4 => {
                    let a = self.addr();
                    // the address wraps inside the page, as NOR page programs do
                    for (k, &d) in self.rx[4..].iter().enumerate() {
                        let at = (a & !0xFF) | ((a + k) & 0xFF);
                        self.mem[at] &= d;
                    }
                    self.wel = false;
                    self.busy = self.busy_for;
                }
                0x20 if !busy && self.wel && self.rx.len() == 4 => {
                    let a = self.addr() & !0xFFF;
                    self.mem[a..a + 0x1000].iter_mut().for_each(|b| *b = 0xFF);
                    self.wel = false;
                    self.busy = self.busy_for;
                }
                0x05 if self.busy > 0 => self.busy -= 1,
                _ => {}
            }
        }
        self.rx.clear();
        self.bit = 0;
        self.acc = 0;
        self.out.clear();
        self.read_addr = None;
        self.status_mode = false;
        self.miso = None;
    }

    /// The pins as they are now; edges are found against the last call.
    pub fn pins(&mut self, cs: bool, sck: bool, mosi: bool) {
        if cs && !self.cs {
            self.end();
        }
        if !cs && self.cs {
            self.rx.clear();
            self.bit = 0;
            self.acc = 0;
        }
        if !cs {
            if sck && !self.sck {
                self.acc = self.acc << 1 | mosi as u8;
                self.bit += 1;
                if self.bit == 8 {
                    let b = self.acc;
                    self.bit = 0;
                    self.acc = 0;
                    self.byte(b);
                }
            }
            if !sck && self.sck {
                if self.out.is_empty() {
                    if let Some(a) = self.read_addr {
                        let b = self.mem[a];
                        self.read_addr = Some((a + 1) % self.mem.len());
                        self.queue(b);
                    } else if self.status_mode {
                        let s = self.status();
                        self.queue(s);
                    }
                }
                self.miso = self.out.pop_front();
            }
        }
        self.cs = cs;
        self.sck = sck;
    }
}

/// One TAP on the fake chain.
#[derive(Debug, Clone)]
pub enum ChainDevice {
    Plain(PlainTap),
    Bs(Box<FakeBsDevice>),
}

impl ChainDevice {
    fn core(&self) -> &TapCore {
        match self {
            ChainDevice::Plain(t) => &t.core,
            ChainDevice::Bs(d) => &d.core,
        }
    }

    fn clock(&mut self, tms: bool, tdi: bool) {
        match self {
            ChainDevice::Plain(t) => t.clock(tms, tdi),
            ChainDevice::Bs(d) => d.clock(tms, tdi),
        }
    }
}

/// A CMSIS-DAP probe with JTAG only, on a chain of [`ChainDevice`]s (index 0 nearest TDO).
pub struct FakeBsProbe {
    pub chain: Vec<ChainDevice>,
    /// The port of every BS device the probe's nRESET is wired to ("RSTN", "NRST").
    pub nrst_port: String,
    pub nrst: bool,
    port: u8,
    pub log: Vec<Vec<u8>>,
}

impl FakeBsProbe {
    pub fn new(chain: Vec<ChainDevice>, nrst_port: &str) -> Self {
        let mut p = FakeBsProbe { chain, nrst_port: nrst_port.to_string(), nrst: true, port: 0, log: vec![] };
        p.set_nrst(true);
        p
    }

    fn set_nrst(&mut self, high: bool) {
        self.nrst = high;
        let port = self.nrst_port.clone();
        for d in &mut self.chain {
            if let ChainDevice::Bs(b) = d {
                b.held.insert(port.clone(), high);
                b.settle();
            }
        }
    }

    /// The `k`th boundary-scan device on the chain (0 = nearest TDO).
    pub fn bs(&mut self, k: usize) -> &mut FakeBsDevice {
        self.chain
            .iter_mut()
            .filter_map(|d| if let ChainDevice::Bs(b) = d { Some(b.as_mut()) } else { None })
            .nth(k)
            .expect("no such boundary-scan device")
    }

    fn tck(&mut self, tms: bool, tdi: bool) -> bool {
        let n = self.chain.len();
        if n == 0 {
            return tdi;
        }
        let outs: Vec<bool> = self.chain.iter().map(|d| d.core().tdo()).collect();
        for k in 0..n {
            let input = if k == n - 1 { tdi } else { outs[k + 1] };
            self.chain[k].clock(tms, input);
        }
        outs[0]
    }
}

impl Transport for FakeBsProbe {
    fn command(&mut self, req: &[u8]) -> Result<Vec<u8>, Error> {
        self.log.push(req.to_vec());
        if req.len() > 64 {
            return Err(Error::Transport(format!("request of {} bytes, the packet is 64", req.len())));
        }
        let id = req[0];
        Ok(match id {
            ID_INFO => match req[1] {
                info::CAPABILITIES => vec![ID_INFO, 1, 0x02],
                info::PACKET_SIZE => vec![ID_INFO, 2, 64, 0],
                _ => vec![ID_INFO, 0],
            },
            ID_CONNECT => {
                self.port = if req[1] == 2 || req[1] == 0 { 2 } else { 0 };
                vec![ID_CONNECT, self.port]
            }
            ID_DISCONNECT => {
                self.port = 0;
                vec![ID_DISCONNECT, DAP_OK]
            }
            ID_SWJ_CLOCK | ID_JTAG_CONFIGURE | ID_TRANSFER_CONFIGURE => vec![id, DAP_OK],
            ID_SWJ_PINS => {
                if req.len() < 7 {
                    return Ok(vec![0xFF]);
                }
                let (out, sel) = (req[1], req[2]);
                if sel & PIN_NRESET != 0 {
                    self.set_nrst(out & PIN_NRESET != 0);
                }
                vec![ID_SWJ_PINS, if self.nrst { PIN_NRESET } else { 0 }]
            }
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
                    let tdi = req[i..i + nbytes].to_vec();
                    i += nbytes;
                    let mut cap = vec![0u8; nbytes];
                    for k in 0..tck {
                        if self.tck(tms, tdi[k / 8] >> (k % 8) & 1 != 0) {
                            cap[k / 8] |= 1 << (k % 8);
                        }
                    }
                    if capture {
                        out.extend(cap);
                    }
                }
                out
            }
            _ => vec![0xFF],
        })
    }
}
