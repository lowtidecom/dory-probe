//! Dory's lock (dulse-design docs/148 §148.4): the level the probe's firmware enforces, and a part's dangerous
//! list. The firmware side is `firmware/src/dory_lock.c` and `dory_lock_filter.h`; this is the LOCK op (0x0B on
//! Dory's interface) and the lists.
//!
//! Built: `debug` and `full`. `inspect` and `pintest` are refused by the firmware as not built yet. Raising a level
//! needs somebody to press the probe's BOOTSEL button within 10 s; lowering doesn't.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Inspect = 0,
    Pintest = 1,
    Debug = 2,
    Full = 3,
}

impl Level {
    pub fn parse(s: &str) -> Option<Level> {
        Some(match s {
            "inspect" => Level::Inspect,
            "pintest" => Level::Pintest,
            "debug" => Level::Debug,
            "full" => Level::Full,
            _ => return None,
        })
    }
    pub fn from_u8(v: u8) -> Option<Level> {
        Some(match v {
            0 => Level::Inspect,
            1 => Level::Pintest,
            2 => Level::Debug,
            3 => Level::Full,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Level::Inspect => "inspect",
            Level::Pintest => "pintest",
            Level::Debug => "debug",
            Level::Full => "full",
        }
    }
}

/// One entry of a dangerous list: a register or a memory range the probe refuses writes to below `full`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Range {
    pub base: u32,
    pub size: u32,
    pub what: &'static str,
}

/// A part's dangerous list as the probe stores it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    pub name: String,
    pub dpidr: u32,
    /// APs 0-7 that are MEM-APs; writes to any other AP are refused
    pub mem_ap_mask: u8,
    /// raw DAP_JTAG_Sequence allowed below full (false on a part whose Arm JTAG-DP raw scans would reach)
    pub jtag_raw_ok: bool,
    /// the JTAG chain DAP_JTAG_Configure has to match (IR lengths, nearest TDO first, at most 6); empty: any
    pub jtag_ir: Vec<u8>,
    /// the MEM-AP's auto-increment wrap, log2 bytes (0: the 1 KB ADIv5 guarantees)
    pub wrap_log2: u8,
    pub ranges: Vec<Range>,
}

pub const MAX_RANGES: usize = 24;

impl List {
    /// The STM32F42x/F43x list, written by hand for docs/148 step L1 (part files come with docs/147). Addresses:
    /// FLASH_OPTKEYR, OPTCR, OPTCR1 from ST's SVD (STM32F429.svd, FLASH at 0x40023C00, offsets 0x08, 0x14, 0x18);
    /// the OTP area and both banks' option bytes from RM0090 rev 22 §3.4 Table 6 (the F42x/F43x 2 MB dual bank:
    /// 0x1FFF7800-0x1FFF7A0F, 0x1FFFC000-0x1FFFC00F, 0x1FFEC000-0x1FFEC00F; Tables 8-9 give the same).
    pub fn stm32f42x() -> List {
        List {
            name: "stm32f42x".into(),
            dpidr: 0x2BA0_1477,
            mem_ap_mask: 1,
            jtag_raw_ok: false,
            jtag_ir: vec![4, 5],
            // the Cortex-M4's AHB-AP wraps TAR's auto-increment at 4 KB (pyOCD's ap.py AP_4K_WRAP for it; its
            // flash loader writes 1 KB runs that cross a 1 KB boundary)
            wrap_log2: 12,
            ranges: vec![
                Range { base: 0x4002_3C08, size: 4, what: "FLASH_OPTKEYR (unlocks the option bytes)" },
                Range { base: 0x4002_3C14, size: 4, what: "FLASH_OPTCR (RDP level, write protection, BOR)" },
                Range { base: 0x4002_3C18, size: 4, what: "FLASH_OPTCR1 (bank 2 write protection)" },
                Range { base: 0x1FFF_7800, size: 0x210, what: "OTP area and its lock bytes: programmed once" },
                Range { base: 0x1FFF_C000, size: 16, what: "option bytes, bank 1" },
                Range { base: 0x1FFE_C000, size: 16, what: "option bytes, bank 2" },
            ],
        }
    }

    pub fn by_name(name: &str) -> Option<List> {
        match name {
            "stm32f42x" | "f429" => Some(List::stm32f42x()),
            _ => None,
        }
    }

    /// The blob the LOCK op takes (firmware dory_lock_filter.h lock_parse)
    pub fn encode(&self) -> Vec<u8> {
        let mut b = vec![1u8, self.mem_ap_mask, self.jtag_raw_ok as u8, self.jtag_ir.len() as u8];
        let mut ir = [0u8; 6];
        let k = self.jtag_ir.len().min(6);
        ir[..k].copy_from_slice(&self.jtag_ir[..k]);
        b.extend_from_slice(&ir);
        b.push(self.wrap_log2);
        b.extend_from_slice(&self.dpidr.to_le_bytes());
        let mut name = [0u8; 16];
        let n = self.name.len().min(15);
        name[..n].copy_from_slice(&self.name.as_bytes()[..n]);
        b.extend_from_slice(&name);
        b.push(self.ranges.len() as u8);
        for r in &self.ranges {
            b.extend_from_slice(&r.base.to_le_bytes());
            b.extend_from_slice(&r.size.to_le_bytes());
        }
        b
    }
}

/// The blob for a level with no list (nothing extra refused, docs/148 Q11)
pub fn no_list() -> Vec<u8> {
    let mut b = vec![0u8; 32];
    b[1] = 0xFF;
    b[2] = 1;
    b
}

/// What the probe kept, as `show` returns it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub level: Option<Level>,
    pub has_list: bool,
    pub mem_ap_mask: u8,
    pub jtag_raw_ok: bool,
    pub jtag_ir: Vec<u8>,
    pub wrap_log2: u8,
    pub dpidr: u32,
    pub name: String,
    pub ranges: Vec<(u32, u32)>,
}

fn rd32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

impl Shown {
    pub fn decode(f: &[u8]) -> Result<Shown, String> {
        if f.len() < 3 + 32 || f[0] != 0x0B || f[1] != 0x03 {
            return Err(format!("not a lock show answer: {f:02x?}"));
        }
        let b = &f[3..];
        let n = b[31] as usize;
        if b.len() < 32 + 8 * n {
            return Err("lock show answer cut short".into());
        }
        Ok(Shown {
            level: Level::from_u8(f[2]),
            has_list: b[0] != 0,
            mem_ap_mask: b[1],
            jtag_raw_ok: b[2] != 0,
            jtag_ir: b[4..4 + (b[3] as usize).min(6)].to_vec(),
            wrap_log2: b[10],
            dpidr: rd32(b, 11),
            name: cstr(&b[15..31]),
            ranges: (0..n).map(|i| (rd32(b, 32 + 8 * i), rd32(b, 36 + 8 * i))).collect(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub level: Option<Level>,
    pub has_list: bool,
    pub n_ranges: u8,
    /// 0 none, 1 waiting for the button, 2 granted, 3 timed out, 4 the flash write failed
    pub raise_state: u8,
    pub raise_level: Option<Level>,
    /// the level is kept in the probe's flash (false: a bench build keeps it in RAM)
    pub kept: bool,
    pub refusals: u32,
    pub last_reason: u8,
    pub last_request: u8,
    pub last_addr: u32,
    pub dpidr: u32,
    pub name: String,
}

impl Status {
    pub fn decode(f: &[u8]) -> Result<Status, String> {
        if f.len() < 40 || f[0] != 0x0B || f[1] != 0x00 {
            return Err(format!("not a lock status answer (firmware without the lock?): {f:02x?}"));
        }
        Ok(Status {
            level: Level::from_u8(f[2]),
            has_list: f[3] != 0,
            n_ranges: f[4],
            raise_state: f[7],
            raise_level: Level::from_u8(f[8]),
            kept: f[9] != 0,
            refusals: rd32(f, 10),
            last_reason: f[14],
            last_request: f[15],
            last_addr: rd32(f, 16),
            dpidr: rd32(f, 20),
            name: cstr(&f[24..40]),
        })
    }

    /// The level in words, said once (docs/148 §148.2: a standing fact isn't repeated in every result)
    pub fn words(&self) -> String {
        let level = self.level.map(Level::name).unwrap_or("unknown");
        let list = if self.level == Some(Level::Full) {
            "nothing is refused".to_string()
        } else if self.has_list {
            format!("the dangerous list for {} ({} ranges) is refused, and raw wire commands", self.name, self.n_ranges)
        } else {
            "no dangerous list for this target: nothing extra is refused".to_string()
        };
        format!(
            "level {level}: {list}; raising it needs the probe's button{}",
            if self.kept { "" } else { " (this firmware keeps the level in RAM: a reboot puts it back to full)" }
        )
    }

    pub fn last_refusal(&self) -> Option<String> {
        if self.refusals == 0 {
            return None;
        }
        Some(format!(
            "{} refused so far; the last: {} (request {:#04x}, address {:#010x})",
            self.refusals,
            reason_words(self.last_reason),
            self.last_request,
            self.last_addr
        ))
    }
}

pub fn reason_words(r: u8) -> &'static str {
    match r {
        1 => "a write to an area on the dangerous list",
        2 => "a memory write whose address the probe can't know (TAR not written, or lost)",
        3 => "packed transfers",
        4 => "a write to an AP the list doesn't name as a MEM-AP",
        5 => "a MEM-AP register other than CSW, TAR, DRW, BD0-3",
        6 => "a DP register in a bank other than 0 (DLCR sets the turnaround)",
        7 => "DAP_SWD_Sequence (raw SWD)",
        8 => "DAP_SWJ_Sequence that isn't a reset or switching sequence",
        9 => "DAP_SWJ_Pins driving a pin other than nRESET",
        10 => "DAP_SWD_Configure with a turnaround other than 1",
        11 => "DAP_JTAG_Configure not matching the list's chain",
        12 => "DAP_JTAG_Sequence (raw JTAG) on a part whose JTAG-DP it would reach",
        13 => "the software reset to BOOTSEL",
        14 => "a Dory pin op (PADS, PINDRIVE) on a debug pin",
        15 => "PINMAP",
        16 => "a boundary-scan program (raw DR scans)",
        17 => "a transfer size above a word",
        _ => "unknown",
    }
}

/// The LOCK op's answers to set and raise
pub fn set_words(status: u8) -> &'static str {
    match status {
        0 => "done",
        1 => "that is a raise: it needs the button (lock raise)",
        2 => "the probe didn't take the list",
        3 => "that level isn't built yet (debug and full are)",
        4 => "the probe is busy with the last change",
        _ => "unknown answer",
    }
}

/// The LOCK op over Dory's interface: USB, WebUSB or the fake
pub mod usb {
    use super::*;
    use crate::dap::Error;
    use crate::link::Link;

    fn ask<L: Link + ?Sized>(d: &mut L, req: &[u8]) -> Result<Vec<u8>, Error> {
        let f = d.request(req)?;
        if f.first() != Some(&0x0B) {
            return Err(Error::Transport(format!("the probe doesn't know the LOCK op (firmware without the lock): {f:02x?}")));
        }
        Ok(f)
    }

    pub fn status<L: Link + ?Sized>(d: &mut L) -> Result<Status, Error> {
        Status::decode(&ask(d, &[0x0B, 0x00])?).map_err(Error::Transport)
    }

    pub fn show<L: Link + ?Sized>(d: &mut L) -> Result<Shown, Error> {
        Shown::decode(&ask(d, &[0x0B, 0x03])?).map_err(Error::Transport)
    }

    /// Set (raise = false) or ask to raise (true): the probe's status byte
    pub fn change<L: Link + ?Sized>(d: &mut L, raise: bool, level: Level, blob: &[u8]) -> Result<u8, Error> {
        let mut req = vec![0x0B, if raise { 0x02 } else { 0x01 }, level as u8];
        req.extend_from_slice(blob);
        let f = ask(d, &req)?;
        f.get(2).copied().ok_or_else(|| Error::Transport(format!("short LOCK answer: {f:02x?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_f429_list_encodes_as_the_firmware_parses_it() {
        let b = List::stm32f42x().encode();
        assert_eq!(b.len(), 32 + 8 * 6);
        assert_eq!(&b[..4], &[1, 1, 0, 2]);
        assert_eq!(&b[4..6], &[4, 5]);
        assert_eq!(u32::from_le_bytes(b[11..15].try_into().unwrap()), 0x2BA0_1477);
        assert_eq!(&b[15..24], b"stm32f42x");
        assert_eq!(b[31], 6);
        assert_eq!(u32::from_le_bytes(b[32 + 8..36 + 8].try_into().unwrap()), 0x4002_3C14);
        let mut f = vec![0x0B, 0x03, 2];
        f.extend_from_slice(&b);
        let s = Shown::decode(&f).unwrap();
        assert_eq!(s.level, Some(Level::Debug));
        assert_eq!(s.ranges[1], (0x4002_3C14, 4));
        assert_eq!(s.jtag_ir, vec![4, 5]);
        assert_eq!(s.wrap_log2, 12);
        assert_eq!(b[10], 12);
        assert_eq!(s.name, "stm32f42x");
    }

    #[test]
    fn a_status_answer_decodes() {
        let mut f = vec![0u8; 40];
        f[0] = 0x0B;
        f[2] = 2;
        f[3] = 1;
        f[4] = 6;
        f[9] = 1;
        f[10] = 3;
        f[14] = 1;
        f[15] = 0x0D;
        f[16..20].copy_from_slice(&0x4002_3C14u32.to_le_bytes());
        f[24..33].copy_from_slice(b"stm32f42x");
        let s = Status::decode(&f).unwrap();
        assert_eq!(s.level, Some(Level::Debug));
        assert!(s.words().contains("stm32f42x (6 ranges)"));
        assert!(s.last_refusal().unwrap().contains("0x40023c14"));
        assert!(Status::decode(&f[..30]).is_err());
    }
}
