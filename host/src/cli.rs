//! The command table's machinery (dulse-design docs/148 §148.2 items 1 and 2): what a command is ([`Cmd`]), the
//! parser that reads a command line against it, the usage text and the README's table made from it, and the one
//! result shape every command prints with `--json`. The table itself is in commands.rs.
//!
//! The rules, for every command:
//!
//! - A flag the command doesn't list is refused, as is a missing argument or one too many: a `usage` error,
//!   exit code 2.
//! - A number is hex with `0x` and decimal without (`0x20000000`, `4096`). Addresses too.
//! - With `--json` stdout is one JSON object, [`envelope`]; errors carry a `kind` from [`KINDS`].
//! - Exit codes: 0 done, 1 failed, 2 usage, 3 timed out (a core still running when the command waited for a halt).

use dory_probe::dap::{Dap, Error, Transport};
use dory_probe::link::Link;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use crate::clock::Instant;

/// The level a command needs on a probe with the lock (docs/148 §148.4). Nothing enforces it yet: the lock is
/// firmware that isn't built. The table says it so the lock, `dory serve` and the MCP tool list use the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Touches no target: the probe itself, or files
    None,
    Inspect,
    Pintest,
    Debug,
    Full,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::None => "-",
            Level::Inspect => "inspect",
            Level::Pintest => "pintest",
            Level::Debug => "debug",
            Level::Full => "full",
        }
    }
}

/// What a value is, checked when the line is parsed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    /// A whole number: hex with 0x, decimal without
    Num,
    /// An address: hex with 0x, decimal with 0d; bare digits are refused (owner, 2026-12-01: `40000000` was hex
    /// to everyone's habit and decimal to the number rule, so neither reading is safe)
    Addr,
    /// A decimal number with a fraction allowed (seconds)
    Float,
    /// A file
    File,
    /// Words the command reads itself (a pin name, NAME:ARG, PIN=1); numbers inside follow [`Ty::Num`]'s rule
    Text,
    /// kHz as a number, `auto` or `auto-thorough`
    Khz,
    /// One of these words
    Choice(&'static [&'static str]),
}

impl Ty {
    fn check(self, v: &str) -> Result<(), String> {
        match self {
            Ty::Num => num(v).map(|_| ()),
            Ty::Addr => addr(v).map(|_| ()),
            Ty::Float => v.parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0 && !v.starts_with("0x")).map(|_| ()).ok_or(format!("{v} is not a decimal number")),
            Ty::File | Ty::Text => Ok(()),
            Ty::Khz => match v {
                "auto" | "auto-thorough" => Ok(()),
                _ => num(v).map(|_| ()).map_err(|_| format!("{v}: a clock in kHz, auto, or auto-thorough")),
            },
            Ty::Choice(c) => c.contains(&v).then_some(()).ok_or(format!("{v}: one of {}", c.join(", "))),
        }
    }

    fn meta(self) -> &'static str {
        match self {
            Ty::Num => "N",
            Ty::Addr => "ADDR",
            Ty::Float => "S",
            Ty::File => "FILE",
            Ty::Text => "X",
            Ty::Khz => "N|auto|auto-thorough",
            Ty::Choice(_) => "WORD",
        }
    }
}

/// How an argument is given
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// A word in its place, needed
    Pos,
    /// A word in its place, may be left out (only at the end)
    PosOpt,
    /// One or more words (only last)
    PosMany,
    /// None or more words (only last)
    PosAny,
    /// `--name VALUE`
    Opt,
    /// `--name VALUE`, needed
    Need,
    /// `--name VALUE`, as often as wanted
    Many,
    /// `--name`
    Flag,
}

#[derive(Debug, Clone, Copy)]
pub struct Arg {
    /// `ADDR` for a word, `--at` for an option
    pub name: &'static str,
    pub ty: Ty,
    pub how: How,
    /// The value's name in the usage line (`ADDR`, `FILE`); empty: from the type
    pub meta: &'static str,
    pub help: &'static str,
}

pub const fn pos(name: &'static str, ty: Ty, help: &'static str) -> Arg {
    Arg { name, ty, how: How::Pos, meta: "", help }
}
pub const fn pos_opt(name: &'static str, ty: Ty, help: &'static str) -> Arg {
    Arg { name, ty, how: How::PosOpt, meta: "", help }
}
pub const fn pos_many(name: &'static str, ty: Ty, help: &'static str) -> Arg {
    Arg { name, ty, how: How::PosMany, meta: "", help }
}
pub const fn pos_any(name: &'static str, ty: Ty, help: &'static str) -> Arg {
    Arg { name, ty, how: How::PosAny, meta: "", help }
}
pub const fn opt(name: &'static str, ty: Ty, meta: &'static str, help: &'static str) -> Arg {
    Arg { name, ty, how: How::Opt, meta, help }
}
pub const fn need(name: &'static str, ty: Ty, meta: &'static str, help: &'static str) -> Arg {
    Arg { name, ty, how: How::Need, meta, help }
}
pub const fn many(name: &'static str, ty: Ty, meta: &'static str, help: &'static str) -> Arg {
    Arg { name, ty, how: How::Many, meta, help }
}
pub const fn flag(name: &'static str, help: &'static str) -> Arg {
    Arg { name, ty: Ty::Text, how: How::Flag, meta: "", help }
}

impl Arg {
    /// How the argument reads in a usage line: `ADDR`, `[--at ADDR]`
    pub fn word(&self) -> String {
        let meta = if self.meta.is_empty() { self.ty.meta() } else { self.meta };
        match self.how {
            How::Pos => self.name.to_string(),
            How::PosOpt => format!("[{}]", self.name),
            How::PosMany => format!("{}..", self.name),
            How::PosAny => format!("[{}..]", self.name),
            How::Opt => format!("[{} {meta}]", self.name),
            How::Need => format!("{} {meta}", self.name),
            How::Many => format!("[{} {meta}]..", self.name),
            How::Flag => format!("[{}]", self.name),
        }
    }
}

/// What a command's run function gets and fills
pub type Run = fn(&mut Ctx) -> Result<(), Fail>;

pub struct Cmd {
    /// The words that name it: `["peek"]`, `["e200", "peek"]`
    pub path: &'static [&'static str],
    pub args: &'static [Arg],
    /// Shared option groups: the connection, the clock (see [`groups`])
    pub groups: &'static [&'static [Arg]],
    pub level: Level,
    /// When a flag raises the level (`check --list`: pintest), in words for the README
    pub level_note: &'static str,
    /// The same for a session to check: a flag and the level it needs
    pub flag_levels: &'static [(&'static str, Level)],
    pub summary: &'static str,
    pub run: Run,
    /// Whether it runs under `--no-bus` (G9521, G9560)
    pub no_bus: NoBus,
}

/// A command's class under `--no-bus` (an eTPU timing window: no bus reads, halts or resets)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoBus {
    /// Refused before the probe opens: it reads the bus, halts or resets
    Refused,
    /// Runs: it uses the JTAGC and OnCE only, and any bus read it would make is left out under the gate (`cores`'s
    /// INTC CPR). tests/cli.rs runs each of these with `--no-bus` on the fakes, where a gated access stops the test
    Runs,
}

impl Cmd {
    pub fn name(&self) -> String {
        self.path.join(" ")
    }

    /// The level this command needs with these arguments
    pub fn level_for(&self, vals: &BTreeMap<&'static str, Vec<String>>) -> Level {
        self.flag_levels.iter().filter(|(f, _)| vals.contains_key(f)).map(|(_, l)| *l).fold(self.level, Level::max)
    }

    pub fn all_args(&self) -> impl Iterator<Item = &Arg> {
        self.args.iter().chain(self.groups.iter().flat_map(|g| g.iter())).chain(groups::ALWAYS.iter())
    }

    /// One usage line: `dory peek ADDR [--probe SERIAL] ..`
    pub fn usage_line(&self) -> String {
        let mut s = format!("dory {}", self.name());
        for a in self.all_args() {
            s.push(' ');
            s.push_str(&a.word());
        }
        s
    }
}

/// The option groups commands share
pub mod groups {
    use super::*;

    /// Every command
    pub const ALWAYS: &[Arg] = &[flag("--json", "one JSON object on stdout: the result shape of docs/148 §148.2")];
    /// A probe by serial, or a fake bench
    pub const PROBE: &[Arg] = &[
        opt("--probe", Ty::Text, "SERIAL", "the probe (dory list); needed when more than one is attached"),
        opt("--fake", Ty::Choice(&["f4", "f4-rst", "f4-live", "f4-bus", "f407", "e200", "e200z7", "e200z7-c1reset", "e200z7-sick", "e200z7-ncf42", "e200z7-ncf9", "e200z7-vector", "e200z7-intreset", "e200z7-etpuoff", "e200z7-sdmecc", "e200z7-mpu", "e200z7-mpu-all", "bs-t8", "not-arm"]), "BENCH", "a simulated probe and target (src/fake_bench.rs)"),
        opt("--part", Ty::Text, "NAME", "the part file to use, when the target doesn't pick one (dory parts list)"),
        opt("--parts", Ty::File, "DIR", "part files that add to the built-in set or replace one of it"),
        opt("--tap-enable", Ty::Text, "GPn[=high|low]", "a Dory pin wired to the target's TAP enable (an MPC5777C's JCOMP), held at its level (high) from before the probe connects, and left driven after (G7399)"),
        flag("--tap-release", "with --tap-enable: let the pin go at the end, an input again so the board's pull decides (each rise of an MPC5777C's JCOMP sets NCF 9 about 1 time in 32, G9569)"),
    ];
    /// The clock, found by `auto`
    pub const CLOCK: &[Arg] = &[
        opt("--khz", Ty::Khz, "", "the debug clock; auto (the default) reuses or finds one"),
        flag("--rescan", "with auto: search again instead of using the cached clock"),
    ];
    /// The e200's JTAG connection
    pub const E200: &[Arg] = &[
        opt("--khz", Ty::Khz, "", "TCK; auto (the default) reuses or finds one (the check halts a running core for a moment)"),
        flag("--rescan", "with auto: search again"),
        flag("--tlr", "a Test-Logic-Reset of the JTAGC first (the OnCE keeps its breakpoints and DBERC0: TL37, DB36)"),
        flag("--slow", "no engine: every word by plain CMSIS-DAP, for timing the two"),
        opt("--cpu", Ty::Num, "N", "which core's OnCE: 0 (the default), or 1 for an MPC5777C's Core1 (ACCESS_AUX_ONCE_1)"),
        flag("--force", "an MPC5777C: halt Core1 even with the FCCU's NCF 42 reaction armed (G7398: the halt sets NCF 42)"),
        flag("--no-bus", "refuse every memory access (Nexus or a halted core), halt, step and reset before it reaches the part: only JTAG and OnCE (status, etpu status/id, pcfifo, profile, breaks, nexus reg) run, for an eTPU timing window (G9521, G9532)"),
    ];
}

/// Why a command failed: `kind` from [`KINDS`]
#[derive(Debug)]
pub struct Fail {
    pub kind: &'static str,
    pub message: String,
    pub hint: Option<String>,
}

/// The kinds an agent branches on (docs/148 §148.2). refused_by_level waits for the lock (firmware).
pub const KINDS: &[&str] = &["usage", "no_probe", "probe_busy", "no_target", "wire_error", "target_fault", "timeout", "refused_by_level", "refused_by_policy", "unsupported", "firmware_mismatch"];

impl Fail {
    pub fn new(kind: &'static str, message: impl Into<String>) -> Fail {
        debug_assert!(KINDS.contains(&kind));
        Fail { kind, message: message.into(), hint: None }
    }
    pub fn usage(message: impl Into<String>) -> Fail {
        Fail::new("usage", message)
    }
    /// A file the command was given that can't be read or parsed
    pub fn file(path: &str, e: impl std::fmt::Display) -> Fail {
        Fail::usage(format!("{path}: {e}"))
    }
    pub fn hint(mut self, h: impl Into<String>) -> Fail {
        self.hint = Some(h.into());
        self
    }
    pub fn exit_code(&self) -> i32 {
        match self.kind {
            "usage" => 2,
            "timeout" => 3,
            _ => 1,
        }
    }
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::new(e.kind(), e.to_string())
    }
}

/// A number: hex with 0x, decimal without
pub fn num(s: &str) -> Result<u32, String> {
    let r = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16),
        None => s.parse::<u32>(),
    };
    r.map_err(|_| format!("{s} is not a number (hex with 0x, decimal without)"))
}

/// An address: hex with 0x, decimal with 0d. Bare digits are refused with both spellings as the hint.
pub fn addr(s: &str) -> Result<u32, String> {
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u32::from_str_radix(h, 16).map_err(|_| format!("{s} is not an address (hex after 0x)"));
    }
    if let Some(d) = s.strip_prefix("0d").or_else(|| s.strip_prefix("0D")) {
        return d.parse::<u32>().map_err(|_| format!("{s} is not an address (decimal after 0d)"));
    }
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("address `{s}`: write `0x{s}` (hex) or `0d{s}` (decimal)"));
    }
    Err(format!("{s} is not an address (0x for hex, 0d for decimal)"))
}

/// ADDR:N, an address and a number
pub fn pair(s: &str, what: &str) -> Result<(u32, u32), Fail> {
    let (a, n) = s.split_once(':').ok_or_else(|| Fail::usage(format!("{s}: want {what}")))?;
    Ok((addr(a).map_err(Fail::usage)?, num(n).map_err(Fail::usage)?))
}

type DapB = Dap<Box<dyn Transport>>;

/// Where a command's probe and target are: USB, or a fake bench shared by both handles. In a session (`dory serve`,
/// [`Bench::session`]) the two interfaces are opened once and kept, and the clock `--khz auto` picked is kept too.
pub struct Bench {
    serial: Option<String>,
    fake_name: Option<String>,
    fake: Option<dory_probe::fake_link::Shared<Box<dyn Transport>>>,
    /// The serial of the probe opened, once one is
    pub opened: Option<String>,
    keep: bool,
    dap_kept: Option<(dory_probe::fake_link::Shared<Box<dyn Transport>>, Option<dory_probe::usb::Found>)>,
    link_kept: Option<dory_probe::link::SharedLink>,
    /// The clock `--khz auto` picked this session, by connection ("swd", "e200")
    pub clocks: BTreeMap<&'static str, u32>,
    /// How many times this session checked or searched for a clock
    pub clock_checks: u32,
    /// How many times this session stopped and drained a left-over engine script ([`crate::base_cli::settle`])
    pub flushes: u32,
    /// A session's Dory interface has had any left-over engine script stopped and drained, and no command has
    /// failed since (one could have left a script running): no need to do it again
    pub settled: bool,
    /// A session's UART tap, on from the session's start to its end ([`Bench::hold_tap`])
    pub tap: Option<SessionTap>,
    /// `pkg take`'s hold: the core halted, the ports' clocks on and the pins as the session's requests set them,
    /// until `pkg release` or the session's end (src/pkg_cli.rs)
    pub held: Option<crate::pkg_cli::Held>,
    /// `--tap-enable`: the Dory pin wired to the target's TAP enable and the level that enables it
    pub tap_enable: Option<(u8, bool)>,
    /// the pin is being driven now
    pub tap_enable_on: bool,
    /// `--tap-release`: let the pin go when the bench is dropped (the command's or the session's end). Without it the
    /// pin stays driven: on the MPC5777C each JCOMP rise sets NCF 9 (G7399, ncf9.md run 12: 0 in 1400 processes kept
    /// against 5 in 1400 released; NB55, G9569: 24 in 900 rises from low, 0 in 150 rounds kept; NB57, G9573: 41 in 1200 whatever the order of the rise against TCK/TMS/TDI, so about 1 in 32 in all)
    pub tap_release: bool,
    /// the command leaves a core halted: the pin stays driven past the end, since letting a z7's JCOMP go frees the
    /// core (a reset-vector halt ran the stock image a second later, 3 of 3, session H 2026-12-05)
    pub tap_enable_keep: bool,
    /// a `--tap-enable` that didn't parse: the first command that would touch the wire fails with it
    tap_enable_bad: Option<String>,
    /// The Dory's op table (INFO's ops byte) has been checked against this host's: once a bench
    ops_checked: bool,
    /// G7398's warning (a Core1 halt in lockstep sets NCF 42) has been given: once a bench
    pub ncf42_warned: bool,
    /// this bench raised the TAP-enable pin from an input (PINDRIVE's 'mode before'; true too with firmware that
    /// doesn't say): on an MPC5777C that's JCOMP going up, the debug freeze starting (Q13). Taken by the notice
    pub tap_rose: bool,
    /// the same, kept for the NCF 9 check at the OnCE attach (G9571); `freeze_notice` takes `tap_rose`
    pub tap_rose_ncf9: bool,
    /// G9575: the command's name, for the rise log
    pub cmd_name: String,
    /// G9575: a rise from low this process, written to DORY_RISE_LOG when the bench goes: when, and NCF 9 just
    /// after it if the command read it (None: not read)
    pub rise: Option<(String, Option<bool>, String)>,
}

/// The tap a session keeps on: its ports and bauds, and the host buffer every TAP record lands in
pub struct SessionTap {
    pub buf: std::rc::Rc<std::cell::RefCell<dory_probe::uart_tap::TapBuffer>>,
    /// bit n: port n
    pub mask: u8,
    pub baud: [u32; 2],
}

/// `GP8`, `GP8=high`, `8=low`: the pin and whether high enables. Dory's own pins are refused.
pub fn parse_tap_enable(spec: &str) -> Result<(u8, bool), String> {
    let (pin, level) = spec.split_once('=').unwrap_or((spec, "high"));
    let high = match level.to_ascii_lowercase().as_str() {
        "high" | "1" => true,
        "low" | "0" => false,
        l => return Err(format!("--tap-enable {spec}: `{l}` isn't high or low")),
    };
    let n = pin.trim().trim_start_matches("GP").trim_start_matches("gp");
    let p: u8 = n.parse().map_err(|_| format!("--tap-enable {spec}: `{pin}` isn't a GP number"))?;
    if p >= 30 {
        return Err(format!("--tap-enable {spec}: the Pico has GP0-GP29"));
    }
    if let Some((_, what)) = dory_probe::doctor::PINS.iter().chain(dory_probe::pins_find::DORY_OWN).find(|o| o.0 == p) {
        return Err(format!("--tap-enable {spec}: GP{p} is Dory's own ({what})"));
    }
    Ok((p, high))
}

/// G9575: DORY_RISE_LOG, the file to append a line to for each rise of the TAP-enable pin from low (opt in)
#[cfg(not(target_family = "wasm"))]
fn rise_log() -> Option<String> {
    std::env::var("DORY_RISE_LOG").ok().filter(|s| !s.is_empty())
}
#[cfg(target_family = "wasm")]
fn rise_log() -> Option<String> {
    None
}

#[cfg(not(target_family = "wasm"))]
fn append_line(path: &str, line: &str) {
    use std::io::Write;
    match std::fs::OpenOptions::new().create(true).append(true).open(path) {
        Ok(mut f) => {
            let _ = f.write_all(line.as_bytes());
        }
        Err(e) => eprintln!("dory: DORY_RISE_LOG {path}: {e}"),
    }
}
#[cfg(target_family = "wasm")]
fn append_line(_: &str, _: &str) {}

impl Drop for Bench {
    /// With --tap-release, the TAP-enable pin let go at the end: an input again, so the board's own pull (JCOMP's
    /// pull-down) decides. Never while a command leaves a core halted.
    fn drop(&mut self) {
        self.write_rise();
        if !self.tap_enable_on || self.tap_enable_keep || !self.tap_release {
            return;
        }
        if let Some((pin, _)) = self.tap_enable.take() {
            self.tap_enable_on = false;
            self.dap_kept = None;
            if let Ok(mut l) = self.link() {
                let _ = l.request(&[0x05, pin, 0]);
            }
        }
    }
}

impl Bench {
    pub fn new(serial: Option<&str>, fake: Option<&str>) -> Bench {
        let t = fake.and_then(dory_probe::fake_bench::bench).map(|t| dory_probe::fake_link::Shared(std::rc::Rc::new(std::cell::RefCell::new(t))));
        Bench { serial: serial.map(str::to_string), fake_name: fake.map(str::to_string), fake: t, opened: None, keep: false, dap_kept: None, link_kept: None, clocks: BTreeMap::new(), clock_checks: 0, flushes: 0, settled: false, tap: None, held: None, tap_enable: None, tap_enable_on: false, tap_release: false, tap_enable_keep: false, tap_enable_bad: None, ops_checked: false, ncf42_warned: false, tap_rose: false, tap_rose_ncf9: false, cmd_name: String::new(), rise: None }
    }

    /// A bench that keeps what it opens, for a session
    pub fn session(serial: Option<&str>, fake: Option<&str>) -> Bench {
        let mut b = Bench::new(serial, fake);
        b.keep = true;
        b
    }

    pub fn is_fake(&self) -> bool {
        self.fake.is_some()
    }

    pub fn fake_name(&self) -> Option<&str> {
        self.fake_name.as_deref()
    }

    pub fn is_session(&self) -> bool {
        self.keep
    }

    pub fn serial(&self) -> Option<&str> {
        self.serial.as_deref()
    }

    /// The clock this session picked before for `kind`; None outside a session
    pub fn kept_clock(&self, kind: &'static str) -> Option<u32> {
        self.clocks.get(kind).copied().filter(|_| self.keep)
    }

    /// A clock was checked or searched for (tck_cache::choose ran): kept for the rest of the session
    pub fn chose_clock(&mut self, kind: &'static str, khz: u32) {
        self.clock_checks += 1;
        if self.keep {
            self.clocks.insert(kind, khz);
        }
    }

    fn open_dap(&mut self) -> Result<(dory_probe::fake_link::Shared<Box<dyn Transport>>, Option<dory_probe::usb::Found>), Error> {
        self.raise_tap_enable()?;
        if let Some(k) = &self.dap_kept {
            return Ok(k.clone());
        }
        let k = match &self.fake {
            Some(s) => {
                self.opened = Some(dory_probe::fake_bench::SERIAL.into());
                (s.clone(), None)
            }
            None => {
                let p = dory_probe::usb::UsbProbe::open(self.serial.as_deref())?;
                self.opened = p.found.serial.clone().or(self.opened.take());
                let f = p.found.clone();
                (dory_probe::fake_link::Shared(std::rc::Rc::new(std::cell::RefCell::new(Box::new(p) as Box<dyn Transport>))), Some(f))
            }
        };
        if self.keep {
            self.dap_kept = Some(k.clone());
        }
        Ok(k)
    }

    /// Drive the TAP-enable pin before anything goes on the wire (PINDRIVE, op 0x05 on Dory's interface: it stays
    /// driven between requests until put back). The target's TAP is in reset until it is: an MPC5777C with JCOMP
    /// low answers nothing at all, TDO left high-Z.
    fn raise_tap_enable(&mut self) -> Result<(), Error> {
        if let Some(e) = &self.tap_enable_bad {
            return Err(Error::Transport(e.clone()));
        }
        let Some((pin, high)) = self.tap_enable else { return Ok(()) };
        if self.tap_enable_on {
            return Ok(());
        }
        let mut l = self.link()?;
        let before = Self::drive_tap_enable(&mut *l, pin, high)?;
        self.raised(before, high);
        Ok(())
    }

    /// The TAP-enable pin is driven now; `before` is PINDRIVE's answer (None from firmware that doesn't say)
    fn raised(&mut self, before: Option<u8>, high: bool) {
        self.tap_enable_on = true;
        self.tap_rose = before != Some(if high { 2 } else { 1 });
        self.tap_rose_ncf9 = self.tap_rose;
        if self.tap_rose && rise_log().is_some() {
            // the command that raised it: in a batch the line is written at the end, after later commands
            self.rise = Some((crate::e200_trace::now_iso(), None, self.cmd_name.clone()));
        }
    }

    /// G9575: the rise's line, written once
    fn write_rise(&mut self) {
        let (Some((t, ncf9, cmd)), Some(path)) = (self.rise.take(), rise_log()) else { return };
        let probe = self.opened.clone().or(self.serial.clone()).unwrap_or_else(|| "-".into());
        let pin = self.tap_enable.map_or("-".into(), |(p, _)| format!("GP{p}"));
        let ncf9 = match ncf9 {
            Some(true) => "set",
            Some(false) => "clear",
            None => "unread",
        };
        let released = if self.tap_release && !self.tap_enable_keep { "yes" } else { "no" };
        let line = format!("{t} rise cmd={} probe={probe} pin={pin} ncf9={ncf9} released={released}
", cmd.replace(' ', "_"));
        append_line(&path, &line);
    }

    /// A session's next request: whether the pin stays up at the end is that command's to say again (G9572)
    pub fn command_starts(&mut self) {
        self.tap_enable_keep = false;
    }

    /// Leave the `--tap-enable` pin driven when the command ends (a core left halted); true if there is one
    pub fn keep_tap_enable(&mut self) -> bool {
        self.tap_enable_keep = self.tap_enable_on;
        self.tap_enable_keep
    }

    /// PINDRIVE; the pin's mode before (0 input, 1 low, 2 high), None from firmware that doesn't say
    fn drive_tap_enable(l: &mut dyn Link, pin: u8, high: bool) -> Result<Option<u8>, Error> {
        let f = l.request(&[0x05, pin, if high { 2 } else { 1 }])?;
        if f.first() == Some(&0x85) {
            return Err(Error::Transport(format!("the probe's lock refused to drive GP{pin} (--tap-enable): `dory lock status`")));
        }
        Ok(f.get(1).copied())
    }

    /// CMSIS-DAP
    pub fn dap(&mut self) -> Result<Dap<Box<dyn Transport>>, Error> {
        Ok(self.dap_usb()?.0)
    }

    /// CMSIS-DAP, and what USB says of the probe (for `scan`'s probe line)
    pub fn dap_usb(&mut self) -> Result<(DapB, Option<dory_probe::usb::Found>), Error> {
        let (t, f) = self.open_dap()?;
        Ok((Dap::new(Box::new(t)), f))
    }

    /// Dory's own interface
    /// Dory's interface, its op table checked against this host's first (link.rs OPS): a Dory on another one
    /// answers nonsense rather than errors, so it is refused before anything else is sent to it
    pub fn link(&mut self) -> Result<Box<dyn Link>, Error> {
        let mut l = self.link_unchecked()?;
        if !self.ops_checked {
            dory_probe::link::Info::read(&mut *l)?.check()?;
            self.ops_checked = true;
        }
        Ok(l)
    }

    /// Dory's interface with no op-table check: for `dory info` and a session's open (the lock's status and the
    /// tap, which tolerate a failure), so a stale Dory can still be looked at
    pub fn link_unchecked(&mut self) -> Result<Box<dyn Link>, Error> {
        if let Some(l) = &self.link_kept {
            return Ok(Box::new(l.clone()));
        }
        let l: Box<dyn Link> = match &self.fake {
            Some(s) => {
                self.opened = Some(dory_probe::fake_bench::SERIAL.into());
                let mut d = dory_probe::fake_link::FakeDory::new(s.clone(), dory_probe::fake_bench::SERIAL);
                d.paced = self.fake_name.as_deref().is_some_and(|n| n.ends_with("-live"));
                Box::new(d)
            }
            None => {
                let mut d = dory_probe::usb::DoryIface::open(self.serial.as_deref())?;
                self.opened = d.serial().or(self.opened.take());
                // the interface can be opened once at a time: a command holding it while it opens CMSIS-DAP
                // can't have the pin raised then, so it's raised here, on the first open
                if let (Some((pin, high)), false, None) = (self.tap_enable, self.tap_enable_on, &self.tap_enable_bad) {
                    let before = Self::drive_tap_enable(&mut d, pin, high)?;
                    self.raised(before, high);
                }
                Box::new(d)
            }
        };
        if !self.keep {
            return Ok(l);
        }
        let k = dory_probe::link::SharedLink::new(l);
        self.link_kept = Some(k.clone());
        Ok(Box::new(k))
    }

    /// A session's tap: on for `mask` at `baud` and kept on, with every TAP record that comes on Dory's interface
    /// kept in a host buffer from now on, whoever is reading. Firmware without the tap: an error, and no tap.
    pub fn hold_tap(&mut self, mask: u8, baud: [u32; 2]) -> Result<(), Error> {
        if !self.keep {
            return Err(Error::Transport("the tap is held only in a session".into()));
        }
        let shared = match &self.link_kept {
            Some(l) => l.clone(),
            None => {
                self.link()?;
                self.link_kept.clone().expect("a session keeps its link")
            }
        };
        let buf = std::rc::Rc::new(std::cell::RefCell::new(dory_probe::uart_tap::TapBuffer::default()));
        let catch = dory_probe::uart_tap::TapCatch { inner: Box::new(shared), buf: buf.clone() };
        let mut k = dory_probe::link::SharedLink::new(Box::new(catch));
        let f = k.request(&dory_probe::uart_tap::tap_request(mask, baud[0], baud[1]))?;
        // the firmware answers 0x0C alone (dory_engine.c)
        if f.len() > 1 && f[1] != 0 {
            return Err(Error::Transport(format!("the probe didn't take the tap request ({f:02x?}): firmware without the UART tap?")));
        }
        self.link_kept = Some(k);
        self.tap = Some(SessionTap { buf, mask, baud });
        Ok(())
    }

    /// Whatever has come on Dory's interface since the last read, taken now (between a session's requests): the
    /// tap's records go to its buffer. Anything else (a script's left-over record) is dropped, as `flush` would.
    pub fn drain_tap(&mut self) {
        if self.tap.is_none() {
            return;
        }
        if let Some(l) = &mut self.link_kept {
            // bounded: a port that never stops talking mustn't keep the next request waiting
            let end = crate::clock::Instant::now() + std::time::Duration::from_millis(20);
            while crate::clock::Instant::now() < end && l.recv(std::time::Duration::from_millis(1)).is_ok() {}
        }
    }

    /// Forget the clocks kept (after a reset, a flash or a wire error: the target's clock may have changed)
    pub fn forget_clocks(&mut self) {
        self.clocks.clear();
    }
}

/// Where a line for a person goes: stdout (`err` false) or stderr. Natively printed; on the page (wasm) kept for
/// [`take_output`], so the page shows the lines the native `dory` prints.
pub fn emit(err: bool, line: &str) {
    if let Some(f) = SINK.with(|k| k.borrow().clone()) {
        return f(err, line);
    }
    #[cfg(not(target_family = "wasm"))]
    {
        if err {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    }
    #[cfg(target_family = "wasm")]
    OUTPUT.with(|o| o.borrow_mut().push((err, line.to_string())));
}

type Sink = std::rc::Rc<dyn Fn(bool, &str)>;

thread_local! {
    /// Where [`emit`]'s lines go instead, while [`with_sink`] runs (a session request with `"lines": true`)
    static SINK: std::cell::RefCell<Option<Sink>> = const { std::cell::RefCell::new(None) };
}

/// `f` with every line [`emit`] sees sent to `sink` (not printed): a session request that wants the lines a person
/// would see, as they come
pub fn with_sink<R>(sink: Sink, f: impl FnOnce() -> R) -> R {
    let before = SINK.with(|k| k.borrow_mut().replace(sink));
    let r = f();
    SINK.with(|k| *k.borrow_mut() = before);
    r
}

#[cfg(target_family = "wasm")]
thread_local! {
    static OUTPUT: std::cell::RefCell<Vec<(bool, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The lines [`emit`] kept since the last call, each with whether it was stderr's (wasm only)
#[cfg(target_family = "wasm")]
pub fn take_output() -> Vec<(bool, String)> {
    OUTPUT.with(|o| std::mem::take(&mut *o.borrow_mut()))
}

/// A parsed command line, the bench, and what the command reports
pub struct Ctx {
    pub cmd: &'static Cmd,
    pub json: bool,
    vals: BTreeMap<&'static str, Vec<String>>,
    pub bench: Bench,
    pub result: Map<String, Value>,
    /// An MPC5777C command on a running Core1: the NCF 42 words connect read (G7398), for the warning if it halts it
    pub core1_ncf42: Option<dory_probe::e200_multi::Ncf42>,
    pub findings: Vec<String>,
    pub warnings: Vec<String>,
    pub tck_khz: Option<u32>,
    /// the part file picked when the command connected (docs/147 §147.3)
    pub part: Option<dory_probe::parts::Picked>,
    /// The probe's lock level, when a session knows it (the envelope's `level`)
    pub level: Option<&'static str>,
    /// Where a long command's events go while it runs (a session: serve's event lines, MCP's progress); none
    /// outside a session, where the command's own lines say the same
    pub events: Option<std::rc::Rc<dyn Fn(Value)>>,
}

impl Ctx {
    pub fn new(cmd: &'static Cmd, json: bool, vals: BTreeMap<&'static str, Vec<String>>, mut bench: Bench) -> Ctx {
        // checked again where it's raised; a bad one fails the command there, with its message
        // a session keeps the pin its first request named: a later one naming another is refused when it'd raise it
        if let Some(spec) = vals.get("--tap-enable").and_then(|v| v.first()) {
            match parse_tap_enable(spec) {
                Ok(t) if bench.tap_enable.is_none_or(|had| had == t) => bench.tap_enable = Some(t),
                Ok(_) => bench.tap_enable_bad = Some(format!("--tap-enable {spec}: this session already holds GP{}", bench.tap_enable.unwrap().0)),
                Err(e) => bench.tap_enable_bad = Some(e),
            }
        }
        bench.tap_release |= vals.contains_key("--tap-release");
        bench.cmd_name = cmd.path.join(" ");
        Ctx { cmd, json, vals, bench, result: Map::new(), core1_ncf42: None, findings: vec![], warnings: vec![], tck_khz: None, level: None, part: None, events: None }
    }

    /// A line for a person: printed now, or left out with --json (the result has the facts)
    pub fn say(&self, line: impl AsRef<str>) {
        if !self.json {
            emit(false, line.as_ref());
        }
    }

    /// A line on stderr for a person (timings, what was left as it was); left out with --json
    pub fn note(&self, line: impl AsRef<str>) {
        if !self.json {
            emit(true, line.as_ref());
        }
    }

    /// A warning that bears on this command: on stderr, or in the result's `warnings`
    pub fn warn(&mut self, line: impl Into<String>) {
        let l = line.into();
        if !self.json {
            emit(true, &l);
        }
        self.warnings.push(l);
    }

    /// Something a long command saw as it ran (a watch's sample, a capture's hit, UART bytes): sent now to the
    /// session's client, before the answer; the answer still has everything
    pub fn event(&self, v: Value) {
        if let Some(f) = &self.events {
            f(v)
        }
    }

    /// A field of the result
    pub fn put(&mut self, k: &str, v: impl serde::Serialize) {
        self.result.insert(k.into(), serde_json::to_value(v).unwrap_or(Value::Null));
    }

    pub fn has(&self, name: &str) -> bool {
        self.vals.contains_key(name)
    }

    pub fn flag(&self, name: &str) -> bool {
        self.has(name)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.vals.get(name).and_then(|v| v.first()).map(String::as_str)
    }

    pub fn all(&self, name: &str) -> Vec<&str> {
        self.vals.get(name).map(|v| v.iter().map(String::as_str).collect()).unwrap_or_default()
    }

    /// A value the parser has checked is there (a `Pos` or `Need`)
    pub fn req(&self, name: &str) -> &str {
        self.get(name).unwrap_or_else(|| panic!("{name}: the table says it is needed"))
    }

    /// A number or an address, by the argument's type in the table
    fn parse_num(&self, name: &str, v: &str) -> u32 {
        let is_addr = self.cmd.all_args().any(|a| a.name == name && a.ty == Ty::Addr);
        if is_addr { addr(v) } else { num(v) }.expect("checked by the parser")
    }

    pub fn num(&self, name: &str) -> Option<u32> {
        self.get(name).map(|v| self.parse_num(name, v))
    }

    pub fn num_or(&self, name: &str, default: u32) -> u32 {
        self.num(name).unwrap_or(default)
    }

    pub fn nums(&self, name: &str) -> Vec<u32> {
        self.all(name).iter().map(|v| self.parse_num(name, v)).collect()
    }

    pub fn float_or(&self, name: &str, default: f64) -> f64 {
        self.get(name).map(|v| v.parse().expect("checked by the parser")).unwrap_or(default)
    }

    pub fn khz(&self, default: dory_probe::tck::Khz) -> dory_probe::tck::Khz {
        dory_probe::tck::parse_khz(self.get("--khz").map(|k| if k.starts_with("auto") { k.to_string() } else { num(k).unwrap().to_string() }).as_deref(), default).expect("checked by the parser")
    }

    /// A file's bytes
    pub fn read_file(&self, path: &str) -> Result<Vec<u8>, Fail> {
        crate::vfs::read(path).map_err(|e| Fail::file(path, e))
    }

    pub fn read_text(&self, path: &str) -> Result<String, Fail> {
        crate::vfs::read_to_string(path).map_err(|e| Fail::file(path, e))
    }

    pub fn write_file(&self, path: &str, bytes: impl AsRef<[u8]>) -> Result<(), Fail> {
        crate::vfs::write(path, bytes.as_ref()).map_err(|e| Fail::file(path, e))
    }
}

/// Which command a line names: the longest path that matches its first words
pub fn find(table: &'static [Cmd], words: &[String]) -> Option<&'static Cmd> {
    table.iter().filter(|c| c.path.len() <= words.len() && c.path.iter().zip(words).all(|(p, w)| p == w)).max_by_key(|c| c.path.len())
}

/// The arguments after the command's name, checked against its table entry
pub fn parse(cmd: &'static Cmd, rest: &[String]) -> Result<BTreeMap<&'static str, Vec<String>>, Fail> {
    let name = cmd.name();
    let bad = |m: String| Fail::usage(format!("dory {name}: {m}"));
    let mut vals: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let positional: Vec<&Arg> = cmd.args.iter().filter(|a| matches!(a.how, How::Pos | How::PosOpt | How::PosMany | How::PosAny)).collect();
    let mut words = vec![];
    let mut i = 0;
    while i < rest.len() {
        let w = &rest[i];
        if w.starts_with("--") {
            let a = cmd.all_args().find(|a| a.name == w && !matches!(a.how, How::Pos | How::PosOpt | How::PosMany | How::PosAny)).ok_or_else(|| bad(format!("{w} is not an option of this command")))?;
            match a.how {
                How::Flag => {
                    if vals.insert(a.name, vec![]).is_some() {
                        return Err(bad(format!("{w} given twice")));
                    }
                }
                _ => {
                    let v = rest.get(i + 1).ok_or_else(|| bad(format!("{w} needs a value")))?;
                    a.ty.check(v).map_err(|e| bad(format!("{w}: {e}")))?;
                    let e = vals.entry(a.name).or_default();
                    if !e.is_empty() && a.how != How::Many {
                        return Err(bad(format!("{w} given twice")));
                    }
                    e.push(v.clone());
                    i += 1;
                }
            }
        } else {
            words.push(w.clone());
        }
        i += 1;
    }
    let mut k = 0;
    for a in &positional {
        match a.how {
            How::Pos | How::PosOpt => {
                if let Some(w) = words.get(k) {
                    a.ty.check(w).map_err(|e| bad(format!("{}: {e}", a.name)))?;
                    vals.insert(a.name, vec![w.clone()]);
                    k += 1;
                } else if a.how == How::Pos {
                    return Err(bad(format!("{} is needed", a.name)));
                }
            }
            _ => {
                let v: Vec<String> = words[k.min(words.len())..].to_vec();
                if v.is_empty() && a.how == How::PosMany {
                    return Err(bad(format!("{} is needed (one or more)", a.name)));
                }
                for w in &v {
                    a.ty.check(w).map_err(|e| bad(format!("{}: {e}", a.name)))?;
                }
                k += v.len();
                if !v.is_empty() {
                    vals.insert(a.name, v);
                }
            }
        }
    }
    if k < words.len() {
        return Err(bad(format!("{} is more than this command takes", words[k..].join(" "))));
    }
    for a in cmd.all_args().filter(|a| a.how == How::Need) {
        if !vals.contains_key(a.name) {
            return Err(bad(format!("{} is needed", a.name)));
        }
    }
    Ok(vals)
}

/// A probe another process holds: which `dory` session, when one said so (serve.rs `holder`)
pub fn busy_hint(e: Fail, serial: Option<&str>) -> Fail {
    if e.kind != "probe_busy" || e.hint.is_some() {
        return e;
    }
    let held: Vec<(String, u32)> = match serial {
        Some(s) => crate::serve::holder::who(s).map(|p| vec![(s.to_string(), p)]).unwrap_or_default(),
        None => crate::serve::holder::any(),
    };
    match held.first() {
        Some((s, pid)) => {
            let m = format!("{} (a dory session holds {s}: process {pid})", e.message);
            Fail::new("probe_busy", m).hint("send the request to that session, or end it")
        }
        None => e,
    }
}

/// The result shape of docs/148 §148.2
pub fn envelope(ctx: &Ctx, elapsed_ms: u64, err: Option<&Fail>) -> Value {
    let mut v = json!({
        "ok": err.is_none(),
        "command": ctx.cmd.name(),
        "probe": ctx.bench.opened,
        // the part file picked (docs/147), and the level when a session has read the probe's lock (docs/148 §148.4)
        "part": ctx.part,
        "level": ctx.level,
        "tck_khz": ctx.tck_khz,
        "result": Value::Object(ctx.result.clone()),
        "findings": ctx.findings,
        "warnings": ctx.warnings,
        "elapsed_ms": elapsed_ms,
    });
    if let Some(e) = err {
        v["error"] = json!({"kind": e.kind, "message": e.message, "hint": e.hint});
    }
    v
}

/// A usage error before any command was found: exit code 2
fn early(message: String, json: bool, table: &'static [Cmd]) -> i32 {
    if json {
        emit(false, &json!({"ok": false, "command": Value::Null, "error": {"kind": "usage", "message": message, "hint": "dory commands"}}).to_string());
    } else {
        emit(true, &format!("{message}\n\n{}", usage_text(table)));
    }
    2
}

pub fn usage_text(table: &'static [Cmd]) -> String {
    let mut s = String::from("usage (each command's options: dory COMMAND --help; all of them: dory commands):\n");
    for c in table {
        s.push_str(&format!("  dory {:<22} {}\n", c.name(), c.summary));
    }
    s.push_str("numbers are hex with 0x and decimal without; --json gives one JSON object; exit 0 done, 1 failed, 2 usage, 3 timed out");
    s
}

/// One command's help: its usage line and each argument
pub fn help(c: &Cmd) -> String {
    let mut s = format!("{}\n  {} (level: {}{})\n", c.usage_line(), c.summary, c.level.name(), if c.level_note.is_empty() { String::new() } else { format!("; {}", c.level_note) });
    for a in c.all_args() {
        s.push_str(&format!("  {:<14} {}\n", a.name, a.help));
    }
    s.pop();
    s
}

pub fn main(table: &'static [Cmd]) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = run(table, &args);
    if code != 0 {
        std::process::exit(code)
    }
}

/// One command line, its lines through [`emit`]; the exit code. What `dory` runs, and what the page runs.
/// G9532: the commands `--no-bus` lets run, JTAG and OnCE only by G9521's map (no bus access, no core halt on a z7)
/// The commands that run under `--no-bus`, from the table (G9560)
pub fn no_bus_ok(table: &'static [Cmd]) -> Vec<String> {
    table.iter().filter(|c| c.no_bus == NoBus::Runs).map(|c| c.name()).collect()
}

pub fn run(table: &'static [Cmd], args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let words: Vec<String> = args.iter().take_while(|a| !a.starts_with("--")).cloned().collect();
    let Some(cmd) = find(table, &words) else {
        return early(if words.is_empty() { "dory: no command".into() } else { format!("dory: {} is not a command", words.join(" ")) }, json, table);
    };
    let rest = &args[cmd.path.len()..];
    if rest.iter().any(|a| a == "--help") {
        emit(false, &help(cmd));
        return 0;
    }
    let t0 = Instant::now();
    let parsed = parse(cmd, rest);
    let vals = match parsed {
        Ok(v) => v,
        Err(e) => {
            if json {
                let ctx = Ctx::new(cmd, json, BTreeMap::new(), Bench::new(None, None));
                emit(false, &envelope(&ctx, 0, Some(&e.hint(format!("dory {} --help", cmd.name())))).to_string());
            } else {
                emit(true, &format!("{}\nusage: {}", e.message, cmd.usage_line()));
            }
            return 2;
        }
    };
    if let Err(e) = crate::part_cli::load(vals.get("--parts").and_then(|v| v.first()).map(String::as_str)) {
        if json {
            emit(false, &json!({"ok": false, "command": cmd.name(), "error": {"kind": e.kind, "message": e.message, "hint": e.hint}}).to_string());
        } else {
            emit(true, &format!("dory {}: {}", cmd.name(), e.message));
        }
        return e.exit_code();
    }
    let bench = Bench::new(vals.get("--probe").and_then(|v| v.first()).map(String::as_str), vals.get("--fake").and_then(|v| v.first()).map(String::as_str));
    let mut ctx = Ctx::new(cmd, json, vals, bench);
    // G9532: under --no-bus only the commands G9521 found JTAG/OnCE-only run; the rest are refused in one line before
    // the probe is opened (the gate in the OnCE below is the backstop, for a hidden access in an allowed one)
    if ctx.flag("--no-bus") && cmd.no_bus != NoBus::Runs {
        let e = Fail::new("refused_by_policy", format!("refused under --no-bus: {} reads the bus or halts the core (G9521); these run: {}", cmd.name(), no_bus_ok(table).join(", ")));
        if json {
            emit(false, &envelope(&ctx, 0, Some(&e)).to_string());
        } else {
            emit(true, &format!("dory {}: {}", cmd.name(), e.message));
        }
        return e.exit_code();
    }
    // G9532: --no-bus holds for this command only, in every Once it makes
    crate::e200::set_no_bus(ctx.flag("--no-bus").then(|| "refused under --no-bus (an eTPU timing window: no bus reads, halts or resets, G9521)".to_string()));
    // G9830, G9831: an MPC5777C's FlexCAN RXFIR and its RAM window are read only on a command's --raw, this command only
    crate::e200::set_raw_reads(ctx.flag("--raw"));
    let r = (cmd.run)(&mut ctx).map_err(|e| busy_hint(e, ctx.bench.serial()));
    crate::e200::set_no_bus(None);
    crate::e200::set_raw_reads(false);
    let ms = t0.elapsed().as_millis() as u64;
    match r {
        Ok(()) => {
            if json {
                emit(false, &envelope(&ctx, ms, None).to_string());
            }
            0
        }
        Err(e) => {
            if json {
                emit(false, &envelope(&ctx, ms, Some(&e)).to_string());
            } else {
                emit(true, &format!("dory {}: {}", cmd.name(), e.message));
                if let Some(h) = &e.hint {
                    emit(true, &format!("  ({h})"));
                }
            }
            e.exit_code()
        }
    }
}

/// The table as Markdown, for the README (tests/cli.rs checks the README's copy). `--probe`, `--fake`, `--json`,
/// `--part`, `--parts`, `--tap-enable` and `--tap-release` are left out of the rows: the README says them once.
pub fn markdown(table: &'static [Cmd]) -> String {
    let mut s = String::from("| Command | Arguments | Level | What it does |\n|---|---|---|---|\n");
    for c in table {
        let args: Vec<String> = c.all_args().filter(|a| !["--probe", "--fake", "--json", "--part", "--parts", "--tap-enable", "--tap-release"].contains(&a.name)).map(|a| a.word()).collect();
        let args = args.join(" ").replace('|', r"\|");
        let level = if c.level_note.is_empty() { c.level.name().to_string() } else { format!("{} ({})", c.level.name(), c.level_note) };
        s.push_str(&format!("| `dory {}` | {} | {} | {} |\n", c.name(), if args.is_empty() { String::new() } else { format!("`{args}`") }, level, c.summary.replace('|', r"\|")));
    }
    s
}

/// The table as JSON (`dory commands --json`): what `dory serve` and `dory mcp` are to be made from
pub fn table_json(table: &'static [Cmd]) -> Value {
    Value::Array(
        table
            .iter()
            .map(|c| {
                json!({
                    "command": c.name(),
                    "summary": c.summary,
                    "level": c.level.name(),
                    "level_note": c.level_note,
                    "no_bus": c.no_bus == NoBus::Runs,
                    "args": c.all_args().map(|a| json!({
                        "name": a.name,
                        "type": match a.ty { Ty::Num => "number".to_string(), Ty::Addr => "address".into(), Ty::Float => "decimal".into(), Ty::File => "file".into(), Ty::Text => "text".into(), Ty::Khz => "khz".into(), Ty::Choice(c) => format!("one of {}", c.join("|")) },
                        "how": format!("{:?}", a.how).to_lowercase(),
                        "help": a.help,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tap_enable_specs() {
        assert_eq!(parse_tap_enable("GP8"), Ok((8, true)));
        assert_eq!(parse_tap_enable("gp9=low"), Ok((9, false)));
        assert_eq!(parse_tap_enable("10=high"), Ok((10, true)));
        assert!(parse_tap_enable("GP8=up").is_err());
        assert!(parse_tap_enable("GP30").is_err());
        // Dory's own pins (TCK here) are refused by name
        assert!(parse_tap_enable("GP2").unwrap_err().contains("Dory's own"));
    }

    #[test]
    fn the_number_rule() {
        assert_eq!(num("0x20000000"), Ok(0x2000_0000));
        assert_eq!(num("4096"), Ok(4096));
        assert!(num("20000000a").is_err());
        assert!(num("ff").is_err(), "hex needs its 0x");
        assert!(num("-1").is_err());
        assert!(num("0x").is_err());
    }

    #[test]
    fn an_address_says_which_base() {
        assert_eq!(addr("0x40000000"), Ok(0x4000_0000));
        assert_eq!(addr("0d1073741824"), Ok(0x4000_0000));
        let e = addr("40000000").unwrap_err();
        assert!(e.contains("`0x40000000`") && e.contains("`0d40000000`"), "{e}");
        assert!(addr("c3f90004").unwrap_err().contains("`0xc3f90004`"));
        assert!(addr("0dff").is_err());
        assert!(addr("main").is_err());
        assert!(pair("20000000:16", "ADDR:WORDS").is_err());
        assert_eq!(pair("0x20000000:16", "ADDR:WORDS").unwrap(), (0x2000_0000, 16));
    }
}
