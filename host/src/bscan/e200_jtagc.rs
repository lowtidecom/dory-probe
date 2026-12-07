//! The `e200-jtagc-once` chain shape for `dory bs` ([`super::target`]): an MPC56xx whose JTAGC and e200 OnCE share
//! one TAP (the MPC5606BK on the TRK-MPC560xB, `parts/mpc5606b.toml`). The instructions the JTAGC may load, and the
//! pins' BSDL port names, come from the part file; what follows is how this shape works.
//!
//! What's different from an Arm part (`adi_tap`: the core's JTAG-DP and the boundary-scan TAP are two TAPs on one
//! chain):
//!
//! - One TAP. The JTAGC owns it until ACCESS_AUX_TAP_ONCE hands it to the core's OnCE, and gets it back only through
//!   a DR scan that passes Pause-DR (RM Rev. 2 §35.5.2.2). Test-Logic-Reset doesn't take it back on this part (bench,
//!   2026-11-29, session C), and it would reset the OnCE's OCR, so nothing here uses TLR after the connect. [`OnceBs`]
//!   keeps track of who owns the TAP and moves it: core memory goes through the OnCE (instructions stuffed through
//!   CPUSCR, [`crate::e200`]), boundary scan through the JTAGC. No DAP transfer is ever made: a JTAG-DP's DPACC,
//!   0b1010, would load 01010 here, a factory-debug code.
//! - The IR is the JTAGC's 5 bits, and only the part file's documented instructions are ever loaded (RM Table 35-3
//!   on the MPC5606BK): not the factory codes (00101, 00110, 01010) or the reserved 10010. `tap` refuses anything
//!   else, and refuses ACCESS_AUX_TAP_ONCE too (only `cpu` hands the TAP over, with e200.rs's opcode for it).
//! - SAMPLE and SAMPLE/PRELOAD turn the pads' weak pulls off while they are loaded (RM §35.8.4.5-6), so every SAMPLE
//!   is one IR scan, one DR scan and IDCODE loaded again, in one probe command ([`super::target::sample`]).
//! - EXTEST asserts the MCU's internal reset (RM §35.8.4.3): the core leaves debug mode and the SIUL resets, so
//!   `extest_end` resets into debug. Nothing has to be held for it.
//! - On an MPC560xB (the part file's quirk "siul-frozen-after-debug-reset") the SIUL is frozen after a reset into
//!   debug until the mode entry module runs it ([`siul_clock_on`]): the MPC5606BK's registers in Rust here, docs/147
//!   §147.4's `[after_debug_reset]` not built yet. The MPC5777C's SIU has no such gate.
//! - On a z7 (the MPC5777C) the pin pass's register reads and writes go over Nexus, 32 bits each: the core's own
//!   stores there are 64-bit, which would read and write the neighbouring register too.
//! - The pads are bidirectional cells (one cell captures the pad and drives it) with a control cell each.

use super::target::{err, unsupported, Opcodes, Target, J};
use crate::dap::{Dap, Error, Transport};
use crate::e200::{self, Jtag, Once, Scan};
use crate::parts::PartFile;
use crate::pins::Step;
use std::time::Duration;

/// The JTAGC's instruction that hands the TAP to the OnCE (e200 architecture, AN4365)
const ACCESS_AUX_TAP_ONCE: u64 = e200::IR_ACCESS_AUX_TAP_ONCE as u64;

/// An MPC56xx through a Dory: the OnCE for memory, the JTAGC for boundary scan, the TAP moved between them
pub struct OnceBs<T: Transport> {
    pub o: Once<Dap<T>>,
    ops: Opcodes,
    /// the part's "siul-frozen-after-debug-reset" quirk
    siul_frozen: bool,
    /// the part's title, for messages
    title: String,
    /// pin name to BSDL port, from the part file
    ports: Vec<(String, String)>,
    in_once: bool,
    /// The IR the JTAGC was left holding (EXTEST: the part is in reset and the core can't be reached)
    pub last_ir: Option<u64>,
    pub reset_hold: Duration,
    /// The run ends with nRESET pulsed (the part reset to run). Off for a run that never reset it (only JTAGC scans,
    /// `dory check` with no pin list), which leaves the core as it was found.
    pub reset_at_end: bool,
    /// Attached as found ([`OnceBs::connect_as_found`]): EXTEST's end gives the JTAGC IDCODE back and lets the part
    /// run from the reset EXTEST held it in, rather than resetting it into debug
    as_found: bool,
    /// EXTEST held the part in reset during this run (so it isn't as found any more)
    extest_reset: bool,
}

impl<T: Transport> OnceBs<T> {
    /// The OnCE attached (no Test-Logic-Reset) and the part reset into debug with the SIUL running. `dap` is in JTAG
    /// at its clock with the JTAGC holding IDCODE; nothing has been sent to it but scans.
    pub fn connect(dap: Dap<T>, part: &PartFile) -> Result<Self, Error> {
        let mut b = OnceBs::new(Once::attach(dap, false)?, part)?;
        b.reset_halt()?;
        Ok(b)
    }

    /// The OnCE attached (no Test-Logic-Reset) and nothing else: no reset into debug, and none at the end, so the core
    /// is left as it was found. For what needs only the JTAGC's own scans (bs length, sample, ir: G7066), as `dory
    /// check`'s stage 4 does. A step that needs the core (the pin pass) resets it first, as after `connect`.
    pub fn connect_as_found(dap: Dap<T>, part: &PartFile) -> Result<Self, Error> {
        let mut b = OnceBs::new(Once::attach(dap, false)?, part)?;
        b.reset_at_end = false;
        b.as_found = true;
        Ok(b)
    }

    /// From an attached session (the OnCE owns the TAP), with the part file's opcodes and port names
    pub fn new(o: Once<Dap<T>>, part: &PartFile) -> Result<Self, Error> {
        let b = part.bscan.as_ref().ok_or_else(|| unsupported(&part.part.name, "no [bscan] in the part file"))?;
        let ops = Opcodes::from_part(b, &part.part.name).map_err(Error::Unsupported)?;
        let ports = part.pins.iter().flat_map(|p| &p.pin).filter_map(|d| d.port.clone().map(|x| (d.name.clone(), x))).collect();
        let siul_frozen = b.quirks.iter().any(|q| q == "siul-frozen-after-debug-reset");
        Ok(OnceBs { o, ops, siul_frozen, title: part.part.title.clone(), ports, in_once: true, last_ir: None, reset_hold: Duration::from_millis(20), reset_at_end: true, as_found: false, extest_reset: false })
    }

    fn enter(&mut self) -> Result<(), Error> {
        if self.in_once {
            return Ok(());
        }
        if self.last_ir == Some(self.ops.extest) {
            return Err(err("EXTEST is loaded (the MCU is held in reset): reset into debug first"));
        }
        let r = self.o.j.scans(&[Scan::ir(ACCESS_AUX_TAP_ONCE, self.ops.ir_len)])?;
        let cap = e200::value(&r[0]) as u32;
        if cap & 0b11 != 0b01 {
            return Err(err(format!("the JTAGC's IR captured {cap:#07b} handing over to the OnCE")));
        }
        self.in_once = true;
        self.last_ir = Some(ACCESS_AUX_TAP_ONCE);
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

    /// Reset into debug: the core halted, the SIUL running (on an MPC560xB, started here)
    pub fn reset_halt(&mut self) -> Result<(), Error> {
        if !self.in_once && self.last_ir == Some(self.ops.extest) {
            self.o.j.scans(&[Scan::ir(self.ops.idcode, self.ops.ir_len)])?;
            self.last_ir = Some(self.ops.idcode);
        }
        self.enter()?;
        self.o.reset_halt(self.reset_hold)?;
        if self.siul_frozen {
            siul_clock_on(&mut self.o)?;
        }
        Ok(())
    }
}

impl<T: Transport> Target for OnceBs<T> {
    fn name(&self) -> String {
        format!("{} (e200-jtagc-once: the JTAGC and the e200's OnCE on one TAP)", self.title)
    }

    fn ops(&self) -> &Opcodes {
        &self.ops
    }

    fn cpu(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        self.enter()?;
        let nexus = self.o.has_edbsr();
        let mut out = vec![];
        for s in steps {
            match s {
                Step::Write(a, v) if nexus => self.o.nexus_write_words(*a, &[*v], crate::e200_nexus::Size::Word)?,
                Step::Write(a, v) => self.o.write32_mem(*a, *v)?,
                Step::Delay(us) => crate::clock::sleep(Duration::from_micros(*us as u64)),
                Step::Sample(addrs, times) => {
                    let mut w = vec![];
                    for _ in 0..*times {
                        for &a in addrs {
                            w.push(if nexus { self.o.nexus_read_words(a, 1, crate::e200_nexus::Size::Word)?[0] } else { self.o.read32_mem(a)? });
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
                J::Ir(v) => Scan::ir(*v, self.ops.ir_len),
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
        self.extest_reset = true;
        Ok(())
    }

    /// EXTEST reset the MCU: reset into debug again, or (attached as found) IDCODE back, the part running from reset
    fn extest_end(&mut self) -> Result<(), Error> {
        if self.as_found {
            self.o.j.scans(&[Scan::ir(self.ops.idcode, self.ops.ir_len)])?;
            self.last_ir = Some(self.ops.idcode);
            return Ok(());
        }
        self.reset_halt()
    }

    fn bsdl_port(&self, pin: &str) -> String {
        self.ports.iter().find(|(n, _)| n.eq_ignore_ascii_case(pin.trim())).map(|(_, p)| p.clone()).unwrap_or_else(|| pin.to_string())
    }

    fn left_as(&self) -> &'static str {
        if self.reset_at_end {
            "the part reset to run"
        } else if self.extest_reset {
            "the part running from the reset EXTEST held it in"
        } else {
            "the core as found"
        }
    }

    fn probe_program(&mut self, _start: &[bool], _scans: &[(Vec<bool>, Option<usize>)]) -> Result<Vec<bool>, Error> {
        Err(unsupported("e200-jtagc-once", "no on-probe scan program for the JTAGC yet; the host-driven run is the only one"))
    }

    /// The JTAGC holding IDCODE (EXTEST off) and nRESET pulsed with no debug request, so the part boots as it would;
    /// without `reset_at_end` only IDCODE, the core as it was
    fn finish(&mut self) -> Result<(), Error> {
        if !self.reset_at_end && self.last_ir != Some(self.ops.extest) {
            self.leave()?;
            self.o.j.scans(&[Scan::ir(self.ops.idcode, self.ops.ir_len)])?;
            self.last_ir = Some(self.ops.idcode);
            return Ok(());
        }
        if !self.in_once {
            // EXTEST off first: IDCODE releases the internal reset
            self.o.j.scans(&[Scan::ir(self.ops.idcode, self.ops.ir_len)])?;
            self.last_ir = Some(self.ops.idcode);
            self.enter()?;
        }
        self.o.reset_run(self.reset_hold)?;
        self.leave()?;
        self.o.j.scans(&[Scan::ir(self.ops.idcode, self.ops.ir_len)])?;
        self.last_ir = Some(self.ops.idcode);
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
    let t = crate::clock::Instant::now();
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
