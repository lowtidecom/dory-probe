//! The ROM table walk after the AP scan: each MEM-AP's BASE register, then the ROM tables and the components they
//! point at, with each component's CIDR and PIDR (ADIv5.2, ARM IHI 0031: §C2.6.1 BASE, §D1 the component and
//! peripheral identification registers, §D3 the class 0x1 ROM table). Needs no chip model: what is found is what
//! the part says about itself, and names come only from ARM's part numbers below.
//!
//! A component's identification registers are the last 48 bytes of its 4 KB block: PIDR4-7 at 0xFD0-0xFDC,
//! PIDR0-3 at 0xFE0-0xFEC, CIDR0-3 at 0xFF0-0xFFC, one byte in the low 8 bits of each word. A ROM table's entries
//! start at offset 0, one word each: bit 0 present, bit 1 32-bit format, bits 31:12 a signed offset from the
//! table's base; a zero word ends the table (at most 960 entries in a 4 KB table).

use crate::adi::DP_SELECT;
use crate::dap::{Access, Dap, Error, Transport};
use crate::engine::{CSW_WORD, CSW_WORD_INC};
use serde::Serialize;
use std::collections::BTreeSet;

/// MEM-AP BASE: bank 0xF, register 0x8
pub const AP_BASE: u8 = 0x8;

const MAX_DEPTH: usize = 4;
const MAX_ENTRIES: u32 = 960;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Component {
    /// AP index
    pub ap: u8,
    #[serde(serialize_with = "crate::hex::u32")]
    pub addr: u32,
    /// 0 for the table BASE points at
    pub depth: usize,
    /// CIDR1[7:4]: 0x1 ROM table, 0x9 CoreSight, 0xE generic IP, 0xF PrimeCell
    pub class: u8,
    pub cidr: u32,
    /// PIDR4..0 as one 40-bit number
    pub pidr: u64,
    /// JEP106: continuation code << 7 | identity code (ARM is 0x4 << 7 | 0x3B = 0x23B)
    pub designer: u16,
    pub part: u16,
    pub revision: u8,
    /// CoreSight (class 0x9) DEVTYPE, 0 otherwise
    pub devtype: u8,
    pub name: Option<&'static str>,
    /// Why the component could not be read (a bus fault, an identification preamble that isn't 0xB105_000D)
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApRom {
    pub ap: u8,
    #[serde(serialize_with = "crate::hex::u32")]
    pub base: u32,
    /// BASE bit 0: an entry is present (with the ADIv5 format bit, bit 1, set)
    pub present: bool,
    pub components: Vec<Component>,
}

/// ARM's part numbers (designer 0x23B) for the Cortex-M debug components, from the processors' TRMs (Cortex-M3
/// r2p0, Cortex-M4 r0p1 Tables 9-1 and 11-1, "ROM table" and "Debug components"). Anything else stays unnamed.
pub const ARM_PARTS: &[(u16, &str)] = &[
    (0x000, "SCS (Cortex-M3)"),
    (0x00C, "SCS (Cortex-M4)"),
    (0x001, "ITM"),
    (0x002, "DWT"),
    (0x003, "FPB"),
    (0x923, "TPIU (Cortex-M3)"),
    (0x924, "ETM (Cortex-M3)"),
    (0x925, "ETM (Cortex-M4)"),
    (0x9A1, "TPIU (Cortex-M4)"),
    (0x4C3, "ROM table (Cortex-M3)"),
    (0x4C4, "ROM table (Cortex-M4)"),
];

pub fn part_name(designer: u16, part: u16, class: u8) -> Option<&'static str> {
    if designer == 0x23B {
        if let Some((_, n)) = ARM_PARTS.iter().find(|(p, _)| *p == part) {
            return Some(n);
        }
    }
    if class == 0x1 {
        return Some("ROM table");
    }
    None
}

pub fn class_name(class: u8) -> &'static str {
    match class {
        0x0 => "generic verification",
        0x1 => "ROM table",
        0x9 => "CoreSight",
        0xB => "PTB",
        0xD => "DESS",
        0xE => "generic IP",
        0xF => "PrimeCell",
        _ => "reserved class",
    }
}

fn select(ap: u8, bank: u8) -> Access {
    Access::DpWrite(DP_SELECT, ((ap as u32) << 24) | ((bank as u32) << 4))
}

/// BASE of a MEM-AP
pub fn read_base<T: Transport>(dap: &mut Dap<T>, ap: u8) -> Result<u32, Error> {
    let s = select(ap, 0xF);
    let v = dap.transfer(&[s, Access::ApRead(AP_BASE)])?[0];
    dap.transfer(&[Access::DpWrite(DP_SELECT, 0)])?;
    Ok(v)
}

/// `n` words from `addr` through MEM-AP `ap`, TAR auto-incrementing (inside one 1 KB block: callers keep to that)
pub fn ap_read_words<T: Transport>(dap: &mut Dap<T>, ap: u8, addr: u32, n: usize) -> Result<Vec<u32>, Error> {
    let s = select(ap, 0);
    let mut out = vec![];
    let mut first = true;
    while out.len() < n {
        let k = (n - out.len()).min(12);
        let mut acc = vec![];
        if first {
            acc.push(s.clone());
            acc.push(Access::ApWrite(0x0, if n > 1 { CSW_WORD_INC } else { CSW_WORD }));
            first = false;
        }
        acc.push(Access::ApWrite(0x4, addr + 4 * out.len() as u32));
        acc.extend((0..k).map(|_| Access::ApRead(0xC)));
        out.extend(dap.transfer(&acc)?);
    }
    Ok(out)
}

/// A component's identification block (0xFD0-0xFFC), decoded
pub fn identify<T: Transport>(dap: &mut Dap<T>, ap: u8, addr: u32, depth: usize) -> Component {
    let mut c = Component {
        ap,
        addr,
        depth,
        class: 0,
        cidr: 0,
        pidr: 0,
        designer: 0,
        part: 0,
        revision: 0,
        devtype: 0,
        name: None,
        error: None,
    };
    let w = match ap_read_words(dap, ap, addr + 0xFD0, 12) {
        Ok(w) => w,
        Err(e) => {
            c.error = Some(format!("identification registers: {e}"));
            clear_sticky(dap);
            return c;
        }
    };
    let b = |i: usize| (w[i] & 0xFF) as u64;
    // w[0..4] PIDR4-7, w[4..8] PIDR0-3, w[8..12] CIDR0-3
    c.cidr = (0..4).fold(0u32, |v, i| v | ((b(8 + i) as u32) << (8 * i)));
    c.pidr = (0..4).fold(0u64, |v, i| v | (b(4 + i) << (8 * i))) | (b(0) << 32);
    c.class = ((c.cidr >> 12) & 0xF) as u8;
    if c.cidr & 0xFFFF_0FFF != 0xB105_000D {
        c.error = Some(format!("CIDR {:#010x} lacks the 0xB105_000D preamble: no component here", c.cidr));
        return c;
    }
    c.part = (c.pidr & 0xFFF) as u16;
    let jep_id = ((c.pidr >> 12) & 0x7F) as u16;
    let jep_cont = ((c.pidr >> 32) & 0xF) as u16;
    c.designer = (jep_cont << 7) | jep_id;
    c.revision = ((c.pidr >> 20) & 0xF) as u8;
    if c.class == 0x9 {
        if let Ok(d) = ap_read_words(dap, ap, addr + 0xFCC, 1) {
            c.devtype = (d[0] & 0xFF) as u8;
        }
    }
    c.name = part_name(c.designer, c.part, c.class);
    c
}

/// After a FAULT: STKERRCLR and friends through ABORT, so the next transfer can go
fn clear_sticky<T: Transport>(dap: &mut Dap<T>) {
    let _ = dap.transfer(&[Access::DpWrite(crate::adi::DP_ABORT, 0x1E)]);
}

/// Walk one table and what it points at, depth first. Every address is visited once (a loop in the tables ends).
fn walk<T: Transport>(dap: &mut Dap<T>, ap: u8, addr: u32, depth: usize, seen: &mut BTreeSet<u32>, out: &mut Vec<Component>) {
    if !seen.insert(addr) {
        return;
    }
    let c = identify(dap, ap, addr, depth);
    let is_table = c.error.is_none() && c.class == 0x1;
    out.push(c);
    if !is_table || depth >= MAX_DEPTH {
        return;
    }
    let mut i = 0;
    while i < MAX_ENTRIES {
        // entries in groups of 16, staying inside the 1 KB TAR block
        let k = 16.min(MAX_ENTRIES - i) as usize;
        let words = match ap_read_words(dap, ap, addr + 4 * i, k) {
            Ok(w) => w,
            Err(e) => {
                out.last_mut().unwrap().error = Some(format!("entry {i}: {e}"));
                clear_sticky(dap);
                return;
            }
        };
        for &e in &words {
            if e == 0 {
                return;
            }
            if e & 1 == 0 {
                continue; // not present
            }
            let off = (e & 0xFFFF_F000) as i32;
            let child = addr.wrapping_add(off as u32);
            walk(dap, ap, child, depth + 1, seen, out);
        }
        i += k as u32;
    }
}

/// The ROM table behind one MEM-AP, from its BASE
pub fn walk_ap<T: Transport>(dap: &mut Dap<T>, ap: u8) -> Result<ApRom, Error> {
    let base = read_base(dap, ap)?;
    // BASE 0xFFFFFFFF (legacy format, no entry) or bit 0 clear: no debug entry
    let present = base != 0xFFFF_FFFF && base & 1 == 1;
    let mut components = vec![];
    if present {
        walk(dap, ap, base & 0xFFFF_F000, 0, &mut BTreeSet::new(), &mut components);
    }
    dap.transfer(&[Access::DpWrite(DP_SELECT, 0)])?;
    Ok(ApRom { ap, base, present, components })
}

/// One line a component, indented by depth
pub fn describe(c: &Component) -> String {
    let pad = "  ".repeat(c.depth);
    if let Some(e) = &c.error {
        return format!("{pad}{:#010x}  {e}", c.addr);
    }
    let name = c.name.map(|n| format!("  {n}")).unwrap_or_default();
    let dt = if c.class == 0x9 { format!(" devtype {:#04x}", c.devtype) } else { String::new() };
    format!(
        "{pad}{:#010x}  class {:#x} ({}), designer {:#05x}, part {:#05x}, rev {}{dt}{name}",
        c.addr,
        c.class,
        class_name(c.class),
        c.designer,
        c.part,
        c.revision
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fake_mem::FakeMem;

    /// A component's identification block at `addr`: PIDR from `pidr` (40 bits), CIDR with class `class`
    pub fn put_ids(m: &mut FakeMem, addr: u32, pidr: u64, class: u8) {
        let cidr: u32 = 0xB105_000D | ((class as u32) << 12);
        for i in 0..4 {
            m.mem.insert(addr + 0xFE0 + 4 * i, ((pidr >> (8 * i)) & 0xFF) as u32);
            m.mem.insert(addr + 0xFF0 + 4 * i, (cidr >> (8 * i)) & 0xFF);
        }
        m.mem.insert(addr + 0xFD0, ((pidr >> 32) & 0xFF) as u32);
    }

    /// ARM's PIDR for part `part`, revision `rev`: JEP106 0x3B continuation 4, the "uses JEP106" bit
    fn arm(part: u16, rev: u8) -> u64 {
        (part as u64) | (0xB << 12) | (1 << 19) | (((rev as u64) & 0xF) << 20) | (0x3 << 16) | (0x4 << 32)
    }

    #[test]
    fn arm_pidr_decodes_to_arm() {
        // PIDR0-2 bytes of a Cortex-M4 DWT: 0x02, 0xB0, 0x3B; PIDR4 0x04
        let p: u64 = 0x02 | (0xB0 << 8) | (0x3B << 16) | (0x04 << 32);
        let jep_id = ((p >> 12) & 0x7F) as u16;
        let cont = ((p >> 32) & 0xF) as u16;
        assert_eq!((cont << 7) | jep_id, 0x23B);
        assert_eq!(arm(0x002, 3) & 0xFFFFF, p & 0xFFFFF);
    }

    /// A Cortex-M4 shaped system: an outer vendor ROM table at 0xE00FF000 pointing at the core's table at
    /// 0xE000F000 (a negative offset) and nothing else; the core's table lists SCS, DWT, FPB, ITM, TPIU, one entry
    /// not present (skipped) and an ETM entry whose block isn't there
    fn system() -> FakeMem {
        let mut m = FakeMem::default();
        m.base = 0xE00F_F003;
        put_ids(&mut m, 0xE00F_F000, 0x0_0000_0413 | (0x20 << 12), 0x1);
        let rel = |from: u32, to: u32| (to.wrapping_sub(from) & 0xFFFF_F000) | 3;
        m.mem.insert(0xE00F_F000, rel(0xE00F_F000, 0xE00F_F000 - 0xF0000)); // 0xE000F000
        m.mem.insert(0xE00F_F004, 0);
        let t = 0xE000_F000;
        put_ids(&mut m, t, arm(0x4C4, 0), 0x1);
        let entries = [0xE000_E000, 0xE000_1000, 0xE000_2000, 0xE000_0000, 0xE004_0000];
        for (i, a) in entries.iter().enumerate() {
            m.mem.insert(t + 4 * i as u32, rel(t, *a));
        }
        m.mem.insert(t + 20, rel(t, 0xE003_0000) & !1); // not present
        m.mem.insert(t + 24, rel(t, 0xE004_1000)); // nothing there: CIDR reads 0
        m.mem.insert(t + 28, rel(t, t)); // itself: a loop, visited once
        put_ids(&mut m, 0xE000_E000, arm(0x00C, 0), 0xE);
        put_ids(&mut m, 0xE000_1000, arm(0x002, 3), 0xE);
        put_ids(&mut m, 0xE000_2000, arm(0x003, 2), 0xE);
        put_ids(&mut m, 0xE000_0000, arm(0x001, 3), 0xE);
        put_ids(&mut m, 0xE004_0000, arm(0x9A1, 0), 0x9);
        m.mem.insert(0xE004_0FCC, 0x11);
        m
    }

    #[test]
    fn walks_a_cortex_m4_shaped_system() {
        let mut dap = Dap::new(system());
        let r = walk_ap(&mut dap, 0).unwrap();
        assert!(r.present);
        let got: Vec<(u32, usize, Option<&str>)> = r.components.iter().map(|c| (c.addr, c.depth, c.name)).collect();
        assert_eq!(
            got,
            vec![
                (0xE00F_F000, 0, Some("ROM table")),
                (0xE000_F000, 1, Some("ROM table (Cortex-M4)")),
                (0xE000_E000, 2, Some("SCS (Cortex-M4)")),
                (0xE000_1000, 2, Some("DWT")),
                (0xE000_2000, 2, Some("FPB")),
                (0xE000_0000, 2, Some("ITM")),
                (0xE004_0000, 2, Some("TPIU (Cortex-M4)")),
                (0xE004_1000, 2, None),
            ]
        );
        assert_eq!(r.components[0].designer, 0x020); // ST: JEP106 0x20, no continuation
        assert_eq!(r.components[0].part, 0x413);
        assert_eq!(r.components[3].revision, 3);
        assert_eq!(r.components[6].class, 0x9);
        assert_eq!(r.components[6].devtype, 0x11);
        assert!(r.components[7].error.as_deref().unwrap().contains("preamble"));
        assert!(r.components[..7].iter().all(|c| c.error.is_none()));
    }

    #[test]
    fn no_entry_in_base() {
        let mut m = FakeMem::default();
        m.base = 0xFFFF_FFFF;
        let r = walk_ap(&mut Dap::new(m), 0).unwrap();
        assert!(!r.present && r.components.is_empty());
    }

    #[test]
    fn a_broken_identification_block_is_a_finding_not_a_name() {
        // a block with the preamble wrong (bit errors on the wire would look like this)
        let mut m = system();
        m.mem.insert(0xE000_1FF0, 0x0C);
        let r = walk_ap(&mut Dap::new(m), 0).unwrap();
        let dwt = r.components.iter().find(|c| c.addr == 0xE000_1000).unwrap();
        assert!(dwt.error.is_some() && dwt.name.is_none());
    }
}
