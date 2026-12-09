//! Part files (dulse-design docs/147): what `dory` knows about one die, as data. TOML, one file per die, in a
//! format this crate owns (`format = 1`); `dulsec gen dory-part` writes them from a Dulse model, or they are
//! written by hand from the manual (`source = "hand: ..."`). Rust here stays at the architecture level: a part file
//! names an `arch` and, for boundary scan, a chain `shape`, and everything that differs between parts is in the file.
//!
//! The shipped set is built into the binary ([`BUILTIN`], the files in the repository's `parts/`), so one file is the
//! whole install and the wasm build has them too. `--parts DIR` adds files or overrides one by name; a part picked
//! from there says `external`. A file is refused when it has a key this format doesn't know, a format other than
//! [`FORMAT`], or a value that can't be right (an unaligned register address, a field value outside its mask, a pin
//! op on a register the order doesn't list). Two files that claim one IDCODE, or one SWD identity, are an error in
//! the set, which [`Set::check`] finds and a test runs on the built-in set.
//!
//! Picking a part from the target (§147.3), stopping at the first step that rules a file out: the JTAG chain's
//! IDCODEs (version nibble ignored); over SWD the DPIDR and the outer ROM table's designer and part; then the reads
//! the file lists, only when those matched (so ST's ID register is never read on another vendor's part).

use crate::pins::{FieldOp, Pin, PinList, PinOps};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The one format this build reads. A change regenerates every file in the same commit.
pub const FORMAT: u32 = 1;

/// The shipped part files: (file name, text)
pub const BUILTIN: &[(&str, &str)] = &[("stm32f42x.toml", include_str!("../../parts/stm32f42x.toml")), ("mpc5606b.toml", include_str!("../../parts/mpc5606b.toml")), ("stm32f40x.toml", include_str!("../../parts/stm32f40x.toml")), ("stm32l562.toml", include_str!("../../parts/stm32l562.toml")), ("mpc5777c.toml", include_str!("../../parts/mpc5777c.toml"))];

/// An IDCODE with its version nibble cleared
pub fn idcode_key(id: u32) -> u32 {
    id & 0x0FFF_FFFF
}

// ------------------------------------------------------------------ the file

/// Picks the Rust for a part: the debug architecture
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Arch {
    /// ADIv5, a MEM-AP, a Cortex-M core
    CortexM,
    /// An e200 core behind an MPC56xx JTAGC and its OnCE
    E200,
}

impl Arch {
    pub fn name(self) -> &'static str {
        match self {
            Arch::CortexM => "cortex-m",
            Arch::E200 => "e200",
        }
    }
}

/// The JTAG chain a boundary-scan adapter knows (src/bscan/adi_tap.rs, src/bscan/e200_jtagc.rs)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    /// An Arm JTAG-DP and a boundary-scan TAP on one chain; the opcodes and cells from the part's BSDL
    AdiJtagdpPlusBoundaryTap,
    /// One TAP shared by the JTAGC and the e200 OnCE; the opcodes from this file
    E200JtagcOnce,
}

impl Shape {
    pub fn name(self) -> &'static str {
        match self {
            Shape::AdiJtagdpPlusBoundaryTap => "adi-jtagdp-plus-boundary-tap",
            Shape::E200JtagcOnce => "e200-jtagc-once",
        }
    }
}

fn not_run() -> String {
    "not run".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartFile {
    pub format: u32,
    pub part: Part,
    pub identify: Identify,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debug: Option<DebugSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Memory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub survey: Option<Survey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<Trace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads: Option<Reads>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<Pins>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bscan: Option<Bscan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash: Option<Flash>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash_c55: Option<FlashC55>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<BusSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clocks: Option<Clocks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety: Option<Safety>,
    #[serde(default)]
    pub edma: Option<Edma>,
}

/// The safety blocks `dory e200 safety` reads (an MPC5777C): where they are, and the names of the FCCU's NCF
/// channels and the ERM's channels, by number
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Safety {
    pub fccu: u32,
    pub erm: u32,
    /// ERM channels in use (the ERM has SR0-SR2: channels 0-19)
    pub erm_channels: u32,
    pub siu_rsr: u32,
    pub siu_lockstep: u32,
    pub pmc: u32,
    /// CMU_0's base; CMU_n at `cmu + n * cmu_step`
    pub cmu: u32,
    pub cmu_step: u32,
    pub cmus: u32,
    /// What each CMU monitors, by number (RM Table 19-6), for `safety --armed`
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cmu_names: Vec<String>,
    /// SIU_ECCEIR, the ECC error injection word, read by `safety --armed` (G9563)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siu_ecceir: Option<u32>,
    /// NCF names, by channel number
    pub ncf: Vec<String>,
    /// ERM channel names, by channel number
    pub erm_names: Vec<String>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
    /// NCFs Dory's own operations set on this part, and by what (G8777): `e200 safety` says so under each
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probe_sets: Vec<ProbeSet>,
    /// More read-only status words `safety` reads and `--panel` shows, a line a block (G8779): STCU2 results,
    /// PCU and XBIC error reports, SSCM. Reads only: none of these is written
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub status: Vec<StatusReg>,
    /// A block whose status words aren't read while a gate word has a mask bit set (a halted module bus-errors)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub status_gates: Vec<StatusGate>,
}

/// Skip `block`'s status words when the word at `addr` has any `mask` bit set; `why` says what that means
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusGate {
    pub block: String,
    pub name: String,
    pub addr: u32,
    pub mask: u32,
    pub why: String,
}

/// One read-only status word: its block (the panel's line), name and address
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusReg {
    pub block: String,
    pub name: String,
    pub addr: u32,
}

/// One NCF a Dory operation sets
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeSet {
    pub ncf: u32,
    pub by: String,
}

/// The eDMA instances `dory e200 edma` reads (an MPC5777C)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edma {
    /// (name, base), e.g. ("eDMA_A", 0xFFF44000)
    pub instances: Vec<(String, u32)>,
    pub channels: u32,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

/// The named behaviours in Rust a part file can ask for (docs/147 §147.5, Q5): logic data can't say, at the family
/// level, each with its numbers from the file. Each says why it isn't data. The count shows in `dory parts list`.
pub const BEHAVIOURS: &[(&str, &str)] = &[
    ("mpc560xb-me-cgm", "an MPC560xB's system clock: ME_GS's clock select, and on the FMPLL the crystal x NDIV / IDF / ODF (a formula; no expression language for one)"),
    ("mpc5777c-siu-plldig", "an MPC5777C's core clock: SIU_SYSDIV's source (or SIU_PCSIFR's, under the PCS) and divider, PLL0 and PLL1 from PLLDIG's dividers and PLL1's fraction (formulas; no expression language for one)"),
    ("stm32f4-rcc", "an STM32F4's bus clocks for `dory bus` (docs/152 W10): RCC_CFGR's SWS and prescalers, and on the PLL PLLCFGR's M, N and P (a formula; no expression language for one)"),
    ("mpc56-censorship", "an MPC56xx shadow-sector write checked against RM Table 5-4: whether the new censorship words leave JTAG open (safety logic)"),
];

/// The clock readers and the registers each needs in `[clocks] regs`, by name
pub const CLOCK_READERS: &[(&str, &[&str])] = &[("mpc560xb-me-cgm", &["me_gs", "fmpll_cr"]), ("mpc5777c-siu-plldig", &["sysdiv", "pcsifr", "plldig"])];

/// How `dory` works out the core clock (`--khz auto` on an e200, `dory e200 clocks`): a named behaviour and its
/// registers
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clocks {
    /// one of [`BEHAVIOURS`]
    pub reader: String,
    /// the crystal, as fitted on the usual board (`DORY_FXOSC_HZ` for another)
    pub fxosc_hz: u32,
    /// The reader's registers by the names [`CLOCK_READERS`] gives: on an MPC560xB ME_GS (S_SYSCLK, bits 3:0) and
    /// FMPLL_CR (IDF, ODF, NDIV); on an MPC5777C SIU_SYSDIV, SIU_PCSIFR and PLLDIG's base
    pub regs: BTreeMap<String, u32>,
    /// STM_CR; STM_CNT is the next word (for the measured clock)
    pub stm: u32,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

impl PartFile {
    /// The named behaviours this file uses, by name
    pub fn behaviours(&self) -> Vec<&str> {
        let mut v = vec![];
        v.extend(self.clocks.as_ref().map(|c| c.reader.as_str()));
        v.extend(self.flash.as_ref().and_then(|f| f.guard.as_deref()));
        v
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    /// what `--part` takes: lower case, digits, `-` and `_`
    pub name: String,
    /// for people: "STM32F42x/43x"
    pub title: String,
    pub arch: Arch,
    /// "dulsec gen dory-part, dulse COMMIT, MODEL HASH" or "hand: MANUAL"
    pub source: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identify {
    /// IDCODEs that name this part on a JTAG chain (version nibble ignored). Only ones no other part has: an Arm
    /// JTAG-DP's 0x?BA00477 is on every Cortex-M and names none.
    #[serde(default)]
    pub jtag: Vec<u32>,
    /// over SWD: the DPIDR, when it narrows things down
    #[serde(default)]
    pub dpidr: Option<u32>,
    /// over SWD: the outer ROM table's designer (JEP106) and part
    #[serde(default)]
    pub rom: Option<Rom>,
    /// reads made only when the steps above matched; every one free of read effects (the cite says so)
    #[serde(default)]
    pub reads: Vec<IdRead>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rom {
    pub designer: u16,
    pub part: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdRead {
    pub addr: u32,
    pub mask: u32,
    pub value: u32,
    pub what: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DebugSection {
    /// the chain, nearest TDO first (CMSIS-DAP's order)
    #[serde(default)]
    pub jtag: Vec<TapDesc>,
    /// an e200's OnCE TAP: what the chain reads as while the JTAGC has handed it over (ACCESS_AUX_TAP_ONCE), which
    /// a Test-Logic-Reset doesn't undo on the MPC5606BK. Its JTAG ID names the part too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub once: Option<TapDesc>,
    #[serde(default)]
    pub aps: Vec<ApDesc>,
    /// a pin that holds the TAP in reset until it is at its level (the MPC5777C's JCOMP): nothing answers on the
    /// chain without it, so it has to be wired to a free Dory pin and named with `--tap-enable GPn`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tap_enable: Option<TapEnable>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TapEnable {
    /// the part's name for the pin
    pub pin: String,
    /// "high" or "low": the level that lets the TAP out of reset
    pub level: String,
    pub what: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TapDesc {
    pub idcode: u32,
    pub ir_len: u8,
    pub what: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApDesc {
    pub index: u8,
    pub kind: String,
    pub core: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memory {
    #[serde(default)]
    pub flash: Vec<Region>,
    #[serde(default)]
    pub ram: Vec<Region>,
    /// a PC in here is the vendor's boot code, not the user's image
    #[serde(default)]
    pub boot_rom: Option<Region>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub name: String,
    pub base: u32,
    /// bytes; with `sectors` it must be their sum
    #[serde(default)]
    pub size: Option<u32>,
    /// [count, bytes] runs, lowest address first
    #[serde(default)]
    pub sectors: Vec<[u32; 2]>,
    #[serde(default)]
    pub what: String,
}

impl Region {
    pub fn len(&self) -> u64 {
        match self.size {
            Some(s) => s as u64,
            None => self.sectors.iter().map(|s| s[0] as u64 * s[1] as u64).sum(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains(&self, a: u32) -> bool {
        (self.base as u64..self.base as u64 + self.len()).contains(&(a as u64))
    }
}

/// Named reads `dory check` decodes when this part is picked (docs/147 Q2): a field, its named values, and which of
/// them is a finding. No expressions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Survey {
    #[serde(default)]
    pub read: Vec<SurveyRead>,
    #[serde(default = "not_run")]
    pub checked: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurveyRead {
    pub name: String,
    pub addr: u32,
    pub fields: Vec<SurveyField>,
    pub cite: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurveyField {
    pub name: String,
    /// "15:8" or "3"
    pub bits: String,
    /// value ("0xAA", "5") to its meaning
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// the meaning of any value `values` doesn't name
    #[serde(default)]
    pub other: Option<String>,
    /// the meanings that are findings
    #[serde(default)]
    pub finding: Vec<String>,
    /// printed after the number when no value names it ("KB")
    #[serde(default)]
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    /// field writes that route SWO to its pin
    #[serde(default)]
    pub swo_enable: Vec<NamedOp>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

/// What a memory read (`dory read`, `dory peek`) sets on the target first and puts back after
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reads {
    /// field writes made before the read, each put back after if it changed anything (the F4's DBGMCU_CR, G7100)
    #[serde(default)]
    pub setup: Vec<NamedOp>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

/// How `dory flash` programs this part (docs/147 §147.6): a routine with FLM's entry points, run in target RAM. The
/// sectors are `[memory] flash`'s, cross-checked against the routine's own table when the set loads.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flash {
    /// a file in parts/flash/ (built in), or beside the part file for one from `--parts DIR`
    pub routine: String,
    /// the supply `routine` is for, in mV, [lowest, highest] (an STM32F4's PSIZE: RM0090 §3.6.2 Table 13). With
    /// none, the routine is taken for any supply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vdd_mv: Option<[u32; 2]>,
    /// routines for other supplies, tried in order when the supply is outside `vdd_mv` (G7208)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alt: Vec<AltRoutine>,
    /// the supply this file takes the board to have when `dory flash --vdd` doesn't say; a board at another supply
    /// passes --vdd, or has its own part file in --parts
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supply_mv: Option<u32>,
    /// field writes made while dory flash runs, put back after, as `[reads] setup` (the F4's DBG_IWDG_STOP: the IWDG
    /// stopped while the core is halted between routine calls, G7207)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setup: Vec<NamedOp>,
    /// where the routine, its stack and two buffers go
    pub ram: RamUse,
    /// `Init`'s clk argument: the core clock after a reset, in Hz
    #[serde(default)]
    pub clock_hz: u32,
    /// the plan leaves out pages that are all erased, this many bytes each
    #[serde(default = "default_page")]
    pub page: u32,
    /// a read giving the flash size in KB: `[memory] flash` is cut to it (an STM32's FLASH_SIZE)
    #[serde(default)]
    pub size_kb: Option<SizeRead>,
    /// e200: the named behaviour that checks a shadow-sector write (one of [`BEHAVIOURS`])
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<String>,
    /// e200: where the shadow sector keeps the censorship, password and option words
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub censorship: Option<CensorshipWords>,
    /// e200: the flash modules (a C90LC each), one per `[memory] flash` region
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module: Vec<FlashModule>,
    /// e200: every area of the flash space a write could aim at, lowest first, and what it needs. A gap between two
    /// is refused, as is an area with need `refused`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub area: Vec<FlashArea>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

fn default_page() -> u32 {
    256
}

/// How `dory flash` programs a C55FMC flash (an MPC5777C's, RM ch. 26): from the host over Nexus, no routine in
/// RAM (flash_c55.rs). A part has this or `[flash]`, not both. The blocks are `[memory] flash`'s sectors.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlashC55 {
    /// the controller: MCR; LOCK0-3 at +0x10, SEL0-3 at +0x38, OPP0-3 at +0x80
    pub regs: u32,
    /// PASS_LCSTAT: nothing is erased or programmed unless its LIFE field (bits 2:0) says Customer Delivery (011)
    pub lcstat: u32,
    /// the erase blocks, one entry per `[memory] flash` region that has them
    pub blocks: Vec<C55Blocks>,
    /// every area of the flash space a write could aim at, lowest first: need `nothing` (blocks this file names) or
    /// `refused` (never written, with what it is)
    pub area: Vec<FlashArea>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

/// A `[memory] flash` region's blocks and their lock bits
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct C55Blocks {
    pub region: String,
    /// one per sector, lowest first: "R.B", LOCKR/SELR/OPPR bit B (value 1 << B, B counted from the LSB)
    pub locks: Vec<String>,
}

/// A C55 lock name: "2.31" -> (2, 31)
pub fn c55_lock(s: &str) -> Result<(u8, u32), String> {
    let bad = || format!("lock {s:?}: register 0-3, a dot, bit 0-31");
    let (r, b) = s.split_once('.').ok_or_else(bad)?;
    let (r, b): (u8, u32) = (r.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
    if r > 3 || b > 31 {
        return Err(bad());
    }
    Ok((r, b))
}

/// The shadow sector's configuration words (MPC56xx RM ch. 5 and 30): the user area ends at `user_end`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CensorshipWords {
    pub user_end: u32,
    /// NVPWD0 then NVPWD1
    pub nvpwd: u32,
    /// NVSCC0 then NVSCC1
    pub nvscc: u32,
    pub nvpfapr: u32,
    pub nvusro: u32,
}

/// An address range, base and size in bytes
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub base: u32,
    pub size: u32,
}

impl Span {
    pub fn end(&self) -> u64 {
        self.base as u64 + self.size as u64
    }
}

/// One C90LC flash module: its `[memory] flash` region, its registers, each sector's lock bit, and the shadow sector
/// and TestFlash block it programs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlashModule {
    pub region: String,
    /// MCR; LML, HBL, SLL, LMS, HBS after it
    pub regs: u32,
    /// one per sector, lowest first: `Ln` (LML/SLL bit n, 0-15), `Mn` (bit 16 + n, 0-1), `Hn` (HBL bit n)
    pub locks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<Span>,
}

/// A routine for another supply range
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AltRoutine {
    pub routine: String,
    pub vdd_mv: [u32; 2],
}

/// What a write to an area needs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Need {
    /// a user array: no flag
    Nothing,
    /// the shadow sector's user area: `--shadow`
    Shadow,
    /// the censorship, password and option words: `--shadow --i-understand-censorship`
    Censorship,
    /// one-time programmable: `--i-understand-otp`
    Otp,
    /// reserved: never written
    Refused,
}

impl Need {
    /// How strict: an external file may only raise it (§147.5). Censorship and OTP are different flags, one rank.
    pub fn rank(self) -> u32 {
        match self {
            Need::Nothing => 0,
            Need::Shadow => 1,
            Need::Censorship | Need::Otp => 2,
            Need::Refused => 3,
        }
    }

    /// `self` is `other` or stricter
    pub fn at_least(self, other: Need) -> bool {
        self == other || self == Need::Refused || self.rank() > other.rank()
    }

    pub fn name(self) -> &'static str {
        match self {
            Need::Nothing => "nothing",
            Need::Shadow => "shadow",
            Need::Censorship => "censorship",
            Need::Otp => "otp",
            Need::Refused => "refused",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlashArea {
    pub base: u32,
    /// the first address past it
    pub end: u32,
    pub need: Need,
    pub what: String,
}

/// A lock name: `L3` -> ('L', 3)
pub fn lock_name(s: &str) -> Result<(char, u32), String> {
    let bad = || format!("lock {s:?}: L, M or H and a bit number");
    let k = s.chars().next().ok_or_else(bad)?;
    let n: u32 = s[k.len_utf8()..].parse().map_err(|_| bad())?;
    let max = match k {
        'L' => 15,
        'M' => 1,
        'H' => 31,
        _ => return Err(bad()),
    };
    if n > max {
        return Err(format!("lock {s:?}: {k} goes to {max}"));
    }
    Ok((k, n))
}

/// The need of every byte under `a` against `b` (a gap is `refused`): the first range where `a` is looser, if any
pub fn looser(a: &[FlashArea], b: &[FlashArea]) -> Option<(u32, u32, Need, Need)> {
    let need = |v: &[FlashArea], x: u64| v.iter().find(|r| (r.base as u64) <= x && x < r.end as u64).map(|r| r.need).unwrap_or(Need::Refused);
    let mut cuts: Vec<u64> = a.iter().chain(b).flat_map(|r| [r.base as u64, r.end as u64]).collect();
    cuts.sort();
    cuts.dedup();
    for w in cuts.windows(2) {
        let (na, nb) = (need(a, w[0]), need(b, w[0]));
        if !na.at_least(nb) {
            return Some((w[0] as u32, w[1] as u32, na, nb));
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RamUse {
    pub base: u32,
    pub size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SizeRead {
    pub addr: u32,
    /// "31:16"
    pub bits: String,
}

impl SizeRead {
    pub fn decode(&self, word: u32) -> u32 {
        let (hi, lo) = bit_range(&self.bits).unwrap_or((31, 0));
        let w = word >> lo;
        if hi - lo >= 31 {
            w
        } else {
            w & ((1u32 << (hi - lo + 1)) - 1)
        }
    }
}

/// docs/152 W10: what `dory bus` needs to run a bus on the chip's own peripherals, from a routine in its RAM
/// (`routine`, the entry points uart_tx, i2c_xfer, i2c_scan, spi_xfer: host/flash/stm32f4_bus.c)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusSection {
    pub routine: String,
    /// where the routine, its stack, the job and the bytes go; saved first and put back after
    pub ram: RamUse,
    pub clock: BusClock,
    pub gpio: GpioLayout,
    /// written for the run and put back after (the IWDG frozen while halted)
    #[serde(default)]
    pub setup: Vec<NamedOp>,
    pub ports: Vec<BusPort>,
    #[serde(default)]
    pub periph: Vec<Periph>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusClock {
    /// a named behaviour ([`BEHAVIOURS`]): stm32f4-rcc
    pub kind: String,
    pub rcc: u32,
    pub hsi_hz: u32,
}

/// A GPIO port's register offsets
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpioLayout {
    pub moder: u32,
    pub otyper: u32,
    pub ospeedr: u32,
    pub pupdr: u32,
    pub odr: u32,
    /// AFRL; AFRH follows it
    pub afr: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusPort {
    /// the letter: pins are P<name><n>
    pub name: String,
    pub base: u32,
    /// its clock
    pub enable: Op,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BusKind {
    Uart,
    I2c,
    Spi,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Periph {
    pub name: String,
    pub kind: BusKind,
    pub base: u32,
    /// apb1 or apb2: which prescaler its clock comes through
    pub clock: String,
    pub enable: Op,
    /// its registers (offsets) in put-back order; the last turns it on, so it's written 0 first
    pub save: Vec<u32>,
    pub pins: Vec<PeriphPin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeriphPin {
    pub pin: String,
    /// TX; SCL, SDA; SCK, MISO, MOSI
    pub signal: String,
    pub af: u8,
}

/// The shipped flash routines: (file name, bytes)
pub const BUILTIN_ROUTINES: &[(&str, &[u8])] = &[("stm32f4.flm", include_bytes!("../../parts/flash/stm32f4.flm")), ("mpc56.json", include_bytes!("../../parts/flash/mpc56.json")), ("stm32f4-x8.flm", include_bytes!("../../parts/flash/stm32f4-x8.flm")), ("stm32f4-bus.elf", include_bytes!("../../parts/flash/stm32f4-bus.elf"))];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Op {
    pub addr: u32,
    pub mask: u32,
    pub value: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedOp {
    pub addr: u32,
    pub mask: u32,
    pub value: u32,
    pub what: String,
}

/// The part's half of the pin checks, pad by pad (docs/147 Q3); the board's half is a board file ([`Board`])
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pins {
    /// written before anything else and put back last (the ports' clock enables)
    #[serde(default)]
    pub setup: Vec<Op>,
    /// the order the pin registers are written in within a step (a level before the mode)
    pub registers: Vec<u32>,
    pub pin: Vec<PinDef>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinDef {
    pub name: String,
    /// the input register and the pin's bit in it
    pub read: u32,
    pub bit: u8,
    pub pull_up: Vec<Op>,
    pub pull_down: Vec<Op>,
    pub drive_high: Vec<Op>,
    pub drive_low: Vec<Op>,
    /// an input with no pull (docs/152 W8): written by `scripts/part_pins_from_list.py --float RULE`
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub float: Vec<Op>,
    /// what the debug wire or the clock uses the pin for ([`ROLES`])
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    /// the BSDL's port name when it isn't `name` ("PAD_20")
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    /// the weak pulls don't take on this pad (G6798): a level read under them says nothing
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_pull: bool,
}

/// The roles a pin can have
pub const ROLES: &[&str] = &["swdio", "swclk", "swo", "tck", "tms", "tdi", "tdo", "ntrst", "osc_in", "osc_out", "boot"];

/// The debug wire a check runs over: its pins are left alone
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    Swd,
    Jtag,
}

impl Wire {
    pub fn roles(self) -> &'static [&'static str] {
        match self {
            Wire::Swd => &["swdio", "swclk"],
            Wire::Jtag => &["tck", "tms", "tdi", "tdo", "ntrst"],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Wire::Swd => "swd",
            Wire::Jtag => "jtag",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bscan {
    pub shape: Shape,
    /// the boundary TAP's IR length, where the file gives the opcodes
    #[serde(default)]
    pub ir_len: Option<usize>,
    /// the loadable instructions, from the reference manual (an e200 JTAGC), in the manual's order; empty when
    /// the BSDL gives them
    #[serde(default)]
    pub opcodes: Vec<NamedOpcode>,
    /// instructions the manual lists that a boundary-scan command never loads, and why
    #[serde(default)]
    pub not_loaded: Vec<NotLoaded>,
    /// behaviours the checks need to know: "sample-turns-pulls-off", "extest-resets-mcu", and
    /// "siul-frozen-after-debug-reset" (an MPC560xB: the SIUL runs only once the mode entry module is told to)
    #[serde(default)]
    pub quirks: Vec<String>,
    /// where the cell map comes from: "bsdl" (the user's vendor file), "measured"
    pub cells: String,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedOpcode {
    pub name: String,
    pub opcode: u64,
}

impl Bscan {
    pub fn opcode(&self, name: &str) -> Option<u64> {
        self.opcodes.iter().find(|o| o.name == name).map(|o| o.opcode)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotLoaded {
    pub name: String,
    pub opcode: u64,
    pub why: String,
}

pub const QUIRKS: &[&str] = &["sample-turns-pulls-off", "extest-resets-mcu", "siul-frozen-after-debug-reset"];

/// "15:8" or "3" to (high, low)
pub fn bit_range(s: &str) -> Result<(u32, u32), String> {
    let p = |x: &str| x.trim().parse::<u32>().map_err(|_| format!("bits {s:?}: not HIGH:LOW or a bit number"));
    let (hi, lo) = match s.split_once(':') {
        Some((h, l)) => (p(h)?, p(l)?),
        None => (p(s)?, p(s)?),
    };
    if hi < lo || hi > 31 {
        return Err(format!("bits {s:?}: not a range in 31:0"));
    }
    Ok((hi, lo))
}

/// A number written as a TOML key ("0xAA", "170")
pub fn key_num(s: &str) -> Result<u64, String> {
    let t = s.trim().replace('_', "");
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(h) => u64::from_str_radix(h, 16),
        None => t.parse(),
    }
    .map_err(|_| format!("{s:?} is not a number"))
}

impl SurveyField {
    /// (field value, its meaning, whether that meaning is a finding)
    pub fn decode(&self, word: u32) -> (u32, Option<String>, bool) {
        let (hi, lo) = bit_range(&self.bits).unwrap_or((31, 0));
        let w = hi - lo + 1;
        let v = if w == 32 { word } else { (word >> lo) & ((1 << w) - 1) };
        let named = self.values.iter().find(|(k, _)| key_num(k).ok() == Some(v as u64)).map(|(_, m)| m.clone());
        let meaning = named.or_else(|| self.other.clone());
        let finding = meaning.as_ref().is_some_and(|m| self.finding.contains(m));
        (v, meaning, finding)
    }
}

fn op_ok(where_: &str, addr: u32, mask: u32, value: u32) -> Result<(), String> {
    if !addr.is_multiple_of(4) {
        return Err(format!("{where_}: address {addr:#010x} is not word aligned"));
    }
    if mask == 0 {
        return Err(format!("{where_}: mask 0 at {addr:#010x} changes nothing"));
    }
    if value & !mask != 0 {
        return Err(format!("{where_}: value {value:#x} has bits outside mask {mask:#x} at {addr:#010x}"));
    }
    Ok(())
}

/// A routine by file name: beside an external part file first, then the built-in ones
pub fn routine_named(name: &str, part_path: Option<&str>) -> Result<Vec<u8>, String> {
    if let Some(p) = part_path {
        let beside = std::path::Path::new(p).with_file_name(name);
        let beside = beside.to_string_lossy();
        if crate::vfs::exists(&beside) {
            return crate::vfs::read(&beside).map_err(|e| format!("{beside}: {e}"));
        }
    }
    BUILTIN_ROUTINES.iter().find(|(n, _)| *n == name).map(|(_, b)| b.to_vec()).ok_or_else(|| format!("[flash] routine {name}: not built in, and not beside the part file"))
}

impl PartFile {
    /// Parse and check one file
    pub fn parse(text: &str) -> Result<PartFile, String> {
        let f: PartFile = toml::from_str(text).map_err(|e| e.to_string().trim_end().to_string())?;
        f.validate()?;
        Ok(f)
    }

    /// Everything that can be checked without a target
    pub fn validate(&self) -> Result<(), String> {
        if self.format != FORMAT {
            return Err(format!("format {}: this dory reads format {FORMAT} only", self.format));
        }
        let n = &self.part.name;
        if n.is_empty() || !n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
            return Err(format!("part name {n:?}: lower case letters, digits, - and _ only"));
        }
        let id = &self.identify;
        if id.jtag.is_empty() && id.rom.is_none() && id.dpidr.is_none() {
            return Err("[identify]: no jtag IDCODE, dpidr or rom: nothing could pick this part".into());
        }
        if !id.reads.is_empty() && id.rom.is_none() && id.dpidr.is_none() {
            return Err("[identify] reads: only made after dpidr or rom matched, and neither is given".into());
        }
        for r in &id.reads {
            op_ok(&format!("[identify] read {}", r.what), r.addr, r.mask, r.value)?;
        }
        if let Some(d) = &self.debug {
            for t in &d.jtag {
                if !(2..=32).contains(&t.ir_len) {
                    return Err(format!("[debug] TAP {:#010x}: IR length {}", t.idcode, t.ir_len));
                }
            }
            if let Some(t) = &d.tap_enable {
                if t.level != "high" && t.level != "low" {
                    return Err(format!("[debug] tap_enable {}: level {:?}, not \"high\" or \"low\"", t.pin, t.level));
                }
            }
        }
        if let Some(m) = &self.memory {
            for r in m.flash.iter().chain(&m.ram).chain(&m.boot_rom) {
                let s: u64 = r.sectors.iter().map(|s| s[0] as u64 * s[1] as u64).sum();
                match (r.size, r.sectors.is_empty()) {
                    (None, true) => return Err(format!("[memory] {}: no size or sectors", r.name)),
                    (Some(z), false) if z as u64 != s => return Err(format!("[memory] {}: size {z:#x} but the sectors add to {s:#x}", r.name)),
                    _ => {}
                }
                if r.base as u64 + r.len() > 1 << 32 {
                    return Err(format!("[memory] {}: runs past 0xFFFFFFFF", r.name));
                }
            }
        }
        if let Some(s) = &self.survey {
            for r in &s.read {
                if !r.addr.is_multiple_of(4) {
                    return Err(format!("[survey] {}: address {:#010x} is not word aligned", r.name, r.addr));
                }
                for f in &r.fields {
                    let (hi, lo) = bit_range(&f.bits).map_err(|e| format!("[survey] {}.{}: {e}", r.name, f.name))?;
                    for k in f.values.keys() {
                        let v = key_num(k).map_err(|e| format!("[survey] {}.{}: {e}", r.name, f.name))?;
                        if v >> (hi - lo + 1) != 0 {
                            return Err(format!("[survey] {}.{}: value {k} doesn't fit in bits {}", r.name, f.name, f.bits));
                        }
                    }
                    for x in &f.finding {
                        if !f.values.values().any(|m| m == x) && f.other.as_ref() != Some(x) {
                            return Err(format!("[survey] {}.{}: finding {x:?} is none of its values", r.name, f.name));
                        }
                    }
                }
            }
        }
        if let Some(t) = &self.trace {
            for o in &t.swo_enable {
                op_ok(&format!("[trace] {}", o.what), o.addr, o.mask, o.value)?;
            }
        }
        if let Some(r) = &self.reads {
            for o in &r.setup {
                op_ok(&format!("[reads] {}", o.what), o.addr, o.mask, o.value)?;
            }
        }
        if let Some(p) = &self.pins {
            for o in &p.setup {
                op_ok("[pins] setup", o.addr, o.mask, o.value)?;
            }
            for d in &p.pin {
                if !d.read.is_multiple_of(4) {
                    return Err(format!("[pins] {}: read {:#010x} is not word aligned", d.name, d.read));
                }
                for (w, ops) in [("pull_up", &d.pull_up), ("pull_down", &d.pull_down), ("drive_high", &d.drive_high), ("drive_low", &d.drive_low)] {
                    for o in ops {
                        op_ok(&format!("[pins] {} {w}", d.name), o.addr, o.mask, o.value)?;
                    }
                }
                if let Some(r) = d.roles.iter().find(|r| !ROLES.contains(&r.as_str())) {
                    return Err(format!("[pins] {}: role {r:?} (one of {})", d.name, ROLES.join(", ")));
                }
            }
            self.pin_list(None, None).map_err(|e| format!("[pins] {e}"))?;
        }
        if let Some(b) = &self.bscan {
            if !["bsdl", "measured"].contains(&b.cells.as_str()) {
                return Err(format!("[bscan] cells {:?}: bsdl or measured", b.cells));
            }
            if let Some(q) = b.quirks.iter().find(|q| !QUIRKS.contains(&q.as_str())) {
                return Err(format!("[bscan] quirk {q:?} (one of {})", QUIRKS.join(", ")));
            }
            match b.shape {
                Shape::E200JtagcOnce => {
                    let len = b.ir_len.ok_or("[bscan] e200-jtagc-once: ir_len is needed")?;
                    for need in ["IDCODE", "SAMPLE", "EXTEST", "BYPASS"] {
                        if b.opcode(need).is_none() {
                            return Err(format!("[bscan] opcodes: no {need}"));
                        }
                    }
                    for (n, &v) in b.opcodes.iter().map(|x| (&x.name, &x.opcode)).chain(b.not_loaded.iter().map(|x| (&x.name, &x.opcode))) {
                        if v >> len != 0 {
                            return Err(format!("[bscan] {n} = {v:#b} doesn't fit in the {len}-bit IR"));
                        }
                    }
                    if let Some(x) = b.not_loaded.iter().find(|x| b.opcodes.iter().any(|o| o.opcode == x.opcode)) {
                        return Err(format!("[bscan] {} ({:#b}) is both loadable and not loaded", x.name, x.opcode));
                    }
                    if self.part.arch != Arch::E200 {
                        return Err("[bscan] e200-jtagc-once on a part whose arch isn't e200".into());
                    }
                }
                Shape::AdiJtagdpPlusBoundaryTap => {
                    if !b.opcodes.is_empty() || b.ir_len.is_some() {
                        return Err("[bscan] adi-jtagdp-plus-boundary-tap: the opcodes come from the BSDL, not this file".into());
                    }
                }
            }
        }
        if let Some(c) = &self.clocks {
            let Some((_, need)) = CLOCK_READERS.iter().find(|r| r.0 == c.reader) else {
                return Err(format!("[clocks] reader {:?}: not a clock reader dory has ({})", c.reader, CLOCK_READERS.iter().map(|r| r.0).collect::<Vec<_>>().join(", ")));
            };
            let have: Vec<&str> = c.regs.keys().map(|k| k.as_str()).collect();
            if have != need.iter().copied().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>() {
                return Err(format!("[clocks] regs {}: the reader {} reads {}", have.join(", "), c.reader, need.join(", ")));
            }
            for (n, a) in c.regs.iter().map(|(n, a)| (n.as_str(), *a)).chain([("stm", c.stm)]) {
                if !a.is_multiple_of(4) {
                    return Err(format!("[clocks] {n} {a:#010x}: not word aligned"));
                }
            }
            if c.fxosc_hz == 0 {
                return Err("[clocks] fxosc_hz 0".into());
            }
        }
        if let Some(b) = &self.bus {
            let r = &b.routine;
            if r.is_empty() || r.contains(['/', '\\']) || r.starts_with('.') {
                return Err(format!("[bus] routine {r:?}: a file name, no path"));
            }
            if b.clock.kind != "stm32f4-rcc" {
                return Err(format!("[bus] clock kind {:?}: stm32f4-rcc is the only one", b.clock.kind));
            }
            let m = self.memory.as_ref().ok_or("[bus] with no [memory]: its ram is [memory] ram's")?;
            let end = b.ram.base as u64 + b.ram.size as u64;
            if !b.ram.base.is_multiple_of(8) || b.ram.size < 0x1000 || !m.ram.iter().any(|r| r.base <= b.ram.base && end <= r.base as u64 + r.len()) {
                return Err(format!("[bus] ram {:#010x}+{:#x}: 8-byte aligned, 4 KB at least, inside one [memory] ram region", b.ram.base, b.ram.size));
            }
            let names: std::collections::BTreeSet<&str> = self.pins.as_ref().map(|p| p.pin.iter().map(|d| d.name.as_str()).collect()).unwrap_or_default();
            for p in &b.periph {
                if p.clock != "apb1" && p.clock != "apb2" {
                    return Err(format!("[bus] {}: clock {:?}, apb1 or apb2", p.name, p.clock));
                }
                if p.save.is_empty() {
                    return Err(format!("[bus] {}: no registers to save", p.name));
                }
                let want: &[&str] = match p.kind {
                    BusKind::Uart => &["TX"],
                    BusKind::I2c => &["SCL", "SDA"],
                    BusKind::Spi => &["SCK", "MISO", "MOSI"],
                };
                for q in &p.pins {
                    if !want.contains(&q.signal.as_str()) || q.af > 15 {
                        return Err(format!("[bus] {} {}: {} AF{} (a {:?} has {}, AF0-15)", p.name, q.pin, q.signal, q.af, p.kind, want.join(", ")));
                    }
                    if !names.is_empty() && !names.contains(q.pin.as_str()) {
                        return Err(format!("[bus] {} {}: not one of [pins]'s", p.name, q.pin));
                    }
                    if !b.ports.iter().any(|o| q.pin.len() > 2 && q.pin[1..2] == o.name) {
                        return Err(format!("[bus] {} {}: its port isn't in [bus] ports", p.name, q.pin));
                    }
                }
            }
        }
        if let Some(f) = &self.flash {
            let r = &f.routine;
            if r.is_empty() || r.contains(['/', '\\']) || r.starts_with('.') {
                return Err(format!("[flash] routine {r:?}: a file name, no path"));
            }
            if !f.page.is_power_of_two() || f.page < 4 {
                return Err(format!("[flash] page {}: a power of two, 4 or more", f.page));
            }
            let m = self.memory.as_ref().ok_or("[flash] with no [memory]: the sectors are [memory] flash's")?;
            if m.flash.is_empty() {
                return Err("[flash] with no [memory] flash regions".into());
            }
            if !f.ram.base.is_multiple_of(8) || f.ram.size < 0x1000 {
                return Err(format!("[flash] ram {:#010x}+{:#x}: 8-byte aligned and 4 KB at least", f.ram.base, f.ram.size));
            }
            let end = f.ram.base as u64 + f.ram.size as u64;
            if !m.ram.iter().any(|r| r.base <= f.ram.base && end <= r.base as u64 + r.len()) {
                return Err(format!("[flash] ram {:#010x}-{:#010x} is not inside one [memory] ram region", f.ram.base, end - 1));
            }
            if let Some(s) = &f.size_kb {
                bit_range(&s.bits).map_err(|e| format!("[flash] size_kb: {e}"))?;
                if !s.addr.is_multiple_of(4) {
                    return Err(format!("[flash] size_kb: address {:#010x} is not word aligned", s.addr));
                }
            }
            match self.part.arch {
                Arch::CortexM => {
                    if f.guard.is_some() || f.censorship.is_some() || !f.module.is_empty() || !f.area.is_empty() {
                        return Err("[flash] guard, censorship, module and area are an e200's (a Cortex-M's routine is an FLM)".into());
                    }
                }
                Arch::E200 => self.validate_c90(f, m)?,
            }
        }
        if let Some(f) = &self.flash_c55 {
            self.validate_c55(f)?;
        }
        Ok(())
    }

    /// `[flash_c55]`: an e200's, without `[flash]`; each block region a `[memory] flash` region with sectors and a
    /// lock each, no lock twice; the areas in order, `nothing` only over named blocks
    fn validate_c55(&self, f: &FlashC55) -> Result<(), String> {
        if self.part.arch != Arch::E200 || self.flash.is_some() {
            return Err("[flash_c55] is an e200's, and a part has it or [flash], not both".into());
        }
        let m = self.memory.as_ref().ok_or("[flash_c55] with no [memory]: the blocks are [memory] flash's sectors")?;
        if !f.regs.is_multiple_of(4) || !f.lcstat.is_multiple_of(4) {
            return Err(format!("[flash_c55] regs {:#010x}, lcstat {:#010x}: word aligned", f.regs, f.lcstat));
        }
        if f.blocks.is_empty() || f.area.is_empty() {
            return Err("[flash_c55] needs its blocks and [[flash_c55.area]] entries".into());
        }
        let mut seen = vec![];
        let mut spans = vec![];
        for b in &f.blocks {
            let r = m.flash.iter().find(|r| r.name == b.region).ok_or_else(|| format!("[flash_c55] blocks {:?}: not a [memory] flash region", b.region))?;
            let n: u32 = r.sectors.iter().map(|s| s[0]).sum();
            if n == 0 || b.locks.len() != n as usize {
                return Err(format!("[flash_c55] blocks {}: {} locks for {n} sectors", b.region, b.locks.len()));
            }
            for l in &b.locks {
                let k = c55_lock(l).map_err(|e| format!("[flash_c55] blocks {}: {e}", b.region))?;
                if seen.contains(&k) {
                    return Err(format!("[flash_c55] blocks {}: lock {l} for two blocks", b.region));
                }
                seen.push(k);
            }
            spans.push((r.base as u64, r.base as u64 + r.len()));
        }
        let mut at = 0u64;
        for a in &f.area {
            if (a.base as u64) < at || a.end <= a.base || !a.base.is_multiple_of(8) || !a.end.is_multiple_of(8) {
                return Err(format!("[[flash_c55.area]] {:#010x}..{:#010x} ({}): 8-byte aligned, lowest first, not overlapping", a.base, a.end, a.what));
            }
            at = a.end as u64;
            match a.need {
                Need::Refused => {}
                Need::Nothing if spans.iter().any(|&(s, e)| s <= a.base as u64 && a.end as u64 <= e) => {}
                Need::Nothing => return Err(format!("[[flash_c55.area]] {:#010x}..{:#010x} ({}): need nothing outside the block regions", a.base, a.end, a.what)),
                n => return Err(format!("[[flash_c55.area]] {:#010x}..{:#010x}: need {}; a C55 area is nothing or refused", a.base, a.end, n.name())),
            }
        }
        Ok(())
    }

    /// An e200's `[flash]`: the modules against `[memory] flash`, the areas in order, the censorship words where the
    /// areas say they are
    fn validate_c90(&self, f: &Flash, m: &Memory) -> Result<(), String> {
        if f.clock_hz != 0 || f.size_kb.is_some() {
            return Err("[flash] clock_hz and size_kb are a Cortex-M's".into());
        }
        match f.guard.as_deref() {
            Some("mpc56-censorship") => {}
            Some(g) => return Err(format!("[flash] guard {g:?}: not a guard dory has (mpc56-censorship)")),
            None => return Err("[flash] on an e200 needs guard = \"mpc56-censorship\": the shadow sector's words are checked in Rust".into()),
        }
        let c = f.censorship.ok_or("[flash] on an e200 needs censorship (the shadow sector's words)")?;
        if f.module.is_empty() || f.area.is_empty() {
            return Err("[flash] on an e200 needs its [[flash.module]] and [[flash.area]] entries".into());
        }
        for md in &f.module {
            let r = m.flash.iter().find(|r| r.name == md.region).ok_or_else(|| format!("[[flash.module]] region {:?}: not a [memory] flash region", md.region))?;
            if r.sectors.is_empty() {
                return Err(format!("[[flash.module]] {}: its [memory] flash region has no sectors", md.region));
            }
            let n: u32 = r.sectors.iter().map(|s| s[0]).sum();
            if md.locks.len() != n as usize {
                return Err(format!("[[flash.module]] {}: {} lock names for {n} sectors", md.region, md.locks.len()));
            }
            for (k, l) in md.locks.iter().enumerate() {
                lock_name(l).map_err(|e| format!("[[flash.module]] {}: {e}", md.region))?;
                if md.locks[..k].contains(l) {
                    return Err(format!("[[flash.module]] {}: lock {l} for two sectors", md.region));
                }
            }
            if !md.regs.is_multiple_of(4) {
                return Err(format!("[[flash.module]] {}: regs {:#010x} not word aligned", md.region, md.regs));
            }
            for s in md.shadow.iter().chain(&md.test) {
                if !s.base.is_multiple_of(8) || s.size == 0 || !s.size.is_multiple_of(8) {
                    return Err(format!("[[flash.module]] {}: {:#010x}+{:#x}: 8-byte aligned, not empty", md.region, s.base, s.size));
                }
            }
        }
        if f.module.iter().filter(|x| x.shadow.is_some()).count() != 1 {
            return Err("[[flash.module]]: one module, and only one, has the shadow sector".into());
        }
        let mut at = 0u64;
        for a in &f.area {
            if (a.base as u64) < at || a.end <= a.base || !a.base.is_multiple_of(8) || !a.end.is_multiple_of(8) {
                return Err(format!("[[flash.area]] {:#010x}..{:#010x} ({}): 8-byte aligned, lowest first, not overlapping", a.base, a.end, a.what));
            }
            at = a.end as u64;
            let inside = |s: &Span| s.base <= a.base && a.end as u64 <= s.end();
            let (ok, place) = match a.need {
                Need::Nothing => (m.flash.iter().any(|r| r.base <= a.base && a.end as u64 <= r.base as u64 + r.len()), "the [memory] flash regions"),
                Need::Shadow | Need::Censorship => (f.module.iter().filter_map(|x| x.shadow.as_ref()).any(inside), "the shadow sector"),
                Need::Otp => (f.module.iter().filter_map(|x| x.test.as_ref()).any(inside), "a module's test block"),
                Need::Refused => (true, ""),
            };
            if !ok {
                return Err(format!("[[flash.area]] {:#010x}..{:#010x} ({}): need {} outside {place}", a.base, a.end, a.what, a.need.name()));
            }
        }
        let sh = f.module.iter().find_map(|x| x.shadow).unwrap();
        let need_at = |x: u32| f.area.iter().find(|r| r.base <= x && x < r.end).map(|r| r.need).unwrap_or(Need::Refused);
        if !(sh.base < c.user_end && (c.user_end as u64) < sh.end()) {
            return Err(format!("[flash] censorship user_end {:#010x}: not inside the shadow sector", c.user_end));
        }
        for (n, a, len) in [("nvpwd", c.nvpwd, 8u32), ("nvscc", c.nvscc, 8), ("nvpfapr", c.nvpfapr, 4), ("nvusro", c.nvusro, 4)] {
            if a < c.user_end || a as u64 + len as u64 > sh.end() || !a.is_multiple_of(4) {
                return Err(format!("[flash] censorship {n} {a:#010x}: between user_end and the shadow sector's end, word aligned"));
            }
            if (a..a + len).step_by(4).any(|x| need_at(x) != Need::Censorship) {
                return Err(format!("[flash] censorship {n} {a:#010x}: in an area that doesn't need censorship (its [[flash.area]] says {})", need_at(a).name()));
            }
        }
        if let Some(a) = f.area.iter().find(|a| a.need == Need::Shadow && a.end > c.user_end) {
            return Err(format!("[[flash.area]] {:#010x}..{:#010x}: need shadow past user_end {:#010x}", a.base, a.end, c.user_end));
        }
        Ok(())
    }

    /// Known from an external file only: no built-in file has this part's name (§147.5: no OTP or censorship write)
    pub fn only_external(&self, origin: &Origin) -> bool {
        *origin == Origin::External && !BUILTIN.iter().any(|(_, t)| PartFile::parse(t).is_ok_and(|b| b.part.name == self.part.name))
    }

    /// The routine `[flash]` names, as bytes: beside an external part file first, then the built-in ones
    pub fn routine_bytes(&self, part_path: Option<&str>) -> Result<Vec<u8>, String> {
        let f = self.flash.as_ref().ok_or_else(|| format!("{}: the part file has no [flash] section", self.part.name))?;
        routine_named(&f.routine, part_path)
    }

    /// The routine for a supply of `vdd` mV (else the file's `supply_mv`): `routine` when its `vdd_mv` holds it,
    /// else the first `alt` that does. Refused when none does, or when the routine has a range and nothing says the
    /// supply (G7208: an F4 erased x32 below 2.7 V may read back right and not keep it).
    pub fn pick_routine(&self, vdd: Option<u32>) -> Result<String, String> {
        let f = self.flash.as_ref().ok_or_else(|| format!("{}: the part file has no [flash] section", self.part.name))?;
        let Some(r) = f.vdd_mv else {
            return Ok(f.routine.clone());
        };
        let ranges = std::iter::once((&f.routine, r)).chain(f.alt.iter().map(|a| (&a.routine, a.vdd_mv)));
        let all = ranges.clone().map(|(n, r)| format!("{n} {}-{} mV", r[0], r[1])).collect::<Vec<_>>().join(", ");
        let v = vdd.or(f.supply_mv).ok_or_else(|| format!("[flash] routines by supply ({all}) and nothing says this board's: pass --vdd MV"))?;
        ranges.clone().find(|(_, r)| (r[0]..=r[1]).contains(&v)).map(|(n, _)| n.clone()).ok_or_else(|| format!("no [flash] routine for a {v} mV supply ({all})"))
    }

    /// The flash sectors, as (address, size), lowest first, cut to `size_kb` when given (a part with less flash
    /// than its die: the size counts from the first sector, so a 1 MB F42x gets bank 1 only, as RM0090 has it)
    pub fn flash_sectors(&self, size_kb: Option<u32>) -> Vec<(u32, u32)> {
        let mut v = vec![];
        for r in self.memory.iter().flat_map(|m| &m.flash) {
            if r.sectors.is_empty() {
                v.push((r.base, r.size.unwrap_or(0)));
                continue;
            }
            let mut a = r.base;
            for s in &r.sectors {
                for _ in 0..s[0] {
                    v.push((a, s[1]));
                    a = a.wrapping_add(s[1]);
                }
            }
        }
        v.sort();
        if let Some(kb) = size_kb {
            let mut left = kb as u64 * 1024;
            v.retain(|s| {
                let keep = left >= s.1 as u64;
                if keep {
                    left -= s.1 as u64;
                } else {
                    left = 0;
                }
                keep
            });
        }
        v
    }

    /// The part's sectors against its routine's FlashDevice table: every sector one the routine has, same start and
    /// size (a wrong size in either file shows here, not on the board), and the RAM big enough for the code
    pub fn check_routine(&self, flm: &crate::flm::Flm) -> Result<(), String> {
        let f = self.flash.as_ref().ok_or("no [flash]")?;
        let theirs = flm.device.sector_list();
        for (a, n) in self.flash_sectors(None) {
            if !theirs.contains(&(a, n)) {
                return Err(format!("[memory] flash sector {a:#010x}+{n:#x} is not a sector of the routine's table ({})", flm.device.name));
            }
        }
        if flm.device.val_empty != 0xFF {
            return Err(format!("the routine ({}): erased value {:#04x}; the plan only knows 0xFF", flm.device.name, flm.device.val_empty));
        }
        crate::flash::RamLayout::new(f.ram, flm).map(|_| ()).map_err(|e| format!("[flash] ram: {e}"))
    }

    /// The pin a name or BSDL port names
    pub fn pin(&self, name: &str) -> Option<&PinDef> {
        let p = self.pins.as_ref()?;
        p.pin.iter().find(|d| d.name.eq_ignore_ascii_case(name.trim())).or_else(|| p.pin.iter().find(|d| d.port.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(name.trim()))))
    }

    /// The BSDL's port for a pin (its `port`, else its name)
    pub fn bsdl_port(&self, name: &str) -> String {
        self.pin(name).and_then(|d| d.port.clone()).unwrap_or_else(|| name.to_string())
    }

    /// The pin checks' list: every pin of the part, the board file's limits on top ([`Board`]), and the pins of
    /// `wire` left alone. With no board file every pin is pulled and the floating ones driven (docs/147 §147.7).
    pub fn pin_list(&self, board: Option<&Board>, wire: Option<Wire>) -> Result<PinList, String> {
        let p = self.pins.as_ref().ok_or_else(|| format!("{}: no [pins] in the part file", self.part.name))?;
        if let Some(b) = board {
            for r in &b.rows {
                if !p.pin.iter().any(|d| d.name.eq_ignore_ascii_case(&r.pin)) {
                    return Err(format!("board file row {}: {} is not a pin of {}", r.line, r.pin, self.part.name));
                }
            }
        }
        let op = |o: &Op| FieldOp { addr: o.addr, mask: o.mask, value: o.value };
        let ops = |v: &[Op]| v.iter().map(op).collect::<Vec<_>>();
        let mut nets: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(b) = board {
            for r in b.rows.iter().filter(|r| !r.net.is_empty()) {
                *nets.entry(r.net.clone()).or_default() += 1;
            }
        }
        let pins = p
            .pin
            .iter()
            .map(|d| {
                let row = board.and_then(|b| b.rows.iter().find(|r| r.pin.eq_ignore_ascii_case(&d.name)));
                let why = row.map(|r| if r.why.is_empty() { r.net.clone() } else { r.why.clone() }).unwrap_or_default();
                let wire_role = match wire {
                    Some(w) => d.roles.iter().find(|r| w.roles().contains(&r.as_str())).map(|r| (w, r)),
                    None => None,
                };
                let skip = match (wire_role, row) {
                    (Some((w, r)), _) => Some(format!("{}: the debug wire is {}", r.to_ascii_uppercase(), w.name())),
                    (None, Some(r)) if r.test == Test::Skip => Some(why.clone()),
                    _ => None,
                };
                Pin {
                    name: d.name.clone(),
                    read: d.read,
                    bit: d.bit,
                    ops: PinOps { pull_up: ops(&d.pull_up), pull_down: ops(&d.pull_down), drive_high: ops(&d.drive_high), drive_low: ops(&d.drive_low), float: ops(&d.float) },
                    never_drive: row.filter(|r| r.test == Test::Pull && skip.is_none()).map(|_| why.clone()),
                    skip,
                    expect: row.filter(|r| !r.expect.is_empty()).map(|r| r.expect.clone()),
                    expect_why: row.filter(|r| !r.expect.is_empty()).map(|_| why.clone()),
                    net: row.filter(|r| nets.get(&r.net).is_some_and(|&k| k > 1)).map(|r| r.net.clone()),
                    label: row.map(|r| if r.net.is_empty() || r.why.is_empty() { format!("{}{}", r.net, r.why) } else { format!("{}: {}", r.net, r.why) }).unwrap_or_default(),
                }
            })
            .collect();
        let l = PinList {
            part: self.part.name.clone(),
            source: format!("part file {} ({}){}", self.part.name, p.cite, board.map(|b| format!(", board file {}", b.source)).unwrap_or_default()),
            setup: ops(&p.setup),
            registers: p.registers.clone(),
            pins,
        };
        l.check()?;
        Ok(l)
    }
}

// ------------------------------------------------------------------ the board's half (docs/147 §147.7)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Test {
    /// pulled, and driven when it floats
    Yes,
    /// pulled and read only
    Pull,
    /// not touched
    Skip,
}

#[derive(Debug, Clone)]
pub struct BoardRow {
    pub line: usize,
    pub pin: String,
    pub test: Test,
    /// pins with the same net are joined on the board; a net no other row names is only a label
    pub net: String,
    /// the classes the board allows ("F|L")
    pub expect: String,
    pub why: String,
}

/// A board file: CSV with a header naming the columns `pin`, `test` and any of `net`, `expect`, `why`; `#` lines are
/// comments, a field with a comma in it is quoted. Written by hand, or by `dulsec` from a Dulse board's `[pinscan]`.
#[derive(Debug, Clone)]
pub struct Board {
    pub source: String,
    pub rows: Vec<BoardRow>,
}

impl Board {
    pub fn parse(text: &str, source: &str) -> Result<Board, String> {
        let mut lines = text.lines().enumerate().map(|(k, l)| (k + 1, l.trim())).filter(|(_, l)| !l.is_empty() && !l.starts_with('#'));
        let (_, head) = lines.next().ok_or("empty board file")?;
        let head: Vec<String> = split_csv(head).into_iter().map(|h| h.to_ascii_lowercase()).collect();
        if let Some(h) = head.iter().find(|h| !["pin", "test", "net", "expect", "why"].contains(&h.as_str())) {
            return Err(format!("column {h:?}: the columns are pin, test, net, expect, why"));
        }
        let col = |n: &str| head.iter().position(|h| h == n);
        let (pc, tc) = (col("pin").ok_or("no pin column")?, col("test").ok_or("no test column")?);
        let mut rows: Vec<BoardRow> = vec![];
        for (line, l) in lines {
            let f = split_csv(l);
            let get = |i: Option<usize>| i.and_then(|i| f.get(i)).cloned().unwrap_or_default();
            let test = match get(Some(tc)).as_str() {
                "yes" => Test::Yes,
                "pull" => Test::Pull,
                "skip" => Test::Skip,
                t => return Err(format!("line {line}: test {t:?} (yes, pull or skip)")),
            };
            let pin = get(Some(pc));
            if rows.iter().any(|r| r.pin.eq_ignore_ascii_case(&pin)) {
                return Err(format!("line {line}: {pin} is named twice"));
            }
            rows.push(BoardRow { line, pin, test, net: get(col("net")), expect: get(col("expect")), why: get(col("why")) });
        }
        Ok(Board { source: source.into(), rows })
    }
}

fn split_csv(l: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    for c in l.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

// ------------------------------------------------------------------ the set

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Builtin,
    External,
}

#[derive(Debug, Clone)]
pub struct Loaded {
    pub file: PartFile,
    pub origin: Origin,
    /// the file's name (built in) or path (external)
    pub path: String,
}

/// The part files `dory` knows this run
#[derive(Debug, Clone, Default)]
pub struct Set {
    pub parts: Vec<Loaded>,
}

/// Which part, how it was picked: one line when a command connects, and the JSON's `part`
#[derive(Debug, Clone, Serialize)]
pub struct Picked {
    pub name: String,
    pub title: String,
    pub part_source: Origin,
    /// what the target read as ("IDCODE 0x06a4401d", "DEV_ID 0x419 at 0xe0042000"), or `--part`
    pub by: String,
}

impl Picked {
    pub fn line(&self) -> String {
        format!("part {} ({}){}", self.name, self.by, if self.part_source == Origin::External { ", from --parts" } else { "" })
    }
}

impl Set {
    /// The built-in files, checked
    pub fn builtin() -> Result<Set, String> {
        let mut s = Set::default();
        for (name, text) in BUILTIN {
            let file = PartFile::parse(text).map_err(|e| format!("built-in {name}: {e}"))?;
            s.parts.push(Loaded { file, origin: Origin::Builtin, path: name.to_string() });
        }
        s.check()?;
        Ok(s)
    }

    /// One more file; a file with the same part name replaces the one there
    pub fn add(&mut self, file: PartFile, origin: Origin, path: &str) {
        self.parts.retain(|l| l.file.part.name != file.part.name);
        self.parts.push(Loaded { file, origin, path: path.to_string() });
    }

    /// Every `*.toml` in `dir` added as external, then the set checked
    pub fn with_dir(mut self, dir: &str) -> Result<Set, String> {
        let rd = std::fs::read_dir(dir).map_err(|e| format!("--parts {dir}: {e}"))?;
        let mut paths: Vec<std::path::PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
        paths.sort();
        if paths.is_empty() {
            return Err(format!("--parts {dir}: no .toml files"));
        }
        for p in paths {
            let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            let f = PartFile::parse(&text).map_err(|e| format!("{}: {e}", p.display()))?;
            self.add(f, Origin::External, &p.display().to_string());
        }
        self.check()?;
        Ok(self)
    }

    /// No two parts with one name, no two that claim one IDCODE, no two with one SWD identity
    pub fn check(&self) -> Result<(), String> {
        for l in &self.parts {
            if let Some(f) = &l.file.flash {
                let path = (l.origin == Origin::External).then_some(l.path.as_str());
                let bytes = l.file.routine_bytes(path)?;
                match l.file.part.arch {
                    Arch::CortexM => {
                        let flm = crate::flm::Flm::parse(&bytes).map_err(|e| format!("{}: routine {}: {e}", l.path, f.routine))?;
                        l.file.check_routine(&flm).map_err(|e| format!("{}: {e}", l.path))?;
                        for a in &f.alt {
                            let b = routine_named(&a.routine, path).map_err(|e| format!("{}: {e}", l.path))?;
                            let flm = crate::flm::Flm::parse(&b).map_err(|e| format!("{}: routine {}: {e}", l.path, a.routine))?;
                            l.file.check_routine(&flm).map_err(|e| format!("{}: routine {}: {e}", l.path, a.routine))?;
                        }
                        for r in f.vdd_mv.iter().chain(f.alt.iter().map(|a| &a.vdd_mv)) {
                            if r[0] > r[1] || r[0] < 1000 {
                                return Err(format!("{}: [flash] vdd_mv {:?}: [lowest, highest] in mV", l.path, r));
                            }
                        }
                        if !f.alt.is_empty() && f.vdd_mv.is_none() {
                            return Err(format!("{}: [flash] alt routines need the main routine's vdd_mv", l.path));
                        }
                    }
                    Arch::E200 => {
                        let r = crate::flash_mpc56::Routine::parse(&bytes).map_err(|e| format!("{}: routine {}: {e}", l.path, f.routine))?;
                        r.fits(f.ram).map_err(|e| format!("{}: [flash] ram: {e}", l.path))?;
                    }
                }
                if l.origin == Origin::External {
                    stricter_than_builtin(&l.file).map_err(|e| format!("{}: {e}", l.path))?;
                }
            }
        }
        for (k, a) in self.parts.iter().enumerate() {
            for b in &self.parts[k + 1..] {
                let (fa, fb) = (&a.file, &b.file);
                if fa.part.name == fb.part.name {
                    return Err(format!("{} and {} are both part {}", a.path, b.path, fa.part.name));
                }
                let claims = |f: &PartFile| f.identify.jtag.iter().copied().chain(once_id(f)).collect::<Vec<u32>>();
                if let Some(id) = claims(fa).iter().find(|x| claims(fb).iter().any(|y| idcode_key(**x) == idcode_key(*y))) {
                    return Err(format!("{} ({}) and {} ({}) both claim IDCODE {id:#010x}", a.path, fa.part.name, b.path, fb.part.name));
                }
                let swd = |f: &PartFile| (f.identify.rom.is_some() || f.identify.dpidr.is_some()).then(|| (f.identify.dpidr, f.identify.rom, f.identify.reads.clone()));
                if let (Some(x), Some(y)) = (swd(fa), swd(fb)) {
                    if x == y {
                        return Err(format!("{} ({}) and {} ({}) have one SWD identity (DPIDR, ROM table, reads)", a.path, fa.part.name, b.path, fb.part.name));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&Loaded> {
        self.parts.iter().find(|l| l.file.part.name.eq_ignore_ascii_case(name))
    }

    pub fn names(&self) -> Vec<&str> {
        self.parts.iter().map(|l| l.file.part.name.as_str()).collect()
    }

    /// The part an IDCODE names, if one does
    pub fn by_idcode(&self, id: u32) -> Option<&Loaded> {
        self.parts.iter().find(|l| l.file.identify.jtag.iter().any(|&x| idcode_key(x) == idcode_key(id)))
    }

    /// The part whose e200 OnCE TAP has this JTAG ID ([`DebugSection::once`])
    pub fn by_once_id(&self, id: u32) -> Option<&Loaded> {
        self.parts.iter().find(|l| once_id(&l.file).is_some_and(|x| idcode_key(x) == idcode_key(id)))
    }

    /// True when the IDCODE is an e200 part's JTAGC, or its OnCE TAP left selected: nothing on the Arm path may be
    /// sent to it (the JTAGC's IR is 5 bits like an STM32's boundary TAP, but 01010 there is a factory-debug code;
    /// the OnCE's IR is the 10-bit OnCE command)
    pub fn is_e200(&self, id: u32) -> bool {
        self.by_idcode(id).or_else(|| self.by_once_id(id)).is_some_and(|l| l.file.part.arch == Arch::E200)
    }

    /// The part for a JTAG chain: `forced` (`--part`), else the one the IDCODEs name. Errs when two different parts
    /// are named; Ok(None) when none is.
    pub fn pick_jtag(&self, ids: &[u32], forced: Option<&str>) -> Result<Option<(&Loaded, Picked)>, String> {
        if let Some(n) = forced {
            return self.forced(n, &format!("the chain read IDCODEs {}", hexes(ids))).map(Some);
        }
        let mut found: Vec<(&Loaded, u32)> = vec![];
        for &id in ids {
            if let Some(l) = self.by_idcode(id) {
                if !found.iter().any(|f| std::ptr::eq(f.0, l)) {
                    found.push((l, id));
                }
            }
        }
        // no JTAGC answered, but one OnCE did: the part, with the TAP left handed over
        if let ([], [id]) = (found.as_slice(), ids) {
            if let Some(l) = self.by_once_id(*id) {
                return Ok(Some((l, picked(l, format!("OnCE JTAG ID {id:#010x}: the e200 OnCE TAP left selected, the JTAGC not answering")))));
            }
        }
        match found.as_slice() {
            [] => Ok(None),
            [(l, id)] => Ok(Some((l, picked(l, format!("IDCODE {id:#010x}"))))),
            _ => Err(format!("the chain's IDCODEs ({}) name more than one part ({}); --part picks one", hexes(ids), found.iter().map(|f| f.0.file.part.name.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }

    /// The part over SWD: the DPIDR and ROM table first, then each remaining file's reads through `read`
    pub fn pick_swd(&self, dpidr: u32, rom: Option<Rom>, forced: Option<&str>, read: &mut dyn FnMut(u32) -> Result<u32, String>) -> Result<Option<(&Loaded, Picked)>, String> {
        let seen = format!("DPIDR {dpidr:#010x}{}", rom.map(|r| format!(", ROM table designer {:#05x} part {:#05x}", r.designer, r.part)).unwrap_or_default());
        if let Some(n) = forced {
            return self.forced(n, &format!("the target read {seen}")).map(Some);
        }
        let mut hits = vec![];
        // each address is read once: parts of one family share the ID register (the F42x and F40x DBGMCU_IDCODE)
        let mut got: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
        for l in &self.parts {
            let id = &l.file.identify;
            if id.rom.is_none() && id.dpidr.is_none() {
                continue;
            }
            if id.dpidr.is_some_and(|d| d != dpidr) || id.rom.is_some_and(|r| Some(r) != rom) {
                continue;
            }
            let mut by = vec![];
            let mut ok = true;
            for r in &id.reads {
                let v = match got.get(&r.addr) {
                    Some(v) => *v,
                    None => {
                        let v = read(r.addr)?;
                        got.insert(r.addr, v);
                        v
                    }
                };
                if v & r.mask != r.value {
                    ok = false;
                    break;
                }
                by.push(format!("{} {:#x} at {:#010x}", r.what, r.value, r.addr));
            }
            if ok {
                let by = if by.is_empty() { seen.clone() } else { by.join(", ") };
                hits.push((l, by));
            }
        }
        match hits.len() {
            0 => Ok(None),
            1 => {
                let (l, by) = hits.remove(0);
                Ok(Some((l, picked(l, by))))
            }
            _ => Err(format!("{seen}: more than one part file matches ({}); --part picks one", hits.iter().map(|h| h.0.file.part.name.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }

    fn forced(&self, name: &str, seen: &str) -> Result<(&Loaded, Picked), String> {
        let l = self.get(name).ok_or_else(|| format!("--part {name}: no such part file (dory parts list: {})", self.names().join(", ")))?;
        Ok((l, picked(l, format!("--part {name}; {seen}"))))
    }
}

/// docs/147 §147.5: an external file with a built-in part's name can add areas or make one's need stricter, never
/// loosen one, and keeps the built-in guard and censorship words
fn stricter_than_builtin(f: &PartFile) -> Result<(), String> {
    let Some(b) = BUILTIN.iter().filter_map(|(_, t)| PartFile::parse(t).ok()).find(|b| b.part.name == f.part.name) else {
        return Ok(());
    };
    if let (Some(bf), Some(ef)) = (&b.flash_c55, &f.flash_c55) {
        if let Some((s, e, mine, theirs)) = looser(&ef.area, &bf.area) {
            return Err(format!("[[flash_c55.area]] {s:#010x}..{e:#010x}: need {} here, {} in the built-in {}: a part file from --parts can make an area stricter, never looser", mine.name(), theirs.name(), f.part.name));
        }
    }
    let (Some(bf), Some(ef)) = (&b.flash, &f.flash) else {
        return Ok(());
    };
    if bf.area.is_empty() {
        return Ok(());
    }
    if let Some((s, e, mine, theirs)) = looser(&ef.area, &bf.area) {
        return Err(format!("[[flash.area]] {s:#010x}..{e:#010x}: need {} here, {} in the built-in {}: a part file from --parts can make an area stricter, never looser", mine.name(), theirs.name(), f.part.name));
    }
    if ef.censorship != bf.censorship || ef.guard != bf.guard {
        return Err(format!("[flash] censorship and guard: as the built-in {} has them (they decide what the guard checks)", f.part.name));
    }
    Ok(())
}

fn once_id(f: &PartFile) -> Option<u32> {
    f.debug.as_ref().and_then(|d| d.once.as_ref()).map(|t| t.idcode)
}

fn picked(l: &Loaded, by: String) -> Picked {
    Picked { name: l.file.part.name.clone(), title: l.file.part.title.clone(), part_source: l.origin.clone(), by }
}

fn hexes(ids: &[u32]) -> String {
    if ids.is_empty() {
        return "none".into();
    }
    ids.iter().map(|i| format!("{i:#010x}")).collect::<Vec<_>>().join(" ")
}

static ACTIVE: OnceLock<Set> = OnceLock::new();

/// The set this run uses: the built-in files, or what [`install`] put there (`--parts DIR`)
pub fn active() -> &'static Set {
    ACTIVE.get_or_init(|| Set::builtin().expect("the built-in part files load (tests in src/parts.rs)"))
}

/// Use `s` for this run. Once only, before anything asks for [`active`].
pub fn install(s: Set) -> Result<(), String> {
    ACTIVE.set(s).map_err(|_| "the part set was already in use".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f429() -> String {
        BUILTIN[0].1.to_string()
    }

    #[test]
    fn the_builtin_set_loads_and_has_no_double_claims() {
        let s = Set::builtin().unwrap();
        assert_eq!(s.names(), ["stm32f42x", "mpc5606b", "stm32f40x", "stm32l562", "mpc5777c"]);
        assert!(s.is_e200(0x06A4_401D));
        assert!(s.is_e200(0x16A4_401D), "another mask revision");
        assert!(!s.is_e200(0x0641_9041));
        assert!(!s.is_e200(0x4BA0_0477));
        // the OnCE TAP left selected (G7032/G7064): still e200, so no SWD and no Arm path on it
        assert!(s.is_e200(0x07C1_C01D));
        let (l, p) = s.pick_jtag(&[0x07C1_C01D], None).unwrap().unwrap();
        assert_eq!(l.file.part.name, "mpc5606b");
        assert!(p.by.contains("OnCE TAP left selected"), "{}", p.by);
        // as one TAP among others it names nothing
        assert!(s.pick_jtag(&[0x07C1_C01D, 0x4BA0_0477], None).unwrap().is_none());
    }

    #[test]
    fn an_once_id_claimed_twice_fails_the_set() {
        let mut s = Set::builtin().unwrap();
        let mpc = BUILTIN[1].1.replace("name = \"mpc5606b\"", "name = \"mpc5604b\"").replace("jtag = [0x06A4401D]", "jtag = [0x06A4201D]");
        s.add(PartFile::parse(&mpc).unwrap(), Origin::External, "mpc5604b.toml");
        assert!(s.check().unwrap_err().contains("both claim IDCODE 0x07c1c01d"));
    }

    #[test]
    fn two_files_claiming_one_idcode_fail_the_set() {
        let mut s = Set::builtin().unwrap();
        // a second file for the same die under another name: the set refuses it
        let twin = f429().replace("name = \"stm32f42x\"", "name = \"stm32f43x\"");
        s.add(PartFile::parse(&twin).unwrap(), Origin::External, "twin.toml");
        let e = s.check().unwrap_err();
        assert!(e.contains("both claim IDCODE 0x06419041"), "{e}");
        // the same IDCODE with another version nibble is the same claim
        let mut s = Set::builtin().unwrap();
        let rev = f429().replace("name = \"stm32f42x\"", "name = \"other\"").replace("0x06419041", "0x26419041");
        let rev = rev.replace("value = 0x419,", "value = 0x413,");
        s.add(PartFile::parse(&rev).unwrap(), Origin::External, "rev.toml");
        assert!(s.check().unwrap_err().contains("both claim IDCODE"));
    }

    #[test]
    fn one_swd_identity_twice_fails_the_set() {
        let mut s = Set::builtin().unwrap();
        let twin = f429().replace("name = \"stm32f42x\"", "name = \"twin\"").replace("jtag = [0x06419041]", "jtag = []");
        s.add(PartFile::parse(&twin).unwrap(), Origin::External, "twin.toml");
        assert!(s.check().unwrap_err().contains("one SWD identity"));
    }

    #[test]
    fn an_unknown_key_fails_to_load() {
        let t = f429().replace("[part]\n", "[part]\nflavour = \"strawberry\"\n");
        let e = PartFile::parse(&t).unwrap_err();
        assert!(e.contains("unknown field `flavour`"), "{e}");
        let t = f429().replace("[trace]\n", "[trace]\nspeed = 3\n");
        assert!(PartFile::parse(&t).unwrap_err().contains("unknown field `speed`"));
        let t = f429().replace("[flash]\n", "[flash]\nwait_states = 5\n");
        assert!(PartFile::parse(&t).unwrap_err().contains("unknown field `wait_states`"));
    }

    #[test]
    fn a_bad_address_fails_to_load() {
        // DBGMCU_CR at 0xE0042005: not a register address
        let t = f429().replace("addr = 0xE0042004", "addr = 0xE0042005");
        let e = PartFile::parse(&t).unwrap_err();
        assert!(e.contains("0xe0042005 is not word aligned"), "{e}");
        // a value outside its mask
        let t = f429().replace("mask = 0x000000E0, value = 0x00000020", "mask = 0x000000E0, value = 0x00000120");
        assert!(PartFile::parse(&t).unwrap_err().contains("outside mask"));
        // a pin op on a register the write order doesn't list
        let t = f429().replace("pull_up = [{ addr = 0x40020000, mask = 0x0000000C, value = 0x00000000 }, { addr = 0x4002000C, mask = 0x0000000C, value = 0x00000004 }]", "pull_up = [{ addr = 0x40020000, mask = 0x0000000C, value = 0x00000000 }, { addr = 0x40020F0C, mask = 0x0000000C, value = 0x00000004 }]");
        assert_ne!(t, f429(), "the PA1 line the test edits is in the file");
        assert!(PartFile::parse(&t).unwrap_err().contains("not in `registers`"));
        // format 2 is refused
        let t = f429().replace("format = 1", "format = 2");
        assert!(PartFile::parse(&t).unwrap_err().contains("format 2"));
    }

    #[test]
    fn survey_fields_decode() {
        let s = Set::builtin().unwrap();
        let f = &s.get("stm32f42x").unwrap().file;
        let optcr = f.survey.as_ref().unwrap().read.iter().find(|r| r.name == "FLASH_OPTCR").unwrap();
        let rdp = &optcr.fields[0];
        assert_eq!(rdp.decode(0x0FFF_AAED), (0xAA, Some("level 0".into()), false));
        assert_eq!(rdp.decode(0x0FFF_BBED).1.as_deref(), Some("level 1: the flash can't be read over the debug port"));
        assert!(rdp.decode(0x0FFF_BBED).2);
    }

    #[test]
    fn picking_by_jtag_and_swd() {
        let s = Set::builtin().unwrap();
        let (l, p) = s.pick_jtag(&[0x4BA0_0477, 0x0641_9041], None).unwrap().unwrap();
        assert_eq!(l.file.part.name, "stm32f42x");
        assert_eq!(p.by, "IDCODE 0x06419041");
        assert!(s.pick_jtag(&[0x4BA0_0477], None).unwrap().is_none(), "the JTAG-DP alone names no part");
        assert_eq!(s.pick_jtag(&[0x06A4_401D], None).unwrap().unwrap().0.file.part.name, "mpc5606b");
        assert!(s.pick_jtag(&[0x0641_9041, 0x06A4_401D], None).unwrap_err().contains("more than one part"));
        assert_eq!(s.pick_jtag(&[], Some("mpc5606b")).unwrap().unwrap().1.by, "--part mpc5606b; the chain read IDCODEs none");
        assert!(s.pick_jtag(&[], Some("nope")).is_err());
        // over SWD: the ROM table, then DEV_ID
        let rom = Some(Rom { designer: 0x020, part: 0x411 });
        let mut reads = vec![];
        let p = s.pick_swd(0x2BA0_1477, rom, None, &mut |a| {
            reads.push(a);
            Ok(0x2003_6419)
        });
        assert_eq!(p.unwrap().unwrap().1.by, "DBGMCU_IDCODE DEV_ID 0x419 at 0xe0042000");
        assert_eq!(reads, [0xE004_2000]);
        // the F40x die (DEV_ID 0x413) by the same register, read once
        let mut reads = vec![];
        let p = s.pick_swd(0x2BA0_1477, rom, None, &mut |a| {
            reads.push(a);
            Ok(0x101F_6413)
        });
        assert_eq!(p.unwrap().unwrap().0.file.part.name, "stm32f40x");
        assert_eq!(reads, [0xE004_2000]);
        // another designer: the DEV_ID register is never read
        let mut reads = vec![];
        let p = s.pick_swd(0x2BA0_1477, Some(Rom { designer: 0x23B, part: 0x4C4 }), None, &mut |a| {
            reads.push(a);
            Ok(0)
        });
        assert!(p.unwrap().is_none());
        assert!(reads.is_empty());
        // the right ROM table but a DEV_ID no part file has (0x433, the STM32F401; 0x413 is stm32f40x's)
        assert!(s.pick_swd(0x2BA0_1477, rom, None, &mut |_| Ok(0x433)).unwrap().is_none());
        // the STM32L562 (a Cortex-M33): its own ROM table part (0x472), then DBGMCU_IDCODE at the L5's address, as read
        // on the owner's STM32L562E-DK (0x20006472)
        let mut reads = vec![];
        let p = s.pick_swd(0x0BE1_2477, Some(Rom { designer: 0x020, part: 0x472 }), None, &mut |a| {
            reads.push(a);
            Ok(0x2000_6472)
        });
        assert_eq!(p.unwrap().unwrap().0.file.part.name, "stm32l562");
        assert_eq!(reads, [0xE004_4000]);
        assert!(s.pick_swd(0x0BE1_2477, Some(Rom { designer: 0x020, part: 0x472 }), None, &mut |_| Ok(0x2000_6482)).unwrap().is_none(), "another DEV_ID");
    }

    #[test]
    fn a_tap_enable_level_is_high_or_low() {
        let t = BUILTIN.iter().find(|b| b.0 == "mpc5777c.toml").unwrap().1;
        let f = PartFile::parse(t).unwrap();
        let te = f.debug.as_ref().unwrap().tap_enable.as_ref().unwrap();
        assert_eq!((te.pin.as_str(), te.level.as_str()), ("JCOMP", "high"));
        assert!(PartFile::parse(&t.replace("level = \"high\"", "level = \"up\"")).unwrap_err().contains("not \"high\" or \"low\""));
        // the 3N45H and the 2N45H both pick it, and its OnCE ID is Core0's as read on the DEVB
        let s = Set::builtin().unwrap();
        assert_eq!(s.by_idcode(0x1837_701D).unwrap().file.part.name, "mpc5777c");
        assert_eq!(s.by_idcode(0x0837_701D).unwrap().file.part.name, "mpc5777c");
        assert_eq!(s.by_once_id(0x07C4_601D).unwrap().file.part.name, "mpc5777c");
    }

    #[test]
    fn the_stm32l562_pins_and_a_board_file() {
        // the UFBGA132's 106 I/O balls, port G behind PWR_CR2.IOSV (RM0438 §8.6.2), the debug pins by role
        let s = Set::builtin().unwrap();
        let f = &s.get("stm32l562").unwrap().file;
        let b = Board::parse("pin,test,net,expect,why\nPD3,yes,LED_RED,F|H,\"R70 360R, LD9, 3V3\"\nPH0,pull,LCD_PWR_ON,,\"R29\"\nPA13,skip,T.SWDIO,,debug\n", "t.csv").unwrap();
        let l = f.pin_list(Some(&b), Some(Wire::Swd)).unwrap();
        assert_eq!(l.pins.len(), 106);
        let pin = |n: &str| l.pins.iter().find(|p| p.name == n).unwrap();
        assert!(pin("PA14").skip.as_deref().unwrap().contains("swd"));
        assert!(pin("PH0").never_drive.is_some());
        assert_eq!(pin("PD3").expect.as_deref(), Some("F|H"));
        assert_eq!((pin("PG12").read, pin("PG12").bit), (0x4202_1810, 12), "GPIOG's IDR, the non-secure alias");
        let setup: Vec<(u32, u32)> = l.setup.iter().map(|o| (o.addr, o.mask)).collect();
        assert!(setup.ends_with(&[(0x4002_1058, 1 << 28), (0x4000_7004, 1 << 9)]), "PWREN, then IOSV: {setup:x?}");
        assert!(!l.pins.iter().any(|p| ["PF6", "PG11", "PH2"].contains(&p.name.as_str())), "not balls of the UFBGA132");
        assert!(f.pin_list(Some(&Board::parse("pin,test\nPF6,yes\n", "t").unwrap()), None).unwrap_err().contains("PF6 is not a pin"));
    }

    #[test]
    fn board_files() {
        let b = Board::parse("# c\npin,test,net,expect,why\nPB0,yes,LD1,F|L,\"green LED, 510R\"\nPC13,pull,B1,L,button\nPA13,skip,SWDIO,,debug\n", "t.csv").unwrap();
        assert_eq!(b.rows.len(), 3);
        assert_eq!(b.rows[0].why, "green LED, 510R");
        assert!(Board::parse("pin,test,colour\nPB0,yes,red\n", "t").unwrap_err().contains("colour"));
        assert!(Board::parse("pin,test\nPB0,maybe\n", "t").unwrap_err().contains("maybe"));
        assert!(Board::parse("pin,test\nPB0,yes\npb0,pull\n", "t").unwrap_err().contains("twice"));
        let s = Set::builtin().unwrap();
        let f = &s.get("stm32f42x").unwrap().file;
        let l = f.pin_list(Some(&b), Some(Wire::Swd)).unwrap();
        let pin = |n: &str| l.pins.iter().find(|p| p.name == n).unwrap();
        assert!(pin("PA13").skip.as_deref().unwrap().contains("swd"), "the wire's pins by role");
        assert!(pin("PA15").skip.is_none(), "TDI isn't the SWD wire");
        assert!(pin("PC13").never_drive.is_some() && pin("PC13").skip.is_none());
        assert_eq!(pin("PB0").expect.as_deref(), Some("F|L"));
        assert!(pin("PB0").net.is_none(), "a net only one row names is a label");
        let l = f.pin_list(None, Some(Wire::Jtag)).unwrap();
        let skipped: Vec<&str> = l.pins.iter().filter(|p| p.skip.is_some()).map(|p| p.name.as_str()).collect();
        assert_eq!(skipped, ["PA13", "PA14", "PA15", "PB3", "PB4"]);
        assert!(f.pin_list(Some(&Board::parse("pin,test\nPZ9,yes\n", "t").unwrap()), None).unwrap_err().contains("PZ9 is not a pin"));
    }
    #[test]
    fn flash_sections_check_against_their_routine() {
        let s = Set::builtin().unwrap();
        for n in ["stm32f42x", "stm32f40x"] {
            let f = &s.get(n).unwrap().file;
            let flm = crate::flm::Flm::parse(&f.routine_bytes(None).unwrap()).unwrap();
            f.check_routine(&flm).unwrap();
        }
        let flm = crate::flm::Flm::parse(BUILTIN_ROUTINES[0].1).unwrap();
        // a sector size planted wrong in [memory] flash: the file loads, the routine's table refuses it
        let t = f429().replace("{ name = \"bank2\", base = 0x08100000, sectors = [[4, 0x4000], [1, 0x10000], [7, 0x20000]] }", "{ name = \"bank2\", base = 0x08100000, sectors = [[2, 0x8000], [1, 0x10000], [7, 0x20000]] }");
        assert_ne!(t, f429());
        let f = PartFile::parse(&t).unwrap();
        assert!(f.check_routine(&flm).unwrap_err().contains("0x08100000+0x8000 is not a sector"));
        // RAM outside [memory] ram
        let t = f429().replace("ram = { base = 0x20000000, size = 0x10000 }", "ram = { base = 0x20030000, size = 0x10000 }");
        assert!(PartFile::parse(&t).unwrap_err().contains("not inside one [memory] ram region"));
        // too little RAM for the routine and two buffers
        let t = f429().replace("ram = { base = 0x20000000, size = 0x10000 }", "ram = { base = 0x20000000, size = 0x1000 }");
        let f = PartFile::parse(&t).unwrap();
        assert!(f.check_routine(&flm).unwrap_err().contains("too small"));
        // a routine name with a path
        let t = f429().replace("routine = \"stm32f4.flm\"", "routine = \"../stm32f4.flm\"");
        assert!(PartFile::parse(&t).unwrap_err().contains("a file name, no path"));
    }

    #[test]
    fn an_external_part_takes_the_routine_beside_it() {
        let dir = std::env::temp_dir().join(format!("dory-parts-flm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let t = f429().replace("name = \"stm32f42x\"", "name = \"myf4\"").replace("routine = \"stm32f4.flm\"", "routine = \"mine.flm\"").replace("0x06419041", "0x067FF041").replace("value = 0x419,", "value = 0x7FF,");
        std::fs::write(dir.join("myf4.toml"), &t).unwrap();
        // no mine.flm: the set refuses to load
        let e = Set::builtin().unwrap().with_dir(dir.to_str().unwrap()).unwrap_err();
        assert!(e.contains("routine mine.flm: not built in, and not beside the part file"), "{e}");
        // beside it: loads; a broken one is refused
        std::fs::write(dir.join("mine.flm"), &BUILTIN_ROUTINES[0].1[..200]).unwrap();
        assert!(Set::builtin().unwrap().with_dir(dir.to_str().unwrap()).is_err());
        std::fs::write(dir.join("mine.flm"), BUILTIN_ROUTINES[0].1).unwrap();
        let set = Set::builtin().unwrap().with_dir(dir.to_str().unwrap()).unwrap();
        assert_eq!(set.get("myf4").unwrap().origin, Origin::External);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
