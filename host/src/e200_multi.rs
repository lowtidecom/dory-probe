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

/// G9535 (`e200 cores`): one core as seen with nothing halted or written: its OSR, and its PC FIFO read twice `gap`
/// apart. The FIFO read needs no halt and no EDM (e200z759n3 CRM Rev. 2 Table 12-26, p. 708); loading its OCMD only
/// freezes the FIFO's updates "without placing the CPU into debug mode" until the next OCMD (§12.4.10.1, p. 718).
/// The attach writes nothing (as sw_debug: no EDBCR0 EDM, which would let a stale breakpoint halt the core) and the
/// OnCE's halt gate is set, so a lockstep Core1 with NCF 42 armed is left alone
#[derive(Debug, Clone)]
pub struct CoreView {
    pub cpu: usize,
    pub osr: Osr,
    /// the OSR read again after the second FIFO read
    pub osr_after: Osr,
    /// the two FIFO reads, oldest first; None for a core in reset (left unread)
    pub fifo: Option<([u32; 8], [u32; 8])>,
    pub halts: u32,
}

impl CoreView {
    /// The OSR in words: running unless a state bit says otherwise
    pub fn state(&self) -> &'static str {
        let s = self.osr_after;
        if !s.valid() {
            "no answer from its OnCE"
        } else if s.0 & e200::osr::RESET != 0 {
            "in reset"
        } else if s.0 & e200::osr::CHKSTOP != 0 {
            "checkstopped"
        } else if s.debug() {
            "halted (debug mode)"
        } else if s.0 & e200::osr::STOP != 0 {
            "stopped (STOP)"
        } else if s.0 & e200::osr::HALT != 0 {
            "halted (HALT, not debug)"
        } else if s.0 & e200::osr::WAIT != 0 {
            "waiting (wait instruction)"
        } else {
            "running"
        }
    }

    /// Whether the change-of-flow targets moved between the two reads: Some(false) is a tight loop or a core that
    /// isn't running (the stock idle loop fills the FIFO with one target)
    pub fn moving(&self) -> Option<bool> {
        self.fifo.map(|(a, b)| a != b)
    }
}

/// One core's [`CoreView`], through its own OnCE (`CORES[cpu]`), handing the JTAG back with the FIFO running again
pub fn view_core<J: Jtag>(j: J, cpu: usize, gap: std::time::Duration) -> Result<(J, CoreView), Error> {
    let mut o = Once::attach_core_with(j, false, CORES[cpu], true)?;
    o.halt_gate = Some(format!("e200 cores never halts a core (core {cpu})"));
    let osr = o.status()?;
    let fifo = if osr.0 & e200::osr::RESET != 0 {
        None
    } else {
        let a = crate::e200_watch::pcfifo(&mut o)?;
        crate::clock::sleep(gap);
        Some((a, crate::e200_watch::pcfifo(&mut o)?))
    };
    let osr_after = o.status()?;
    let halts = o.halts;
    Ok((o.release()?, CoreView { cpu, osr, osr_after, fifo, halts }))
}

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
/// [`on_core`] writing nothing to the core's OnCE: no EDBCR0 (as sw_debug), its halts refused, no park (G9535)
pub fn on_core_ro<J: Jtag, T>(j: J, cpu: usize, f: impl FnOnce(&mut Once<J>) -> Result<T, Error>) -> Result<(J, T), Error> {
    let mut o = Once::attach_core_with(j, false, CORES[cpu], true)?;
    o.halt_gate = Some(format!("a read-only view never halts a core (core {cpu})"));
    let r = f(&mut o)?;
    Ok((o.release()?, r))
}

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

    /// G9535: `e200 cores`' view of a running Core1 whose DBCR0 has breakpoint enables (which a normal attach
    /// answers with EDBCR0 EDM, so a hit would halt it): nothing halted, EDM never set, the FIFO read both times
    #[test]
    fn view_core_reads_core1_with_nothing_halted_or_written() {
        let mut j = jtag();
        {
            let c1 = j.transport.core1();
            c1.dbcr0 = crate::e200::dbcr0::USER;
            c1.pcfifo = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80];
        }
        let (mut j, v) = view_core(j, 1, std::time::Duration::from_millis(1)).unwrap();
        assert_eq!(v.state(), "running");
        assert_eq!(v.halts, 0);
        let (a, b) = v.fifo.unwrap();
        assert_eq!(a, b);
        assert_eq!({ let mut s = a; s.sort(); s }, [0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80]);
        let c1 = j.transport.core1();
        assert!(!c1.debug && c1.halts == 0, "Core1 never halted");
        // EDBCR0 is cleared when the JTAGC takes the TAP back (as on the chip), so count the writes instead
        assert_eq!(c1.edbcr0_writes, 0, "no EDBCR0 write");
        // control: the ordinary attach does write EDM to that Core1
        let (mut j, ()) = on_core(j, 1, |_| Ok(())).unwrap();
        assert_eq!(j.transport.core1().edbcr0_writes, 1);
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

/// SIU_LOCKSTEP (RM §8.2.50): LSE, bit 0, is DCF's LOCKSTEP_EN
pub const SIU_LOCKSTEP: u32 = 0xC3F9_09D4;
/// The FCCU (RM ch. 62), and the words that say what NCF 42 does when it sets
pub const FCCU: u32 = 0xC3F8_0000;
pub const FCCU_NCFS_CFG2: u32 = FCCU + 0x54;
pub const FCCU_NCF_E1: u32 = FCCU + 0x98;
pub const FCCU_NCF_TOE1: u32 = FCCU + 0xA8;
pub const FCCU_IRQ_ALARM_EN1: u32 = FCCU + 0x100;
pub const FCCU_NMI_EN1: u32 = FCCU + 0x110;
/// NCF 42, "disabled Checker Core or RCCUs": bit 10 of the NCF_x1 words; its NCFS_CFG2 field is bits 21:20
pub const NCF42: u32 = 1 << 10;

/// G7398: a debug halt of Core1 in lockstep sets NCF 42 (session H's P44, every halt order: nexus-two-core.md T3),
/// and with NCF 42 enabled the FCCU leaves NORMAL (P46: ALARM with the alarm IRQ). What this part's FCCU would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Ncf42 {
    pub lockstep: bool,
    /// NCF_E1: NCF 42 moves the FCCU out of NORMAL
    pub enabled: bool,
    /// NCF_TOE1: to ALARM first (FAULT after NCF_TO), not FAULT at once
    pub timeout: bool,
    pub alarm_irq: bool,
    pub nmi: bool,
    /// NCFS_CFG2's field for NCF 42: FAULT's reset reaction (0 none)
    pub reset: u32,
    /// SIU_LOCKSTEP, NCFS_CFG2, NCF_E1, NCF_TOE1, IRQ_ALARM_EN1, NMI_EN1 as read
    pub words: [u32; 6],
}

impl Ncf42 {
    pub fn from_words(w: [u32; 6]) -> Ncf42 {
        Ncf42 { lockstep: w[0] & 1 != 0, reset: w[1] >> 20 & 3, enabled: w[2] & NCF42 != 0, timeout: w[3] & NCF42 != 0, alarm_irq: w[4] & NCF42 != 0, nmi: w[5] & NCF42 != 0, words: w }
    }

    /// Lockstep on and NCF 42 enabled: a Core1 halt takes the FCCU out of NORMAL
    pub fn armed(&self) -> bool {
        self.lockstep && self.enabled
    }

    /// What the FCCU does when NCF 42 sets, in words
    pub fn reaction(&self) -> String {
        if !self.enabled {
            return "none (NCF 42 not enabled: it latches in NCF_S1 only)".into();
        }
        let mut r = vec![if self.timeout { "ALARM, then FAULT after NCF_TO" } else { "FAULT at once" }.to_string()];
        if self.timeout && self.alarm_irq {
            r.push("the alarm interrupt".into());
        }
        if self.nmi {
            r.push("an NMI in FAULT".into());
        }
        if self.reset != 0 {
            r.push(format!("a reset in FAULT (NCFS_CFG2 field {})", self.reset));
        }
        r.join(", ")
    }
}

/// The NCF 42 words, over this core's Nexus (no halt, whatever the core is doing)
pub fn read_ncf42<J: Jtag>(o: &mut Once<J>) -> Result<Ncf42, Error> {
    let mut w = [0u32; 6];
    for (i, a) in [SIU_LOCKSTEP, FCCU_NCFS_CFG2, FCCU_NCF_E1, FCCU_NCF_TOE1, FCCU_IRQ_ALARM_EN1, FCCU_NMI_EN1].into_iter().enumerate() {
        w[i] = o.nexus_read_words(a, 1, crate::e200_nexus::Size::Word)?[0];
    }
    Ok(Ncf42::from_words(w))
}

/// Core1's state (halted or not) and the NCF 42 words read through Core0's Nexus; neither core's state changes
pub fn core1_ncf42<J: Jtag>(j: J) -> Result<(J, bool, Ncf42), Error> {
    let (j, halted) = on_core(j, 1, |o| Ok(o.halted()))?;
    let (j, n) = on_core(j, 0, read_ncf42)?;
    Ok((j, halted, n))
}

#[cfg(test)]
mod ncf42_tests {
    use super::*;

    #[test]
    fn ncf42_words() {
        // stock: lockstep on, NCF 42 not enabled
        let s = Ncf42::from_words([1, 0, 0, 0, 0, 0]);
        assert!(s.lockstep && !s.armed());
        // C's S6 (P46): NCF_E1, NCF_TOE1, IRQ_ALARM_EN1 each 0x400, no reset
        let a = Ncf42::from_words([1, 0, 0x400, 0x400, 0x400, 0]);
        assert!(a.armed());
        assert_eq!(a.reaction(), "ALARM, then FAULT after NCF_TO, the alarm interrupt");
        // NCF 42's field only: NCF 41's (bits 19:18) and 43's (bits 23:22) aren't it
        assert_eq!(Ncf42::from_words([1, 0x00CC_0000, 0x400, 0, 0, 0]).reset, 0);
        assert_eq!(Ncf42::from_words([1, 0x0020_0000, 0x400, 0, 0, 0]).reset, 2);
        // lockstep off: nothing to guard
        assert!(!Ncf42::from_words([0, 0, 0x400, 0, 0, 0]).armed());
        // NCF 43 (bit 11) enabled is not 42
        assert!(!Ncf42::from_words([1, 0, 0x800, 0, 0, 0]).enabled);
    }
}

