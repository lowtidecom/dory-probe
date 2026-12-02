//! MPC5606B CFlash and DFlash programming through the e200's OnCE (`dory flash` on an e200), the PowerPC side's
//! counterpart of flash.rs: read what is there, plan with flashplan.rs (a sector already holding its new
//! contents is skipped, a partly covered one keeps the rest), unlock only the sectors the plan touches,
//! erase, program from SRAM with a routine of our own (flash/mpc56_prog.s), lock again, read back and compare.
//!
//! The modules, sectors, lock bits, areas and censorship words come from the part file's `[flash]` ([`C90`], docs/147
//! step 5); the numbers in this comment are the MPC5606B's. RM rev 2 chapter 30: CFlash registers at 0xC3F8_8000, DFlash at 0xC3F8_C000; MCR +0x00, LML +0x04, HBL +0x08
//! (CFlash only), SLL +0x0C, LMS +0x10, HBS +0x14 (CFlash only). A lock register is written only after its
//! password (LML 0xA1A11111, HBL 0xB2B22222, SLL 0xC3C33333) has set its enable bit, and then only the
//! sectors this run touches are cleared: TSLK/STSLK, which guard the shadow sector and TestFlash, are kept.
//! The final lock is LML OR SLL, so both are cleared. These are the volatile registers; the NV copies in
//! TestFlash (NVLML at 0x403DE8 ...) are never written.
//!
//! Areas beyond the two user arrays (CFlash 0x0000_0000-0x000F_FFFF, DFlash 0x0080_0000-0x0080_FFFF) are
//! reachable only with flags ([`Allow`], the part file's `[[flash.area]]` entries, the owner's answer of 2026-11-30: "a user may want access
//! to any possible area", the dangerous ones with extra care), checked in code before any DAP command:
//! - the shadow sector's user area (0x0020_0000-0x0020_3DCF): `--shadow`;
//! - its NVPWD (serial/JTAG password), NVSCC (censorship), NVPFAPR, NVUSRO and reserved words
//!   (0x0020_3DD0-0x0020_3FFF): `--i-understand-censorship` as well. So does any shadow erase while those
//!   words hold something other than all ones: the sector erases as one, and a reset or power loss between
//!   the erase and the reprogram leaves them erased (RM Table 5-4's lockout state);
//! - a change of the censorship words into anything but "uncensored" (NVSCC0 == NVSCC1, CW 0x55AA): also
//!   `--i-accept-debug-lockout`. Before any of this the CLI prints both states ([`Censorship`]);
//! - TestFlash's user OTP areas and the NVLML/NVHBL/NVSLL words: `--i-understand-otp`. Programmed once per
//!   double word, never erased (the RM: "Erase of the TestFlash block is always locked"), so a double word
//!   already programmed is refused unless it already holds the new value;
//! - reserved space in the shadow sector or TestFlash beyond those: refused, flag or not.
//!
//! Without flags nothing outside the arrays gets an interlock write, so PEAS stays 0.
//!
//! Errata read first (dulse-bench results/mpc5606bk-errata-2026-11): ERR006620 (PFCRx BKn_APC != BKn_RWSC
//! turns flash ECC reporting off): PFCR0/PFCR1 are never written here. ERR003040 (program over programmed
//! data shows no error): a double word is only programmed in an erased sector, and every run ends with a
//! read-back. ERR003045 (LML/SLL/HBL not loaded from NV on old masks): the volatile registers are read, never
//! assumed. ERR003183 (erase suspend latency): suspend isn't used.
//!
//! Read-while-write: the part has one bank per module, so nothing may fetch from an array while it is busy
//! (§30.6.1). The routine is in SRAM and reads only SRAM and the registers; the debugger's own instructions
//! run with their PC in SRAM ([`Once::exec_pc`]); the MCR is polled, the array never read until DONE.

use crate::e200::{self, Jtag, Once};
use crate::dap::Error;
use crate::flashplan::{self, Action, Current, Outside};
pub use crate::flashplan::crc32;
pub use crate::parts::Need;
use crate::parts::{CensorshipWords, FlashArea, PartFile, RamUse, Span};
use serde::Serialize;
use crate::clock::Instant;
use std::time::Duration;

pub const MCR: u32 = 0x00;
pub const LML: u32 = 0x04;
pub const HBL: u32 = 0x08;
pub const SLL: u32 = 0x0C;
pub const LMS: u32 = 0x10;
pub const HBS: u32 = 0x14;
pub const PW_LML: u32 = 0xA1A1_1111;
pub const PW_HBL: u32 = 0xB2B2_2222;
pub const PW_SLL: u32 = 0xC3C3_3333;
pub const MCR_EER: u32 = 0x8000;
pub const MCR_RWE: u32 = 0x4000;
pub const MCR_PEAS: u32 = 0x0800;
pub const MCR_DONE: u32 = 0x0400;
pub const MCR_PEG: u32 = 0x0200;
pub const MCR_PGM: u32 = 0x0010;
pub const MCR_ERS: u32 = 0x0004;
pub const MCR_ESUS: u32 = 0x0002;
pub const MCR_EHV: u32 = 0x0001;
/// LML/SLL: the enable (status) bit, the shadow/test lock
pub const LML_LME: u32 = 0x8000_0000;
pub const LML_TSLK: u32 = 0x0010_0000;

/// How the programmer uses the part file's `[flash] ram`: no-ops the debugger's instructions run at (0x100 bytes),
/// the routine (where its image says) to [`ROUTINE_END`], then a buffer of [`BUF_BYTES`]
pub const ROUTINE_END: u32 = 0x1000;
pub const BUF_BYTES: usize = 32 * 1024;

/// The routine (parts/flash/mpc56.json, from host/flash/mpc56_prog.s): the C90LC's sequences with FLM's entry points
/// in the EABI's registers (docs/147 §147.6), plus the buffer checksum and the CRC-32. Each returns to LR, which
/// points at its `stop` (se_illegal).
pub struct Routine {
    pub load: u32,
    /// big-endian words, as they go into SRAM
    pub words: Vec<u32>,
    pub stop: u32,
    pub init: u32,
    pub erase: u32,
    pub prog: u32,
    pub uninit: u32,
    pub sum: u32,
    pub crc: u32,
}

impl Routine {
    pub fn parse(json: &[u8]) -> Result<Routine, String> {
        let img: crate::stub::Image = serde_json::from_slice(json).map_err(|e| format!("the routine's image: {e}"))?;
        let b = img.bytes_vec().map_err(|e| e.to_string())?;
        let words = b.chunks(4).map(|c| {
            let mut w = [0u8; 4];
            w[..c.len()].copy_from_slice(c);
            u32::from_be_bytes(w)
        }).collect::<Vec<u32>>();
        let f = |n: &str| img.functions.get(n).map(|f| f.addr).ok_or_else(|| format!("the routine has no {n}"));
        let r = Routine { load: img.load, stop: img.stop, init: f("init")?, erase: f("erase")?, prog: f("prog")?, uninit: f("uninit")?, sum: f("sum")?, crc: f("crc")?, words };
        let end = r.load + 4 * r.words.len() as u32;
        for a in [r.stop, r.init, r.erase, r.prog, r.uninit, r.sum, r.crc] {
            if !(r.load..end).contains(&a) {
                return Err(format!("an entry point at {a:#010x} is outside the routine ({:#010x}-{end:#010x})", r.load));
            }
        }
        Ok(r)
    }

    fn end(&self) -> u32 {
        self.load + 4 * self.words.len() as u32
    }

    /// The routine between the no-ops and the buffer of a `[flash] ram`, and the buffer inside it
    pub fn fits(&self, ram: RamUse) -> Result<(), String> {
        if self.load < ram.base + 0x100 || self.end() > ram.base + ROUTINE_END {
            return Err(format!("the routine at {:#010x}-{:#010x} isn't between {:#010x} and {:#010x} (the no-ops before it, the buffer after)", self.load, self.end(), ram.base + 0x100, ram.base + ROUTINE_END));
        }
        if (ram.size as usize) < ROUTINE_END as usize + BUF_BYTES {
            return Err(format!("{:#x} bytes: too small for the no-ops, the routine and a {} KB buffer ({:#x})", ram.size, BUF_BYTES / 1024, ROUTINE_END as usize + BUF_BYTES));
        }
        Ok(())
    }
}

/// An MPC56xx's flash as its part file has it (docs/147 step 5): the C90LC modules with their sectors and lock bits,
/// the areas a write could aim at and what each needs, the censorship words, the RAM and the routine
pub struct C90 {
    pub part: String,
    pub modules: Vec<Module>,
    pub areas: Vec<FlashArea>,
    pub words: CensorshipWords,
    /// the shadow sector
    pub shadow: Span,
    pub ram: RamUse,
    pub routine: Routine,
    /// Known from an external file only: no OTP or censorship write at all (§147.5)
    pub external_only: bool,
}

impl C90 {
    /// From a part file (checked when the set loaded); `part_path` for a routine beside an external file
    pub fn from_part(f: &PartFile, part_path: Option<&str>, external_only: bool) -> Result<C90, String> {
        let fl = f.flash.as_ref().ok_or_else(|| format!("{}: the part file has no [flash] section", f.part.name))?;
        let mem = f.memory.as_ref().ok_or("no [memory]")?;
        let words = fl.censorship.ok_or_else(|| format!("{}: [flash] has no censorship words (not an e200's [flash])", f.part.name))?;
        let mut modules = vec![];
        for md in &fl.module {
            let r = mem.flash.iter().find(|r| r.name == md.region).ok_or_else(|| format!("[[flash.module]] {}: no such region", md.region))?;
            let mut sectors = vec![];
            let mut a = r.base;
            for run in &r.sectors {
                for _ in 0..run[0] {
                    let n = sectors.len() as u32;
                    let (k, bit) = crate::parts::lock_name(&md.locks[n as usize])?;
                    let lock = match k {
                        'L' => Lock::Low(bit),
                        'M' => Lock::Mid(bit),
                        _ => Lock::High(bit),
                    };
                    sectors.push(Sector { n, addr: a, size: run[1], lock });
                    a += run[1];
                }
            }
            let high = sectors.iter().any(|s| matches!(s.lock, Lock::High(_)));
            modules.push(Module { name: md.region.clone(), regs: md.regs, start: r.base, end: a, sectors, shadow: md.shadow, test: md.test, high });
        }
        let shadow = fl.module.iter().find_map(|m| m.shadow).ok_or("no module has the shadow sector")?;
        let routine = Routine::parse(&f.routine_bytes(part_path)?)?;
        routine.fits(fl.ram)?;
        Ok(C90 { part: f.part.name.clone(), modules, areas: fl.area.clone(), words, shadow, ram: fl.ram, routine, external_only })
    }

    /// From a part as loaded: an external file's routine beside it, and §147.5's rule for a part no built-in file has
    pub fn from_loaded(l: &crate::parts::Loaded) -> Result<C90, String> {
        let external = l.origin == crate::parts::Origin::External;
        C90::from_part(&l.file, external.then_some(l.path.as_str()), l.file.only_external(&l.origin))
    }

    /// The part of that name in this run's set (tests)
    pub fn named(name: &str) -> Result<C90, String> {
        C90::from_loaded(crate::parts::active().get(name).ok_or_else(|| format!("no part {name}"))?)
    }

    /// The part a JTAGC IDCODE names (`dory e200 doctor`)
    pub fn for_idcode(id: u32) -> Result<C90, String> {
        C90::from_loaded(crate::parts::active().by_idcode(id).ok_or_else(|| format!("no part file for IDCODE {id:#010x}"))?)
    }

    /// Where the debugger's instructions run
    pub fn exec(&self) -> u32 {
        self.ram.base
    }

    /// The SRAM buffer the routine programs from
    pub fn buf(&self) -> u32 {
        self.ram.base + ROUTINE_END
    }

    pub fn module(&self, name: &str) -> Option<&Module> {
        self.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name))
    }

    fn shadow_user_end(&self) -> u32 {
        self.words.user_end
    }
}

/// Call an entry point with r3.. = `args`; r3 after. The routine must be loaded, the core halted.
fn call<J: Jtag>(o: &mut Once<J>, c: &C90, entry: u32, args: &[u32], timeout: Duration) -> Result<u32, Error> {
    let r = &c.routine;
    for (k, a) in args.iter().enumerate() {
        o.write_gpr(3 + k as u32, *a)?;
    }
    o.write_spr(e200::spr::LR, r.stop)?;
    o.run_until(entry, r.stop, timeout)?;
    o.read_gpr(3)
}

/// [`target_crc`] for any range: the SRAM no-ops and the routine loaded first (the core must be halted,
/// its SWT off). The routine stays in SRAM at ROUTINE.
pub fn target_crc_range<J: Jtag>(o: &mut Once<J>, c: &C90, addr: u32, len: u32) -> Result<u32, Error> {
    prepare(o, c)?;
    load_routine(o, c)?;
    target_crc(o, c, addr, len)
}

/// The CRC-32 (flashplan::crc32's) of `len` bytes at `addr`, computed on the target by the routine
pub fn target_crc<J: Jtag>(o: &mut Once<J>, c: &C90, addr: u32, len: u32) -> Result<u32, Error> {
    // about 70 core cycles a byte at the 16 MHz FIRC: 1 MB in some 5 s
    let timeout = Duration::from_secs(10 + len as u64 / 100_000);
    call(o, c, c.routine.crc, &[addr, len], timeout)
}

/// What `sum` computes: c = rotl(c, 1) ^ w over the words, from 0
pub fn checksum(words: &[u32]) -> u32 {
    words.iter().fold(0u32, |c, &w| c.rotate_left(1) ^ w)
}

/// The target's checksum of `n` words at `addr`, by the routine (loaded at ROUTINE)
fn target_sum<J: Jtag>(o: &mut Once<J>, c: &C90, addr: u32, n: u32) -> Result<u32, Error> {
    call(o, c, c.routine.sum, &[addr, n], Duration::from_secs(5))
}

/// The pseudo sector numbers for the shadow sector and a TestFlash block in reports
pub const SHADOW_N: u32 = 100;
pub const TEST_N: u32 = 101;

/// The flags a command line gave
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Allow {
    /// `--shadow`
    pub shadow: bool,
    /// `--i-understand-censorship`
    pub censorship: bool,
    /// `--i-understand-otp`
    pub otp: bool,
    /// `--i-accept-debug-lockout`
    pub lockout: bool,
}

/// The censorship words and what RM rev 2 Table 5-4 makes of them
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Censorship {
    #[serde(serialize_with = "crate::hex::u32")]
    pub nvpwd0: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub nvpwd1: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub nvscc0: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub nvscc1: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub nvpfapr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub nvusro: u32,
}

impl Censorship {
    /// From the shadow sector's bytes, where the part file says the words are
    pub fn from_shadow(c: &C90, b: &[u8]) -> Self {
        let w = |a: u32| {
            let o = (a - c.shadow.base) as usize;
            u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
        };
        let x = &c.words;
        Censorship { nvpwd0: w(x.nvpwd), nvpwd1: w(x.nvpwd + 4), nvscc0: w(x.nvscc), nvscc1: w(x.nvscc + 4), nvpfapr: w(x.nvpfapr), nvusro: w(x.nvusro) }
    }

    fn cw(&self) -> u32 {
        self.nvscc0 & 0xFFFF
    }
    fn sc(&self) -> u32 {
        self.nvscc0 >> 16
    }

    /// JTAG open after a flash boot: NVSCC0 == NVSCC1 and CW = 0x55AA (Table 5-4's "Uncensored")
    pub fn debug_open(&self) -> bool {
        self.nvscc0 == self.nvscc1 && self.cw() == 0x55AA
    }

    /// Each 16-bit half of the password has a 1 and a 0 (§5.1.3.1)
    pub fn password_legal(&self) -> bool {
        [self.nvpwd0 >> 16, self.nvpwd0 & 0xFFFF, self.nvpwd1 >> 16, self.nvpwd1 & 0xFFFF].iter().all(|&h| h != 0 && h != 0xFFFF)
    }

    /// Table 5-4, both boot configurations, in words
    pub fn describe(&self) -> String {
        let eq = self.nvscc0 == self.nvscc1;
        let flash = if eq && self.cw() == 0x55AA {
            "uncensored, JTAG open".to_string()
        } else if eq && self.sc() == 0x55AA {
            format!("censored: JTAG needs the password NVPWD1,0 = {:#010x}_{:08x}{}", self.nvpwd1, self.nvpwd0, if self.password_legal() { "" } else { " (an ILLEGAL password: a half all ones or all zeros)" })
        } else {
            "LOCKED OUT: no password opens it (RM Table 5-4)".to_string()
        };
        let serial = if eq && self.sc() == 0x55AA && self.cw() == 0x55AA {
            "uncensored, serial password NVPWD0,1"
        } else if eq && self.sc() == 0x55AA {
            "censored, serial password NVPWD1,0, flash closed"
        } else if eq && self.cw() == 0x55AA {
            "uncensored, public password 0xFEEDFACE_CAFEBEEF"
        } else {
            "LOCKED OUT"
        };
        format!("NVSCC0 {:#010x} NVSCC1 {:#010x} NVPWD0 {:#010x} NVPWD1 {:#010x} NVPFAPR {:#010x} NVUSRO {:#010x}: flash boot {flash}; serial boot (FAB) {serial}",
            self.nvscc0, self.nvscc1, self.nvpwd0, self.nvpwd1, self.nvpfapr, self.nvusro)
    }
}

/// What a planned shadow write does to the censorship words, for the CLI to show before it writes
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ShadowChange {
    pub before: Censorship,
    pub after: Censorship,
    /// The plan erases the shadow sector (the words are rewritten after)
    pub erases: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Lock {
    /// LML/SLL LLK bit n, LMS LSL bit n
    Low(u32),
    /// LML/SLL MLK bit n (bits 16-17), LMS MSL
    Mid(u32),
    /// HBL HLK bit n, HBS HSL bit n
    High(u32),
    /// TSLK (LML) and STSLK (SLL): the shadow sector and TestFlash
    Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Sector {
    /// The RM's sector number in its module (Table 30-2, 30-3)
    pub n: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub addr: u32,
    pub size: u32,
    pub lock: Lock,
}

impl Sector {
    /// Its bit in LML/SLL (and LMS), or in HBL (and HBS)
    fn low_mid_bit(&self) -> u32 {
        match self.lock {
            Lock::Low(i) => 1 << i,
            Lock::Mid(i) => 1 << (16 + i),
            Lock::High(_) | Lock::Test => 0,
        }
    }
    fn high_bit(&self) -> u32 {
        match self.lock {
            Lock::High(i) => 1 << i,
            _ => 0,
        }
    }
    fn test_bit(&self) -> u32 {
        if self.lock == Lock::Test { LML_TSLK } else { 0 }
    }
    /// TestFlash: never erased, each double word programmed once
    pub fn is_otp(&self) -> bool {
        self.n == TEST_N
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Module {
    pub name: String,
    #[serde(serialize_with = "crate::hex::u32")]
    pub regs: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub start: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub end: u32,
    pub sectors: Vec<Sector>,
    #[serde(skip)]
    pub shadow: Option<Span>,
    #[serde(skip)]
    pub test: Option<Span>,
    /// It has the high address space (HBL/HBS): the routine's last argument
    #[serde(skip)]
    pub high: bool,
}

/// The module and its sectors that `addr..addr+len` touches, with no flags: only the user arrays.
pub fn check_range(c: &C90, addr: u32, len: u32) -> Result<(Module, Vec<Sector>), String> {
    check_range_allow(c, addr, len, Allow::default())
}

/// The areas `addr..addr+len` overlaps, in order; a gap between areas comes back as an error
pub fn areas(c: &C90, addr: u32, len: u32) -> Result<Vec<FlashArea>, String> {
    let end = addr as u64 + len as u64;
    let mut v = vec![];
    let mut at = addr as u64;
    while at < end {
        match c.areas.iter().find(|a| (a.base as u64) <= at && at < a.end as u64) {
            Some(a) => {
                v.push(a.clone());
                at = a.end as u64;
            }
            None => return Err(format!("{at:#010x} is in no flash area part {} has (its [[flash.area]] entries): refused", c.part)),
        }
    }
    Ok(v)
}

/// As [`check_range`], with the areas `allow` opens. The range must stay inside one module's space: one
/// user array, the shadow sector, or one TestFlash block.
pub fn check_range_allow(c: &C90, addr: u32, len: u32, allow: Allow) -> Result<(Module, Vec<Sector>), String> {
    if len == 0 {
        return Err("nothing to write".into());
    }
    let end = addr as u64 + len as u64;
    for FlashArea { base: s, end: e, need, what } in areas(c, addr, len)? {
        if c.external_only && matches!(need, Need::Censorship | Need::Otp) {
            return Err(format!("{s:#010x}..{e:#010x} ({what}) needs {}, and part {} is known only from a --parts file: no OTP or censorship write without a built-in file for it (docs/147 §147.5)", need.name(), c.part));
        }
        let flag = match need {
            Need::Nothing => continue,
            Need::Shadow if allow.shadow => continue,
            Need::Censorship if allow.shadow && allow.censorship => continue,
            Need::Otp if allow.otp => continue,
            Need::Shadow => "--shadow",
            Need::Censorship => "--shadow --i-understand-censorship (they decide whether JTAG ever opens again)",
            Need::Otp => "--i-understand-otp (one-time programmable: it can never be erased)",
            Need::Refused => "",
        };
        if need == Need::Refused || flag.is_empty() {
            return Err(format!("{s:#010x}..{e:#010x} ({what}) is reserved: refused"));
        }
        return Err(format!("{addr:#010x}..{end:#010x} reaches {what} at {s:#010x}: refused without {flag}"));
    }
    // each module's array, its shadow sector, its TestFlash block: one of them holds the whole range
    let inside = |s: u32, e: u64| addr >= s && end <= e;
    for m in &c.modules {
        let secs: Vec<Sector> = if inside(m.start, m.end as u64) {
            m.sectors.clone()
        } else if let Some(sh) = m.shadow.filter(|x| inside(x.base, x.end())) {
            vec![Sector { n: SHADOW_N, addr: sh.base, size: sh.size, lock: Lock::Test }]
        } else if let Some(t) = m.test.filter(|x| inside(x.base, x.end())) {
            vec![Sector { n: TEST_N, addr: t.base, size: t.size, lock: Lock::Test }]
        } else {
            continue;
        };
        let touched = secs.into_iter().filter(|x| (x.addr as u64) < end && x.addr + x.size > addr).collect();
        return Ok((m.clone(), touched));
    }
    Err(format!("{addr:#010x}..{end:#010x} runs across two flash spaces: write each on its own"))
}

/// Sector start addresses to (module, sectors), all in one module: the module's array, or its shadow sector alone
pub fn sectors_at(c: &C90, addrs: &[u32]) -> Result<(Module, Vec<Sector>), String> {
    let mut out: Option<(Module, Vec<Sector>)> = None;
    for &a in addrs {
        let (m, s) = if let Some(m) = c.modules.iter().find(|m| m.shadow.is_some_and(|x| x.base == a)) {
            let sh = m.shadow.unwrap();
            (m, Sector { n: SHADOW_N, addr: sh.base, size: sh.size, lock: Lock::Test })
        } else {
            let m = c.modules.iter().find(|m| a >= m.start && a < m.end).ok_or_else(|| format!("{a:#010x} is in no flash module's array or shadow sector (TestFlash is never erased)"))?;
            let s = m.sectors.iter().copied().find(|s| s.addr == a).ok_or_else(|| format!("{a:#010x} is not the start of a {} sector ({})", m.name, m.sectors.iter().map(|s| format!("{:#x}", s.addr)).collect::<Vec<_>>().join(" ")))?;
            (m, s)
        };
        match &mut out {
            None => out = Some((m.clone(), vec![s])),
            Some((om, v)) if om.name == m.name && (s.n == SHADOW_N) == (v[0].n == SHADOW_N) => {
                if !v.contains(&s) {
                    v.push(s);
                }
            }
            Some(_) => return Err("sectors of one module at a time, and the shadow sector on its own".into()),
        }
    }
    out.ok_or_else(|| "no sectors".into())
}

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Regs {
    #[serde(serialize_with = "crate::hex::u32")]
    pub mcr: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub lml: u32,
    /// CFlash only (DFlash reads its reserved word here)
    #[serde(serialize_with = "crate::hex::u32")]
    pub hbl: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub sll: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub lms: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub hbs: u32,
}

pub fn read_regs<J: Jtag>(o: &mut Once<J>, m: &Module) -> Result<Regs, Error> {
    let w = o.read_words(m.regs, 6)?;
    Ok(Regs { mcr: w[0], lml: w[1], hbl: w[2], sll: w[3], lms: w[4], hbs: w[5] })
}

impl Module {
    fn is_c(&self) -> bool {
        self.high
    }

    /// Whether a sector is locked now: (LML | SLL) for low/mid, HBL for high
    pub fn locked(&self, r: &Regs, s: &Sector) -> bool {
        (r.lml | r.sll) & (s.low_mid_bit() | s.test_bit()) != 0 || r.hbl & s.high_bit() != 0
    }
}

/// The SRAM the debugger's instructions run at, and the routine, loaded and read back
fn prepare<J: Jtag>(o: &mut Once<J>, c: &C90) -> Result<(), Error> {
    o.need_halt()?;
    o.write_words(c.exec(), &[e200::vle::NOP; 64])?;
    o.exec_pc = Some(c.exec() + 0x80);
    Ok(())
}

fn load_routine<J: Jtag>(o: &mut Once<J>, c: &C90) -> Result<(), Error> {
    let r = &c.routine;
    o.write_words(r.load, &r.words)?;
    if o.read_words(r.load, r.words.len())? != r.words {
        return Err(err(format!("the flash routine didn't read back at {:#010x}", r.load)));
    }
    Ok(())
}

/// Leave the module idle and clear the locks of `sectors` (LML and SLL, or HBL), every other bit as it was: the
/// routine's `init`. Returns the registers as they were, for [`relock`]. TSLK/STSLK are touched only for a shadow
/// or TestFlash pseudo sector. The routine and the no-ops must be loaded ([`prepare`], [`load_routine`]).
pub fn unlock<J: Jtag>(o: &mut Once<J>, c: &C90, m: &Module, sectors: &[Sector]) -> Result<Regs, Error> {
    let before = read_regs(o, m)?;
    let lm: u32 = sectors.iter().map(|s| s.low_mid_bit()).fold(0, |a, b| a | b);
    let hi: u32 = sectors.iter().map(|s| s.high_bit()).fold(0, |a, b| a | b);
    let ts: u32 = sectors.iter().map(|s| s.test_bit()).fold(0, |a, b| a | b);
    if hi != 0 && !m.is_c() {
        return Err(err("DFlash has no high address space"));
    }
    match call(o, c, c.routine.init, &[m.regs, lm | ts, hi], Duration::from_secs(2))? {
        0 => {}
        1 => return Err(err(format!("{} MCR {:#010x}: an operation is still running (DONE low)", m.name, before.mcr))),
        rc => {
            let after = read_regs(o, m)?;
            return Err(err(format!("{} sectors stayed locked (init returned {rc}; LML {:#010x} SLL {:#010x} HBL {:#010x}): a wrong password, or the enable bit didn't set", m.name, after.lml, after.sll, after.hbl)));
        }
    }
    let after = read_regs(o, m)?;
    for s in sectors {
        if m.locked(&after, s) {
            return Err(err(format!("{} sector {} stayed locked (LML {:#010x} SLL {:#010x} HBL {:#010x})", m.name, s.n, after.lml, after.sll, after.hbl)));
        }
    }
    if ts == 0 && (after.lml | after.sll) & LML_TSLK != (before.lml | before.sll) & LML_TSLK {
        return Err(err("the shadow/test lock changed: stopping"));
    }
    Ok(before)
}

/// Put the lock bits back as `before` had them (the routine's `uninit`; the enable bits stay set until the next reset)
pub fn relock<J: Jtag>(o: &mut Once<J>, c: &C90, m: &Module, before: &Regs) -> Result<(), Error> {
    call(o, c, c.routine.uninit, &[m.regs, before.lml, before.sll, before.hbl, m.is_c() as u32], Duration::from_secs(2))?;
    Ok(())
}

/// Erase one sector (§30.6.3) with the routine's `erase`: ERS, select it, the interlock write at its first word,
/// EHV, wait for DONE, EHV off, ERS off. The sector must be unlocked. Returns the time the routine ran.
pub fn erase_sector<J: Jtag>(o: &mut Once<J>, c: &C90, m: &Module, s: &Sector, timeout: Duration) -> Result<f64, Error> {
    if s.is_otp() {
        return Err(err("TestFlash is never erased (the RM: always locked against erase)"));
    }
    let t = Instant::now();
    let mcr = call(o, c, c.routine.erase, &[m.regs, s.addr, s.low_mid_bit(), s.high_bit(), m.is_c() as u32], timeout)
        .map_err(|e| err(format!("{} sector {} erase: {e}", m.name, s.n)))?;
    let secs = t.elapsed().as_secs_f64();
    if mcr & MCR_PEG == 0 {
        return Err(err(format!("{} sector {} erase failed: MCR {mcr:#010x} (PEG 0)", m.name, s.n)));
    }
    // the shadow sector is erased in shadow space (its interlock write sets PEAS); an array sector never is
    if (mcr & MCR_PEAS != 0) != (s.lock == Lock::Test) {
        return Err(err(format!("{} MCR {mcr:#010x}: PEAS {} for sector {}: stopping", m.name, if mcr & MCR_PEAS != 0 { "set" } else { "clear" }, s.n)));
    }
    Ok(secs)
}

/// Program `bytes` at `addr` (both 8-byte aligned) through the SRAM routine, a buffer at a time. The sectors
/// must be unlocked and erased. Returns (seconds loading buffers, seconds the routine ran).
pub fn program<J: Jtag>(o: &mut Once<J>, c: &C90, m: &Module, addr: u32, bytes: &[u8]) -> Result<(f64, f64), Error> {
    if addr & 7 != 0 || !bytes.len().is_multiple_of(8) {
        return Err(err(format!("program {addr:#010x} + {}: not whole double words", bytes.len())));
    }
    let (mut load_s, mut run_s) = (0.0, 0.0);
    for (k, chunk) in bytes.chunks(BUF_BYTES).enumerate() {
        // only the span from the first to the last double word that isn't blank goes over JTAG
        let dws: Vec<&[u8]> = chunk.chunks(8).collect();
        let Some(lo) = dws.iter().position(|d| d.iter().any(|&b| b != 0xFF)) else {
            continue;
        };
        let hi = dws.iter().rposition(|d| d.iter().any(|&b| b != 0xFF)).unwrap() + 1;
        let chunk = &chunk[8 * lo..8 * hi];
        let dst = addr + (k * BUF_BYTES) as u32 + 8 * lo as u32;
        let words: Vec<u32> = chunk.chunks(4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect();
        // the buffer is checked on the target before a byte of it goes into flash: the OSR checks say each
        // store ran, not that its data crossed the wire intact
        let t = Instant::now();
        let want = checksum(&words);
        let mut tries = 0;
        loop {
            o.write_words(c.buf(), &words)?;
            let got = target_sum(o, c, c.buf(), words.len() as u32)?;
            if got == want {
                break;
            }
            tries += 1;
            if tries == 3 {
                return Err(err(format!("the SRAM buffer for {dst:#010x} checked {got:#010x}, not {want:#010x}, three times: the JTAG link is losing bits (a lower --khz?)")));
            }
            o.redone += words.len() as u32;
        }
        load_s += t.elapsed().as_secs_f64();
        let t = Instant::now();
        let left = call(o, c, c.routine.prog, &[m.regs, dst, c.buf(), (chunk.len() / 8) as u32], Duration::from_secs(30)).map_err(|e| err(format!("the program routine at {dst:#010x}: {e}")))?;
        run_s += t.elapsed().as_secs_f64();
        if left != 0 {
            let at = o.read_gpr(4)?;
            let mcr = o.read32_mem(m.regs + MCR)?;
            return Err(err(format!("{} program failed at {at:#010x} ({left} double words left, MCR {mcr:#010x})", m.name)));
        }
    }
    Ok((load_s, run_s))
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Report {
    pub module: String,
    /// Sectors only partly covered by the image, read over JTAG to keep the rest of their contents
    pub sectors_read: Vec<u32>,
    /// Target CRC-32s: before (the plan), after (the check)
    pub crc_s: f64,
    pub sectors_same: Vec<u32>,
    pub sectors_erased: Vec<u32>,
    pub sectors_programmed: Vec<u32>,
    pub bytes_programmed: u64,
    pub read_s: f64,
    pub erase_s: Vec<(u32, f64)>,
    pub load_s: f64,
    pub program_s: f64,
    pub verify_s: f64,
    /// A shadow sector write: its censorship words before and after
    pub shadow: Option<ShadowChange>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Opts {
    /// Read the touched sectors back over JTAG and compare every byte, as well as the target CRC check
    pub read_verify: bool,
    /// The areas beyond the user arrays this run may write
    pub allow: Allow,
}

/// What a write at `addr` would do to the shadow sector's censorship words: None when it doesn't reach the
/// shadow sector. Reads the sector (16 KB); the CLI shows it before writing. [`flash_with`] makes the same
/// decision again itself.
pub fn shadow_change<J: Jtag>(o: &mut Once<J>, c: &C90, addr: u32, image: &[u8]) -> Result<Option<ShadowChange>, Error> {
    let end = addr as u64 + image.len() as u64;
    let (sh, size) = (c.shadow.base, c.shadow.size);
    if end <= sh as u64 || addr as u64 >= c.shadow.end() {
        return Ok(None);
    }
    o.need_halt()?;
    let old = o.read_bytes(sh, size as usize)?;
    let mut new = old.clone();
    let from = addr.max(sh);
    let to = (end as u32).min(sh + size);
    new[(from - sh) as usize..(to - sh) as usize].copy_from_slice(&image[(from - addr) as usize..(to - addr) as usize]);
    Ok(Some(shadow_plan(c, &old, &new)))
}

fn shadow_plan(c: &C90, old: &[u8], new: &[u8]) -> ShadowChange {
    // an erase is needed when a bit has to go from 0 to 1, or a programmed double word changes at all (one
    // program per ECC segment between erases)
    let erases = old.chunks(8).zip(new.chunks(8)).any(|(a, b)| a != b && a.iter().any(|&x| x != 0xFF));
    ShadowChange { before: Censorship::from_shadow(c, old), after: Censorship::from_shadow(c, new), erases }
}

/// The flags a shadow change needs beyond `--shadow`, or None
fn shadow_refusal(c90: &C90, c: &ShadowChange, old: &[u8], new: &[u8], allow: Allow) -> Option<String> {
    let cfg = (c90.shadow_user_end() - c90.shadow.base) as usize;
    let words_change = old[cfg..] != new[cfg..];
    let words_held = old[cfg..].iter().any(|&b| b != 0xFF);
    if (words_change || (c.erases && words_held)) && !allow.censorship {
        return Some(if words_change {
            "the censorship/password/option words would change: refused without --i-understand-censorship".to_string()
        } else {
            format!("the shadow sector has to be erased, which erases its censorship words too ({}) until they are reprogrammed a moment later; a reset or power loss in between leaves them erased, which RM Table 5-4 calls locked out: refused without --i-understand-censorship", c.before.describe())
        });
    }
    if words_change && !c.after.debug_open() && !allow.lockout {
        return Some(format!("the new censorship words close JTAG ({}): refused without --i-accept-debug-lockout", c.after.describe()));
    }
    None
}

/// TestFlash: program the double words of `image` at `addr` that are erased now, skip those that already
/// hold their new value, refuse the rest. Never erases.
fn program_otp<J: Jtag>(o: &mut Once<J>, c: &C90, m: &Module, s: &Sector, addr: u32, image: &[u8], rep: &mut Report) -> Result<(), Error> {
    if addr & 7 != 0 || !image.len().is_multiple_of(8) {
        return Err(err("TestFlash is written in whole double words (8-byte aligned)"));
    }
    let old = o.read_bytes(addr, image.len())?;
    for (k, (a, b)) in old.chunks(8).zip(image.chunks(8)).enumerate() {
        if a != b && a.iter().any(|&x| x != 0xFF) {
            return Err(err(format!("{:#010x} is one-time programmable and already holds {a:02x?}, not {b:02x?}: refused", addr + 8 * k as u32)));
        }
    }
    program_changed(o, c, m, s, addr, &old, image, rep)
}

/// Program the double words where `new` differs from `old`, every one of them erased in `old` (the caller
/// checks): runs of them, nothing else, so no ECC segment is programmed twice. Reads back after.
#[allow(clippy::too_many_arguments)]
fn program_changed<J: Jtag>(o: &mut Once<J>, c: &C90, m: &Module, s: &Sector, addr: u32, old: &[u8], new: &[u8], rep: &mut Report) -> Result<(), Error> {
    let mut runs: Vec<(u32, Vec<u8>)> = vec![];
    for (k, (a, b)) in old.chunks(8).zip(new.chunks(8)).enumerate() {
        if a == b {
            continue;
        }
        let at = addr + 8 * k as u32;
        match runs.last_mut() {
            Some((ra, rb)) if *ra + rb.len() as u32 == at => rb.extend_from_slice(b),
            _ => runs.push((at, b.to_vec())),
        }
    }
    if runs.is_empty() {
        rep.sectors_same.push(s.n);
        return Ok(());
    }
    // the routine leaves out blank double words at a run's ends; one inside a run would be programmed as
    // all ones, a program of its own: split there
    let runs: Vec<(u32, Vec<u8>)> = runs.into_iter().flat_map(|(a, b)| {
        let mut out: Vec<(u32, Vec<u8>)> = vec![];
        for (k, dw) in b.chunks(8).enumerate() {
            let at = a + 8 * k as u32;
            if dw.iter().all(|&x| x == 0xFF) {
                continue;
            }
            match out.last_mut() {
                Some((ra, rb)) if *ra + rb.len() as u32 == at => rb.extend_from_slice(dw),
                _ => out.push((at, dw.to_vec())),
            }
        }
        out
    }).collect();
    let before = unlock(o, c, m, &[*s])?;
    let r = (|| -> Result<(), Error> {
        for (a, b) in &runs {
            let (l, t) = program(o, c, m, *a, b)?;
            rep.load_s += l;
            rep.program_s += t;
            rep.bytes_programmed += b.len() as u64;
        }
        Ok(())
    })();
    let relocked = relock(o, c, m, &before);
    r?;
    relocked?;
    rep.sectors_programmed.push(s.n);
    let got = o.read_bytes(addr, new.len())?;
    if got != new {
        let k = got.iter().zip(new).position(|(x, y)| x != y).unwrap_or(0);
        return Err(err(format!("verify: {:#010x} reads {:#04x}, should be {:#04x}", addr + k as u32, got[k], new[k])));
    }
    Ok(())
}

/// The shadow sector: what a write there does is decided here, not by flashplan (one sector, and its
/// censorship words must not be erased when they needn't be). New data only in double words that are
/// erased now: programmed in place, no erase. Anything else: the sector erased and programmed whole, its
/// censorship words with it, which [`shadow_refusal`] guards.
#[allow(clippy::too_many_arguments)]
fn flash_shadow<J: Jtag>(o: &mut Once<J>, c: &C90, m: &Module, s: &Sector, addr: u32, image: &[u8], allow: Allow, rep: &mut Report) -> Result<(), Error> {
    let t = Instant::now();
    let sh = c.shadow.base;
    let old = o.read_bytes(sh, c.shadow.size as usize)?;
    rep.read_s = t.elapsed().as_secs_f64();
    rep.sectors_read.push(SHADOW_N);
    let mut new = old.clone();
    new[(addr - sh) as usize..(addr - sh) as usize + image.len()].copy_from_slice(image);
    let ch = shadow_plan(c, &old, &new);
    if let Some(why) = shadow_refusal(c, &ch, &old, &new, allow) {
        return Err(err(why));
    }
    rep.shadow = Some(ch);
    if !ch.erases {
        return program_changed(o, c, m, s, sh, &old, &new, rep);
    }
    let before = unlock(o, c, m, &[*s])?;
    let r = (|| -> Result<(), Error> {
        rep.erase_s.push((s.n, erase_sector(o, c, m, s, Duration::from_secs(30))?));
        rep.sectors_erased.push(s.n);
        if new.iter().any(|&b| b != 0xFF) {
            let (l, t) = program(o, c, m, sh, &new)?;
            rep.load_s += l;
            rep.program_s += t;
            rep.bytes_programmed += new.chunks(8).filter(|c| c.iter().any(|&b| b != 0xFF)).count() as u64 * 8;
            rep.sectors_programmed.push(s.n);
        }
        Ok(())
    })();
    let relocked = relock(o, c, m, &before);
    r?;
    relocked?;
    let got = o.read_bytes(sh, c.shadow.size as usize)?;
    if got != new {
        let k = got.iter().zip(&new).position(|(x, y)| x != y).unwrap_or(0);
        return Err(err(format!("verify: {:#010x} reads {:#04x}, should be {:#04x} (the shadow sector)", sh + k as u32, got[k], new[k])));
    }
    Ok(())
}

/// Program `image` at `addr`: the whole flow in the file comment. The core must be halted, its SWT off (a
/// run of the routine takes longer than the SWT's reset period).
///
/// What is there now is known by a CRC-32 per sector computed on the target (flashplan's Current::Crc), so
/// only a sector the image covers in part is read over JTAG (to keep the rest of it); the check after is
/// the same CRC against the new contents, and with `read_verify` a byte-for-byte read-back as well.
pub fn flash<J: Jtag>(o: &mut Once<J>, c: &C90, addr: u32, image: &[u8]) -> Result<Report, Error> {
    flash_with(o, c, addr, image, Opts::default())
}

pub fn flash_with<J: Jtag>(o: &mut Once<J>, c: &C90, addr: u32, image: &[u8], opts: Opts) -> Result<Report, Error> {
    let (m, touched) = check_range_allow(c, addr, image.len() as u32, opts.allow).map_err(err)?;
    if touched[0].is_otp() || touched[0].n == SHADOW_N {
        let otp = touched[0].is_otp();
        let mut rep = Report { module: format!("{} {}", m.name, if otp { "TestFlash" } else { "shadow sector" }), ..Default::default() };
        if addr & 7 != 0 || !image.len().is_multiple_of(8) {
            return Err(err("the shadow sector and TestFlash are written in whole double words (8-byte aligned)"));
        }
        prepare(o, c)?;
        load_routine(o, c)?;
        if otp {
            program_otp(o, c, &m, &touched[0], addr, image, &mut rep)?;
        } else {
            flash_shadow(o, c, &m, &touched[0], addr, image, opts.allow, &mut rep)?;
        }
        return Ok(rep);
    }
    let first = touched[0].addr;
    let span: u32 = touched.iter().map(|s| s.size).sum();
    let end = addr + image.len() as u32;
    let mut rep = Report { module: m.name.clone(), ..Default::default() };
    prepare(o, c)?;
    load_routine(o, c)?;
    // each touched sector's new contents: the image, and what a partly covered sector holds now outside it
    let t = Instant::now();
    let mut new = vec![0xFFu8; span as usize];
    for s in &touched {
        if s.addr < addr || s.addr + s.size > end {
            let off = (s.addr - first) as usize;
            new[off..off + s.size as usize].copy_from_slice(&o.read_bytes(s.addr, s.size as usize)?);
            rep.sectors_read.push(s.n);
        }
    }
    new[(addr - first) as usize..(end - first) as usize].copy_from_slice(image);
    rep.read_s = t.elapsed().as_secs_f64();

    let t = Instant::now();
    let crcs = touched.iter().map(|s| target_crc(o, c, s.addr, s.size)).collect::<Result<Vec<u32>, Error>>()?;
    rep.crc_s = t.elapsed().as_secs_f64();
    let layout: Vec<flashplan::Sector> = touched.iter().map(|s| flashplan::Sector { addr: s.addr, size: s.size }).collect();
    let plan = flashplan::plan(&layout, Current::Crc(&crcs), first, &new, 8, Outside::Erased).map_err(|e| err(format!("flash plan: {e:?}")))?;
    let busy: Vec<Sector> = plan.sectors.iter().zip(&touched).filter(|(p, _)| p.action != Action::Skip).map(|(_, s)| *s).collect();
    for (p, s) in plan.sectors.iter().zip(&touched) {
        if p.action == Action::Skip {
            rep.sectors_same.push(s.n);
        }
    }
    if busy.is_empty() {
        return Ok(rep);
    }
    let before = unlock(o, c, &m, &busy)?;
    let r = (|| -> Result<(), Error> {
        for (p, s) in plan.sectors.iter().zip(&touched) {
            if matches!(p.action, Action::EraseOnly | Action::EraseProgram) {
                let secs = erase_sector(o, c, &m, s, Duration::from_secs(30))?;
                rep.erase_s.push((s.n, secs));
                rep.sectors_erased.push(s.n);
            }
        }
        for (p, s) in plan.sectors.iter().zip(&touched) {
            if !matches!(p.action, Action::EraseProgram | Action::ProgramOnly) {
                continue;
            }
            rep.sectors_programmed.push(s.n);
            // the sector's new contents, whole: the routine leaves out the erased double words
            let off = (s.addr - first) as usize;
            let bytes = &new[off..off + s.size as usize];
            let (l, r) = program(o, c, &m, s.addr, bytes)?;
            rep.load_s += l;
            rep.program_s += r;
            rep.bytes_programmed += bytes.chunks(8).filter(|c| c.iter().any(|&b| b != 0xFF)).count() as u64 * 8;
        }
        Ok(())
    })();
    let relocked = relock(o, c, &m, &before);
    r?;
    relocked?;
    let t = Instant::now();
    for (p, s) in plan.sectors.iter().zip(&touched) {
        if p.action == Action::Skip {
            continue;
        }
        let off = (s.addr - first) as usize;
        let want = flashplan::crc32(&new[off..off + s.size as usize]);
        let got = target_crc(o, c, s.addr, s.size)?;
        if got != want {
            return Err(err(format!("verify: {} sector {} has CRC-32 {got:#010x} on the target, the new contents {want:#010x}", m.name, s.n)));
        }
    }
    rep.crc_s += t.elapsed().as_secs_f64();
    if opts.read_verify {
        let t = Instant::now();
        let got = o.read_bytes(first, span as usize)?;
        rep.verify_s = t.elapsed().as_secs_f64();
        if got != new {
            let k = got.iter().zip(&new).position(|(x, y)| x != y).unwrap_or(0);
            return Err(err(format!("verify: {:#010x} reads {:#04x}, should be {:#04x}", first + k as u32, got[k], new[k])));
        }
    }
    Ok(rep)
}

/// Erase sectors by number (unlock, erase each, relock) and check they read blank
pub fn erase<J: Jtag>(o: &mut Once<J>, c: &C90, m: &Module, sectors: &[Sector]) -> Result<Vec<(u32, f64)>, Error> {
    prepare(o, c)?;
    load_routine(o, c)?;
    let before = unlock(o, c, m, sectors)?;
    let mut out = vec![];
    let r = (|| -> Result<(), Error> {
        for s in sectors {
            out.push((s.n, erase_sector(o, c, m, s, Duration::from_secs(30))?));
        }
        Ok(())
    })();
    let relocked = relock(o, c, m, &before);
    r?;
    relocked?;
    for s in sectors {
        let b = o.read_bytes(s.addr, s.size as usize)?;
        if let Some(k) = b.iter().position(|&x| x != 0xFF) {
            return Err(err(format!("{} sector {} not blank after the erase: {:#010x} reads {:#04x}", m.name, s.n, s.addr + k as u32, b[k])));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::e200_fast::{EngineJtag, ModelRunner};
    use crate::fake_e200::FakeE200;

    // The RM's numbers (rev 2 Tables 30-2 to 30-6, ch. 5), kept here and not read from the part file, so a wrong file
    // fails these tests
    const SHADOW: u32 = 0x0020_0000;
    const NVPWD0: u32 = 0x0020_3DD8;
    const NVSCC0: u32 = 0x0020_3DE0;

    type T = Once<EngineJtag<FakeE200, ModelRunner>>;

    /// The built-in part file's flash
    fn c() -> &'static C90 {
        static C: std::sync::OnceLock<C90> = std::sync::OnceLock::new();
        C.get_or_init(|| C90::named("mpc5606b").expect("the built-in mpc5606b.toml has an e200 [flash]"))
    }
    fn cflash() -> Module {
        c().module("CFlash").unwrap().clone()
    }
    fn dflash() -> Module {
        c().module("DFlash").unwrap().clone()
    }
    fn check_range(a: u32, n: u32) -> Result<(Module, Vec<Sector>), String> {
        super::check_range(c(), a, n)
    }
    fn check_range_allow(a: u32, n: u32, allow: Allow) -> Result<(Module, Vec<Sector>), String> {
        super::check_range_allow(c(), a, n, allow)
    }
    fn flash(o: &mut T, a: u32, img: &[u8]) -> Result<Report, Error> {
        super::flash(o, c(), a, img)
    }
    fn flash_with(o: &mut T, a: u32, img: &[u8], opts: Opts) -> Result<Report, Error> {
        super::flash_with(o, c(), a, img, opts)
    }
    fn prepare(o: &mut T) -> Result<(), Error> {
        super::prepare(o, c())
    }
    fn load_routine(o: &mut T) -> Result<(), Error> {
        super::load_routine(o, c())
    }
    fn unlock(o: &mut T, m: &Module, s: &[Sector]) -> Result<Regs, Error> {
        super::unlock(o, c(), m, s)
    }
    fn relock(o: &mut T, m: &Module, r: &Regs) -> Result<(), Error> {
        super::relock(o, c(), m, r)
    }
    fn erase_sector(o: &mut T, m: &Module, s: &Sector, t: Duration) -> Result<f64, Error> {
        super::erase_sector(o, c(), m, s, t)
    }
    fn program(o: &mut T, m: &Module, a: u32, b: &[u8]) -> Result<(f64, f64), Error> {
        super::program(o, c(), m, a, b)
    }
    fn target_crc(o: &mut T, a: u32, n: u32) -> Result<u32, Error> {
        super::target_crc(o, c(), a, n)
    }
    fn target_sum(o: &mut T, a: u32, n: u32) -> Result<u32, Error> {
        super::target_sum(o, c(), a, n)
    }

    fn fast() -> Once<EngineJtag<FakeE200, ModelRunner>> {
        let mut f = FakeE200::new();
        f.max_request = 1040;
        f.run_limit = 10_000_000;
        let mut dap = crate::dap::Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(EngineJtag { dap, runner: ModelRunner, off: false }, true).unwrap();
        o.halt().unwrap();
        o
    }

    #[test]
    fn shadow_and_test_space_are_refused() {
        for (a, n) in [(0x0020_0000, 8), (0x0020_3DD8, 8), (0x0040_0000, 4), (0x0040_3DE8, 8), (0x00C0_3DE8, 8), (0x000F_FFF8, 0x0010_0010)] {
            let r = check_range(a, n);
            assert!(r.is_err(), "{a:#x}+{n:#x} wasn't refused");
            let e = r.unwrap_err();
            assert!(e.contains("refused"), "{e}");
        }
        // the end of CFlash running on into the shadow sector's neighbourhood, and holes between arrays
        assert!(check_range(0x000F_FFF8, 16).is_err());
        assert!(check_range(0x0010_0000, 8).is_err());
        assert!(check_range(0x007F_FFF8, 16).is_err());
        assert!(check_range(0x0080_FFF8, 16).is_err());
        assert!(check_range(0, 0).is_err());
        // the arrays themselves are fine
        let (m, s) = check_range(0, 0x10_0000).unwrap();
        assert_eq!((m.name.as_str(), s.len()), ("CFlash", 12));
        let (m, s) = check_range(0x0080_4000, 0x4000).unwrap();
        assert_eq!((m.name.as_str(), s.len(), s[0].n), ("DFlash", 1, 1));
        // and the refusal happens before anything touches the part: flash() at the shadow writes nothing
        let mut o = fast();
        let n = o.j.dap.transport.log.len();
        let r = flash(&mut o, 0x0020_0000, &[0; 16]);
        assert!(format!("{r:?}").contains("shadow"), "{r:?}");
        assert_eq!(o.j.dap.transport.log.len(), n, "flash() at the shadow sector issued DAP commands");
        assert!(o.j.dap.transport.cflash.log.is_empty());
    }

    fn all() -> Allow {
        Allow { shadow: true, censorship: true, otp: true, lockout: true }
    }

    fn opts(allow: Allow) -> Opts {
        Opts { read_verify: false, allow }
    }

    const SH: Allow = Allow { shadow: true, censorship: false, otp: false, lockout: false };
    const FACTORY_SCC: [u8; 8] = [0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA];

    fn clean_log(o: &Once<EngineJtag<FakeE200, ModelRunner>>) {
        for log in [&o.j.dap.transport.cflash.log, &o.j.dap.transport.dflash.log] {
            assert!(log.iter().all(|l| !l.starts_with("refused") && !l.starts_with("ECC")), "{log:?}");
        }
    }

    #[test]
    fn every_area_has_its_flag() {
        assert!(check_range_allow(SHADOW, 16, Allow::default()).unwrap_err().contains("--shadow"));
        let (m, s) = check_range_allow(SHADOW, 16, SH).unwrap();
        assert_eq!((m.name.as_str(), s[0].n), ("CFlash", SHADOW_N));
        // the censorship, password and option words (and the reserved words beside them) need the louder flag
        for a in [0x0020_3DD0, 0x0020_3DD8, 0x0020_3DE0, 0x0020_3E00, 0x0020_3E18, 0x0020_3FF8] {
            let e = check_range_allow(a, 8, SH).unwrap_err();
            assert!(e.contains("--i-understand-censorship"), "{a:#x}: {e}");
            assert!(check_range_allow(a, 8, Allow { censorship: true, ..SH }).is_ok());
            assert!(check_range_allow(a, 8, Allow { censorship: true, ..Allow::default() }).is_err(), "--shadow too");
        }
        // the user area running on into them
        assert!(check_range_allow(0x0020_3DC8, 16, SH).is_err());
        assert!(check_range_allow(0x0020_3DC8, 8, SH).is_ok());
        // TestFlash's OTP areas and NV lock words
        for a in [0x0040_0000, 0x0040_1FF8, 0x0040_3D00, 0x0040_3DE8, 0x0040_3DF8, 0x0040_3E00, 0x00C0_0000, 0x00C0_3DE8, 0x00C0_3DF8, 0x00C0_3EF8] {
            let e = check_range_allow(a, 8, Allow { otp: false, ..all() }).unwrap_err();
            assert!(e.contains("--i-understand-otp"), "{a:#x}: {e}");
            let (_, s) = check_range_allow(a, 8, Allow { otp: true, ..Allow::default() }).unwrap();
            assert!(s[0].is_otp());
        }
        // reserved space and holes: refused whatever the flags
        for a in [0x0040_2000, 0x0040_3CF8, 0x0040_3F00, 0x00C0_2000, 0x00C0_3F00, 0x0010_0000, 0x0020_4000, 0x0040_4000] {
            let e = check_range_allow(a, 8, all()).unwrap_err();
            assert!(e.contains("refused"), "{a:#x}: {e}");
        }
        // one space at a time
        assert!(check_range_allow(0x000F_FFF8, 16, all()).is_err());
        assert!(check_range_allow(0x0020_3FF8, 16, all()).is_err());
    }

    #[test]
    fn censorship_decode_follows_table_5_4() {
        let c = |s0, s1| Censorship { nvpwd0: 0xFEED_FACE, nvpwd1: 0xCAFE_BEEF, nvscc0: s0, nvscc1: s1, nvpfapr: !0, nvusro: !0 };
        let f = c(0x55AA_55AA, 0x55AA_55AA);
        assert!(f.debug_open() && f.describe().contains("flash boot uncensored"), "{}", f.describe());
        let p = c(0x55AA_1234, 0x55AA_1234);
        assert!(!p.debug_open() && p.describe().contains("JTAG needs the password"), "{}", p.describe());
        let q = c(0x1234_55AA, 0x1234_55AA);
        assert!(q.debug_open() && q.describe().contains("public password"), "{}", q.describe());
        assert!(c(0x55AA_55AA, 0x55AA_55AB).describe().contains("LOCKED OUT"));
        let erased = c(!0, !0);
        assert!(!erased.debug_open() && erased.describe().contains("flash boot LOCKED OUT"));
        assert!(f.password_legal());
        assert!(!Censorship { nvpwd0: 0xFFFF_0001, ..f }.password_legal());
        assert!(!Censorship { nvpwd1: 0x0000_1234, ..f }.password_legal());
    }

    #[test]
    fn shadow_user_area_round_trip_with_the_words_erased_needs_only_shadow() {
        // as on the board: the shadow sector all ones
        let mut o = fast();
        crate::e200::swt_off(&mut o).unwrap();
        let img: Vec<u8> = (0..0x100u32).map(|i| (i * 7) as u8).collect();
        let n = o.j.dap.transport.log.len();
        let e = flash(&mut o, SHADOW + 0x100, &img).unwrap_err();
        assert!(format!("{e}").contains("--shadow"), "{e}");
        assert_eq!(o.j.dap.transport.log.len(), n, "refused before any DAP command");
        let rep = flash_with(&mut o, SHADOW + 0x100, &img, opts(SH)).unwrap();
        assert!(rep.sectors_erased.is_empty(), "blank double words: programmed in place");
        assert_eq!(rep.sectors_programmed, vec![SHADOW_N]);
        assert_eq!(o.read_bytes(SHADOW + 0x100, 0x100).unwrap(), img);
        let r = read_regs(&mut o, &cflash()).unwrap();
        assert!(r.lml & LML_TSLK != 0 && r.sll & LML_TSLK != 0, "TSLK/STSLK set again");
        // back to all ones: an erase, which the erased words allow with --shadow alone
        let rep = flash_with(&mut o, SHADOW, &vec![0xFF; 0x3DD0], opts(SH)).unwrap();
        assert_eq!(rep.sectors_erased, vec![SHADOW_N]);
        assert!(rep.sectors_programmed.is_empty());
        assert!(o.read_bytes(SHADOW, 0x4000).unwrap().iter().all(|&b| b == 0xFF));
        clean_log(&o);
    }

    #[test]
    fn a_shadow_erase_with_the_factory_words_needs_the_censorship_flag_and_keeps_them() {
        let mut o = fast();
        crate::e200::swt_off(&mut o).unwrap();
        o.j.dap.transport.poke_be(NVSCC0, &FACTORY_SCC);
        o.j.dap.transport.poke_be(NVPWD0, &[0xFE, 0xED, 0xFA, 0xCE, 0xCA, 0xFE, 0xBE, 0xEF]);
        o.j.dap.transport.poke_be(SHADOW, &[1; 8]);
        // more data in an erased double word: no erase, --shadow is enough
        let rep = flash_with(&mut o, SHADOW + 8, &[2; 8], opts(SH)).unwrap();
        assert!(rep.sectors_erased.is_empty());
        // a programmed double word changing needs an erase, which takes the words with it for a moment
        let e = format!("{}", flash_with(&mut o, SHADOW, &[3; 8], opts(SH)).unwrap_err());
        assert!(e.contains("--i-understand-censorship") && e.contains("uncensored"), "{e}");
        assert!(!o.j.dap.transport.cflash.log.iter().any(|l| l == "erase 0x00200000"), "nothing erased by the refusal");
        let rep = flash_with(&mut o, SHADOW, &[3; 8], opts(Allow { censorship: true, ..SH })).unwrap();
        assert_eq!(rep.sectors_erased, vec![SHADOW_N]);
        let c = rep.shadow.unwrap();
        assert!(c.erases && c.before == c.after && c.after.debug_open());
        assert_eq!(o.read_bytes(NVSCC0, 8).unwrap(), FACTORY_SCC.to_vec(), "the words reprogrammed");
        assert_eq!(o.read_bytes(SHADOW, 16).unwrap(), [[3u8; 8], [2u8; 8]].concat());
        clean_log(&o);
    }

    #[test]
    fn words_that_close_jtag_need_the_lockout_flag() {
        let mut o = fast();
        crate::e200::swt_off(&mut o).unwrap();
        o.j.dap.transport.poke_be(NVSCC0, &FACTORY_SCC);
        let c = Allow { censorship: true, ..SH };
        let censor = [0x55, 0xAA, 0x12, 0x34, 0x55, 0xAA, 0x12, 0x34];
        let e = format!("{}", flash_with(&mut o, NVSCC0, &censor, opts(c)).unwrap_err());
        assert!(e.contains("--i-accept-debug-lockout") && e.contains("JTAG needs the password"), "{e}");
        assert!(!o.j.dap.transport.cflash.log.iter().any(|l| l.starts_with("erase")), "nothing erased by the refusal");
        // unequal words: locked out for good, the same flag
        let e = format!("{}", flash_with(&mut o, NVSCC0, &[0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAB], opts(c)).unwrap_err());
        assert!(e.contains("--i-accept-debug-lockout") && e.contains("flash boot LOCKED OUT"), "{e}");
        let rep = flash_with(&mut o, NVSCC0, &censor, opts(Allow { lockout: true, ..c })).unwrap();
        assert!(!rep.shadow.unwrap().after.debug_open());
        assert_eq!(o.read_bytes(NVSCC0, 8).unwrap(), censor.to_vec());
        // back to the factory words: that opens JTAG, so no lockout flag
        flash_with(&mut o, NVSCC0, &FACTORY_SCC, opts(c)).unwrap();
        assert_eq!(o.read_bytes(NVSCC0, 8).unwrap(), FACTORY_SCC.to_vec());
        // --shadow alone never reaches them
        assert!(flash_with(&mut o, NVSCC0, &FACTORY_SCC, opts(SH)).is_err());
        clean_log(&o);
    }

    #[test]
    fn testflash_is_programmed_once_and_never_erased() {
        let mut o = fast();
        crate::e200::swt_off(&mut o).unwrap();
        let otp = opts(Allow { otp: true, ..Allow::default() });
        assert!(format!("{:?}", flash(&mut o, 0x0040_0000, &[0x12; 8])).contains("--i-understand-otp"));
        flash_with(&mut o, 0x0040_0000, &[0x12; 16], otp).unwrap();
        assert_eq!(o.read_bytes(0x0040_0000, 16).unwrap(), vec![0x12; 16]);
        let rep = flash_with(&mut o, 0x0040_0000, &[0x12; 16], otp).unwrap();
        assert_eq!(rep.sectors_same, vec![TEST_N], "already holds it: nothing done");
        let e = format!("{}", flash_with(&mut o, 0x0040_0008, &[0x34; 8], otp).unwrap_err());
        assert!(e.contains("one-time programmable"), "{e}");
        // an erased double word beside them still takes data; a gap of ones inside is not programmed
        let mut img = vec![0x56u8; 24];
        img[8..16].fill(0xFF);
        flash_with(&mut o, 0x0040_0010, &img, otp).unwrap();
        assert_eq!(o.read_bytes(0x0040_0010, 24).unwrap(), img);
        // the DFlash TestFlash through the DFlash controller
        flash_with(&mut o, 0x00C0_0000, &[0x9A; 8], otp).unwrap();
        assert!(o.j.dap.transport.dflash.log.iter().any(|l| l == "program 0x00c00000"));
        for log in [&o.j.dap.transport.cflash.log, &o.j.dap.transport.dflash.log] {
            assert!(!log.iter().any(|l| l.starts_with("erase")), "TestFlash erased: {log:?}");
        }
        assert!(erase_sector(&mut o, &cflash(), &check_range_allow(0x0040_0000, 8, all()).unwrap().1[0], Duration::from_secs(1)).is_err());
        clean_log(&o);
    }

    /// The part file's modules against RM rev 2 Tables 30-2 and 30-3 (sizes, addresses, lock bits) and §30.5 (the
    /// registers)
    fn rm_check(x: &C90) -> Result<(), String> {
        let cf = x.module("CFlash").ok_or("no CFlash")?;
        let kb = [32, 16, 16, 32, 32, 128, 128, 128, 128, 128, 128, 128];
        let mut a = 0;
        for (n, s) in cf.sectors.iter().enumerate() {
            let lock = match n as u32 {
                k @ 0..=5 => Lock::Low(k),
                k @ (6 | 7) => Lock::Mid(k - 6),
                k => Lock::High(k - 8),
            };
            let want = Sector { n: n as u32, addr: a, size: kb.get(n).ok_or("more than 12 CFlash sectors")? * 1024, lock };
            if *s != want {
                return Err(format!("CFlash sector {n}: {s:?}, the RM {want:?}"));
            }
            a += want.size;
        }
        if cf.sectors.len() != 12 || cf.regs != 0xC3F8_8000 || !cf.high {
            return Err(format!("CFlash: {} sectors, regs {:#x}", cf.sectors.len(), cf.regs));
        }
        let df = x.module("DFlash").ok_or("no DFlash")?;
        let want: Vec<Sector> = (0..4).map(|n| Sector { n, addr: 0x0080_0000 + n * 0x4000, size: 0x4000, lock: Lock::Low(n) }).collect();
        if df.sectors != want || df.regs != 0xC3F8_C000 || df.high {
            return Err(format!("DFlash: {:?}", df.sectors));
        }
        if x.shadow != (Span { base: SHADOW, size: 0x4000 }) || x.words.nvscc != NVSCC0 || x.words.nvpwd != NVPWD0 {
            return Err("the shadow sector or its words".into());
        }
        Ok(())
    }

    #[test]
    fn sector_tables_match_the_rm() {
        rm_check(c()).unwrap();
        let c = cflash();
        assert_eq!(c.sectors.iter().map(|s| s.size).sum::<u32>(), 0x10_0000);
        assert_eq!(c.sectors[5], Sector { n: 5, addr: 0x2_0000, size: 0x2_0000, lock: Lock::Low(5) });
        assert_eq!(c.sectors[6].lock, Lock::Mid(0));
        assert_eq!(c.sectors[8], Sector { n: 8, addr: 0x8_0000, size: 0x2_0000, lock: Lock::High(0) });
        assert_eq!(c.sectors[11].addr, 0xE_0000);
        let d = dflash();
        assert_eq!(d.sectors[3].addr, 0x0080_C000);
    }

    fn mpc_text() -> &'static str {
        crate::parts::BUILTIN.iter().find(|b| b.0 == "mpc5606b.toml").unwrap().1
    }

    /// Plant `to` for `from` in the built-in file, as a file in a --parts folder of its own
    fn planted(tag: &str, from: &str, to: &str) -> (std::path::PathBuf, Result<crate::parts::Set, String>) {
        let t = mpc_text().replacen(from, to, 1);
        assert_ne!(t, mpc_text(), "{from:?} isn't in the file");
        let dir = std::env::temp_dir().join(format!("dory-g7204-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mpc5606b.toml"), t).unwrap();
        let r = crate::parts::Set::builtin().unwrap().with_dir(dir.to_str().unwrap());
        (dir, r)
    }

    #[test]
    fn a_part_file_that_loosens_an_area_is_refused() {
        // NVSCC's area planted as needing nothing: refused when the set loads, before any command runs
        let (dir, r) = planted("nvscc", "base = 0x00203DE0\nend = 0x00203DE8\nneed = \"censorship\"", "base = 0x00203DE0\nend = 0x00203DE8\nneed = \"nothing\"");
        let e = r.expect_err("loaded");
        assert!(e.contains("0x00203de0") && e.contains("need nothing"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
        // and with the built-in file a write there is still refused without the flags
        assert!(check_range_allow(NVSCC0, 8, Allow { shadow: true, ..Allow::default() }).unwrap_err().contains("--i-understand-censorship"));
        // the shadow user area opened to no flag: refused too
        let (dir, r) = planted("shadow", "need = \"shadow\"", "need = \"nothing\"");
        assert!(r.is_err(), "loosened shadow area loaded");
        let _ = std::fs::remove_dir_all(&dir);
        // a gap (refused) given an area: refused; made stricter instead: loads, and the write is refused
        let (dir, r) = planted("gap", "base = 0x00403D00\nend = 0x00403DE8", "base = 0x00402000\nend = 0x00403DE8");
        assert!(r.expect_err("loaded").contains("need otp here, refused in the built-in"));
        let _ = std::fs::remove_dir_all(&dir);
        let (dir, r) = planted("stricter", "base = 0x00800000\nend = 0x00810000\nneed = \"nothing\"", "base = 0x00800000\nend = 0x00810000\nneed = \"refused\"");
        let set = r.unwrap();
        let x = C90::from_loaded(set.get("mpc5606b").unwrap()).unwrap();
        assert!(super::check_range(&x, 0x0080_0000, 8).unwrap_err().contains("reserved: refused"));
        let _ = std::fs::remove_dir_all(&dir);
        // the censorship words moved: refused (the guard would read the wrong words)
        let (dir, r) = planted("words", "nvscc = 0x00203DE0", "nvscc = 0x00203DD8");
        assert!(r.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_lock_bit_in_the_part_file_is_caught() {
        // sector 7 planted as M0: two sectors on one bit, refused when the file loads
        let t = mpc_text().replacen("\"M0\", \"M1\"", "\"M0\", \"M0\"", 1);
        assert!(crate::parts::PartFile::parse(&t).unwrap_err().contains("lock M0 for two sectors"));
        // the two swapped loads (each bit once), and the RM check catches it
        let t = mpc_text().replacen("\"M0\", \"M1\"", "\"M1\", \"M0\"", 1);
        let f = crate::parts::PartFile::parse(&t).unwrap();
        let e = rm_check(&C90::from_part(&f, None, false).unwrap()).unwrap_err();
        assert!(e.contains("CFlash sector 6"), "{e}");
        // a sector size wrong: the same
        let t = mpc_text().replacen("[1, 0x8000], [2, 0x4000]", "[1, 0x4000], [2, 0x4000], [1, 0x4000]", 1);
        let f = crate::parts::PartFile::parse(&t).unwrap_err();
        assert!(f.contains("13 sectors") || f.contains("size"), "{f}");
    }

    #[test]
    fn a_part_known_only_from_parts_gets_no_otp_or_censorship_write() {
        let t = mpc_text().replace("name = \"mpc5606b\"", "name = \"mympc\"").replace("0x06A4401D", "0x06A5401D").replace("0x07C1C01D", "0x07C2C01D");
        let dir = std::env::temp_dir().join(format!("dory-g7204-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mympc.toml"), t).unwrap();
        let set = crate::parts::Set::builtin().unwrap().with_dir(dir.to_str().unwrap()).unwrap();
        let x = C90::from_loaded(set.get("mympc").unwrap()).unwrap();
        assert!(x.external_only);
        let all = Allow { shadow: true, censorship: true, otp: true, lockout: true };
        for a in [NVSCC0, NVPWD0, 0x0040_0000, 0x00C0_0000] {
            let e = super::check_range_allow(&x, a, 8, all).unwrap_err();
            assert!(e.contains("known only from a --parts file"), "{a:#x}: {e}");
        }
        // the arrays and the shadow user area are as the flags say
        assert!(super::check_range_allow(&x, 0x0080_0000, 8, Allow::default()).is_ok());
        assert!(super::check_range_allow(&x, SHADOW, 8, all).is_ok());
        // the built-in part, given the same flags: allowed
        assert!(check_range_allow(NVSCC0, 8, all).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn locked_sectors_refuse_until_unlocked_and_tslk_stays() {
        let mut o = fast();
        prepare(&mut o).unwrap();
        load_routine(&mut o).unwrap();
        let m = cflash();
        let s = m.sectors[1];
        // locked at reset: the erase reports PEG 0
        let r = erase_sector(&mut o, &m, &s, Duration::from_secs(1));
        assert!(format!("{r:?}").contains("PEG 0"), "{r:?}");
        let before = unlock(&mut o, &m, &[s]).unwrap();
        let now = read_regs(&mut o, &m).unwrap();
        assert_eq!(now.lml & !LML_LME, before.lml & !2, "only sector 1's bit cleared");
        assert!(now.lml & LML_TSLK != 0 && now.sll & LML_TSLK != 0, "TSLK kept");
        erase_sector(&mut o, &m, &s, Duration::from_secs(1)).unwrap();
        relock(&mut o, &m, &before).unwrap();
        assert_eq!(read_regs(&mut o, &m).unwrap().lml & !LML_LME, before.lml & !LML_LME);
        // a part that ignores the password (the enable bit never sets) is reported, not erased
        let mut o = fast();
        o.j.dap.transport.cflash.deaf = true;
        prepare(&mut o).unwrap();
        load_routine(&mut o).unwrap();
        let r = unlock(&mut o, &m, &[s]);
        assert!(format!("{r:?}").contains("stayed locked"), "{r:?}");
        assert!(o.j.dap.transport.cflash.log.iter().all(|l| !l.starts_with("erase")));
    }

    #[test]
    fn flash_erases_programs_verifies_and_skips_what_matches() {
        let mut o = fast();
        crate::e200::swt_off(&mut o).unwrap();
        // something in sector 0 already, as on the board
        o.j.dap.transport.poke_be(0, &[0x00, 0x5A, 0x00, 0x00, 0x00, 0x00, 0x40, 0x50]);
        let img: Vec<u8> = (0..0x9000u32).map(|i| (i ^ (i >> 8)) as u8).collect();
        let rep = flash(&mut o, 0, &img).unwrap();
        assert_eq!(rep.sectors_erased, vec![0], "sector 0 held data; sector 1 was blank");
        assert_eq!(rep.sectors_programmed, vec![0, 1]);
        assert_eq!(rep.sectors_read, vec![1], "only sector 1 is partly covered: it alone is read");
        assert_eq!(o.read_bytes(0, img.len()).unwrap(), img);
        // every operation went through the controller, none at the shadow sector
        let log = &o.j.dap.transport.cflash.log;
        assert!(log.iter().all(|l| !l.starts_with("refused")), "{log:?}");
        assert!(log.iter().any(|l| l == "erase 0x00000000"));
        // locks back as they were
        let r = read_regs(&mut o, &cflash()).unwrap();
        assert_eq!(r.lml & !LML_LME, 0x0013_FFFF);
        // the same again: nothing to do
        let rep = flash(&mut o, 0, &img).unwrap();
        assert_eq!((rep.sectors_same, rep.sectors_erased.len()), (vec![0, 1], 0));
        // DFlash, a partial sector: the rest kept; and read back byte for byte as well
        o.j.dap.transport.poke_be(0x0080_0000, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let rep = flash_with(&mut o, 0x0080_0100, &[0xA5; 0x100], Opts { read_verify: true, ..Default::default() }).unwrap();
        assert!(rep.verify_s > 0.0);
        assert_eq!(o.read_bytes(0x0080_0000, 8).unwrap(), vec![1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(o.read_bytes(0x0080_0100, 0x100).unwrap(), vec![0xA5; 0x100]);
        assert!(o.j.dap.transport.dflash.log.iter().any(|l| l == "erase 0x00800000"));
    }

    #[test]
    fn the_routine_reports_a_failed_double_word() {
        let mut o = fast();
        crate::e200::swt_off(&mut o).unwrap();
        prepare(&mut o).unwrap();
        load_routine(&mut o).unwrap();
        // sector 3 (0x10000) still locked: its first double word fails, and where is reported (sector 2's
        // last 16 bytes are blank, so nothing is programmed there)
        let m = cflash();
        let mut img = vec![0xFFu8; 64];
        img[16..].fill(0);
        let r = program(&mut o, &m, 0x0000_FFF0, &img);
        let msg = format!("{r:?}");
        // the blank lead-in isn't sent: the first double word programmed is at 0x10000
        assert!(msg.contains("failed at 0x00010000") && msg.contains("6 double words left"), "{msg}");
    }

    #[test]
    fn the_target_crc_matches_flashplans() {
        let mut o = fast();
        crate::e200::swt_off(&mut o).unwrap();
        prepare(&mut o).unwrap();
        load_routine(&mut o).unwrap();
        let img: Vec<u8> = (0..300u32).map(|i| (i * 31 + 7) as u8).collect();
        o.j.dap.transport.poke_be(0x0080_0000, &img);
        assert_eq!(target_crc(&mut o, 0x0080_0000, 300).unwrap(), crc32(&img));
        assert_eq!(target_crc(&mut o, 0x0080_4000, 64).unwrap(), crc32(&[0xFF; 64]));
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926, "the standard check value");
    }

    #[test]
    fn the_target_checksum_matches_the_hosts() {
        let mut o = fast();
        crate::e200::swt_off(&mut o).unwrap();
        prepare(&mut o).unwrap();
        load_routine(&mut o).unwrap();
        let w: Vec<u32> = (0..500u32).map(|i| i.wrapping_mul(0x0101_0F0F) ^ 0xA5A5_0000).collect();
        o.write_words(c().buf(), &w).unwrap();
        assert_eq!(target_sum(&mut o, c().buf(), 500).unwrap(), checksum(&w));
        // one bit different anywhere changes it
        let mut w2 = w.clone();
        w2[321] ^= 0x0000_0100;
        assert_ne!(checksum(&w2), checksum(&w));
    }

    #[test]
    fn erase_by_number_leaves_sectors_blank() {
        let mut o = fast();
        o.j.dap.transport.poke_be(0x0080_4000, &[0; 64]);
        let (m, s) = sectors_at(c(), &[0x0080_4000]).unwrap();
        assert_eq!((m.name.as_str(), s[0].n), ("DFlash", 1));
        super::erase(&mut o, c(), &m, &s).unwrap();
        assert_eq!(o.read_bytes(0x0080_4000, 64).unwrap(), vec![0xFF; 64]);
        // not a sector's start, past the array, two modules, TestFlash
        assert!(sectors_at(c(), &[0x0080_4100]).unwrap_err().contains("not the start"));
        assert!(sectors_at(c(), &[0x0081_0000]).is_err());
        assert!(sectors_at(c(), &[0x0080_4000, 0x0000_8000]).is_err());
        assert!(sectors_at(c(), &[0x0040_0000]).is_err());
        assert_eq!(sectors_at(c(), &[SHADOW]).unwrap().1[0].n, SHADOW_N);
    }
}
