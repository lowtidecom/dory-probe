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
//! layout is the STM32F42x/43x's (§3.3 Table 6): bank 1 is 4 x 16 KB, 64 KB, 7 x 128 KB from 0x08000000, sectors
//! 0-11; on a 2 MB part bank 2 is the same again from 0x08100000, sectors 12-23, which FLASH_CR.SNB numbers
//! 0b10000-0b11011 (16-27), not 12-23 (0b01100-0b01111 are "not allowed").
//! A part whose FLASH_SIZE (0x1FFF7A22) isn't 2048 KB gets bank 1 only, up to its size: a 1 MB part with DB1M set
//! numbers its sectors differently, and nothing here has run on one.
//!
//! The option bytes are only read ([`option_bytes`]): nothing here writes FLASH_OPTCR.

use crate::adi::DP_SELECT;
use crate::cortexm::*;
use crate::dap::{Access, Dap, Error, Transport};
use crate::engine::{self, transfer, Script, CSW_WORD_INC, NO_EMIT};
use crate::link::Link;
use crate::clock::Instant;
use std::time::Duration;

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

/// Bank 2 of a 2 MB STM32F42x/43x: sectors 12-23 from 0x08100000, with SNB 0b10000 + (sector - 12)
pub fn bank2() -> Vec<(u32, u32, u32)> {
    bank1().into_iter().map(|(i, a, n)| (16 + i, a + 0x10_0000, n)).collect()
}

/// The sector number as RM0090 names it (0-23) from the SNB value
pub fn sector_of_snb(snb: u32) -> u32 {
    if snb >= 16 {
        snb - 4
    } else {
        snb
    }
}

/// FLASH_SIZE, the flash size in KB (RM0090 §39.2)
pub const FLASH_SIZE: u32 = 0x1FFF_7A22;

/// The sectors a part with `size_kb` of flash has: both banks at 2048 KB, else bank 1 cut to the size
pub fn layout(size_kb: u32) -> Vec<(u32, u32, u32)> {
    let mut v = bank1();
    if size_kb == 2048 {
        v.extend(bank2());
    } else {
        v.retain(|(_, a, _)| *a < 0x0800_0000 + size_kb * 1024);
    }
    v
}

pub fn flash_size_kb<T: Transport>(dap: &mut Dap<T>) -> Result<u32, Error> {
    // a halfword: the word at 0x1FFF7A20 holds it in its upper half
    Ok(read32(dap, FLASH_SIZE & !3)? >> 16)
}

pub const OPTCR: u32 = 0x4002_3C14;
pub const OPTCR1: u32 = 0x4002_3C18;

/// FLASH_OPTCR and FLASH_OPTCR1 decoded (RM0090 §3.9.10-11). Read only.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OptionBytes {
    #[serde(serialize_with = "crate::hex::u32")]
    pub optcr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub optcr1: u32,
    pub rdp: u8,
    /// 0, 1 or 2 (0xAA is level 0, 0xCC level 2, anything else level 1)
    pub rdp_level: u8,
    /// sectors with nWRP clear, 0-23: write protected, or with SPRMOD set read protected (PCROP)
    pub protected: Vec<u32>,
    pub sprmod: bool,
    pub db1m: bool,
    pub bfb2: bool,
    pub bor_lev: u8,
    pub wdg_sw: bool,
    pub nrst_stop: bool,
    pub nrst_stdby: bool,
    pub optlock: bool,
}

pub fn decode_option_bytes(optcr: u32, optcr1: u32) -> OptionBytes {
    let rdp = ((optcr >> 8) & 0xFF) as u8;
    let nwrp1 = (optcr >> 16) & 0xFFF;
    let nwrp2 = (optcr1 >> 16) & 0xFFF;
    let mut protected: Vec<u32> = (0..12).filter(|k| nwrp1 & (1 << k) == 0).collect();
    protected.extend((0..12).filter(|k| nwrp2 & (1 << k) == 0).map(|k| k + 12));
    OptionBytes {
        optcr,
        optcr1,
        rdp,
        rdp_level: match rdp {
            0xAA => 0,
            0xCC => 2,
            _ => 1,
        },
        protected,
        sprmod: optcr >> 31 != 0,
        db1m: optcr & (1 << 30) != 0,
        bfb2: optcr & (1 << 4) != 0,
        bor_lev: ((optcr >> 2) & 3) as u8,
        wdg_sw: optcr & (1 << 5) != 0,
        nrst_stop: optcr & (1 << 6) != 0,
        nrst_stdby: optcr & (1 << 7) != 0,
        optlock: optcr & 1 != 0,
    }
}

/// Read the option bytes (FLASH_OPTCR/OPTCR1, which the part loads from the option bytes at reset). Never written.
pub fn option_bytes<T: Transport>(dap: &mut Dap<T>) -> Result<OptionBytes, Error> {
    let a = read32(dap, OPTCR)?;
    let b = read32(dap, OPTCR1)?;
    Ok(decode_option_bytes(a, b))
}

const BUF: [u32; 2] = [0x2000_1000, 0x2000_5000];
const BUF_BYTES: usize = 16 * 1024;
const STACK_TOP: u32 = 0x2000_F000;

#[derive(Debug, Default, Clone, serde::Serialize)]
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
        crate::clock::sleep(Duration::from_millis(5));
    }
}

/// Erase the sector FLASH_CR.SNB = `snb` names (bank 2's are 16-27: see [`bank2`])
pub fn erase_sector<T: Transport>(dap: &mut Dap<T>, snb: u32) -> Result<(), Error> {
    if !(snb < 12 || (16..28).contains(&snb)) {
        return Err(Error::Transport(format!("SNB {snb:#07b} is not a sector (RM0090: 0-11, then 0b10000-0b11011)")));
    }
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
fn fill<T: Transport>(_dap: &mut Dap<T>, d: &mut dyn Link, at: u32, words: &[u32]) -> Result<(), Error> {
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

/// Program `image` at `addr` (both banks on a 2 MB part), reading first and skipping what is already there.
/// The sectors in the report are RM0090's numbers (0-23).
pub fn flash<T: Transport>(dap: &mut Dap<T>, d: &mut dyn Link, addr: u32, image: &[u8]) -> Result<Report, Error> {
    use crate::flashplan::{self, Action, Current, Outside, Sector};
    let mut rep = Report::default();
    let end = addr + image.len() as u32;
    let size_kb = flash_size_kb(dap)?;
    let all = layout(size_kb);
    let top = all.last().map(|(_, a, n)| a + n).unwrap_or(0x0800_0000);
    let touched: Vec<(u32, u32, u32)> = all.into_iter().filter(|(_, a, n)| *a < end && a + n > addr).collect();
    if touched.is_empty() || end > top || addr < 0x0800_0000 {
        return Err(Error::Refused(format!("{addr:#010x}..{end:#010x} is not inside the flash (0x08000000-{:#010x}, FLASH_SIZE {size_kb} KB)", top - 1)));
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
        let sector = sector_of_snb(snb);
        match sp.action {
            Action::Skip => rep.sectors_same.push(sector),
            Action::EraseOnly => {
                erase_sector(dap, snb)?;
                rep.sectors_erase_only.push(sector);
            }
            Action::ProgramOnly => rep.sectors_program_only.push(sector),
            Action::EraseProgram => {
                erase_sector(dap, snb)?;
                rep.sectors_programmed.push(sector);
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
fn read_bytes(d: &mut dyn Link, addr: u32, n: u32) -> Result<Vec<u8>, Error> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank2_numbers_and_addresses() {
        let b = bank2();
        assert_eq!(b[0], (16, 0x0810_0000, 16 * 1024));
        assert_eq!(b[4], (20, 0x0811_0000, 64 * 1024));
        assert_eq!(b[11], (27, 0x081E_0000, 128 * 1024));
        assert_eq!(b.iter().map(|x| x.2).sum::<u32>(), 1024 * 1024);
        assert_eq!(sector_of_snb(16), 12);
        assert_eq!(sector_of_snb(27), 23);
        assert_eq!(sector_of_snb(11), 11);
    }

    #[test]
    fn layout_by_size() {
        assert_eq!(layout(2048).len(), 24);
        assert_eq!(layout(1024).len(), 12);
        // 512 KB: sectors 0-7
        assert_eq!(layout(512).len(), 8);
        let l = layout(2048);
        assert_eq!(l[11].1 + l[11].2, l[12].1, "bank 2 follows bank 1 with no gap");
    }

    #[test]
    fn option_bytes_decode() {
        // FLASH_OPTCR's reset value in RM0090, 0x0FFFAAED: level 0, no WRP, BOR off, the user bits set
        let o = decode_option_bytes(0x0FFF_AAED, 0x0FFF_0000);
        assert_eq!((o.rdp, o.rdp_level), (0xAA, 0));
        assert!(o.protected.is_empty() && !o.sprmod && !o.db1m && !o.bfb2);
        assert_eq!(o.bor_lev, 3);
        assert!(o.wdg_sw && o.nrst_stop && o.nrst_stdby && o.optlock);
        // sector 2 and sector 13 protected, level 1
        let o = decode_option_bytes(0x0FFB_55ED, 0x0FFD_0000);
        assert_eq!((o.rdp_level, o.protected.clone()), (1, vec![2, 13]));
        assert_eq!(decode_option_bytes(0x0FFF_CCED, 0x0FFF_0000).rdp_level, 2);
    }
}
