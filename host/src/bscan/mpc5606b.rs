//! The MPC5606B adapter for `dory bs` ([`super::target`]): the MPC5606BK on the TRK-MPC560xB.
//!
//! What's different from the STM32F4 (where the core's JTAG-DP and the boundary-scan TAP are two TAPs on one chain):
//!
//! - One TAP. The JTAGC owns it until ACCESS_AUX_TAP_ONCE hands it to the core's OnCE, and gets it back only through
//!   a DR scan that passes Pause-DR (RM Rev. 2 §35.5.2.2). Test-Logic-Reset doesn't take it back on this part (bench,
//!   2026-11-29, session C), and it would reset the OnCE's OCR, so nothing here uses TLR after the connect. [`OnceBs`]
//!   keeps track of who owns the TAP and moves it: core memory goes through the OnCE (instructions stuffed through
//!   CPUSCR, [`crate::e200`]), boundary scan through the JTAGC. No DAP transfer is ever made: a JTAG-DP's DPACC,
//!   0b1010, would load 01010 here, a factory-debug code.
//! - The IR is the JTAGC's 5 bits, and only RM Table 35-3's documented instructions are ever loaded ([`opcodes`]):
//!   not the factory codes (00101, 00110, 01010) or the reserved 10010. `tap` refuses anything else, and refuses
//!   ACCESS_AUX_TAP_ONCE too (only `cpu` hands the TAP over).
//! - SAMPLE and SAMPLE/PRELOAD turn the pads' weak pulls off while they are loaded (RM §35.8.4.5-6), so every SAMPLE
//!   is one IR scan, one DR scan and IDCODE loaded again, in one probe command ([`super::target::sample`]).
//! - EXTEST asserts the MCU's internal reset (RM §35.8.4.3): the core leaves debug mode and the SIUL resets, so
//!   `extest_end` resets into debug. Nothing has to be held for it.
//! - After a reset into debug the SIUL is frozen until the mode entry module runs it ([`siul_clock_on`]).
//! - The pads are bidirectional cells (one cell captures the pad and drives it) with a control cell each.

use super::siul;
use super::target::{err, unsupported, Opcodes, Target, J};
use crate::dap::{Dap, Error, Transport};
use crate::e200::{self, Jtag, Once, Scan};
use crate::pins::Step;
use std::time::Duration;

/// RM Rev. 2 Table 35-3
pub mod op {
    pub const IDCODE: u64 = 0b00001;
    pub const SAMPLE_PRELOAD: u64 = 0b00010;
    pub const SAMPLE: u64 = 0b00011;
    pub const EXTEST: u64 = 0b00100;
    pub const ACCESS_AUX_TAP_ONCE: u64 = 0b10001;
    pub const BYPASS: u64 = 0b11111;
}

pub const IR_LEN: usize = 5;

/// RM Table 35-3's instructions for customer use. ACCESS_AUX_TAP_ONCE is listed but only the core access loads it.
pub fn opcodes() -> Opcodes {
    Opcodes {
        ir_len: IR_LEN,
        idcode: op::IDCODE,
        sample: op::SAMPLE,
        preload: op::SAMPLE_PRELOAD,
        extest: op::EXTEST,
        bypass: op::BYPASS,
        loadable: vec![
            ("IDCODE".into(), op::IDCODE),
            ("SAMPLE/PRELOAD".into(), op::SAMPLE_PRELOAD),
            ("SAMPLE".into(), op::SAMPLE),
            ("EXTEST".into(), op::EXTEST),
            ("BYPASS".into(), op::BYPASS),
        ],
        not_loaded: vec![("ACCESS_AUX_TAP_ONCE".into(), op::ACCESS_AUX_TAP_ONCE, "hands the TAP to the OnCE: only the core access loads it".into())],
        source: "MPC5606BK RM Rev. 2 Table 35-3 (BYPASS, EXTEST, SAMPLE, SAMPLE/PRELOAD, IDCODE; their registers' lengths measured by `dory bs ir`: 1, 288, 288, 288, 32)".into(),
    }
}

/// The BSDL's port for a pin list name ("PB4" -> "PAD_20"); other names as they are
pub fn bsdl_name(pin: &str) -> String {
    siul::pcr_of(pin).map(siul::bsdl_port).unwrap_or_else(|| pin.to_string())
}

/// The MPC5606BK through a Dory: the OnCE for memory, the JTAGC for boundary scan, the TAP moved between them
pub struct OnceBs<T: Transport> {
    pub o: Once<Dap<T>>,
    ops: Opcodes,
    in_once: bool,
    /// The IR the JTAGC was left holding (EXTEST: the part is in reset and the core can't be reached)
    pub last_ir: Option<u64>,
    pub reset_hold: Duration,
    /// The run ends with nRESET pulsed (the part reset to run). Off for a run that never reset it (only JTAGC scans,
    /// `dory check` with no pin list), which leaves the core as it was found.
    pub reset_at_end: bool,
}

impl<T: Transport> OnceBs<T> {
    /// The OnCE attached (no Test-Logic-Reset) and the part reset into debug with the SIUL running. `dap` is in JTAG
    /// at its clock with the JTAGC holding IDCODE; nothing has been sent to it but scans.
    pub fn connect(dap: Dap<T>) -> Result<Self, Error> {
        let mut b = OnceBs::new(Once::attach(dap, false)?);
        b.reset_halt()?;
        Ok(b)
    }

    /// From an attached session (the OnCE owns the TAP)
    pub fn new(o: Once<Dap<T>>) -> Self {
        OnceBs { o, ops: opcodes(), in_once: true, last_ir: None, reset_hold: Duration::from_millis(20), reset_at_end: true }
    }

    fn enter(&mut self) -> Result<(), Error> {
        if self.in_once {
            return Ok(());
        }
        if self.last_ir == Some(op::EXTEST) {
            return Err(err("EXTEST is loaded (the MCU is held in reset): reset into debug first"));
        }
        let r = self.o.j.scans(&[Scan::ir(op::ACCESS_AUX_TAP_ONCE, IR_LEN)])?;
        let cap = e200::value(&r[0]) as u32;
        if cap & 0b11 != 0b01 {
            return Err(err(format!("the JTAGC's IR captured {cap:#07b} handing over to the OnCE")));
        }
        self.in_once = true;
        self.last_ir = Some(op::ACCESS_AUX_TAP_ONCE);
        let s = self.o.status()?;
        if !s.valid() {
            return Err(err(format!("OnCE status {s} after the hand-over")));
        }
        Ok(())
    }

    fn leave(&mut self) -> Result<(), Error> {
        if self.in_once {
            self.o.cmd(e200::OCMD_READ | e200::rs::NONE)?;
            self.o.j.pause_dr()?;
            self.in_once = false;
        }
        Ok(())
    }

    /// Reset into debug: the core halted before its first instruction, the SIUL running
    pub fn reset_halt(&mut self) -> Result<(), Error> {
        if !self.in_once && self.last_ir == Some(op::EXTEST) {
            self.o.j.scans(&[Scan::ir(op::IDCODE, IR_LEN)])?;
            self.last_ir = Some(op::IDCODE);
        }
        self.enter()?;
        self.o.reset_halt(self.reset_hold)?;
        siul_clock_on(&mut self.o).map(|_| ())
    }
}

impl<T: Transport> Target for OnceBs<T> {
    fn name(&self) -> String {
        "mpc5606b (MPC5606BK: the JTAGC and the e200z0h's OnCE on one TAP)".into()
    }

    fn ops(&self) -> &Opcodes {
        &self.ops
    }

    fn cpu(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        self.enter()?;
        let mut out = vec![];
        for s in steps {
            match s {
                Step::Write(a, v) => self.o.write32_mem(*a, *v)?,
                Step::Delay(us) => std::thread::sleep(Duration::from_micros(*us as u64)),
                Step::Sample(addrs, times) => {
                    let mut w = vec![];
                    for _ in 0..*times {
                        for &a in addrs {
                            w.push(self.o.read32_mem(a)?);
                        }
                    }
                    out.push(w);
                }
            }
        }
        Ok(out)
    }

    fn tap(&mut self, ops: &[J]) -> Result<Vec<Vec<bool>>, Error> {
        self.ops.check(ops)?;
        self.leave()?;
        let scans: Vec<Scan> = ops
            .iter()
            .map(|o| match o {
                J::Ir(v) => Scan::ir(*v, IR_LEN),
                J::Dr(b) => Scan { ir: false, tdi: b.clone() },
            })
            .collect();
        let r = self.o.j.scans(&scans)?;
        if let Some(J::Ir(v)) = ops.iter().rev().find(|o| matches!(o, J::Ir(_))) {
            self.last_ir = Some(*v);
        }
        Ok(r)
    }

    /// Nothing to hold: EXTEST resets the MCU itself
    fn extest_begin(&mut self) -> Result<(), Error> {
        Ok(())
    }

    /// EXTEST reset the MCU: reset into debug again
    fn extest_end(&mut self) -> Result<(), Error> {
        self.reset_halt()
    }

    fn bsdl_port(&self, pin: &str) -> String {
        bsdl_name(pin)
    }

    fn left_as(&self) -> &'static str {
        if self.reset_at_end {
            "the part reset to run"
        } else {
            "the core as found"
        }
    }

    fn probe_program(&mut self, _start: &[bool], _scans: &[(Vec<bool>, Option<usize>)]) -> Result<Vec<bool>, Error> {
        Err(unsupported("mpc5606b", "no on-probe scan program for the JTAGC yet; the host-driven run is the only one"))
    }

    /// The JTAGC holding IDCODE (EXTEST off) and nRESET pulsed with no debug request, so the part boots as it would;
    /// without `reset_at_end` only IDCODE, the core as it was
    fn finish(&mut self) -> Result<(), Error> {
        if !self.reset_at_end && self.last_ir != Some(op::EXTEST) {
            self.leave()?;
            self.o.j.scans(&[Scan::ir(op::IDCODE, IR_LEN)])?;
            self.last_ir = Some(op::IDCODE);
            return Ok(());
        }
        if !self.in_once {
            // EXTEST off first: IDCODE releases the internal reset
            self.o.j.scans(&[Scan::ir(op::IDCODE, IR_LEN)])?;
            self.last_ir = Some(op::IDCODE);
            self.enter()?;
        }
        self.o.reset_run(self.reset_hold)?;
        self.leave()?;
        self.o.j.scans(&[Scan::ir(op::IDCODE, IR_LEN)])?;
        self.last_ir = Some(op::IDCODE);
        Ok(())
    }
}

/// MC_ME (RM Rev. 2 ch. 8, base 0xC3FD_C000): GS, MCTL, PS2 (peripherals 64-95 running), RUN_PC0
pub mod me {
    pub const GS: u32 = 0xC3FD_C000;
    pub const MCTL: u32 = 0xC3FD_C004;
    pub const PS2: u32 = 0xC3FD_C068;
    pub const RUN_PC0: u32 = 0xC3FD_C080;
    /// GS[S_MTRANS]: a mode transition is under way
    pub const GS_MTRANS: u32 = 1 << 27;
    /// PS2 bit for peripheral 68, the SIUL (the CodeWarrior header's PS2.S_SIUL)
    pub const PS2_SIUL: u32 = 1 << 4;
    /// RUN_PC0: running in every mode but RESET
    pub const RUN_PC_ALL: u32 = 0x0000_00FE;
    /// DRUN to DRUN, the key and its inverse
    pub const MCTL_DRUN: [u32; 2] = [0x3000_5AF0, 0x3000_A50F];
}

/// The SIUL's clock on. After a reset into debug the core stops before the BAM runs, and the mode entry module
/// has every peripheral frozen (bench 2026-11-29: ME_RUN_PC0 0, ME_PS2 0): the SIUL then reads its reset values and
/// drops every write without an error. RUN_PC0 (which PCTL68 selects at reset) is set for every mode and DRUN
/// re-entered so it takes effect. Returns ME_PS2 after. The part is reset at the end of every run, so nothing is
/// put back.
pub fn siul_clock_on<J: Jtag>(o: &mut Once<J>) -> Result<u32, Error> {
    if o.read32_mem(me::PS2)? & me::PS2_SIUL != 0 {
        return o.read32_mem(me::PS2);
    }
    o.write32_mem(me::RUN_PC0, me::RUN_PC_ALL)?;
    o.write32_mem(me::MCTL, me::MCTL_DRUN[0])?;
    o.write32_mem(me::MCTL, me::MCTL_DRUN[1])?;
    let t = std::time::Instant::now();
    while o.read32_mem(me::GS)? & me::GS_MTRANS != 0 {
        if t.elapsed() > Duration::from_millis(200) {
            return Err(err(format!("the DRUN mode transition didn't finish (ME_GS {:#010x})", o.read32_mem(me::GS)?)));
        }
    }
    let ps2 = o.read32_mem(me::PS2)?;
    if ps2 & me::PS2_SIUL == 0 {
        return Err(err(format!("the SIUL isn't running after RUN_PC0 and a DRUN transition (ME_PS2 {ps2:#010x}, ME_GS {:#010x})", o.read32_mem(me::GS)?)));
    }
    Ok(ps2)
}
