//! e200 debug over JTAG: the JTAGC's ACCESS_AUX_TAP_ONCE, then the core's OnCE (dulse-design docs/141 P5).
//!
//! Written for the e200z0h in the MPC5606BK (RM rev 2 §35.9) and checked against AN4365 (MPC56xx flash
//! programming through Nexus/JTAG) and the e200z6 core manual's OnCE chapter, via
//! `claude-mpc565/docs/e200_once_nexus.md`. The z0h has Nexus class 1 only: no Nexus read/write block
//! (AN4365 §3), so memory is reached by stuffing VLE loads and stores through the CPU scan chain. The
//! instruction words below were assembled with CodeWarrior's `mwasmeppc -proc zen -vle` and read back from
//! the object file, not taken from memory.
//!
//! Bit order. OnCE registers number bit 0 as the MSB; here every register is an ordinary integer (MSB on
//! the left), shifted LSB first, which is what the hardware wants (the LSB is OnCE bit 31, or bit 9 of the
//! 10-bit OCMD). The CPU scan register CPUSCR is six words, WBBRlow nearest TDO, so as one 192-bit integer
//! shifted LSB first it is `CTL<<160 | IR<<128 | PC<<96 | MSR<<64 | WBBRhigh<<32 | WBBRlow`.
//!
//! TAP ownership. Loading ACCESS_AUX_TAP_ONCE (0b10001) into the JTAGC's 5-bit IR hands TDI/TMS to the
//! OnCE TAP, whose IR is the 10-bit OCMD and whose Capture-IR value is the OnCE status register (OSR). The
//! JTAGC takes the TAP back at Update-DR after a Pause-DR, so the scans here never pass Pause-DR, except
//! [`Once::release`], which does it on purpose.

use crate::dap::{Dap, Error, JtagSeq, Transport};
use crate::jtag;
use crate::clock::Instant;
use std::time::Duration;

/// JTAGC instructions (RM Table 35-3)
pub const JTAGC_IR_LEN: usize = 5;
pub const IR_IDCODE: u32 = 0b00001;
pub const IR_BYPASS: u32 = 0b11111;
pub const IR_ACCESS_AUX_TAP_ONCE: u32 = 0b10001;
/// The MPC5777C's second computational core (RM Rev. 8.1 Table 58-2 p.2924: ACCESS_AUX_ONCE_1)
pub const IR_ACCESS_AUX_ONCE_1: u32 = 0b11001;

/// The OnCE JTAG IDs of the cores whose debug events go to EDBSR0 while DBCR0[EDM] is set (the e200z759n3:
/// CRM Rev. 2 §12.4.1.2), not to DBSR as on the z0h
pub const EDBSR_ONCE_IDS: [u32; 1] = [0x07C4_601D];
/// On a z7, [`Once::write_words`] from here up is word stores, not doubleword pairs: the MPC5777C's peripheral
/// bridges (PBRIDGE_B 0xC3F8_0000 on, eTPU at 0xC3FC_0000, PBRIDGE_A 0xFFE0_0000 on) have no 64-bit ECC to keep and
/// holes next to real registers. SRAM (0x4000_0000) and everything else below keep the pairs.
/// The MPC5777C's system SRAM, 512 KB from 0x4000_0000, ECC per doubleword
pub const SRAM_Z7: u32 = 0x4000_0000;
pub const SRAM_Z7_LEN: u32 = 0x8_0000;
pub const PERIPH_64_OFF: u32 = 0xC000_0000;
/// The JTAGC's Capture-IR value as read on the MPC5606BK (0N13E) 2026-11-29. RM rev 2 §35.7.1 says
/// 0b10101; the silicon gives the plain 1149.1 0b00001. Only the `..01` is checked.
pub const JTAGC_IR_CAPTURE: u32 = 0b00001;
pub const JTAGC_IR_CAPTURE_RM: u32 = 0b10101;

/// OCMD fields, as an integer: R/W<<9 | GO<<8 | EX<<7 | RS
pub const OCMD_READ: u16 = 0x200;
pub const OCMD_GO: u16 = 0x100;
pub const OCMD_EX: u16 = 0x080;
pub const OCMD_LEN: usize = 10;

/// OnCE register selects (RM Table 35-4, e200z6RM Table 10-7)
pub mod rs {
    pub const JTAG_ID: u16 = 0x02;
    pub const CPUSCR: u16 = 0x10;
    pub const NONE: u16 = 0x11;
    pub const OCR: u16 = 0x12;
    pub const IAC1: u16 = 0x20;
    pub const IAC2: u16 = 0x21;
    pub const IAC3: u16 = 0x22;
    pub const IAC4: u16 = 0x23;
    pub const DAC1: u16 = 0x24;
    pub const DAC2: u16 = 0x25;
    pub const DBSR: u16 = 0x30;
    pub const DBCR0: u16 = 0x31;
    pub const DBCR1: u16 = 0x32;
    pub const DBCR2: u16 = 0x33;
    // e200z759n3 only (CRM Rev. 2 Table 12-24 pp.704-705)
    pub const DVC1: u16 = 0x26;
    pub const DVC2: u16 = 0x27;
    pub const IAC5: u16 = 0x28;
    pub const IAC6: u16 = 0x29;
    pub const IAC7: u16 = 0x2A;
    pub const IAC8: u16 = 0x2B;
    pub const DBCNT: u16 = 0x2C;
    pub const PCFIFO: u16 = 0x2D;
    pub const EDBCR0: u16 = 0x2E;
    pub const EDBSR0: u16 = 0x2F;
    pub const DBCR3: u16 = 0x34;
    pub const DBCR4: u16 = 0x35;
    pub const DBCR5: u16 = 0x36;
    pub const DBCR6: u16 = 0x37;
    pub const EDBSRMSK0: u16 = 0x3C;
    pub const DDAM: u16 = 0x3D;
    pub const DEVENT: u16 = 0x3E;
    pub const DBERC0: u16 = 0x3F;
    pub const CDACNTL: u16 = 0x7A;
    pub const CDADATA: u16 = 0x7B;
    pub const NEXUS3: u16 = 0x7C;
    pub const ENABLE_ONCE: u16 = 0x7E;
    pub const BYPASS: u16 = 0x7F;
}

/// OSR bits as an integer (bit 0 of the OSR is the MSB, 0x200)
pub mod osr {
    pub const MCLK: u16 = 0x200;
    pub const ERR: u16 = 0x100;
    pub const CHKSTOP: u16 = 0x080;
    pub const RESET: u16 = 0x040;
    pub const HALT: u16 = 0x020;
    pub const STOP: u16 = 0x010;
    pub const DEBUG: u16 = 0x008;
    /// The core is in `wait`. Until G8063 Dory took this bit for part of the fixed capture and refused a waiting core
    /// as 'the OnCE TAP didn't answer' (NW1, 2026-12-06)
    pub const WAIT: u16 = 0x004;
    /// The low two bits always read 0b01 (1149.1 IR capture)
    pub const FIXED_MASK: u16 = 0x003;
    pub const FIXED: u16 = 0x001;
}

/// OCR bits
pub mod ocr {
    /// D_DMDIS (e200z759n3 CRM Rev. 2 Figure 12-23, Table 12-25 p.707): the debugger's data accesses skip the MMU,
    /// 1:1, with WIMGE from the D_D* bits below and no TLB miss; D_DI cache-inhibited, D_DG guarded. Bits 16, 20, 22
    /// (big-endian numbering). Until 2026-12-05 these were 0x1000 and 0x0400, D_DW and D_DM: the debugger's loads
    /// were cacheable and filled D-cache lines (bench, nexus-cache.md runs 4-5)
    pub const DMDIS: u32 = 0x0000_8000;
    pub const D_DW: u32 = 0x0000_1000;
    pub const D_DI: u32 = 0x0000_0800;
    pub const D_DM: u32 = 0x0000_0400;
    pub const D_DG: u32 = 0x0000_0200;
    pub const WKUP: u32 = 0x0000_0004;
    pub const FDB: u32 = 0x0000_0002;
    pub const DR: u32 = 0x0000_0001;
}

/// EDBCR0 bits (e200z759n3 CRM Rev. 2 Table 12-18 p.691)
pub mod edbcr0 {
    pub const EDM: u32 = 0x8000_0000;
    /// dnh and se_dnh halt the core whatever EDM says
    pub const DNH_EN: u32 = 0x4000_0000;
}

/// DBCR0 bits (as 32-bit integers; the core manual numbers them 32-63)
pub mod dbcr0 {
    pub const EDM: u32 = 0x8000_0000;
    pub const IDM: u32 = 0x4000_0000;
    pub const ICMP: u32 = 0x0800_0000;
    pub const IAC1: u32 = 0x0080_0000;
    pub const IAC2: u32 = 0x0040_0000;
    pub const IAC3: u32 = 0x0020_0000;
    pub const IAC4: u32 = 0x0010_0000;
    /// DAC1 on loads, on stores; DAC2 the same (the two-bit Book E fields, bits 44-47)
    pub const DAC1R: u32 = 0x0008_0000;
    pub const DAC1W: u32 = 0x0004_0000;
    pub const DAC2R: u32 = 0x0002_0000;
    pub const DAC2W: u32 = 0x0001_0000;
    /// IAC5-8's enables, e200z759n3 only (CRM Rev. 2 Table 12-6, bits 17-20); reserved, and read 0, elsewhere
    pub const IAC5: u32 = 0x0000_4000;
    pub const IAC6: u32 = 0x0000_2000;
    pub const IAC7: u32 = 0x0000_1000;
    pub const IAC8: u32 = 0x0000_0800;
    /// The bits `dory e200 break`/`watch`/`dreg` own: kept by every session, cleared only by `--clear`
    pub const USER: u32 = IAC1 | IAC2 | IAC3 | IAC4 | IAC5 | IAC6 | IAC7 | IAC8 | DAC1R | DAC1W | DAC2R | DAC2W;
}

/// DBERC0, the resources a hardware debugger (EDM 1) hands back to software (e200z759n3 CRM Rev. 2 §12.3.4,
/// Figure 12-12, Table 12-14, PDF p. 679-681; OnCE register 0x3F, only writable through the OnCE). The CRM has it
/// unaffected by p_reset_b, cleared by power-on or the OnCE TAP in Test-Logic-Reset; on the DEVB `e200 reset`
/// cleared it (SD35, 3 of 3), so that reset goes through one of those
pub mod dberc0 {
    pub const IDM: u32 = 0x4000_0000;
    pub const DAC1: u32 = 0x0008_0000;
    pub const DAC2: u32 = 0x0002_0000;
    /// `run-ram --sw-dacs` (G8876, H's PB31): DAC1, DAC2 and the Debug interrupt to software; never RST, IAC1
    /// (run-ram's --stop) or BKPT
    pub const SW_DACS: u32 = IDM | DAC1 | DAC2;
}

/// DBSR bits (same positions as DBCR0's enables for IAC and DAC)
pub mod dbsr {
    pub const MRR: u32 = 0x3000_0000;
    pub const ICMP: u32 = 0x0800_0000;
    pub const IAC1: u32 = 0x0080_0000;
    pub const DAC1R: u32 = 0x0008_0000;
    pub const DAC1W: u32 = 0x0004_0000;
    pub const DAC2R: u32 = 0x0002_0000;
    pub const DAC2W: u32 = 0x0001_0000;
    /// VLES, DBSR bit 27 (0x10): the event came from a VLE instruction (e200z759n3 CRM Rev. 2 Table 12-13, PDF
    /// p. 678); set on every DV35 hit, all of them in VLE
    pub const VLES: u32 = 0x0000_0010;

    /// DAC_OFST, DBSR bits 28:30 (0xE): "offset-1 of saved DSRR0 value from the address of the load or store", 0
    /// for a non-DVC DAC, any value for a DVC DAC (CRM Table 12-13; §12.2.2, PDF p. 643: 0 to 5 more instructions
    /// complete, past that with dual issue). DV35 (G8872, 24 hits on four layouts) agrees: the halt pc was the
    /// access + 4 + 4 x this every time; 0 for a plain DAC; 1 for a DVC (--value) hit with an e_addi or a store
    /// after it, 0 with a load or an e_b after it
    pub fn dac_offset(v: u32) -> u32 {
        v >> 1 & 7
    }

    /// What stopped the core, from DBSR
    pub fn names(v: u32) -> Vec<&'static str> {
        let all = [
            (0x0800_0000, "ICMP (step)"),
            (0x0400_0000, "BRT"),
            (0x0200_0000, "IRPT"),
            (0x0100_0000, "TRAP"),
            (0x0080_0000, "IAC1"),
            (0x0040_0000, "IAC2"),
            (0x0020_0000, "IAC3"),
            (0x0010_0000, "IAC4"),
            (0x0008_0000, "DAC1R"),
            (0x0004_0000, "DAC1W"),
            (0x0002_0000, "DAC2R"),
            (0x0001_0000, "DAC2W"),
            (0x0000_8000, "RET"),
        ];
        all.iter().filter(|(b, _)| v & b != 0).map(|(_, n)| *n).collect()
    }
}

/// CTL fields
pub mod ctl {
    pub const INTERNAL: u32 = 0xFFFF_0000;
    pub const PCOFST_SHIFT: u32 = 12;
    pub const PCOFST: u32 = 0x0000_F000;
    pub const PCINV: u32 = 0x0000_0800;
    pub const FFRA: u32 = 0x0000_0400;
    pub const IRSTAT: u32 = 0x0000_03FF;
    /// IRSTAT8: IR holds a VLE instruction. AN4365 §2.6.2 calls it reserved on the e200z0; on the MPC5606BK it
    /// reads 1 at every debug entry, and an injected e_ori with it clear raised an exception (bench,
    /// 2026-11-29): the z0h decodes IR as Book E unless it is set. Every image here carries it.
    pub const IRSTAT8: u32 = 0x0000_0002;
}

/// MSR bits cleared while the debugger runs its own instructions
pub const MSR_EE: u32 = 0x0000_8000;
pub const MSR_CE: u32 = 0x0002_0000;
pub const MSR_ME: u32 = 0x0000_1000;

/// VLE instruction words (mwasmeppc -proc zen -big -vle, read back from the .o)
pub mod vle {
    /// e_ori rA,rS,0: rS<<21 | rA<<16
    pub const E_ORI: u32 = 0x1800_D000;
    /// e_ori r0,r0,0: the VLE no-op the AN recommends
    pub const NOP: u32 = 0x1800_D000;
    pub const E_LWZ_R31_R30: u32 = 0x53FE_0000;
    pub const E_STW_R31_R30: u32 = 0x57FE_0000;
    /// tlbwe and tlbre: X-form, primary opcode 31, the same word in VLE and Book E
    pub const TLBWE: u32 = 0x7C00_07A4;
    pub const TLBRE: u32 = 0x7C00_0764;
    /// e_stmw r30,0(r29) (powerpc-linux-gnu-as -mvle, read back): r30 then r31 as one aligned 64-bit store
    pub const E_STMW_R30_R29: u32 = 0x1BDD_0900;
    pub const E_LHZ_R31_R30: u32 = 0x5BFE_0000;
    pub const E_STH_R31_R30: u32 = 0x5FFE_0000;
    pub const E_LBZ_R31_R30: u32 = 0x33FE_0000;
    pub const E_STB_R31_R30: u32 = 0x37FE_0000;
    pub const MFMSR_R31: u32 = 0x7FE0_00A6;
    pub const MTMSR_R31: u32 = 0x7FE0_0124;
    pub const MFCR_R31: u32 = 0x7FE0_0026;
    pub const MTCRF_FF_R31: u32 = 0x7FEF_F120;
    /// 16-bit: se_illegal, which OCR[FDB] turns into a breakpoint
    pub const SE_ILLEGAL: u16 = 0x0000;
    pub const SE_BLR: u16 = 0x0004;
    pub const SE_NOP: u16 = 0x4400;

    pub fn e_ori(ra: u32, rs: u32) -> u32 {
        E_ORI | (rs & 31) << 21 | (ra & 31) << 16
    }

    /// mfspr rD,SPR (the Book E X-form, which VLE keeps): SPR's halves swapped in bits 11-20
    pub fn mfspr(rd: u32, spr: u32) -> u32 {
        0x7C00_02A6 | (rd & 31) << 21 | (spr & 31) << 16 | (spr >> 5 & 31) << 11
    }

    pub fn mtspr(spr: u32, rs: u32) -> u32 {
        0x7C00_03A6 | (rs & 31) << 21 | (spr & 31) << 16 | (spr >> 5 & 31) << 11
    }

    /// mfpmr rD,PMRN and mtpmr PMRN,rS (CRM §8.2): X-form, PMRN's halves swapped as an SPR's
    pub fn mfpmr(rd: u32, pmr: u32) -> u32 {
        0x7C00_029C | (rd & 31) << 21 | (pmr & 31) << 16 | (pmr >> 5 & 31) << 11
    }

    pub fn mtpmr(pmr: u32, rs: u32) -> u32 {
        0x7C00_039C | (rs & 31) << 21 | (pmr & 31) << 16 | (pmr >> 5 & 31) << 11
    }
}

/// SPR numbers the e200z0h has (CodeWarrior te200z0h.tcl, e200z6RM Table 10-1)
pub mod spr {
    pub const XER: u32 = 1;
    pub const LR: u32 = 8;
    pub const CTR: u32 = 9;
    pub const SRR0: u32 = 26;
    pub const SRR1: u32 = 27;
    pub const CSRR0: u32 = 58;
    pub const CSRR1: u32 = 59;
    pub const DEAR: u32 = 61;
    pub const ESR: u32 = 62;
    pub const IVPR: u32 = 63;
    pub const PIR: u32 = 286;
    pub const PVR: u32 = 287;
    pub const DBSR: u32 = 304;
    pub const DBCR0: u32 = 308;
    pub const MCSR: u32 = 572;
    pub const MAS0: u32 = 624;
    pub const MAS1: u32 = 625;
    pub const MAS2: u32 = 626;
    pub const MAS3: u32 = 627;
    pub const HID0: u32 = 1008;
    pub const SVR: u32 = 1023;
}

/// The OCMD that writes the OCR
const fn ocr_write() -> u16 {
    rs::OCR
}

/// One IR or DR scan from Run-Test/Idle back to Run-Test/Idle, never through Pause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    pub ir: bool,
    pub tdi: Vec<bool>,
}

impl Scan {
    pub fn ir(v: u64, n: usize) -> Scan {
        Scan { ir: true, tdi: bits(v as u128, n) }
    }
    pub fn dr(v: u128, n: usize) -> Scan {
        Scan { ir: false, tdi: bits(v, n) }
    }
}

pub fn bits(v: u128, n: usize) -> Vec<bool> {
    (0..n).map(|k| k < 128 && v >> k & 1 != 0).collect()
}

pub fn value(b: &[bool]) -> u128 {
    b.iter().enumerate().take(128).fold(0, |w, (k, &x)| if x { w | 1 << k } else { w })
}

/// What the OnCE layer needs from a JTAG probe: scans run back to back in as few round trips as the
/// probe allows, the TAP put in Test-Logic-Reset, the Pause-DR hand-back, and nRESET.
pub trait Jtag {
    fn scans(&mut self, s: &[Scan]) -> Result<Vec<Vec<bool>>, Error>;
    /// Test-Logic-Reset then Run-Test/Idle. On the MPC5606BK this does not take the TAP back from the
    /// OnCE (read on the bench 2026-11-29: after it the chain shows the OnCE's IR 10 and its JTAG ID), so
    /// [`Once::attach`] follows it with [`Jtag::pause_dr`].
    fn tlr(&mut self) -> Result<(), Error>;
    /// A one-bit DR scan through Pause-DR, so the JTAGC owns the TAP after it; starts with one TCK of
    /// TMS low, so it works from Test-Logic-Reset too.
    fn pause_dr(&mut self) -> Result<(), Error>;
    fn set_reset(&mut self, asserted: bool) -> Result<(), Error>;
    /// Raw DAP_JTAG_Sequence commands of up to [`BULK_CMD_MAX`] bytes, each `(command, times)`, run on the
    /// probe without a USB round trip each (Dory's script engine); every run's response in order. None:
    /// this probe can't, and the caller uses [`Jtag::scans`].
    fn bulk(&mut self, _cmds: &[(Vec<u8>, u32)]) -> Option<Result<Vec<Vec<u8>>, Error>> {
        None
    }
    /// A whole engine script (engine.rs), run on the probe: every record's data in order. None: this probe has
    /// no engine.
    fn script(&mut self, _s: &[u8]) -> Option<Result<Vec<Vec<u8>>, Error>> {
        None
    }
    /// The TCK asked of the probe, in Hz; 0 when not known
    fn tck_hz(&self) -> u32 {
        0
    }
}

/// A borrowed engine is one too: a command holding one core's OnCE can reach the other core's through it
/// ([`Once::detour`])
impl<T: Jtag + ?Sized> Jtag for &mut T {
    fn scans(&mut self, s: &[Scan]) -> Result<Vec<Vec<bool>>, Error> {
        (**self).scans(s)
    }
    fn tlr(&mut self) -> Result<(), Error> {
        (**self).tlr()
    }
    fn pause_dr(&mut self) -> Result<(), Error> {
        (**self).pause_dr()
    }
    fn set_reset(&mut self, asserted: bool) -> Result<(), Error> {
        (**self).set_reset(asserted)
    }
    fn bulk(&mut self, cmds: &[(Vec<u8>, u32)]) -> Option<Result<Vec<Vec<u8>>, Error>> {
        (**self).bulk(cmds)
    }
    fn script(&mut self, s: &[u8]) -> Option<Result<Vec<Vec<u8>>, Error>> {
        (**self).script(s)
    }
    fn tck_hz(&self) -> u32 {
        (**self).tck_hz()
    }
}

/// The engine's DAP request buffer (firmware RBUF 1040) less some room
pub const BULK_CMD_MAX: usize = 1024;

fn scan_seqs(s: &Scan) -> Vec<JtagSeq> {
    scan_seqs_cap(s, true)
}

/// As [`scan_seqs`], capturing TDO only when `capture`
fn scan_seqs_cap(s: &Scan, capture: bool) -> Vec<JtagSeq> {
    let mut seqs = vec![JtagSeq::tms(1, true)];
    if s.ir {
        seqs.push(JtagSeq::tms(1, true));
    }
    seqs.push(JtagSeq::tms(2, false));
    seqs.extend(jtag::shift_seqs(&s.tdi, capture));
    seqs.push(JtagSeq::tms(1, true));
    seqs.push(JtagSeq::tms(1, false));
    seqs
}

impl<T: Transport> Jtag for Dap<T> {
    fn scans(&mut self, s: &[Scan]) -> Result<Vec<Vec<bool>>, Error> {
        let seqs: Vec<JtagSeq> = s.iter().flat_map(scan_seqs).collect();
        let all = jtag::run(self, &seqs)?;
        let mut out = vec![];
        let mut at = 0;
        for x in s {
            out.push(all.get(at..at + x.tdi.len()).map(|b| b.to_vec()).unwrap_or_default());
            at += x.tdi.len();
        }
        Ok(out)
    }

    fn tlr(&mut self) -> Result<(), Error> {
        jtag::reset_to_idle(self)
    }

    fn pause_dr(&mut self) -> Result<(), Error> {
        jtag::run(self, &PAUSE_DR_SEQS).map(|_| ())
    }

    fn set_reset(&mut self, asserted: bool) -> Result<(), Error> {
        Dap::set_reset(self, asserted).map(|_| ())
    }
}

/// [`Jtag::pause_dr`]: Idle, Select-DR, Capture-DR, Shift-DR; one bit out to Exit1; Pause; Exit2; Update; Idle
const PAUSE_DR_SEQS: [JtagSeq; 7] = [
    JtagSeq { tck: 1, tms: false, tdi: u64::MAX, capture: false },
    JtagSeq { tck: 1, tms: true, tdi: u64::MAX, capture: false },
    JtagSeq { tck: 2, tms: false, tdi: u64::MAX, capture: false },
    JtagSeq { tck: 1, tms: true, tdi: u64::MAX, capture: false },
    JtagSeq { tck: 1, tms: false, tdi: u64::MAX, capture: false },
    JtagSeq { tck: 2, tms: true, tdi: u64::MAX, capture: false },
    JtagSeq { tck: 1, tms: false, tdi: u64::MAX, capture: false },
];

/// [`Once::rerequest_halt`]'s round as one DAP_JTAG_Sequence command: the Pause-DR hand-back, the JTAGC's
/// access-OnCE IR, OCR <- DR|WKUP, then an OCMD read whose IR capture is the OSR. That capture is the command's
/// only one, so the response is [id, status, OSR bits 0-7, bit 8, bit 9] (a 9-TCK and a 1-TCK sequence).
pub(crate) fn rerequest_cmd(aux_ir: u32) -> Vec<u8> {
    let mut seqs = PAUSE_DR_SEQS.to_vec();
    seqs.extend(scan_seqs_cap(&Scan::ir(aux_ir as u64, JTAGC_IR_LEN), false));
    seqs.extend(scan_seqs_cap(&Scan::ir(ocr_write() as u64, OCMD_LEN), false));
    seqs.extend(scan_seqs_cap(&Scan::dr((ocr::DR | ocr::WKUP) as u128, 32), false));
    seqs.extend(scan_seqs_cap(&Scan::ir((OCMD_READ | rs::NONE) as u64, OCMD_LEN), true));
    crate::dap::jtag_sequence_request(&seqs)
}

/// The OSR in a [`rerequest_cmd`] response
pub(crate) fn rerequest_osr(r: &[u8]) -> Result<Osr, Error> {
    if r.len() != 5 || r[0] != crate::dap::ID_JTAG_SEQUENCE || r[1] != 0 {
        return Err(err(format!("reset into debug: the OSR read answered {:02x?}", r)));
    }
    Ok(Osr(r[2] as u16 | (r[3] as u16 & 1) << 8 | (r[4] as u16 & 1) << 9))
}

/// [`Once::catch_reset`]'s first wait: as [`rerequest_cmd`] with nothing written, so a running core goes on running:
/// the Pause-DR hand-back, the access-OnCE IR and an OCMD read whose IR capture is the OSR (the same response shape)
pub(crate) fn osr_poll_cmd(aux_ir: u32) -> Vec<u8> {
    let mut seqs = PAUSE_DR_SEQS.to_vec();
    seqs.extend(scan_seqs_cap(&Scan::ir(aux_ir as u64, JTAGC_IR_LEN), false));
    seqs.extend(scan_seqs_cap(&Scan::ir((OCMD_READ | rs::NONE) as u64, OCMD_LEN), true));
    crate::dap::jtag_sequence_request(&seqs)
}

/// One 32-bit Nexus write (RWA, RWCS, RWD, as `nexus_write_words` makes them) as one DAP command, nothing captured:
/// for `reset --catch --write`, which has to write the reset's trigger from inside the probe's script (G9209). Its
/// response says nothing of the bus; the reset that follows is the answer
pub(crate) fn nexus_write_cmd(aux_ir: u32, addr: u32, v: u32) -> Vec<u8> {
    use crate::e200_nexus::{reg, rwcs};
    let nexus = |idx: u8, x: u32| {
        let mut q = scan_seqs_cap(&Scan::ir(rs::NEXUS3 as u64, OCMD_LEN), false);
        q.extend(scan_seqs_cap(&Scan::dr(((idx as u128) << 1) | 1, 8), false));
        q.extend(scan_seqs_cap(&Scan::dr(x as u128, 32), false));
        q
    };
    let mut seqs = PAUSE_DR_SEQS.to_vec();
    seqs.extend(scan_seqs_cap(&Scan::ir(aux_ir as u64, JTAGC_IR_LEN), false));
    seqs.extend(nexus(reg::RWA, addr));
    seqs.extend(nexus(reg::RWCS, rwcs::AC | rwcs::RW | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT));
    seqs.extend(nexus(reg::RWD, v.swap_bytes()));
    // the OCMD off Nexus again, so the next hand-back's DR pass doesn't reach the Nexus block
    seqs.extend(scan_seqs_cap(&Scan::ir((OCMD_READ | rs::NONE) as u64, OCMD_LEN), false));
    crate::dap::jtag_sequence_request(&seqs)
}

/// The engine's wait on an [`osr_poll_cmd`] response for the part's own reset: status OK, the fixed 0b01 and RESET
const IN_RESET_MASK: u32 = 0xFF | ((osr::FIXED_MASK | osr::RESET) as u32) << 8;
const IN_RESET_VAL: u32 = ((osr::FIXED | osr::RESET) as u32) << 8;

/// The engine's wait on a [`rerequest_cmd`] response: the u32 from byte 1 is status | OSR bits 0-7 << 8, and the
/// round is done when the status is OK and the OSR's low four bits are the fixed 0b001 with DEBUG
const REREQUEST_MASK: u32 = 0xFF | ((osr::FIXED_MASK | osr::DEBUG) as u32) << 8;
const REREQUEST_VAL: u32 = ((osr::FIXED | osr::DEBUG) as u32) << 8;

/// The JTAGC's IDCODE, with the TAP handed back to the JTAGC first (no Test-Logic-Reset); the JTAGC is
/// left holding IDCODE
pub fn idcode<J: Jtag>(j: &mut J) -> Result<u32, Error> {
    j.pause_dr()?;
    let r = j.scans(&[Scan::ir(IR_IDCODE as u64, JTAGC_IR_LEN), Scan::dr(0, 32)])?;
    Ok(value(&r[1]) as u32)
}

/// The CPU scan register
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct Cpuscr {
    pub wbbr_lo: u32,
    pub wbbr_hi: u32,
    pub msr: u32,
    pub pc: u32,
    pub ir: u32,
    pub ctl: u32,
}

impl Cpuscr {
    pub fn to_bits(&self) -> Vec<bool> {
        let lo = self.wbbr_lo as u128 | (self.wbbr_hi as u128) << 32 | (self.msr as u128) << 64 | (self.pc as u128) << 96;
        let mut b = bits(lo, 128);
        b.extend(bits(self.ir as u128 | (self.ctl as u128) << 32, 64));
        b
    }

    pub fn from_bits(b: &[bool]) -> Cpuscr {
        let lo = value(&b[..128.min(b.len())]);
        let hi = if b.len() > 128 { value(&b[128..]) } else { 0 };
        Cpuscr {
            wbbr_lo: lo as u32,
            wbbr_hi: (lo >> 32) as u32,
            msr: (lo >> 64) as u32,
            pc: (lo >> 96) as u32,
            ir: hi as u32,
            ctl: (hi >> 32) as u32,
        }
    }

    /// The image that resumes the program where it stopped (e200z6RM §10.5.8.2, AN4365 §2.8): with PC and
    /// IR invalid nothing is safe, with a PC offset the PC is backed up and a no-op re-fetches, else as saved.
    pub fn resume_image(&self) -> Result<Cpuscr, String> {
        let mut c = *self;
        if self.ctl & ctl::PCINV != 0 {
            return Err(format!("PC and IR were invalid at debug entry (CTL {:#010x}): set the PC first", self.ctl));
        }
        let ofst = (self.ctl & ctl::PCOFST) >> ctl::PCOFST_SHIFT;
        if ofst != 0 {
            if ofst > 5 {
                return Err(format!("reserved PCOFST {ofst} in CTL {:#010x}", self.ctl));
            }
            c.pc = self.pc.wrapping_sub(4 * ofst);
            c.ir = vle::NOP;
            c.ctl = (c.ctl & ctl::INTERNAL) | ctl::IRSTAT8;
        } else {
            // the IAC status bits would hit the same breakpoint again before an instruction ran
            c.ctl &= !(ctl::FFRA | ctl::PCOFST | 0x0000_00F0);
        }
        Ok(c)
    }

    /// An image that starts the program at `pc`: a no-op at pc - 4, so the fetch after it is `pc`
    pub fn jump_image(&self, pc: u32) -> Cpuscr {
        Cpuscr { wbbr_lo: 0, wbbr_hi: 0, msr: self.msr, pc: pc.wrapping_sub(4), ir: vle::NOP, ctl: ctl::IRSTAT8 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Osr(pub u16);

impl Osr {
    pub fn valid(self) -> bool {
        self.0 & osr::FIXED_MASK == osr::FIXED
    }
    pub fn debug(self) -> bool {
        self.0 & osr::DEBUG != 0
    }
    pub fn err(self) -> bool {
        self.0 & osr::ERR != 0
    }
    pub fn names(self) -> Vec<&'static str> {
        let mut v = vec![];
        for (b, n) in [(osr::MCLK, "MCLK"), (osr::ERR, "ERR"), (osr::CHKSTOP, "CHKSTOP"), (osr::RESET, "RESET"), (osr::HALT, "HALT"), (osr::STOP, "STOP"), (osr::DEBUG, "DEBUG"), (osr::WAIT, "WAIT")] {
            if self.0 & b != 0 {
                v.push(n);
            }
        }
        v
    }
}

impl std::fmt::Display for Osr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#05x} [{}]", self.0, self.names().join(" "))
    }
}

/// Does the instruction at the top of `insn` write the MSR? VLE se_rfi, se_rfci, se_rfdi, se_rfmci (0x0008-0x000B),
/// opcode 31 with wrtee 131, wrteei 163, mtmsr 146, or opcode 19 with rfi 50, rfci 51, rfdi 39, rfmci 38
pub fn writes_msr(insn: u32) -> bool {
    if (0x0008..=0x000B).contains(&(insn >> 16)) {
        return true;
    }
    let xo = (insn >> 1) & 0x3FF;
    match insn >> 26 {
        31 => matches!(xo, 131 | 163 | 146),
        19 => matches!(xo, 50 | 51 | 39 | 38),
        _ => false,
    }
}

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

// `--no-bus` (G9532): while set, every e200 memory access (over Nexus or through a halted core), halt, step and
// reset is refused before anything reaches the part, with this as the reason; JTAG and OnCE-only commands run on.
// Per thread, so every Once a command makes (Core1's, `on_core`'s) is covered, and commands on other threads
// (the page's server, parallel tests) aren't; the CLI sets it per command
thread_local! {
    static NO_BUS: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub fn set_no_bus(why: Option<String>) {
    NO_BUS.with(|n| *n.borrow_mut() = why);
}

/// The MPC5777C's CSE: its 16 KB bridge slot (the pinned SVD's CSE at 0xFFF1_4000; the RM's Table 2-1 text extract
/// slides the module column a row and shows MPU_1 there, but INTC at 0xFFF4_8000 reads right on the board, so the
/// SVD's is the map). G4: never read or written (G9564)
pub const CSE_5777: (u32, u32) = (0xFFF1_4000, 0xFFF1_8000);

/// G4 on the MPC5777C: what Dory never reads or writes, whatever the command, (from, to, what, G): the CSE's slot; the
/// TDM's (the tamper detection module, whose diary is G4, left out whole: the pinned SVD's TDM at 0xFFF1_8000, its
/// slot up to PRAMC_0); and SSCM_LCSTAT, the life cycle word (G9840)
pub const G4_NEVER_5777C: &[(u32, u32, &str, &str)] = &[
    (CSE_5777.0, CSE_5777.1, "the CSE", "G9564"),
    (0xFFF1_8000, 0xFFF1_C000, "the TDM", "G9840"),
    (0xFFFF_8034, 0xFFFF_8038, "SSCM_LCSTAT", "G9840"),
];

/// The first [`G4_NEVER_5777C`] range that `addr..addr + bytes` touches
pub fn g4_never_5777c(addr: u32, bytes: u64) -> Option<(u32, u32, &'static str, &'static str)> {
    let (lo, hi) = (addr as u64, addr as u64 + bytes.max(1));
    G4_NEVER_5777C.iter().copied().find(|(a, b, ..)| lo < *b as u64 && hi > *a as u64)
}

/// G9566: the reserved byte ranges in `addr..addr + len` on the MPC5777C: inside one of the SVD's peripheral address
/// blocks with no documented register there (`regs_5777c.rs`). A halted core's load from one can machine-check it (H's
/// P461: FlexCAN_A +0x0C on 3 of 3 boots), so the core-path reads go around them
pub fn reserved_5777c(addr: u32, len: u32) -> Vec<(u32, u32)> {
    let (lo, hi) = (addr as u64, addr as u64 + len as u64);
    let mut out = vec![];
    for (b0, b1, _, regs) in crate::regs_5777c::REGS_5777C {
        let (b0, b1) = (*b0 as u64, *b1 as u64);
        if b1 <= lo || b0 >= hi {
            continue;
        }
        let mut at = lo.max(b0);
        let end = hi.min(b1);
        for (r0, r1) in regs.iter().map(|(a, b)| (*a as u64, *b as u64)) {
            if r1 <= at || r0 >= end {
                continue;
            }
            if r0 > at {
                out.push((at as u32, r0 as u32));
            }
            at = at.max(r1);
        }
        if at < end {
            out.push((at as u32, end as u32));
        }
    }
    out
}

/// G9568: the reserved words Dory reads on purpose, over Nexus only (never the core): `etpu profile`'s 6-word burst a
/// block (CPSSR_A, CPSSR_B, two reserved, CSSR_A, CSSR_B; ETPU_C has no engine B, so its B words are reserved too),
/// run on the board since G8364 (PL1, 3 boots on stock and P210, nothing halted)
pub const NEXUS_RESERVED_OK_5777C: &[(u32, u32)] = &[(0xC3FC_0288, 0xC3FC_0290), (0xFFE0_0284, 0xFFE0_0290), (0xFFE0_0294, 0xFFE0_0298)];

/// For `n` words from `addr` (word aligned): true where the whole word is reserved ([`reserved_5777c`]), and the
/// block it's in. A word with any documented byte is read as a word
pub fn reserved_words_5777c(addr: u32, n: usize) -> Vec<Option<&'static str>> {
    let holes = reserved_5777c(addr, 4 * n as u32);
    (0..n)
        .map(|k| {
            let w = addr.wrapping_add(4 * k as u32) as u64;
            holes.iter().any(|(a, b)| *a as u64 <= w && w + 4 <= *b as u64).then(|| crate::regs_5777c::REGS_5777C.iter().find(|r| (r.0 as u64) <= w && w < r.1 as u64).map(|r| r.2).unwrap_or("?"))
        })
        .collect()
}

/// FlexCAN A to D's bases on the MPC5777C
pub const FLEXCAN_5777C: &[(u32, &str)] = &[(0xFFFC_0000, "FLEXCAN_A"), (0xFFFC_4000, "FLEXCAN_B"), (0xC3E6_0000, "FLEXCAN_C"), (0xC3E6_4000, "FLEXCAN_D")];

/// G9830, G9831, G9845: the parts of each FlexCAN a plain host read can machine-check, (offset, length, what, why):
/// - the words kept in FlexCAN's ECC RAM: RXFIR (+0x4C), the masks (RXMGMASK, RX14MASK, RX15MASK at +0x10-0x1B,
///   RXFGMASK at +0x48), the message buffers (+0x80-0x47F) and the RXIMRs (+0x880-0x97F). While nothing has written a
///   word since power-on a read of it fails ECC (H's P514 on RXFIR, FlexCAN_B, 21 of 21; P511 froze B on RXMGMASK;
///   M's model has the RAM-backed set). A pin reset keeps the RAM, so whether a word faults depends on what ran since
///   power-on, which Dory can't see;
/// - the RXFIR RAM window (+0xA80-0xADF), meant for CTRL2.WRMFRZ's Freeze-mode RAM access: a plain read of +0xA80 or
///   +0xAA8 machine-checked with nothing set up, a write didn't (P512). It's in the SVD's hole, so `peek`, `read` and
///   `periph` went around it already (G9566).
///
/// The Once layer refuses a read of either on every path unless the command's --raw ([`set_raw_reads`])
pub const FLEXCAN_NO_READ: &[(u32, u32, &str, &str)] = &[
    (0x10, 0xC, "RAM-backed masks (RXMGMASK, RX14MASK, RX15MASK)", FLEXCAN_RAM_WHY),
    (0x48, 4, "RXFGMASK (RAM-backed)", FLEXCAN_RAM_WHY),
    (0x4C, 4, "RXFIR", "a host read of it machine-checks while its ECC RAM word is unwritten since power-on (P514, G9831)"),
    (0x80, 0x400, "message buffers (RAM)", FLEXCAN_RAM_WHY),
    (0x880, 0x100, "RXIMRs (RAM)", FLEXCAN_RAM_WHY),
    (0xA80, 0x60, "RXFIR RAM window (+0xA80-0xADF)", "a plain read there machine-checks (P512, G9830)"),
];

/// Why FlexCAN's RAM-backed words aren't read (G9845)
pub const FLEXCAN_RAM_WHY: &str = "kept in FlexCAN's ECC RAM, and a host read of a word unwritten since power-on machine-checks (G9831, G9845)";

/// Whether a [`FLEXCAN_NO_READ`] part (its `what`) is one of the RAM-backed words, not the window
pub fn flexcan_ram_part(what: &str) -> bool {
    !what.starts_with("RXFIR RAM window")
}

thread_local! {
    static RAW_READS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// G9830, G9831: let this thread's reads reach FlexCAN RXFIR and its RAM window (a command's --raw, or `periph` asked
/// for RXFIR by name; the CLI clears it after each command)
pub fn set_raw_reads(on: bool) {
    RAW_READS.with(|r| r.set(on));
}

pub fn raw_reads() -> bool {
    RAW_READS.with(|r| r.get())
}

/// The first FlexCAN part ([`FLEXCAN_NO_READ`]) that `addr..addr + bytes` touches: its address, block, what and why
pub fn flexcan_no_read_5777c(addr: u32, bytes: u64) -> Option<(u32, &'static str, &'static str, &'static str)> {
    let (lo, hi) = (addr as u64, addr as u64 + bytes.max(1));
    FLEXCAN_5777C.iter().flat_map(|(base, b)| FLEXCAN_NO_READ.iter().map(move |(o, n, w, y)| (base + o, *n, *b, *w, *y))).find(|(a, n, ..)| lo < *a as u64 + *n as u64 && hi > *a as u64).map(|(a, _, b, w, y)| (a, b, w, y))
}

pub fn no_bus() -> Option<String> {
    NO_BUS.with(|n| n.borrow().clone())
}

/// A session with the OnCE TAP selected. While the core is halted, `entry` is the CPU scan register as it
/// was at debug entry (what resuming puts back) and `saved` the GPRs this session's own instructions
/// clobbered, put back before the core runs again.
pub struct Once<J: Jtag> {
    pub j: J,
    /// The target's software owns DBCR0's IAC/DAC events (DORY_SW_DEBUG, HWSM PB31: DAC1/DAC2 as stack limits that
    /// must end in a machine check): attach and detour don't take EDM back for them (list 30)
    pub sw_debug: bool,
    pub entry: Option<Cpuscr>,
    pub(crate) saved: Vec<(u32, u32)>,
    /// A PC to use for the debugger's own instructions when the entry PC is invalid (after a reset into
    /// debug): the core fetches past it, so it must be readable memory. Flash at 0 by default.
    pub safe_pc: u32,
    /// The PC every debugger instruction runs at, whatever the entry PC: flash work sets it to SRAM, so
    /// nothing the core fetches around an injected instruction comes from an array that is busy
    pub exec_pc: Option<u32>,
    pub timeout: Duration,
    /// The OSR from the last IR scan
    pub last_osr: Osr,
    /// Words the fast path (e200_fast.rs) handed back to the one-at-a-time path: late or failed OSRs
    pub redone: u32,
    /// The OnCE JTAG ID read at attach: which core this is (z0h, z759n3)
    pub once_id: u32,
    /// The JTAGC instruction that selects this core's OnCE (ACCESS_AUX_TAP_ONCE, or ACCESS_AUX_ONCE_1)
    pub aux_ir: u32,
    /// Set: [`Once::halt`] refuses to halt the running core, with this as the reason (an MPC5777C's Core1 with the
    /// FCCU's NCF 42 armed, G7398). Every halt goes through `halt`, so a command's hidden halts are caught too
    pub halt_gate: Option<String>,
    /// How many times `halt` stopped a running core
    pub halts: u32,
    /// Words a z7 SRAM write filled with 0 to make a whole doubleword, because the word next door read as never
    /// written (its ECC bad, so there was nothing to keep: G8367); the caller says so
    pub zero_padded: Vec<u32>,
    /// OSR-only scans put after each injected instruction of a batched write, for a core slower than the scans:
    /// 0 to start, raised by a write that caught the core still busy (G8478: the stream firmware's back-to-back
    /// scans reach the next GO ~2 us after Update-DR at 6 MHz, and an MPC5777C just out of `reset --halt` hasn't
    /// finished an e_ori by then)
    pub busy_pad: usize,
    /// The most `busy_pad` goes to: 16 (0 turns the pacing off)
    pub busy_pad_max: usize,
    /// Idle TCKs `nexus_read_each` puts between starting an access and reading RWCS back on the engine: doubled
    /// (8 to 512) after a batch in which a word didn't have DV yet (G8873)
    pub each_dwell: usize,
    /// The attach went through Test-Logic-Reset (asked for, or the fallback when the JTAGC's IR capture was
    /// wrong). It doesn't clear DBERC0 on the MPC5777C (DB36, G9162): the OnCE isn't selected while the JTAGC passes
    /// through Test-Logic-Reset
    pub attach_tlr: bool,
}

impl<J: Jtag> Once<J> {
    /// Hand the TAP to the JTAGC (a Pause-DR pass), or with `tlr` reset the JTAGC's TAP first (the OnCE, not
    /// selected then, keeps its IAC enables and DBERC0 on the MPC5777C: TL37, DB36), then load ACCESS_AUX_TAP_ONCE. The OSR the first OCMD scan captures must have
    /// its fixed bits, or nothing answers.
    /// Without `tlr`, a TAP left in a state the Pause-DR pass can't recover is reset and tried again.
    pub fn attach(j: J, tlr: bool) -> Result<Once<J>, Error> {
        Self::attach_core(j, tlr, IR_ACCESS_AUX_TAP_ONCE)
    }

    /// [`Once::attach`] to the OnCE `aux_ir` selects: ACCESS_AUX_TAP_ONCE for Core0, ACCESS_AUX_ONCE_1 for an
    /// MPC5777C's Core1
    pub fn attach_core(j: J, tlr: bool, aux_ir: u32) -> Result<Once<J>, Error> {
        Self::attach_core_with(j, tlr, aux_ir, std::env::var_os("DORY_SW_DEBUG").is_some_and(|v| !v.is_empty() && v != "0"))
    }

    /// [`Once::attach_core`] with `sw_debug` given rather than read from DORY_SW_DEBUG
    pub fn attach_core_with(mut j: J, tlr: bool, aux_ir: u32, sw_debug: bool) -> Result<Once<J>, Error> {
        if tlr {
            j.tlr()?;
        }
        j.pause_dr()?;
        let r = j.scans(&[Scan::ir(aux_ir as u64, JTAGC_IR_LEN)])?;
        let cap = value(&r[0]) as u32;
        if cap & 0b11 != 0b01 {
            if !tlr {
                return Self::attach_core_with(j, true, aux_ir, sw_debug);
            }
            return Err(err(format!("the JTAGC's IR captured {cap:#07b}, not 0bxxx01: not a JTAGC, or no target")));
        }
        let mut o = Once { j, sw_debug, entry: None, saved: vec![], safe_pc: 0, exec_pc: None, timeout: Duration::from_millis(500), last_osr: Osr(0), redone: 0, once_id: 0, aux_ir, halt_gate: None, halts: 0, zero_padded: vec![], busy_pad: 0, busy_pad_max: 16, each_dwell: 0, attach_tlr: tlr };
        let s = o.status()?;
        if !s.valid() {
            return Err(err(format!("OnCE status {s} hasn't its fixed 0b001: the OnCE TAP didn't answer")));
        }
        o.once_id = o.read32(rs::JTAG_ID)?;
        // The e200z759n3's EDBCR0 (and EDM) stays set while JCOMP is held, even between commands, and drops when
        // JCOMP is released (--tap-release); DBCR0's enables survive both. So set EDM again while there are any.
        // While it's on, an se_illegal (a 0x0000 halfword, zeroed RAM) halts the core instead of taking IVOR6
        // (dulse-bench G10057 held, G10059 released; G9872). Right at a released command's end it can still be on
        // briefly: code that ran first read it set on 1 of 3 boots (G10059).
        // Not when the software owns them (sw_debug): EDM would send its DAC hits to us instead of a machine check
        if o.has_edbsr() && !o.sw_debug && o.read32(rs::DBCR0)? & dbcr0::USER != 0 {
            o.write32(rs::EDBCR0, edbcr0::EDM | edbcr0::DNH_EN)?;
        }
        if s.debug() {
            o.entry = Some(o.read_cpuscr()?);
        }
        Ok(o)
    }

    /// Let the TAP go to the JTAGC, run `f` on the bare engine (another core's OnCE, say), then select this OnCE
    /// again, EDM set again as [`Once::attach_core`] does. The core's state is its own throughout: nothing here
    /// halts or resumes it.
    pub fn detour<T>(&mut self, f: impl FnOnce(&mut J) -> Result<T, Error>) -> Result<T, Error> {
        self.cmd(OCMD_READ | rs::NONE)?;
        self.j.pause_dr()?;
        let r = f(&mut self.j);
        self.j.pause_dr()?;
        let c = self.j.scans(&[Scan::ir(self.aux_ir as u64, JTAGC_IR_LEN)])?;
        if value(&c[0]) as u32 & 0b11 != 0b01 {
            return Err(err("the JTAGC's IR capture was wrong coming back from a detour"));
        }
        let s = self.status()?;
        if !s.valid() {
            return Err(err(format!("OnCE status {s} hasn't its fixed 0b001 coming back from a detour")));
        }
        if self.has_edbsr() && !self.sw_debug && self.read32(rs::DBCR0)? & dbcr0::USER != 0 {
            self.write32(rs::EDBCR0, edbcr0::EDM | edbcr0::DNH_EN)?;
        }
        r
    }

    /// Back to the JTAGC (so `dory scan` and IDCODE see the chip again); the OnCE keeps its state
    pub fn release(mut self) -> Result<J, Error> {
        self.cmd(OCMD_READ | rs::NONE)?;
        self.j.pause_dr()?;
        Ok(self.j)
    }

    fn osr_of(&mut self, b: &[bool]) -> Osr {
        let o = Osr(value(b) as u16);
        self.last_osr = o;
        o
    }

    /// An OCMD scan; returns the OSR captured before it
    pub fn cmd(&mut self, ocmd: u16) -> Result<Osr, Error> {
        let r = self.j.scans(&[Scan::ir(ocmd as u64, OCMD_LEN)])?;
        Ok(self.osr_of(&r[0]))
    }

    pub fn status(&mut self) -> Result<Osr, Error> {
        self.cmd(OCMD_READ | rs::NONE)
    }

    pub fn read_reg(&mut self, rs: u16, len: usize) -> Result<Vec<bool>, Error> {
        let r = self.j.scans(&[Scan::ir((OCMD_READ | rs) as u64, OCMD_LEN), Scan { ir: false, tdi: vec![false; len] }])?;
        self.osr_of(&r[0]);
        Ok(r[1].clone())
    }

    pub fn write_reg(&mut self, rs: u16, tdi: Vec<bool>) -> Result<Vec<bool>, Error> {
        let r = self.j.scans(&[Scan::ir(rs as u64, OCMD_LEN), Scan { ir: false, tdi }])?;
        self.osr_of(&r[0]);
        Ok(r[1].clone())
    }

    pub fn read32(&mut self, rs: u16) -> Result<u32, Error> {
        Ok(value(&self.read_reg(rs, 32)?) as u32)
    }

    pub fn write32(&mut self, rs: u16, v: u32) -> Result<(), Error> {
        self.write_reg(rs, bits(v as u128, 32)).map(|_| ())
    }

    pub fn read_cpuscr(&mut self) -> Result<Cpuscr, Error> {
        Ok(Cpuscr::from_bits(&self.read_reg(rs::CPUSCR, 192)?))
    }

    pub(crate) fn wait_debug(&mut self, what: &str) -> Result<Osr, Error> {
        let t = Instant::now();
        loop {
            let s = self.status()?;
            if s.debug() {
                return Ok(s);
            }
            if t.elapsed() > self.timeout {
                return Err(err(format!("{what}: no debug mode after {:?} (OSR {s})", self.timeout)));
            }
        }
    }

    /// The OCR while the debugger works on a halted core: WKUP (clocks on), FDB (se_illegal breaks), and on the
    /// e200z759n3 the debug MMU bypass: data accesses 1:1, cache-inhibited and guarded, whatever the program's
    /// TLBs say (outbox Q2, decided 2026-12-04). Without it a stuffed store to SRAM the program's TLB doesn't map
    /// took a machine check (0x4007F004 on the DEVB, 2026-12-04).
    pub fn ocr_session(&self) -> u32 {
        let base = ocr::WKUP | ocr::FDB;
        if self.has_edbsr() { base | ocr::DMDIS | ocr::D_DI | ocr::D_DG } else { base }
    }

    /// Debug mode set up for a session: DR cleared, [`Once::ocr_session`], and external debug mode on (the first
    /// DBCR0 write changes only EDM). The breakpoint and watchpoint enables in DBCR0 are kept, so `dory e200
    /// break` outlasts the commands after it.
    fn enter_session(&mut self) -> Result<(), Error> {
        let v = self.ocr_session();
        self.write32(rs::OCR, v)?;
        let d = self.read32(rs::DBCR0)?;
        self.set_dbcr0(d & dbcr0::USER)?;
        self.saved.clear();
        Ok(())
    }

    /// DBCR0 = EDM | `bits`, minding the rule that a write with EDM clear sets only EDM. On the e200z759n3, EDM is
    /// set through EDBCR0 (CRM Rev. 2 §12.4.1.1, "EDBCR0 updates are preferred"), with DNH_EN (se_dnh halts) and
    /// DFT 00 (timebase, watchdog and decrementer frozen while halted). It doesn't outlast the command: see
    /// [`Once::attach`].
    pub fn set_dbcr0(&mut self, bits: u32) -> Result<(), Error> {
        if self.has_edbsr() {
            let want = edbcr0::EDM | edbcr0::DNH_EN;
            if self.read32(rs::EDBCR0)? & want != want {
                self.write32(rs::EDBCR0, want)?;
            }
            return self.write32(rs::DBCR0, dbcr0::EDM | bits);
        }
        if self.read32(rs::DBCR0)? & dbcr0::EDM == 0 {
            self.write32(rs::DBCR0, dbcr0::EDM)?;
        }
        self.write32(rs::DBCR0, dbcr0::EDM | bits)
    }

    pub fn halted(&self) -> bool {
        self.entry.is_some()
    }

    /// Debug events land in EDBSR0 (the e200z759n3 with EDM set), not DBSR
    pub fn has_edbsr(&self) -> bool {
        EDBSR_ONCE_IDS.contains(&self.once_id)
    }

    /// What stopped the core: DBSR, or EDBSR0 on a core that has it (same bit positions for the events dory
    /// sets: ICMP, IAC1-4, DAC1-2)
    pub fn events(&mut self) -> Result<u32, Error> {
        if self.has_edbsr() {
            return self.read32(rs::EDBSR0);
        }
        self.read32(rs::DBSR)
    }

    /// Clear the event status (DBSR, and EDBSR0 where there is one: both write 1 to clear). A set bit with
    /// EDM would stop the core again as soon as it ran.
    pub fn clear_events(&mut self) -> Result<(), Error> {
        self.write32(rs::DBSR, 0xFFFF_FFFF)?;
        if self.has_edbsr() {
            self.write32(rs::EDBSR0, 0xFFFF_FFFF)?;
        }
        Ok(())
    }

    /// Run `f` with the core halted, and resume it after if this halted it. The e200z759n3 takes a write to
    /// its debug registers (IAC, DAC, DBCR0) only while halted (bench 2026-12-04: written while running, IAC2
    /// reads back 0; CRM §12.4 says to update them in debug mode); the z0h took them either way.
    pub fn while_halted<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, Error>) -> Result<T, Error> {
        let was = self.halted();
        if !was {
            self.halt()?;
        }
        let r = f(self);
        if !was {
            self.resume()?;
        }
        r
    }

    /// G9564, G9840: Err (Refused) for an access that touches a [`G4_NEVER_5777C`] range (the CSE, the TDM,
    /// SSCM_LCSTAT), on a core with EDBSR (the e200z759n3: the MPC5777C's). G4: never read or written by Dory,
    /// whatever the command
    pub fn g4_ok(&self, addr: u32, bytes: u64, what: &str) -> Result<(), Error> {
        if !self.has_edbsr() {
            return Ok(());
        }
        if let Some((lo, hi, name, g)) = g4_never_5777c(addr, bytes) {
            return Err(Error::Refused(format!("{what} at {addr:#010x}: Dory never reads or writes {name} ({lo:#010x}-{:#010x}) on an MPC5777C (G4, {g})", hi - 1)));
        }
        Ok(())
    }

    /// G9830, G9831: Err (Refused) for a read that touches FlexCAN RXFIR or its RAM window ([`FLEXCAN_NO_READ`]) on a
    /// core with EDBSR (the MPC5777C's), unless the command's --raw set [`set_raw_reads`]
    pub fn window_ok(&self, addr: u32, bytes: u64, what: &str) -> Result<(), Error> {
        if !self.has_edbsr() || raw_reads() {
            return Ok(());
        }
        match flexcan_no_read_5777c(addr, bytes) {
            Some((a, b, w, y)) => Err(Error::Refused(format!("{what} at {addr:#010x}: Dory doesn't read {b} {w} ({a:#010x}) on an MPC5777C: {y}; `e200 peek` and `e200 read` read it with --raw"))),
            None => Ok(()),
        }
    }

    /// Err (Refused) when [`NO_BUS`] is set: `what` is the access asked for. Under DORY_FAKE_STRICT (tests/cli.rs)
    /// it stops instead, so a command the table says runs under `--no-bus` can't reach one unseen (G9560)
    pub fn bus_ok(&self, what: &str) -> Result<(), Error> {
        match no_bus() {
            Some(why) if std::env::var_os("DORY_FAKE_STRICT").is_some() => panic!("G9560: {what} under --no-bus ({why})"),
            Some(why) => Err(Error::Refused(format!("{what}: {why}"))),
            None => Ok(()),
        }
    }

    /// Halt (OCR[DR]) and save the scan register. A core already halted stays as it is.
    pub fn halt(&mut self) -> Result<Cpuscr, Error> {
        if let Some(e) = self.entry {
            self.enter_session()?;
            return Ok(e);
        }
        if let Some(why) = &self.halt_gate {
            return Err(Error::Refused(why.clone()));
        }
        if let Some(why) = no_bus() {
            return Err(Error::Refused(format!("a halt: {why}")));
        }
        self.halts += 1;
        self.write32(rs::OCR, ocr::DR | ocr::WKUP)?;
        self.wait_debug("halt")?;
        let e = self.read_cpuscr()?;
        self.entry = Some(e);
        self.enter_session()?;
        Ok(e)
    }

    /// Reset into debug mode (AN4365 §2.4): nRESET low, OCR[DR|WKUP], nRESET released, wait for DEBUG.
    /// The core stops before its first instruction, so PC and IR in the entry image may be invalid.
    pub fn reset_halt(&mut self, hold: Duration) -> Result<Cpuscr, Error> {
        self.bus_ok("reset_halt")?;
        match if self.has_edbsr() { self.reset_halt_engine(hold) } else { None } {
            Some(r) => r?,
            None => {
                self.j.set_reset(true)?;
                self.write32(rs::OCR, ocr::DR | ocr::WKUP)?;
                crate::clock::sleep(hold);
                self.j.set_reset(false)?;
                if self.has_edbsr() {
                    self.rerequest_halt()?;
                }
            }
        }
        self.wait_debug("reset into debug")?;
        let e = self.read_cpuscr()?;
        self.entry = Some(e);
        self.saved.clear();
        self.enter_session()?;
        Ok(e)
    }

    /// After nRESET on the MPC5777C the OCR's debug request doesn't survive the part's own reset sequence (the core
    /// ran its image, 2026-12-04): select the OnCE again and write OCR[DR] until the core stops, as soon as it can
    fn rerequest_halt(&mut self) -> Result<(), Error> {
        let t = Instant::now();
        loop {
            self.j.pause_dr()?;
            let r = self.j.scans(&[Scan::ir(self.aux_ir as u64, JTAGC_IR_LEN), Scan::ir((ocr_write()) as u64, OCMD_LEN), Scan::dr((ocr::DR | ocr::WKUP) as u128, 32), Scan::ir((OCMD_READ | rs::NONE) as u64, OCMD_LEN)])?;
            let s = self.osr_of(&r[3]);
            if s.valid() && s.debug() {
                return Ok(());
            }
            if t.elapsed() > self.timeout {
                return Err(err(format!("reset into debug: no debug mode after {:?} of asking again (OSR {s})", self.timeout)));
            }
        }
    }

    /// The z7's reset into debug on the probe's engine (G7376): nRESET low, the debug request, the hold, nRESET
    /// released, then [`rerequest_cmd`] again and again until the OSR shows DEBUG, all in one script. From the host
    /// each round was a USB round trip or two, and one boot in three the stock image ran before a round landed
    /// (its INTC state left behind, probe M4, 2026-12-05); on the probe a round is some 100 TCKs. None: no engine.
    fn reset_halt_engine(&mut self, hold: Duration) -> Option<Result<(), Error>> {
        use crate::engine::{Script, NO_EMIT};
        let cmd = rerequest_cmd(self.aux_ir);
        let pins = |out: u8| {
            let mut v = vec![crate::dap::ID_SWJ_PINS, out, 0x80];
            v.extend(0u32.to_le_bytes());
            v
        };
        let us = |d: Duration| d.as_micros().min(u32::MAX as u128) as u32;
        let mut s = Script::new();
        s.dap(NO_EMIT, &pins(0));
        s.dap(NO_EMIT, &cmd);
        s.delay_us(us(hold));
        s.dap(NO_EMIT, &pins(0x80));
        s.wait(&cmd, 1, REREQUEST_MASK, REREQUEST_VAL, us(self.timeout));
        s.dap(0, &cmd);
        let recs = match self.j.script(&s.0)? {
            Ok(r) => r,
            Err(e) => return Some(Err(err(format!("reset into debug: no debug mode within {:?} of asking again on the probe ({e})", self.timeout)))),
        };
        Some(match recs.last().map(|r| rerequest_osr(r)) {
            None => Err(err("reset into debug: the probe's script sent no OSR")),
            Some(Err(e)) => Err(e),
            Some(Ok(o)) => {
                self.last_osr = o;
                if o.debug() {
                    Ok(())
                } else {
                    Err(err(format!("reset into debug: OSR {o} after the probe's wait")))
                }
            }
        })
    }

    /// G9209: the part's next reset, whatever makes it (SWT, software, FCCU), caught at the reset vector with nRESET
    /// never pulsed. On the probe's engine, one script: the OSR polled with nothing written until it shows RESET, then
    /// [`rerequest_cmd`] again and again until DEBUG, as [`Once::reset_halt`] does after the pin. A host loop would
    /// be a USB round trip a round, too slow for the window after the reset, so no engine is refused. `within`: how
    /// long to wait for the reset. `writes`: Nexus words written in order at the script's start (the reset's trigger,
    /// e.g. SIU_SRCR SSR, or SWT_A's unlock, TO and CR), so no USB round trip comes between them and the wait. Err if no reset came, or one came and the
    /// halt didn't land
    pub fn catch_reset(&mut self, within: Duration, writes: &[(u32, u32)]) -> Result<Cpuscr, Error> {
        self.bus_ok("catch_reset")?;
        use crate::engine::Script;
        if !self.has_edbsr() {
            return Err(err("reset --catch: an e200z7 (MPC5777C) only"));
        }
        // the OCMD off Nexus first: a Nexus read just before (SIU_RSR) leaves NEXUS3 selected, and the script's Pause-DR
        // hand-back is a DR pass, which would go to the Nexus block as half a register select (the fake showed it)
        self.status()?;
        let us = |d: Duration| d.as_micros().min(u32::MAX as u128) as u32;
        let poll = osr_poll_cmd(self.aux_ir);
        let cmd = rerequest_cmd(self.aux_ir);
        let mut s = Script::new();
        for &(a, v) in writes {
            s.dap(crate::engine::NO_EMIT, &nexus_write_cmd(self.aux_ir, a, v));
        }
        s.wait(&poll, 1, IN_RESET_MASK, IN_RESET_VAL, us(within));
        s.wait(&cmd, 1, REREQUEST_MASK, REREQUEST_VAL, us(self.timeout));
        s.dap(0, &cmd);
        let recs = match self.j.script(&s.0) {
            None => return Err(err("reset --catch: needs the probe's engine (a host loop is too slow for the window after a reset)")),
            Some(Err(e)) => return Err(err(format!("reset --catch: no reset seen within {within:?}, or no debug mode within {:?} of one ({e})", self.timeout))),
            Some(Ok(r)) => r,
        };
        match recs.last().map(|r| rerequest_osr(r)) {
            // a wait that times out ends the script before its record
            None => return Err(err(format!("reset --catch: no reset seen within {within:?}, or no debug mode within {:?} of one", self.timeout))),
            Some(Err(e)) => return Err(e),
            Some(Ok(o)) => {
                self.last_osr = o;
                if !o.debug() {
                    return Err(err(format!("reset --catch: OSR {o} after the probe's wait")));
                }
            }
        }
        self.wait_debug("reset --catch")?;
        let e = self.read_cpuscr()?;
        self.entry = Some(e);
        self.saved.clear();
        self.enter_session()?;
        Ok(e)
    }

    /// nRESET pulsed with no debug request: the part boots as it would
    pub fn reset_run(&mut self, hold: Duration) -> Result<(), Error> {
        self.bus_ok("reset_run")?;
        self.write32(rs::OCR, 0)?;
        self.j.set_reset(true)?;
        crate::clock::sleep(hold);
        self.j.set_reset(false)?;
        self.entry = None;
        self.saved.clear();
        Ok(())
    }

    pub(crate) fn need_halt(&self) -> Result<Cpuscr, Error> {
        self.entry.ok_or_else(|| err("the core is running: halt it first"))
    }

    pub(crate) fn base_image(&self, e: &Cpuscr) -> Cpuscr {
        let pc = match self.exec_pc {
            Some(p) => p,
            None if e.ctl & ctl::PCINV != 0 => self.safe_pc,
            None => e.pc,
        };
        Cpuscr { wbbr_lo: 0, wbbr_hi: 0, msr: e.msr & !(MSR_EE | MSR_CE), pc, ir: vle::NOP, ctl: ctl::IRSTAT8 }
    }

    /// The scans that run one instruction of the debugger's own (Go, no exit) and read back the scan
    /// register; the OSR captured at the read's IR scan says whether it ran (DEBUG, no ERR).
    pub(crate) fn exec_scans(&self, e: &Cpuscr, insn: u32, wbbr: u32, ffra: bool) -> [Scan; 4] {
        let mut c = self.base_image(e);
        c.ir = insn;
        c.wbbr_lo = wbbr;
        if ffra {
            c.ctl |= ctl::FFRA;
        }
        [
            Scan::ir((OCMD_GO | rs::CPUSCR) as u64, OCMD_LEN),
            Scan { ir: false, tdi: c.to_bits() },
            Scan::ir((OCMD_READ | rs::CPUSCR) as u64, OCMD_LEN),
            Scan { ir: false, tdi: vec![false; 192] },
        ]
    }

    fn check_ran(&mut self, osr_bits: &[bool], insn: u32) -> Result<(), Error> {
        let mut s = self.osr_of(osr_bits);
        if !s.debug() {
            // still running it (a slow bus): wait, the result is read again after
            s = self.wait_debug("an injected instruction")?;
        }
        if s.err() {
            return Err(Error::Fault(format!("instruction {insn:#010x} was pre-empted by an exception (OSR {s})")));
        }
        Ok(())
    }

    /// Run `insn` with WBBRlow = `wbbr` (and FFRA: WBBRlow stands in for its rA, or rS for a logical op);
    /// returns the scan register after, whose WBBRlow holds the result
    pub fn exec(&mut self, insn: u32, wbbr: u32, ffra: bool) -> Result<Cpuscr, Error> {
        let e = self.need_halt()?;
        let r = self.j.scans(&self.exec_scans(&e, insn, wbbr, ffra))?;
        let late = !Osr(value(&r[2]) as u16).debug();
        self.check_ran(&r[2], insn)?;
        if late {
            return self.read_cpuscr();
        }
        Ok(Cpuscr::from_bits(&r[3]))
    }

    /// One instruction word as the program would see it (no GPR saved or put back): VLE with CTL[IRSTAT8] set,
    /// or with `booke` as a Book E word (IRSTAT8 clear). WBBRlow = `wbbr`, and with `ffra` it stands in for rA.
    pub fn exec_word(&mut self, insn: u32, wbbr: u32, ffra: bool, booke: bool) -> Result<Cpuscr, Error> {
        let e = self.need_halt()?;
        let mut s = self.exec_scans(&e, insn, wbbr, ffra);
        if booke {
            let mut c = Cpuscr::from_bits(&s[1].tdi);
            c.ctl &= !ctl::IRSTAT8;
            s[1].tdi = c.to_bits();
        }
        let r = self.j.scans(&s)?;
        let late = !Osr(value(&r[2]) as u16).debug();
        self.check_ran(&r[2], insn)?;
        if late {
            return self.read_cpuscr();
        }
        Ok(Cpuscr::from_bits(&r[3]))
    }

    pub(crate) fn save_gpr(&mut self, n: u32) -> Result<(), Error> {
        if !self.saved.iter().any(|s| s.0 == n) {
            let v = self.read_gpr(n)?;
            self.saved.push((n, v));
        }
        Ok(())
    }

    pub fn read_gpr(&mut self, n: u32) -> Result<u32, Error> {
        if let Some(s) = self.saved.iter().find(|s| s.0 == n) {
            return Ok(s.1);
        }
        Ok(self.exec(vle::e_ori(n, n), 0, false)?.wbbr_lo)
    }

    /// The register as the program will see it, so a later restore doesn't undo the write
    pub fn write_gpr(&mut self, n: u32, v: u32) -> Result<(), Error> {
        self.saved.retain(|s| s.0 != n);
        self.exec(vle::e_ori(n, n), v, true).map(|_| ())
    }

    fn scratch_write(&mut self, v: u32) -> Result<(), Error> {
        self.save_gpr(31)?;
        self.exec(vle::e_ori(31, 31), v, true).map(|_| ())
    }

    pub fn read_spr(&mut self, n: u32) -> Result<u32, Error> {
        self.save_gpr(31)?;
        Ok(self.exec(vle::mfspr(31, n), 0, false)?.wbbr_lo)
    }

    /// Through r31: FFRA's operand for mtspr isn't documented, a GPR source is
    pub fn write_spr(&mut self, n: u32, v: u32) -> Result<(), Error> {
        self.scratch_write(v)?;
        self.exec(vle::mtspr(n, 31), 0, false).map(|_| ())
    }

    /// A performance monitor register (e200z759n3 CRM ch. 8), by a stuffed mfpmr
    pub fn read_pmr(&mut self, n: u32) -> Result<u32, Error> {
        self.save_gpr(31)?;
        Ok(self.exec(vle::mfpmr(31, n), 0, false)?.wbbr_lo)
    }

    pub fn write_pmr(&mut self, n: u32, v: u32) -> Result<(), Error> {
        self.scratch_write(v)?;
        self.exec(vle::mtpmr(n, 31), 0, false).map(|_| ())
    }

    pub fn read_cr(&mut self) -> Result<u32, Error> {
        self.save_gpr(31)?;
        Ok(self.exec(vle::MFCR_R31, 0, false)?.wbbr_lo)
    }

    /// mtcrf 0xFF through r31
    pub fn write_cr(&mut self, v: u32) -> Result<(), Error> {
        self.scratch_write(v)?;
        self.exec(vle::MTCRF_FF_R31, 0, false).map(|_| ())
    }

    /// MSR and PC are the program's as saved at entry; changing them changes what resume puts back
    pub fn set_pc(&mut self, pc: u32) -> Result<(), Error> {
        let e = self.need_halt()?;
        self.entry = Some(e.jump_image(pc));
        Ok(())
    }

    /// Words read with e_lwz, `per` loads to a scan batch. `addr` 4-byte aligned. A load the bus refuses
    /// (unmapped, or SRAM whose ECC was never written) comes back as the exception error.
    pub fn read_words(&mut self, addr: u32, n: usize) -> Result<Vec<u32>, Error> {
        self.bus_ok("read_words")?;
        self.g4_ok(addr, 4 * n as u64, "read_words")?;
        self.window_ok(addr, 4 * n as u64, "read_words")?;
        if n >= crate::e200_fast::MIN_WORDS {
            if let Some(r) = crate::e200_fast::read_words(self, addr, n) {
                return r;
            }
        }
        self.read_words_slow(addr, n)
    }

    /// [`Once::read_words`] one instruction at a time through CMSIS-DAP, whatever the probe
    pub fn read_words_slow(&mut self, addr: u32, n: usize) -> Result<Vec<u32>, Error> {
        self.bus_ok("read_words_slow")?;
        self.g4_ok(addr, 4 * n as u64, "read_words_slow")?;
        self.window_ok(addr, 4 * n as u64, "read_words_slow")?;
        if addr & 3 != 0 {
            return Err(err(format!("{addr:#010x} isn't word aligned")));
        }
        self.save_gpr(31)?;
        let e = self.need_halt()?;
        let mut out = Vec::with_capacity(n);
        let per = 4;
        let mut i = 0;
        while i < n {
            let k = per.min(n - i);
            let scans: Vec<Scan> = (0..k).flat_map(|j| self.exec_scans(&e, vle::E_LWZ_R31_R30, addr.wrapping_add(4 * (i + j) as u32), true)).collect();
            let r = self.j.scans(&scans)?;
            for j in 0..k {
                let a = addr.wrapping_add(4 * (i + j) as u32);
                let s = Osr(value(&r[4 * j + 2]) as u16);
                self.last_osr = s;
                if !s.debug() || s.err() {
                    // redo this one alone, so a late or failed load is reported for its address
                    let c = self.exec(vle::E_LWZ_R31_R30, a, true).map_err(|e| match e { Error::Fault(m) => Error::Fault(format!("read at {a:#010x}: transport: {m}")), e => err(format!("read at {a:#010x}: {e}")) })?;
                    out.push(c.wbbr_lo);
                    continue;
                }
                out.push(Cpuscr::from_bits(&r[4 * j + 3]).wbbr_lo);
            }
            i += k;
        }
        Ok(out)
    }

    pub fn read32_mem(&mut self, addr: u32) -> Result<u32, Error> {
        self.bus_ok("read32_mem")?;
        self.g4_ok(addr, 4, "read32_mem")?;
        Ok(self.read_words(addr, 1)?[0])
    }

    /// Words written with e_stw (r31 the data, the address through FFRA), each one's two instructions
    /// checked through the OSR the next scan captures
    pub fn write_words(&mut self, addr: u32, words: &[u32]) -> Result<(), Error> {
        self.bus_ok("write_words")?;
        self.g4_ok(addr, 4 * words.len() as u64, "write_words")?;
        if self.has_edbsr() {
            // peripherals one word at a time: padding to a doubleword reads and rewrites the word next door, which
            // on PIT_MCR is a hole that machine-checks (G8060)
            return if addr >= PERIPH_64_OFF { self.write_words_slow(addr, words) } else { self.write_words_64(addr, words) };
        }
        if words.len() >= crate::e200_fast::MIN_WORDS {
            if let Some(r) = crate::e200_fast::write_words(self, addr, words) {
                return r;
            }
        }
        self.write_words_slow(addr, words)
    }

    /// [`Once::write_words`] one word at a time through CMSIS-DAP
    pub fn write_words_slow(&mut self, addr: u32, words: &[u32]) -> Result<(), Error> {
        self.bus_ok("write_words_slow")?;
        self.g4_ok(addr, 4 * words.len() as u64, "write_words_slow")?;
        if addr & 3 != 0 {
            return Err(err(format!("{addr:#010x} isn't word aligned")));
        }
        self.save_gpr(31)?;
        let e = self.need_halt()?;
        let per = 4;
        for (ci, chunk) in words.chunks(per).enumerate() {
            let mut insns = vec![];
            for (j, &w) in chunk.iter().enumerate() {
                let a = addr.wrapping_add(4 * (ci * per + j) as u32);
                insns.extend([(vle::e_ori(31, 31), w), (vle::E_STW_R31_R30, a)]);
            }
            if let Some((k, s)) = self.run_batch_paced(&e, &insns)? {
                let a = addr.wrapping_add(4 * (ci * per + k / 2) as u32);
                return Err(err(format!("write at {a:#010x}: {} didn't complete (OSR {s}){}", ["e_ori r31", "e_stw"][k % 2], self.g8061())));
            }
        }
        Ok(())
    }

    /// Words written as aligned doublewords with e_stmw r30,r31: the MPC5777C's SRAM keeps ECC per 64 bits, so a
    /// narrower store is a read-modify-write that faults on a doubleword never written (RM Rev. 8.1 §24.4.2.2,
    /// §24.5; a stuffed e_stw into the DEVB's unused SRAM took an exception, 2026-12-04). A word that shares a
    /// doubleword with the range but isn't in it is read first, so that doubleword must hold valid ECC already:
    /// start and end on 8-byte boundaries to write SRAM nothing has written. [`Once::write_words`] sends nothing from
    /// [`PERIPH_64_OFF`] up here.
    /// The word that shares a doubleword with a z7 SRAM write: read and written back as it was. SRAM never written
    /// since power-on has bad ECC and the read takes an exception; there's nothing in it to keep, so it's written
    /// as 0, which gives the doubleword good ECC, and noted in `zero_padded` (G8367: before, a write that ended
    /// mid-doubleword in fresh SRAM failed as 'read at' a word the caller never named)
    fn dw_neighbour(&mut self, a: u32) -> Result<u32, Error> {
        match self.read_words(a, 1) {
            Ok(v) => Ok(v[0]),
            Err(Error::Fault(m)) if (SRAM_Z7..SRAM_Z7 + SRAM_Z7_LEN).contains(&a) && m.contains("exception") => {
                self.zero_padded.push(a);
                Ok(0)
            }
            Err(e) => Err(e),
        }
    }

    pub fn write_words_64(&mut self, addr: u32, words: &[u32]) -> Result<(), Error> {
        self.bus_ok("write_words_64")?;
        self.g4_ok(addr, 4 * words.len() as u64, "write_words_64")?;
        if addr & 3 != 0 {
            return Err(err(format!("{addr:#010x} isn't word aligned")));
        }
        if words.is_empty() {
            return Ok(());
        }
        let start = addr & !7;
        let mut all = vec![];
        if start != addr {
            all.push(self.dw_neighbour(start)?);
        }
        all.extend_from_slice(words);
        if all.len() % 2 == 1 {
            let end = start + 4 * all.len() as u32;
            all.push(self.dw_neighbour(end)?);
        }
        for r in [29, 30, 31] {
            self.save_gpr(r)?;
        }
        let e = self.need_halt()?;
        let per = 4;
        for (ci, chunk) in all.chunks(2 * per).enumerate() {
            let mut insns = vec![];
            for (j, pair) in chunk.chunks(2).enumerate() {
                let a = start.wrapping_add(8 * (ci * per + j) as u32);
                insns.extend([(vle::e_ori(30, 30), pair[0]), (vle::e_ori(31, 31), pair[1]), (vle::E_STMW_R30_R29, a)]);
            }
            if let Some((k, s)) = self.run_batch_paced(&e, &insns)? {
                let a = start.wrapping_add(8 * (ci * per + k / 3) as u32);
                return Err(err(format!("write at {a:#010x}: {} didn't complete (OSR {s}){}", ["e_ori r30", "e_ori r31", "e_stmw"][k % 3], self.g8061())));
            }
        }
        Ok(())
    }

    /// A batched write's chunk, `insns` (instruction, WBBRlow) run in order, each followed by `busy_pad` OSR-only scans
    /// and the chunk by one more: the OSRs after instruction k come back at index (k + 1) * (2 + busy_pad). Ok(None):
    /// all completed; Ok(Some((k, osr))): instruction k hadn't (or faulted). A busy core is waited for (debug mode
    /// again), so the caller can raise `busy_pad` and run the chunk again: each instruction writes the same register
    /// or the same memory as the time before, so a redo leaves what one pass would
    fn run_batch(&mut self, e: &Cpuscr, insns: &[(u32, u32)]) -> Result<Option<(usize, Osr)>, Error> {
        let pad = self.busy_pad;
        let mut scans = vec![];
        for &(insn, w) in insns {
            let [i, d, _, _] = self.exec_scans(e, insn, w, true);
            scans.extend([i, d]);
            for _ in 0..pad {
                scans.push(Scan::ir((OCMD_READ | rs::NONE) as u64, OCMD_LEN));
            }
        }
        scans.push(Scan::ir((OCMD_READ | rs::NONE) as u64, OCMD_LEN));
        let r = self.j.scans(&scans)?;
        for k in 0..insns.len() {
            let s = Osr(value(&r[(k + 1) * (2 + pad)]) as u16);
            self.last_osr = s;
            if !s.debug() || s.err() {
                if !s.debug() && !s.err() {
                    self.wait_debug("a batched write")?;
                }
                return Ok(Some((k, s)));
            }
        }
        Ok(None)
    }

    /// [`Once::run_batch`] until it completes, raising `busy_pad` while the core was only busy (up to `busy_pad_max`); the
    /// instruction that didn't complete, with its OSR, otherwise
    fn run_batch_paced(&mut self, e: &Cpuscr, insns: &[(u32, u32)]) -> Result<Option<(usize, Osr)>, Error> {
        loop {
            match self.run_batch(e, insns)? {
                Some((_, s)) if !s.err() && self.busy_pad < self.busy_pad_max => self.busy_pad = (2 * self.busy_pad).max(1).min(self.busy_pad_max),
                x => return Ok(x),
            }
        }
    }

    /// On the z7 a debugger access that machine-checked leaves later debugger stores saying ERR, landing anyway, until
    /// the core steps or runs (G8061: PK1-PK5, MPC5777C-DEVB 2026-12-06). Said with a failed store, as it may be that
    fn g8061(&self) -> &'static str {
        if self.has_edbsr() {
            "; if a debugger access faulted since the core last ran, the word may have landed anyway (G8061: read it back; a step or go clears this)"
        } else {
            ""
        }
    }

    pub fn write32_mem(&mut self, addr: u32, v: u32) -> Result<(), Error> {
        self.bus_ok("write32_mem")?;
        self.g4_ok(addr, 4, "write32_mem")?;
        self.write_words(addr, &[v])
    }

    /// Bytes from any address: the aligned words around them, read with e_lwz (big-endian, the core's order)
    pub fn read_bytes(&mut self, addr: u32, len: usize) -> Result<Vec<u8>, Error> {
        self.bus_ok("read_bytes")?;
        self.g4_ok(addr, len as u64, "read_bytes")?;
        self.window_ok(addr, len as u64, "read_bytes")?;
        let start = addr & !3;
        let end = (addr as u64 + len as u64 + 3) & !3;
        let n = ((end - start as u64) / 4) as usize;
        let w = self.read_words(start, n)?;
        let b: Vec<u8> = w.iter().flat_map(|x| x.to_be_bytes()).collect();
        let off = (addr - start) as usize;
        Ok(b[off..off + len].to_vec())
    }

    /// Put back what this session's instructions clobbered
    fn restore(&mut self) -> Result<(), Error> {
        let saved = std::mem::take(&mut self.saved);
        for (n, v) in saved {
            self.exec(vle::e_ori(n, n), v, true)?;
        }
        Ok(())
    }

    /// Leave debug mode (Go+Exit) with the program's own state put back: clobbered GPRs, then DBSR cleared
    /// (a set bit with EDM would stop it at once), OCR[DR] off, and the entry image with its PC fix-up. A core
    /// stopped on one of its own IAC breakpoints is stepped past it first, with that IAC off for the step: an
    /// IAC fires before its instruction, so going straight on stops again at once (bench 2026-12-04, z7).
    pub fn resume(&mut self) -> Result<(), Error> {
        let e = self.need_halt()?;
        let pc = e.resume_image().map_err(err)?.pc;
        let en = self.read32(rs::DBCR0)? & dbcr0::USER;
        let mut at = 0;
        for (r, bit) in [(rs::IAC1, dbcr0::IAC1), (rs::IAC2, dbcr0::IAC2), (rs::IAC3, dbcr0::IAC3), (rs::IAC4, dbcr0::IAC4)] {
            if en & bit != 0 && self.read32(r)? == pc {
                at |= bit;
            }
        }
        if at != 0 {
            self.set_dbcr0(en & !at)?;
            let r = self.step_masked();
            self.set_dbcr0(en)?;
            match r {
                // the instruction took an exception (a fault, sc, or an interrupt when it writes the MSR itself and
                // so wasn't masked): the core is in the handler, which is what running on would have done
                Ok(_) | Err(Error::Fault(_)) => {}
                Err(e) => return Err(e),
            }
        }
        self.resume_past()
    }

    /// [`Once::resume`] up to the Go: the program's state put back and its image in the CPUSCR, so a Go that comes
    /// another way runs it (ACCESS_AUX_PAR, both cores at once: e200_multi.rs). A core on one of its own IAC
    /// breakpoints is refused: stepping it past alone is what ERR009856 says not to do with the other core halted.
    pub(crate) fn arm_resume(&mut self) -> Result<(), Error> {
        let e = self.need_halt()?;
        let img = e.resume_image().map_err(err)?;
        let en = self.read32(rs::DBCR0)? & dbcr0::USER;
        for (r, bit) in [(rs::IAC1, dbcr0::IAC1), (rs::IAC2, dbcr0::IAC2), (rs::IAC3, dbcr0::IAC3), (rs::IAC4, dbcr0::IAC4)] {
            if en & bit != 0 && self.read32(r)? == img.pc {
                return Err(err(format!("stopped on its own breakpoint at {:#010x}: clear it, or resume this core alone", img.pc)));
            }
        }
        self.restore()?;
        self.clear_events()?;
        self.write32(rs::OCR, self.ocr_session())?;
        self.write_reg(rs::CPUSCR, img.to_bits())?;
        self.entry = None;
        Ok(())
    }

    fn resume_past(&mut self) -> Result<(), Error> {
        let e = self.need_halt()?;
        let img = e.resume_image().map_err(err)?;
        self.restore()?;
        self.clear_events()?;
        self.write32(rs::OCR, self.ocr_session())?;
        self.write_reg(OCMD_GO | OCMD_EX | rs::CPUSCR, img.to_bits())?;
        self.entry = None;
        self.write32(rs::OCR, ocr::FDB)?;
        Ok(())
    }

    /// One instruction of the program (Go, no exit), then the new entry image
    pub fn step(&mut self) -> Result<Cpuscr, Error> {
        self.bus_ok("step")?;
        let e = self.need_halt()?;
        let img = e.resume_image().map_err(err)?;
        self.restore()?;
        self.clear_events()?;
        self.write_reg(OCMD_GO | rs::CPUSCR, img.to_bits())?;
        let s = self.wait_debug("step")?;
        let n = self.read_cpuscr()?;
        self.entry = Some(n);
        if s.err() {
            return Err(Error::Fault(format!("the step was pre-empted by an exception; now at pc {:#010x} (OSR {s})", n.pc)));
        }
        Ok(n)
    }

    /// A step with MSR[EE] and [CE] off for the one instruction, then put back: the step off a breakpoint. Without
    /// it, an interrupt that went pending while the core sat halted (a timer that doesn't freeze) is taken instead
    /// of the instruction, the handler's rfi comes back to the same pc and the breakpoint fires again, so a `go`
    /// never gets past it (G7883: the stock DEVB image, 3/3). Not masked when the instruction writes the MSR
    /// itself (wrtee, wrteei, mtmsr, the rf*i family). If the step takes an exception anyway (a fault, sc), its
    /// SRR1/CSRR1 holds the masked MSR, so the bits are put back there instead.
    pub fn step_masked(&mut self) -> Result<Cpuscr, Error> {
        self.bus_ok("step_masked")?;
        let e = self.need_halt()?;
        let img = e.resume_image().map_err(err)?;
        let keep = e.msr & (MSR_EE | MSR_CE);
        if keep == 0 || img.pc != e.pc {
            return self.step();
        }
        let w = self.read_words(img.pc & !3, 2)?;
        let insn = if img.pc & 2 == 0 { w[0] } else { (w[0] << 16) | (w[1] >> 16) };
        if writes_msr(insn) {
            return self.step();
        }
        let saved = [(spr::SRR1, self.read_spr(spr::SRR1)?), (spr::CSRR1, self.read_spr(spr::CSRR1)?)];
        self.entry = Some(Cpuscr { msr: e.msr & !keep, ..e });
        let r = self.step();
        let mut taken = false;
        for (n, before) in saved {
            let now = self.read_spr(n)?;
            if now != before && now == e.msr & !keep {
                self.write_spr(n, now | keep)?;
                taken = true;
            }
        }
        if !taken {
            if let Some(n) = self.entry.as_mut() {
                n.msr |= keep;
            }
        }
        r.map(|n| self.entry.unwrap_or(n))
    }

    /// End a command with the core left halted: the clobbered GPRs put back and the entry image scanned in
    /// (no Go), so the next session reads the same state
    pub fn park(&mut self) -> Result<(), Error> {
        if let Some(e) = self.entry {
            self.restore()?;
            self.write_reg(rs::CPUSCR, e.to_bits())?;
        }
        Ok(())
    }

    /// The MPC5777C BAM's MMU map (RM Rev. 8 Table 51-2) written into TLB1 entries 0-4 with stuffed tlbwe, as a
    /// flash boot leaves it: bridge B and the BAM (0xFFE0_0000, 2 MB, guarded, cache inhibited), the flash (0, 16 MB),
    /// the EBI (0x2000_0000 -> 0, 16 MB), the SRAM (0x4000_0000, 512 KB, cache inhibited), bridge A (0xC3E0_0000,
    /// 2 MB, guarded, cache inhibited); flash, EBI and SRAM VLE, as the BAM makes them when RCHW[VLE] is set (the
    /// DEVB's 0x015A). After a reset into debug only the BAM's own 4 KB entry exists, so SRAM code can't be fetched
    /// without this. Each entry is read back with tlbre; returns (MAS1, MAS2, MAS3) per entry.
    pub fn bam_mmu(&mut self) -> Result<Vec<(u32, u32, u32)>, Error> {
        // MAS1: V, IPROT, TSIZE in bits 20:24; MAS2: EPN, VLE 0x20, I 0x08, G 0x02; MAS3: RPN, UX SX UW SW UR SR
        let map: [(u32, u32, u32, u32); 5] = [
            (0xFFE0_0000, 0xFFE0_0000, 0b01011, 0x0A),
            (0x0000_0000, 0x0000_0000, 0b01110, 0x20),
            (0x2000_0000, 0x0000_0000, 0b01110, 0x20),
            (0x4000_0000, 0x4000_0000, 0b01001, 0x28),
            (0xC3E0_0000, 0xC3E0_0000, 0b01011, 0x0A),
        ];
        let mut back = vec![];
        for (esel, &(ea, pa, tsize, attr)) in map.iter().enumerate() {
            let mas0 = 0x1000_0000 | (esel as u32) << 16;
            let want = (0xC000_0000 | tsize << 7, ea | attr, pa | 0x3F);
            self.write_spr(spr::MAS0, mas0)?;
            self.write_spr(spr::MAS1, want.0)?;
            self.write_spr(spr::MAS2, want.1)?;
            self.write_spr(spr::MAS3, want.2)?;
            self.exec(vle::TLBWE, 0, false)?;
            self.write_spr(spr::MAS1, 0)?;
            self.write_spr(spr::MAS0, mas0)?;
            self.exec(vle::TLBRE, 0, false)?;
            let got = (self.read_spr(spr::MAS1)?, self.read_spr(spr::MAS2)?, self.read_spr(spr::MAS3)?);
            if got != want {
                return Err(err(format!("TLB1 entry {esel} reads back MAS1-3 {:#010x} {:#010x} {:#010x}, not {:#010x} {:#010x} {:#010x}", got.0, got.1, got.2, want.0, want.1, want.2)));
            }
            back.push(got);
        }
        Ok(back)
    }

    /// Run from `pc` until the core halts at `stop` (IAC1 there), or `timeout`. Returns the entry image at the halt.
    pub fn run_until(&mut self, pc: u32, stop: u32, timeout: Duration) -> Result<Cpuscr, Error> {
        self.bus_ok("run_until")?;
        let e = self.need_halt()?;
        self.restore()?;
        // the user's breakpoints are off for the run and put back after (IAC1 is borrowed for the stop)
        let user = self.read32(rs::DBCR0)? & dbcr0::USER;
        let iac1 = self.read32(rs::IAC1)?;
        // EDM first: on the e200z759n3 an IAC write with EDM clear (as after a reset, DBCR0 0) reads back 0
        // (bench 2026-12-04, run-ram after `reset --halt`)
        self.set_dbcr0(user)?;
        self.write32(rs::IAC1, stop)?;
        // once on the MPC5777C (2026-12-04) the stop never came and IAC1 was found 0 after: a write the core
        // didn't take is said here, not after the timeout
        let back = self.read32(rs::IAC1)?;
        if back != stop & !1 {
            self.write32(rs::IAC1, iac1)?;
            return Err(err(format!("IAC1 reads back {back:#010x} after writing {stop:#010x}: the stop can't be set")));
        }
        self.set_dbcr0(dbcr0::IAC1)?;
        let r = self.run_until_inner(e, pc, stop, timeout);
        self.write32(rs::IAC1, iac1)?;
        self.set_dbcr0(user)?;
        r
    }

    fn run_until_inner(&mut self, e: Cpuscr, pc: u32, stop: u32, timeout: Duration) -> Result<Cpuscr, Error> {
        self.clear_events()?;
        let img = e.jump_image(pc);
        self.write_reg(OCMD_GO | OCMD_EX | rs::CPUSCR, img.to_bits())?;
        self.entry = None;
        let t = Instant::now();
        let s = loop {
            let s = self.status()?;
            if s.debug() {
                break s;
            }
            if t.elapsed() > timeout {
                let h = self.halt()?;
                return Err(Error::Timeout(format!("no stop at {stop:#010x} in {timeout:?}; halted at pc {:#010x} (OSR {s})", h.pc)));
            }
        };
        let h = self.read_cpuscr()?;
        self.entry = Some(h);
        let dbsr = self.events()?;
        self.clear_events()?;
        self.write32(rs::OCR, self.ocr_session())?;
        if h.pc != stop {
            return Err(err(format!("stopped at pc {:#010x}, not at {stop:#010x} (DBSR {dbsr:#010x}, OSR {s})", h.pc)));
        }
        Ok(h)
    }
}

/// What a halted e200 says about itself
#[derive(Debug, Clone, serde::Serialize)]
pub struct CoreRegs {
    pub cpuscr: Cpuscr,
    pub gpr: Vec<u32>,
    pub cr: u32,
    pub lr: u32,
    pub ctr: u32,
    pub xer: u32,
    pub srr0: u32,
    pub srr1: u32,
    pub esr: u32,
    pub pvr: u32,
    pub svr: u32,
}

pub fn read_core_regs<J: Jtag>(o: &mut Once<J>) -> Result<CoreRegs, Error> {
    let cpuscr = o.need_halt()?;
    let gpr = (0..32).map(|n| o.read_gpr(n)).collect::<Result<Vec<_>, _>>()?;
    Ok(CoreRegs {
        cpuscr,
        gpr,
        cr: o.read_cr()?,
        lr: o.read_spr(spr::LR)?,
        ctr: o.read_spr(spr::CTR)?,
        xer: o.read_spr(spr::XER)?,
        srr0: o.read_spr(spr::SRR0)?,
        srr1: o.read_spr(spr::SRR1)?,
        esr: o.read_spr(spr::ESR)?,
        pvr: o.read_spr(spr::PVR)?,
        svr: o.read_spr(spr::SVR)?,
    })
}

/// MPC560xB SIUL identification (RM §20.5.3): MIDR1 at SIUL + 4, MIDR2 at SIUL + 8
pub const SIUL_MIDR1: u32 = 0xC3F9_0004;
pub const SIUL_MIDR2: u32 = 0xC3F9_0008;
/// Platform flash controller PFCR0 (RM Table 30-60: base 0xC3F8_8000 + 0x1C)
pub const PFLASH_PFCR0: u32 = 0xC3F8_801C;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Midr {
    #[serde(serialize_with = "crate::hex::u32")]
    pub midr1: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub midr2: u32,
    /// "MPC5606B": MIDR2 PARTNUM[23:16] as a letter after MIDR1 PARTNUM[15:0]
    pub part: String,
    pub package: &'static str,
    pub major_mask: u32,
    pub minor_mask: u32,
    pub flash_kb: u32,
    pub data_flash: bool,
}

/// MPC5777C identification (MPC5777CRM Rev. 8 §8.2.1, p. 236): one SIU_MIDR at SIU + 4, no MIDR2 (G9529; Dory read
/// the MPC560xB's MIDR2 and PFCR0 there before, which this part doesn't have)
pub const SIU_MIDR_5777: u32 = 0xC3F9_0004;
/// MPC5777C PFLASH_PFCR1 (RM §25.5.1, p. 881): the flash port 0 configuration, where the MPC560xB has PFCR0
pub const PFLASH_PFCR1_5777: u32 = 0xFFF6_8000;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Midr5777 {
    #[serde(serialize_with = "crate::hex::u32")]
    pub midr: u32,
    /// "MPC5777": PARTNUM[0:15] (the C is the IDCODE's, not the MIDR's)
    pub part: String,
    pub package: &'static str,
    pub major_mask: u32,
    pub minor_mask: u32,
    /// the mask set the RM's note names for MAJOR/MINOR: 1N45H, 2N45H or 3N45H
    pub mask: Option<&'static str>,
}

pub fn decode_midr_5777(midr: u32) -> Midr5777 {
    let (major, minor) = (midr >> 4 & 0xF, midr & 0xF);
    Midr5777 {
        midr,
        part: format!("MPC{:04X}", midr >> 16),
        // PKG, bits 16-19 (bit 0 the MSB)
        package: match midr >> 12 & 0xF {
            0b0110 => "416-pin",
            0b1110 => "516-pin",
            0b1100 => "552-pin",
            _ => "reserved package code",
        },
        major_mask: major,
        minor_mask: minor,
        mask: match (major, minor) {
            (0, 1) => Some("1N45H"),
            (0, 2) => Some("2N45H"),
            (1, 0) => Some("3N45H"),
            _ => None,
        },
    }
}

pub fn decode_midr(midr1: u32, midr2: u32) -> Midr {
    let pn = midr1 >> 16;
    let letter = (midr2 >> 8 & 0xFF) as u8;
    let part = format!("MPC{pn:04X}{}", if letter.is_ascii_uppercase() { (letter as char).to_string() } else { format!("?{letter:02x}") });
    let package = match midr1 >> 10 & 0x1F {
        0b01001 => "100-pin LQFP",
        0b01101 => "144-pin LQFP",
        0b10000 => "208 BGA",
        0b10001 => "176-pin LQFP",
        _ => "reserved package code",
    };
    let coarse = match midr2 >> 27 & 0xF {
        0b0011 => 128,
        0b0100 => 256,
        0b0101 => 512,
        0b0110 => 1024,
        _ => 0,
    };
    let fine = midr2 >> 23 & 0xF;
    Midr {
        midr1,
        midr2,
        part,
        package,
        major_mask: midr1 >> 4 & 0xF,
        minor_mask: midr1 & 0xF,
        flash_kb: coarse + fine * coarse / 8,
        data_flash: midr2 >> 4 & 1 != 0,
    }
}

/// MPC560xB software watchdog (RM chapter SWT; base 0xFFF3_8000): CR at +0, SR (the service and unlock keys) at +0x10
pub const SWT_CR: u32 = 0xFFF3_8000;
pub const SWT_SR: u32 = 0xFFF3_8010;
pub const SWT_CR_WEN: u32 = 0x0000_0001;
pub const SWT_CR_SLK: u32 = 0x0000_0010;

/// Turn the SWT off, as the BAM does at boot. After a reset into debug the core stops before the BAM runs,
/// so the SWT is still on: it is frozen while the core is halted (CR.FRZ), and resets the part (RGM_DES.F_SWT)
/// a few ms after the core runs (bench, 2026-11-29). The soft lock is opened with 0xC520, 0xD928 into SR.
/// Returns CR after.
///
/// On the MPC5777C (a z7, Core0's SWT_A at the same base, RM ch. 61) the accesses go over Nexus: physical
/// addresses, so they don't depend on what the MMU holds after the reset.
pub fn swt_off<J: Jtag>(o: &mut Once<J>) -> Result<u32, Error> {
    use crate::e200_nexus::Size;
    let nexus = o.has_edbsr();
    let rd = |o: &mut Once<J>, a: u32| if nexus { Ok(o.nexus_read_words(a, 1, Size::Word)?[0]) } else { o.read32_mem(a) };
    let wr = |o: &mut Once<J>, a: u32, v: u32| if nexus { o.nexus_write_words(a, &[v], Size::Word) } else { o.write_words(a, &[v]) };
    let cr = rd(o, SWT_CR)?;
    if cr & SWT_CR_WEN == 0 {
        return Ok(cr);
    }
    wr(o, SWT_SR, 0xC520)?;
    wr(o, SWT_SR, 0xD928)?;
    wr(o, SWT_CR, cr & !(SWT_CR_WEN | SWT_CR_SLK))?;
    let after = rd(o, SWT_CR)?;
    if after & SWT_CR_WEN != 0 {
        return Err(err(format!("the SWT stayed on (CR {cr:#010x} -> {after:#010x}): hard locked?")));
    }
    Ok(after)
}

/// Load a stub image (dory stub's format; `bytes` in memory order, so big-endian words here), zero its
/// uninitialised data, and read it back. 32-bit stores only: they also give the SRAM valid ECC.
pub fn load_stub<J: Jtag>(o: &mut Once<J>, img: &crate::stub::Image) -> Result<(), Error> {
    let b = img.bytes_vec()?;
    let words: Vec<u32> = b.chunks(4).map(|c| {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        u32::from_be_bytes(w)
    }).collect();
    o.write_words(img.load, &words)?;
    if o.read_words(img.load, words.len())? != words {
        return Err(err(format!("the stub didn't read back at {:#010x}", img.load)));
    }
    if img.zero_len > 0 {
        o.write_words(img.zero_from & !3, &vec![0; img.zero_len.div_ceil(4) as usize])?;
    }
    // the frame the callee's prologue writes into (EABI: back chain and LR save word above r1)
    o.write_words((img.stack_top & !7) - 16, &[0; 4])?;
    // On the z7 SRAM keeps ECC per doubleword and a 32-bit store into one never written machine-checks (bench
    // 2026-12-04): the stub's stack, from the image's end to the top, is written whole first (at most 64 KB)
    if o.has_edbsr() {
        let from = (img.load + b.len() as u32 + 7) & !7;
        let top = img.stack_top & !7;
        if top > from && top - from <= 0x1_0000 {
            o.write_words(from, &vec![0; ((top - from) / 4) as usize])?;
        }
    }
    Ok(())
}

/// Call an export with EABI arguments in r3-r10, r1 the stack (16 below the top: the caller's frame
/// header the callee saves LR into), LR the image's stop; IAC1 at the stop halts the return. r3 after.
pub fn call_stub<J: Jtag>(o: &mut Once<J>, img: &crate::stub::Image, name: &str, args: &[u32], timeout: Duration) -> Result<u32, Error> {
    let f = img.functions.get(name).ok_or_else(|| err(format!("the stub has no {name} (it has {})", img.functions.keys().cloned().collect::<Vec<_>>().join(", "))))?;
    if args.len() > 8 {
        return Err(err("at most eight arguments (r3-r10)"));
    }
    for (i, a) in args.iter().enumerate() {
        o.write_gpr(3 + i as u32, *a)?;
    }
    o.write_gpr(1, (img.stack_top & !7) - 16)?;
    o.write_spr(spr::LR, img.stop)?;
    o.run_until(f.addr, img.stop, timeout).map_err(|e| err(format!("{name}: {e}")))?;
    o.read_gpr(3)
}

#[cfg(test)]
mod tests {
    /// G9566: the reserved ranges come from the SVD's register offsets; H's P461 hole is FlexCAN_A +0x0C-0x10
    #[test]
    fn reserved_5777c_is_the_svd_holes() {
        assert_eq!(reserved_5777c(0xFFFC_0000, 0x20), vec![(0xFFFC_000C, 0xFFFC_0010)]);
        assert!(reserved_5777c(0xFFFC_0000, 0x0C).is_empty(), "MCR, CTRL1, TIMER are registers");
        assert!(reserved_5777c(0xFFFC_0010, 0x2C).is_empty());
        assert_eq!(reserved_5777c(0xFFFC_000E, 4), vec![(0xFFFC_000E, 0xFFFC_0010)], "a part word");
        assert!(reserved_5777c(0x4000_0000, 0x1000).is_empty(), "SRAM isn't in a peripheral block");
        assert_eq!(reserved_words_5777c(0xFFFC_0004, 4), vec![None, None, Some("FLEXCAN_A"), None]);
    }

    /// G8872, DV35/DV33 on the board: DAC_OFST is DBSR bits 28:30 (CRM Table 12-13); VLES (bit 27, 0x10) beside it is not part of it
    #[test]
    fn dac_offset_reads_bits_60_to_62() {
        assert_eq!(dbsr::dac_offset(0x0004_0012), 1);
        assert_eq!(dbsr::dac_offset(0x0004_0010), 0);
        assert_eq!(dbsr::dac_offset(0x0004_001E), 7);
        assert_eq!(dbsr::dac_offset(dbsr::VLES | 1), 0);
    }

    /// G8063: a core in `wait` reads OSR 0x205 (MCLK WAIT): a valid status, not a TAP that didn't answer
    #[test]
    fn a_waiting_core_has_a_valid_osr() {
        assert!(Osr(0x205).valid());
        assert_eq!(Osr(0x205).names(), ["MCLK", "WAIT"]);
        assert!(!Osr(0x206).valid() && !Osr(0x200).valid());
    }

    #[test]
    fn writes_msr_knows_the_msr_writers() {
        // wrteei 1, wrteei 0, wrtee r3, mtmsr r3, rfi, rfci, se_rfi then se_nop, se_rfci
        for w in [0x7C00_8146, 0x7C00_0146, 0x7C60_0106, 0x7C60_0124, 0x4C00_0064, 0x4C00_0066, 0x0008_4400, 0x0009_0000] {
            assert!(writes_msr(w), "{w:#010x}");
        }
        // se_cmpi r3,0 then se_beq; e_bl; e_stwu r1,-8(r1); mfmsr r3; se_nop se_nop
        for w in [0x2A03_7A12, 0x79FF_C855, 0x1821_06F8, 0x7C60_00A6, 0x4400_4400] {
            assert!(!writes_msr(w), "{w:#010x}");
        }
    }

    #[test]
    fn ocr_debug_attributes_sit_where_the_crm_puts_them() {
        // Table 12-25, big-endian bit numbers: D_DMDIS 16, D_DW 19, D_DI 20, D_DM 21, D_DG 22
        let bit = |n: u32| 1u32 << (31 - n);
        assert_eq!((ocr::DMDIS, ocr::D_DW, ocr::D_DI, ocr::D_DM, ocr::D_DG), (bit(16), bit(19), bit(20), bit(21), bit(22)));
    }

    use super::*;
    use crate::fake_e200::FakeE200;

    /// A reset into debug on the z7 asks again after RESET_B is released, since the part's reset sequence drops the
    /// request made during it. Control: a z7 that reports the z0h's OnCE ID (one request, the old way) runs on.
    #[test]
    fn z7_reset_halt_asks_again() {
        for (z0h_id, halts) in [(false, true), (true, false)] {
            let mut f = FakeE200::new_z7();
            if z0h_id {
                f.jtag_id = Some(crate::fake_e200::CORE_JTAG_ID);
            }
            let mut d = Dap::new(f);
            d.connect(crate::dap::Port::Jtag).unwrap();
            let mut o = Once::attach(d, true).unwrap();
            o.timeout = Duration::from_millis(50);
            assert_eq!(o.reset_halt(Duration::from_millis(1)).is_ok(), halts, "z0h id {z0h_id}");
        }
    }

    /// G8478: a z7 slower than the scans (each injected instruction 40 TCKs, so the next Go's OSR, ~16 TCKs after
    /// Update-DR, finds it busy) still takes a batched SRAM write: the chunk is waited for and run again with OSR-only
    /// scans between the instructions, and the words read back. Control: with the pacing off (busy_pad_max 0) the same
    /// write fails as the bench's did, 'e_ori r30 didn't complete'.
    #[test]
    fn a_slow_z7_takes_a_paced_write() {
        for paced in [true, false] {
            let mut f = FakeE200::new_z7();
            f.slow_tcks = 40;
            let mut d = Dap::new(f);
            d.connect(crate::dap::Port::Jtag).unwrap();
            let mut o = Once::attach(d, true).unwrap();
            o.halt().unwrap();
            if !paced {
                o.busy_pad_max = 0;
            }
            let w: Vec<u32> = (0..12).map(|k| 0x1000_0001 * (k + 1)).collect();
            let r = o.write_words(0x4000_0100, &w);
            if paced {
                r.unwrap();
                assert!(o.busy_pad >= 1, "paced");
                assert_eq!(o.read_words(0x4000_0100, 12).unwrap(), w);
            } else {
                let e = r.unwrap_err().to_string();
                assert!(e.contains("e_ori r30 didn't complete"), "{e}");
            }
        }
    }

    /// The z7 writes memory as aligned 64-bit e_stmw pairs: SRAM nothing has written takes them, and the words read
    /// back. Control: the z0h's one-word e_stw path on the same z7 SRAM fails.
    #[test]
    fn z7_writes_sram_as_doublewords() {
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        assert!(o.has_edbsr());
        let w = [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444, 0x5555_5555, 0x6666_6666];
        o.write_words(0x4000_0100, &w).unwrap();
        assert_eq!(o.read_words(0x4000_0100, 6).unwrap(), w);
        // one word inside a doubleword now written: its partner is read and kept
        o.write_words(0x4000_0104, &[0xABCD_0000]).unwrap();
        assert_eq!(o.read_words(0x4000_0100, 2).unwrap(), [0x1111_1111, 0xABCD_0000]);
        // control: word stores into SRAM never written fail on this core
        assert!(o.write_words_slow(0x4000_0200, &[1, 2]).is_err());
    }

    /// G8060: a one-word write to a z7 peripheral is one e_stw, with no load of the word after it. The fake's PIT has
    /// MCR at 0xC3FF_0000 and a hole at 0xC3FF_0004, as the board: the doubleword path's padding read faults there
    /// (control, below: since G9566 the fake machine-checks a core load from a reserved word), the word path doesn't,
    /// and the write reads back.
    #[test]
    fn z7_writes_a_peripheral_word_without_touching_the_next() {
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o.write_words(0xC3FF_0000, &[1]).unwrap();
        assert_eq!(o.read_words(0xC3FF_0000, 1).unwrap(), [1]);
        o.write_words(0xC3FF_00F0, &[0xFFFF_FFFF, 0, 1]).unwrap();
        assert_eq!(o.read_words(0xC3FF_00F0, 3).unwrap(), [0xFFFF_FFFF, 0, 1]);
    }

    /// the control: the doubleword path's padding load at PIT +0x04, a reserved word (G8060, G9566)
    #[test]
    #[should_panic(expected = "G9566: a core load at 0xc3ff0004")]
    fn z7_doubleword_write_to_a_peripheral_loads_the_reserved_word_after() {
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        let _ = o.write_words_64(0xC3FF_0000, &[1]);
    }

    fn once() -> Once<Dap<FakeE200>> {
        let mut d = Dap::new(FakeE200::new());
        d.connect(crate::dap::Port::Jtag).unwrap();
        Once::attach(d, true).unwrap()
    }

    #[test]
    fn cpuscr_bits_round_trip_and_order() {
        let c = Cpuscr { wbbr_lo: 0x1111_2222, wbbr_hi: 0x3333_4444, msr: 0x5555_6666, pc: 0x7777_8888, ir: 0x9999_AAAA, ctl: 0xBBBB_CCCC };
        let b = c.to_bits();
        assert_eq!(b.len(), 192);
        // WBBRlow's LSB goes first, CTL's MSB last
        assert_eq!(value(&b[0..32]) as u32, 0x1111_2222);
        assert_eq!(value(&b[96..128]) as u32, 0x7777_8888);
        assert_eq!(value(&b[160..192]) as u32, 0xBBBB_CCCC);
        assert_eq!(Cpuscr::from_bits(&b), c);
    }

    #[test]
    fn ocmd_values_match_the_an() {
        // AN3283 §2.2.2/§2.3: write DBCR0 0b00_0011_0001, read DBCR0 0b10_0011_0001, read no register 0b10_0001_0001
        assert_eq!(rs::DBCR0, 0b00_0011_0001);
        assert_eq!(OCMD_READ | rs::DBCR0, 0b10_0011_0001);
        assert_eq!(OCMD_READ | rs::NONE, 0b10_0001_0001);
        assert_eq!(OCMD_GO | OCMD_EX | rs::CPUSCR, 0x190);
    }

    #[test]
    fn vle_words() {
        assert_eq!(vle::e_ori(5, 5), 0x18A5_D000);
        assert_eq!(vle::e_ori(31, 31), 0x1BFF_D000);
        assert_eq!(vle::mfspr(31, 287), 0x7FFF_42A6);
        assert_eq!(vle::mtspr(26, 31), 0x7FFA_03A6);
    }

    #[test]
    fn resume_image_backs_up_the_pc() {
        let e = Cpuscr { pc: 0x1010, ir: 0x1234_5678, ctl: 0xABCD_0000 | 1 << 12 | 0x80, ..Default::default() };
        let r = e.resume_image().unwrap();
        assert_eq!((r.pc, r.ir, r.ctl), (0x100C, vle::NOP, 0xABCD_0002));
        let plain = Cpuscr { pc: 0x1010, ir: 7, ctl: 0x80 | 0x400, ..Default::default() };
        let r = plain.resume_image().unwrap();
        assert_eq!((r.pc, r.ir, r.ctl), (0x1010, 7, 0));
        assert!(Cpuscr { ctl: ctl::PCINV, ..Default::default() }.resume_image().is_err());
    }

    #[test]
    fn attach_wrong_capture_is_refused() {
        let mut f = FakeE200::new();
        f.jtagc_capture = 0b00011;
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        assert!(Once::attach(d, true).is_err());
    }

    #[test]
    fn halt_regs_memory_resume() {
        let mut o = once();
        assert!(!o.halted());
        let e = o.halt().unwrap();
        assert_eq!(e.pc, 0x0000_3000, "the fake spins at its entry");
        assert!(o.last_osr.debug());
        // GPRs and SPRs
        o.write_gpr(5, 0xDEAD_BEEF).unwrap();
        assert_eq!(o.read_gpr(5).unwrap(), 0xDEAD_BEEF);
        assert_eq!(o.read_spr(spr::PVR).unwrap(), crate::fake_e200::PVR);
        o.write_spr(spr::CTR, 0x1234).unwrap();
        assert_eq!(o.read_spr(spr::CTR).unwrap(), 0x1234);
        // peripherals, then SRAM through e_stw/e_lwz
        assert_eq!(o.read32_mem(PFLASH_PFCR0).unwrap(), 0x18C7_80ED);
        let w: Vec<u32> = (0..11).map(|i| 0x0101_0101 * i).collect();
        o.write_words(0x4000_0100, &w).unwrap();
        assert_eq!(o.read_words(0x4000_0100, 11).unwrap(), w);
        assert_eq!(o.read_bytes(0x4000_0106, 3).unwrap(), vec![0x01, 0x01, 0x02]);
        // SRAM never written has no valid ECC: the load is refused
        let r = o.read32_mem(0x4000_8000);
        assert!(format!("{r:?}").contains("exception"), "{r:?}");
        // r31 was the scratch register; resume puts the program's value back
        let r31 = o.j.transport.gpr[31];
        assert_ne!(r31, 0x5A5A_5A5A);
        o.resume().unwrap();
        assert!(!o.halted());
        assert_eq!(o.j.transport.gpr[31], 0x5A5A_5A5A);
        assert_eq!(o.j.transport.gpr[5], 0xDEAD_BEEF);
        assert!(o.j.transport.running());
    }

    #[test]
    fn a_halted_core_is_found_halted_by_the_next_session() {
        let mut o = once();
        o.halt().unwrap();
        o.read32_mem(SIUL_MIDR1).unwrap();
        o.park().unwrap();
        let j = o.release().unwrap();
        let o2 = Once::attach(j, false).unwrap();
        assert!(o2.halted());
        assert_eq!(o2.entry.unwrap().pc, 0x3000);
    }

    #[test]
    fn step_runs_one_program_instruction() {
        let mut o = once();
        let mut f = FakeE200::new();
        // e_ori r3,r3,0 x2 then the spin
        f.poke_be(0x4000_0000, &[0x18, 0x63, 0xD0, 0x00, 0x18, 0x63, 0xD0, 0x00, 0x78, 0x00, 0x00, 0x00]);
        f.reset_pc = 0x4000_0000;
        o.j.transport = f;
        o.j.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(o.j, true).unwrap();
        o.halt().unwrap();
        o.set_pc(0x4000_0000).unwrap();
        let n = o.step().unwrap();
        // the jump image's no-op ran; the program's first instruction is next
        assert_eq!(n.pc, 0x4000_0000);
        let n = o.step().unwrap();
        assert_eq!(n.pc, 0x4000_0004);
    }

    #[test]
    fn reset_halt_then_midr() {
        let mut o = once();
        let e = o.reset_halt(Duration::from_millis(1)).unwrap();
        assert!(e.ctl & ctl::PCINV != 0, "the fake stops before its first fetch");
        let m = decode_midr(o.read32_mem(SIUL_MIDR1).unwrap(), o.read32_mem(SIUL_MIDR2).unwrap());
        assert_eq!(m.part, "MPC5606B");
        assert_eq!(m.package, "144-pin LQFP");
        assert_eq!(m.flash_kb, 1024);
        assert!(m.data_flash);
        assert!(o.j.transport.reset_pulses == 1);
    }

    #[test]
    fn stub_call_returns_r3() {
        let mut o = once();
        o.halt().unwrap();
        // add(a, b): se_add r3,r4; se_blr. The stop is a se_illegal after it.
        let img: crate::stub::Image = serde_json::from_str(r#"{"part":"mpc5606bk","load":"0x40001000","bytes":"04430004000000000000","zero_from":"0x40001010","zero_len":16,"stop":"0x40001004","stack_top":"0x40002000","functions":{"add":{"addr":"0x40001000"}}}"#).unwrap();
        load_stub(&mut o, &img).unwrap();
        assert_eq!(call_stub(&mut o, &img, "add", &[40, 2], Duration::from_millis(100)).unwrap(), 42);
        assert_eq!(call_stub(&mut o, &img, "add", &[0xFFFF_FFFF, 3], Duration::from_millis(100)).unwrap(), 2);
        assert!(call_stub(&mut o, &img, "nope", &[], Duration::from_millis(100)).is_err());
    }

    #[test]
    fn run_until_times_out_into_a_halt() {
        let mut o = once();
        o.halt().unwrap();
        // the spin at 0x3000 never reaches 0x4000_0000
        let r = o.run_until(0x3000, 0x4000_0000, Duration::from_millis(20));
        assert!(format!("{r:?}").contains("no stop"), "{r:?}");
        assert!(o.halted());
    }

    /// SRAM code on the z7 (64-bit writes) runs to an IAC1 stop: e_li r3,0x2A; e_addi r3,r3,1 twice; e_b . (the
    /// MPC5777C-DEVB ran the same with se_ forms 2026-12-04, r3 0x2C). Control: an IAC1 the core doesn't take is
    /// said at once, not after the timeout.
    #[test]
    fn z7_runs_sram_code_to_a_stop() {
        for refused in [false, true] {
            let mut f = FakeE200::new_z7();
            f.iac_refused = refused;
            let mut d = Dap::new(f);
            d.connect(crate::dap::Port::Jtag).unwrap();
            let mut o = Once::attach(d, true).unwrap();
            o.halt().unwrap();
            o.write_words(0x4000_0100, &[0x7060_002A, 0x1863_8001, 0x1863_8001, 0x7800_0000]).unwrap();
            let t = Instant::now();
            let r = o.run_until(0x4000_0100, 0x4000_010C, Duration::from_millis(500));
            if refused {
                assert!(format!("{r:?}").contains("IAC1 reads back"), "{r:?}");
                assert!(t.elapsed() < Duration::from_millis(400));
            } else {
                assert_eq!(r.unwrap().pc, 0x4000_010C);
                assert_eq!(o.read_gpr(3).unwrap(), 0x2C);
            }
        }
    }

    /// Q12: a masked step runs the instruction with MSR EE and CE off and hands them back after: the core's MSR
    /// is masked while it steps, Dory's copy keeps both bits, and the next plain step puts them back on the core.
    #[test]
    fn z7_masked_step_takes_ee_ce_off_for_the_instruction_only() {
        let mut f = FakeE200::new_z7();
        f.msr = MSR_EE | MSR_CE;
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        // se_nop pairs before it: set_pc's no-op step is at pc - 4, and the masked step reads that word
        o.write_words(0x4000_00F8, &[0x4400_4400, 0x4400_4400, 0x7060_002A, 0x1863_8001, 0x1863_8001, 0x7800_0000]).unwrap();
        o.set_pc(0x4000_0100).unwrap();
        let c = o.step_masked().unwrap();
        assert_eq!(c.pc, 0x4000_0100);
        let c = o.step_masked().unwrap();
        assert_eq!(o.j.transport.msr & (MSR_EE | MSR_CE), 0);
        assert_eq!(c.msr & (MSR_EE | MSR_CE), MSR_EE | MSR_CE);
        assert_eq!(o.read_gpr(3).unwrap(), 0x2A);
        o.step().unwrap();
        assert_eq!(o.j.transport.msr & (MSR_EE | MSR_CE), MSR_EE | MSR_CE);
        assert_eq!(o.read_gpr(3).unwrap(), 0x2B);
    }

    #[test]
    fn bam_mmu_writes_and_reads_back_tlb1() {
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        let t = o.bam_mmu().unwrap();
        assert_eq!(t.len(), 5);
        // SRAM: entry 3, 512 KB, VLE + cache inhibited, full access (read back by tlbre after MAS1 was cleared)
        assert_eq!(t[3], (0xC000_0000 | 0b01001 << 7, 0x4000_0028, 0x4000_003F));
    }

    #[test]
    fn swt_off_needs_the_keys() {
        let mut o = once();
        o.halt().unwrap();
        // without the keys a write to the soft-locked CR does nothing
        o.write32_mem(SWT_CR, 0x8000_010A).unwrap();
        assert_eq!(o.read32_mem(SWT_CR).unwrap(), 0x8000_011B);
        assert_eq!(swt_off(&mut o).unwrap(), 0x8000_010A);
        assert_eq!(o.j.transport.swt_cr & SWT_CR_WEN, 0);
        // already off: left alone
        assert_eq!(swt_off(&mut o).unwrap(), 0x8000_010A);
    }

    #[test]
    fn midr_5777_decodes_the_devb_word() {
        // the DEVB's SIU_MIDR (ID50, 2026-12-09): MPC5777, PKG 1110 (516-pin), mask major 1 minor 0, 3N45H
        let m = decode_midr_5777(0x5777_E010);
        assert_eq!((m.part.as_str(), m.package, m.major_mask, m.minor_mask, m.mask), ("MPC5777", "516-pin", 1, 0, Some("3N45H")));
        assert_eq!(decode_midr_5777(0x5777_6002).mask, Some("2N45H"));
        assert_eq!(decode_midr_5777(0x5777_C000).package, "552-pin");
        assert_eq!(decode_midr_5777(0x5777_0055).mask, None);
    }

    #[test]
    fn midr_decode_fields() {
        let m = decode_midr(0x5606_3410, 0x3000_4210);
        assert_eq!((m.part.as_str(), m.major_mask, m.minor_mask), ("MPC5606B", 1, 0));
    }
}
