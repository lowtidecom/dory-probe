//! The `adi-jtagdp-plus-boundary-tap` chain shape for `dory bs` ([`super::target`]): an Arm core's JTAG-DP and the
//! part's boundary-scan TAP, two TAPs on one chain (the NUCLEO-F429ZI: the DP, IR 4, nearest TDO; ST's boundary TAP,
//! IR 5, after it; `parts/stm32f42x.toml`). Nothing here names a part: the opcodes and cells are the BSDL's.
//!
//! - The chain: the boundary TAP is the one whose IDCODE matches the BSDL's IDCODE_REGISTER, the JTAG-DP the one
//!   with ARM's JEP106 code (IR 4, ADIv5). Any other TAP is refused: its IR length isn't known.
//! - The opcodes are the BSDL's (the vendor's file for the part): it is the cell map and the instruction table at once.
//! - The core: halted through the DP on connect, and resumed at the end if it was running. The pin checks' register
//!   steps go through the DP's MEM-AP (DAP_Transfer, which leaves the boundary TAP in BYPASS: every boundary-scan
//!   command starts with an IR scan).
//! - EXTEST: the BSDL's COMPLIANCE_PATTERNS (one port: NRST low) held with the probe's nRESET line for the time
//!   EXTEST is loaded; after it, Test-Logic-Reset, NRST released and the core halted again.
//! - On-probe scan programs (`toggle`): the Dory engine's BSPROG, when the adapter has the probe's engine interface.

use super::bsdl::Bsdl;
use super::engine_runner::EngineRunner;
use super::spi::{Program, Runner as _};
use super::target::{err, unsupported, Opcodes, Target, J};
use super::{ChainPos, SwjNrst};
use crate::cortexm;
use crate::dap::{Dap, Error, Transport};
use crate::jtag::{self, ScannedTap};
use crate::jtag_ir;
use crate::pins::{DapRunner, Runner as _, Step};

/// ARM's JEP106 code in an IDCODE's bits 11:0 (manufacturer 0x23B, the LSB 1): a JTAG-DP, IR 4
pub const ARM_IDCODE_LOW: u32 = 0x477;

pub struct AdiTapBs<T: Transport> {
    pub dap: Dap<T>,
    pub pos: ChainPos,
    ops: Opcodes,
    /// The BSDL's COMPLIANCE_PATTERNS: (port, level) held for EXTEST
    compliance: Vec<(String, bool)>,
    /// The JTAG-DP's index on the chain
    pub dp: Option<usize>,
    /// A second BSDL for the DP's TAP (ST's CortexMx.bsd), for `ir`
    pub dp_bsdl: Option<Bsdl>,
    /// The probe's engine interface, for on-probe scan programs
    pub engine: Option<Box<dyn crate::link::Link>>,
    /// The DP is powered and the core halted: `cpu` works
    cpu_up: bool,
    was_running: bool,
    in_extest: bool,
}

/// Each TAP's IR length, and the DP's index: the boundary TAP's from the BSDL, a JTAG-DP's 4
pub fn chain_of(taps: &[ScannedTap], bsdl: &Bsdl) -> Result<(ChainPos, Option<usize>), Error> {
    let index = taps
        .iter()
        .position(|t| t.idcode.is_some_and(|i| bsdl.idcode.is_some_and(|pat| pat.matches(i as u64))))
        .ok_or_else(|| err(format!("no TAP's IDCODE matches {}'s IDCODE_REGISTER", bsdl.entity)))?;
    let mut ir_lens = vec![];
    let mut dp = None;
    for t in taps {
        if t.index == index {
            ir_lens.push(bsdl.instruction_length);
        } else if t.idcode.is_some_and(|i| i & 0xFFF == ARM_IDCODE_LOW) {
            ir_lens.push(4);
            dp = Some(t.index);
        } else {
            return Err(err(format!("TAP {} (IDCODE {}): its IR length isn't known to the adi-jtagdp-plus-boundary-tap adapter", t.index, t.idcode.map(|v| format!("{v:#010x}")).unwrap_or("none, BYPASS".into()))));
        }
    }
    Ok((ChainPos { index, ir_lens }, dp))
}

impl<T: Transport> AdiTapBs<T> {
    /// No transfers: the boundary TAP only (tests, and a chain with no DP). Test-Logic-Reset to start from.
    pub fn new(mut dap: Dap<T>, pos: ChainPos, dp: Option<usize>, bsdl: &Bsdl) -> Result<Self, Error> {
        jtag::reset_to_idle(&mut dap)?;
        if pos.ir_lens.get(pos.index) != Some(&bsdl.instruction_length) {
            return Err(err(format!("the boundary TAP's IR is {:?} on the chain, the BSDL says {}", pos.ir_lens.get(pos.index), bsdl.instruction_length)));
        }
        let ops = Opcodes::from_bsdl(bsdl, &format!("{}'s BSDL", bsdl.entity)).map_err(err)?;
        Ok(AdiTapBs {
            dap,
            pos,
            ops,
            compliance: bsdl.compliance.clone(),
            dp,
            dp_bsdl: None,
            engine: None,
            cpu_up: false,
            was_running: false,
            in_extest: false,
        })
    }

    /// `dap` in JTAG with the SWD-to-JTAG switch done and `taps` scanned: the IR lengths configured, the DP powered
    /// ([`jtag::arm_dp_up`], which refuses an e200 TAP) and the core halted
    pub fn connect(mut dap: Dap<T>, taps: &[ScannedTap], bsdl: &Bsdl) -> Result<Self, Error> {
        let (pos, dp) = chain_of(taps, bsdl)?;
        if dp != Some(0) {
            return Err(err("the adi-jtagdp-plus-boundary-tap adapter needs the JTAG-DP as CMSIS-DAP device 0 (nearest TDO), where DAP_Transfer goes"));
        }
        let irs: Vec<u8> = pos.ir_lens.iter().map(|&x| x as u8).collect();
        jtag::arm_dp_up(&mut dap, &irs)?;
        let mut b = AdiTapBs::new(dap, pos, dp, bsdl)?;
        b.was_running = cortexm::read32(&mut b.dap, cortexm::DHCSR)? & cortexm::S_HALT == 0;
        cortexm::halt(&mut b.dap)?;
        b.cpu_up = true;
        Ok(b)
    }
}

impl<T: Transport> Target for AdiTapBs<T> {
    fn name(&self) -> String {
        "adi-jtagdp-plus-boundary-tap (an Arm JTAG-DP and the part's boundary-scan TAP on one chain)".into()
    }

    fn ops(&self) -> &Opcodes {
        &self.ops
    }

    fn tap(&mut self, ops: &[J]) -> Result<Vec<Vec<bool>>, Error> {
        self.ops.check(ops)?;
        let scans: Vec<(bool, Vec<bool>)> = ops
            .iter()
            .map(|o| match o {
                J::Ir(v) => (true, self.pos.ir_bits(*v)),
                J::Dr(b) => (false, self.pos.dr_bits(b)),
            })
            .collect();
        let out = jtag::shifts(&mut self.dap, &scans)?;
        let (ir_off, ir_len, dr_off) = (self.pos.ir_offset(), self.ops.ir_len, self.pos.dr_offset());
        Ok(ops
            .iter()
            .zip(out)
            .map(|(o, b)| match o {
                J::Ir(_) => b[ir_off..ir_off + ir_len].to_vec(),
                J::Dr(d) => b[dr_off..dr_off + d.len()].to_vec(),
            })
            .collect())
    }

    fn bypass_bits(&self) -> usize {
        self.pos.ir_lens.len() - 1
    }

    fn cpu(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        if !self.cpu_up {
            return Err(unsupported("adi-jtagdp-plus-boundary-tap", "no core access: the JTAG-DP isn't powered up on this connection"));
        }
        DapRunner { dap: &mut self.dap }.run(steps)
    }

    /// The BSDL's compliance pattern (one port, NRST on the STM32F4) held with the probe's nRESET line
    fn extest_begin(&mut self) -> Result<(), Error> {
        if self.compliance.len() > 1 {
            return Err(err(format!("the BSDL's compliance pattern names {} ports; the probe's nRESET line holds one", self.compliance.len())));
        }
        if let Some((port, level)) = self.compliance.first().cloned() {
            let pins = SwjNrst::set(&mut self.dap, level).map_err(|e| err(e.to_string()))?;
            if (pins & super::PIN_NRESET != 0) != level {
                return Err(err(format!("{port} (the probe's nRESET) reads {} after setting it {}", (pins & super::PIN_NRESET != 0) as u8, level as u8)));
            }
        }
        self.in_extest = true;
        Ok(())
    }

    fn extest_end(&mut self) -> Result<(), Error> {
        jtag::reset_to_idle(&mut self.dap)?;
        if !self.compliance.is_empty() {
            SwjNrst::set(&mut self.dap, true).map_err(|e| err(e.to_string()))?;
        }
        self.in_extest = false;
        if self.cpu_up {
            cortexm::halt(&mut self.dap)?;
        }
        Ok(())
    }

    fn other_taps_ir(&mut self, max: usize) -> Result<Vec<(usize, usize, Vec<jtag_ir::Row>)>, Error> {
        if self.cpu_up {
            // what APACC's tail reads is AP register 0x4 in bank 0: SELECT 0 first
            self.dap.transfer(&[crate::dap::Access::DpWrite(crate::adi::DP_SELECT, 0)])?;
        }
        let mut out = vec![];
        for k in (0..self.pos.ir_lens.len()).filter(|&k| k != self.pos.index) {
            let len = self.pos.ir_lens[k];
            let pos = ChainPos { index: k, ir_lens: self.pos.ir_lens.clone() };
            let mut docs = if Some(k) == self.dp { jtag_ir::adiv5_jtag_dp() } else { vec![] };
            if let Some(b) = self.dp_bsdl.as_ref().filter(|b| b.instruction_length == len) {
                let more: Vec<_> = jtag_ir::from_bsdl(b, "second BSDL").into_iter().filter(|d| !docs.iter().any(|x| x.opcode == d.opcode && x.name == d.name)).collect();
                docs.extend(more);
            }
            out.push((k, len, jtag_ir::probe::<T>(&mut self.dap, &pos, &docs, max, None)?));
        }
        jtag::reset_to_idle(&mut self.dap)?;
        Ok(out)
    }

    fn probe_program(&mut self, start: &[bool], scans: &[(Vec<bool>, Option<usize>)]) -> Result<Vec<bool>, Error> {
        let off = self.pos.dr_offset();
        let chain: Vec<(Vec<bool>, Option<usize>)> = scans.iter().map(|(i, k)| (self.pos.dr_bits(i), k.map(|k| k + off))).collect();
        let prog = Program::from_images(self.pos.dr_bits(start), &chain).map_err(|e| err(e.to_string()))?;
        let d = self.engine.as_mut().ok_or_else(|| unsupported("adi-jtagdp-plus-boundary-tap", "no Dory engine interface on this connection"))?;
        EngineRunner { d, runs: 0 }.run(&prog).map_err(|e| err(e.to_string()))
    }

    fn left_as(&self) -> &'static str {
        "the core resumed if it was running"
    }

    fn finish(&mut self) -> Result<(), Error> {
        if self.in_extest {
            self.extest_end()?;
        }
        jtag::reset_to_idle(&mut self.dap)?;
        if self.cpu_up && self.was_running {
            cortexm::resume(&mut self.dap)?;
        }
        Ok(())
    }
}
