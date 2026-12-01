//! `dory bs` on any part: one set of checks (dulse-design docs/144) over a [`Target`] adapter that knows what
//! differs between parts. The adapter owns the chain (how the probe gets to JTAG, the IR lengths, where the
//! boundary-scan TAP sits, the core halted on connect and put back at the end), the scans on the boundary TAP
//! (only the instructions a document lists: [`Opcodes`]), the core's register access for the pin checks, and what
//! EXTEST needs around it (a compliance pin held, a reset after it).
//!
//! Adapters: [`super::stm32f4`] (the JTAG-DP and the boundary TAP as two TAPs on one chain, NRST held for EXTEST)
//! and [`super::mpc5606b`] (one TAP shared by the JTAGC and the e200 OnCE). [`Kind::pick`] chooses one from the
//! chain's IDCODEs.
//!
//! Every check here goes through [`Target::tap`] and [`Target::cpu`] only, so the fakes (`fake_mpc`, `fake_bs`)
//! run them in CI. Pins are named as the pin list names them; [`Target::bsdl_port`] turns a name into the BSDL's.

use super::bsdl::{Bsdl, CellFunction};
use super::measured::{self, MeasuredPin};
use super::{driven_pins, set_pin, Drive, DrivePolicy};
use crate::dap::Error;
use crate::jtag::ScannedTap;
use crate::pins::{self, Class, Hold, Pin, PinList, Runner, Settings, Step};
use serde::Serialize;
use std::time::{Duration, Instant};

pub(crate) fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

/// What a target can't do, said plainly
pub fn unsupported(target: &str, what: &str) -> Error {
    Error::Unsupported(format!("{target}: {what}"))
}

/// One scan of the boundary-scan TAP, from Run-Test/Idle back to it. An IR scan's value is the opcode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum J {
    Ir(u64),
    Dr(Vec<bool>),
}

/// The boundary TAP's instructions, from a document: the part's BSDL, or the reference manual when no BSDL fits
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opcodes {
    pub ir_len: usize,
    pub idcode: u64,
    pub sample: u64,
    pub preload: u64,
    pub extest: u64,
    pub bypass: u64,
    /// Every instruction [`Target::tap`] may load: (name, opcode)
    pub loadable: Vec<(String, u64)>,
    /// Instructions the document lists that `tap` never loads: (name, opcode, why)
    pub not_loaded: Vec<(String, u64, String)>,
    /// Where the opcodes come from
    pub source: String,
}

impl Opcodes {
    /// From a BSDL's INSTRUCTION_OPCODE: every instruction it names is loadable; PRELOAD falls back to SAMPLE
    /// (one opcode on many parts)
    pub fn from_bsdl(b: &Bsdl, source: &str) -> Result<Opcodes, String> {
        let need = |n: &str| b.opcode(n).ok_or_else(|| format!("the BSDL ({}) has no {n} instruction", b.entity));
        let sample = need("SAMPLE")?;
        Ok(Opcodes {
            ir_len: b.instruction_length,
            idcode: need("IDCODE")?,
            sample,
            preload: b.opcode("PRELOAD").unwrap_or(sample),
            extest: need("EXTEST")?,
            bypass: need("BYPASS")?,
            loadable: b.instructions.iter().flat_map(|i| i.opcodes.iter().map(move |&o| (i.name.to_ascii_uppercase(), o))).collect(),
            not_loaded: vec![],
            source: source.to_string(),
        })
    }

    /// Errs on any IR value that isn't loadable
    pub fn check(&self, ops: &[J]) -> Result<(), Error> {
        for o in ops {
            if let J::Ir(v) = o {
                if let Some((n, _, why)) = self.not_loaded.iter().find(|x| x.1 == *v) {
                    return Err(err(format!("IR {v:0w$b} ({n}) isn't loaded by a boundary-scan command: {why}", w = self.ir_len)));
                }
                if !self.loadable.iter().any(|x| x.1 == *v) {
                    return Err(err(format!("IR {v:0w$b} is not one of the documented instructions ({})", self.source, w = self.ir_len)));
                }
            }
        }
        Ok(())
    }

    /// Instructions that leave the pins with the part's own logic (the rest give them to the boundary register)
    pub fn leaves_pins(&self, v: u64) -> bool {
        v == self.bypass || v == self.idcode || v == self.sample || v == self.preload
    }

    /// The table `write-bsdl` writes when no reference BSDL gives one
    pub fn for_bsdl(&self) -> measured::Opcodes<'_> {
        let mut list: Vec<(String, Vec<u64>)> = vec![];
        let mut add = |n: &str, v: u64| match list.iter_mut().find(|x| x.0 == n) {
            Some(x) if !x.1.contains(&v) => x.1.push(v),
            Some(_) => {}
            None => list.push((n.to_string(), vec![v])),
        };
        add("BYPASS", self.bypass);
        add("EXTEST", self.extest);
        add("SAMPLE", self.sample);
        add("PRELOAD", self.preload);
        add("IDCODE", self.idcode);
        measured::Opcodes { list, source: &self.source }
    }
}

/// What differs between parts. Made by a `connect` that leaves the core halted and the boundary TAP holding IDCODE.
pub trait Target {
    /// The adapter and part, for messages
    fn name(&self) -> String;
    fn ops(&self) -> &Opcodes;
    /// Scans of the boundary TAP in one go (any other TAP in BYPASS); one result per scan, this TAP's bits only (an
    /// IR scan's is its capture). Refuses an opcode [`Opcodes::check`] refuses.
    fn tap(&mut self, ops: &[J]) -> Result<Vec<Vec<bool>>, Error>;
    /// The pin checks' register steps, by the halted core. Errs with [`unsupported`] where the target has no core
    /// access over this chain.
    fn cpu(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error>;
    /// Before EXTEST is loaded: what the part needs held (the STM32F4's NRST low)
    fn extest_begin(&mut self) -> Result<(), Error>;
    /// After EXTEST is off (IDCODE loaded): let go, and the core halted again with its registers at reset
    fn extest_end(&mut self) -> Result<(), Error>;
    /// Bits the chain's other TAPs (in BYPASS, one each) add to a DR scan that runs past this TAP's register: what a
    /// length found by shifting has to lose
    fn bypass_bits(&self) -> usize {
        0
    }
    /// The pin list's name for a pin as the BSDL (and a measured map) names its port
    fn bsdl_port(&self, pin: &str) -> String {
        pin.to_string()
    }
    /// The documented instructions of the chain's other TAPs, probed: (TAP index, IR length, rows)
    fn other_taps_ir(&mut self, _max: usize) -> Result<Vec<(usize, usize, Vec<crate::jtag_ir::Row>)>, Error> {
        Ok(vec![])
    }
    /// A scan program run on the probe (DR scans only, the boundary TAP already in EXTEST): the kept bits
    fn probe_program(&mut self, _start: &[bool], _scans: &[(Vec<bool>, Option<usize>)]) -> Result<Vec<bool>, Error> {
        Err(unsupported(&self.name(), "no on-probe scan program for this target"))
    }
    /// The end of a run, whatever happened: EXTEST off, IDCODE loaded, the core as it was found (or the part reset
    /// to run, where the run reset it)
    fn finish(&mut self) -> Result<(), Error>;
    /// How `finish` leaves the core, for the run's last line
    fn left_as(&self) -> &'static str {
        "the core as found"
    }
}

/// The pin checks' [`Runner`] on a [`Target`]
pub struct CpuRunner<'a, P: Target + ?Sized>(pub &'a mut P);

impl<P: Target + ?Sized> Runner for CpuRunner<'_, P> {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        self.0.cpu(steps)
    }
}

// ------------------------------------------------------------------ which adapter

/// The adapters
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Kind {
    Stm32f4,
    Mpc5606b,
}

/// Boundary-scan IDCODEs that name an adapter (version nibble ignored). Only what has been read on a bench.
pub const KNOWN: &[(u32, Kind, &str)] = &[
    // NUCLEO-F429ZI: the boundary TAP beside the JTAG-DP (0x4BA00477); ST's BSDL for the F42x/43x
    (0x0641_9041, Kind::Stm32f4, "STM32F42x/43x"),
    // TRK-MPC560xB, 2026-11-29; RM Rev. 2 Table 35-2
    (0x06A4_401D, Kind::Mpc5606b, "MPC5606BK"),
];

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Stm32f4, Kind::Mpc5606b];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Stm32f4 => "stm32f4",
            Kind::Mpc5606b => "mpc5606b",
        }
    }

    pub fn from_name(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(s))
    }

    pub fn of_idcode(id: u32) -> Option<Kind> {
        if crate::jtag::is_e200(id) {
            return Some(Kind::Mpc5606b);
        }
        KNOWN.iter().find(|k| k.0 & 0x0FFF_FFFF == id & 0x0FFF_FFFF).map(|k| k.1)
    }

    /// The adapter for a chain: `forced` (`--target`) when given, else the one a scanned IDCODE names. Errs when no
    /// IDCODE names one, or two different ones are named.
    pub fn pick(taps: &[ScannedTap], forced: Option<Kind>) -> Result<Kind, String> {
        if let Some(k) = forced {
            return Ok(k);
        }
        let mut found: Vec<Kind> = taps.iter().filter_map(|t| t.idcode.and_then(Kind::of_idcode)).collect();
        found.dedup();
        let ids: Vec<String> = taps.iter().map(|t| t.idcode.map(|v| format!("{v:#010x}")).unwrap_or("BYPASS".into())).collect();
        match found.as_slice() {
            [k] => Ok(*k),
            [] => Err(format!(
                "no adapter knows this chain (IDCODEs {}); --target {} picks one",
                if ids.is_empty() { "none".into() } else { ids.join(" ") },
                Kind::ALL.map(Kind::name).join("|")
            )),
            _ => Err(format!("the chain's IDCODEs ({}) name more than one adapter; --target picks one", ids.join(" "))),
        }
    }

    /// The opcodes the adapter has without a BSDL (from the reference manual), where it has them
    pub fn builtin_opcodes(self) -> Option<Opcodes> {
        match self {
            Kind::Stm32f4 => None,
            Kind::Mpc5606b => Some(super::mpc5606b::opcodes()),
        }
    }

    /// A pin list from the adapter's board file (`dory bs list`)
    pub fn board_list(self, text: &str, source: &str) -> Result<PinList, String> {
        match self {
            Kind::Stm32f4 => Err("stm32f4: pin lists come from `dulsec debug pins` (JSON); there is no board file reader".into()),
            Kind::Mpc5606b => {
                let rows = super::siul::read_board(text)?;
                let l = super::siul::pin_list("mpc5606bk", &rows, &format!("dory bs list from {source} (SIUL PCR/PGPDO/PGPDI, MPC5606BK RM Rev. 2 ch. 20)"));
                l.check()?;
                Ok(l)
            }
        }
    }

    /// The pin list's name for a pin as the BSDL names it, with no probe (write-bsdl, diff)
    pub fn bsdl_port(self, pin: &str) -> String {
        match self {
            Kind::Stm32f4 => pin.to_string(),
            Kind::Mpc5606b => super::mpc5606b::bsdl_name(pin),
        }
    }
}

// ------------------------------------------------------------------ scans

fn bits_value(b: &[bool]) -> u64 {
    b.iter().enumerate().take(64).fold(0, |w, (k, &x)| if x { w | 1 << k } else { w })
}

/// An IR capture as BSDL writes it, MSB first
pub fn msb_first(b: &[bool]) -> String {
    b.iter().rev().map(|&x| if x { '1' } else { '0' }).collect()
}

/// IDCODE loaded: (Capture-IR MSB first, the IDCODE)
pub fn idcode<P: Target + ?Sized>(p: &mut P) -> Result<(String, u32), Error> {
    let o = p.ops().idcode;
    let r = p.tap(&[J::Ir(o), J::Dr(vec![false; 32]), J::Ir(o)])?;
    Ok((msb_first(&r[0]), bits_value(&r[1]) as u32))
}

/// SAMPLE: IR SAMPLE, one DR scan of `image`, IDCODE again (on parts whose SAMPLE turns the pads' pulls off, so
/// they are off only for the scan)
pub fn sample<P: Target + ?Sized>(p: &mut P, image: &[bool]) -> Result<Vec<bool>, Error> {
    let (s, i) = (p.ops().sample, p.ops().idcode);
    let r = p.tap(&[J::Ir(s), J::Dr(image.to_vec()), J::Ir(i)])?;
    Ok(r[1].clone())
}

/// A DR register's length under `opcode`: `max` zeros then `max` ones shifted through, IDCODE loaded after. Only
/// for an instruction that leaves the pins alone (the update would drive the ones otherwise: [`owning_length`]).
pub fn dr_length<P: Target + ?Sized>(p: &mut P, opcode: u64, max: usize) -> Result<Option<usize>, Error> {
    if !p.ops().leaves_pins(opcode) {
        return Err(err("dr_length would drive the pins: use owning_length"));
    }
    let mut v = vec![false; max];
    v.extend(vec![true; max]);
    let i = p.ops().idcode;
    let r = p.tap(&[J::Ir(opcode), J::Dr(v), J::Ir(i)])?;
    let out = &r[1];
    let extra = p.bypass_bits();
    Ok((max..out.len()).find(|&k| out[k]).and_then(|k| (k - max).checked_sub(extra)))
}

/// An instruction that gives the pins to the boundary register (EXTEST, HIGHZ, CLAMP): its register's length,
/// with only the safe image ever in the boundary latches. Inside [`Target::extest_begin`]/`extest_end`: the safe
/// image preloaded, the instruction, then a 64-bit marker followed by the safe image shifted (and between them a
/// zero for each other TAP's bypass bit), so a register of the
/// boundary register's length (or shorter: HIGHZ and CLAMP select BYPASS) ends the scan holding safe-image bits.
/// The marker comes out at the register's length. IDCODE after. Returns (the length, what the register captured).
pub fn owning_length<P: Target + ?Sized>(p: &mut P, opcode: u64, safe: &[bool]) -> Result<(Option<usize>, Vec<bool>), Error> {
    let (pre, id) = (p.ops().preload, p.ops().idcode);
    let mk = crate::jtag_ir::marker();
    let extra = p.bypass_bits();
    // zeros for the other TAPs' bypass bits between the marker and the image, so the marker comes out within the scan
    let mut v = mk.clone();
    v.extend(vec![false; extra]);
    v.extend_from_slice(safe);
    p.extest_begin()?;
    let r = p.tap(&[J::Ir(pre), J::Dr(safe.to_vec()), J::Ir(opcode), J::Dr(v), J::Ir(id)]);
    let end = p.extest_end();
    let r = r?;
    end?;
    let out = &r[3];
    let len = (0..=safe.len() + extra).find(|&k| out.get(k..k + mk.len()) == Some(&mk[..])).and_then(|k| k.checked_sub(extra));
    Ok((len, out[..len.unwrap_or(0)].to_vec()))
}

/// One instruction's register, probed
#[derive(Debug, Clone, Serialize)]
pub struct IrRow {
    pub name: String,
    /// MSB first
    pub opcode: String,
    /// None: longer than the search (an instruction that takes the pins: longer than the boundary register)
    pub len: Option<usize>,
    pub how: String,
}

/// What the IR's documented instructions select (docs/144 §144.8)
#[derive(Debug, Clone, Serialize)]
pub struct IrProbe {
    /// Capture-IR, MSB first
    pub capture: String,
    #[serde(serialize_with = "crate::hex::u32")]
    pub idcode: u32,
    pub rows: Vec<IrRow>,
    /// The boundary register's length under SAMPLE
    pub boundary_length: Option<usize>,
    /// What EXTEST captured with the safe image driving (every output off)
    #[serde(skip)]
    pub extest_capture: Vec<bool>,
}

/// Every loadable instruction's register length. One that takes the pins is tried only with `safe` (None: the
/// measured SAMPLE image, every pin an input) and the boundary register's length, inside extest_begin/end.
pub fn probe_ir<P: Target + ?Sized>(p: &mut P, safe: Option<&[bool]>, max: usize) -> Result<IrProbe, Error> {
    let (capture, idcode) = idcode(p)?;
    let w = p.ops().ir_len;
    let boundary_length = dr_length(p, p.ops().sample, max)?;
    let safe: Option<Vec<bool>> = match (safe, boundary_length) {
        (Some(s), Some(n)) if s.len() == n => Some(s.to_vec()),
        (_, Some(n)) => Some(sample(p, &vec![false; n])?),
        _ => None,
    };
    let mut rows = vec![];
    let mut extest_capture = vec![];
    let mut seen: Vec<u64> = vec![];
    for (name, opc) in p.ops().loadable.clone() {
        let opcode = format!("{opc:0w$b}");
        if seen.contains(&opc) {
            rows.push(IrRow { name, opcode, len: rows.iter().find(|r: &&IrRow| r.opcode == format!("{opc:0w$b}")).and_then(|r| r.len), how: "the same opcode as above".into() });
            continue;
        }
        seen.push(opc);
        if p.ops().leaves_pins(opc) {
            let len = dr_length(p, opc, max)?;
            rows.push(IrRow { name, opcode, len, how: "zeros then ones shifted through".into() });
        } else {
            match &safe {
                Some(s) => {
                    let (len, cap) = owning_length(p, opc, s)?;
                    if opc == p.ops().extest {
                        extest_capture = cap;
                    }
                    rows.push(IrRow { name, opcode, len, how: "a marker then the safe image, the part held as for EXTEST".into() });
                }
                None => rows.push(IrRow { name, opcode, len: None, how: "not tried: no boundary register length".into() }),
            }
        }
    }
    for (name, opc, why) in p.ops().not_loaded.clone() {
        rows.push(IrRow { name, opcode: format!("{opc:0w$b}"), len: None, how: format!("not loaded: {why}") });
    }
    Ok(IrProbe { capture, idcode, rows, boundary_length, extest_capture })
}

// ------------------------------------------------------------------ pins and cells

/// The cells that followed (0, 1, 0, ..) and went the other way, over seven samples with `drive(level)` before each
pub fn learn_pin<P, F>(p: &mut P, image: &[bool], mut drive: F) -> Result<(Vec<usize>, Vec<usize>), Error>
where
    P: Target + ?Sized,
    F: FnMut(&mut P, bool) -> Result<(), Error>,
{
    const LEVELS: [bool; 7] = [false, true, false, true, false, true, false];
    let mut s = vec![];
    for l in LEVELS {
        drive(p, l)?;
        s.push(sample(p, image)?);
    }
    let n = s[0].len();
    let followed = (0..n).filter(|&c| LEVELS.iter().zip(&s).all(|(l, x)| x[c] == *l)).collect();
    let inverted = (0..n).filter(|&c| LEVELS.iter().zip(&s).all(|(l, x)| x[c] != *l)).collect();
    Ok((followed, inverted))
}

/// `n` samples with nothing changing: the cells that moved (a clock) and the first sample
pub fn noisy_cells<P: Target + ?Sized>(p: &mut P, image: &[bool], n: usize) -> Result<(Vec<usize>, Vec<bool>), Error> {
    let mut base = vec![];
    for _ in 0..n {
        base.push(sample(p, image)?);
    }
    let noisy = (0..base[0].len()).filter(|&c| base.iter().any(|s| s[c] != base[0][c])).collect();
    Ok((noisy, base.swap_remove(0)))
}

/// The CPU's input register against SAMPLE with every tested pin pulled up, then down (docs/144 §144.9 step 1)
#[derive(Debug, Clone, Serialize, Default)]
pub struct Survey {
    pub agree: usize,
    pub differ: Vec<String>,
    pub no_cell: Vec<String>,
}

pub fn survey<P: Target + ?Sized>(p: &mut P, list: &PinList, bsdl: &Bsdl, settle: Duration) -> Result<Survey, Error> {
    let image = super::safe_image(bsdl);
    let saved = pins::save(list, &mut CpuRunner(p))?;
    let r = (|| {
        let mut s = Survey::default();
        for up in [true, false] {
            pins::hold_pulls(list, &mut CpuRunner(p), &saved, up)?;
            std::thread::sleep(settle);
            let idr = pins::inputs(list, &mut CpuRunner(p))?;
            let smp = sample(p, &image)?;
            for (name, v) in idr {
                match bsdl.pin(&p.bsdl_port(&name)).input {
                    Some(c) if smp[c] == v => s.agree += 1,
                    Some(c) => s.differ.push(format!("{name} pulled {}: input register {} SAMPLE {}", if up { "up" } else { "down" }, v as u8, smp[c] as u8)),
                    None if up => s.no_cell.push(name),
                    None => {}
                }
            }
        }
        Ok(s)
    })();
    let back = pins::restore(list, &mut CpuRunner(p), &saved);
    let s = r?;
    back?;
    Ok(s)
}

/// Floating pads pulled up (or down), then SAMPLE held loaded for each of `waits`: how many of the pads' input
/// cells still read the pulled level after each (on parts whose SAMPLE turns the pulls off, how long a pad keeps
/// its level without them)
#[derive(Debug, Clone, Serialize)]
pub struct PullsOff {
    pub up: bool,
    pub pads: usize,
    /// (ms with SAMPLE loaded, pads still at the pulled level)
    pub kept: Vec<(u64, usize)>,
    /// pads that had lost it at the longest wait
    pub lost: Vec<String>,
}

pub fn pulls_off<P: Target + ?Sized>(p: &mut P, list: &PinList, bsdl: &Bsdl, pads: &[&Pin], waits_ms: &[u64]) -> Result<Vec<PullsOff>, Error> {
    let image = super::safe_image(bsdl);
    let cells: Vec<(String, usize)> = pads.iter().filter_map(|x| bsdl.pin(&p.bsdl_port(&x.name)).input.map(|c| (x.name.clone(), c))).collect();
    let (smp, id) = (p.ops().sample, p.ops().idcode);
    let saved = pins::save(list, &mut CpuRunner(p))?;
    let r = (|| {
        let mut out = vec![];
        for up in [true, false] {
            pins::hold_pulls(list, &mut CpuRunner(p), &saved, up)?;
            std::thread::sleep(Duration::from_millis(5));
            let mut kept = vec![];
            let mut last = vec![];
            // one SAMPLE load: the first scan straight after it, the rest after each wait, the IR untouched between
            p.tap(&[J::Ir(smp)])?;
            let mut waited = 0;
            for &w in std::iter::once(&0).chain(waits_ms) {
                std::thread::sleep(Duration::from_millis(w.saturating_sub(waited)));
                waited = w;
                let s = p.tap(&[J::Dr(image.clone())])?.remove(0);
                kept.push((w, cells.iter().filter(|(_, c)| s[*c] == up).count()));
                last = cells.iter().filter(|(_, c)| s[*c] != up).map(|(n, _)| n.clone()).collect();
            }
            p.tap(&[J::Ir(id)])?;
            out.push(PullsOff { up, pads: cells.len(), kept, lost: last });
        }
        Ok(out)
    })();
    let back = pins::restore(list, &mut CpuRunner(p), &saved);
    let v = r?;
    back?;
    Ok(v)
}

// ------------------------------------------------------------------ measure

/// What `measure` does beyond the floating pins
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeasureOpts {
    /// Drive each learned pin by its own cells under EXTEST
    pub extest: bool,
    /// Also learn pins the pull pass finds held that the list lets be driven (an LED, a key's pull-up), by the core
    /// driving against the board's resistor
    pub held: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Measure {
    pub noisy: Vec<usize>,
    /// SAMPLE with every pin an input
    pub measured_safe: Vec<bool>,
    pub pins: Vec<MeasuredPin>,
    /// pins the EXTEST pass drove high and low through their own cells
    pub driven: usize,
    pub stopped: Option<String>,
    pub learn_s: f64,
    pub extest_s: f64,
    /// (pin, class) for every tested pin, from the pull pass
    pub classes: Vec<(String, String)>,
}

/// Which pins measure learns by drive: tested, drivable (the list allows it) and found floating by the pull pass
pub fn drivable<'a>(list: &'a PinList, rep: &pins::Report) -> Vec<&'a Pin> {
    list.pins
        .iter()
        .filter(|p| p.skip.is_none() && p.never_drive.is_none() && rep.pins.iter().any(|r| r.name == p.name && r.class == Class::F))
        .collect()
}

/// The measured cell map (docs/144 §144.8, Q10). For each floating drivable pin, by SAMPLE while the core drives
/// it: the input cell (pulled up and down), the output cell (driven high and low: what follows that isn't the input
/// cell; a bidirectional cell when only the input cell moves) and the control cell (switched between input and
/// output at the level its pull gives it, so the wire doesn't move). Floating pins the list says never to drive:
/// the input cell by the pulls alone. With `opts.held`, held pins the list lets be driven, by drive. Cells that move
/// with nothing driven (a clock) are left out. Then under EXTEST, from `latches` (every output off: the BSDL's safe
/// image, or the measured one), each pin with one cell of each kind is driven by them alone, high for one scan and
/// low for one, and its input cell must follow; the first that doesn't, or a held pin in `watch` moving, stops it.
pub fn measure<P: Target + ?Sized>(p: &mut P, list: &PinList, image: &[bool], latches: Option<&[bool]>, watch: &[(String, usize)], opts: MeasureOpts) -> Result<Measure, Error> {
    let t0 = Instant::now();
    let rep = pins::check(list, &mut CpuRunner(p), Settings { walk: false, ..Default::default() })?;
    let classes: Vec<(String, String)> = rep.pins.iter().map(|r| (r.name.clone(), r.class.letter().to_string())).collect();
    let floating = drivable(list, &rep);
    let pull_only: Vec<&Pin> = list
        .pins
        .iter()
        .filter(|p| p.skip.is_none() && p.never_drive.is_some() && rep.pins.iter().any(|r| r.name == p.name && r.class == Class::F))
        .collect();
    let held: Vec<(&Pin, bool)> = if !opts.held {
        vec![]
    } else {
        list.pins
            .iter()
            .filter(|p| p.skip.is_none() && p.never_drive.is_none())
            .filter_map(|p| {
                rep.pins.iter().find(|r| r.name == p.name).and_then(|r| match r.class {
                    Class::H => Some((p, true)),
                    Class::L => Some((p, false)),
                    _ => None,
                })
            })
            .collect()
    };
    // only the held pins are watched: a floating one's input cell wanders with nothing driving it
    let watch: Vec<(String, usize)> = watch.iter().filter(|(n, _)| rep.pins.iter().any(|r| &r.name == n && matches!(r.class, Class::H | Class::L))).cloned().collect();
    let saved = pins::save(list, &mut CpuRunner(p))?;
    let res = (|| -> Result<(Vec<usize>, Vec<bool>, Vec<MeasuredPin>), Error> {
        pins::hold_pulls(list, &mut CpuRunner(p), &saved, false)?;
        let mut hold = Hold::new(list, &saved, false);
        let (noisy, safe) = noisy_cells(p, image, 16)?;
        let clean = |v: Vec<usize>| -> Vec<usize> { v.into_iter().filter(|c| !noisy.contains(c)).collect() };
        let mut map = vec![];
        for x in &floating {
            // a slow net (an RC on the pin) gets the settle its class needed before each sample
            let settle = rep.pins.iter().find(|r| r.name == x.name).filter(|r| r.slow).map(|r| Duration::from_micros(r.settle_us as u64));
            let (inp, _) = learn_pin(p, image, |p, l| {
                hold.set(&mut CpuRunner(p), if l { &x.ops.pull_up } else { &x.ops.pull_down })?;
                if let Some(d) = settle {
                    std::thread::sleep(d);
                }
                Ok(())
            })?;
            hold.set(&mut CpuRunner(p), &x.ops.pull_down)?;
            let (out, _) = learn_pin(p, image, |p, l| hold.set(&mut CpuRunner(p), if l { &x.ops.drive_high } else { &x.ops.drive_low }))?;
            hold.set(&mut CpuRunner(p), &x.ops.pull_down)?;
            // an input with its pull-down, or driven low: the wire stays at 0
            let (cf, ci) = learn_pin(p, image, |p, l| hold.set(&mut CpuRunner(p), if l { &x.ops.drive_low } else { &x.ops.pull_down }))?;
            hold.set(&mut CpuRunner(p), &x.ops.pull_down)?;
            let input = clean(inp);
            // (cell, the value it holds with the output on)
            let control: Vec<(usize, bool)> = clean(cf).into_iter().map(|c| (c, true)).chain(clean(ci).into_iter().map(|c| (c, false))).filter(|(c, _)| !input.contains(c)).collect();
            let mut output: Vec<usize> = clean(out).into_iter().filter(|c| !input.contains(c) && !control.iter().any(|k| k.0 == *c)).collect();
            // a bidirectional cell: the drive moved only the input cell, so that cell is the output too
            if output.is_empty() && input.len() == 1 && control.len() == 1 {
                output = input.clone();
            }
            map.push(MeasuredPin { pin: p.bsdl_port(&x.name), input, output, control, extest: "not run".into() });
        }
        // held pins the list allows driving: a pull can't move them, so the cell is the one the core's drive moves
        // (the drive beats the board's resistor), and the control cell the one that follows the output enable with
        // the pin driven at the level it is held at (the wire doesn't move)
        for (x, high) in &held {
            let (out, oi) = learn_pin(p, image, |p, l| hold.set(&mut CpuRunner(p), if l { &x.ops.drive_high } else { &x.ops.drive_low }))?;
            hold.set(&mut CpuRunner(p), &x.ops.pull_down)?;
            let at = if *high { &x.ops.drive_high } else { &x.ops.drive_low };
            let (cf, ci) = learn_pin(p, image, |p, l| hold.set(&mut CpuRunner(p), if l { at } else { &x.ops.pull_down }))?;
            hold.set(&mut CpuRunner(p), &x.ops.pull_down)?;
            let control: Vec<(usize, bool)> = clean(cf).into_iter().map(|c| (c, true)).chain(clean(ci).into_iter().map(|c| (c, false))).collect();
            let cells: Vec<usize> = clean(out).into_iter().chain(clean(oi)).filter(|c| !control.iter().any(|k| k.0 == *c)).collect();
            let output = if cells.len() == 1 && control.len() == 1 { cells.clone() } else { vec![] };
            map.push(MeasuredPin { pin: p.bsdl_port(&x.name), input: cells, output, control, extest: format!("not run (held {}: learned by drive)", if *high { "high" } else { "low" }) });
        }
        // floating pins the list says never to drive: their input cell by the pulls alone, nothing driven
        for x in &pull_only {
            let (inp, _) = learn_pin(p, image, |p, l| hold.set(&mut CpuRunner(p), if l { &x.ops.pull_up } else { &x.ops.pull_down }))?;
            hold.set(&mut CpuRunner(p), &x.ops.pull_down)?;
            map.push(MeasuredPin { pin: p.bsdl_port(&x.name), input: clean(inp), output: vec![], control: vec![], extest: "not driven (the list says pull only): input cell by the pulls".into() });
        }
        Ok((noisy, safe, map))
    })();
    let back = pins::restore(list, &mut CpuRunner(p), &saved);
    let (noisy, measured_safe, mut map) = res?;
    back?;
    let learn_s = t0.elapsed().as_secs_f64();

    let mut driven = 0;
    let mut stopped = None;
    let t1 = Instant::now();
    if opts.extest {
        let (pre, ext, id) = (p.ops().preload, p.ops().extest, p.ops().idcode);
        let lat: Vec<bool> = latches.map(|l| l.to_vec()).unwrap_or_else(|| measured_safe.clone());
        p.extest_begin()?;
        let r = p.tap(&[J::Ir(pre), J::Dr(lat.clone()), J::Ir(ext), J::Dr(lat.clone())]);
        let run = (|| -> Result<(), Error> {
            let before = r?.remove(3);
            for c in map.iter_mut() {
                if c.extest.starts_with("not driven") {
                    continue;
                }
                if c.input.len() != 1 || c.output.len() != 1 || c.control.len() != 1 {
                    c.extest = "skipped: not exactly one cell of each kind".into();
                    continue;
                }
                let (i, o, (k, on)) = (c.input[0], c.output[0], c.control[0]);
                let mut hi = lat.clone();
                hi[k] = on;
                hi[o] = true;
                let mut lo = hi.clone();
                lo[o] = false;
                // each drive lasts one scan: the next scan's capture sees it, its update puts the safe image back
                let s = p.tap(&[J::Dr(hi), J::Dr(lat.clone()), J::Dr(lo), J::Dr(lat.clone())])?;
                let moved: Vec<&str> = watch.iter().filter(|(_, w)| *w != i && s[3][*w] != before[*w]).map(|(n, _)| n.as_str()).collect();
                if !s[1][i] || s[3][i] {
                    c.extest = format!("FAILED: input cell read {} then {} (want 1 then 0)", s[1][i] as u8, s[3][i] as u8);
                    stopped = Some(format!("{} didn't follow its cells under EXTEST", c.pin));
                    break;
                }
                if !moved.is_empty() {
                    c.extest = "drove, but held pins moved".into();
                    stopped = Some(format!("after {}, held pins changed: {}", c.pin, moved.join(" ")));
                    break;
                }
                c.extest = if c.extest.contains("held") { "drove high and low (a held pin)".into() } else { "drove high and low".into() };
                driven += 1;
            }
            Ok(())
        })();
        // the safe image back, EXTEST off, then the adapter's end of EXTEST
        let end = p.tap(&[J::Dr(lat.clone()), J::Ir(id)]);
        let rh = p.extest_end();
        run?;
        end?;
        rh?;
    }
    Ok(Measure { noisy, measured_safe, pins: map, driven, stopped, learn_s, extest_s: t1.elapsed().as_secs_f64(), classes })
}

/// Each measured pin against the BSDL: (agree, disagreements)
pub fn compare(bsdl: &Bsdl, map: &[MeasuredPin]) -> (usize, Vec<String>) {
    let mut agree = 0;
    let mut differ = vec![];
    for c in map {
        let b = bsdl.pin(&c.pin);
        let want_ctl = b.control.map(|r| (r.cell, !r.disable));
        let ok = b.input.is_some_and(|x| c.input == vec![x]) && b.output.is_some_and(|x| c.output == vec![x]) && want_ctl.is_some_and(|x| c.control == vec![x]);
        if ok {
            agree += 1;
        } else {
            differ.push(format!("{}: measured input {:?} output {:?} control {:?}; the BSDL {:?} {:?} {:?}", c.pin, c.input, c.output, c.control, b.input, b.output, want_ctl));
        }
    }
    (agree, differ)
}

/// Two BSDLs cell by cell, for the cells the first one measured (port, function class, control cell, off value):
/// what a written BSDL and the vendor's disagree on. Cells marked INTERNAL in `measured` are skipped.
pub fn diff_bsdl(measured: &Bsdl, reference: &Bsdl) -> (usize, Vec<String>) {
    let mut same = 0;
    let mut out = vec![];
    if measured.boundary_length != reference.boundary_length {
        out.push(format!("BOUNDARY_LENGTH {} vs {}", measured.boundary_length, reference.boundary_length));
    }
    if measured.instruction_length != reference.instruction_length {
        out.push(format!("INSTRUCTION_LENGTH {} vs {}", measured.instruction_length, reference.instruction_length));
    }
    if measured.idcode != reference.idcode {
        out.push(format!("IDCODE_REGISTER {:?} vs {:?}", measured.idcode, reference.idcode));
    }
    for c in &measured.cells {
        if c.function == CellFunction::Internal {
            continue;
        }
        let Some(r) = reference.cells.get(c.num) else {
            out.push(format!("cell {}: past the reference's register", c.num));
            continue;
        };
        let port_eq = match (&c.port, &r.port) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            (None, None) => true,
            _ => false,
        };
        let ctl_eq = match (c.control, r.control) {
            (Some(a), Some(b)) => a.cell == b.cell && a.disable == b.disable,
            (None, None) => true,
            _ => false,
        };
        if port_eq && c.function == r.function && ctl_eq {
            same += 1;
        } else {
            out.push(format!(
                "cell {}: measured {:?} {:?} control {:?}, the reference {:?} {:?} control {:?}",
                c.num,
                c.port,
                c.function,
                c.control.map(|x| (x.cell, x.disable as u8)),
                r.port,
                r.function,
                r.control.map(|x| (x.cell, x.disable as u8))
            ));
        }
    }
    (same, out)
}

// ------------------------------------------------------------------ EXTEST by pin

/// Pins driven under EXTEST by the BSDL's cells, checked by the policy first: the safe image preloaded, EXTEST, the
/// drive for two scans (the second captures the pins as driven), the safe image again, IDCODE. Returns what the
/// second scan captured and any policy warnings.
pub fn drive<P: Target + ?Sized>(p: &mut P, bsdl: &Bsdl, policy: &DrivePolicy, pins: &[(String, Drive)]) -> Result<(Vec<bool>, Vec<String>), Error> {
    let safe = super::safe_image(bsdl);
    let mut img = safe.clone();
    for (n, d) in pins {
        set_pin(bsdl, &mut img, &p.bsdl_port(n), *d).map_err(|e| err(e.to_string()))?;
    }
    let mut warnings = vec![];
    for pin in driven_pins(bsdl, &img) {
        if let Some(w) = policy.check(&pin).map_err(|e| Error::Refused(e.to_string()))? {
            warnings.push(w);
        }
    }
    let (pre, ext, id) = (p.ops().preload, p.ops().extest, p.ops().idcode);
    p.extest_begin()?;
    let r = p.tap(&[J::Ir(pre), J::Dr(safe.clone()), J::Ir(ext), J::Dr(img.clone()), J::Dr(img), J::Dr(safe), J::Ir(id)]);
    let end = p.extest_end();
    let r = r?;
    end?;
    Ok((r[4].clone(), warnings))
}

/// A pin toggled every scan under EXTEST and its input cell kept, from the host (`tap`) and, where the target has
/// one, on the probe: the kept bits are the drive pattern one scan late (a scan's capture sees the pins as the scan
/// before left them). Returns (host bits, host seconds, probe bits and seconds or why not).
#[allow(clippy::type_complexity)]
pub fn toggle<P: Target + ?Sized>(p: &mut P, bsdl: &Bsdl, policy: &DrivePolicy, pin: &str, scans: usize) -> Result<(Vec<bool>, f64, Result<(Vec<bool>, f64), String>), Error> {
    let port = p.bsdl_port(pin);
    let input = bsdl.pin(&port).input.ok_or_else(|| err(format!("{pin} has no input cell in the BSDL")))?;
    let safe = super::safe_image(bsdl);
    let mut lo = safe.clone();
    set_pin(bsdl, &mut lo, &port, Drive::Low).map_err(|e| err(e.to_string()))?;
    let mut hi = lo.clone();
    set_pin(bsdl, &mut hi, &port, Drive::High).map_err(|e| err(e.to_string()))?;
    for pin in driven_pins(bsdl, &hi) {
        policy.check(&pin).map_err(|e| Error::Refused(e.to_string()))?;
    }
    let imgs: Vec<(Vec<bool>, Option<usize>)> = (0..scans).map(|k| (if k % 2 == 0 { hi.clone() } else { lo.clone() }, Some(input))).collect();
    let (pre, ext, id) = (p.ops().preload, p.ops().extest, p.ops().idcode);
    p.extest_begin()?;
    let run = (|| -> Result<_, Error> {
        p.tap(&[J::Ir(pre), J::Dr(safe.clone()), J::Ir(ext), J::Dr(safe.clone())])?;
        let t0 = Instant::now();
        let ops: Vec<J> = imgs.iter().map(|(i, _)| J::Dr(i.clone())).collect();
        let host: Vec<bool> = p.tap(&ops)?.iter().map(|c| c[input]).collect();
        let host_s = t0.elapsed().as_secs_f64();
        p.tap(&[J::Dr(safe.clone())])?;
        let t1 = Instant::now();
        let probe = match p.probe_program(&safe, &imgs) {
            Ok(b) => Ok((b, t1.elapsed().as_secs_f64())),
            Err(e @ Error::Unsupported(_)) => Err(e.to_string()),
            Err(e) => return Err(e),
        };
        Ok((host, host_s, probe))
    })();
    let end = p.tap(&[J::Dr(safe.clone()), J::Ir(id)]);
    let rh = p.extest_end();
    let out = run?;
    end?;
    rh?;
    Ok(out)
}
