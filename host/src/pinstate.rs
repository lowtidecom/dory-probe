//! Pin state, read and set through two back ends with one interface (dulse-design docs/152 W8).
//!
//! - [`CoreBackend`]: the part file's field writes through the core (docs/144): an input with the pull up, down or
//!   off, or an output high or low, and the input register read. It needs the core halted while it sets pins, and
//!   it puts every register back as it found it.
//! - [`BsBackend`]: boundary scan. SAMPLE reads every pin with the part left alone; EXTEST drives a pin or turns its
//!   output off through its control cell. A BSDL has no pull cells, so boundary scan never sets a pull, and says so
//!   pin by pin. On a part whose EXTEST needs a compliance pattern (the STM32F4's NRST held low) the core is in reset
//!   while boundary scan drives, so the core back end can't read those pins then.
//!
//! Both read pins as a [`PinRead`]: a level, and how the back end sees the pin's configuration ([`Seen`]). Nothing
//! here draws; the page's package view and `dory pkg` show the same JSON.
//!
//! What may be done to a pin at all is [`refusal`]: the package's pad kind, the part file's roles (the debug wire,
//! the crystal), the board file's limits, and with no board file, no driving unless the run names the pin.

use crate::bscan::bsdl::{Bsdl, Disabled};
use crate::bscan::target::{self as tg, CpuRunner, Target, J};
use crate::bscan::{safe_image, set_pin, Drive};
use crate::dap::Error;
use crate::pins::{FieldOp, PinList, Runner, Saved, Step};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// What a pin is asked to be
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Want {
    /// an input with no pull
    Float,
    Up,
    Down,
    High,
    Low,
}

impl Want {
    pub fn parse(s: &str) -> Option<Want> {
        Some(match s.to_ascii_lowercase().as_str() {
            "in" | "input" | "float" | "none" | "z" => Want::Float,
            "up" | "pu" | "pullup" | "pull-up" => Want::Up,
            "down" | "pd" | "pulldown" | "pull-down" => Want::Down,
            "high" | "1" | "h" => Want::High,
            "low" | "0" | "l" => Want::Low,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Want::Float => "in",
            Want::Up => "up",
            Want::Down => "down",
            Want::High => "high",
            Want::Low => "low",
        }
    }

    pub fn drives(self) -> bool {
        matches!(self, Want::High | Want::Low)
    }
}

/// A pull, as a back end sees it
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Pull {
    Up,
    Down,
    None,
    /// the back end can't see pulls (boundary scan)
    Unknown,
}

/// A pin's configuration as one back end sees it
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    Input(Pull),
    Output(bool),
    /// configured as something the back end doesn't name (an alternate function, analog, open drain), and why
    Other(String),
    /// not known, and why
    Unknown(String),
}

impl Seen {
    pub fn json(&self) -> Value {
        match self {
            Seen::Input(p) => json!({"mode": "input", "pull": p}),
            Seen::Output(l) => json!({"mode": "output", "level": *l as u8}),
            Seen::Other(w) => json!({"mode": "other", "why": w}),
            Seen::Unknown(w) => json!({"mode": "unknown", "why": w}),
        }
    }

    pub fn words(&self) -> String {
        match self {
            Seen::Input(Pull::None) => "input, no pull".into(),
            Seen::Input(Pull::Up) => "input, pulled up".into(),
            Seen::Input(Pull::Down) => "input, pulled down".into(),
            Seen::Input(Pull::Unknown) => "not driven (input; pull not seen)".into(),
            Seen::Output(l) => format!("output {}", if *l { "high" } else { "low" }),
            Seen::Other(w) => format!("other: {w}"),
            Seen::Unknown(w) => format!("? {w}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinRead {
    /// the level at the pad, where the back end reads one
    pub level: Option<bool>,
    pub seen: Seen,
}

impl PinRead {
    pub fn json(&self) -> Value {
        let mut v = self.seen.json();
        v["level"] = self.level.map(|l| json!(l as u8)).unwrap_or(Value::Null);
        if let Seen::Output(l) = self.seen {
            v["driven"] = json!(l as u8);
        }
        v
    }
}

/// How a back end reaches the part: the core's registers by a [`Runner`] (SWD, or the JTAG-DP), or the JTAG chain's
/// adapter ([`Target`]), which also reaches the core
pub enum Via<'a> {
    Core(&'a mut dyn Runner),
    Chain(&'a mut dyn Target),
}

impl Via<'_> {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        match self {
            Via::Core(r) => r.run(steps),
            Via::Chain(t) => CpuRunner(&mut **t).run(steps),
        }
    }

    fn target(&mut self) -> Result<&mut dyn Target, Error> {
        match self {
            Via::Chain(t) => Ok(&mut **t),
            Via::Core(_) => Err(Error::Unsupported("boundary scan needs the JTAG chain (this run is on the core's registers only)".into())),
        }
    }
}

/// One interface over the two back ends
pub trait Backend {
    /// "core" or "bs"
    fn name(&self) -> &'static str;
    /// Why this back end can't do `want` on `pin`, if it can't (a pull by boundary scan, a pin with no cells)
    fn cannot(&self, pin: &str, want: Want) -> Option<String>;
    /// A note about doing `want` on `pin` that isn't a refusal (what a pin with its output off floats to)
    fn note(&self, _pin: &str, _want: Want) -> Option<String> {
        None
    }
    /// Every pin it knows, as `pins` names them
    fn read(&mut self, via: &mut Via, pins: &[String]) -> Result<BTreeMap<String, PinRead>, Error>;
    /// Set pins; the ones not named stay as they are
    fn set(&mut self, via: &mut Via, want: &[(String, Want)]) -> Result<(), Error>;
    /// Everything put back as it was before the first `set`; nothing if nothing was set
    fn restore(&mut self, via: &mut Via) -> Result<(), Error>;
    /// Anything set and not put back yet
    fn holding(&self) -> bool;
}

// ------------------------------------------------------------------ the core

pub struct CoreBackend {
    pub list: PinList,
    /// pins whose weak pulls don't take (the part file's `no_pull`)
    pub no_pull: BTreeSet<String>,
    saved: Option<Saved>,
    cur: BTreeMap<u32, u32>,
}

fn holds(ops: &[FieldOp], regs: &BTreeMap<u32, u32>) -> Option<bool> {
    if ops.is_empty() {
        return Some(false);
    }
    let mut all = true;
    for o in ops {
        all &= regs.get(&o.addr)? & o.mask == o.value;
    }
    Some(all)
}

impl CoreBackend {
    pub fn new(list: PinList, no_pull: BTreeSet<String>) -> CoreBackend {
        CoreBackend { list, no_pull, saved: None, cur: BTreeMap::new() }
    }

    fn pin(&self, name: &str) -> Option<&crate::pins::Pin> {
        self.list.pins.iter().find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// The writes that put everything back as found (the setup last), while holding: kept on file by a session
    pub fn put_back_writes(&self) -> Option<Vec<(u32, u32)>> {
        self.saved.as_ref().map(|s| crate::pins::put_back_writes(&self.list, s, Some(&self.cur)))
    }

    /// The pin registers as this backend has them now (while holding)
    pub fn now(&self) -> BTreeMap<u32, u32> {
        self.cur.clone()
    }

    /// Back to registers [`CoreBackend::now`] gave, inside the hold: what changed since is written again
    pub fn back_to(&mut self, via: &mut Via, regs: &BTreeMap<u32, u32>) -> Result<(), Error> {
        let steps: Vec<Step> = self.list.registers.iter().filter(|a| regs.get(a).is_some() && self.cur.get(a) != regs.get(a)).map(|&a| Step::Write(a, regs[&a])).collect();
        self.cur = regs.clone();
        if !steps.is_empty() {
            via.run(&steps)?;
        }
        Ok(())
    }

    fn ops(&self, name: &str, w: Want) -> Option<&[FieldOp]> {
        let p = self.pin(name)?;
        Some(match w {
            Want::Float => &p.ops.float,
            Want::Up => &p.ops.pull_up,
            Want::Down => &p.ops.pull_down,
            Want::High => &p.ops.drive_high,
            Want::Low => &p.ops.drive_low,
        })
    }

    /// How the registers have the pin, by which of its op lists they hold: the drives first (they also clear the
    /// pull), then the pulls, then no pull
    fn seen(&self, p: &crate::pins::Pin, regs: &BTreeMap<u32, u32>) -> Seen {
        let order = [(Want::High, &p.ops.drive_high), (Want::Low, &p.ops.drive_low), (Want::Up, &p.ops.pull_up), (Want::Down, &p.ops.pull_down), (Want::Float, &p.ops.float)];
        for (w, ops) in order {
            match holds(ops, regs) {
                Some(true) => {
                    return match w {
                        Want::High => Seen::Output(true),
                        Want::Low => Seen::Output(false),
                        Want::Up => Seen::Input(Pull::Up),
                        Want::Down => Seen::Input(Pull::Down),
                        Want::Float => Seen::Input(Pull::None),
                    }
                }
                Some(false) => {}
                None => return Seen::Unknown("a register of its ops wasn't read".into()),
            }
        }
        Seen::Other("none of the part file's input or output states: an alternate function, analog, or open drain, by its registers".into())
    }
}

impl Backend for CoreBackend {
    fn name(&self) -> &'static str {
        "core"
    }

    fn cannot(&self, pin: &str, want: Want) -> Option<String> {
        let Some(p) = self.pin(pin) else {
            return Some(format!("{pin} is not a pin of {}'s part file", self.list.part));
        };
        if let Some(s) = &p.skip {
            return Some(s.clone());
        }
        if want == Want::Float && p.ops.float.is_empty() {
            return Some("the part file has no writes for an input with no pull (its pins have no `float`)".into());
        }
        if matches!(want, Want::Up | Want::Down) && self.no_pull.contains(&p.name) {
            return Some("its weak pulls don't take (the part file's no_pull: a pad with no pull devices)".into());
        }
        None
    }

    fn read(&mut self, via: &mut Via, pins: &[String]) -> Result<BTreeMap<String, PinRead>, Error> {
        let mut addrs: Vec<u32> = self.list.setup.iter().map(|o| o.addr).collect();
        addrs.extend(self.list.registers.iter().copied());
        addrs.extend(self.list.reads());
        addrs.dedup();
        let mut uniq = vec![];
        for a in addrs {
            if !uniq.contains(&a) {
                uniq.push(a);
            }
        }
        let words = via.run(&[Step::Sample(uniq.clone(), 1)])?.remove(0);
        let regs: BTreeMap<u32, u32> = uniq.iter().copied().zip(words).collect();
        // the ports' clocks: off, a port's registers read 0 and say nothing
        let clocks_off = !self.list.setup.iter().all(|o| regs.get(&o.addr).is_some_and(|v| v & o.mask == o.value));
        let mut out = BTreeMap::new();
        for name in pins {
            let Some(p) = self.pin(name) else { continue };
            let level = regs.get(&p.read).map(|w| w >> p.bit & 1 == 1);
            let mine: Vec<u32> = [&p.ops.drive_high, &p.ops.pull_up].iter().flat_map(|v| v.iter().map(|o| o.addr)).collect();
            let seen = if clocks_off && mine.iter().all(|a| regs.get(a) == Some(&0)) && self.saved.is_none() {
                Seen::Unknown("its port's clock may be off (the part file's setup isn't on), so its registers read 0".into())
            } else {
                self.seen(p, &regs)
            };
            out.insert(name.clone(), PinRead { level, seen });
        }
        Ok(out)
    }

    fn set(&mut self, via: &mut Via, want: &[(String, Want)]) -> Result<(), Error> {
        for (n, w) in want {
            if let Some(why) = self.cannot(n, *w) {
                return Err(Error::Refused(format!("{n} {}: {why}", w.name())));
            }
        }
        if self.saved.is_none() {
            let mut r = ViaRunner(via);
            let s = crate::pins::save(&self.list, &mut r)?;
            self.cur = self.list.registers.iter().filter_map(|&a| s.value(a).map(|v| (a, v))).collect();
            self.saved = Some(s);
        }
        let before = self.cur.clone();
        for (n, w) in want {
            for o in self.ops(n, *w).unwrap_or(&[]).to_vec() {
                let v = self.cur.entry(o.addr).or_default();
                *v = (*v & !o.mask) | o.value;
            }
        }
        // in the part file's register order: the output level before the mode, so a pin turned to an output starts
        // at its level
        let steps: Vec<Step> = self.list.registers.iter().filter(|a| self.cur.get(a) != before.get(a)).map(|&a| Step::Write(a, self.cur[&a])).collect();
        if !steps.is_empty() {
            via.run(&steps)?;
        }
        Ok(())
    }

    fn restore(&mut self, via: &mut Via) -> Result<(), Error> {
        if let Some(s) = self.saved.take() {
            crate::pins::restore(&self.list, &mut ViaRunner(via), &s, Some(&self.cur))?;
            self.cur.clear();
        }
        Ok(())
    }

    fn holding(&self) -> bool {
        self.saved.is_some()
    }
}

/// A [`Via`] as the pin checks' [`Runner`]
pub struct ViaRunner<'a, 'b>(pub &'a mut Via<'b>);

impl Runner for ViaRunner<'_, '_> {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        self.0.run(steps)
    }
}

// ------------------------------------------------------------------ boundary scan

pub struct BsBackend {
    pub bsdl: Bsdl,
    /// the pin's name to the BSDL's port ("PA0" -> "PAD_0"), where they differ
    pub ports: BTreeMap<String, String>,
    safe: Vec<bool>,
    img: Vec<bool>,
    extest: bool,
}

impl BsBackend {
    pub fn new(bsdl: Bsdl, ports: BTreeMap<String, String>) -> BsBackend {
        let safe = safe_image(&bsdl);
        BsBackend { img: safe.clone(), safe, bsdl, ports, extest: false }
    }

    fn port(&self, pin: &str) -> String {
        self.ports.get(pin).cloned().unwrap_or_else(|| pin.to_string())
    }

    /// The compliance pattern EXTEST is run under, in words ("NRST low"), if the BSDL has one
    pub fn compliance(&self) -> Option<String> {
        if self.bsdl.compliance.is_empty() {
            return None;
        }
        Some(self.bsdl.compliance.iter().map(|(p, l)| format!("{p} {}", if *l { "high" } else { "low" })).collect::<Vec<_>>().join(", "))
    }
}

impl Backend for BsBackend {
    fn name(&self) -> &'static str {
        "bs"
    }

    fn cannot(&self, pin: &str, want: Want) -> Option<String> {
        let port = self.port(pin);
        let c = self.bsdl.pin(&port);
        if c == Default::default() {
            return Some(format!("no boundary cells for {pin} in {} (port {port})", self.bsdl.entity));
        }
        match want {
            Want::Up | Want::Down => Some(format!(
                "boundary scan sets no pulls: {} has no pull cells, so {pin} keeps the pull its GPIO had{}",
                self.bsdl.entity,
                if self.bsdl.compliance.is_empty() { String::new() } else { " (the reset value: EXTEST holds the part in reset)".into() }
            )),
            Want::High | Want::Low if c.output.is_none() => Some(format!("{pin} has no output cell (an input-only pad)")),
            Want::Float if c.control.is_none() && c.output.is_some() => Some(format!("{pin}'s output has no control cell: boundary scan can't turn it off")),
            _ => None,
        }
    }

    fn note(&self, pin: &str, want: Want) -> Option<String> {
        if want != Want::Float {
            return None;
        }
        let r = self.bsdl.pin(&self.port(pin)).control?;
        Some(match r.result {
            Disabled::Z => "output off: the pad floats, or is held by its GPIO's reset pull".into(),
            Disabled::Weak0 | Disabled::Pull0 => "output off: the BSDL says it is then pulled low".into(),
            Disabled::Weak1 | Disabled::Pull1 => "output off: the BSDL says it is then pulled high".into(),
            Disabled::Keeper => "output off: a keeper holds the last level".into(),
        })
    }

    fn read(&mut self, via: &mut Via, pins: &[String]) -> Result<BTreeMap<String, PinRead>, Error> {
        let extest = self.extest;
        let img = self.img.clone();
        let safe = self.safe.clone();
        let t = via.target()?;
        let cap = if extest { t.tap(&[J::Dr(img.clone())])?.remove(0) } else { tg::sample(t, &safe)? };
        let mut out = BTreeMap::new();
        for name in pins {
            let port = self.port(name);
            let c = self.bsdl.pin(&port);
            if c == Default::default() {
                continue;
            }
            let level = c.input.map(|k| cap[k]);
            // in SAMPLE an output cell captures the core's data and a control cell the core's output enable
            // (1149.1); in EXTEST they are what this back end drives
            let src = if extest { &img } else { &cap };
            let seen = match (c.output, c.control) {
                (Some(o), Some(r)) => {
                    if src[r.cell] != r.disable {
                        Seen::Output(src[o])
                    } else {
                        Seen::Input(Pull::Unknown)
                    }
                }
                (Some(o), None) => Seen::Output(src[o]),
                (None, _) => Seen::Input(Pull::Unknown),
            };
            out.insert(name.clone(), PinRead { level, seen });
        }
        Ok(out)
    }

    fn set(&mut self, via: &mut Via, want: &[(String, Want)]) -> Result<(), Error> {
        for (n, w) in want {
            if let Some(why) = self.cannot(n, *w) {
                return Err(Error::Refused(format!("{n} {}: {why}", w.name())));
            }
        }
        let mut img = self.img.clone();
        for (n, w) in want {
            let d = match w {
                Want::High => Drive::High,
                Want::Low => Drive::Low,
                _ => Drive::Off,
            };
            set_pin(&self.bsdl, &mut img, &self.port(n), d).map_err(|e| Error::Refused(e.to_string()))?;
        }
        let first = !self.extest;
        let safe = self.safe.clone();
        let t = via.target()?;
        let (pre, ext) = (t.ops().preload, t.ops().extest);
        if first {
            t.extest_begin()?;
            if let Err(e) = t.tap(&[J::Ir(pre), J::Dr(safe), J::Ir(ext), J::Dr(img.clone())]) {
                let _ = t.extest_end();
                return Err(e);
            }
        } else {
            t.tap(&[J::Dr(img.clone())])?;
        }
        self.extest = true;
        self.img = img;
        Ok(())
    }

    fn restore(&mut self, via: &mut Via) -> Result<(), Error> {
        if !self.extest {
            return Ok(());
        }
        let safe = self.safe.clone();
        let t = via.target()?;
        let id = t.ops().idcode;
        let r = t.tap(&[J::Dr(safe.clone()), J::Ir(id)]);
        let e = t.extest_end();
        self.extest = false;
        self.img = safe;
        r?;
        e
    }

    fn holding(&self) -> bool {
        self.extest
    }
}

// ------------------------------------------------------------------ what may be done to a pin

/// The board's half for one pin: a board file row's test and why (docs/147 §147.7)
#[derive(Debug, Clone, Default)]
pub struct BoardLimit {
    /// "yes", "pull" or "skip"
    pub test: String,
    pub why: String,
}

/// Why `want` is refused on a pin, whatever the back end, or None. In order: the pad isn't an io (a supply, the
/// crystal, a strap); the part file gives the pin a role (the debug wire, the oscillator, a boot pin): never set;
/// the board file skips it, or allows only pulls; with no board file, a drive needs the run to name the pin
/// (`--allow`), since what the board ties it to isn't known. A pull is a few tens of kilohms, so with no board file
/// it's allowed: that's the pin checks' rule too (docs/144 §144.2).
pub fn refusal(pin: &str, want: Want, pad_kind: Option<crate::package::Kind>, roles: &[String], board: Option<Option<&BoardLimit>>, allowed: bool) -> Option<String> {
    if let Some(why) = pad_kind.and_then(|k| k.never_set()) {
        return Some(format!("{pin}: {why}"));
    }
    if !roles.is_empty() {
        return Some(format!(
            "{pin} is {} (the part file's roles): never set, it would cut the debug wire, stop the clock or change how the part boots",
            roles.join("/")
        ));
    }
    match board {
        Some(Some(b)) if b.test == "skip" => Some(format!("{pin}: the board file skips it ({})", if b.why.is_empty() { "no reason given" } else { &b.why })),
        Some(Some(b)) if b.test == "pull" && want.drives() && !allowed => Some(format!(
            "{pin}: the board file allows only pulls ({}): another driver, a supply or a part that mustn't see a level is on it",
            if b.why.is_empty() { "no reason given" } else { &b.why }
        )),
        None if want.drives() && !allowed => Some(format!(
            "{pin}: no board file, so what the board ties it to isn't known; check the schematic and pass --allow {pin}, or a board file (--board) that says `yes`"
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::Kind;

    #[test]
    fn refusals_follow_the_pad_the_part_and_the_board() {
        let none: [String; 0] = [];
        assert!(refusal("VDD", Want::Up, Some(Kind::Supply), &none, None, true).unwrap().contains("a supply pad"));
        assert!(refusal("PA13", Want::Up, Some(Kind::Io), &["swdio".into(), "tms".into()], None, true).unwrap().contains("swdio/tms"));
        assert!(refusal("PA5", Want::High, Some(Kind::Io), &none, None, false).unwrap().contains("no board file"));
        assert_eq!(refusal("PA5", Want::High, Some(Kind::Io), &none, None, true), None);
        assert_eq!(refusal("PA5", Want::Up, Some(Kind::Io), &none, None, false), None, "a pull needs no board file");
        let pull = BoardLimit { test: "pull".into(), why: "the SBC's INT output".into() };
        assert!(refusal("PA1", Want::Low, Some(Kind::Io), &none, Some(Some(&pull)), false).unwrap().contains("the SBC's INT"));
        assert_eq!(refusal("PA1", Want::Down, Some(Kind::Io), &none, Some(Some(&pull)), false), None);
        let skip = BoardLimit { test: "skip".into(), why: String::new() };
        assert!(refusal("PA2", Want::Up, Some(Kind::Io), &none, Some(Some(&skip)), true).is_some());
        // a board file with no row for the pin: nothing says no
        assert_eq!(refusal("PA3", Want::High, Some(Kind::Io), &none, Some(None), false), None);
    }

    /// A part on a JTAG chain whose core has one STM32-style port: the core's registers in `regs`, SAMPLE capturing
    /// the pins from `levels` (what the board makes them), the core's IDR from the same levels unless `idr_lies`
    struct Mock {
        b: Bsdl,
        ops: tg::Opcodes,
        regs: BTreeMap<u32, u32>,
        board: BTreeMap<String, bool>,
        idr_lies: bool,
        extest: bool,
    }

    const MODER: u32 = 0x4002_0000;
    const PUPDR: u32 = 0x4002_000C;
    const IDR: u32 = 0x4002_0010;
    const ODR: u32 = 0x4002_0014;

    impl Mock {
        /// P0 is GPIO bit 9: driven by the core, else the board, else its pull, else 0
        fn level(&self) -> bool {
            let m = (self.regs.get(&MODER).copied().unwrap_or(0) >> 18) & 3;
            let pu = (self.regs.get(&PUPDR).copied().unwrap_or(0) >> 18) & 3;
            if m == 1 {
                return self.regs.get(&ODR).copied().unwrap_or(0) >> 9 & 1 == 1;
            }
            self.board.get("P0").copied().unwrap_or(pu == 1)
        }
    }

    impl Target for Mock {
        fn name(&self) -> String {
            "mock".into()
        }
        fn ops(&self) -> &tg::Opcodes {
            &self.ops
        }
        fn tap(&mut self, ops: &[J]) -> Result<Vec<Vec<bool>>, Error> {
            let mut out = vec![];
            for j in ops {
                match j {
                    J::Ir(o) => {
                        self.extest = *o == self.ops.extest;
                        out.push(vec![]);
                    }
                    J::Dr(img) => {
                        let mut cap = vec![false; img.len()];
                        let c = self.b.pin("P0");
                        cap[c.input.unwrap()] = self.level();
                        out.push(cap);
                    }
                }
            }
            Ok(out)
        }
        fn cpu(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
            let mut out = vec![];
            for s in steps {
                match s {
                    Step::Write(a, v) => {
                        self.regs.insert(*a, *v);
                    }
                    Step::Sample(addrs, _) => {
                        let l = self.level() != self.idr_lies;
                        out.push(addrs.iter().map(|a| if *a == IDR { (l as u32) << 9 } else { self.regs.get(a).copied().unwrap_or(0) }).collect());
                    }
                    Step::Delay(_) => {}
                }
            }
            Ok(out)
        }
        fn extest_begin(&mut self) -> Result<(), Error> {
            Ok(())
        }
        fn extest_end(&mut self) -> Result<(), Error> {
            Ok(())
        }
        fn finish(&mut self) -> Result<(), Error> {
            Ok(())
        }
    }

    fn mock(idr_lies: bool) -> (Mock, CoreBackend, BsBackend) {
        let b = Bsdl::parse(include_str!("../tests/data/dory_t8.bsd")).unwrap();
        let ops = tg::Opcodes::from_bsdl(&b, "t8").unwrap();
        let f = |v: u32| (3u32 << 18, v << 18);
        let op = |a: u32, (mask, value): (u32, u32)| FieldOp { addr: a, mask, value };
        let pin = crate::pins::Pin {
            name: "P0".into(),
            read: IDR,
            bit: 9,
            ops: crate::pins::PinOps {
                pull_up: vec![op(MODER, f(0)), op(PUPDR, f(1))],
                pull_down: vec![op(MODER, f(0)), op(PUPDR, f(2))],
                drive_high: vec![op(ODR, (1 << 9, 1 << 9)), op(PUPDR, f(0)), op(MODER, f(1))],
                drive_low: vec![op(ODR, (1 << 9, 0)), op(PUPDR, f(0)), op(MODER, f(1))],
                float: vec![op(MODER, f(0)), op(PUPDR, f(0))],
            },
            skip: None,
            never_drive: None,
            expect: None,
            expect_why: None,
            net: None,
            label: String::new(),
        };
        let list = PinList { part: "mock".into(), source: String::new(), setup: vec![], registers: vec![ODR, PUPDR, MODER], pins: vec![pin] };
        let m = Mock { b: b.clone(), ops, regs: BTreeMap::new(), board: BTreeMap::new(), idr_lies, extest: false };
        (m, CoreBackend::new(list, BTreeSet::new()), BsBackend::new(b, BTreeMap::new()))
    }

    #[test]
    fn the_core_and_sample_see_the_same_pin_and_a_board_driver_wins_over_a_pull() {
        let (mut m, mut core, mut bs) = mock(false);
        let p = ["P0".to_string()];
        core.set(&mut Via::Chain(&mut m), &[("P0".into(), Want::Up)]).unwrap();
        let c = core.read(&mut Via::Chain(&mut m), &p).unwrap();
        assert_eq!(c["P0"], PinRead { level: Some(true), seen: Seen::Input(Pull::Up) });
        assert_eq!(bs.read(&mut Via::Chain(&mut m), &p).unwrap()["P0"].level, Some(true));
        // the board holds it low: both read 0, and the core still says pulled up (the registers), which is the finding
        m.board.insert("P0".into(), false);
        let c = core.read(&mut Via::Chain(&mut m), &p).unwrap();
        assert_eq!(c["P0"], PinRead { level: Some(false), seen: Seen::Input(Pull::Up) });
        assert_eq!(bs.read(&mut Via::Chain(&mut m), &p).unwrap()["P0"].level, Some(false));
        core.restore(&mut Via::Chain(&mut m)).unwrap();
        assert!(!core.holding());
        assert_eq!(m.regs.get(&PUPDR), Some(&0), "PUPDR back as it was found");
    }

    #[test]
    fn a_core_that_reads_its_pins_wrong_shows_as_two_levels() {
        let (mut m, mut core, mut bs) = mock(true);
        let p = ["P0".to_string()];
        core.set(&mut Via::Chain(&mut m), &[("P0".into(), Want::High)]).unwrap();
        let c = core.read(&mut Via::Chain(&mut m), &p).unwrap()["P0"].level;
        let b = bs.read(&mut Via::Chain(&mut m), &p).unwrap()["P0"].level;
        assert_ne!(c, b);
    }

    #[test]
    fn boundary_scan_refuses_a_pull_and_puts_extest_back() {
        let (mut m, _core, mut bs) = mock(false);
        assert!(bs.cannot("P0", Want::Up).unwrap().contains("sets no pulls"));
        assert!(bs.cannot("NOPE", Want::High).unwrap().contains("no boundary cells"));
        bs.set(&mut Via::Chain(&mut m), &[("P0".into(), Want::High)]).unwrap();
        assert!(bs.holding() && m.extest);
        assert_eq!(bs.read(&mut Via::Chain(&mut m), &["P0".into()]).unwrap()["P0"].seen, Seen::Output(true));
        bs.restore(&mut Via::Chain(&mut m)).unwrap();
        assert!(!bs.holding() && !m.extest);
    }

    #[test]
    fn want_words() {
        for (s, w) in [("in", Want::Float), ("up", Want::Up), ("down", Want::Down), ("1", Want::High), ("low", Want::Low)] {
            assert_eq!(Want::parse(s), Some(w));
        }
        assert_eq!(Want::parse("sideways"), None);
    }
}
