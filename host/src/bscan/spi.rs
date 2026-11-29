//! SPI over the boundary register (docs/142 §142.6 step 5).
//!
//! Each bus edge is one DR scan in EXTEST. A transfer is built here as a [`Program`]: the chain
//! image to start from and, per scan, only the bits that change and which bit to keep from TDO.
//! A probe-side engine runs the whole program in one USB round trip; [`HostRunner`] runs it one
//! scan at a time over [`Dap`], for tests and as the fallback.
//!
//! Mode 0, MSB first. Per bit: one scan with SCK low and MOSI set, one with SCK high (the flash
//! samples MOSI on that rising edge and changes MISO on the falling one). A scan's Capture-DR
//! sees the pins as the previous scan left them, so MISO for bit k is captured by the scan after
//! bit k's rising edge. A transfer of n bits is 2n + 1 scans.

use super::{BsError, BsTap, Drive};
use crate::dap::{Dap, Transport};
use crate::jtag;

/// One scan: flip these chain bits, shift, and keep TDO bit `capture` if set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub flip: Vec<u16>,
    pub capture: Option<u16>,
}

/// A vector list for one transfer. Positions are in the chain's DR (this TAP's cells plus one
/// bypass bit per other TAP, nearest TDO first), so the engine needs no BSDL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub length: usize,
    /// The image the engine holds before the first step (what the latches already hold).
    pub start: Vec<bool>,
    pub steps: Vec<Step>,
}

/// Wire format version for [`Program::encode`].
pub const PROGRAM_FORMAT: u8 = 1;

impl Program {
    /// Builds the steps from the full image of each scan, keeping only the bits that change.
    pub fn from_images(start: Vec<bool>, scans: &[(Vec<bool>, Option<usize>)]) -> Result<Program, BsError> {
        let length = start.len();
        if length > u16::MAX as usize {
            return Err(BsError::Program(format!("chain DR of {length} bits; positions are 16-bit")));
        }
        let mut prev = start.clone();
        let mut steps = vec![];
        for (img, cap) in scans {
            if img.len() != length {
                return Err(BsError::Program("scan images differ in length".into()));
            }
            let flip = (0..length).filter(|&i| img[i] != prev[i]).map(|i| i as u16).collect();
            steps.push(Step { flip, capture: cap.map(|c| c as u16) });
            prev = img.clone();
        }
        Ok(Program { length, start, steps })
    }

    /// The image after every step.
    pub fn end(&self) -> Vec<bool> {
        let mut img = self.start.clone();
        for s in &self.steps {
            for &f in &s.flip {
                img[f as usize] ^= true;
            }
        }
        img
    }

    pub fn captures(&self) -> usize {
        self.steps.iter().filter(|s| s.capture.is_some()).count()
    }

    /// Bytes: format, length (u16 LE), step count (u32 LE), the start image packed LSB first,
    /// then per step a header byte (bits 0-6 flip count, bit 7 capture), the flips (u16 LE each)
    /// and the capture position (u16 LE) when bit 7 is set. A step that flips more than 126 bits
    /// is split: header 0x7F carries 126 flips and no scan, and the step goes on. A proposal for the engine; the bench session's engine decides the real one.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![PROGRAM_FORMAT];
        out.extend((self.length as u16).to_le_bytes());
        let mut body = vec![];
        let mut count = 0u32;
        for s in &self.steps {
            let chunks: Vec<&[u16]> = if s.flip.is_empty() { vec![&[][..]] } else { s.flip.chunks(126).collect() };
            for (k, ch) in chunks.iter().enumerate() {
                if k < chunks.len() - 1 {
                    // 0x7F: 126 flips, no scan, the step goes on in the next header
                    body.push(0x7F);
                    for f in ch.iter() {
                        body.extend(f.to_le_bytes());
                    }
                    count += 1;
                    continue;
                }
                body.push(ch.len() as u8 | if s.capture.is_some() { 0x80 } else { 0 });
                for f in ch.iter() {
                    body.extend(f.to_le_bytes());
                }
                if let Some(c) = s.capture {
                    body.extend(c.to_le_bytes());
                }
                count += 1;
            }
        }
        out.extend(count.to_le_bytes());
        let mut packed = vec![0u8; self.length.div_ceil(8)];
        for (i, &b) in self.start.iter().enumerate() {
            if b {
                packed[i / 8] |= 1 << (i % 8);
            }
        }
        out.extend(packed);
        out.extend(body);
        out
    }

    pub fn decode(b: &[u8]) -> Result<Program, BsError> {
        let bad = |s: &str| BsError::Program(format!("decode: {s}"));
        if b.len() < 7 || b[0] != PROGRAM_FORMAT {
            return Err(bad("header"));
        }
        let length = u16::from_le_bytes([b[1], b[2]]) as usize;
        let count = u32::from_le_bytes(b[3..7].try_into().unwrap()) as usize;
        let nb = length.div_ceil(8);
        let mut i = 7;
        let start: Vec<bool> = (0..length).map(|k| b.get(i + k / 8).is_some_and(|x| x >> (k % 8) & 1 != 0)).collect();
        i += nb;
        let mut steps = vec![];
        let mut pending: Vec<u16> = vec![];
        let u16_at = |i: usize| -> Result<u16, BsError> {
            b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]])).ok_or(bad("truncated"))
        };
        for _ in 0..count {
            let h = *b.get(i).ok_or(bad("truncated"))?;
            i += 1;
            let cont = h == 0x7F;
            let n = if cont { 126 } else { (h & 0x7F) as usize };
            for _ in 0..n {
                pending.push(u16_at(i)?);
                i += 2;
            }
            if cont {
                continue;
            }
            let capture = if h & 0x80 != 0 {
                let c = u16_at(i)?;
                i += 2;
                Some(c)
            } else {
                None
            };
            steps.push(Step { flip: std::mem::take(&mut pending), capture });
        }
        if i != b.len() {
            return Err(bad("trailing bytes"));
        }
        if steps.iter().flat_map(|s| s.flip.iter().chain(s.capture.iter())).any(|&p| p as usize >= length) {
            return Err(bad("position past the register"));
        }
        Ok(Program { length, start, steps })
    }
}

/// Runs a [`Program`] with EXTEST already loaded, returning the captured bits in order.
pub trait Runner {
    fn run(&mut self, p: &Program) -> Result<Vec<bool>, BsError>;
}

/// One DR scan per step over [`Dap`]: one or more USB round trips per edge. Slow, and the
/// reference the engine's results are checked against.
pub struct HostRunner<'a, T: Transport> {
    pub dap: &'a mut Dap<T>,
    /// Scans run, for tests and timing.
    pub scans: usize,
}

impl<'a, T: Transport> HostRunner<'a, T> {
    pub fn new(dap: &'a mut Dap<T>) -> Self {
        HostRunner { dap, scans: 0 }
    }
}

impl<T: Transport> Runner for HostRunner<'_, T> {
    fn run(&mut self, p: &Program) -> Result<Vec<bool>, BsError> {
        let mut img = p.start.clone();
        let mut caps = vec![];
        for s in &p.steps {
            for &f in &s.flip {
                img[f as usize] ^= true;
            }
            let tdo = jtag::shift(self.dap, false, &img)?;
            self.scans += 1;
            if let Some(c) = s.capture {
                caps.push(tdo[c as usize]);
            }
        }
        Ok(caps)
    }
}

/// The four pins, by the BSDL's port names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpiPins {
    pub cs: String,
    pub sck: String,
    pub mosi: String,
    pub miso: String,
}

impl SpiPins {
    pub fn new(cs: &str, sck: &str, mosi: &str, miso: &str) -> Self {
        SpiPins { cs: cs.into(), sck: sck.into(), mosi: mosi.into(), miso: miso.into() }
    }
}

/// Byte transfers with CS held low for the whole of each: `tx` out, then `rx_len` bytes in.
pub trait SpiBus {
    fn transfer(&mut self, tx: &[u8], rx_len: usize) -> Result<Vec<u8>, BsError>;
}

/// An SPI master on four boundary-scan pins. EXTEST must be loaded on the TAP.
pub struct BsSpi<'t, R: Runner> {
    pub tap: &'t mut BsTap,
    pub runner: R,
    /// Chain positions of the output cells of CS, SCK, MOSI and the input cell of MISO.
    cs: usize,
    sck: usize,
    mosi: usize,
    miso: usize,
    /// The idle image: CS high, SCK low, MOSI low, MISO off.
    idle: Vec<bool>,
    /// Programs run, for tests.
    pub programs: Vec<Program>,
}

impl<'t, R: Runner> BsSpi<'t, R> {
    /// Sets the pins up (CS high, SCK and MOSI low and driven, MISO's output off) in the TAP's
    /// image, checked by its policy. Nothing is shifted until the first transfer.
    pub fn new(tap: &'t mut BsTap, pins: SpiPins, runner: R) -> Result<Self, BsError> {
        let off = tap.pos.dr_offset();
        let out = |tap: &BsTap, p: &str| -> Result<usize, BsError> {
            tap.cells_of(p)?.output.ok_or(BsError::NotDrivable { pin: p.to_string(), why: "no output cell" })
        };
        let cs = out(tap, &pins.cs)? + off;
        let sck = out(tap, &pins.sck)? + off;
        let mosi = out(tap, &pins.mosi)? + off;
        let miso = tap.cells_of(&pins.miso)?.input.ok_or(BsError::NotDrivable { pin: pins.miso.clone(), why: "no input cell" })? + off;
        let mut img = tap.image().to_vec();
        let b = &tap.bsdl;
        super::set_pin(b, &mut img, &pins.cs, Drive::High)?;
        super::set_pin(b, &mut img, &pins.sck, Drive::Low)?;
        super::set_pin(b, &mut img, &pins.mosi, Drive::Low)?;
        if b.pin(&pins.miso).control.is_some() {
            super::set_pin(b, &mut img, &pins.miso, Drive::Off)?;
        }
        tap.check(&img)?;
        let idle = tap.pos.dr_bits(&img);
        Ok(BsSpi { tap, runner, cs, sck, mosi, miso, idle, programs: vec![] })
    }

    /// The vector list for one transfer, starting from the TAP's latches.
    pub fn program(&self, tx: &[u8], rx_len: usize) -> Result<Program, BsError> {
        let start = self.tap.chain_image();
        let mut img = self.idle.clone();
        let mut scans: Vec<(Vec<bool>, Option<usize>)> = vec![];
        // the idle state first, when the latches aren't in it
        if img != start {
            scans.push((img.clone(), None));
        }
        let bits: Vec<bool> = tx
            .iter()
            .chain(std::iter::repeat_n(&0u8, rx_len))
            .flat_map(|&b| (0..8).rev().map(move |k| b >> k & 1 != 0))
            .collect();
        let n = bits.len();
        let rx_from = tx.len() * 8;
        img[self.cs] = false;
        for (k, &b) in bits.iter().enumerate() {
            img[self.sck] = false;
            if k < rx_from {
                img[self.mosi] = b;
            }
            // this scan captures the previous bit's MISO
            let cap = (k > rx_from).then_some(self.miso);
            scans.push((img.clone(), cap));
            img[self.sck] = true;
            scans.push((img.clone(), None));
        }
        img[self.sck] = false;
        img[self.cs] = true;
        scans.push((img.clone(), (n > rx_from).then_some(self.miso)));
        Program::from_images(start, &scans)
    }

    fn finish(&mut self, p: &Program) {
        let end = p.end();
        let off = self.tap.pos.dr_offset();
        let own = end[off..off + self.tap.bsdl.boundary_length].to_vec();
        self.tap.set_image(own);
    }
}

impl<R: Runner> SpiBus for BsSpi<'_, R> {
    fn transfer(&mut self, tx: &[u8], rx_len: usize) -> Result<Vec<u8>, BsError> {
        if self.tap.instruction() != Some("EXTEST") {
            return Err(BsError::Chain("EXTEST is not loaded (extest_begin first)".into()));
        }
        let p = self.program(tx, rx_len)?;
        let caps = self.runner.run(&p)?;
        if caps.len() != rx_len * 8 {
            return Err(BsError::Program(format!("{} bits captured, {} expected", caps.len(), rx_len * 8)));
        }
        self.finish(&p);
        self.programs.push(p);
        Ok(caps.chunks(8).map(|c| c.iter().fold(0u8, |w, &b| w << 1 | b as u8)).collect())
    }
}

/// SPI NOR commands, 3-byte addresses.
pub mod nor {
    pub const READ_JEDEC_ID: u8 = 0x9F;
    pub const READ: u8 = 0x03;
    pub const WRITE_ENABLE: u8 = 0x06;
    pub const PAGE_PROGRAM: u8 = 0x02;
    pub const SECTOR_ERASE_4K: u8 = 0x20;
    pub const READ_STATUS: u8 = 0x05;
    pub const STATUS_BUSY: u8 = 0x01;
    pub const STATUS_WEL: u8 = 0x02;
    pub const PAGE: usize = 256;
    pub const SECTOR: usize = 4096;
}

/// An SPI NOR flash on any [`SpiBus`].
pub struct SpiNor<B: SpiBus> {
    pub bus: B,
    /// Most bytes read in one transfer (one program for the engine).
    pub read_chunk: usize,
    /// Status reads before a program or erase counts as stuck.
    pub max_polls: usize,
}

impl<B: SpiBus> SpiNor<B> {
    pub fn new(bus: B) -> Self {
        SpiNor { bus, read_chunk: 256, max_polls: 10_000 }
    }

    fn addr(cmd: u8, a: u32) -> Vec<u8> {
        vec![cmd, (a >> 16) as u8, (a >> 8) as u8, a as u8]
    }

    pub fn jedec_id(&mut self) -> Result<[u8; 3], BsError> {
        let r = self.bus.transfer(&[nor::READ_JEDEC_ID], 3)?;
        Ok([r[0], r[1], r[2]])
    }

    /// The JEDEC ID, or an error when it reads all ones or all zeros (no flash answered: a
    /// floating or stuck MISO, or the pins swapped).
    pub fn probe(&mut self) -> Result<[u8; 3], BsError> {
        let id = self.jedec_id()?;
        if id == [0xFF; 3] || id == [0; 3] {
            return Err(BsError::Flash(format!("JEDEC ID {:02x}{:02x}{:02x}: no flash answered", id[0], id[1], id[2])));
        }
        Ok(id)
    }

    pub fn status(&mut self) -> Result<u8, BsError> {
        Ok(self.bus.transfer(&[nor::READ_STATUS], 1)?[0])
    }

    pub fn write_enable(&mut self) -> Result<(), BsError> {
        self.bus.transfer(&[nor::WRITE_ENABLE], 0)?;
        let s = self.status()?;
        if s & nor::STATUS_WEL == 0 {
            return Err(BsError::Flash(format!("write enable didn't latch (status {s:#04x})")));
        }
        Ok(())
    }

    pub fn wait_ready(&mut self) -> Result<usize, BsError> {
        for k in 0..self.max_polls {
            if self.status()? & nor::STATUS_BUSY == 0 {
                return Ok(k);
            }
        }
        Err(BsError::Flash(format!("still busy after {} status reads", self.max_polls)))
    }

    pub fn read(&mut self, addr: u32, len: usize) -> Result<Vec<u8>, BsError> {
        let mut out = vec![];
        while out.len() < len {
            let n = (len - out.len()).min(self.read_chunk);
            out.extend(self.bus.transfer(&Self::addr(nor::READ, addr + out.len() as u32), n)?);
        }
        Ok(out)
    }

    /// One page program; `data` must stay inside one 256-byte page.
    pub fn page_program(&mut self, addr: u32, data: &[u8]) -> Result<(), BsError> {
        let in_page = addr as usize % nor::PAGE;
        if data.is_empty() || in_page + data.len() > nor::PAGE {
            return Err(BsError::Flash(format!("{} bytes at {addr:#x} cross a page", data.len())));
        }
        self.write_enable()?;
        let mut tx = Self::addr(nor::PAGE_PROGRAM, addr);
        tx.extend_from_slice(data);
        self.bus.transfer(&tx, 0)?;
        self.wait_ready().map(|_| ())
    }

    /// Programs any length, split at page boundaries. The range must be erased first.
    pub fn program(&mut self, addr: u32, data: &[u8]) -> Result<(), BsError> {
        let mut done = 0;
        while done < data.len() {
            let a = addr as usize + done;
            let n = (nor::PAGE - a % nor::PAGE).min(data.len() - done);
            self.page_program(a as u32, &data[done..done + n])?;
            done += n;
        }
        Ok(())
    }

    pub fn sector_erase(&mut self, addr: u32) -> Result<(), BsError> {
        self.write_enable()?;
        self.bus.transfer(&Self::addr(nor::SECTOR_ERASE_4K, addr), 0)?;
        self.wait_ready().map(|_| ())
    }
}
