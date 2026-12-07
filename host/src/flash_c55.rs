//! MPC5777C C55 flash (C55FMC) erase and program through the debugger, driven from the host: the registers and
//! the array's interlock writes go over the core's Nexus 3 read/write access (e200_nexus.rs) with the core
//! halted, so nothing on the chip fetches from the flash while a partition is busy and no routine runs in
//! SRAM. MPC5777C RM Rev. 8 chapter 26 (C55FMC at 0xFFFE_8000) and chapter 25 (PFLASH).
//!
//! Erase (RM §26.6.1.3): the blocks unlocked in LOCKn, MCR[ERS], the blocks selected in SELn, an interlock
//! write to an address in one of them, MCR[EHV], MCR[DONE] polled, MCR[PEG] checked, EHV and ERS cleared,
//! the selects cleared, the locks put back as they were.
//!
//! Program (RM §26.6.1.2): MCR[PGM], then up to 128 bytes of one quad page (address bits 6:2) written as
//! 64-bit words, the first of them the interlock write, MCR[EHV], DONE polled, PEG checked, EHV cleared; then
//! the next quad page; PGM cleared at the end. Only whole erased doublewords are programmed: the RM allows
//! one program per 64-bit ECC segment between erases, and a doubleword that already holds data is refused
//! here before anything is written. Doublewords that would stay all ones are not written.
//!
//! The array is never read between an interlock write and DONE: on the MPC5777C-DEVB (2026-12-04) a program
//! whose interlock write was read back straight after it (dory's `e200 poke` and `e200 nexus write` both did)
//! latched the address (TDM_LFPAR showed it), ended with PEG set, and left the doublewords all ones.
//!
//! The blocks, their lock bits and what is refused come from the part file's `[flash_c55]` (the MPC5777C's: the
//! High blocks, the CSE's, and the UTest block refused; LowMid and Large written). A block whose OPPn bit marks it
//! one time programmable is refused whatever the file says, and only the named blocks' LOCK bits are cleared. PASS's
//! locks only act from the OEM Production life cycle on (RM §67.3.7); this module reads PASS_LCSTAT and refuses
//! to start unless it says Customer Delivery, where a failed erase or program can't lock anything for good.
//! The TDM may refuse an erase of a block in a tamper region whose diary hasn't been written (RM ch. 68); that
//! shows as PEG clear and is reported, never worked around (no diary or override writes).

use crate::clock::Instant;
use crate::dap::Error;
use crate::e200::{Jtag, Once};
use crate::e200_nexus::{Size, Step};
use crate::parts::{FlashArea, Need, PartFile};
use std::time::Duration;

/// Register offsets from the controller's base (RM §26.3)
pub mod off {
    pub const MCR: u32 = 0x00;
    pub const LOCK: u32 = 0x10;
    pub const SEL: u32 = 0x38;
    pub const OPP: u32 = 0x80;
}

pub mod mcr {
    pub const DONE: u32 = 0x0400;
    pub const PEG: u32 = 0x0200;
    pub const PGM: u32 = 0x0010;
    pub const PSUS: u32 = 0x0008;
    pub const ERS: u32 = 0x0004;
    pub const ESUS: u32 = 0x0002;
    pub const EHV: u32 = 0x0001;
}

/// One erase block: its LOCK/SEL/OPP register (0-3) and the bit in it
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Block {
    pub base: u32,
    pub size: u32,
    pub reg: u8,
    pub bit: u32,
    /// "Large 3": the `[memory] flash` region and the block's number in it
    pub name: String,
}

/// A part's C55 flash, from its part file's `[flash_c55]`
#[derive(Debug, Clone)]
pub struct C55 {
    pub part: String,
    pub regs: u32,
    pub lcstat: u32,
    pub blocks: Vec<Block>,
    pub areas: Vec<FlashArea>,
}

impl C55 {
    pub fn from_part(f: &PartFile) -> Result<C55, String> {
        let fl = f.flash_c55.as_ref().ok_or_else(|| format!("{}: the part file has no [flash_c55]", f.part.name))?;
        let mem = f.memory.as_ref().ok_or("no [memory]")?;
        let mut blocks = vec![];
        for b in &fl.blocks {
            let r = mem.flash.iter().find(|r| r.name == b.region).ok_or_else(|| format!("[flash_c55] {}: no such region", b.region))?;
            let mut a = r.base;
            let mut k = 0;
            for run in &r.sectors {
                for _ in 0..run[0] {
                    let (reg, bit) = crate::parts::c55_lock(&b.locks[k])?;
                    blocks.push(Block { base: a, size: run[1], reg, bit: 1 << bit, name: format!("{} {k}", b.region) });
                    a += run[1];
                    k += 1;
                }
            }
        }
        Ok(C55 { part: f.part.name.clone(), regs: fl.regs, lcstat: fl.lcstat, blocks, areas: fl.area.clone() })
    }

    /// The part in this run's set (tests)
    pub fn named(name: &str) -> Result<C55, String> {
        C55::from_part(&crate::parts::active().get(name).ok_or_else(|| format!("no part {name}"))?.file)
    }

    fn reg(&self, off: u32, n: u8) -> u32 {
        self.regs + off + 4 * n as u32
    }

    /// The block holding `addr`, refused unless the part file's areas say `nothing` there
    pub fn block_at(&self, addr: u32) -> Result<&Block, Error> {
        match self.areas.iter().find(|a| a.base <= addr && addr < a.end) {
            Some(a) if a.need == Need::Nothing => {}
            Some(a) => return Err(refuse(format!("{addr:#010x} is {}", a.what))),
            None => return Err(refuse(format!("{addr:#010x} isn't in an area of {}'s [flash_c55]", self.part))),
        }
        self.blocks.iter().find(|b| b.base <= addr && addr - b.base < b.size).ok_or_else(|| refuse(format!("{addr:#010x}: no block in {}'s [flash_c55]", self.part)))
    }

    /// The blocks a range touches, lowest first
    pub fn blocks_in(&self, addr: u32, len: u32) -> Result<Vec<Block>, Error> {
        if len == 0 {
            return Err(err("nothing to write".into()));
        }
        let end = addr as u64 + len as u64;
        let mut v: Vec<Block> = vec![];
        let mut a = addr as u64;
        while a < end {
            let b = self.block_at(a as u32)?.clone();
            a = b.base as u64 + b.size as u64;
            v.push(b);
        }
        Ok(v)
    }
}

fn refuse(m: String) -> Error {
    Error::Transport(format!("refused: {m}"))
}

fn err(m: String) -> Error {
    Error::Transport(m)
}

/// What an operation did, for the CLI
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Report {
    pub erased: Vec<String>,
    pub programmed_bytes: usize,
    pub quad_pages: usize,
    pub seconds: f64,
    pub mcr_after: String,
}

fn r32<J: Jtag>(o: &mut Once<J>, a: u32) -> Result<u32, Error> {
    Ok(o.nexus_read_words(a, 1, Size::Word)?[0])
}

fn w32<J: Jtag>(o: &mut Once<J>, a: u32, v: u32) -> Result<(), Error> {
    o.nexus_write_words(a, &[v], Size::Word)
}

/// The checks every operation makes first: the core halted, the life cycle Customer Delivery, the controller
/// idle, and none of `bl` one time programmable
fn preflight<J: Jtag>(o: &mut Once<J>, c: &C55, bl: &[Block]) -> Result<(), Error> {
    if !o.halted() {
        return Err(err("the core must be halted (it would fetch from a busy partition)".into()));
    }
    let lc = r32(o, c.lcstat)?;
    if lc & 7 != 0b011 {
        return Err(refuse(format!("PASS_LCSTAT {lc:#010x}: life cycle {:03b}, not Customer Delivery (011); PASS locks would act", lc & 7)));
    }
    let m = r32(o, c.regs + off::MCR)?;
    if m & (mcr::PGM | mcr::ERS | mcr::EHV | mcr::PSUS | mcr::ESUS) != 0 {
        return Err(err(format!("C55FMC_MCR {m:#010x}: an operation is already under way")));
    }
    for b in bl {
        let opp = r32(o, c.reg(off::OPP, b.reg))?;
        if opp & b.bit != 0 {
            return Err(refuse(format!("{} at {:#010x} is one time programmable (OPP{} {opp:#010x})", b.name, b.base, b.reg)));
        }
    }
    Ok(())
}

fn wait_done<J: Jtag>(o: &mut Once<J>, c: &C55, timeout: Duration, what: &str) -> Result<u32, Error> {
    let t = Instant::now();
    loop {
        let m = r32(o, c.regs + off::MCR)?;
        if m & mcr::DONE != 0 {
            return Ok(m);
        }
        if t.elapsed() > timeout {
            return Err(err(format!("{what}: MCR {m:#010x}, DONE not set in {timeout:?}")));
        }
    }
}

/// Per register (0-3), the bits of `bl` in it
fn masks(bl: &[Block]) -> [u32; 4] {
    let mut m = [0u32; 4];
    for b in bl {
        m[b.reg as usize] |= b.bit;
    }
    m
}

/// Unlock `bl` in their LOCK registers, run `f`, then put the LOCK registers back whatever happened
fn unlocked<J: Jtag, T>(o: &mut Once<J>, c: &C55, bl: &[Block], f: impl FnOnce(&mut Once<J>) -> Result<T, Error>) -> Result<T, Error> {
    let m = masks(bl);
    let mut before = [0u32; 4];
    for n in 0..4u8 {
        if m[n as usize] != 0 {
            before[n as usize] = r32(o, c.reg(off::LOCK, n))?;
            w32(o, c.reg(off::LOCK, n), before[n as usize] & !m[n as usize])?;
        }
    }
    let r = f(o);
    // the controller back to user mode before the locks go back (a LOCK write isn't taken mid-operation)
    let mcr_now = r32(o, c.regs + off::MCR).unwrap_or(0);
    if mcr_now & mcr::EHV != 0 {
        let _ = w32(o, c.regs + off::MCR, mcr_now & (mcr::PGM | mcr::ERS));
    }
    let _ = w32(o, c.regs + off::MCR, 0);
    for n in 0..4u8 {
        if m[n as usize] != 0 {
            w32(o, c.reg(off::LOCK, n), before[n as usize])?;
        }
    }
    r
}

/// Erase `bl` (one operation for all of them)
fn erase_blocks<J: Jtag>(o: &mut Once<J>, c: &C55, bl: &[Block], timeout: Duration) -> Result<(), Error> {
    let sel = masks(bl);
    let first = bl[0].base;
    let mcr_reg = c.regs + off::MCR;
    let m = unlocked(o, c, bl, |o| {
        w32(o, mcr_reg, mcr::ERS)?;
        for n in 0..4u8 {
            if sel[n as usize] != 0 {
                w32(o, c.reg(off::SEL, n), sel[n as usize])?;
            }
        }
        // the erase interlock write: any data, an address in a selected block
        o.nexus_write_words(first, &[0xFFFF_FFFF, 0xFFFF_FFFF], Size::Double)?;
        w32(o, mcr_reg, mcr::ERS | mcr::EHV)?;
        let m = wait_done(o, c, timeout, "erase")?;
        w32(o, mcr_reg, mcr::ERS)?;
        w32(o, mcr_reg, 0)?;
        for n in 0..4u8 {
            if sel[n as usize] != 0 {
                w32(o, c.reg(off::SEL, n), 0)?;
            }
        }
        Ok(m)
    })?;
    if m & mcr::PEG == 0 {
        return Err(Error::Fault(format!("erase of {}: MCR {m:#010x}, PEG clear (a lock, a tamper region, or the TDM refused it)", names(bl))));
    }
    Ok(())
}

/// Erase the blocks starting at each of `addrs` (each a block's first address)
pub fn erase<J: Jtag>(o: &mut Once<J>, c: &C55, addrs: &[u32], timeout: Duration) -> Result<Report, Error> {
    let t = Instant::now();
    let mut bl: Vec<Block> = vec![];
    for &a in addrs {
        let b = c.block_at(a)?.clone();
        if b.base != a {
            return Err(refuse(format!("{a:#010x} isn't the start of a block ({} starts at {:#010x})", b.name, b.base)));
        }
        if !bl.contains(&b) {
            bl.push(b);
        }
    }
    if bl.is_empty() {
        return Err(err("no block named".into()));
    }
    preflight(o, c, &bl)?;
    erase_blocks(o, c, &bl, timeout)?;
    for b in &bl {
        let w = o.nexus_read_words(b.base, (b.size / 4) as usize, Size::Double)?;
        if let Some(k) = w.iter().position(|&x| x != 0xFFFF_FFFF) {
            return Err(Error::Fault(format!("{} reads {:#010x} at {:#010x} after the erase", b.name, w[k], b.base + 4 * k as u32)));
        }
    }
    Ok(Report { erased: bl.iter().map(|b| format!("{} {:#010x}", b.name, b.base)).collect(), seconds: t.elapsed().as_secs_f64(), mcr_after: format!("{:#010x}", r32(o, c.regs + off::MCR)?), ..Default::default() })
}

/// Program one doubleword at `addr` whatever it holds now: the cells only go 1 --> 0, so over data already there it
/// leaves the AND of the two, data and ECC alike, which is how an ECC error is made on purpose (`e200 ecc-inject`,
/// a scratch block only). Returns MCR after the operation (PEG checked by program_dws)
pub fn overprogram<J: Jtag>(o: &mut Once<J>, c: &C55, addr: u32, dw: [u32; 2], timeout: Duration) -> Result<u32, Error> {
    if addr & 7 != 0 {
        return Err(err(format!("{addr:#010x} isn't a doubleword")));
    }
    let b = c.block_at(addr)?.clone();
    preflight(o, c, std::slice::from_ref(&b))?;
    program_dws(o, c, std::slice::from_ref(&b), addr, &dw, &[0], timeout)?;
    r32(o, c.regs + off::MCR)
}

fn names(bl: &[Block]) -> String {
    bl.iter().map(|b| format!("{} {:#010x}", b.name, b.base)).collect::<Vec<_>>().join(", ")
}

/// Program doublewords `todo` (indices into `words`, ascending) at `addr`. A quad page is two batches of scans:
/// MCR <- PGM (which also ends the previous page's EHV) and the page's data, consecutive doublewords as one
/// block access, the first of them the interlock write; then MCR <- PGM|EHV with MCR read back. DONE is polled
/// only if that read didn't show it. The caller has checked each doubleword is erased.
fn program_dws<J: Jtag>(o: &mut Once<J>, c: &C55, bl: &[Block], addr: u32, words: &[u32], todo: &[usize], timeout: Duration) -> Result<usize, Error> {
    let mcr_reg = c.regs + off::MCR;
    let mut pages = 0;
    unlocked(o, c, bl, |o| {
        if let Some(n) = program_engine(o, mcr_reg, addr, words, todo, timeout) {
            return n.map(|n| pages = n);
        }
        let mut i = 0;
        while i < todo.len() {
            let qp = (addr + 8 * todo[i] as u32) & !0x7F;
            let mut j = i;
            while j < todo.len() && (addr + 8 * todo[j] as u32) & !0x7F == qp {
                j += 1;
            }
            let pgm = [mcr::PGM];
            let mut writes: Vec<(u32, Size, &[u32])> = vec![(mcr_reg, Size::Word, &pgm)];
            let mut k = i;
            while k < j {
                let mut e = k + 1;
                while e < j && todo[e] == todo[e - 1] + 1 {
                    e += 1;
                }
                let (d0, d1) = (todo[k], todo[e - 1] + 1);
                writes.push((addr + 8 * d0 as u32, Size::Double, &words[2 * d0..2 * d1]));
                k = e;
            }
            // nothing reads the array until DONE: the batch's only read is MCR
            o.nexus_batch(&writes, None)?;
            let mut m = o.nexus_batch(&[(mcr_reg, Size::Word, &[mcr::PGM | mcr::EHV])], Some(mcr_reg))?.unwrap_or(0);
            if m & mcr::DONE == 0 {
                m = wait_done(o, c, timeout, "program")?;
            }
            if m & mcr::PEG == 0 {
                w32(o, mcr_reg, mcr::PGM)?;
                w32(o, mcr_reg, 0)?;
                return Err(Error::Fault(format!("program of the quad page at {qp:#010x}: MCR {m:#010x}, PEG clear")));
            }
            pages += 1;
            i = j;
        }
        o.nexus_batch(&[(mcr_reg, Size::Word, &[mcr::PGM]), (mcr_reg, Size::Word, &[0])], None)?;
        Ok(())
    })?;
    Ok(pages)
}

/// The quad pages of `todo` (doubleword indices from `addr`, ascending) and each one's runs of doublewords:
/// (page address, [(first doubleword, one past the last)])
fn quad_pages(addr: u32, todo: &[usize]) -> Vec<(u32, Vec<(usize, usize)>)> {
    let mut out: Vec<(u32, Vec<(usize, usize)>)> = vec![];
    for &d in todo {
        let qp = (addr + 8 * d as u32) & !0x7F;
        match out.last_mut() {
            Some((p, runs)) if *p == qp => match runs.last_mut() {
                Some(r) if r.1 == d => r.1 = d + 1,
                _ => runs.push((d, d + 1)),
            },
            _ => out.push((qp, vec![(d, d + 1)])),
        }
    }
    out
}

/// [`program_dws`] on a probe with an engine: each quad page is MCR <- PGM, its doublewords, MCR <- PGM|EHV, then
/// the probe polls MCR for DONE and reads it once more, so a script of about 20 pages is one USB round trip (the
/// two-batch way costs two a page). None: no engine. The pages after a failing one have been programmed when it
/// shows; the error names the first.
fn program_engine<J: Jtag>(o: &mut Once<J>, mcr_reg: u32, addr: u32, words: &[u32], todo: &[usize], timeout: Duration) -> Option<Result<usize, Error>> {
    let pages = quad_pages(addr, todo);
    let (pgm, ehv) = ([mcr::PGM], [mcr::PGM | mcr::EHV]);
    let steps: Vec<Step> = pages
        .iter()
        .map(|(_, runs)| {
            let mut writes: Vec<(u32, Size, &[u32])> = vec![(mcr_reg, Size::Word, &pgm)];
            writes.extend(runs.iter().map(|&(d0, d1)| (addr + 8 * d0 as u32, Size::Double, &words[2 * d0..2 * d1])));
            writes.push((mcr_reg, Size::Word, &ehv));
            Step { writes, poll: mcr_reg, mask: mcr::DONE }
        })
        .collect();
    let mcrs = match o.nexus_steps(&steps, timeout)? {
        Ok(m) => m,
        Err(e) => return Some(Err(e)),
    };
    for ((qp, _), m) in pages.iter().zip(&mcrs) {
        if m & mcr::PEG == 0 {
            return Some(Err(Error::Fault(format!("program of the quad page at {qp:#010x}: MCR {m:#010x}, PEG clear"))));
        }
    }
    Some(o.nexus_batch(&[(mcr_reg, Size::Word, &pgm), (mcr_reg, Size::Word, &[0])], None).map(|_| pages.len()))
}

/// What `dory flash` does to each block a write touches
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// already holds the new bytes
    Same,
    /// only erased doublewords change: programmed in place
    Program,
    /// a doubleword that holds data changes: the block erased, then its new contents (the old bytes outside the
    /// image kept) programmed
    Erase,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BlockPlan {
    pub name: String,
    pub base: u32,
    pub size: u32,
    pub action: Action,
    /// doublewords to program
    pub doublewords: usize,
    /// what was read of the block: the image's doublewords in it, or the whole block when it is to be erased
    #[serde(skip)]
    seg: u32,
    #[serde(skip)]
    old: Vec<u8>,
    #[serde(skip)]
    new: Vec<u8>,
}

/// What `dory flash` did
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct FlashReport {
    pub blocks: Vec<BlockPlan>,
    /// bytes read to plan and to check, and the seconds each took
    pub bytes_read: usize,
    pub bytes_programmed: usize,
    pub quad_pages: usize,
    pub read_s: f64,
    pub erase_s: f64,
    pub program_s: f64,
    pub verify_s: f64,
}

/// Big-endian words of `b` (a whole number of words)
fn be(b: &[u8]) -> Vec<u32> {
    b.chunks(4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn read_bytes<J: Jtag>(o: &mut Once<J>, a: u32, n: u32) -> Result<Vec<u8>, Error> {
    if n == 0 {
        return Ok(vec![]);
    }
    Ok(o.nexus_read_words(a, (n / 4) as usize, Size::Double)?.iter().flat_map(|w| w.to_be_bytes()).collect())
}

/// The blocks `image` at `addr` touches, each with what it would need. Reads the image's doublewords, and the rest
/// of a block only when it is to be erased (its bytes outside the image are kept). Reads only; the core may run.
pub fn plan<J: Jtag>(o: &mut Once<J>, c: &C55, addr: u32, image: &[u8]) -> Result<Vec<BlockPlan>, Error> {
    let bl = c.blocks_in(addr, image.len() as u32)?;
    let s0 = addr & !7;
    let e0 = ((addr as u64 + image.len() as u64 + 7) & !7) as u32;
    let old = read_bytes(o, s0, e0 - s0)?;
    let mut new = old.clone();
    let k = (addr - s0) as usize;
    new[k..k + image.len()].copy_from_slice(image);
    let mut out = vec![];
    for b in &bl {
        let (lo, hi) = (s0.max(b.base), e0.min(b.base + b.size));
        let (ob, nb) = (&old[(lo - s0) as usize..(hi - s0) as usize], &new[(lo - s0) as usize..(hi - s0) as usize]);
        // one program per ECC segment between erases: a doubleword that changes and holds data needs the erase
        let erase = ob.chunks(8).zip(nb.chunks(8)).any(|(od, nd)| od != nd && od.iter().any(|&x| x != 0xFF));
        let action = if ob == nb { Action::Same } else if erase { Action::Erase } else { Action::Program };
        let (seg, ob, nb) = if erase {
            let mut whole = read_bytes(o, b.base, lo - b.base)?;
            let mut neww = whole.clone();
            whole.extend_from_slice(ob);
            neww.extend_from_slice(nb);
            let tail = read_bytes(o, hi, b.base + b.size - hi)?;
            whole.extend_from_slice(&tail);
            neww.extend_from_slice(&tail);
            (b.base, whole, neww)
        } else {
            (lo, ob.to_vec(), nb.to_vec())
        };
        let doublewords = match action {
            Action::Same => 0,
            Action::Program => ob.chunks(8).zip(nb.chunks(8)).filter(|(a, b)| a != b).count(),
            Action::Erase => nb.chunks(8).filter(|d| d.iter().any(|&x| x != 0xFF)).count(),
        };
        out.push(BlockPlan { name: b.name.clone(), base: b.base, size: b.size, action, doublewords, seg, old: ob, new: nb });
    }
    Ok(out)
}

/// `dory flash FILE ADDR` on a C55: plan, erase the blocks that need it, program what changes, read back what was
/// planned (the image's doublewords; an erased block whole). The core must be halted.
pub fn flash<J: Jtag>(o: &mut Once<J>, c: &C55, addr: u32, image: &[u8], timeout: Duration) -> Result<FlashReport, Error> {
    let t = Instant::now();
    let bl = c.blocks_in(addr, image.len() as u32)?;
    preflight(o, c, &bl)?;
    let plans = plan(o, c, addr, image)?;
    let mut r = FlashReport { read_s: t.elapsed().as_secs_f64(), ..Default::default() };
    r.bytes_read = plans.iter().map(|p| p.old.len()).sum();
    let to_erase: Vec<Block> = bl.iter().zip(&plans).filter(|(_, p)| p.action == Action::Erase).map(|(b, _)| b.clone()).collect();
    if !to_erase.is_empty() {
        let t = Instant::now();
        erase_blocks(o, c, &to_erase, timeout.max(Duration::from_secs(10)))?;
        r.erase_s = t.elapsed().as_secs_f64();
    }
    let t = Instant::now();
    for (b, p) in bl.iter().zip(&plans) {
        let (ob, nb) = (&p.old, &p.new);
        let todo: Vec<usize> = match p.action {
            Action::Same => continue,
            Action::Erase => (0..nb.len() / 8).filter(|&d| nb[8 * d..8 * d + 8].iter().any(|&x| x != 0xFF)).collect(),
            Action::Program => (0..nb.len() / 8).filter(|&d| nb[8 * d..8 * d + 8] != ob[8 * d..8 * d + 8]).collect(),
        };
        if todo.is_empty() {
            continue;
        }
        r.quad_pages += program_dws(o, c, std::slice::from_ref(b), p.seg, &be(nb), &todo, timeout)?;
        r.bytes_programmed += 8 * todo.len();
    }
    r.program_s = t.elapsed().as_secs_f64();
    let t = Instant::now();
    for p in plans.iter().filter(|p| p.action != Action::Same) {
        let back = read_bytes(o, p.seg, p.new.len() as u32)?;
        r.bytes_read += back.len();
        if let Some(k) = (0..back.len()).find(|&k| back[k] != p.new[k]) {
            return Err(Error::Fault(format!("{:#010x} reads {:#04x} after the write, not {:#04x}", p.seg + k as u32, back[k], p.new[k])));
        }
    }
    r.verify_s = t.elapsed().as_secs_f64();
    r.blocks = plans;
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;
    use crate::fake_e200::FakeE200;

    fn z7() -> Once<Dap<FakeE200>> {
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o
    }

    fn c() -> C55 {
        C55::named("mpc5777c").unwrap()
    }

    const T: Duration = Duration::from_millis(200);

    fn bytes(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|x| x.to_be_bytes()).collect()
    }

    #[test]
    fn flash_programs_then_erases_only_when_it_must() {
        let (mut o, c) = (z7(), c());
        let w: Vec<u32> = (0..40u32).map(|k| 0xA500_0000 | (k * 0x10203)).collect();
        let r = flash(&mut o, &c, 0x0080_1000, &bytes(&w), T).unwrap();
        assert_eq!(r.blocks[0].action, Action::Program);
        assert_eq!((r.bytes_programmed, r.quad_pages, o.j.transport.c55.erases), (160, 2, 0));
        // a write into erased space reads the image's bytes twice (plan, read back), not the 256 KB block
        assert_eq!(r.bytes_read, 2 * 160);
        assert_eq!(o.nexus_read_words(0x0080_1000, 40, Size::Word).unwrap(), w);
        let k = o.j.transport.c55.clone();
        assert_eq!((k.lock0, k.lock2, k.mcr), (0xBFFF_FFFF, 0xFFFF_FFFF, 0x600), "locks back, controller idle");
        // the same again: nothing written
        let r = flash(&mut o, &c, 0x0080_1000, &bytes(&w), T).unwrap();
        assert_eq!((r.blocks[0].action, r.bytes_programmed), (Action::Same, 0));
        // a changed word over data: the block erased, the bytes outside the image kept
        let r = flash(&mut o, &c, 0x0080_1004, &[1, 2, 3, 4], T).unwrap();
        assert_eq!(r.blocks[0].action, Action::Erase);
        assert_eq!(o.j.transport.c55.erases, 1);
        assert_eq!(r.bytes_read, 2 * 0x4_0000, "the image and the rest of its block (kept bytes), then the block read back");
        let mut want = w.clone();
        want[1] = 0x0102_0304;
        assert_eq!(o.nexus_read_words(0x0080_1000, 40, Size::Word).unwrap(), want);
        assert_eq!(o.j.transport.c55.lock2, 0xFFFF_FFFF);
    }

    #[test]
    fn the_engine_programs_quad_pages_polling_done_on_the_probe() {
        use crate::e200_fast::{EngineJtag, ModelRunner, Runner};
        /// ModelRunner, counting the scripts
        struct Counting(usize);
        impl<T: crate::dap::Transport> Runner<T> for Counting {
            fn run(&mut self, t: &mut T, s: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
                self.0 += 1;
                ModelRunner.run(t, s)
            }
        }
        let mut f = FakeE200::new_z7();
        f.max_request = 1040;
        f.c55.busy = 3;
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(EngineJtag { dap: d, runner: Counting(0), off: false }, true).unwrap();
        o.halt().unwrap();
        let c = c();
        let mut img: Vec<u8> = (0..70 * 128 - 40).map(|k| (k * 7 + 3) as u8).collect();
        img[200..216].fill(0xFF);
        let todo: Vec<usize> = (0..img.len() / 8).filter(|&d| img[8 * d..8 * d + 8] != [0xFF; 8]).collect();
        let bl = c.blocks_in(0x0080_1010, img.len() as u32).unwrap();
        let n = program_dws(&mut o, &c, &bl, 0x0080_1010, &be(&img), &todo, T).unwrap();
        assert_eq!((n, o.j.runner.0), (70, 4), "70 quad pages in four scripts");
        erase(&mut o, &c, &[0x0080_0000], T).unwrap();
        o.j.dap.transport.c55.programs = 0;
        // the same through dory flash: more than one script's worth, a gap in one page and a partial page at each end
        let r = flash(&mut o, &c, 0x0080_1010, &img, T).unwrap();
        assert_eq!((r.blocks[0].action, r.quad_pages), (Action::Program, 70));
        assert_eq!(o.nexus_read_words(0x0080_1010, img.len() / 4, Size::Word).unwrap(), be(&img));
        let k = &o.j.dap.transport.c55;
        assert_eq!((k.programs, k.polls_max, k.mcr), (70, 3, 0x600), "DONE polled through the busy reads, the controller left idle");
        // a page that doesn't program (over data in an over-program protected block) stops it with the page named
        let mut img2 = img.clone();
        img2[300] = 0xFF;
        let mut o2 = o;
        o2.j.dap.transport.c55.busy = 0;
        o2.j.dap.transport.c55.opp2 = 1;
        let e = format!("{:?}", program_dws(&mut o2, &c, &c.blocks_in(0x0080_1010, img2.len() as u32).unwrap(), 0x0080_1010, &be(&img2), &[37], T));
        assert!(e.contains("PEG clear") && e.contains("0x00801100"), "{e}");
    }

    #[test]
    fn a_write_across_two_blocks_and_lowmid() {
        let (mut o, c) = (z7(), c());
        let img: Vec<u8> = (0..64u8).collect();
        let r = flash(&mut o, &c, 0x0083_FFE0, &img, T).unwrap();
        assert_eq!(r.blocks.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Large 0", "Large 1"]);
        assert_eq!(o.nexus_read_words(0x0083_FFE0, 16, Size::Word).unwrap(), be(&img));
        // Mid 1: LOCK0 bit 1
        flash(&mut o, &c, 0x0003_0000, &[0, 0, 0, 1, 0, 0, 0, 2], T).unwrap();
        assert_eq!(o.nexus_read_words(0x0003_0000, 2, Size::Word).unwrap(), [1, 2]);
        assert_eq!(o.j.transport.c55.lock0, 0xBFFF_FFFF);
        let r = erase(&mut o, &c, &[0x0080_0000, 0x0084_0000], T).unwrap();
        assert_eq!(r.erased, ["Large 0 0x00800000", "Large 1 0x00840000"]);
        assert_eq!(o.nexus_read_words(0x0083_FFE0, 16, Size::Word).unwrap(), [0xFFFF_FFFF; 16]);
    }

    /// The DEVB's lesson as the fake has it: an array read between the interlock write and EHV leaves the program
    /// writing ones, PEG set all the same. program_dws never reads there; this is the control.
    #[test]
    fn a_read_before_ehv_loses_the_data() {
        let (mut o, c) = (z7(), c());
        w32(&mut o, c.reg(off::LOCK, 2), 0xFFFF_FFFE).unwrap();
        w32(&mut o, c.regs, mcr::PGM).unwrap();
        o.nexus_write_words(0x0080_2000, &[0x1234_5678, 0x9ABC_DEF0], Size::Double).unwrap();
        o.nexus_read_words(0x0080_2000, 2, Size::Double).unwrap();
        w32(&mut o, c.regs, mcr::PGM | mcr::EHV).unwrap();
        assert_ne!(r32(&mut o, c.regs).unwrap() & mcr::PEG, 0);
        w32(&mut o, c.regs, mcr::PGM).unwrap();
        w32(&mut o, c.regs, 0).unwrap();
        assert_eq!(o.nexus_read_words(0x0080_2000, 2, Size::Word).unwrap(), [0xFFFF_FFFF; 2]);
        assert_eq!(o.j.transport.c55.lfpar, 0x0080_2000);
    }

    #[test]
    fn what_is_refused_before_any_write() {
        let (mut o, c) = (z7(), c());
        o.j.transport.c55.opp2 = 1;
        assert!(format!("{:?}", erase(&mut o, &c, &[0x0080_0000], T)).contains("one time programmable"));
        o.j.transport.c55.opp2 = 0;
        o.j.transport.c55.lcstat = 0x8000_0002;
        assert!(format!("{:?}", flash(&mut o, &c, 0x0080_0000, &[1; 8], T)).contains("Customer Delivery"));
        o.j.transport.c55.lcstat = 0x8000_0003;
        assert!(format!("{:?}", erase(&mut o, &c, &[0x0060_0000], T)).contains("CSE"));
        assert!(format!("{:?}", flash(&mut o, &c, 0x0040_0000, &[1; 8], T)).contains("UTest"));
        assert!(format!("{:?}", erase(&mut o, &c, &[0x0080_0100], T)).contains("isn't the start of a block"));
        // a write running off the end of Large
        assert!(format!("{:?}", flash(&mut o, &c, 0x00FF_FFF8, &[1; 16], T)).contains("refused"));
        assert_eq!((o.j.transport.c55.programs, o.j.transport.c55.erases), (0, 0));
        // a running core
        o.resume().unwrap();
        assert!(format!("{:?}", erase(&mut o, &c, &[0x0080_0000], T)).contains("halted"));
        assert_eq!(o.j.transport.c55.erases, 0);
    }

    #[test]
    fn the_block_map_from_the_part_file() {
        let c = c();
        assert_eq!(c.blocks.len(), 36);
        assert_eq!(c.block_at(0x0080_0000).unwrap().bit, 1);
        assert_eq!(c.block_at(0x0084_0010).unwrap().bit, 2);
        assert_eq!(c.block_at(0x00FF_FFFC).unwrap().bit, 1 << 31);
        assert_eq!(c.block_at(0x0000_0000).unwrap().bit, 1 << 16);
        assert_eq!(c.block_at(0x0003_FFFC).unwrap().bit, 1 << 1);
        for a in [0x0040_0000u32, 0x0060_0000, 0x0060_4000, 0x0004_0000, 0x0100_0000, 0x4000_0000] {
            assert!(format!("{:?}", c.block_at(a)).contains("refused"), "{a:#x}");
        }
    }
}
