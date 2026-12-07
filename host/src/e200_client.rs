//! The MPC5777C's bus Nexus clients over JTAG alone: the eDMA Nexus (NXDM for eDMA_A, NXDM_B for eDMA_B) and SIPI's
//! (NXSI), RM Rev. 8 §58.4. Each is a TAP of its own behind the JTAGC (Table 58-2, whose description column is printed
//! one row low: 0b10011 is eDMA_A's, 0b10101 SIPI's, 0b10111 eDMA_B's), with a 4-bit IR whose NEXUS-ENABLE is 0b0000
//! (§59.5.3.3) and the same two-pass register access as the core's Nexus: an 8-bit select (index above a write bit),
//! then 32 bits.
//!
//! What they watch is the bus their master drives, not the core: BWA1/BWC1 make watchpoint #1 on that master's data
//! accesses, and WT DTS 0b101 starts data trace on it. The messages only ever go out MDO, which this board hasn't
//! wired; the question here is whether the start leaves anything a JTAG read can see (the core's own Nexus latches its
//! data trace enable in DC1, `e200 nexus watch`). [`bus_watch`] arms it, polls every register, and says what changed.
//!
//! Everything here lasts one command: JCOMP dropping at the end resets the clients (§59.5.7), and Test-Logic-Reset
//! disables them (§58.4.4.1).

use crate::clock::Instant;
use crate::dap::Error;
use crate::e200::{value, Jtag, Scan, JTAGC_IR_LEN};
use std::time::Duration;

pub const IR_NXDM: u32 = 0b10011;
pub const IR_SIPI: u32 = 0b10101;
pub const IR_NXDM_B: u32 = 0b10111;
pub const CLIENT_IR_LEN: usize = 4;
pub const NEXUS_ENABLE: u64 = 0;

/// Register indices (Table 58-3, read as opcode column: its address columns are jumbled in the extracted text)
pub mod reg {
    pub const DC1: u8 = 0x2;
    pub const DC2: u8 = 0x3;
    pub const WT: u8 = 0xB;
    pub const DTC: u8 = 0xD;
    pub const DTSA1: u8 = 0xE;
    pub const DTEA1: u8 = 0x12;
    pub const BWC1: u8 = 0x16;
    pub const BWA1: u8 = 0x1E;
    /// Every one read back, in this order, with names
    pub const ALL: &[(&str, u8)] = &[("DC1", DC1), ("DC2", DC2), ("WT", WT), ("DTC", DTC), ("DTSA1", DTSA1), ("DTEA1", DTEA1), ("BWC1", BWC1), ("BWA1", BWA1)];
}

/// WT DTS (bits 25-23) 0b101: data trace starts on internal watchpoint #1
pub const WT_DTS_WP1: u32 = 0b101 << 23;

/// BWC1 (Table 58-9): enabled (BWE 11), the access kind (BRW), compare with BWA1 (BWR 10), on data accesses (BWT 1)
pub mod bwc {
    pub const BWE: u32 = 0b11 << 30;
    pub const BRW_READ: u32 = 0b00 << 28;
    pub const BRW_WRITE: u32 = 0b01 << 28;
    pub const BRW_ANY: u32 = 0b10 << 28;
    pub const BWR_BWA: u32 = 0b10 << 16;
    pub const BWT_DATA: u32 = 1 << 15;
}

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

pub fn client_ir(name: &str) -> Option<u32> {
    match name {
        "nxdm" => Some(IR_NXDM),
        "nxdm-b" => Some(IR_NXDM_B),
        "sipi" => Some(IR_SIPI),
        _ => None,
    }
}

pub fn client_name(ir: u32) -> &'static str {
    match ir {
        IR_NXDM => "NXDM (eDMA_A)",
        IR_NXDM_B => "NXDM_B (eDMA_B)",
        IR_SIPI => "NXSI (SIPI)",
        _ => "?",
    }
}

/// Hand the TAP to client `ir` and load its NEXUS-ENABLE. Returns what its IR captured (1149.1: 0bxx01).
pub fn enter<J: Jtag>(j: &mut J, ir: u32) -> Result<u32, Error> {
    j.pause_dr()?;
    let r = j.scans(&[Scan::ir(ir as u64, JTAGC_IR_LEN), Scan::ir(NEXUS_ENABLE, CLIENT_IR_LEN)])?;
    let cap = value(&r[0]) as u32;
    if cap & 0b11 != 0b01 {
        return Err(err(format!("the JTAGC's IR captured {cap:#07b}, not 0bxxx01, selecting {}", client_name(ir))));
    }
    Ok(value(&r[1]) as u32)
}

pub fn read<J: Jtag>(j: &mut J, idx: u8) -> Result<u32, Error> {
    let r = j.scans(&[Scan::dr((idx as u128) << 1, 8), Scan::dr(0, 32)])?;
    Ok(value(&r[1]) as u32)
}

pub fn write<J: Jtag>(j: &mut J, idx: u8, v: u32) -> Result<(), Error> {
    j.scans(&[Scan::dr((idx as u128) << 1 | 1, 8), Scan::dr(v as u128, 32)])?;
    Ok(())
}

pub fn read_all<J: Jtag>(j: &mut J) -> Result<Vec<(String, u32)>, Error> {
    reg::ALL.iter().map(|(n, i)| Ok((n.to_string(), read(j, *i)?))).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Any,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BusWatch {
    pub client: &'static str,
    /// What the client's 4-bit IR captured on NEXUS-ENABLE
    pub ir_capture: u32,
    /// Every register before anything was written (reset values, or what a JCOMP-less earlier command left)
    pub before: Vec<(String, u32)>,
    /// What arming should leave: `before` with BWA1, BWC1 and WT as written
    pub expected: Vec<(String, u32)>,
    /// Every register read back right after arming
    pub armed: Vec<(String, u32)>,
    /// Seconds from arming to the first read where any register differed from `expected` (0 if the read-back right
    /// after arming already did: a busy master hits before the next scan)
    pub changed_s: Option<f64>,
    /// The registers at that poll (or at the last poll if none changed)
    pub at_end: Vec<(String, u32)>,
    pub polls: usize,
}

fn bwc1(a: Access) -> u32 {
    bwc::BWE
        | match a {
            Access::Read => bwc::BRW_READ,
            Access::Write => bwc::BRW_WRITE,
            Access::Any => bwc::BRW_ANY,
        }
        | bwc::BWR_BWA
        | bwc::BWT_DATA
}

/// Arm watchpoint #1 of client `ir` on `addr` with WT starting data trace on it (DTC left 0: no messages asked for),
/// then poll every register until one moves or `secs` pass. Disarms (WT, BWC1, DC1 0) before handing the TAP back to
/// the JTAGC. The caller re-selects whatever TAP it had.
pub fn bus_watch<J: Jtag>(j: &mut J, ir: u32, addr: u32, a: Access, secs: f64, every: Duration) -> Result<BusWatch, Error> {
    let ir_capture = enter(j, ir)?;
    let before = read_all(j)?;
    let r = (|| {
        let mut expected = before.clone();
        for (n, v) in [("BWA1", addr), ("BWC1", bwc1(a)), ("WT", WT_DTS_WP1)] {
            expected.iter_mut().find(|x| x.0 == n).unwrap().1 = v;
        }
        write(j, reg::BWA1, addr)?;
        write(j, reg::BWC1, bwc1(a))?;
        write(j, reg::WT, WT_DTS_WP1)?;
        let t = Instant::now();
        let armed = read_all(j)?;
        if armed != expected {
            return Ok((expected, armed.clone(), Some(0.0), armed, 0));
        }
        let mut polls = 0;
        loop {
            crate::clock::sleep(every);
            let now = read_all(j)?;
            polls += 1;
            if now != expected {
                return Ok((expected, armed, Some(t.elapsed().as_secs_f64()), now, polls));
            }
            if t.elapsed().as_secs_f64() > secs {
                return Ok((expected, armed, None, now, polls));
            }
        }
    })();
    // disarmed whatever happened
    let d = write(j, reg::WT, 0).and_then(|_| write(j, reg::BWC1, 0)).and_then(|_| write(j, reg::DC1, 0));
    j.pause_dr()?;
    let (expected, armed, changed_s, at_end, polls) = r?;
    d?;
    Ok(BusWatch { client: client_name(ir), ir_capture, before, expected, armed, changed_s, at_end, polls })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;
    use crate::fake_e200::FakeE200;

    fn jtag() -> Dap<FakeE200> {
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        d
    }

    #[test]
    fn a_client_takes_writes_and_reads_them_back() {
        let mut j = jtag();
        assert_eq!(enter(&mut j, IR_NXDM).unwrap() & 0b11, 0b01);
        write(&mut j, reg::BWA1, 0x4001_0300).unwrap();
        assert_eq!(read(&mut j, reg::BWA1).unwrap(), 0x4001_0300);
        // eDMA_B's client is another set of registers
        j.pause_dr().unwrap();
        enter(&mut j, IR_NXDM_B).unwrap();
        assert_eq!(read(&mut j, reg::BWA1).unwrap(), 0);
    }

    #[test]
    fn a_watch_with_a_hit_says_what_moved_and_disarms() {
        let mut j = jtag();
        // the fake's eDMA_A writes 0x4001_0300 once armed
        j.transport.client_bus = Some((IR_NXDM, 0x4001_0300, true));
        let w = bus_watch(&mut j, IR_NXDM, 0x4001_0300, Access::Write, 1.0, Duration::ZERO).unwrap();
        assert!(w.changed_s.is_some(), "{w:?}");
        let dc1 = w.at_end.iter().find(|x| x.0 == "DC1").unwrap().1;
        assert_eq!(dc1 & 0b111, 0b010, "{w:?}");
        enter(&mut j, IR_NXDM).unwrap();
        assert_eq!(read(&mut j, reg::WT).unwrap(), 0);
        assert_eq!(read(&mut j, reg::BWC1).unwrap(), 0);
    }

    #[test]
    fn no_hit_elsewhere_or_on_the_other_client() {
        for (ir, addr) in [(IR_NXDM, 0x4001_0380), (IR_NXDM_B, 0x4001_0300)] {
            let mut j = jtag();
            j.transport.client_bus = Some((IR_NXDM, 0x4001_0300, true));
            let w = bus_watch(&mut j, ir, addr, Access::Write, 0.02, Duration::ZERO).unwrap();
            assert!(w.changed_s.is_none(), "{ir:#b} {addr:#x}: {w:?}");
        }
        // a read watch doesn't take a write
        let mut j = jtag();
        j.transport.client_bus = Some((IR_NXDM, 0x4001_0300, true));
        assert!(bus_watch(&mut j, IR_NXDM, 0x4001_0300, Access::Read, 0.02, Duration::ZERO).unwrap().changed_s.is_none());
    }
}
