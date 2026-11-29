//! STM32F4 flash programming through Dory (dulse-design docs/142 §142.4), the bench path until generated flash
//! algorithms exist (docs/141 §141.6):
//!
//! 1. Read what the touched sectors hold now (the engine's fast read).
//! 2. Plan with flashplan.rs (a partly covered sector keeps the rest of its contents): skip a sector that already
//!    holds its new contents, only erase one whose new contents are blank, program a blank one without erasing,
//!    and leave out the 256-byte pages that are all 0xFF.
//! 3. Program with a routine in target SRAM (flash/f4_prog.c) from two 16 KB buffers: while the core programs
//!    one, the engine fills the other.
//! 4. Read the sectors back and compare.
//!
//! Registers: RM0090 rev 22 §3.9 (FLASH_KEYR 0x40023C04, FLASH_SR 0x40023C0C, FLASH_CR 0x40023C10). The sector
//! layout is the STM32F42x/43x's bank 1 (§3.3 Table 6): 4 x 16 KB, 64 KB, 7 x 128 KB from 0x08000000. Bank 2 is
//! left out until its SNB numbering is checked on the bench.

use crate::adi::DP_SELECT;
use crate::cortexm::*;
use crate::dap::{Access, Dap, Error, Transport};
use crate::engine::{self, transfer, Script, CSW_WORD_INC, NO_EMIT};
use crate::usb::DoryIface;
use std::time::{Duration, Instant};

#[allow(clippy::all)]
mod routine {
    include!("../flash/f4_prog.rs");
}

pub const KEYR: u32 = 0x4002_3C04;
pub const SR: u32 = 0x4002_3C0C;
pub const CR: u32 = 0x4002_3C10;
const SR_BSY: u32 = 1 << 16;
const SR_ERR: u32 = 0xF2;
const CR_SER: u32 = 1 << 1;
const CR_STRT: u32 = 1 << 16;
const CR_LOCK: u32 = 1 << 31;
const PSIZE_X32: u32 = 2 << 8;

/// (sector number for SNB, start, size): bank 1 of the STM32F42x/43x
pub fn bank1() -> Vec<(u32, u32, u32)> {
    let mut v = vec![];
    let mut a = 0x0800_0000;
    for (i, size) in [16, 16, 16, 16, 64, 128, 128, 128, 128, 128, 128, 128].iter().enumerate() {
        v.push((i as u32, a, size * 1024));
        a += size * 1024;
    }
    v
}

const BUF: [u32; 2] = [0x2000_1000, 0x2000_5000];
const BUF_BYTES: usize = 16 * 1024;
const STACK_TOP: u32 = 0x2000_F000;

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub sectors_same: Vec<u32>,
    pub sectors_erase_only: Vec<u32>,
    pub sectors_programmed: Vec<u32>,
    /// programmed without an erase: they were blank
    pub sectors_program_only: Vec<u32>,
    pub bytes_written: u64,
    pub blank_pages_left_out: u32,
    pub read_s: f64,
    pub erase_s: f64,
    pub program_s: f64,
    pub verify_s: f64,
}

fn unlock<T: Transport>(dap: &mut Dap<T>) -> Result<(), Error> {
    if read32(dap, CR)? & CR_LOCK != 0 {
        write32(dap, KEYR, 0x4567_0123)?;
        write32(dap, KEYR, 0xCDEF_89AB)?;
    }
    if read32(dap, CR)? & CR_LOCK != 0 {
        return Err(Error::Transport("FLASH_CR stayed locked after the key sequence".into()));
    }
    Ok(())
}

fn wait_not_busy<T: Transport>(dap: &mut Dap<T>, timeout: Duration) -> Result<u32, Error> {
    let t = Instant::now();
    loop {
        let sr = read32(dap, SR)?;
        if sr & SR_BSY == 0 {
            return Ok(sr);
        }
        if t.elapsed() > timeout {
            return Err(Error::Transport(format!("flash still busy after {:?} (FLASH_SR {sr:#010x})", timeout)));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn erase_sector<T: Transport>(dap: &mut Dap<T>, snb: u32) -> Result<(), Error> {
    wait_not_busy(dap, Duration::from_secs(1))?;
    write32(dap, SR, SR_ERR | 1)?;
    write32(dap, CR, PSIZE_X32 | CR_SER | (snb << 3))?;
    write32(dap, CR, PSIZE_X32 | CR_SER | (snb << 3) | CR_STRT)?;
    let sr = wait_not_busy(dap, Duration::from_secs(5))?;
    write32(dap, CR, 0)?;
    if sr & SR_ERR != 0 {
        return Err(Error::Transport(format!("erase of sector {snb}: FLASH_SR {sr:#010x}")));
    }
    Ok(())
}

/// Fill a target RAM buffer through the engine: 1 KB block writes in one script
fn fill<T: Transport>(_dap: &mut Dap<T>, d: &mut DoryIface, at: u32, words: &[u32]) -> Result<(), Error> {
    let mut s = Script::new();
    s.dap(NO_EMIT, &transfer(&[Access::DpWrite(DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD_INC)]));
    for (k, chunk) in words.chunks(256).enumerate() {
        s.dap(NO_EMIT, &transfer(&[Access::ApWrite(0x4, at + 1024 * k as u32)]));
        let mut cmd = vec![0x06, 0];
        cmd.extend((chunk.len() as u16).to_le_bytes());
        cmd.push(Access::ApWrite(0xC, 0).request_byte());
        for w in chunk {
            cmd.extend(w.to_le_bytes());
        }
        // emit the block write's response, to see its status
        s.dap(0, &cmd);
    }
    for r in crate::doctor::run_collect(d, &s.0)? {
        if r.len() < 4 || r[3] & 0x07 != 1 {
            return Err(Error::Transport(format!("buffer write at {at:#010x} failed: {r:02x?}")));
        }
    }
    Ok(())
}

fn start_prog<T: Transport>(dap: &mut Dap<T>, dst: u32, src: u32, n: u32) -> Result<(), Error> {
    write_reg(dap, 0, dst)?;
    write_reg(dap, 1, src)?;
    write_reg(dap, 2, n)?;
    write_reg(dap, REG_SP, STACK_TOP)?;
    write_reg(dap, REG_LR, routine::STOP | 1)?;
    write_reg(dap, REG_PC, routine::PROG)?;
    write_reg(dap, REG_XPSR, 1 << 24)?;
    write32(dap, DFSR, 0x1F)?;
    resume(dap)
}

fn wait_prog<T: Transport>(dap: &mut Dap<T>) -> Result<(), Error> {
    let t = Instant::now();
    while read32(dap, DHCSR)? & S_HALT == 0 {
        if t.elapsed() > Duration::from_secs(10) {
            halt(dap)?;
            return Err(Error::Transport("the flash routine did not finish in 10 s".into()));
        }
    }
    let r0 = read_reg(dap, 0)?;
    if r0 != 0 {
        return Err(Error::Transport(format!("the flash routine stopped with FLASH_SR errors {r0:#04x}")));
    }
    Ok(())
}

/// Program `image` at `addr` (bank 1 only), reading first and skipping what is already there
pub fn flash<T: Transport>(dap: &mut Dap<T>, d: &mut DoryIface, addr: u32, image: &[u8]) -> Result<Report, Error> {
    use crate::flashplan::{self, Action, Current, Outside, Sector};
    let mut rep = Report::default();
    let end = addr + image.len() as u32;
    let touched: Vec<(u32, u32, u32)> = bank1().into_iter().filter(|(_, a, n)| *a < end && a + n > addr).collect();
    if touched.is_empty() || end > 0x0810_0000 || addr < 0x0800_0000 {
        return Err(Error::Transport(format!("{addr:#010x}..{end:#010x} is not inside bank 1 (0x08000000-0x080FFFFF)")));
    }
    let first = touched[0].1;
    let span = touched.iter().map(|t| t.2).sum::<u32>();
    reset_halt(dap)?;
    // 1. what is there now
    let t = Instant::now();
    let old = read_bytes(d, first, span)?;
    rep.read_s = t.elapsed().as_secs_f64();
    // 2. the plan, and each sector's new contents
    let layout: Vec<Sector> = touched.iter().map(|&(_, a, n)| Sector { addr: a, size: n }).collect();
    let plan = flashplan::plan(&layout, Current::Bytes(&old), addr, image, 256, Outside::Keep).map_err(|e| Error::Transport(format!("flash plan: {e:?}")))?;
    let mut new = old.clone();
    new[(addr - first) as usize..(end - first) as usize].copy_from_slice(image);
    // erase what the plan erases
    let t = Instant::now();
    unlock(dap)?;
    let mut writes = vec![];
    for (sp, &(snb, _, _)) in plan.sectors.iter().zip(&touched) {
        match sp.action {
            Action::Skip => rep.sectors_same.push(snb),
            Action::EraseOnly => {
                erase_sector(dap, snb)?;
                rep.sectors_erase_only.push(snb);
            }
            Action::ProgramOnly => rep.sectors_program_only.push(snb),
            Action::EraseProgram => {
                erase_sector(dap, snb)?;
                rep.sectors_programmed.push(snb);
            }
        }
        rep.blank_pages_left_out += sp.blank_pages;
        writes.extend(sp.writes.iter().copied());
    }
    rep.erase_s = t.elapsed().as_secs_f64();
    // 3. program the plan's writes, double-buffered, in pieces of at most one buffer
    let t = Instant::now();
    let mut chunks = vec![];
    for (a, n) in writes {
        let mut off = a;
        while off < a + n {
            let len = (a + n - off).min(BUF_BYTES as u32);
            let bytes = &new[(off - first) as usize..(off - first + len) as usize];
            chunks.push((off, bytes.chunks(4).map(|c| {
                let mut b = [0xFFu8; 4];
                b[..c.len()].copy_from_slice(c);
                u32::from_le_bytes(b)
            }).collect::<Vec<u32>>()));
            rep.bytes_written += len as u64;
            off += len;
        }
    }
    if !chunks.is_empty() {
        write_words(dap, routine::ORIGIN, &routine::CODE.chunks(4).map(|c| {
            let mut b = [0u8; 4];
            b[..c.len()].copy_from_slice(c);
            u32::from_le_bytes(b)
        }).collect::<Vec<_>>())?;
        fill(dap, d, BUF[0], &chunks[0].1)?;
        for i in 0..chunks.len() {
            let (dst, c) = &chunks[i];
            start_prog(dap, *dst, BUF[i % 2], c.len() as u32)?;
            if let Some((_, next)) = chunks.get(i + 1) {
                fill(dap, d, BUF[(i + 1) % 2], next)?;
            }
            wait_prog(dap)?;
        }
    }
    rep.program_s = t.elapsed().as_secs_f64();
    // 4. verify
    let t = Instant::now();
    let got = read_bytes(d, first, span)?;
    if got != new {
        let k = got.iter().zip(&new).position(|(x, y)| x != y).unwrap_or(0);
        return Err(Error::Transport(format!("verify: {:#010x} reads {:#04x}, should be {:#04x}", first + k as u32, got[k], new[k])));
    }
    rep.verify_s = t.elapsed().as_secs_f64();
    Ok(rep)
}

/// `n` bytes from `addr` (both word aligned) through the engine's fast read
fn read_bytes(d: &mut DoryIface, addr: u32, n: u32) -> Result<Vec<u8>, Error> {
    let mut s = Script::new();
    engine::read_script(&mut s, 0, addr, n / 4, false);
    let mut out = vec![];
    for r in crate::doctor::run_collect(d, &s.0)? {
        for w in engine::block_words(&r)? {
            out.extend(w.to_le_bytes());
        }
    }
    Ok(out)
}
