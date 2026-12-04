//! ARM's FLM flash routines (CMSIS-Pack "Flash Programming Algorithms"): an ELF32 with the code in `PrgCode`
//! (linked at 0, position independent), its data in `PrgData`, the `FlashDevice` table (found by its symbol; Keil's section is `DevDscr`), and the entry
//! points by symbol: `Init(adr, clk, fnc)`, `UnInit(fnc)`, `EraseSector(adr)`, `ProgramPage(adr, sz, buf)`, and
//! `Verify(adr, sz, buf)`, `EraseChip()`, `BlankCheck(adr, sz, pat)` when the routine has them. Each returns 0 for
//! done (Verify returns adr + sz).
//!
//! dulse-design docs/147 §147.6: `dory flash` loads ours (parts/flash/*.flm, built from host/flash) or a vendor's
//! from a pack the same way. A small reader, so the wasm build needs no ELF crate. Refused: a big-endian or 64-bit
//! file, one with relocations (an FLM is linked to run where it is put), one with no ProgramPage or EraseSector.

use serde::Serialize;

/// ARM's FlashOS.h `FlashDevice`, decoded
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Device {
    pub vers: u16,
    pub name: String,
    pub dev_type: u16,
    #[serde(serialize_with = "crate::hex::u32")]
    pub dev_adr: u32,
    pub sz_dev: u32,
    pub sz_page: u32,
    pub val_empty: u8,
    /// milliseconds: a ProgramPage, a sector erase
    pub to_prog: u32,
    pub to_erase: u32,
    /// (sector size, offset from dev_adr where sectors of that size start), as the table has them
    pub sectors: Vec<(u32, u32)>,
}

impl Device {
    /// Every sector the table describes, as (address, size), lowest first
    pub fn sector_list(&self) -> Vec<(u32, u32)> {
        let mut v = vec![];
        for (k, &(size, off)) in self.sectors.iter().enumerate() {
            let end = self.sectors.get(k + 1).map(|s| s.1).unwrap_or(self.sz_dev);
            if size == 0 {
                break;
            }
            let mut a = off as u64;
            while a + size as u64 <= end as u64 {
                v.push((self.dev_adr.wrapping_add(a as u32), size));
                a += size as u64;
            }
        }
        v
    }
}

/// The entry points, as offsets from where PrgCode is loaded (Thumb bit clear)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Entries {
    pub init: Option<u32>,
    pub uninit: Option<u32>,
    pub erase_sector: u32,
    pub program_page: u32,
    pub verify: Option<u32>,
    pub erase_chip: Option<u32>,
    pub blank_check: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Flm {
    /// PrgCode then PrgData (ZI as zeros), as linked from 0
    #[serde(skip)]
    pub image: Vec<u8>,
    /// where PrgData starts in `image`: the static base (r9) is load address + this
    pub data_off: u32,
    pub entries: Entries,
    pub device: Device,
}

fn u16le(b: &[u8], o: usize) -> Result<u16, String> {
    b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(|| format!("truncated at {o:#x}"))
}
fn u32le(b: &[u8], o: usize) -> Result<u32, String> {
    b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| format!("truncated at {o:#x}"))
}

struct Shdr {
    name: String,
    typ: u32,
    addr: u32,
    off: u32,
    size: u32,
    link: u32,
}

const SHT_SYMTAB: u32 = 2;
const SHT_RELA: u32 = 4;
const SHT_NOBITS: u32 = 8;
const SHT_REL: u32 = 9;

fn cstr(b: &[u8], o: usize) -> String {
    let s = b.get(o..).unwrap_or(&[]);
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..n]).into_owned()
}

/// An ELF routine linked at 0 (an FLM, or the docs/152 W10 bus routines): PrgCode then PrgData as one image, and
/// its symbols. Refused: a big-endian or 64-bit file, one with relocations, PrgCode not at 0.
struct Elf {
    sh: Vec<Shdr>,
    image: Vec<u8>,
    data_off: u32,
    /// (name, value, st_info, st_shndx)
    syms: Vec<(String, u32, u8, usize)>,
}

impl Elf {
    fn parse(b: &[u8]) -> Result<Elf, String> {
        if b.len() < 52 || &b[..4] != b"\x7fELF" {
            return Err("not an ELF file".into());
        }
        if b[4] != 1 || b[5] != 1 {
            return Err("not a 32-bit little-endian ELF (an FLM is ELF32, little-endian)".into());
        }
        let machine = u16le(b, 18)?;
        if machine != 40 {
            return Err(format!("ELF machine {machine}, not ARM (40)"));
        }
        let shoff = u32le(b, 32)? as usize;
        let shentsize = u16le(b, 46)? as usize;
        let shnum = u16le(b, 48)? as usize;
        let shstrndx = u16le(b, 50)? as usize;
        let mut raw = vec![];
        for k in 0..shnum {
            let o = shoff + k * shentsize;
            raw.push((u32le(b, o)?, u32le(b, o + 4)?, u32le(b, o + 12)?, u32le(b, o + 16)?, u32le(b, o + 20)?, u32le(b, o + 24)?));
        }
        let strtab = raw.get(shstrndx).ok_or("no section name table")?.3 as usize;
        let sh: Vec<Shdr> = raw.iter().map(|&(n, typ, addr, off, size, link)| Shdr { name: cstr(b, strtab + n as usize), typ, addr, off, size, link }).collect();
        if let Some(r) = sh.iter().find(|s| (s.typ == SHT_REL || s.typ == SHT_RELA) && s.size > 0) {
            return Err(format!("relocations ({}): an FLM is linked to run where it is loaded, this one isn't", r.name));
        }
        let code = sh.iter().find(|s| s.name == "PrgCode").ok_or("no PrgCode section")?;
        if code.addr != 0 {
            return Err(format!("PrgCode linked at {:#x}, not 0", code.addr));
        }
        let mut image = section_bytes(b, code)?;
        let mut data_off = image.len() as u32;
        if let Some(d) = sh.iter().find(|s| s.name == "PrgData") {
            if d.addr < image.len() as u32 {
                return Err(format!("PrgData at {:#x} overlaps PrgCode", d.addr));
            }
            image.resize(d.addr as usize, 0);
            data_off = d.addr;
            image.extend(section_bytes(b, d)?);
        }
        let symtab = sh.iter().find(|s| s.typ == SHT_SYMTAB).ok_or("no symbol table: the entry points are found by name")?;
        let strs = sh.get(symtab.link as usize).ok_or("the symbol table has no string table")?;
        let raw_syms = section_bytes(b, symtab)?;
        let mut syms = vec![];
        for k in 0..raw_syms.len() / 16 {
            let o = k * 16;
            let name = cstr(b, strs.off as usize + u32le(&raw_syms, o)? as usize);
            syms.push((name, u32le(&raw_syms, o + 4)?, raw_syms[o + 12], u16le(&raw_syms, o + 14)? as usize));
        }
        Ok(Elf { sh, image, data_off, syms })
    }

    /// The global functions, as offsets in PrgCode (Thumb bit clear)
    fn functions(&self) -> Result<Vec<(&str, u32)>, String> {
        let mut v = vec![];
        for (name, value, info, _) in &self.syms {
            if info >> 4 != 1 || info & 0xF != 2 {
                continue; // global functions only
            }
            let value = value & !1;
            if value >= self.data_off {
                return Err(format!("{name} at {value:#x} is outside PrgCode"));
            }
            v.push((name.as_str(), value));
        }
        Ok(v)
    }
}

fn section_bytes(b: &[u8], s: &Shdr) -> Result<Vec<u8>, String> {
    if s.typ == SHT_NOBITS {
        return Ok(vec![0; s.size as usize]);
    }
    b.get(s.off as usize..(s.off + s.size) as usize).map(|x| x.to_vec()).ok_or_else(|| format!("section {} runs past the end of the file", s.name))
}

/// A routine that isn't an FLM (the docs/152 W10 bus routines): the image and its global functions by name
#[derive(Debug, Clone)]
pub struct Routine {
    /// PrgCode then PrgData, as linked from 0
    pub image: Vec<u8>,
    pub data_off: u32,
    pub entries: std::collections::BTreeMap<String, u32>,
}

impl Routine {
    /// Parsed, with each of `need` an entry point
    pub fn parse(b: &[u8], need: &[&str]) -> Result<Routine, String> {
        let elf = Elf::parse(b)?;
        let entries: std::collections::BTreeMap<String, u32> = elf.functions()?.into_iter().map(|(n, v)| (n.to_string(), v)).collect();
        for n in need {
            if !entries.contains_key(*n) {
                return Err(format!("no {n} entry point"));
            }
        }
        Ok(Routine { image: elf.image, data_off: elf.data_off, entries })
    }
}

impl Flm {
    pub fn parse(b: &[u8]) -> Result<Flm, String> {
        let elf = Elf::parse(b)?;
        let mut e = Entries::default();
        let (mut erase, mut prog) = (None, None);
        for (name, value) in elf.functions()? {
            match name {
                "Init" => e.init = Some(value),
                "UnInit" => e.uninit = Some(value),
                "EraseSector" => erase = Some(value),
                "ProgramPage" => prog = Some(value),
                "Verify" => e.verify = Some(value),
                "EraseChip" => e.erase_chip = Some(value),
                "BlankCheck" => e.blank_check = Some(value),
                _ => {}
            }
        }
        e.erase_sector = erase.ok_or("no EraseSector")?;
        e.program_page = prog.ok_or("no ProgramPage")?;
        // the FlashDevice table: by its symbol (a global object), in whatever section holds it (Keil's FLMs call it DevDscr)
        let (at, ndx) = elf.syms.iter().find(|(n, _, info, _)| n == "FlashDevice" && info >> 4 == 1 && info & 0xF == 1).map(|(_, v, _, x)| (*v, *x)).ok_or("no FlashDevice symbol (the sector table)")?;
        let dev = elf.sh.get(ndx).filter(|d| d.typ != 0 && (d.addr..d.addr + d.size).contains(&at)).ok_or_else(|| format!("FlashDevice at {at:#x} isn't inside its section"))?;
        let device = decode_device(&section_bytes(b, dev)?[(at - dev.addr) as usize..])?;
        Ok(Flm { image: elf.image, data_off: elf.data_off, entries: e, device })
    }
}

/// FlashDevice (Vers 0x0101): Vers u16, DevName[128], DevType u16, DevAdr, szDev, szPage, Res, valEmpty u8
/// (padded), toProg, toErase, then (szSector, AddrSector) pairs ending with 0xFFFFFFFF
fn decode_device(d: &[u8]) -> Result<Device, String> {
    let mut sectors = vec![];
    let mut o = 160;
    loop {
        let size = u32le(d, o).map_err(|_| "the FlashDevice sector list has no 0xFFFFFFFF end".to_string())?;
        let off = u32le(d, o + 4)?;
        if size == 0xFFFF_FFFF && off == 0xFFFF_FFFF {
            break;
        }
        if let Some(&(_, prev)) = sectors.last() {
            if off <= prev {
                return Err(format!("FlashDevice sectors out of order at offset {off:#x}"));
            }
        }
        if size == 0 {
            return Err("a FlashDevice sector of size 0".into());
        }
        sectors.push((size, off));
        o += 8;
    }
    Ok(Device {
        vers: u16le(d, 0)?,
        name: cstr(&d[..130.min(d.len())], 2),
        dev_type: u16le(d, 130)?,
        dev_adr: u32le(d, 132)?,
        sz_dev: u32le(d, 136)?,
        sz_page: u32le(d, 140)?,
        val_empty: *d.get(148).ok_or("truncated FlashDevice")?,
        to_prog: u32le(d, 152)?,
        to_erase: u32le(d, 156)?,
        sectors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const F4: &[u8] = include_bytes!("../../parts/flash/stm32f4.flm");

    #[test]
    fn ours_parses() {
        let f = Flm::parse(F4).unwrap();
        assert!(f.entries.init.is_some() && f.entries.uninit.is_some());
        assert!(f.entries.verify.is_none());
        let d = &f.device;
        assert_eq!((d.vers, d.dev_adr, d.sz_dev, d.sz_page, d.val_empty), (0x0101, 0x0800_0000, 0x20_0000, 0x4000, 0xFF));
        let s = d.sector_list();
        assert_eq!(s.len(), 24);
        assert_eq!(s[0], (0x0800_0000, 0x4000));
        assert_eq!(s[4], (0x0801_0000, 0x10000));
        assert_eq!(s[11], (0x080E_0000, 0x20000));
        assert_eq!(s[12], (0x0810_0000, 0x4000));
        assert_eq!(s[23], (0x081E_0000, 0x20000));
        assert_eq!(s.iter().map(|x| x.1).sum::<u32>(), 0x20_0000);
        // the entry points are inside the code and Thumb code is 2-aligned
        for e in [f.entries.erase_sector, f.entries.program_page, f.entries.init.unwrap()] {
            assert!(e < f.data_off && e % 2 == 0);
        }
    }

    #[test]
    fn broken_files_are_refused() {
        assert!(Flm::parse(&F4[..100]).is_err());
        assert!(Flm::parse(b"not an elf at all, not even close, really not one, no").is_err());
        // ProgramPage's name changed in the string table: no ProgramPage
        let mut b = F4.to_vec();
        let at = b.windows(11).position(|w| w == b"ProgramPage").unwrap();
        b[at] = b'X';
        assert_eq!(Flm::parse(&b).unwrap_err(), "no ProgramPage");
        // big-endian
        let mut b = F4.to_vec();
        b[5] = 2;
        assert!(Flm::parse(&b).unwrap_err().contains("little-endian"));
        // no FlashDevice symbol: no sector table, whatever the sections are called
        let mut b = F4.to_vec();
        let at = b.windows(12).position(|w| w == b"FlashDevice\0").unwrap();
        b[at] = b'X';
        assert!(Flm::parse(&b).unwrap_err().contains("no FlashDevice symbol"));
    }

    /// The table is found by its symbol, not by its section's name (Keil's FLMs say DevDscr; G7206)
    #[test]
    fn the_table_section_can_have_any_name() {
        let mut b = F4.to_vec();
        let at = b.windows(8).position(|w| w == b"DevDscr\0").unwrap();
        b[at..at + 7].copy_from_slice(b"Whatevr");
        assert_eq!(Flm::parse(&b).unwrap().device.sector_list(), Flm::parse(F4).unwrap().device.sector_list());
    }
}
