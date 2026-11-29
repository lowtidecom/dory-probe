//! STM32F4 flash programming through Dory (dulse-design docs/142 §142.4), the bench path until generated flash
//! algorithms exist (docs/141 §141.6):
//!
//! 1. Read what each touched sector holds now (the engine's fast read) and lay the image over it, so a partly
//!    covered sector keeps the rest of its contents.
//! 2. Skip each sector whose new contents equal the old; erase each that changes; program only the words that
//!    aren't 0xFFFFFFFF after the erase.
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
    pub words_written: usize,
    pub words_skipped_ff: usize,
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
    let mut rep = Report::default();
    let end = addr + image.len() as u32;
    let sectors: Vec<(u32, u32, u32)> = bank1().into_iter().filter(|(_, a, n)| *a < end && a + n > addr).collect();
    if sectors.is_empty() || end > 0x0810_0000 || addr < 0x0800_0000 {
        return Err(Error::Transport(format!("{addr:#010x}..{end:#010x} is not inside bank 1 (0x08000000-0x080FFFFF)")));
    }
    reset_halt(dap)?;
    // 1. what is there now, and what each sector should hold
    let t = Instant::now();
    let mut plan = vec![];
    for &(snb, a, n) in &sectors {
        let mut s = Script::new();
        engine::read_script(&mut s, 0, a, n / 4, false);
        let mut old = vec![];
        for r in crate::doctor::run_collect(d, &s.0)? {
            old.extend(engine::block_words(&r)?);
        }
        let mut new = old.clone();
        for (i, w) in new.iter_mut().enumerate() {
            let wa = a + 4 * i as u32;
            if wa >= addr && wa + 4 <= end {
                let o = (wa - addr) as usize;
                *w = u32::from_le_bytes([image[o], image[o + 1], image[o + 2], image[o + 3]]);
            } else if wa < end && wa + 4 > addr {
                // a word the image covers only in part
                let mut b = w.to_le_bytes();
                for (k, byte) in b.iter_mut().enumerate() {
                    let ba = wa + k as u32;
                    if ba >= addr && ba < end {
                        *byte = image[(ba - addr) as usize];
                    }
                }
                *w = u32::from_le_bytes(b);
            }
        }
        plan.push((snb, a, old, new));
    }
    rep.read_s = t.elapsed().as_secs_f64();
    // 2. erase what changes
    let t = Instant::now();
    unlock(dap)?;
    let mut to_program = vec![];
    for (snb, a, old, new) in &plan {
        if old == new {
            rep.sectors_same.push(*snb);
            continue;
        }
        erase_sector(dap, *snb)?;
        if new.iter().all(|w| *w == 0xFFFF_FFFF) {
            rep.sectors_erase_only.push(*snb);
        } else {
            rep.sectors_programmed.push(*snb);
            rep.words_written += new.iter().filter(|w| **w != 0xFFFF_FFFF).count();
            rep.words_skipped_ff += new.iter().filter(|w| **w == 0xFFFF_FFFF).count();
            to_program.push((*a, new.clone()));
        }
    }
    rep.erase_s = t.elapsed().as_secs_f64();
    // 3. program, double-buffered
    let t = Instant::now();
    if !to_program.is_empty() {
        write_words(dap, routine::ORIGIN, &routine::CODE.chunks(4).map(|c| {
            let mut b = [0u8; 4];
            b[..c.len()].copy_from_slice(c);
            u32::from_le_bytes(b)
        }).collect::<Vec<_>>())?;
        let mut chunks = vec![];
        for (a, new) in &to_program {
            for (k, c) in new.chunks(BUF_BYTES / 4).enumerate() {
                chunks.push((a + (k * BUF_BYTES) as u32, c.to_vec()));
            }
        }
        // chunks that are all 0xFF need nothing after the erase
        chunks.retain(|(_, c)| c.iter().any(|w| *w != 0xFFFF_FFFF));
        if let Some((_, c0)) = chunks.first() {
            fill(dap, d, BUF[0], c0)?;
        }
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
    for (snb, a, _, new) in &plan {
        let mut s = Script::new();
        engine::read_script(&mut s, 0, *a, new.len() as u32, false);
        let mut got = vec![];
        for r in crate::doctor::run_collect(d, &s.0)? {
            got.extend(engine::block_words(&r)?);
        }
        if &got != new {
            let first = got.iter().zip(new).position(|(x, y)| x != y).unwrap_or(0);
            return Err(Error::Transport(format!("verify: sector {snb} differs at {:#010x}", a + 4 * first as u32)));
        }
    }
    rep.verify_s = t.elapsed().as_secs_f64();
    Ok(rep)
}
