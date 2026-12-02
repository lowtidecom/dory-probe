//! RAM stubs (dulse-design docs/144 §144.6): a placed image from `dulsec debug stub` loaded into target RAM, and its
//! exports called with the core otherwise halted. A call is the one flash.rs makes of a flash routine: r0-r3 the
//! arguments, SP the image's stack top, LR the image's breakpoint, PC the entry; resume, wait for the halt, and the
//! result is r0. A halt anywhere but the breakpoint (a fault, the stub's own `fault` path) is reported with the PC.

use crate::cortexm::*;
use crate::dap::{Dap, Error, Transport};
use serde::Deserialize;
use std::collections::BTreeMap;
use crate::clock::Instant;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub struct Func {
    #[serde(with = "crate::pins::hexs")]
    pub addr: u32,
    #[serde(default)]
    pub requires: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Image {
    #[serde(default)]
    pub part: String,
    #[serde(with = "crate::pins::hexs")]
    pub load: u32,
    pub bytes: String,
    #[serde(with = "crate::pins::hexs")]
    pub zero_from: u32,
    pub zero_len: u32,
    #[serde(with = "crate::pins::hexs")]
    pub stop: u32,
    #[serde(with = "crate::pins::hexs")]
    pub stack_top: u32,
    pub functions: BTreeMap<String, Func>,
}

impl Image {
    /// The image's bytes, in memory order
    pub fn bytes_vec(&self) -> Result<Vec<u8>, Error> {
        let b: Result<Vec<u8>, _> = (0..self.bytes.len() / 2).map(|i| u8::from_str_radix(&self.bytes[2 * i..2 * i + 2], 16)).collect();
        b.map_err(|_| Error::Transport("the stub's bytes aren't hex".into()))
    }

    fn words(&self) -> Result<Vec<u32>, Error> {
        let b = self.bytes_vec()?;
        Ok(b.chunks(4).map(|c| {
            let mut w = [0u8; 4];
            w[..c.len()].copy_from_slice(c);
            u32::from_le_bytes(w)
        }).collect())
    }
}

/// Write the image and zero its uninitialised data; the core must be halted
pub fn load<T: Transport>(dap: &mut Dap<T>, img: &Image) -> Result<(), Error> {
    let w = img.words()?;
    write_words(dap, img.load, &w)?;
    if read_words(dap, img.load, w.len())? != w {
        return Err(Error::Transport(format!("the stub didn't read back at {:#010x}", img.load)));
    }
    write_words(dap, img.zero_from, &vec![0; img.zero_len.div_ceil(4) as usize])?;
    Ok(())
}

/// Call `name` with up to four arguments; r0 after
pub fn call<T: Transport>(dap: &mut Dap<T>, img: &Image, name: &str, args: &[u32], timeout: Duration) -> Result<u32, Error> {
    let f = img.functions.get(name).ok_or_else(|| Error::Transport(format!("the stub has no {name} (it has {})", img.functions.keys().cloned().collect::<Vec<_>>().join(", "))))?;
    if args.len() > 4 {
        return Err(Error::Transport("at most four arguments (r0-r3)".into()));
    }
    for (i, a) in args.iter().enumerate() {
        write_reg(dap, i as u16, *a)?;
    }
    write_reg(dap, REG_SP, img.stack_top & !7)?;
    write_reg(dap, REG_LR, img.stop | 1)?;
    write_reg(dap, REG_PC, f.addr & !1)?;
    write_reg(dap, REG_XPSR, 1 << 24)?;
    write32(dap, DFSR, 0x1F)?;
    resume(dap)?;
    let t = Instant::now();
    while read32(dap, DHCSR)? & S_HALT == 0 {
        if t.elapsed() > timeout {
            halt(dap)?;
            let pc = read_reg(dap, REG_PC)?;
            return Err(Error::Timeout(format!("{name} didn't return in {timeout:?}; halted at pc {pc:#010x}")));
        }
    }
    let pc = read_reg(dap, REG_PC)?;
    if pc & !1 != img.stop {
        let cfsr = read32(dap, CFSR)?;
        return Err(Error::Transport(format!("{name} stopped at pc {pc:#010x}, not at its return (CFSR {cfsr:#010x} {})", cfsr_names(cfsr).join(" "))));
    }
    read_reg(dap, 0)
}
