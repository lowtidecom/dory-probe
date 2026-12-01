//! Boundary-scan vector programs (spi.rs `Program`) run on the probe: [`EngineRunner`] sends one as a single
//! engine op (firmware `src/dory_engine.c` BSPROG), one USB round trip a transfer instead of one or more a scan.
//! [`ModelRunner`] runs the same program the way the firmware does (engine_model.rs `bs_program`) over any
//! transport, so the probe's algorithm is checked in CI against the fake boundary-scan chain.

use super::spi::{Program, Runner};
use super::BsError;
use crate::dap::{Dap, Transport};
use crate::engine::Script;

/// The kept bits of a BSPROG record: [count u16, bits packed LSB first]
pub fn decode_kept(rec: &[u8]) -> Result<Vec<bool>, BsError> {
    if rec.len() < 2 {
        return Err(BsError::Program(format!("short BSPROG record {rec:02x?}")));
    }
    let n = u16::from_le_bytes([rec[0], rec[1]]) as usize;
    if rec.len() < 2 + n.div_ceil(8) {
        return Err(BsError::Program("BSPROG record shorter than its count".into()));
    }
    Ok((0..n).map(|i| (rec[2 + i / 8] >> (i % 8)) & 1 != 0).collect())
}

pub struct ModelRunner<'a, T: Transport> {
    pub dap: &'a mut Dap<T>,
}

impl<T: Transport> Runner for ModelRunner<'_, T> {
    fn run(&mut self, p: &Program) -> Result<Vec<bool>, BsError> {
        let t = &mut self.dap.transport;
        let out = crate::engine_model::bs_program(&mut |c: &[u8]| t.command(c).unwrap_or_default(), &p.encode())
            .ok_or_else(|| BsError::Program("the program did not run".into()))?;
        decode_kept(&out)
    }
}

#[cfg(not(target_family = "wasm"))]
pub struct EngineRunner<'a> {
    pub d: &'a mut dyn crate::link::Link,
    /// probe round trips, for timing
    pub runs: usize,
}

#[cfg(not(target_family = "wasm"))]
impl Runner for EngineRunner<'_> {
    fn run(&mut self, p: &Program) -> Result<Vec<bool>, BsError> {
        let mut s = Script::new();
        s.bs_program(0, &p.encode());
        self.runs += 1;
        let recs = crate::doctor::run_collect(self.d, &s.0)?;
        decode_kept(recs.first().ok_or_else(|| BsError::Program("BSPROG sent nothing back (refused or malformed)".into()))?)
    }
}
