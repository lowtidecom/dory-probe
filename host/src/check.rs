//! `dory check`: where a board stands when there is no test for it (dulse-design docs/144 §144.7), from what the
//! probe can find with no chip model. The survey half reads only: the debug port, the core's run state, its fault
//! status, what the part says it is (CPUID, the ROM table's outer PIDR, and on an ST part DBGMCU_IDCODE), and where
//! the firmware spends its time (DWT_PCSR samples, the core left running). The only writes are to debug registers
//! (DEMCR.TRCENA, for the PC samples). Part-specific reads (reset cause, clocks, the pin mux against the board) are
//! `dulsec debug survey`'s, from the model; the one exception is the STM32F42x/43x's option bytes, which this crate
//! already knows for `flash-f4`.
//!
//! The halted half (the pin pull pass, the boundary-scan chain against a BSDL) is the CLI's, from pins.rs and
//! bscan; this module turns everything into findings.

use crate::cortexm::{self, read32, CFSR, DEMCR, DEMCR_TRCENA, DFSR, DHCSR, DWT_PCSR, HFSR, S_HALT};
use crate::dap::{Dap, Error, Transport};
use crate::runctl;
use serde::Serialize;
use std::collections::BTreeMap;

pub const CPUID: u32 = 0xE000_ED00;
pub const DBGMCU_IDCODE: u32 = 0xE004_2000;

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
    /// ST's DBGMCU_IDCODE, read only when the ROM table's designer is ST (0x020)
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub dbgmcu_idcode: Option<u32>,
    pub flash_kb: Option<u32>,
    pub option_bytes: Option<crate::flash_f4::OptionBytes>,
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

/// The STM32F42x/43x (DEV_ID 0x419), the one part whose option bytes this crate decodes
pub const F42X_DEV_ID: u16 = 0x419;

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
    let st = rom_designer == Some(0x020);
    let dbgmcu_idcode = if st { Some(read32(dap, DBGMCU_IDCODE)?) } else { None };
    let f42x = dbgmcu_idcode.is_some_and(|i| (i & 0xFFF) as u16 == F42X_DEV_ID);
    let flash_kb = if f42x { Some(crate::flash_f4::flash_size_kb(dap)?) } else { None };
    let option_bytes = if f42x { Some(crate::flash_f4::option_bytes(dap)?) } else { None };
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
        dbgmcu_idcode,
        flash_kb,
        option_bytes,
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
    if let Some(o) = &s.option_bytes {
        if o.rdp_level != 0 {
            v.push(format!("read-out protection level {} (RDP {:#04x}): the debugger can't read the flash", o.rdp_level, o.rdp));
        }
        if !o.protected.is_empty() {
            v.push(format!("{} on sectors {:?}", if o.sprmod { "PCROP" } else { "write protection" }, o.protected));
        }
    }
    let valid = s.samples - s.samples_invalid;
    if s.samples > 0 && valid == 0 {
        v.push(format!("no PC sample was valid ({} read 0xFFFFFFFF): the core sleeps (WFI/WFE) or is held", s.samples));
    } else if let Some((lo, hi)) = s.pc_span {
        if hi - lo <= 16 {
            let why = if s.faults.is_empty() { "waiting on a flag?" } else { "with the fault status set, most likely the fault handler's loop" };
            v.push(format!("every PC sample is in {lo:#010x}-{hi:#010x}: the firmware is in a tight loop there ({why})"));
        }
        if lo >= 0x1FFF_0000 && hi < 0x2000_0000 {
            v.push("the PC is in the system memory (the boot loader): BOOT0 set, or no valid image in flash".into());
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
        m.mem.insert(DBGMCU_IDCODE, 0x2003_6419);
        m.mem.insert(0x1FFF_7A20, 0x0800_0000);
        m.mem.insert(crate::flash_f4::OPTCR, 0x0FFF_AAED);
        m.mem.insert(crate::flash_f4::OPTCR1, 0x0FFF_0000);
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
        assert_eq!(s.dbgmcu_idcode, Some(0x2003_6419));
        assert_eq!(s.flash_kb, Some(2048));
        assert_eq!(s.option_bytes.as_ref().unwrap().rdp_level, 0);
        assert_eq!(s.samples, 30);
        assert_eq!(s.top_pcs.len(), 3);
        assert_eq!(s.pc_span, Some((0x0800_0200, 0x0800_0204)));
        let f = findings(&s);
        assert!(f.iter().any(|x| x.contains("tight loop")), "{f:?}");
        assert!(!f.iter().any(|x| x.contains("halted") || x.contains("fault")), "{f:?}");
        // TRCENA put back as it was
        assert_eq!(dap.transport.mem.mem.get(&DEMCR).copied().unwrap_or(0) & DEMCR_TRCENA, 0);
    }

    #[test]
    fn a_faulted_core_and_level_1() {
        let mut c = f429_like(vec![0x0800_0200]);
        c.mem.mem.insert(CFSR, (1 << 0) | (1 << 12) | (1 << 17));
        c.mem.mem.insert(HFSR, 1 << 30);
        c.mem.mem.insert(crate::flash_f4::OPTCR, 0x0FFF_55ED);
        let mut dap = Dap::new(c);
        cortexm::halt(&mut dap).unwrap();
        let s = survey(&mut dap, 30).unwrap();
        assert_eq!(s.samples, 0, "no PC samples while halted");
        assert_eq!(s.halted_pc, Some(0x0800_0200));
        let f = findings(&s);
        assert!(f.iter().any(|x| x.contains("IACCVIOL, STKERR, INVSTATE, FORCED")), "{f:?}");
        assert!(f.iter().any(|x| x.contains("level 1")), "{f:?}");
        assert!(!f.iter().any(|x| x.contains("tight loop")), "no samples while halted, so no loop finding: {f:?}");
    }

    #[test]
    fn not_an_st_part_reads_nothing_of_st() {
        let mut c = FakeCore::new(vec![0x100], vec![]);
        c.mem.mem.insert(CPUID, 0x410C_C601);
        crate::romtable::tests::put_ids(&mut c.mem, 0xE00F_F000, 0x4C4 | (0x3B << 12) | (1 << 19) | (4 << 32), 0x1);
        let mut dap = Dap::new(c);
        let s = survey(&mut dap, 0).unwrap();
        assert_eq!(s.core, "Cortex-M0+ r0p1");
        assert!(s.dbgmcu_idcode.is_none() && s.option_bytes.is_none());
        assert!(!dap.transport.mem.log.iter().any(|(a, _)| *a == DBGMCU_IDCODE || *a == crate::flash_f4::OPTCR));
    }

    #[test]
    fn sleeping_core_gives_invalid_samples() {
        let mut c = f429_like(vec![0x0800_0200]);
        c.mem.read_as = Some(Box::new(|a, _| (a == DWT_PCSR).then_some(0xFFFF_FFFF)));
        let s = survey(&mut Dap::new(c), 10).unwrap();
        assert!(findings(&s).iter().any(|x| x.contains("sleeps")));
    }
}
