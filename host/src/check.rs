//! `dory check`: where a board stands when there is no test for it (dulse-design docs/144 §144.7), from what the
//! probe can find with no chip model (owner, 2026-11-30: check stays model-free). The survey half reads only what
//! the core's architecture gives.
//!
//! - A Cortex-M over SWD ([`survey`]): the debug port, the core's run state, its fault status, what the core and the
//!   debug port say they are (CPUID, the ROM table's outer PIDR), and where the firmware spends its time (DWT_PCSR
//!   samples, the core left running). The only writes are to debug registers (DEMCR.TRCENA, for the PC samples).
//! - An e200 over JTAG and the OnCE ([`survey_e200`]): the OnCE status (OSR), the core's identity (PVR, SVR), the
//!   exception state when the core is found halted (MSR, ESR, MCSR, SRR0/1, CSRR0/1, DBSR) and where the firmware
//!   spends its time by PC samples that halt the core for each one (the e200z0h has nothing like DWT_PCSR).
//!
//! Part-specific reads are `dulsec debug survey`'s, from the model: on an STM32 the option bytes (RDP, write
//! protection), the flash size and DBGMCU_IDCODE, and "a PC in 0x1FFFxxxx is ST's boot loader"; on an MPC56xx the BAM
//! against user code, censorship, RGM's reset flags. None of them is read here.
//!
//! The halted half (the pin pull pass, the boundary-scan chain) is the CLI's, through the `dory bs` target adapter;
//! this module turns the surveys into findings.

use crate::cortexm::{self, read32, CFSR, DEMCR, DEMCR_TRCENA, DFSR, DHCSR, DWT_PCSR, HFSR, S_HALT};
use crate::dap::{Dap, Error, Transport};
use crate::e200::{self, osr, Jtag, Once, Osr};
use crate::clock::Instant;
use std::time::Duration;
use crate::runctl;
use serde::Serialize;
use std::collections::BTreeMap;

pub const CPUID: u32 = 0xE000_ED00;

#[derive(Debug, Clone, Serialize)]
pub struct Survey {
    #[serde(serialize_with = "crate::hex::u32")]
    pub dhcsr: u32,
    pub state: Vec<&'static str>,
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub halted_pc: Option<u32>,
    pub dfsr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub cpuid: u32,
    pub core: String,
    #[serde(serialize_with = "crate::hex::u32")]
    pub cfsr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub hfsr: u32,
    pub faults: Vec<&'static str>,
    /// the outer ROM table's designer and part. Not the DEV_ID on an STM32: the F429 (DEV_ID 0x419) reads part
    /// 0x411 (bench, 2026-11-29)
    pub rom_designer: Option<u16>,
    pub rom_part: Option<u16>,
    /// PC samples: how many, how many read as 0xFFFFFFFF (halted, sleeping or no PCSR), and the commonest PCs
    pub samples: usize,
    pub samples_invalid: usize,
    pub top_pcs: Vec<(u32, usize)>,
    /// lowest and highest valid PC sampled
    pub pc_span: Option<(u32, u32)>,
}

/// CPUID's implementer, part and revision in words (Armv7-M §B3.2.3; only ARM's Cortex-M parts named)
pub fn core_name(cpuid: u32) -> String {
    let imp = cpuid >> 24;
    let part = (cpuid >> 4) & 0xFFF;
    let (var, rev) = ((cpuid >> 20) & 0xF, cpuid & 0xF);
    let name = match (imp, part) {
        (0x41, 0xC20) => "Cortex-M0",
        (0x41, 0xC60) => "Cortex-M0+",
        (0x41, 0xC21) => "Cortex-M1",
        (0x41, 0xC23) => "Cortex-M3",
        (0x41, 0xC24) => "Cortex-M4",
        (0x41, 0xC27) => "Cortex-M7",
        (0x41, 0xD20) => "Cortex-M23",
        (0x41, 0xD21) => "Cortex-M33",
        _ => return format!("implementer {imp:#04x} part {part:#05x} r{var}p{rev}"),
    };
    format!("{name} r{var}p{rev}")
}

/// The read-only survey. `pc_samples` reads of DWT_PCSR while the core runs (0 for none).
pub fn survey<T: Transport>(dap: &mut Dap<T>, pc_samples: usize) -> Result<Survey, Error> {
    let dhcsr = read32(dap, DHCSR)?;
    let halted = dhcsr & S_HALT != 0;
    let halted_pc = if halted { Some(cortexm::read_reg(dap, cortexm::REG_PC)?) } else { None };
    let dfsr = read32(dap, DFSR)? & 0x1F;
    let cpuid = read32(dap, CPUID)?;
    let cfsr = read32(dap, CFSR)?;
    let hfsr = read32(dap, HFSR)?;
    let mut faults = cortexm::cfsr_names(cfsr);
    if hfsr & (1 << 30) != 0 {
        faults.push("FORCED (HFSR)");
    }
    if hfsr & (1 << 1) != 0 {
        faults.push("VECTTBL (HFSR)");
    }
    let rom = crate::romtable::read_base(dap, 0).ok().filter(|b| *b & 1 == 1 && *b != 0xFFFF_FFFF);
    let (mut rom_designer, mut rom_part) = (None, None);
    if let Some(b) = rom {
        let c = crate::romtable::identify(dap, 0, b & 0xFFFF_F000, 0);
        if c.error.is_none() {
            rom_designer = Some(c.designer);
            rom_part = Some(c.part);
        }
    }
    // PC samples, the core running: TRCENA on for the DWT, put back after
    let (mut samples_invalid, mut counts) = (0, BTreeMap::<u32, usize>::new());
    if pc_samples > 0 && !halted {
        let demcr = read32(dap, DEMCR)?;
        if demcr & DEMCR_TRCENA == 0 {
            cortexm::write32(dap, DEMCR, demcr | DEMCR_TRCENA)?;
        }
        for _ in 0..pc_samples {
            let pc = read32(dap, DWT_PCSR)?;
            if pc == 0xFFFF_FFFF {
                samples_invalid += 1;
            } else {
                *counts.entry(pc).or_default() += 1;
            }
        }
        if demcr & DEMCR_TRCENA == 0 {
            cortexm::write32(dap, DEMCR, demcr)?;
        }
    }
    let pc_span = counts.keys().next().map(|lo| (*lo, *counts.keys().last().unwrap()));
    let mut top: Vec<(u32, usize)> = counts.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    top.truncate(5);
    Ok(Survey {
        dhcsr,
        state: runctl::core_state(dhcsr),
        halted_pc,
        dfsr,
        cpuid,
        core: core_name(cpuid),
        cfsr,
        hfsr,
        faults,
        rom_designer,
        rom_part,
        samples: if halted { 0 } else { pc_samples },
        samples_invalid,
        top_pcs: top,
        pc_span,
    })
}

/// What the survey says, in sentences: the ones worth acting on first
pub fn findings(s: &Survey) -> Vec<String> {
    let mut v = vec![];
    if s.dhcsr & runctl::S_LOCKUP != 0 {
        v.push("the core is locked up (S_LOCKUP): a fault inside a fault handler, or a vector table it can't use".into());
    }
    if !s.faults.is_empty() {
        v.push(format!("fault status set: {} (CFSR {:#010x}, HFSR {:#010x}; read, not cleared)", s.faults.join(", "), s.cfsr, s.hfsr));
    }
    if let Some(pc) = s.halted_pc {
        let why = runctl::dfsr_names(s.dfsr);
        v.push(format!("the core is halted at {pc:#010x}{}", if why.is_empty() { String::new() } else { format!(" ({})", why.join(", ")) }));
    }
    let valid = s.samples - s.samples_invalid;
    if s.samples > 0 && valid == 0 {
        v.push(format!("no PC sample was valid ({} read 0xFFFFFFFF): the core sleeps (WFI/WFE) or is held", s.samples));
    } else if let Some((lo, hi)) = s.pc_span {
        if hi - lo <= 16 {
            let why = if s.faults.is_empty() { "waiting on a flag?" } else { "with the fault status set, most likely the fault handler's loop" };
            v.push(format!("every PC sample is in {lo:#010x}-{hi:#010x}: the firmware is in a tight loop there ({why})"));
        }
    }
    v
}

// ------------------------------------------------------------------ e200 (OnCE)

/// The e200 core's architected exception state, read only when the core was found halted
#[derive(Debug, Clone, Serialize)]
pub struct E200Exceptions {
    #[serde(serialize_with = "crate::hex::u32")]
    pub msr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub srr0: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub srr1: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub csrr0: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub csrr1: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub esr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub mcsr: u32,
    pub esr_bits: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct E200Survey {
    /// The JTAGC's IDCODE, from the chain scan
    #[serde(serialize_with = "crate::hex::u32")]
    pub idcode: u32,
    /// The OnCE status register as found, and its bits by name
    pub osr: u16,
    pub osr_bits: Vec<&'static str>,
    pub state: &'static str,
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub pvr: Option<u32>,
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub svr: Option<u32>,
    /// Found halted in debug mode: the PC (None after a reset into debug: not valid yet) and DBSR
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub halted_pc: Option<u32>,
    pub halted_pc_invalid: bool,
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub dbsr: Option<u32>,
    pub dbsr_bits: Vec<&'static str>,
    pub exceptions: Option<E200Exceptions>,
    /// The exception vectors' base (IVPR[0:15]): read while found halted, or in the first sample's halt
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub ivpr: Option<u32>,
    /// PC samples, each by halting the core, and the commonest PCs
    pub samples: usize,
    pub top_pcs: Vec<(u32, usize)>,
    pub pc_span: Option<(u32, u32)>,
    /// The time the core was held halted for the samples, all told
    pub halted_ms: f64,
}

fn e200_state(o: Osr) -> &'static str {
    if o.0 & osr::CHKSTOP != 0 {
        "checkstop"
    } else if o.0 & osr::RESET != 0 {
        "held in reset"
    } else if o.debug() {
        "halted (debug mode)"
    } else if o.0 & osr::HALT != 0 {
        "halted (waiting: a wait instruction or a low-power request)"
    } else if o.0 & osr::STOP != 0 {
        "stopped (low-power stop)"
    } else {
        "running"
    }
}

/// The e200 survey (`dory check` stage 2 on an e200 chain), from the core and OnCE architecture only.
///
/// - Found halted in debug mode: DBSR (why), then PVR, SVR, IVPR and the exception registers (MSR, ESR, MCSR,
///   SRR0/1, CSRR0/1); the core left halted (parked).
/// - Running (or waiting): `pc_samples` PC samples, each by halting the core and resuming it, `gap` apart; PVR, SVR
///   and IVPR read in the first one's halt. The core is left running. The exception registers aren't read from a
///   running core: they would hold it halted longer, and a running core's are history.
/// - Checkstop, or held in reset: nothing is halted.
pub fn survey_e200<J: Jtag>(o: &mut Once<J>, idcode: u32, pc_samples: usize, gap: Duration) -> Result<E200Survey, Error> {
    let found = o.status()?;
    let mut s = E200Survey {
        idcode,
        osr: found.0,
        osr_bits: found.names(),
        state: e200_state(found),
        pvr: None,
        svr: None,
        halted_pc: None,
        halted_pc_invalid: false,
        dbsr: None,
        dbsr_bits: vec![],
        exceptions: None,
        ivpr: None,
        samples: 0,
        top_pcs: vec![],
        pc_span: None,
        halted_ms: 0.0,
    };
    if found.0 & (osr::CHKSTOP | osr::RESET) != 0 {
        return Ok(s);
    }
    if found.debug() {
        // DBSR first: why it stopped, before this session's own debug set-up
        let dbsr = o.read32(e200::rs::DBSR)?;
        s.dbsr = Some(dbsr);
        s.dbsr_bits = e200::dbsr::names(dbsr);
        let e = o.halt()?;
        s.halted_pc_invalid = e.ctl & e200::ctl::PCINV != 0;
        s.halted_pc = (!s.halted_pc_invalid).then_some(e.pc);
        let r = (|| -> Result<(), Error> {
            s.pvr = Some(o.read_spr(e200::spr::PVR)?);
            s.svr = Some(o.read_spr(e200::spr::SVR)?);
            s.ivpr = Some(o.read_spr(e200::spr::IVPR)? & 0xFFFF_0000);
            let esr = o.read_spr(e200::spr::ESR)?;
            s.exceptions = Some(E200Exceptions {
                msr: e.msr,
                srr0: o.read_spr(e200::spr::SRR0)?,
                srr1: o.read_spr(e200::spr::SRR1)?,
                csrr0: o.read_spr(e200::spr::CSRR0)?,
                csrr1: o.read_spr(e200::spr::CSRR1)?,
                esr,
                mcsr: o.read_spr(e200::spr::MCSR)?,
                esr_bits: crate::e200_debug::ESR.iter().filter(|(b, _)| esr & b != 0).map(|(_, n)| *n).collect(),
            });
            Ok(())
        })();
        // left halted, as found: the clobbered GPRs and the entry image put back
        let p = o.park();
        r?;
        p?;
        return Ok(s);
    }
    let mut counts = BTreeMap::<u32, usize>::new();
    let mut held = Duration::ZERO;
    for i in 0..pc_samples {
        let t = Instant::now();
        let e = o.halt()?;
        let r = (|| -> Result<(), Error> {
            if i == 0 {
                s.pvr = Some(o.read_spr(e200::spr::PVR)?);
                s.svr = Some(o.read_spr(e200::spr::SVR)?);
                s.ivpr = Some(o.read_spr(e200::spr::IVPR)? & 0xFFFF_0000);
            }
            Ok(())
        })();
        let back = o.resume();
        held += t.elapsed();
        r?;
        back?;
        *counts.entry(e.pc).or_default() += 1;
        s.samples += 1;
        crate::clock::sleep(gap);
    }
    s.pc_span = counts.keys().next().map(|lo| (*lo, *counts.keys().last().unwrap()));
    let mut top: Vec<(u32, usize)> = counts.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    top.truncate(5);
    s.top_pcs = top;
    s.halted_ms = held.as_secs_f64() * 1e3;
    Ok(s)
}

/// What the e200 survey says, in sentences
pub fn findings_e200(s: &E200Survey) -> Vec<String> {
    let mut v = vec![];
    match s.state {
        "checkstop" => v.push("the core is in checkstop (a machine check it couldn't take): only a reset gets it out".into()),
        "held in reset" => v.push("the core is held in reset (OSR RESET): nRESET low, or a reset source holding it".into()),
        "halted (debug mode)" => match s.halted_pc {
            Some(pc) => v.push(format!("the core is halted in debug mode at {pc:#010x}{}", if s.dbsr_bits.is_empty() { String::new() } else { format!(" ({})", s.dbsr_bits.join(", ")) })),
            None => v.push("the core is halted in debug mode before its first instruction (reset into debug: the PC isn't valid yet)".into()),
        },
        _ => {}
    }
    if let Some(x) = &s.exceptions {
        if x.esr != 0 {
            let bits = if x.esr_bits.is_empty() { "bits this tool doesn't name".to_string() } else { x.esr_bits.join(", ") };
            v.push(format!("ESR {:#010x}: {bits} (an exception was taken; read, not cleared; SRR0 {:#010x})", x.esr, x.srr0));
        }
        if x.mcsr != 0 {
            v.push(format!("MCSR {:#010x}: a machine check was taken (read, not cleared; CSRR0 {:#010x})", x.mcsr, x.csrr0));
        }
    }
    if let Some((lo, hi)) = s.pc_span {
        if lo == hi {
            v.push(format!("every PC sample ({}) is {lo:#010x}: the core sits on one instruction (a branch to itself?)", s.samples));
        } else if hi - lo <= 16 {
            v.push(format!("every PC sample is in {lo:#010x}-{hi:#010x}: the firmware is in a tight loop there (waiting on a flag?)"));
        }
        if let Some(ivpr) = s.ivpr {
            if lo >= ivpr && hi < ivpr + 0x100 {
                v.push(format!("every PC sample is in the exception vectors (IVPR {ivpr:#010x} + 0x00-0xFF): the core keeps taking an exception, or spins in a vector"));
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_core::FakeCore;

    fn f429_like(path: Vec<u32>) -> FakeCore {
        let mut c = FakeCore::new(path, vec![]);
        let m = &mut c.mem;
        m.mem.insert(CPUID, 0x410F_C241);
        // the outer ROM table: ST's, part 0x411 as the bench's F429 reads it
        crate::romtable::tests::put_ids(m, 0xE00F_F000, 0x0_0000_0411 | (0x20 << 12) | (1 << 19), 0x1);
        c
    }

    fn pcsr_follows_path(c: &mut FakeCore) {
        let path = c.path.clone();
        let mut i = 0;
        c.mem.read_as = Some(Box::new(move |a, _| {
            (a == DWT_PCSR).then(|| {
                i += 1;
                path[i % path.len()]
            })
        }));
    }

    #[test]
    fn a_running_f429_in_a_tight_loop() {
        let mut c = f429_like(vec![0x0800_0200, 0x0800_0202, 0x0800_0204]);
        pcsr_follows_path(&mut c);
        let mut dap = Dap::new(c);
        let s = survey(&mut dap, 30).unwrap();
        assert_eq!(s.core, "Cortex-M4 r0p1");
        assert_eq!((s.rom_designer, s.rom_part), (Some(0x020), Some(0x411)));
        assert_eq!(s.samples, 30);
        assert_eq!(s.top_pcs.len(), 3);
        assert_eq!(s.pc_span, Some((0x0800_0200, 0x0800_0204)));
        // an ST part (designer 0x020), and still nothing of ST's read: DBGMCU_IDCODE, flash size, option bytes
        assert!(!dap.transport.mem.log.iter().any(|(a, _)| [0xE004_2000, 0x1FFF_7A22, 0x1FFF_7A20, crate::flash_f4::OPTCR, crate::flash_f4::OPTCR1].contains(a)));
        let f = findings(&s);
        assert!(f.iter().any(|x| x.contains("tight loop")), "{f:?}");
        assert!(!f.iter().any(|x| x.contains("halted") || x.contains("fault")), "{f:?}");
        // TRCENA put back as it was
        assert_eq!(dap.transport.mem.mem.get(&DEMCR).copied().unwrap_or(0) & DEMCR_TRCENA, 0);
    }

    #[test]
    fn a_faulted_core() {
        let mut c = f429_like(vec![0x0800_0200]);
        c.mem.mem.insert(CFSR, (1 << 0) | (1 << 12) | (1 << 17));
        c.mem.mem.insert(HFSR, 1 << 30);
        let mut dap = Dap::new(c);
        cortexm::halt(&mut dap).unwrap();
        let s = survey(&mut dap, 30).unwrap();
        assert_eq!(s.samples, 0, "no PC samples while halted");
        assert_eq!(s.halted_pc, Some(0x0800_0200));
        let f = findings(&s);
        assert!(f.iter().any(|x| x.contains("IACCVIOL, STKERR, INVSTATE, FORCED")), "{f:?}");
        assert!(!f.iter().any(|x| x.contains("tight loop")), "no samples while halted, so no loop finding: {f:?}");
    }

    #[test]
    fn no_part_specific_reads() {
        let mut c = FakeCore::new(vec![0x100], vec![]);
        c.mem.mem.insert(CPUID, 0x410C_C601);
        crate::romtable::tests::put_ids(&mut c.mem, 0xE00F_F000, 0x4C4 | (0x3B << 12) | (1 << 19) | (4 << 32), 0x1);
        let mut dap = Dap::new(c);
        let s = survey(&mut dap, 0).unwrap();
        assert_eq!(s.core, "Cortex-M0+ r0p1");
        // DBGMCU_IDCODE, the F4's flash size and option bytes: none of them read (owner, 2026-11-30)
        assert!(!dap.transport.mem.log.iter().any(|(a, _)| [0xE004_2000, 0x1FFF_7A22, 0x1FFF_7A20, crate::flash_f4::OPTCR, crate::flash_f4::OPTCR1].contains(a)));
    }

    #[test]
    fn sleeping_core_gives_invalid_samples() {
        let mut c = f429_like(vec![0x0800_0200]);
        c.mem.read_as = Some(Box::new(|a, _| (a == DWT_PCSR).then_some(0xFFFF_FFFF)));
        let s = survey(&mut Dap::new(c), 10).unwrap();
        assert!(findings(&s).iter().any(|x| x.contains("sleeps")));
    }

    // ---- e200 (fake_e200.rs: a core that spins at 0x3000 when running)

    fn e200_session(f: crate::fake_e200::FakeE200) -> Once<Dap<crate::fake_e200::FakeE200>> {
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        Once::attach(d, false).unwrap()
    }

    #[test]
    fn e200_running_is_sampled_and_left_running() {
        let mut f = crate::fake_e200::FakeE200::new();
        f.sprs.insert(e200::spr::IVPR, 0x0000_3000);
        let mut o = e200_session(f);
        let s = survey_e200(&mut o, 0x06A4_401D, 8, Duration::ZERO).unwrap();
        assert_eq!(s.state, "running");
        assert_eq!((s.samples, s.pvr, s.ivpr), (8, Some(crate::fake_e200::PVR), Some(0x0000_0000)));
        assert_eq!(s.pc_span, Some((0x3000, 0x3000)));
        assert!(s.exceptions.is_none(), "no exception registers read from a running core");
        let f = findings_e200(&s);
        assert!(f.iter().any(|x| x.contains("every PC sample (8) is 0x00003000")), "{f:?}");
        // IVPR keeps its upper half only: 0x00000000, so 0x3000 is not in the vectors (0x00-0xFF)
        assert!(!f.iter().any(|x| x.contains("exception vectors")), "{f:?}");
        // left as found: running, the session not halted
        assert!(!o.halted());
        assert!(o.j.transport.running());
    }

    #[test]
    fn e200_vectors_by_ivpr() {
        let s = E200Survey {
            idcode: 0,
            osr: 0x201,
            osr_bits: vec![],
            state: "running",
            pvr: None,
            svr: None,
            halted_pc: None,
            halted_pc_invalid: false,
            dbsr: None,
            dbsr_bits: vec![],
            exceptions: None,
            ivpr: Some(0x0001_0000),
            samples: 4,
            top_pcs: vec![],
            pc_span: Some((0x0001_0060, 0x0001_0064)),
            halted_ms: 0.0,
        };
        let f = findings_e200(&s);
        assert!(f.iter().any(|x| x.contains("exception vectors (IVPR 0x00010000")), "{f:?}");
        assert!(f.iter().any(|x| x.contains("tight loop")), "{f:?}");
    }

    #[test]
    fn e200_found_halted_reads_the_exception_state_and_stays_halted() {
        let mut f = crate::fake_e200::FakeE200::new();
        f.sprs.insert(e200::spr::ESR, 0x0800_0000);
        f.sprs.insert(e200::spr::SRR0, 0x0000_1234);
        let mut o = e200_session(f);
        o.halt().unwrap();
        o.park().unwrap();
        let mut o = Once::attach(o.release().unwrap(), false).unwrap();
        let s = survey_e200(&mut o, 0x06A4_401D, 8, Duration::ZERO).unwrap();
        assert_eq!(s.state, "halted (debug mode)");
        assert_eq!((s.halted_pc, s.samples), (Some(0x3000), 0));
        let x = s.exceptions.as_ref().unwrap();
        assert_eq!((x.esr, x.srr0), (0x0800_0000, 0x1234));
        let f = findings_e200(&s);
        assert!(f.iter().any(|x| x.contains("halted in debug mode at 0x00003000")), "{f:?}");
        assert!(f.iter().any(|x| x.contains("PIL (illegal instruction)")), "{f:?}");
        assert!(o.halted() && !o.j.transport.running(), "left halted, as found");
    }

    #[test]
    fn e200_in_reset_is_not_halted() {
        let mut f = crate::fake_e200::FakeE200::new();
        f.in_reset = true;
        let mut o = e200_session(f);
        let s = survey_e200(&mut o, 0x06A4_401D, 8, Duration::ZERO).unwrap();
        assert_eq!((s.state, s.samples, s.pvr), ("held in reset", 0, None));
        assert!(findings_e200(&s).iter().any(|x| x.contains("held in reset")));
    }
}
