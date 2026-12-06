//! Both of the MPC5777C's computational cores at once, through the JTAGC's ACCESS_AUX_PAR (0b11010, RM Rev. 8
//! Table 58-2: "parallel access to both OnCE TAP controllers"). With it loaded, one OCMD and one DR scan reach Core0's
//! and Core1's OnCE together, so a single Update-DR halts both (OCR[DR]) or lets both go (Go+Exit).
//!
//! RM §58.3.3, the synchronous restart: scan each core's CPUSCR on its own, load the instruction that selects every
//! core TAP in parallel, then OCMD Go+Exit. The RM gives the OCMD as 0x180 (RS 0); the e200z759n3 CRM §12.4.4 runs a
//! Go only on a CPUSCR or "No Register Selected" access, so this uses RS 0x11 (NONE), and like any OCMD the Go waits
//! for the Update-DR. ERR009856 (3N45H): stepping one core while the other is halted starts both SWTs, and the sheet's
//! workaround is to step both at the same time: [`step_both`].
//!
//! Each core's own work (its CPUSCR, the PC, the timebase) goes through its own OnCE (ACCESS_AUX_TAP_ONCE,
//! ACCESS_AUX_ONCE_1) before and after the parallel scan. TDO under ACCESS_AUX_PAR isn't documented: the OSR it
//! captures is reported as it came, and each core's own OSR is read on its own after.

use crate::dap::Error;
use crate::e200::{self, ocr, rs, value, Jtag, Once, Osr, Scan, JTAGC_IR_LEN, OCMD_EX, OCMD_GO, OCMD_LEN, OCMD_READ};

/// RM Rev. 8 Table 58-2 (its description column is printed one row low: 0b11001 is Core1's OnCE, 0b11010 both)
pub const IR_ACCESS_AUX_PAR: u32 = 0b11010;
/// Each core's own OnCE select
pub const CORES: [u32; 2] = [e200::IR_ACCESS_AUX_TAP_ONCE, e200::IR_ACCESS_AUX_ONCE_1];

pub const SPR_TBL: u32 = 268;
pub const SPR_TBU: u32 = 269;

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

/// One core as a command leaves it
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CoreState {
    pub cpu: usize,
    pub osr: String,
    pub halted: bool,
    pub pc: Option<u32>,
    /// The timebase (TBU:TBL), read on a halted core when asked: a stuffed mfspr, so the core runs one instruction
    pub tb: Option<u64>,
}

/// Attach to core `cpu`'s OnCE, run `f`, leave a halted core parked (its image back in the CPUSCR) and hand the TAP
/// back to the JTAGC
pub fn on_core<J: Jtag, T>(j: J, cpu: usize, f: impl FnOnce(&mut Once<J>) -> Result<T, Error>) -> Result<(J, T), Error> {
    let mut o = Once::attach_core(j, false, CORES[cpu])?;
    let r = f(&mut o)?;
    o.park()?;
    Ok((o.release()?, r))
}

/// The timebase of a halted core: TBU, TBL, TBU again (TBL read again if TBU moved between)
pub fn read_tb<J: Jtag>(o: &mut Once<J>) -> Result<u64, Error> {
    let hi = o.read_spr(SPR_TBU)?;
    let lo = o.read_spr(SPR_TBL)?;
    let hi2 = o.read_spr(SPR_TBU)?;
    let lo = if hi2 != hi { o.read_spr(SPR_TBL)? } else { lo };
    Ok((hi2 as u64) << 32 | lo as u64)
}

fn state<J: Jtag>(o: &mut Once<J>, cpu: usize, tb: bool) -> Result<CoreState, Error> {
    let s = o.status()?;
    let pc = o.entry.map(|e| e.pc);
    let tb = if tb && o.halted() { Some(read_tb(o)?) } else { None };
    Ok(CoreState { cpu, osr: s.to_string(), halted: o.halted(), pc, tb })
}

/// One OCMD (and its DR scan) to both cores' OnCE through ACCESS_AUX_PAR; the OSR captured at a status scan after
pub fn par_scan<J: Jtag>(j: &mut J, ocmd: u16, dr: (u128, usize)) -> Result<Osr, Error> {
    j.pause_dr()?;
    let r = j.scans(&[
        Scan::ir(IR_ACCESS_AUX_PAR as u64, JTAGC_IR_LEN),
        Scan::ir(ocmd as u64, OCMD_LEN),
        Scan::dr(dr.0, dr.1),
        Scan::ir((OCMD_READ | rs::NONE) as u64, OCMD_LEN),
    ])?;
    Ok(Osr(value(&r[3]) as u16))
}

/// Both cores' state, each through its own OnCE (the timebase of a halted one with `tb`)
pub fn status_both<J: Jtag>(mut j: J, tb: bool) -> Result<(J, Vec<CoreState>), Error> {
    let mut v = vec![];
    for cpu in 0..2 {
        let (k, s) = on_core(j, cpu, |o| state(o, cpu, tb))?;
        j = k;
        v.push(s);
    }
    Ok((j, v))
}

/// Halt both cores with one OCR[DR] write through ACCESS_AUX_PAR, then set each up for a session (as `e200 halt`).
/// A core that isn't in debug mode by the time its own OnCE is read is an error: no halting it on its own after.
/// Returns the OSR the parallel scan captured, and each core.
pub fn halt_both<J: Jtag>(mut j: J, tb: bool) -> Result<(J, Osr, Vec<CoreState>), Error> {
    let par = par_scan(&mut j, rs::OCR, ((ocr::DR | ocr::WKUP) as u128, 32))?;
    let mut v = vec![];
    for cpu in 0..2 {
        let (k, s) = on_core(j, cpu, |o| {
            if !o.halted() {
                let s = o.wait_debug(&format!("core {cpu} after the parallel halt"))?;
                if !s.debug() {
                    return Err(err(format!("core {cpu} didn't stop on the parallel halt (OSR {s})")));
                }
                o.entry = Some(o.read_cpuscr()?);
            }
            o.halt()?;
            state(o, cpu, tb)
        })?;
        j = k;
        v.push(s);
    }
    Ok((j, par, v))
}

/// Each core's image scanned in on its own OnCE, then one OCMD with Go (`exit`: Go+Exit) through ACCESS_AUX_PAR.
/// Both must be halted.
fn go_par<J: Jtag>(mut j: J, exit: bool) -> Result<(J, Osr), Error> {
    for cpu in 0..2 {
        let (k, ()) = on_core(j, cpu, |o| {
            if !o.halted() {
                return Err(err(format!("core {cpu} is running: both must be halted")));
            }
            o.arm_resume().map_err(|e| err(format!("core {cpu}: {e}")))
        })?;
        j = k;
    }
    let ocmd = OCMD_GO | if exit { OCMD_EX } else { 0 } | rs::NONE;
    let par = par_scan(&mut j, ocmd, (0, 1))?;
    Ok((j, par))
}

/// Resume both cores on the same Update-DR (RM §58.3.3). Each core's OCR goes back to FDB after, as `e200 go`
/// leaves it.
pub fn go_both<J: Jtag>(j: J) -> Result<(J, Osr, Vec<CoreState>), Error> {
    let (mut j, par) = go_par(j, true)?;
    let mut v = vec![];
    for cpu in 0..2 {
        let (k, s) = on_core(j, cpu, |o| {
            o.write32(rs::OCR, ocr::FDB)?;
            state(o, cpu, false)
        })?;
        j = k;
        v.push(s);
    }
    Ok((j, par, v))
}

/// `n` steps of both cores, each one Go (no exit) through ACCESS_AUX_PAR: ERR009856's workaround. A step pre-empted
/// by an exception on either core stops it there (OSR ERR in its state).
pub fn step_both<J: Jtag>(mut j: J, n: usize, tb: bool) -> Result<(J, Vec<CoreState>), Error> {
    let mut v = vec![];
    for k in 0..n {
        let (jj, _) = go_par(j, false)?;
        j = jj;
        v.clear();
        let mut stop = false;
        for cpu in 0..2 {
            let last = k + 1 == n;
            let (jj, s) = on_core(j, cpu, |o| {
                if !o.halted() {
                    let s = o.wait_debug(&format!("core {cpu}'s step"))?;
                    o.entry = Some(o.read_cpuscr()?);
                    o.last_osr = s;
                }
                let e = o.last_osr.err();
                o.halt()?;
                let mut st = state(o, cpu, tb && last)?;
                if e {
                    st.osr = format!("{} (the step was pre-empted by an exception)", st.osr);
                }
                Ok((st, e))
            })?;
            j = jj;
            stop |= s.1;
            v.push(s.0);
        }
        if stop {
            break;
        }
    }
    Ok((j, v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;
    use crate::fake_e200::{FakeE200, CORE1_PC};

    fn jtag() -> Dap<FakeE200> {
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        d
    }

    #[test]
    fn one_scan_halts_both_and_one_resumes_both() {
        let j = jtag();
        let (j, _, v) = halt_both(j, false).unwrap();
        assert!(v.iter().all(|s| s.halted));
        assert_eq!(v[1].pc, Some(CORE1_PC));
        let mut j = j;
        // one OCR write reached both: each core took one halt request
        assert_eq!(j.transport.halts, 1);
        assert_eq!(j.transport.core1().halts, 1);
        let (j, _, v) = go_both(j).unwrap();
        assert!(v.iter().all(|s| !s.halted), "{v:?}");
        let mut j = j;
        assert!(j.transport.running());
        assert!(!j.transport.core1().debug);
    }

    #[test]
    fn go_both_refuses_a_running_core() {
        let j = jtag();
        // only Core0 halted
        let (j, ()) = on_core(j, 0, |o| o.halt().map(|_| ())).unwrap();
        let e = go_par(j, true).err().unwrap().to_string();
        assert!(e.contains("core 1 is running"), "{e}");
    }

    #[test]
    fn step_both_moves_both_cores_and_leaves_them_halted() {
        let j = jtag();
        let (j, _, _) = halt_both(j, false).unwrap();
        let (mut j, v) = step_both(j, 3, false).unwrap();
        assert!(v.iter().all(|s| s.halted), "{v:?}");
        // both spin on e_b .: the pc stays put, but every step was a Go on each core
        assert_eq!(v[1].pc, Some(CORE1_PC));
        assert!(j.transport.debug && j.transport.core1().debug);
    }
}
