//! Boundary scan (dulse-design docs/142 §142.6) over the [`Dap`] JTAG sequence API.
//!
//! - [`bsdl`]: the part's cells, read from its BSDL.
//! - [`BsTap`]: one boundary-scan TAP on a chain whose other TAPs sit in BYPASS. SAMPLE, PRELOAD,
//!   EXTEST, the register length measured by shifting, outputs turned off through the control
//!   cells, the compliance pattern held through a [`Compliance`] hook.
//! - [`DrivePolicy`]: EXTEST drives only what the board model says is safe (owner's Q7).
//! - [`learn`]: which cells follow a pin the core drives, checked against the BSDL.
//! - [`measured`]: a BSDL file written from `dory bs measure`'s cell map.
//! - [`spi`]: an SPI master on four pins, as vector lists a probe-side engine runs in one go, and
//!   SPI NOR commands on top.
//!
//! Bit order everywhere: a register is a `Vec<bool>` indexed by cell number, cell 0 nearest TDO,
//! which is also the order the bits are shifted in and come out.

pub mod bsdl;
pub mod mpc5606b;
#[cfg(not(target_family = "wasm"))]
pub mod stm32f4;
pub mod target;
pub mod fake_mpc;
pub mod engine_runner;
pub mod learn;
pub mod measured;
pub mod siul;
pub mod spi;

use crate::dap::{self, Dap, Transport};
use crate::jtag;
use bsdl::{Bsdl, CellFunction};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// DAP_SWJ_Pins (CMSIS-DAP). Not in [`crate::dap`] yet; see [`SwjNrst`].
pub const ID_SWJ_PINS: u8 = 0x10;
/// DAP_SWJ_Pins bit for nRESET.
pub const PIN_NRESET: u8 = 1 << 7;

#[derive(Debug, Clone, PartialEq)]
pub enum BsError {
    Dap(dap::Error),
    Bsdl(String),
    /// The BSDL has no such port, or it has no cells.
    UnknownPin(String),
    /// The pin can't do what was asked (no output cell, or no control cell to turn it off).
    NotDrivable { pin: String, why: &'static str },
    /// The board model doesn't mark the pin safe to drive, and the run didn't allow it (Q7).
    Unsafe { pin: String, net: Option<String> },
    /// The BSDL has no such instruction.
    NoInstruction(String),
    /// The register measured by shifting isn't the BSDL's length.
    Length { bsdl: usize, measured: Option<usize> },
    /// The IR capture of the boundary-scan TAP doesn't fit the BSDL's INSTRUCTION_CAPTURE.
    IrCapture { got: u64 },
    /// The chain description doesn't fit the BSDL.
    Chain(String),
    /// Nothing can hold a port the compliance pattern names.
    Compliance(String),
    /// A vector program that doesn't fit, or an engine that refused it.
    Program(String),
    /// The SPI flash answered wrong.
    Flash(String),
}

impl fmt::Display for BsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BsError::Dap(e) => write!(f, "{e}"),
            BsError::Bsdl(s) => write!(f, "BSDL: {s}"),
            BsError::UnknownPin(p) => write!(f, "no boundary cells for pin {p}"),
            BsError::NotDrivable { pin, why } => write!(f, "pin {pin}: {why}"),
            BsError::Unsafe { pin, net } => match net {
                Some(n) => write!(f, "pin {pin} (net {n}) is not safe to drive by the board model; allow it by name to drive it"),
                None => write!(f, "pin {pin} is not safe to drive by the board model; allow it by name to drive it"),
            },
            BsError::NoInstruction(i) => write!(f, "the BSDL has no {i} instruction"),
            BsError::Length { bsdl, measured: Some(m) } => write!(f, "boundary register is {m} bits by shifting, the BSDL says {bsdl}"),
            BsError::Length { bsdl, measured: None } => {
                write!(f, "boundary register length not found by shifting (the BSDL says {bsdl})")
            }
            BsError::IrCapture { got } => write!(f, "IR capture {got:#b} doesn't fit the BSDL's INSTRUCTION_CAPTURE"),
            BsError::Chain(s) => write!(f, "chain: {s}"),
            BsError::Compliance(s) => write!(f, "compliance pattern: {s}"),
            BsError::Program(s) => write!(f, "vector program: {s}"),
            BsError::Flash(s) => write!(f, "SPI flash: {s}"),
        }
    }
}

impl std::error::Error for BsError {}

impl From<dap::Error> for BsError {
    fn from(e: dap::Error) -> Self {
        BsError::Dap(e)
    }
}

impl From<bsdl::ParseError> for BsError {
    fn from(e: bsdl::ParseError) -> Self {
        BsError::Bsdl(e.0)
    }
}

/// Where the boundary-scan TAP sits: its CMSIS-DAP index (0 nearest TDO) and every TAP's IR
/// length in index order. The others are put in BYPASS (all ones) for every scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainPos {
    pub index: usize,
    pub ir_lens: Vec<usize>,
}

impl ChainPos {
    pub fn alone(ir_len: usize) -> Self {
        ChainPos { index: 0, ir_lens: vec![ir_len] }
    }

    /// The IR bits for the whole chain: `opcode` for this TAP, BYPASS for the rest.
    pub fn ir_bits(&self, opcode: u64) -> Vec<bool> {
        let mut v = vec![];
        for (k, &len) in self.ir_lens.iter().enumerate() {
            for b in 0..len {
                v.push(if k == self.index { opcode >> b & 1 != 0 } else { true });
            }
        }
        v
    }

    /// Bits nearer TDO than this TAP's IR.
    pub fn ir_offset(&self) -> usize {
        self.ir_lens[..self.index].iter().sum()
    }

    /// Bits nearer TDO than this TAP's DR, with every other TAP in BYPASS (one bit each).
    pub fn dr_offset(&self) -> usize {
        self.index
    }

    pub fn dr_len(&self, own: usize) -> usize {
        own + self.ir_lens.len() - 1
    }

    /// The chain's DR image: this TAP's register, a 0 for each bypassed TAP.
    pub fn dr_bits(&self, own: &[bool]) -> Vec<bool> {
        let mut v = vec![false; self.dr_offset()];
        v.extend_from_slice(own);
        v.resize(self.dr_len(own.len()), false);
        v
    }
}

/// What a pin is told to do in EXTEST.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drive {
    Low,
    High,
    /// Output turned off through the control cell.
    Off,
}

impl From<bool> for Drive {
    fn from(b: bool) -> Self {
        if b {
            Drive::High
        } else {
            Drive::Low
        }
    }
}

/// What the board says about pins: the ones safe to drive (an LED, a test point, an unconnected
/// pad) and, for the error message, each pin's net.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardModel {
    pub safe: BTreeSet<String>,
    pub nets: BTreeMap<String, String>,
}

/// EXTEST safety (docs/142 §142.6 step 3, owner's Q7). With a board model, a pin may be driven
/// when the model marks it safe or the run names it in `allow`; anything else is refused with an
/// error naming the pin. With no board model, every pin is allowed with a warning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrivePolicy {
    pub board: Option<BoardModel>,
    pub allow: BTreeSet<String>,
}

impl DrivePolicy {
    pub fn board(safe: &[&str]) -> Self {
        DrivePolicy {
            board: Some(BoardModel { safe: safe.iter().map(|s| s.to_string()).collect(), nets: BTreeMap::new() }),
            allow: BTreeSet::new(),
        }
    }

    pub fn allowing(mut self, pins: &[&str]) -> Self {
        self.allow.extend(pins.iter().map(|s| s.to_string()));
        self
    }

    /// Ok(None) when allowed, Ok(Some(warning)) when allowed with no model to check against.
    pub fn check(&self, pin: &str) -> Result<Option<String>, BsError> {
        let named = |set: &BTreeSet<String>| set.iter().any(|p| p.eq_ignore_ascii_case(pin));
        match &self.board {
            None => Ok(Some(format!("no board model: driving {pin} unchecked"))),
            Some(b) if named(&b.safe) || named(&self.allow) => Ok(None),
            Some(b) => Err(BsError::Unsafe { pin: pin.to_string(), net: b.nets.get(pin).cloned() }),
        }
    }
}

/// Holds the BSDL's COMPLIANCE_PATTERNS (on the STM32F4, NRST low) for the time the part is in
/// EXTEST, and lets go after.
pub trait Compliance<T: Transport> {
    fn hold(&mut self, dap: &mut Dap<T>, pattern: &[(String, bool)]) -> Result<(), BsError>;
    fn release(&mut self, dap: &mut Dap<T>) -> Result<(), BsError>;
}

/// The pattern is held some other way (a jumper, or the part has none). Does nothing.
pub struct HeldElsewhere;

impl<T: Transport> Compliance<T> for HeldElsewhere {
    fn hold(&mut self, _: &mut Dap<T>, _: &[(String, bool)]) -> Result<(), BsError> {
        Ok(())
    }
    fn release(&mut self, _: &mut Dap<T>) -> Result<(), BsError> {
        Ok(())
    }
}

/// Holds one port of the pattern with the probe's nRESET line through DAP_SWJ_Pins (on Dory,
/// GP1). The port name is the target's, as the BSDL writes it ("NRST" on the STM32F4).
pub struct SwjNrst {
    pub port: String,
}

impl SwjNrst {
    pub fn new(port: &str) -> Self {
        SwjNrst { port: port.to_string() }
    }

    /// DAP_SWJ_Pins on nRESET only, waiting up to 10 ms for the pin to read the level set: a reset net has a
    /// capacitor on it (the NUCLEO-F429ZI's does), so it reads the old level for microseconds after the drive.
    /// Built here because `Dap` doesn't have it yet.
    pub fn set<T: Transport>(dap: &mut Dap<T>, high: bool) -> Result<u8, BsError> {
        let out = if high { PIN_NRESET } else { 0 };
        let w = 10_000u32.to_le_bytes();
        let req = [ID_SWJ_PINS, out, PIN_NRESET, w[0], w[1], w[2], w[3]];
        let r = dap.transport.command(&req)?;
        if r.len() < 2 || r[0] != ID_SWJ_PINS {
            return Err(dap::Error::Malformed { command: ID_SWJ_PINS, response: r }.into());
        }
        Ok(r[1])
    }
}

impl<T: Transport> Compliance<T> for SwjNrst {
    fn hold(&mut self, dap: &mut Dap<T>, pattern: &[(String, bool)]) -> Result<(), BsError> {
        for (port, level) in pattern {
            if !port.eq_ignore_ascii_case(&self.port) {
                return Err(BsError::Compliance(format!("nothing holds {port} at {}", *level as u8)));
            }
            let pins = Self::set(dap, *level)?;
            if (pins & PIN_NRESET != 0) != *level {
                return Err(BsError::Compliance(format!("{port} reads {} after setting it {}", (pins & PIN_NRESET != 0) as u8, *level as u8)));
            }
        }
        Ok(())
    }

    fn release(&mut self, dap: &mut Dap<T>) -> Result<(), BsError> {
        Self::set(dap, true).map(|_| ())
    }
}

/// A boundary register as captured, with the BSDL to read it by pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub cells: Vec<bool>,
}

impl Sample {
    /// The pin's level from its input (or bidir) cell.
    pub fn pin(&self, bsdl: &Bsdl, pin: &str) -> Result<bool, BsError> {
        let c = bsdl.pin(pin).input.ok_or_else(|| BsError::UnknownPin(pin.to_string()))?;
        Ok(self.cells[c])
    }

    /// Every pin that has an input cell, by name.
    pub fn pins(&self, bsdl: &Bsdl) -> BTreeMap<String, bool> {
        bsdl.scanned_ports().into_iter().filter_map(|p| bsdl.pin(&p).input.map(|c| (p, self.cells[c]))).collect()
    }
}

/// The value of each cell for safe operation: every output off, data cells at their safe value
/// (0 where it is X).
pub fn safe_image(b: &Bsdl) -> Vec<bool> {
    let mut v: Vec<bool> = b.cells.iter().map(|c| c.safe.unwrap_or(false)).collect();
    for c in &b.cells {
        if let Some(r) = c.control {
            v[r.cell] = r.disable;
        }
    }
    v
}

/// Every port whose output the image turns on.
pub fn driven_pins(b: &Bsdl, image: &[bool]) -> Vec<String> {
    let mut out = vec![];
    for c in &b.cells {
        if !c.function.drives_pin() {
            continue;
        }
        let on = match c.control {
            Some(r) => image[r.cell] != r.disable,
            None => true, // output2 drives whenever the part is in EXTEST
        };
        if let (true, Some(p)) = (on, &c.port) {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
    }
    out
}

/// Sets one pin's cells in an image. Every other output sharing the pin's control cell turns on
/// or off with it; [`driven_pins`] sees those.
pub fn set_pin(b: &Bsdl, image: &mut [bool], pin: &str, d: Drive) -> Result<(), BsError> {
    let cells = b.pin(pin);
    if cells == bsdl::PinCells::default() {
        return Err(BsError::UnknownPin(pin.to_string()));
    }
    match d {
        Drive::Off => {
            let r = cells.control.ok_or(BsError::NotDrivable { pin: pin.to_string(), why: "no control cell to turn it off" })?;
            image[r.cell] = r.disable;
        }
        Drive::Low | Drive::High => {
            let o = cells.output.ok_or(BsError::NotDrivable { pin: pin.to_string(), why: "no output cell" })?;
            image[o] = d == Drive::High;
            if let Some(r) = cells.control {
                image[r.cell] = !r.disable;
            }
        }
    }
    Ok(())
}

/// Shifts `max` zeros then `max` ones through DR and finds where the ones come out: the chain's DR
/// length, whatever the register captured. None when it is longer than `max`.
pub fn measure_chain_dr<T: Transport>(dap: &mut Dap<T>, max: usize) -> Result<Option<usize>, BsError> {
    let mut v = vec![false; max];
    v.extend(vec![true; max]);
    let out = jtag::shift(dap, false, &v)?;
    Ok((max..out.len()).find(|&i| out[i]).map(|i| i - max))
}

/// One boundary-scan TAP on a chain.
pub struct BsTap {
    pub bsdl: Bsdl,
    pub pos: ChainPos,
    pub policy: DrivePolicy,
    /// Warnings from unchecked drives (no board model), each once.
    pub warnings: Vec<String>,
    /// The image in the update latches, as last shifted in.
    image: Vec<bool>,
    instruction: Option<String>,
}

impl BsTap {
    pub fn new(bsdl: Bsdl, pos: ChainPos, policy: DrivePolicy) -> Result<Self, BsError> {
        if pos.index >= pos.ir_lens.len() {
            return Err(BsError::Chain(format!("index {} on a chain of {}", pos.index, pos.ir_lens.len())));
        }
        if pos.ir_lens[pos.index] != bsdl.instruction_length {
            return Err(BsError::Chain(format!(
                "TAP {} has IR {} on the chain, the BSDL says {}",
                pos.index, pos.ir_lens[pos.index], bsdl.instruction_length
            )));
        }
        let image = safe_image(&bsdl);
        Ok(BsTap { bsdl, pos, policy, warnings: vec![], image, instruction: None })
    }

    pub fn image(&self) -> &[bool] {
        &self.image
    }

    /// The chain DR image for the current latches.
    pub fn chain_image(&self) -> Vec<bool> {
        self.pos.dr_bits(&self.image)
    }

    /// The instruction last loaded, by name.
    pub fn instruction(&self) -> Option<&str> {
        self.instruction.as_deref()
    }

    /// Other JTAG traffic went through the chain (a DAP transfer through another TAP loads BYPASS here):
    /// the next scan loads its instruction again
    pub fn forget(&mut self) {
        self.instruction = None;
    }

    /// Loads an instruction into this TAP (the rest BYPASS) and checks this TAP's IR capture.
    pub fn select<T: Transport>(&mut self, dap: &mut Dap<T>, name: &str) -> Result<(), BsError> {
        let op = self.bsdl.opcode(name).ok_or_else(|| BsError::NoInstruction(name.to_string()))?;
        if self.instruction.is_none() {
            // the first scan: the TAPs may be in any state, and every scan starts from Idle
            jtag::reset_to_idle(dap)?;
        }
        let out = jtag::shift(dap, true, &self.pos.ir_bits(op))?;
        let off = self.pos.ir_offset();
        let got = out[off..off + self.bsdl.instruction_length]
            .iter()
            .enumerate()
            .fold(0u64, |w, (k, &b)| if b { w | 1 << k } else { w });
        if let Some(p) = self.bsdl.instruction_capture {
            if !p.matches(got) {
                return Err(BsError::IrCapture { got });
            }
        }
        self.instruction = Some(name.to_ascii_uppercase());
        Ok(())
    }

    /// One DR scan of this TAP's register; returns what it captured.
    pub fn scan<T: Transport>(&mut self, dap: &mut Dap<T>, own: &[bool]) -> Result<Vec<bool>, BsError> {
        let out = jtag::shift(dap, false, &self.pos.dr_bits(own))?;
        let off = self.pos.dr_offset();
        Ok(out[off..off + own.len()].to_vec())
    }

    /// The boundary register's length by shifting, with SAMPLE loaded.
    pub fn measure_length<T: Transport>(&mut self, dap: &mut Dap<T>, max: usize) -> Result<Option<usize>, BsError> {
        self.select(dap, "SAMPLE")?;
        let n = self.pos.ir_lens.len() - 1;
        Ok(measure_chain_dr(dap, max)?.and_then(|t| t.checked_sub(n)))
    }

    /// Errs unless the measured length is the BSDL's.
    pub fn check_length<T: Transport>(&mut self, dap: &mut Dap<T>) -> Result<usize, BsError> {
        let want = self.bsdl.boundary_length;
        let got = self.measure_length(dap, want.max(64) * 2)?;
        if got != Some(want) {
            return Err(BsError::Length { bsdl: want, measured: got });
        }
        Ok(want)
    }

    /// SAMPLE: every pin as it is, the part running. The current image is shifted back in, since
    /// on many parts (the STM32F4 included) PRELOAD is the same opcode.
    pub fn sample<T: Transport>(&mut self, dap: &mut Dap<T>) -> Result<Sample, BsError> {
        if self.instruction.as_deref() != Some("SAMPLE") {
            self.select(dap, "SAMPLE")?;
        }
        let img = self.image.clone();
        Ok(Sample { cells: self.scan(dap, &img)? })
    }

    /// PRELOAD: puts an image in the update latches without driving the pins.
    pub fn preload<T: Transport>(&mut self, dap: &mut Dap<T>, image: &[bool]) -> Result<(), BsError> {
        if image.len() != self.bsdl.boundary_length {
            return Err(BsError::Chain(format!("image of {} bits, register of {}", image.len(), self.bsdl.boundary_length)));
        }
        self.select(dap, "PRELOAD")?;
        self.scan(dap, image)?;
        self.image = image.to_vec();
        Ok(())
    }

    fn check_image(&mut self, image: &[bool]) -> Result<(), BsError> {
        for p in driven_pins(&self.bsdl, image) {
            if let Some(w) = self.policy.check(&p)? {
                if !self.warnings.contains(&w) {
                    self.warnings.push(w);
                }
            }
        }
        Ok(())
    }

    /// Takes the pins: holds the compliance pattern, preloads the safe image (every output off)
    /// and loads EXTEST. Refuses when the safe image drives a pin the policy refuses (an output2
    /// pin always drives in EXTEST).
    pub fn extest_begin<T: Transport>(&mut self, dap: &mut Dap<T>, compliance: &mut dyn Compliance<T>) -> Result<(), BsError> {
        let img = safe_image(&self.bsdl);
        self.check_image(&img)?;
        compliance.hold(dap, &self.bsdl.compliance)?;
        self.preload(dap, &img)?;
        self.select(dap, "EXTEST")
    }

    /// Changes pins in EXTEST, checked by the policy before anything is shifted. Returns what the
    /// scan captured, which is the pins before this change; [`read`](Self::read) after it.
    pub fn drive<T: Transport>(&mut self, dap: &mut Dap<T>, pins: &[(&str, Drive)]) -> Result<Sample, BsError> {
        let mut img = self.image.clone();
        for (p, d) in pins {
            set_pin(&self.bsdl, &mut img, p, *d)?;
        }
        self.apply(dap, img)
    }

    /// Shifts a whole image in EXTEST, after the policy has checked it.
    pub fn apply<T: Transport>(&mut self, dap: &mut Dap<T>, img: Vec<bool>) -> Result<Sample, BsError> {
        if self.instruction.as_deref() != Some("EXTEST") {
            return Err(BsError::Chain("EXTEST is not loaded (extest_begin first)".into()));
        }
        self.check_image(&img)?;
        let cap = self.scan(dap, &img)?;
        self.image = img;
        Ok(Sample { cells: cap })
    }

    /// The pins now, in EXTEST: one more scan of the same image.
    pub fn read<T: Transport>(&mut self, dap: &mut Dap<T>) -> Result<Sample, BsError> {
        let img = self.image.clone();
        self.apply(dap, img)
    }

    /// Every output off through its control cell (what HIGHZ does, on parts without HIGHZ).
    pub fn highz<T: Transport>(&mut self, dap: &mut Dap<T>) -> Result<Sample, BsError> {
        let mut img = self.image.clone();
        for c in &self.bsdl.cells {
            if let Some(r) = c.control {
                img[r.cell] = r.disable;
            }
        }
        self.apply(dap, img)
    }

    /// Gives the pins back: outputs off, Test-Logic-Reset (IDCODE, the part's own logic on the
    /// pins), compliance released.
    pub fn extest_end<T: Transport>(&mut self, dap: &mut Dap<T>, compliance: &mut dyn Compliance<T>) -> Result<(), BsError> {
        if self.instruction.as_deref() == Some("EXTEST") {
            let _ = self.highz(dap);
        }
        jtag::reset_to_idle(dap)?;
        self.instruction = None;
        compliance.release(dap)
    }

    /// Cell numbers of the pins named, for building vectors: (input, output, control).
    pub fn cells_of(&self, pin: &str) -> Result<bsdl::PinCells, BsError> {
        let c = self.bsdl.pin(pin);
        if c == bsdl::PinCells::default() {
            return Err(BsError::UnknownPin(pin.to_string()));
        }
        Ok(c)
    }

    pub(crate) fn set_image(&mut self, img: Vec<bool>) {
        self.image = img;
    }

    pub(crate) fn check(&mut self, img: &[bool]) -> Result<(), BsError> {
        self.check_image(img)
    }
}

/// The functions a cell can have, for listing (`dory bs cells`).
pub fn describe_cell(c: &bsdl::Cell) -> String {
    let f = match &c.function {
        CellFunction::Other(s) => s.clone(),
        f => format!("{f:?}").to_ascii_lowercase(),
    };
    match (&c.port, c.control) {
        (Some(p), Some(r)) => format!("{} {} {p} {f} (control {}, off at {})", c.num, c.kind, r.cell, r.disable as u8),
        (Some(p), None) => format!("{} {} {p} {f}", c.num, c.kind),
        (None, _) => format!("{} {} {f}", c.num, c.kind),
    }
}
