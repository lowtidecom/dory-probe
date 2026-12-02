//! Cortex-M debug through AP 0 (a MEM-AP) with plain CMSIS-DAP transfers: memory words, halt and resume, core
//! registers, and loading an image into RAM and running it. The register addresses are the Armv7-M debug ones
//! (ARM DDI 0403E §C1: DHCSR, DCRSR, DCRDR, DEMCR at 0xE000EDF0-0xE000EDFC; DFSR 0xE000ED30) and the SCB fault
//! registers (§B3.2: CFSR 0xE000ED28, HFSR 0xE000ED2C, MMFAR 0xE000ED34, BFAR 0xE000ED38, VTOR 0xE000ED08).
//! This is the host's slow path, one USB round trip per packet; the engine scripts (engine.rs) are the fast one.

use crate::adi::DP_SELECT;
use crate::dap::{Access, Dap, Error, Transport};
use crate::engine::{CSW_WORD, CSW_WORD_INC};

pub const DHCSR: u32 = 0xE000_EDF0;
pub const DCRSR: u32 = 0xE000_EDF4;
pub const DCRDR: u32 = 0xE000_EDF8;
pub const DEMCR: u32 = 0xE000_EDFC;
pub const DFSR: u32 = 0xE000_ED30;
pub const CFSR: u32 = 0xE000_ED28;
pub const HFSR: u32 = 0xE000_ED2C;
pub const MMFAR: u32 = 0xE000_ED34;
pub const BFAR: u32 = 0xE000_ED38;
pub const VTOR: u32 = 0xE000_ED08;
pub const AIRCR: u32 = 0xE000_ED0C;
pub const DWT_CTRL: u32 = 0xE000_1000;
pub const DWT_PCSR: u32 = 0xE000_101C;
/// DWT comparator n: COMP at 0xE0001020 + 16n, MASK +4, FUNCTION +8
pub fn dwt_comp(n: u32) -> u32 {
    0xE000_1020 + 16 * n
}

pub const DBGKEY: u32 = 0xA05F_0000;
pub const C_DEBUGEN: u32 = 1 << 0;
pub const C_HALT: u32 = 1 << 1;
pub const C_MASKINTS: u32 = 1 << 3;
pub const S_REGRDY: u32 = 1 << 16;
pub const S_HALT: u32 = 1 << 17;
/// DHCSR: the core has been reset since DHCSR was last read (reading clears it)
pub const S_RESET_ST: u32 = 1 << 25;

pub const DEMCR_TRCENA: u32 = 1 << 24;
pub const VC_HARDERR: u32 = 1 << 10;
pub const VC_CORERESET: u32 = 1 << 0;

/// Core register numbers for DCRSR.REGSEL: r0-r12, sp 13, lr 14, pc (DebugReturnAddress) 15, xPSR 16
pub const REG_SP: u16 = 13;
pub const REG_LR: u16 = 14;
pub const REG_PC: u16 = 15;
pub const REG_XPSR: u16 = 16;

pub fn read32<T: Transport>(dap: &mut Dap<T>, addr: u32) -> Result<u32, Error> {
    Ok(dap.transfer(&[Access::DpWrite(DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD), Access::ApWrite(0x4, addr), Access::ApRead(0xC)])?[0])
}

pub fn write32<T: Transport>(dap: &mut Dap<T>, addr: u32, v: u32) -> Result<(), Error> {
    dap.transfer(&[Access::DpWrite(DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD), Access::ApWrite(0x4, addr), Access::ApWrite(0xC, v)])?;
    Ok(())
}

/// Write words from `addr` (word aligned), TAR set again at each 1 KB boundary; 11 words a packet
pub fn write_words<T: Transport>(dap: &mut Dap<T>, addr: u32, words: &[u32]) -> Result<(), Error> {
    dap.transfer(&[Access::DpWrite(DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD_INC)])?;
    let mut i = 0;
    while i < words.len() {
        let a = addr + 4 * i as u32;
        let to_wrap = ((0x400 - (a & 0x3FF)) / 4) as usize;
        let n = to_wrap.min(words.len() - i).min(11);
        let mut acc = vec![Access::ApWrite(0x4, a)];
        acc.extend(words[i..i + n].iter().map(|w| Access::ApWrite(0xC, *w)));
        dap.transfer(&acc)?;
        i += n;
    }
    Ok(())
}

pub fn read_words<T: Transport>(dap: &mut Dap<T>, addr: u32, n: usize) -> Result<Vec<u32>, Error> {
    dap.transfer(&[Access::DpWrite(DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD_INC)])?;
    let mut out = vec![];
    while out.len() < n {
        let a = addr + 4 * out.len() as u32;
        let to_wrap = ((0x400 - (a & 0x3FF)) / 4) as usize;
        let k = to_wrap.min(n - out.len()).min(12);
        let mut acc = vec![Access::ApWrite(0x4, a)];
        acc.extend((0..k).map(|_| Access::ApRead(0xC)));
        out.extend(dap.transfer(&acc)?);
    }
    Ok(out)
}

pub fn halt<T: Transport>(dap: &mut Dap<T>) -> Result<(), Error> {
    write32(dap, DHCSR, DBGKEY | C_HALT | C_DEBUGEN)?;
    for _ in 0..100 {
        if read32(dap, DHCSR)? & S_HALT != 0 {
            return Ok(());
        }
    }
    Err(Error::Transport("the core did not halt".into()))
}

pub fn resume<T: Transport>(dap: &mut Dap<T>) -> Result<(), Error> {
    write32(dap, DHCSR, DBGKEY | C_DEBUGEN)
}

pub fn read_reg<T: Transport>(dap: &mut Dap<T>, reg: u16) -> Result<u32, Error> {
    write32(dap, DCRSR, reg as u32)?;
    for _ in 0..100 {
        if read32(dap, DHCSR)? & S_REGRDY != 0 {
            return read32(dap, DCRDR);
        }
    }
    Err(Error::Transport(format!("register {reg}: S_REGRDY never set (is the core halted?)")))
}

pub fn write_reg<T: Transport>(dap: &mut Dap<T>, reg: u16, v: u32) -> Result<(), Error> {
    write32(dap, DCRDR, v)?;
    write32(dap, DCRSR, (1 << 16) | reg as u32)?;
    for _ in 0..100 {
        if read32(dap, DHCSR)? & S_REGRDY != 0 {
            return Ok(());
        }
    }
    Err(Error::Transport(format!("register {reg}: S_REGRDY never set (is the core halted?)")))
}

/// Halt, copy `image` (a vector table first) to `addr` in RAM, point VTOR at it, set SP and PC from its first
/// two words, and run it. The interrupt and fault state of whatever ran before is left as it was, so a test
/// image starts from a core reset (`reset_halt`) when that matters.
pub fn load_and_run<T: Transport>(dap: &mut Dap<T>, addr: u32, image: &[u8]) -> Result<(), Error> {
    halt(dap)?;
    let mut words: Vec<u32> = image.chunks(4).map(|c| {
        let mut b = [0u8; 4];
        b[..c.len()].copy_from_slice(c);
        u32::from_le_bytes(b)
    }).collect();
    if words.len() < 2 {
        return Err(Error::Transport("image shorter than a vector table".into()));
    }
    write_words(dap, addr, &words)?;
    let back = read_words(dap, addr, words.len())?;
    if back != words {
        return Err(Error::Transport("the image read back differs from what was written".into()));
    }
    write32(dap, VTOR, addr)?;
    write_reg(dap, REG_SP, words[0])?;
    write_reg(dap, REG_PC, words[1] & !1)?;
    write_reg(dap, REG_XPSR, 1 << 24)?; // Thumb
    words.clear();
    resume(dap)
}

/// Reset the core and its peripherals (SYSRESETREQ) with the vector catch set, so it stops at the reset vector
pub fn reset_halt<T: Transport>(dap: &mut Dap<T>) -> Result<(), Error> {
    write32(dap, DHCSR, DBGKEY | C_HALT | C_DEBUGEN)?;
    let demcr = read32(dap, DEMCR)?;
    write32(dap, DEMCR, demcr | VC_CORERESET)?;
    write32(dap, AIRCR, 0x05FA_0004)?;
    crate::clock::sleep(std::time::Duration::from_millis(20));
    // the debug domain survives a system reset; the sticky errors and power-up may not
    let _ = crate::adi::scan_swd(dap);
    for _ in 0..100 {
        if read32(dap, DHCSR)? & S_HALT != 0 {
            write32(dap, DEMCR, demcr & !VC_CORERESET)?;
            return Ok(());
        }
    }
    Err(Error::Timeout("no halt after the reset".into()))
}

/// CFSR's set bits by name (ARM DDI 0403E §B3.2.15)
pub fn cfsr_names(cfsr: u32) -> Vec<&'static str> {
    const NAMES: [(u32, &str); 15] = [
        (0, "IACCVIOL"), (1, "DACCVIOL"), (3, "MUNSTKERR"), (4, "MSTKERR"), (5, "MLSPERR"), (7, "MMARVALID"),
        (8, "IBUSERR"), (9, "PRECISERR"), (10, "IMPRECISERR"), (11, "UNSTKERR"), (12, "STKERR"), (15, "BFARVALID"),
        (16, "UNDEFINSTR"), (17, "INVSTATE"), (24, "UNALIGNED"),
    ];
    let mut v: Vec<&str> = NAMES.iter().filter(|(b, _)| cfsr & (1 << b) != 0).map(|(_, n)| *n).collect();
    if cfsr & (1 << 18) != 0 {
        v.push("INVPC");
    }
    if cfsr & (1 << 19) != 0 {
        v.push("NOCP");
    }
    if cfsr & (1 << 25) != 0 {
        v.push("DIVBYZERO");
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cfsr_decodes() {
        assert_eq!(cfsr_names(1 << 16), ["UNDEFINSTR"]);
        assert_eq!(cfsr_names((1 << 9) | (1 << 15)), ["PRECISERR", "BFARVALID"]);
        assert!(cfsr_names(0).is_empty());
    }
}
