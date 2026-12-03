//! Pin checks through the debug port (dulse-design docs/144 §144.2-144.4): with the core halted, the GPIO registers
//! set each pin's pull or drive, and the input registers read what the board does with it.
//!
//! Dory knows nothing about GPIO. What a pin's pull-up, pull-down and drives are, as register field writes, comes in a
//! [`PinList`] (from `dulsec board pins`, or written by hand for a part with no model). From it:
//!
//! 1. The pull pass: every tested pin pulled up, then down, sampled straight after and again after a settle. Nothing
//!    is driven harder than the part's own pulls, so this is safe on any board. Each pin gets a [`Class`].
//! 2. The walking test, only on pins the pull pass found floating and the list doesn't mark `never_drive`: each one
//!    driven high with every other tested pin pulled down, then driven low with the rest pulled up. A pin that follows
//!    both ways is joined to it. Only one pin drives at a time, so a short costs one pull's current.
//! 3. Every register the check wrote is written back as it was found (Q5), the clock enables last.
//!
//! The steps run as engine scripts on the probe ([`EngineRunner`]); [`ModelRunner`] runs the same scripts on the
//! engine model, for tests against a simulated board.

use crate::dap::{Access, Error, Transport};
use crate::engine::{transfer, transfer_words, Script, CSW_WORD, NO_EMIT};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Hex strings in the JSON ("0x40020000"); numbers are taken too
pub mod hexs {
    use serde::{de, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &u32, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{v:#x}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum N {
            S(String),
            N(u32),
        }
        match N::deserialize(d)? {
            N::N(n) => Ok(n),
            N::S(s) => {
                let t = s.trim();
                let r = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                    Some(h) => u32::from_str_radix(&h.replace('_', ""), 16),
                    None => t.replace('_', "").parse(),
                };
                r.map_err(|_| de::Error::custom(format!("not a number: {s:?}")))
            }
        }
    }
}

/// One register field write: register = (register & !mask) | value
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldOp {
    #[serde(with = "hexs")]
    pub addr: u32,
    #[serde(with = "hexs")]
    pub mask: u32,
    #[serde(with = "hexs")]
    pub value: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PinOps {
    pub pull_up: Vec<FieldOp>,
    pub pull_down: Vec<FieldOp>,
    pub drive_high: Vec<FieldOp>,
    pub drive_low: Vec<FieldOp>,
    /// an input with no pull (docs/152 W8); empty where the part file doesn't say how
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub float: Vec<FieldOp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pin {
    pub name: String,
    /// the input register, and the pin's bit in it
    #[serde(with = "hexs")]
    pub read: u32,
    pub bit: u8,
    pub ops: PinOps,
    /// left alone entirely, and why (a debug pin, say)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<String>,
    /// pulled and read, never driven, and why (another chip's output, a FET gate)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub never_drive: Option<String>,
    /// the classes the board allows ("H", "F|L"), and why
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_why: Option<String>,
    /// pins with the same net are joined on the board: the walking test must find them shorted
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinList {
    pub part: String,
    #[serde(default)]
    pub source: String,
    /// written before anything else and put back last (the ports' clock enables)
    #[serde(default)]
    pub setup: Vec<FieldOp>,
    /// the order the pin registers are written in within a step (the output level before the mode, say)
    #[serde(with = "hexvec")]
    pub registers: Vec<u32>,
    pub pins: Vec<Pin>,
}

mod hexvec {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u32], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().map(|x| format!("{x:#x}")))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u32>, D::Error> {
        #[derive(Deserialize)]
        struct W(#[serde(with = "super::hexs")] u32);
        Ok(Vec::<W>::deserialize(d)?.into_iter().map(|w| w.0).collect())
    }
}

impl PinList {
    /// Every op names a register in `registers` (or `setup`), every pin has its four op lists
    pub fn check(&self) -> Result<(), String> {
        let setup: Vec<u32> = self.setup.iter().map(|o| o.addr).collect();
        for p in &self.pins {
            if p.bit > 31 {
                return Err(format!("{}: bit {} is not in a 32-bit register", p.name, p.bit));
            }
            for (what, ops) in [("pull_up", &p.ops.pull_up), ("pull_down", &p.ops.pull_down), ("drive_high", &p.ops.drive_high), ("drive_low", &p.ops.drive_low), ("float", &p.ops.float)] {
                if ops.is_empty() && p.skip.is_none() && what != "float" {
                    return Err(format!("{}: no {what} ops", p.name));
                }
                for o in ops {
                    if !self.registers.contains(&o.addr) {
                        return Err(format!("{}: {what} writes {:#x}, which is not in `registers`", p.name, o.addr));
                    }
                    if setup.contains(&o.addr) {
                        return Err(format!("{}: {what} writes {:#x}, a setup register", p.name, o.addr));
                    }
                }
            }
        }
        let mut names: Vec<&str> = self.pins.iter().map(|p| p.name.as_str()).collect();
        names.sort();
        if let Some(w) = names.windows(2).find(|w| w[0] == w[1]) {
            return Err(format!("{} is listed twice", w[0]));
        }
        Ok(())
    }

    /// The input registers, each once
    pub fn reads(&self) -> Vec<u32> {
        let mut r = vec![];
        for p in self.pins.iter().filter(|p| p.skip.is_none()) {
            if !r.contains(&p.read) {
                r.push(p.read);
            }
        }
        r
    }
}

// ------------------------------------------------------------------ steps and runners

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Write(u32, u32),
    Delay(u32),
    /// read these registers, `times` times in a row: one result of addrs.len() * times words
    Sample(Vec<u32>, u32),
}

pub trait Runner {
    /// One result per Sample step, in order
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error>;
}

/// Engine scripts for the steps: each script starts by selecting AP 0's word accesses; writes in a row go in one
/// transfer, a sample in as many as its reads need (255 accesses a transfer), each emitted. Returns the scripts and,
/// for each, which Sample step each of its records belongs to.
pub fn scripts(steps: &[Step]) -> Vec<(Vec<u8>, Vec<usize>)> {
    const SCRIPT_MAX: usize = 18 * 1024;
    const ACCESSES: usize = 254;
    let start = || {
        let mut s = Script::new();
        s.dap(NO_EMIT, &transfer(&[Access::DpWrite(crate::adi::DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD)]));
        s
    };
    let mut out = vec![];
    let mut s = start();
    let mut owners = vec![];
    let mut sample_no = 0;
    let mut i = 0;
    while i < steps.len() {
        if s.0.len() > SCRIPT_MAX {
            out.push((std::mem::replace(&mut s, start()).0, std::mem::take(&mut owners)));
        }
        match &steps[i] {
            Step::Write(..) => {
                let mut acc = vec![];
                while let Some(Step::Write(a, v)) = steps.get(i) {
                    if acc.len() + 2 > ACCESSES {
                        break;
                    }
                    acc.push(Access::ApWrite(0x4, *a));
                    acc.push(Access::ApWrite(0xC, *v));
                    i += 1;
                }
                s.dap(NO_EMIT, &transfer(&acc));
                continue;
            }
            Step::Delay(us) => {
                if *us > 0 {
                    s.delay_us(*us);
                }
            }
            Step::Sample(addrs, times) => {
                let mut acc = vec![];
                for _ in 0..*times {
                    for &a in addrs {
                        if acc.len() + 2 > ACCESSES {
                            s.dap(0, &transfer(&acc));
                            owners.push(sample_no);
                            acc.clear();
                        }
                        acc.push(Access::ApWrite(0x4, a));
                        acc.push(Access::ApRead(0xC));
                    }
                }
                if !acc.is_empty() {
                    s.dap(0, &transfer(&acc));
                    owners.push(sample_no);
                }
                sample_no += 1;
            }
        }
        i += 1;
    }
    out.push((s.0, owners));
    out
}

fn collect(results: &mut Vec<Vec<u32>>, owners: &[usize], records: Vec<Vec<u8>>) -> Result<(), Error> {
    if records.len() != owners.len() {
        return Err(Error::Transport(format!("a pin script gave {} records, {} expected", records.len(), owners.len())));
    }
    for (o, r) in owners.iter().zip(records) {
        while results.len() <= *o {
            results.push(vec![]);
        }
        results[*o].extend(transfer_words(&r)?);
    }
    Ok(())
}

fn sample_count(steps: &[Step]) -> usize {
    steps.iter().filter(|s| matches!(s, Step::Sample(..))).count()
}

pub struct EngineRunner<'a> {
    pub d: &'a mut dyn crate::link::Link,
}

impl Runner for EngineRunner<'_> {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        let mut res = vec![];
        for (s, owners) in scripts(steps) {
            let recs = crate::doctor::run_collect(self.d, &s)?;
            collect(&mut res, &owners, recs)?;
        }
        res.resize(sample_count(steps), vec![]);
        Ok(res)
    }
}

/// [`EngineRunner`] that adds up how long its scripts ran on the probe (their Done frames: no USB time in it)
pub struct TimedEngine<'a> {
    pub d: &'a mut dyn crate::link::Link,
    pub probe_us: u64,
}

impl Runner for TimedEngine<'_> {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        let mut res = vec![];
        for (s, owners) in scripts(steps) {
            let (recs, us) = crate::doctor::run_collect_timed(self.d, &s)?;
            self.probe_us += us as u64;
            collect(&mut res, &owners, recs)?;
        }
        res.resize(sample_count(steps), vec![]);
        Ok(res)
    }
}

/// The same scripts on the engine model (engine_model.rs), over any transport
pub struct ModelRunner<T: Transport> {
    pub model: crate::engine_model::Model<T>,
}

impl<T: Transport> Runner for ModelRunner<T> {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        let mut res = vec![];
        for (s, owners) in scripts(steps) {
            let ev = self.model.run(&s, None);
            let mut recs = vec![];
            for e in ev {
                match e {
                    crate::engine::Event::Record { data, .. } => recs.push(data),
                    crate::engine::Event::Done { reason, .. } if reason != 0 => {
                        return Err(Error::Transport(format!("the pin script stopped: {}", crate::engine::done_reason(reason))))
                    }
                    _ => {}
                }
            }
            collect(&mut res, &owners, recs)?;
        }
        res.resize(sample_count(steps), vec![]);
        Ok(res)
    }
}

/// The steps as plain DAP_Transfer commands from the host, for a probe with no engine (or a Dory on JTAG): one USB
/// round trip per 64-byte packet, so far slower than [`EngineRunner`]
pub struct DapRunner<'a, T: Transport> {
    pub dap: &'a mut crate::dap::Dap<T>,
}

impl<T: Transport> Runner for DapRunner<'_, T> {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        // 64-byte packets: a request of 3 + 5 per write, or 3 + 6 per read (TAR, then DRW), and 3 + 4 per read back
        const WRITES: usize = 6;
        const READS: usize = 10;
        let sel = [Access::DpWrite(crate::adi::DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD)];
        self.dap.transfer(&sel)?;
        let mut res = vec![];
        let mut i = 0;
        while i < steps.len() {
            match &steps[i] {
                Step::Write(..) => {
                    let mut acc = vec![];
                    while let Some(Step::Write(a, v)) = steps.get(i) {
                        if acc.len() / 2 == WRITES {
                            break;
                        }
                        acc.push(Access::ApWrite(0x4, *a));
                        acc.push(Access::ApWrite(0xC, *v));
                        i += 1;
                    }
                    self.dap.transfer(&acc)?;
                    continue;
                }
                Step::Delay(us) => crate::clock::sleep(std::time::Duration::from_micros(*us as u64)),
                Step::Sample(addrs, times) => {
                    let all: Vec<u32> = (0..*times).flat_map(|_| addrs.iter().copied()).collect();
                    let mut words = vec![];
                    for c in all.chunks(READS) {
                        let acc: Vec<Access> = c.iter().flat_map(|&a| [Access::ApWrite(0x4, a), Access::ApRead(0xC)]).collect();
                        words.extend(self.dap.transfer(&acc)?);
                    }
                    res.push(words);
                }
            }
            i += 1;
        }
        Ok(res)
    }
}

/// The registers as found, to put back with [`restore`]
pub struct Saved(BTreeMap<u32, u32>, Vec<u32>);

impl Saved {
    /// A register as it was found
    pub fn value(&self, addr: u32) -> Option<u32> {
        self.0.get(&addr).copied()
    }
}

/// Read the setup registers, write the setup (the ports' clocks on), then read every pin register. In that order
/// because an unclocked port reads 0: on the F429 a save before the clock enable read GPIOA's MODER as 0, and
/// writing that back turned the JTAG pins (PA15, PB3) into inputs.
pub fn save(list: &PinList, runner: &mut dyn Runner) -> Result<Saved, Error> {
    let mut setup_regs = vec![];
    for o in &list.setup {
        if !setup_regs.contains(&o.addr) {
            setup_regs.push(o.addr);
        }
    }
    let mut map: BTreeMap<u32, u32> = setup_regs.iter().copied().zip(runner.run(&[Step::Sample(setup_regs.clone(), 1)])?.remove(0)).collect();
    let mut setup = Regs { order: setup_regs.clone(), cur: map.clone(), hw: map.clone() };
    setup.apply(&list.setup);
    let mut steps = vec![];
    setup.flush(&mut steps);
    steps.push(Step::Sample(list.registers.clone(), 1));
    let v = runner.run(&steps)?.remove(0);
    map.extend(list.registers.iter().copied().zip(v));
    Ok(Saved(map, setup_regs))
}

/// Every tested pin pulled up (or down); [`save`] wrote the setup
pub fn hold_pulls(list: &PinList, runner: &mut dyn Runner, saved: &Saved, up: bool) -> Result<(), Error> {
    let mut steps = vec![];
    let mut regs = Regs { order: list.registers.clone(), cur: saved.0.clone(), hw: BTreeMap::new() };
    for p in list.pins.iter().filter(|p| p.skip.is_none()) {
        regs.apply(if up { &p.ops.pull_up } else { &p.ops.pull_down });
    }
    regs.flush(&mut steps);
    runner.run(&steps)?;
    Ok(())
}

/// Pins held in states one at a time after [`hold_pulls`], for work outside the check (the boundary-scan learn)
pub struct Hold {
    regs: Regs,
}

impl Hold {
    /// The registers as [`hold_pulls`] left them, every tested pin pulled `up` (or down)
    pub fn new(list: &PinList, saved: &Saved, up: bool) -> Hold {
        let mut regs = Regs { order: list.registers.clone(), cur: saved.0.clone(), hw: BTreeMap::new() };
        for p in list.pins.iter().filter(|p| p.skip.is_none()) {
            regs.apply(if up { &p.ops.pull_up } else { &p.ops.pull_down });
        }
        regs.hw = regs.cur.clone();
        Hold { regs }
    }

    /// Apply one pin's ops (its `drive_high`, say) and write what changed
    pub fn set(&mut self, runner: &mut dyn Runner, ops: &[FieldOp]) -> Result<(), Error> {
        self.regs.apply(ops);
        let mut steps = vec![];
        self.regs.flush(&mut steps);
        runner.run(&steps)?;
        Ok(())
    }
}

/// Each tested pin's input bit now
pub fn inputs(list: &PinList, runner: &mut dyn Runner) -> Result<Vec<(String, bool)>, Error> {
    let reads = list.reads();
    let w = runner.run(&[Step::Sample(reads.clone(), 1)])?.remove(0);
    Ok(list.pins.iter().filter(|p| p.skip.is_none()).map(|p| (p.name.clone(), bit(&w, &reads, p, 0))).collect())
}

/// Everything back as [`save`] found it, the setup registers last. `now` is the pin registers as they are (None:
/// take every tested pin as changed), see [`put_back_writes`].
pub fn restore(list: &PinList, runner: &mut dyn Runner, saved: &Saved, now: Option<&BTreeMap<u32, u32>>) -> Result<(), Error> {
    restore_writes(runner, &put_back_writes(list, saved, now))
}

/// The pin's input state as found (its float, pull_up or pull_down ops, whichever the saved registers hold)
fn found_input<'a>(p: &'a Pin, saved: &BTreeMap<u32, u32>) -> Option<&'a [FieldOp]> {
    let holds = |ops: &[FieldOp]| !ops.is_empty() && ops.iter().all(|o| saved.get(&o.addr).is_some_and(|v| v & o.mask == o.value & o.mask));
    [&p.ops.float, &p.ops.pull_up, &p.ops.pull_down].into_iter().find(|ops| holds(ops)).map(|v| v.as_slice())
}

/// [`restore`]'s writes, in its order: what a session keeps on file while it holds the pins, so a later process can
/// put them back if this one dies.
///
/// First each pin that changed is let go: back to its input state as found (mode and pull), or to `float` if it
/// was found as something else (an output, an AF). Then every pin register as found, in the part file's order
/// (the output level before the mode), then the setup. Writing ODR first while a pin was still our output put a
/// ~47 us low on PD5 at every put-back (docs/153's capture of the core-direct UART, W10's trailing 0x00).
pub fn put_back_writes(list: &PinList, saved: &Saved, now: Option<&BTreeMap<u32, u32>>) -> Vec<(u32, u32)> {
    let mut cur: BTreeMap<u32, u32> = list.registers.iter().map(|&a| (a, now.and_then(|n| n.get(&a)).copied().unwrap_or(saved.0[&a]))).collect();
    let before = cur.clone();
    let mut let_go: Vec<u32> = vec![];
    for p in list.pins.iter().filter(|p| p.skip.is_none()) {
        let ops = [&p.ops.pull_up, &p.ops.pull_down, &p.ops.drive_high, &p.ops.drive_low, &p.ops.float];
        let changed = match now {
            None => true,
            Some(_) => ops.iter().flat_map(|v| v.iter()).any(|o| cur.get(&o.addr).map(|v| v & o.mask) != saved.0.get(&o.addr).map(|v| v & o.mask)),
        };
        if !changed {
            continue;
        }
        let go = found_input(p, &saved.0).unwrap_or(&p.ops.float);
        for o in go {
            if let Some(v) = cur.get_mut(&o.addr) {
                *v = (*v & !o.mask) | (o.value & o.mask);
                if !let_go.contains(&o.addr) {
                    let_go.push(o.addr);
                }
            }
        }
    }
    let mut out: Vec<(u32, u32)> = list.registers.iter().filter(|a| let_go.contains(a) && (now.is_none() || cur[a] != before[a])).map(|&a| (a, cur[&a])).collect();
    out.extend(list.registers.iter().chain(&saved.1).map(|&a| (a, saved.0[&a])));
    out
}

pub fn restore_writes(runner: &mut dyn Runner, writes: &[(u32, u32)]) -> Result<(), Error> {
    let steps: Vec<Step> = writes.iter().map(|&(a, v)| Step::Write(a, v)).collect();
    runner.run(&steps)?;
    Ok(())
}

// ------------------------------------------------------------------ the check

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// after the pulls change, before the samples that count
    pub settle_us: u32,
    /// samples after the settle (a pin that changes among them is active)
    pub samples: u32,
    /// a driven pin held this long before the others are read
    pub drive_us: u32,
    /// after a driven pin goes back to its pull, before the next is driven
    pub release_us: u32,
    /// the walking test (false: the pull pass only)
    pub walk: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { settle_us: 5000, samples: 8, drive_us: 50, release_us: 500, walk: true }
    }
}

/// What the pull pass found
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Class {
    /// follows the internal pull both ways: nothing on it stronger
    F,
    /// reads 1 under the pull-down: driven high, or an external pull-up stronger than the internal pull
    H,
    /// reads 0 under the pull-up
    L,
    /// changes from sample to sample: a clock, data
    A,
    /// 0 under the pull-up and 1 under the pull-down, or settled differently from sample to sample
    Odd,
}

impl Class {
    pub fn letter(self) -> &'static str {
        match self {
            Class::F => "F",
            Class::H => "H",
            Class::L => "L",
            Class::A => "A",
            Class::Odd => "?",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PinResult {
    pub name: String,
    pub class: Class,
    /// read differently straight after the pull changed than after the settle (a slow net)
    pub slow: bool,
    /// the settle its class needed (the first pass's, or one ten or a hundred times it)
    pub settle_us: u32,
    /// the ones read under the pull-up and under the pull-down, of 1 + samples each
    pub up_ones: u32,
    pub down_ones: u32,
    /// "skipped", "never driven", "driven", "not floating"
    pub walk: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub pins: Vec<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub part: String,
    pub pins: Vec<PinResult>,
    /// groups of pins the walking test found joined (both ways)
    pub shorts: Vec<Vec<String>>,
    /// (driven, follower, which way): followed only one way, or wasn't back at its pull before the next drive
    pub one_way: Vec<(String, String, String)>,
    pub findings: Vec<Finding>,
    /// pins the walking test drove
    pub driven: usize,
}

struct Regs {
    order: Vec<u32>,
    cur: BTreeMap<u32, u32>,
    hw: BTreeMap<u32, u32>,
}

impl Regs {
    fn apply(&mut self, ops: &[FieldOp]) {
        for o in ops {
            let v = self.cur.entry(o.addr).or_insert(0);
            *v = (*v & !o.mask) | (o.value & o.mask);
        }
    }

    fn flush(&mut self, steps: &mut Vec<Step>) {
        for &a in &self.order {
            let c = self.cur[&a];
            if self.hw.get(&a) != Some(&c) {
                steps.push(Step::Write(a, c));
                self.hw.insert(a, c);
            }
        }
    }
}

fn bit(words: &[u32], reads: &[u32], p: &Pin, sample: usize) -> bool {
    let k = reads.iter().position(|&r| r == p.read).unwrap();
    (words[sample * reads.len() + k] >> p.bit) & 1 != 0
}

/// Run the check. The core must already be halted. Whatever happens, the registers are written back at the end.
pub fn check(list: &PinList, runner: &mut dyn Runner, set: Settings) -> Result<Report, Error> {
    list.check().map_err(Error::Transport)?;
    let tested: Vec<&Pin> = list.pins.iter().filter(|p| p.skip.is_none()).collect();
    let reads = list.reads();
    let saved = save(list, runner)?;
    let result = run_passes(list, &tested, &reads, &saved.0, runner, set);
    let restored = restore(list, runner, &saved, None);
    let r = result?;
    restored?;
    Ok(r)
}

fn run_passes(list: &PinList, tested: &[&Pin], reads: &[u32], saved: &BTreeMap<u32, u32>, runner: &mut dyn Runner, set: Settings) -> Result<Report, Error> {
    // the pull pass (save left the setup written), again at ten times the settle for any pin still moving or held,
    // until their classes stop changing: a net with a lot of capacitance on it takes milliseconds to follow a 40 k
    // pull (PA3 and PA6 on the NUCLEO-F429ZI: held at 5 ms, floating at 50)
    let mut regs = Regs { order: list.registers.clone(), cur: saved.clone(), hw: saved.clone() };
    const MAX_SETTLE_US: u32 = 500_000;
    let mut settle = set.settle_us;
    let mut pins = pull_pass(list, tested, reads, &mut regs, runner, settle, set.samples)?;
    while settle < MAX_SETTLE_US {
        // held pins too: a net that hasn't moved at all in the settle reads steady at its old level, like a held one
        let unsure: Vec<usize> = (0..pins.len()).filter(|&i| pins[i].slow || matches!(pins[i].class, Class::Odd | Class::H | Class::L)).collect();
        if unsure.is_empty() {
            break;
        }
        let next = settle.saturating_mul(10).min(MAX_SETTLE_US);
        let again = pull_pass(list, tested, reads, &mut regs, runner, next, set.samples)?;
        let mut changed = false;
        for &i in &unsure {
            if again[i].class != pins[i].class {
                changed = true;
                pins[i] = PinResult { settle_us: next, ..again[i].clone() };
            } else {
                pins[i].slow |= again[i].slow;
            }
        }
        settle = next;
        if !changed {
            break;
        }
    }
    let base_settle = pins.iter().map(|p| p.settle_us).max().unwrap_or(set.settle_us);
    // the walking test
    let mut shorts: Vec<Vec<String>> = vec![];
    let mut one_way = vec![];
    let mut findings = vec![];
    let mut driven_n = 0;
    let class_of = |name: &str, pins: &[PinResult]| pins.iter().find(|r| r.name == name).map(|r| r.class);
    if set.walk {
        let drive: Vec<usize> = tested.iter().enumerate().filter(|(i, p)| pins[*i].class == Class::F && p.never_drive.is_none()).map(|(i, _)| i).collect();
        for (i, p) in tested.iter().enumerate() {
            pins[i].walk = if p.never_drive.is_some() { "never driven" } else if drive.contains(&i) { "driven" } else { "not floating" };
        }
        driven_n = drive.len();
        // watched: every floating pin, never-driven ones too (an input is safe to pull and read)
        let watch: Vec<usize> = (0..tested.len()).filter(|&i| pins[i].class == Class::F).collect();
        // per direction: for each driven pin, the floating pins that were at their pull before and followed after
        let mut follow: [Vec<Vec<usize>>; 2] = [vec![vec![]; tested.len()], vec![vec![]; tested.len()]];
        let mut lagging: [Vec<Vec<usize>>; 2] = [vec![vec![]; tested.len()], vec![vec![]; tested.len()]];
        let mut weak: [Vec<usize>; 2] = [vec![], vec![]];
        for (dir, high) in [(0usize, true), (1usize, false)] {
            let mut steps = vec![];
            for p in tested {
                regs.apply(if high { &p.ops.pull_down } else { &p.ops.pull_up });
            }
            regs.flush(&mut steps);
            steps.push(Step::Delay(base_settle));
            for &d in &drive {
                let p = tested[d];
                steps.push(Step::Sample(reads.to_vec(), 1));
                regs.apply(if high { &p.ops.drive_high } else { &p.ops.drive_low });
                regs.flush(&mut steps);
                steps.push(Step::Delay(set.drive_us));
                steps.push(Step::Sample(reads.to_vec(), 1));
                regs.apply(if high { &p.ops.pull_down } else { &p.ops.pull_up });
                regs.flush(&mut steps);
                steps.push(Step::Delay(if pins[d].slow { set.release_us.max(pins[d].settle_us) } else { set.release_us }));
            }
            let r = runner.run(&steps)?;
            for (k, &d) in drive.iter().enumerate() {
                let (pre, post) = (&r[2 * k], &r[2 * k + 1]);
                if bit(post, reads, tested[d], 0) != high {
                    weak[dir].push(d);
                }
                for &q in &watch {
                    if q == d {
                        continue;
                    }
                    let (b0, b1) = (bit(pre, reads, tested[q], 0), bit(post, reads, tested[q], 0));
                    if b0 == high {
                        lagging[dir][d].push(q);
                    } else if b1 == high {
                        follow[dir][d].push(q);
                    }
                }
            }
        }
        // joined: followed both ways (either pin driven); groups by union
        let mut parent: Vec<usize> = (0..tested.len()).collect();
        fn root(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        for &d in &drive {
            for &q in &follow[0][d] {
                if follow[1][d].contains(&q) {
                    let (a, b) = (root(&mut parent, d), root(&mut parent, q));
                    parent[a] = b;
                } else {
                    one_way.push((tested[d].name.clone(), tested[q].name.clone(), "follows high only".into()));
                }
            }
            for &q in &follow[1][d] {
                if !follow[0][d].contains(&q) {
                    one_way.push((tested[d].name.clone(), tested[q].name.clone(), "follows low only".into()));
                }
            }
            for dir in 0..2 {
                for &q in &lagging[dir][d] {
                    one_way.push((tested[d].name.clone(), tested[q].name.clone(), format!("not back at its pull before the {} drive", if dir == 0 { "high" } else { "low" })));
                }
            }
        }
        // in list order, each group by its first pin
        let mut groups: Vec<(usize, Vec<String>)> = vec![];
        for &d in &watch {
            let r = root(&mut parent, d);
            match groups.iter_mut().find(|g| g.0 == r) {
                Some(g) => g.1.push(tested[d].name.clone()),
                None => groups.push((r, vec![tested[d].name.clone()])),
            }
        }
        shorts = groups.into_iter().map(|g| g.1).filter(|g| g.len() > 1).collect();
        for (dir, w) in weak.iter().enumerate() {
            for &d in w {
                findings.push(Finding { pins: vec![tested[d].name.clone()], text: format!("{} did not read its own drive {} back", tested[d].name, if dir == 0 { "high" } else { "low" }) });
            }
        }
    }
    // against what the board expects
    for (i, p) in tested.iter().enumerate() {
        if let Some(e) = &p.expect {
            if !e.split('|').any(|c| c.trim() == pins[i].class.letter()) {
                findings.push(Finding {
                    pins: vec![p.name.clone()],
                    text: format!("{} is {}, the board expects {e}{}", p.name, pins[i].class.letter(), p.expect_why.as_ref().map(|w| format!(" ({w})")).unwrap_or_default()),
                });
            }
        }
    }
    if set.walk {
        let group_of = |n: &str| shorts.iter().position(|g| g.iter().any(|x| x == n));
        let mut nets: BTreeMap<&str, Vec<&Pin>> = BTreeMap::new();
        for p in tested {
            if let Some(n) = &p.net {
                nets.entry(n).or_default().push(p);
            }
        }
        for (net, ps) in &nets {
            let testable: Vec<&&Pin> = ps.iter().filter(|p| class_of(&p.name, &pins) == Some(Class::F) && p.never_drive.is_none()).collect();
            for w in testable.windows(2) {
                if group_of(&w[0].name).is_none() || group_of(&w[0].name) != group_of(&w[1].name) {
                    findings.push(Finding { pins: vec![w[0].name.clone(), w[1].name.clone()], text: format!("{} and {} are both on net {net} but aren't joined: one is open", w[0].name, w[1].name) });
                }
            }
        }
        for g in &shorts {
            let net_names: Vec<Option<&String>> = g.iter().map(|n| tested.iter().find(|p| &p.name == n).and_then(|p| p.net.as_ref())).collect();
            if net_names.iter().any(|n| n.is_none() || *n != net_names[0]) {
                findings.push(Finding { pins: g.clone(), text: format!("{} are joined, and the board doesn't put them on one net", g.join(", ")) });
            }
        }
    }
    Ok(Report { part: list.part.clone(), pins, shorts, one_way, findings, driven: driven_n })
}

fn pull_pass(_list: &PinList, tested: &[&Pin], reads: &[u32], regs: &mut Regs, runner: &mut dyn Runner, settle_us: u32, samples: u32) -> Result<Vec<PinResult>, Error> {
    let mut steps = vec![];
    for up in [true, false] {
        for p in tested {
            regs.apply(if up { &p.ops.pull_up } else { &p.ops.pull_down });
        }
        regs.flush(&mut steps);
        steps.push(Step::Sample(reads.to_vec(), 1));
        steps.push(Step::Delay(settle_us));
        steps.push(Step::Sample(reads.to_vec(), samples.max(1)));
    }
    let r = runner.run(&steps)?;
    let n = samples.max(1) as usize;
    let mut pins = vec![];
    for p in tested {
        let up_early = bit(&r[0], reads, p, 0);
        let up: Vec<bool> = (0..n).map(|s| bit(&r[1], reads, p, s)).collect();
        let down_early = bit(&r[2], reads, p, 0);
        let down: Vec<bool> = (0..n).map(|s| bit(&r[3], reads, p, s)).collect();
        let steady = |v: &[bool]| v.iter().all(|&b| b == v[0]);
        let flips = |v: &[bool]| v.windows(2).filter(|w| w[0] != w[1]).count();
        let class = if flips(&up) + flips(&down) >= 2 || (!steady(&up) && !steady(&down)) {
            Class::A
        } else if !steady(&up) || !steady(&down) {
            Class::Odd
        } else {
            match (up[0], down[0]) {
                (true, false) => Class::F,
                (true, true) => Class::H,
                (false, false) => Class::L,
                (false, true) => Class::Odd,
            }
        };
        let slow = class != Class::A && (up_early != up[n - 1] || down_early != down[n - 1]);
        let count = |e: bool, v: &[bool]| e as u32 + v.iter().filter(|&&b| b).count() as u32;
        pins.push(PinResult {
            name: p.name.clone(),
            class,
            slow,
            settle_us,
            up_ones: count(up_early, &up),
            down_ones: count(down_early, &down),
            walk: "not floating",
            label: p.label.clone(),
        });
    }
    Ok(pins)
}
