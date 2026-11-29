//! Read-before-write flash planning (dulse-design docs/142 §142.4): given the sector layout, what
//! is in flash now (bytes, or one CRC32 per sector) and the new image, which sectors to skip,
//! which only to erase, which to erase and program, and in those the pages that are all 0xFF
//! after the erase and need no write. Pure functions; nothing here touches a probe.
//!
//! Bytes of a touched sector outside the image become 0xFF (the sector is erased whole), unless
//! [`Outside::Keep`] is asked for, which needs the current bytes.

use serde::Serialize;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Sector {
    pub addr: u32,
    pub size: u32,
}

/// The STM32F4's first bank: four 16 KB, one 64 KB and seven 128 KB sectors at 0x08000000.
pub fn stm32f4_bank1() -> Vec<Sector> {
    let mut v = vec![];
    let mut a = 0x0800_0000;
    for size in [16, 16, 16, 16, 64, 128, 128, 128, 128, 128, 128, 128] {
        let size = size * 1024;
        v.push(Sector { addr: a, size });
        a += size;
    }
    v
}

/// `count` sectors of `size` bytes from `base`.
pub fn uniform(base: u32, size: u32, count: u32) -> Vec<Sector> {
    (0..count).map(|k| Sector { addr: base + k * size, size }).collect()
}

/// IEEE CRC32 (zlib, reflected 0xEDB88320).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { crc >> 1 ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// What is in flash now.
#[derive(Debug, Clone, Copy)]
pub enum Current<'a> {
    /// The bytes of the whole layout, from its first sector's address.
    Bytes(&'a [u8]),
    /// One CRC32 per sector of the layout, in order (computed on the target or the probe).
    Crc(&'a [u32]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outside {
    /// Bytes of a touched sector outside the image end up erased.
    Erased,
    /// Bytes of a touched sector outside the image keep what is there now.
    Keep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Action {
    /// The sector already holds the new content.
    Skip,
    /// The new content is all 0xFF: erase, nothing to program.
    EraseOnly,
    /// The sector is blank now: program, no erase.
    ProgramOnly,
    EraseProgram,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SectorPlan {
    pub sector: Sector,
    pub action: Action,
    /// The address and length of each page to program (runs of non-blank pages are merged).
    pub writes: Vec<(u32, u32)>,
    /// Pages in a programmed sector left out because they are all 0xFF.
    pub blank_pages: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct Summary {
    /// Sectors the image touches.
    pub sectors: u32,
    pub skipped: u32,
    pub erased: u32,
    pub programmed: u32,
    /// Bytes the image touches (whole sectors).
    pub bytes: u64,
    pub bytes_written: u64,
    /// Bytes not erased: the sizes of skipped and program-only sectors.
    pub bytes_not_erased: u64,
    /// `bytes` less `bytes_written`.
    pub bytes_saved: u64,
    pub blank_pages: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub sectors: Vec<SectorPlan>,
    pub summary: Summary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    Layout(String),
    /// Part of the image falls outside every sector.
    OutsideLayout { addr: u32 },
    /// `Current` doesn't fit the layout.
    Current(String),
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlanError::Layout(s) => write!(f, "sector layout: {s}"),
            PlanError::OutsideLayout { addr } => write!(f, "image byte at {addr:#010x} is in no sector"),
            PlanError::Current(s) => write!(f, "current contents: {s}"),
        }
    }
}

impl std::error::Error for PlanError {}

fn check_layout(layout: &[Sector], page: u32) -> Result<(), PlanError> {
    if layout.is_empty() {
        return Err(PlanError::Layout("no sectors".into()));
    }
    if page == 0 {
        return Err(PlanError::Layout("page size 0".into()));
    }
    for (k, s) in layout.iter().enumerate() {
        if s.size == 0 || s.size % page != 0 {
            return Err(PlanError::Layout(format!("sector {k} at {:#x}: size {} is not a multiple of the page {page}", s.addr, s.size)));
        }
        if k > 0 && layout[k - 1].addr as u64 + layout[k - 1].size as u64 != s.addr as u64 {
            return Err(PlanError::Layout(format!("sector {k} at {:#x} doesn't follow the one before", s.addr)));
        }
    }
    Ok(())
}

/// The plan for writing `image` at `base`. `page` is the programming unit that 0xFF pages are
/// skipped in (256 for SPI NOR; on the F4, whatever the flash routine takes per call).
pub fn plan(layout: &[Sector], current: Current, base: u32, image: &[u8], page: u32, outside: Outside) -> Result<Plan, PlanError> {
    check_layout(layout, page)?;
    let start = layout[0].addr as u64;
    let end_all = layout.last().map(|s| s.addr as u64 + s.size as u64).unwrap();
    let img_end = base as u64 + image.len() as u64;
    if (base as u64) < start || img_end > end_all {
        let addr = if (base as u64) < start { base } else { end_all as u32 };
        return Err(PlanError::OutsideLayout { addr });
    }
    match current {
        Current::Bytes(b) if b.len() as u64 != end_all - start => {
            return Err(PlanError::Current(format!("{} bytes for a layout of {}", b.len(), end_all - start)))
        }
        Current::Crc(c) if c.len() != layout.len() => {
            return Err(PlanError::Current(format!("{} CRCs for {} sectors", c.len(), layout.len())))
        }
        Current::Crc(_) if outside == Outside::Keep => {
            return Err(PlanError::Current("keeping bytes outside the image needs the current bytes, not CRCs".into()))
        }
        _ => {}
    }

    let mut sectors = vec![];
    let mut sum = Summary::default();
    for (k, s) in layout.iter().enumerate() {
        let (sa, se) = (s.addr as u64, s.addr as u64 + s.size as u64);
        if se <= base as u64 || sa >= img_end {
            continue; // the image doesn't touch it
        }
        let off = (sa - start) as usize;
        let now: Option<&[u8]> = match current {
            Current::Bytes(b) => Some(&b[off..off + s.size as usize]),
            Current::Crc(_) => None,
        };
        // the sector's new content
        let mut new = match (outside, now) {
            (Outside::Keep, Some(n)) => n.to_vec(),
            _ => vec![0xFF; s.size as usize],
        };
        let from = sa.max(base as u64);
        let to = se.min(img_end);
        new[(from - sa) as usize..(to - sa) as usize].copy_from_slice(&image[(from - base as u64) as usize..(to - base as u64) as usize]);

        let same = match (now, current) {
            (Some(n), _) => n == new.as_slice(),
            (None, Current::Crc(c)) => c[k] == crc32(&new),
            _ => unreachable!(),
        };
        let blank_now = match (now, current) {
            (Some(n), _) => n.iter().all(|&b| b == 0xFF),
            (None, Current::Crc(c)) => c[k] == crc32(&vec![0xFF; s.size as usize]),
            _ => unreachable!(),
        };
        let new_blank = new.iter().all(|&b| b == 0xFF);
        let action = if same {
            Action::Skip
        } else if new_blank {
            Action::EraseOnly
        } else if blank_now {
            Action::ProgramOnly
        } else {
            Action::EraseProgram
        };

        let mut writes: Vec<(u32, u32)> = vec![];
        let mut blank_pages = 0;
        if matches!(action, Action::ProgramOnly | Action::EraseProgram) {
            for (p, chunk) in new.chunks(page as usize).enumerate() {
                if chunk.iter().all(|&b| b == 0xFF) {
                    blank_pages += 1;
                    continue;
                }
                let a = s.addr + p as u32 * page;
                match writes.last_mut() {
                    Some((wa, wl)) if *wa + *wl == a => *wl += page,
                    _ => writes.push((a, page)),
                }
            }
        }

        sum.sectors += 1;
        sum.bytes += s.size as u64;
        match action {
            Action::Skip => {
                sum.skipped += 1;
                sum.bytes_not_erased += s.size as u64;
            }
            Action::EraseOnly => sum.erased += 1,
            Action::ProgramOnly => {
                sum.programmed += 1;
                sum.bytes_not_erased += s.size as u64;
            }
            Action::EraseProgram => {
                sum.erased += 1;
                sum.programmed += 1;
            }
        }
        sum.bytes_written += writes.iter().map(|w| w.1 as u64).sum::<u64>();
        sum.blank_pages += blank_pages;
        sectors.push(SectorPlan { sector: *s, action, writes, blank_pages });
    }
    sum.bytes_saved = sum.bytes - sum.bytes_written;
    Ok(Plan { sectors, summary: sum })
}

/// One CRC32 per sector of `bytes` laid out from the layout's first address: what the probe or
/// the target computes, done on the host for tests and for images on disk.
pub fn sector_crcs(layout: &[Sector], bytes: &[u8]) -> Vec<u32> {
    let start = layout[0].addr;
    layout
        .iter()
        .map(|s| {
            let o = (s.addr - start) as usize;
            crc32(&bytes[o..o + s.size as usize])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn f4_layout() {
        let l = stm32f4_bank1();
        assert_eq!(l.len(), 12);
        assert_eq!(l[4], Sector { addr: 0x0801_0000, size: 64 * 1024 });
        assert_eq!(l[5].addr, 0x0802_0000);
        assert_eq!(l[11].addr + l[11].size, 0x0810_0000);
        check_layout(&l, 256).unwrap();
    }
}
