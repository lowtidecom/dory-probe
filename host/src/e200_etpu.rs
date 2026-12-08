//! The MPC5777C's eTPU Nexus over JTAG alone: the NDEDI (eTPU_A = ENGINE1, eTPU_B = ENGINE2) and the NSEDI (eTPU_C),
//! RM Rev. 8 ch. 60. Each is a TAP of its own behind the JTAGC, reached as the NXDM/NXSI clients are
//! ([`crate::e200_client`]): the JTAGC's ACCESS_AUX instruction, then the client's 4-bit IR NEXUS-ENABLE (0b0000),
//! then two DR passes per register (an 8-bit select, index above a write bit, then the data).
//!
//! Which JTAGC instruction: Table 58-2's description column is printed one row low (as for NXDM/NXSI), so by the names
//! ACCESS_AUX_eTPU 0b10010 is the NDEDI and ACCESS_AUX_eTPU_Secondary 0b10110 the NSEDI. [`did`] says which answers:
//! the NDEDI's DID is 0x4822_401D, the NSEDI's 0x4812_401D (Table 60-1, PRN 4, DC 0x20, PIN 0x224/0x124, MIC 0xE).
//!
//! The registers are per client: CSC (index 1, 8 bits) picks one by its SRC value (Table 60-1: ENGINE1 2, ENGINE2 3,
//! CDC 4 on the NDEDI; ENGINE1 0xA, CDC 0xC on the NSEDI). A write loads what is in the shifter at UPDATE-DR, so a
//! register is written with exactly its own width.
//!
//! Debug (§60.8.3): DC DBE + DBR halts at the end of the microcycle; SS + CBR (DBR clear) runs one microcycle and halts
//! again; DBE + CBR with DBR clear resumes. DS DBS says halted. MPC (index 70) and CFSR (71) read 0 unless halted.
//! JCOMP dropping at the end of a command resets the clients (§59.5.7) and with them DC, so a halt held across
//! commands needs the TAP enable kept (a session, `dory serve`).

use crate::clock::Instant;
use crate::dap::Error;
use crate::e200::{value, Jtag, Scan, JTAGC_IR_LEN};
use std::time::Duration;

pub const IR_NDEDI: u32 = 0b10010;
pub const IR_NSEDI: u32 = 0b10110;
pub const CLIENT_IR_LEN: usize = 4;
pub const NEXUS_ENABLE: u64 = 0;

pub const DID_NDEDI: u32 = 0x4822_401D;
pub const DID_NSEDI: u32 = 0x4812_401D;

/// Register indices (Table 60-3)
pub mod reg {
    pub const DID: u8 = 0;
    pub const CSC: u8 = 1;
    pub const DC: u8 = 2;
    pub const DS: u8 = 4;
    pub const WT: u8 = 11;
    pub const DTC: u8 = 13;
    pub const BWC1: u8 = 22;
    pub const BWC2: u8 = 23;
    pub const BWC3: u8 = 24;
    pub const BWA1: u8 = 30;
    pub const BWA2: u8 = 31;
    pub const BWD1: u8 = 38;
    pub const BWD2: u8 = 39;
    pub const PTCE: u8 = 64;
    pub const INST: u8 = 69;
    pub const MPC: u8 = 70;
    pub const CFSR: u8 = 71;
}

/// DC fields (Figure 60-3)
pub mod dc {
    pub const CHW: u32 = 1 << 31;
    pub const PINS: u32 = 1 << 30;
    pub const CLKS: u32 = 1 << 29;
    pub const CBT: u32 = 1 << 28;
    pub const HTWIN: u32 = 1 << 27;
    pub const EBC: u32 = 1 << 26;
    /// write-only, reads 0; the figure puts it between bits 25 and 24 (24 taken: a step that halts again says so)
    pub const CBR: u32 = 1 << 24;
    pub const CBI: u32 = 1 << 14;
    pub const DBE: u32 = 1 << 13;
    pub const DBR: u32 = 1 << 12;
    pub const SS: u32 = 1 << 8;
}

/// DS fields (Figure 60-4)
pub mod ds {
    pub const HAT: u32 = 1 << 28;
    pub const IIBP: u32 = 1 << 27;
    pub const CBP: u32 = 1 << 26;
    pub const TBP: u32 = 1 << 25;
    pub const EBP: u32 = 1 << 24;
    pub const BP_SHIFT: u32 = 8;
    pub const DBS: u32 = 1 << 5;
    pub const STP: u32 = 1 << 4;
    pub const HWE: u32 = 1 << 3;
    pub const HWB: u32 = 1 << 2;
    pub const SWB: u32 = 1 << 1;
    pub const SSS: u32 = 1 << 0;
}

/// BWC1/2 fields (Figure 60-7; the figure's columns put BWE 31:30, BRW 29:28, BME 23:20, BSU 19:18, BWO 17:15,
/// EOC 14, SCMSK 10:6, SCMV 4:0) and BWA1/2 (Figure 60-9: BWAM 31:18, BWA 15:2, so a byte microPC goes straight in)
pub mod bw {
    pub const BWE_BREAK: u32 = 0b01 << 30;
    pub const BWE_WATCH: u32 = 0b11 << 30;
    /// compare the instruction address with BWA
    pub const BWO_INSN: u32 = 0b100 << 15;
    /// compare an SPRAM read/write access's address with BWA (Table 60-10)
    pub const BWO_DATA_ADDR: u32 = 0b101 << 15;
    /// compare an SPRAM write's data and address with BWD and BWA
    pub const BWO_DATA_BOTH: u32 = 0b111 << 15;
    pub const BWO_MASK: u32 = 0b111 << 15;
    /// BRW: which SPRAM accesses match
    pub const BRW_READ: u32 = 0b00 << 28;
    pub const BRW_WRITE: u32 = 0b01 << 28;
    pub const BRW_ANY: u32 = 0b10 << 28;
    pub const EOC: u32 = 1 << 14;
    /// all 14 address bits compared
    pub const BWAM_ALL: u32 = 0x3FFF << 18;
}

/// BWC and BWA for a breakpoint on the microinstruction at byte address `mpc` (any channel: SCMSK 0)
pub fn insn_break(mpc: u32) -> (u32, u32) {
    (bw::BWE_BREAK | bw::BWO_INSN, bw::BWAM_ALL | (mpc & 0xFFFC))
}

/// Which SPRAM accesses a data breakpoint matches
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rw {
    Read,
    Write,
    Any,
}

/// A data breakpoint: an SPRAM byte address as the engine sees it (an SDM offset, 14 bits; the word holding it
/// matches), which accesses, and for a write a value to match as well (all of BWD's bytes compared, BME 0; Table
/// 60-13: a 24-bit write compares BWD's low 24 bits, an 8-bit one its top 8)
#[derive(Clone, Copy, Debug)]
pub struct DataBreak {
    pub addr: u32,
    pub rw: Rw,
    pub value: Option<u32>,
    /// the address bits compared (BWAM, bits 15:2 of the SDM offset); None: all of them
    pub mask: Option<u32>,
}

/// BWC, BWA and BWD for a data breakpoint (any channel: SCMSK 0). BWO 101 (address) or, with a value, 111 (data and
/// address of a write)
pub fn data_break(d: &DataBreak) -> Result<(u32, u32, u32), Error> {
    if d.addr > 0x3FFF {
        return Err(err(format!("{:#x}: an SPRAM address is 14 bits (an SDM offset below 0x4000)", d.addr)));
    }
    let brw = match d.rw {
        Rw::Read => bw::BRW_READ,
        Rw::Write => bw::BRW_WRITE,
        Rw::Any => bw::BRW_ANY,
    };
    let bwam = d.mask.map_or(bw::BWAM_ALL, |m| (m & 0xFFFC) << 16);
    let bwa = bwam | (d.addr & 0x3FFC);
    match d.value {
        Some(_) if d.rw != Rw::Write => Err(err("a value can only be matched on a write (BWO 111)")),
        Some(v) => Ok((bw::BWE_BREAK | bw::BRW_WRITE | bw::BWO_DATA_BOTH, bwa, v)),
        None => Ok((bw::BWE_BREAK | brw | bw::BWO_DATA_ADDR, bwa, 0)),
    }
}

/// SDM on the bus: eTPU_A/B's (shared by both engines) and eTPU_C's (RM §37.6; P101 and P116 of the eTPU session)
pub const SDM_AB: u32 = 0xC3FC_8000;
pub const SDM_C: u32 = 0xFFE0_8000;

/// The register dump, one B2 word per register from the eTPU session (m77-etpu, 2026-12-06): `p[23:0] = REG + 0
/// [noflags]; chan_prm[AID] = p[23:0]`, AID in bits 6:0 (0 here). Each overwrites P[23:0], so P goes first. The
/// second set's words (T4BBS 110) read through the A source's second register set; T4ABS 0101 is left out (it
/// also loads MatchA/B into ERTA/B). Only P and TCR1 had run on silicon before this.
pub const DUMP: [(&str, u32); 20] = [
    ("P[23:0]", 0xBFF8_7B80),
    ("P[31:24]", 0xBFF2_7B80),
    ("A", 0xBFF9_7B80),
    ("SR", 0xBFFA_7B80),
    ("DIOB", 0xBFFB_7B80),
    ("TCR1", 0xBFFC_7B80),
    ("TCR2", 0xBFFD_7B80),
    ("ERTA", 0xBFFE_7B80),
    ("ERTB", 0xBFF3_7B80),
    ("D", 0xBFF4_7B80),
    ("C", 0xBFD1_7B80),
    ("TPR", 0xBFD2_7B80),
    ("B", 0xBFD3_7B80),
    ("TRR", 0xBFD4_7B80),
    ("RAR", 0xBFD6_7B80),
    ("MACH", 0xBFD7_7B80),
    ("MACL", 0xBFD8_7B80),
    ("CHAN", 0xBFD9_7B80),
    ("CHAN_BASE", 0xBFDA_7B80),
    ("ENGINE_BASE", 0xBFDB_7B80),
];

/// A1 `p = imm` (24 bits), as etpu_asm.enc("A1", IMM=v, T2D=0) lays the immediate out: base 0x400, then each bit
const A1_IMM_BITS: [u32; 24] = [5, 6, 20, 21, 22, 23, 24, 25, 2, 7, 8, 9, 11, 26, 27, 28, 12, 13, 14, 15, 16, 17, 18, 19];

pub fn a1_p(v: u32) -> u32 {
    A1_IMM_BITS.iter().enumerate().fold(0x400, |w, (i, b)| w | ((v >> i & 1) << b))
}

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

/// An engine: its JTAGC instruction and its CSC value
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Engine {
    pub name: &'static str,
    pub ir: u32,
    pub src: u8,
}

pub fn engine(name: &str) -> Option<Engine> {
    match name {
        "a" => Some(Engine { name: "eTPU_A (NDEDI ENGINE1)", ir: IR_NDEDI, src: 2 }),
        "b" => Some(Engine { name: "eTPU_B (NDEDI ENGINE2)", ir: IR_NDEDI, src: 3 }),
        "c" => Some(Engine { name: "eTPU_C (NSEDI ENGINE1)", ir: IR_NSEDI, src: 0xA }),
        _ => None,
    }
}

/// Hand the TAP to the client behind JTAGC instruction `ir` and load its NEXUS-ENABLE. Returns what its IR captured.
pub fn enter<J: Jtag>(j: &mut J, ir: u32) -> Result<u32, Error> {
    j.pause_dr()?;
    let r = j.scans(&[Scan::ir(ir as u64, JTAGC_IR_LEN), Scan::ir(NEXUS_ENABLE, CLIENT_IR_LEN)])?;
    let cap = value(&r[0]) as u32;
    if cap & 0b11 != 0b01 {
        return Err(err(format!("the JTAGC's IR captured {cap:#07b}, not 0bxxx01, selecting {ir:#07b}")));
    }
    Ok(value(&r[1]) as u32)
}

/// Read register `idx` of the selected client (32 bits shifted; the first bits out are the register's)
pub fn read<J: Jtag>(j: &mut J, idx: u8) -> Result<u32, Error> {
    let r = j.scans(&[Scan::dr((idx as u128) << 1, 8), Scan::dr(0, 32)])?;
    Ok(value(&r[1]) as u32)
}

/// Write register `idx` with `bits` bits of `v` (the register's own width)
pub fn write_n<J: Jtag>(j: &mut J, idx: u8, v: u32, bits: usize) -> Result<(), Error> {
    j.scans(&[Scan::dr((idx as u128) << 1 | 1, 8), Scan::dr(v as u128, bits)])?;
    Ok(())
}

pub fn write<J: Jtag>(j: &mut J, idx: u8, v: u32) -> Result<(), Error> {
    write_n(j, idx, v, 32)
}

/// Point the client's CSC at `src`, and read it back
pub fn select<J: Jtag>(j: &mut J, src: u8) -> Result<u8, Error> {
    write_n(j, reg::CSC, src as u32, 8)?;
    Ok(read(j, reg::CSC)? as u8)
}

/// Enter `e`'s interface and select its engine; checks CSC took
pub fn open<J: Jtag>(j: &mut J, e: Engine) -> Result<(), Error> {
    enter(j, e.ir)?;
    let got = select(j, e.src)?;
    if got != e.src {
        return Err(err(format!("{}: CSC reads {got:#04x} after writing {:#04x}", e.name, e.src)));
    }
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Status {
    pub dc: u32,
    pub ds: u32,
    pub halted: bool,
    /// 0 unless halted (RM)
    pub mpc: u32,
    pub cfsr: u32,
}

/// What `etpu status` calls the engine's state. LS46 (G9408): stock's SIU_HLT1 stops both engines (DS STP, RM §60.6.1:
/// stop mode from the IPI line or ECR MDIS), and the line said "running"; running is neither debug-halted nor stopped
pub fn state_word(s: &Status) -> &'static str {
    if s.halted {
        "halted"
    } else if s.ds & ds::STP != 0 {
        "stopped (DS STP: stop mode, from an SIU_HLT1 halt or ECR MDIS), not debug-halted"
    } else {
        "running"
    }
}

pub fn status<J: Jtag>(j: &mut J) -> Result<Status, Error> {
    let dc = read(j, reg::DC)?;
    let ds = read(j, reg::DS)?;
    let mpc = read(j, reg::MPC)?;
    let cfsr = read(j, reg::CFSR)?;
    Ok(Status { dc, ds, halted: ds & ds::DBS != 0, mpc, cfsr })
}

/// Poll DS until DBS is `want`, up to `secs`; returns the DS that settled it
pub fn wait_dbs<J: Jtag>(j: &mut J, want: bool, secs: f64) -> Result<u32, Error> {
    let t = Instant::now();
    loop {
        let d = read(j, reg::DS)?;
        if (d & ds::DBS != 0) == want {
            return Ok(d);
        }
        if t.elapsed().as_secs_f64() > secs {
            return Err(err(format!("DS {d:#010x}: DBS still {} after {secs} s", !want as u8)));
        }
        crate::clock::sleep(Duration::from_millis(1));
    }
}

/// Halt: DC DBE + DBR (other DC bits kept); returns DS once halted
pub fn halt<J: Jtag>(j: &mut J, secs: f64) -> Result<u32, Error> {
    let d = read(j, reg::DC)?;
    write(j, reg::DC, (d & !dc::SS) | dc::DBE | dc::DBR)?;
    wait_dbs(j, true, secs)
}

/// One microcycle from a halt (§60.8.3.6: CBR, SS, DBR clear), then halted again; returns (DS, MPC) after
pub fn step<J: Jtag>(j: &mut J, secs: f64) -> Result<(u32, u32), Error> {
    let d = read(j, reg::DC)?;
    write(j, reg::DC, (d & !dc::DBR) | dc::DBE | dc::SS | dc::CBR)?;
    let s = wait_dbs(j, true, secs)?;
    Ok((s, read(j, reg::MPC)?))
}

/// Force one microinstruction while halted (§60.8.3.8: write INST; the engine stays halted). A branch with its
/// condition met loads the microPC (with FLS 0 it also swaps the prefetched word for a NOP); anything else leaves it.
/// Returns the status after. Refuses unless halted: the RM gives no meaning to INST outside debug mode.
pub fn force<J: Jtag>(j: &mut J, word: u32) -> Result<Status, Error> {
    let d = read(j, reg::DS)?;
    if d & ds::DBS == 0 {
        return Err(err(format!("DS {d:#010x}: not halted, so no forced instruction (halt first)")));
    }
    let dc0 = hold(j)?;
    let r = write(j, reg::INST, word);
    let back = write(j, reg::DC, dc0);
    r?;
    back?;
    status(j)
}

/// Before forced instructions: DC DBE and DBR set (the other bits kept), so the engine stays halted after each
/// one. Halted by a breakpoint or a step, DBR is clear, and the first forced word let the thread run on (G7706,
/// m77-etpu's P139/P140); `etpu halt` sets DBR, which is why run 8 (P104) worked. Returns DC as it was, for
/// putting back after (CBR reads 0, so writing it back resumes nothing).
pub fn hold<J: Jtag>(j: &mut J) -> Result<u32, Error> {
    let d = read(j, reg::DC)?;
    if d & (dc::DBE | dc::DBR) != dc::DBE | dc::DBR {
        write(j, reg::DC, (d & !dc::CBR) | dc::DBE | dc::DBR)?;
    }
    Ok(d & !dc::CBR)
}

/// Breakpoint `slot` (1 or 2) on byte address `mpc`, or off with None. §60.6.1.7: BWE to 0 first, then the other
/// fields, then BWE. Also sets DC DBE (other DC bits kept), without which a breakpoint doesn't halt. Returns the
/// BWC and BWA read back.
pub fn set_break<J: Jtag>(j: &mut J, slot: u8, mpc: Option<u32>) -> Result<(u32, u32), Error> {
    let (c, a, _) = arm(j, slot, mpc.map(|m| {
        let (c, a) = insn_break(m);
        (c, a, None)
    }))?;
    Ok((c, a))
}

/// A data breakpoint in `slot` (or the slot off with None), as [`set_break`]; returns BWC, BWA and BWD read back
pub fn set_data_break<J: Jtag>(j: &mut J, slot: u8, d: Option<&DataBreak>) -> Result<(u32, u32, u32), Error> {
    let w = match d {
        Some(d) => {
            let (c, a, v) = data_break(d)?;
            Some((c, a, Some(v)))
        }
        None => None,
    };
    arm(j, slot, w)
}

/// BWE to 0 first, then BWA (and BWD), the other BWC fields, then BWE (§60.6.1.7's three steps); DC DBE on
fn arm<J: Jtag>(j: &mut J, slot: u8, w: Option<(u32, u32, Option<u32>)>) -> Result<(u32, u32, u32), Error> {
    let (c, a, dr) = match slot {
        1 => (reg::BWC1, reg::BWA1, reg::BWD1),
        2 => (reg::BWC2, reg::BWA2, reg::BWD2),
        _ => return Err(err(format!("breakpoint {slot}: 1 or 2"))),
    };
    write(j, c, 0)?;
    if let Some((bwc, bwa, bwd)) = w {
        write(j, a, bwa)?;
        if let Some(v) = bwd {
            write(j, dr, v)?;
        }
        write(j, c, bwc & !(0b11 << 30))?;
        write(j, c, bwc)?;
        let d = read(j, reg::DC)?;
        write(j, reg::DC, (d & !dc::SS) | dc::DBE)?;
    }
    Ok((read(j, c)?, read(j, a)?, read(j, dr)?))
}

/// Resume: DBR and SS clear, CBR; DBE left as `keep_dbe` says (set: breakpoints still halt). Returns DS after.
pub fn go<J: Jtag>(j: &mut J, keep_dbe: bool) -> Result<u32, Error> {
    let d = read(j, reg::DC)?;
    let base = d & !(dc::DBR | dc::SS);
    write(j, reg::DC, base | dc::DBE | dc::CBR)?;
    if !keep_dbe {
        write(j, reg::DC, base & !dc::DBE)?;
    }
    read(j, reg::DS)
}

/// DC's set fields by name
pub fn dc_names(v: u32) -> Vec<String> {
    let mut o: Vec<String> = [(dc::CHW, "CHW"), (dc::PINS, "PINS"), (dc::CLKS, "CLKS"), (dc::CBT, "CBT"), (dc::HTWIN, "HTWIN"), (dc::EBC, "EBC"), (dc::CBI, "CBI"), (dc::DBE, "DBE"), (dc::DBR, "DBR"), (dc::SS, "SS")]
        .iter()
        .filter(|(m, _)| v & m != 0)
        .map(|(_, n)| n.to_string())
        .collect();
    let ovc = (v >> 5) & 7;
    let eic = (v >> 3) & 3;
    let tm = v & 7;
    if ovc != 0 {
        o.push(format!("OVC {ovc:#05b}"));
    }
    if eic != 0 {
        o.push(format!("EIC {eic:#04b}"));
    }
    if tm != 0 {
        o.push(format!("TM {tm:#05b}"));
    }
    o
}

/// DS's set fields by name, BP split into its sources (Table 60-7)
pub fn ds_names(v: u32) -> Vec<String> {
    let mut o: Vec<String> = [(ds::HAT, "HAT"), (ds::IIBP, "IIBP"), (ds::CBP, "CBP"), (ds::TBP, "TBP"), (ds::EBP, "EBP"), (ds::DBS, "DBS"), (ds::STP, "STP"), (ds::HWE, "HWE"), (ds::HWB, "HWB"), (ds::SWB, "SWB"), (ds::SSS, "SSS")]
        .iter()
        .filter(|(m, _)| v & m != 0)
        .map(|(_, n)| n.to_string())
        .collect();
    let bp = (v >> ds::BP_SHIFT) & 0x7F;
    for (i, n) in ["BP:BWC1", "BP:BWC2", "BP:CHAN write", "BP:HSR", "BP:link", "BP:MRL", "BP:TDL"].iter().enumerate() {
        if bp & (0x40 >> i) != 0 {
            o.push(n.to_string());
        }
    }
    o
}

/// CFSR (Figure 60-17), every field: the EAU and MDU flags, the channel's flags, its HSR and pin state
pub fn cfsr_fields(v: u32) -> Vec<(&'static str, u32)> {
    let b = |n: u32| (v >> n) & 1;
    vec![
        ("V", b(31)),
        ("N", b(30)),
        ("C", b(29)),
        ("Z", b(28)),
        ("MV", b(27)),
        ("MN", b(26)),
        ("MC", b(25)),
        ("MZ", b(24)),
        ("TDL1", b(23)),
        ("TDL2", b(22)),
        ("MRL1", b(21)),
        ("MRL2", b(20)),
        ("LSR", b(19)),
        ("SMLCK", b(18)),
        ("FM", (v >> 16) & 3),
        ("SRI", b(15)),
        ("HSR", (v >> 12) & 7),
        ("FLAG0", b(11)),
        ("FLAG1", b(10)),
        ("MRLE1", b(9)),
        ("MRLE2", b(8)),
        ("ITDL1", b(7)),
        ("ITDL2", b(6)),
        ("IMRL1", b(5)),
        ("IMRL2", b(4)),
        ("PSS", b(3)),
        ("PSTI", b(2)),
        ("PSTO", b(1)),
        ("OBE", b(0)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn did_from_table_60_1() {
        let did = |prn: u32, dcn: u32, pin: u32, mic: u32| prn << 28 | dcn << 22 | pin << 12 | mic << 1 | 1;
        assert_eq!(did(4, 0x20, 0x224, 0xE), DID_NDEDI);
        assert_eq!(did(4, 0x20, 0x124, 0xE), DID_NSEDI);
    }

    #[test]
    fn a1_matches_etpu_asm() {
        // etpu_asm.enc("A1", IMM=v, T2D=0) for these, and P101's listing (p = 0x4 at 0x020e)
        assert_eq!(a1_p(0), 0x400);
        assert_eq!(a1_p(1), 0x420);
        assert_eq!(a1_p(4), 0x0010_0400);
        assert_eq!(a1_p(0x12_3456), 0x0551_2D40);
        assert_eq!(a1_p(0xFF_FFFF), 0x1FFF_FFE4);
    }

    #[test]
    fn breakpoint_words() {
        // P104's jump at word 0x203 = byte 0x80C
        assert_eq!(insn_break(0x80C), (0x4002_0000, 0xFFFC_080C));
    }

    #[test]
    fn decoders() {
        assert_eq!(dc_names(dc::DBE | dc::DBR | 0b011 << 5 | 0b100), vec!["DBE", "DBR", "OVC 0b011", "TM 0b100"]);
        assert_eq!(ds_names(ds::DBS | ds::SSS | 0x40 << 8), vec!["DBS", "SSS", "BP:BWC1"]);
        let f = cfsr_fields(0xF000_7001);
        assert_eq!(&f[..4], &[("V", 1), ("N", 1), ("C", 1), ("Z", 1)]);
        assert!(f.contains(&("HSR", 7)) && f.contains(&("OBE", 1)) && f.contains(&("MZ", 0)));
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    /// LS46: stock's DS 0x10 (STP) is "stopped", DBS is "halted" whatever else is set, 0 is "running"
    #[test]
    fn stopped_is_not_running() {
        let st = |ds: u32| Status { dc: 0, ds, halted: ds & ds::DBS != 0, mpc: 0, cfsr: 0 };
        assert!(state_word(&st(0x10)).starts_with("stopped (DS STP"));
        assert_eq!(state_word(&st(ds::DBS | ds::STP)), "halted");
        assert_eq!(state_word(&st(0)), "running");
    }
}
