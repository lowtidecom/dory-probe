//! Boundary scan and pin checks on an e200 part (the MPC5606BK on the TRK-MPC560xB), dulse-design docs/144 brought
//! to the PowerPC side.
//!
//! What's different from the F429 (where the core's JTAG-DP and the boundary-scan TAP are two TAPs on one chain):
//!
//! - One TAP. The JTAGC owns it until ACCESS_AUX_TAP_ONCE hands it to the core's OnCE, and gets it back only through
//!   a DR scan that passes Pause-DR (RM Rev. 2 §35.5.2.2). Test-Logic-Reset doesn't take it back on this part (bench,
//!   2026-11-29, session C), and it would reset the OnCE's OCR, so nothing here uses TLR. [`OnceBs`] keeps track of
//!   who owns the TAP and moves it: core memory goes through the OnCE (instructions stuffed through CPUSCR,
//!   [`crate::e200`]), boundary scan through the JTAGC.
//! - The IR is the JTAGC's 5 bits, and only RM Table 35-3's documented instructions are ever loaded ([`DOCUMENTED`]):
//!   not the factory codes (00101, 00110, 01010) or the reserved 10010. [`Port::jtagc`] refuses anything else, and
//!   refuses ACCESS_AUX_TAP_ONCE too (only [`Port::mem`] hands the TAP over). The Arm `dory bs` path must never run
//!   on this part: its DAP transfers shift the JTAG-DP's DPACC (0b1010) into the IR, a factory-debug code here.
//! - SAMPLE and SAMPLE/PRELOAD turn the pads' weak pulls off while they are loaded (RM §35.8.4.5-6). A pull-pass
//!   reading needs the pulls on, so every SAMPLE here is one IR scan, one DR scan and IDCODE loaded again, in one
//!   probe command ([`sample`]); [`pulls_off`] measures how long a floating pad keeps its level without them.
//! - EXTEST asserts the MCU's internal reset (RM §35.8.4.3): the core leaves debug mode and the SIUL resets. So the
//!   EXTEST half of [`measure`] runs after every core access, from a preloaded safe image, and ends with a reset
//!   into debug ([`Port::reset_halt`]).
//! - The pads are bidirectional cells (one cell captures the pad and drives it) with a control cell each, in NXP's
//!   MPC5604B BSDL. [`measure`] learns them without the BSDL: a pad whose drive moves only its input cell has that
//!   cell as its output too.
//!
//! The algorithms are generic over [`Port`], so `fake_mpc` runs them in CI.

use super::bsdl::Bsdl;
use super::measured::MeasuredPin;
use super::siul;
use crate::dap::{Dap, Error, Transport};
use crate::e200::{self, Jtag, Once, Scan};
use crate::pins::{self, Class, Hold, Pin, PinList, Runner, Settings, Step};
use serde::Serialize;
use std::time::Duration;

/// RM Rev. 2 Table 35-3
pub mod op {
    pub const IDCODE: u8 = 0b00001;
    pub const SAMPLE_PRELOAD: u8 = 0b00010;
    pub const SAMPLE: u8 = 0b00011;
    pub const EXTEST: u8 = 0b00100;
    pub const ACCESS_AUX_TAP_ONCE: u8 = 0b10001;
    pub const BYPASS: u8 = 0b11111;
}

/// The instructions RM Table 35-3 documents for customer use, by name. Nothing else is loaded.
pub const DOCUMENTED: [(&str, u8); 6] = [
    ("IDCODE", op::IDCODE),
    ("SAMPLE/PRELOAD", op::SAMPLE_PRELOAD),
    ("SAMPLE", op::SAMPLE),
    ("EXTEST", op::EXTEST),
    ("ACCESS_AUX_TAP_ONCE", op::ACCESS_AUX_TAP_ONCE),
    ("BYPASS", op::BYPASS),
];

pub const IR_LEN: usize = 5;

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

/// One JTAGC scan, from Run-Test/Idle back to it
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum J {
    Ir(u8),
    Dr(Vec<bool>),
}

/// Refuses an IR value [`Port::jtagc`] mustn't load
pub fn check_ops(ops: &[J]) -> Result<(), Error> {
    for o in ops {
        if let J::Ir(v) = o {
            if *v == op::ACCESS_AUX_TAP_ONCE {
                return Err(err("ACCESS_AUX_TAP_ONCE goes through Port::mem, not a JTAGC scan"));
            }
            if !DOCUMENTED.iter().any(|d| d.1 == *v) {
                return Err(err(format!("IR {v:#07b} is not one of RM Table 35-3's documented instructions")));
            }
        }
    }
    Ok(())
}

/// What the checks need from an e200 part on its one TAP
pub trait Port {
    /// The pin checks' register steps, by the halted core
    fn mem(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error>;
    /// JTAGC scans in one go with the JTAGC owning the TAP; one result per scan (an IR scan's is its capture)
    fn jtagc(&mut self, ops: &[J]) -> Result<Vec<Vec<bool>>, Error>;
    /// Reset into debug: the core halted before its first instruction, the SIUL at reset
    fn reset_halt(&mut self) -> Result<(), Error>;
}

/// The pin checks' [`Runner`] on a [`Port`]
pub struct PortRunner<'a, P: Port + ?Sized>(pub &'a mut P);

impl<P: Port + ?Sized> Runner for PortRunner<'_, P> {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        self.0.mem(steps)
    }
}

// ------------------------------------------------------------------ the real one

/// The MPC5606BK through a Dory: the OnCE for memory, the JTAGC for boundary scan, the TAP moved between them
pub struct OnceBs<T: Transport> {
    pub o: Once<Dap<T>>,
    in_once: bool,
    /// The IR the JTAGC was left holding (EXTEST: the part is in reset and the core can't be reached)
    pub last_ir: Option<u8>,
    pub reset_hold: Duration,
}

impl<T: Transport> OnceBs<T> {
    /// From an attached session (the OnCE owns the TAP)
    pub fn new(o: Once<Dap<T>>) -> Self {
        OnceBs { o, in_once: true, last_ir: None, reset_hold: Duration::from_millis(20) }
    }

    fn enter(&mut self) -> Result<(), Error> {
        if self.in_once {
            return Ok(());
        }
        if self.last_ir == Some(op::EXTEST) {
            return Err(err("EXTEST is loaded (the MCU is held in reset): reset into debug first"));
        }
        let r = self.o.j.scans(&[Scan::ir(op::ACCESS_AUX_TAP_ONCE as u64, IR_LEN)])?;
        let cap = e200::value(&r[0]) as u32;
        if cap & 0b11 != 0b01 {
            return Err(err(format!("the JTAGC's IR captured {cap:#07b} handing over to the OnCE")));
        }
        self.in_once = true;
        self.last_ir = Some(op::ACCESS_AUX_TAP_ONCE);
        let s = self.o.status()?;
        if !s.valid() {
            return Err(err(format!("OnCE status {s} after the hand-over")));
        }
        Ok(())
    }

    fn leave(&mut self) -> Result<(), Error> {
        if self.in_once {
            self.o.cmd(e200::OCMD_READ | e200::rs::NONE)?;

            self.o.j.pause_dr()?;
            self.in_once = false;
        }
        Ok(())
    }

    /// The core halted: the session as it was (still halted) or halted now
    pub fn halt(&mut self) -> Result<(), Error> {
        self.enter()?;
        self.o.halt().map(|_| ())
    }

    /// The end of a run: the JTAGC holding IDCODE (EXTEST off) and nRESET pulsed with no debug request, so the
    /// part boots as it would
    pub fn finish(&mut self) -> Result<(), Error> {
        if !self.in_once {
            // EXTEST off first: IDCODE releases the internal reset
            self.o.j.scans(&[Scan::ir(op::IDCODE as u64, IR_LEN)])?;
            self.last_ir = Some(op::IDCODE);
            self.enter()?;
        }
        self.o.reset_run(self.reset_hold)?;
        self.leave()?;
        self.o.j.scans(&[Scan::ir(op::IDCODE as u64, IR_LEN)])?;
        self.last_ir = Some(op::IDCODE);
        Ok(())
    }
}

impl<T: Transport> Port for OnceBs<T> {
    fn mem(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        self.enter()?;
        let mut out = vec![];
        for s in steps {
            match s {
                Step::Write(a, v) => self.o.write32_mem(*a, *v)?,
                Step::Delay(us) => std::thread::sleep(Duration::from_micros(*us as u64)),
                Step::Sample(addrs, times) => {
                    let mut w = vec![];
                    for _ in 0..*times {
                        for &a in addrs {
                            w.push(self.o.read32_mem(a)?);
                        }
                    }
                    out.push(w);
                }
            }
        }
        Ok(out)
    }

    fn jtagc(&mut self, ops: &[J]) -> Result<Vec<Vec<bool>>, Error> {
        check_ops(ops)?;
        self.leave()?;
        let scans: Vec<Scan> = ops
            .iter()
            .map(|o| match o {
                J::Ir(v) => Scan::ir(*v as u64, IR_LEN),
                J::Dr(b) => Scan { ir: false, tdi: b.clone() },
            })
            .collect();
        let r = self.o.j.scans(&scans)?;
        if let Some(J::Ir(v)) = ops.iter().rev().find(|o| matches!(o, J::Ir(_))) {
            self.last_ir = Some(*v);
        }
        Ok(r)
    }

    fn reset_halt(&mut self) -> Result<(), Error> {
        if !self.in_once && self.last_ir == Some(op::EXTEST) {
            self.o.j.scans(&[Scan::ir(op::IDCODE as u64, IR_LEN)])?;
            self.last_ir = Some(op::IDCODE);
        }
        self.enter()?;
        self.o.reset_halt(self.reset_hold)?;
        siul_clock_on(&mut self.o).map(|_| ())
    }
}

/// MC_ME (RM Rev. 2 ch. 8, base 0xC3FD_C000): GS, MCTL, PS2 (peripherals 64-95 running), RUN_PC0
pub mod me {
    pub const GS: u32 = 0xC3FD_C000;
    pub const MCTL: u32 = 0xC3FD_C004;
    pub const PS2: u32 = 0xC3FD_C068;
    pub const RUN_PC0: u32 = 0xC3FD_C080;
    /// GS[S_MTRANS]: a mode transition is under way
    pub const GS_MTRANS: u32 = 1 << 27;
    /// PS2 bit for peripheral 68, the SIUL (the CodeWarrior header's PS2.S_SIUL)
    pub const PS2_SIUL: u32 = 1 << 4;
    /// RUN_PC0: running in every mode but RESET
    pub const RUN_PC_ALL: u32 = 0x0000_00FE;
    /// DRUN to DRUN, the key and its inverse
    pub const MCTL_DRUN: [u32; 2] = [0x3000_5AF0, 0x3000_A50F];
}

/// The SIUL's clock on. After a reset into debug the core stops before the BAM runs, and the mode entry module
/// has every peripheral frozen (bench 2026-11-29: ME_RUN_PC0 0, ME_PS2 0): the SIUL then reads its reset values and
/// drops every write without an error. RUN_PC0 (which PCTL68 selects at reset) is set for every mode and DRUN
/// re-entered so it takes effect. Returns ME_PS2 after. The part is reset at the end of every run, so nothing is
/// put back.
pub fn siul_clock_on<J: Jtag>(o: &mut Once<J>) -> Result<u32, Error> {
    if o.read32_mem(me::PS2)? & me::PS2_SIUL != 0 {
        return o.read32_mem(me::PS2);
    }
    o.write32_mem(me::RUN_PC0, me::RUN_PC_ALL)?;
    o.write32_mem(me::MCTL, me::MCTL_DRUN[0])?;
    o.write32_mem(me::MCTL, me::MCTL_DRUN[1])?;
    let t = std::time::Instant::now();
    while o.read32_mem(me::GS)? & me::GS_MTRANS != 0 {
        if t.elapsed() > Duration::from_millis(200) {
            return Err(err(format!("the DRUN mode transition didn't finish (ME_GS {:#010x})", o.read32_mem(me::GS)?)));
        }
    }
    let ps2 = o.read32_mem(me::PS2)?;
    if ps2 & me::PS2_SIUL == 0 {
        return Err(err(format!("the SIUL isn't running after RUN_PC0 and a DRUN transition (ME_PS2 {ps2:#010x}, ME_GS {:#010x})", o.read32_mem(me::GS)?)));
    }
    Ok(ps2)
}

// ------------------------------------------------------------------ scans

fn bits_value(b: &[bool]) -> u64 {
    b.iter().enumerate().take(64).fold(0, |w, (k, &x)| if x { w | 1 << k } else { w })
}

/// An IR capture as BSDL writes it, MSB first
pub fn msb_first(b: &[bool]) -> String {
    b.iter().rev().map(|&x| if x { '1' } else { '0' }).collect()
}

/// SAMPLE: IR SAMPLE, one DR scan of `image`, IDCODE again (so the pads' pulls are off only for the scan)
pub fn sample<P: Port + ?Sized>(p: &mut P, image: &[bool]) -> Result<Vec<bool>, Error> {
    let r = p.jtagc(&[J::Ir(op::SAMPLE), J::Dr(image.to_vec()), J::Ir(op::IDCODE)])?;
    Ok(r[1].clone())
}

/// A DR register's length under `opcode`: `max` zeros then `max` ones shifted through, IDCODE loaded after. Never
/// for EXTEST (the update would drive the ones); after SAMPLE/PRELOAD the latches hold ones, so preload a safe
/// image before EXTEST.
pub fn dr_length<P: Port + ?Sized>(p: &mut P, opcode: u8, max: usize) -> Result<(String, Option<usize>), Error> {
    if opcode == op::EXTEST {
        return Err(err("dr_length would drive the pins under EXTEST: use extest_length"));
    }
    let mut v = vec![false; max];
    v.extend(vec![true; max]);
    let r = p.jtagc(&[J::Ir(opcode), J::Dr(v), J::Ir(op::IDCODE)])?;
    let out = &r[1];
    Ok((msb_first(&r[0]), (max..out.len()).find(|&i| out[i]).map(|i| i - max)))
}

/// What the IR's documented instructions select, probed (docs/144 §144.8)
#[derive(Debug, Clone, Serialize)]
pub struct IrProbe {
    /// Capture-IR, MSB first
    pub capture: String,
    #[serde(serialize_with = "crate::hex::u32")]
    pub idcode: u32,
    /// (instruction, opcode, the register's length by shifting; None: longer than the search)
    pub lengths: Vec<(String, String, Option<usize>)>,
    /// EXTEST: the boundary register's length confirmed with only the safe image ever in the latches
    pub extest_len_ok: Option<bool>,
    /// What EXTEST captured with the safe image driving (every output off)
    #[serde(skip)]
    pub extest_capture: Vec<bool>,
}

/// EXTEST's register is `len` long: the safe image preloaded, EXTEST, then 16 ones followed by the safe image
/// shifted (so the update puts the safe image back): the ones come out at `len`. IDCODE after (internal reset off).
/// Returns (ok, what EXTEST captured).
pub fn extest_length<P: Port + ?Sized>(p: &mut P, safe: &[bool]) -> Result<(bool, Vec<bool>), Error> {
    let mut v = vec![true; 16];
    v.extend_from_slice(safe);
    let r = p.jtagc(&[J::Ir(op::SAMPLE_PRELOAD), J::Dr(safe.to_vec()), J::Ir(op::EXTEST), J::Dr(v), J::Ir(op::IDCODE)])?;
    let out = &r[3];
    let n = safe.len();
    Ok((out.len() >= n + 16 && out[n..n + 16].iter().all(|&b| b), out[..n].to_vec()))
}

/// Every documented instruction but ACCESS_AUX_TAP_ONCE: its register's length; EXTEST's with the safe image only
/// (`safe` None: not tried). Leaves IDCODE loaded and, if EXTEST was tried, the part reset into debug.
pub fn probe_ir<P: Port + ?Sized>(p: &mut P, safe: Option<&[bool]>, max: usize) -> Result<IrProbe, Error> {
    let r = p.jtagc(&[J::Ir(op::IDCODE), J::Dr(vec![false; 32]), J::Ir(op::IDCODE)])?;
    let capture = msb_first(&r[0]);
    let idcode = bits_value(&r[1]) as u32;
    let mut lengths = vec![];
    for (name, opc) in DOCUMENTED {
        if opc == op::EXTEST || opc == op::ACCESS_AUX_TAP_ONCE {
            continue;
        }
        let (_, n) = dr_length(p, opc, max)?;
        lengths.push((name.to_string(), format!("{opc:05b}"), n));
    }
    let mut out = IrProbe { capture, idcode, lengths, extest_len_ok: None, extest_capture: vec![] };
    if let Some(s) = safe {
        let (ok, cap) = extest_length(p, s)?;
        out.extest_len_ok = Some(ok);
        out.extest_capture = cap;
        p.reset_halt()?;
    }
    Ok(out)
}

// ------------------------------------------------------------------ pins and cells

/// The BSDL's port for a pin list name ("PB4" -> "PAD_20"); other names as they are
pub fn bsdl_name(pin: &str) -> String {
    siul::pcr_of(pin).map(siul::bsdl_port).unwrap_or_else(|| pin.to_string())
}

/// The cells that followed (0, 1, 0, ..) and went the other way, over seven samples with `drive(level)` before each
pub fn learn_pin<P, F>(p: &mut P, image: &[bool], mut drive: F) -> Result<(Vec<usize>, Vec<usize>), Error>
where
    P: Port + ?Sized,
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
pub fn noisy_cells<P: Port + ?Sized>(p: &mut P, image: &[bool], n: usize) -> Result<(Vec<usize>, Vec<bool>), Error> {
    let mut base = vec![];
    for _ in 0..n {
        base.push(sample(p, image)?);
    }
    let noisy = (0..base[0].len()).filter(|&c| base.iter().any(|s| s[c] != base[0][c])).collect();
    Ok((noisy, base.swap_remove(0)))
}

/// GPDI against SAMPLE with every tested pin pulled up, then down (`dory bs pins`'s check, docs/144 §144.9 step 1)
#[derive(Debug, Clone, Serialize, Default)]
pub struct Survey {
    pub agree: usize,
    pub differ: Vec<String>,
    pub no_cell: Vec<String>,
}

pub fn survey<P: Port + ?Sized>(p: &mut P, list: &PinList, bsdl: &Bsdl, image: &[bool], settle: Duration) -> Result<Survey, Error> {
    let saved = pins::save(list, &mut PortRunner(p))?;
    let r = (|| {
        let mut s = Survey::default();
        for up in [true, false] {
            pins::hold_pulls(list, &mut PortRunner(p), &saved, up)?;
            std::thread::sleep(settle);
            let idr = pins::inputs(list, &mut PortRunner(p))?;
            let smp = sample(p, image)?;
            for (name, v) in idr {
                match bsdl.pin(&bsdl_name(&name)).input {
                    Some(c) if smp[c] == v => s.agree += 1,
                    Some(c) => s.differ.push(format!("{name} pulled {}: GPDI {} SAMPLE {}", if up { "up" } else { "down" }, v as u8, smp[c] as u8)),
                    None if up => s.no_cell.push(name),
                    None => {}
                }
            }
        }
        Ok(s)
    })();
    let back = pins::restore(list, &mut PortRunner(p), &saved);
    let s = r?;
    back?;
    Ok(s)
}

/// Floating pads pulled up (or down), then SAMPLE held loaded (the pulls off) for each of `waits`: how many of the
/// pads' input cells still read the pulled level after each
#[derive(Debug, Clone, Serialize)]
pub struct PullsOff {
    pub up: bool,
    pub pads: usize,
    /// (ms with SAMPLE loaded, pads still at the pulled level)
    pub kept: Vec<(u64, usize)>,
    /// pads that had lost it at the longest wait
    pub lost: Vec<String>,
}

pub fn pulls_off<P: Port + ?Sized>(p: &mut P, list: &PinList, bsdl: &Bsdl, image: &[bool], pads: &[&Pin], waits_ms: &[u64]) -> Result<Vec<PullsOff>, Error> {
    let cells: Vec<(String, usize)> = pads.iter().filter_map(|x| bsdl.pin(&bsdl_name(&x.name)).input.map(|c| (x.name.clone(), c))).collect();
    let saved = pins::save(list, &mut PortRunner(p))?;
    let r = (|| {
        let mut out = vec![];
        for up in [true, false] {
            pins::hold_pulls(list, &mut PortRunner(p), &saved, up)?;
            std::thread::sleep(Duration::from_millis(5));
            let mut kept = vec![];
            let mut last = vec![];
            // one SAMPLE load: the first scan straight after it, the rest after each wait, the IR untouched between
            p.jtagc(&[J::Ir(op::SAMPLE)])?;
            let mut waited = 0;
            for &w in std::iter::once(&0).chain(waits_ms) {
                std::thread::sleep(Duration::from_millis(w.saturating_sub(waited)));
                waited = w;
                let s = p.jtagc(&[J::Dr(image.to_vec())])?.remove(0);
                let k: Vec<&String> = cells.iter().filter(|(_, c)| s[*c] == up).map(|(n, _)| n).collect();
                kept.push((w, k.len()));
                last = cells.iter().filter(|(_, c)| s[*c] != up).map(|(n, _)| n.clone()).collect();
            }
            p.jtagc(&[J::Ir(op::IDCODE)])?;
            out.push(PullsOff { up, pads: cells.len(), kept, lost: last });
        }
        Ok(out)
    })();
    let back = pins::restore(list, &mut PortRunner(p), &saved);
    let v = r?;
    back?;
    Ok(v)
}

// ------------------------------------------------------------------ measure

#[derive(Debug, Clone, Serialize)]
pub struct Measure {
    pub noisy: Vec<usize>,
    /// SAMPLE with every pad an input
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

/// Which pins measure learns: tested, drivable (the board file allows it) and found floating by the pull pass
pub fn drivable<'a>(list: &'a PinList, rep: &pins::Report) -> Vec<&'a Pin> {
    list.pins
        .iter()
        .filter(|p| p.skip.is_none() && p.never_drive.is_none() && rep.pins.iter().any(|r| r.name == p.name && r.class == Class::F))
        .collect()
}

/// The measured cell map (docs/144 §144.8, Q10), as on the F429 with the e200's differences (module notes). `latches`
/// is the image EXTEST starts from and puts back after each drive: every output off (the BSDL's safe image, or the
/// measured one). `watch` gives pins' input cells (from the BSDL; empty: none): the ones the pull pass finds held must not move under EXTEST.
pub fn measure<P: Port + ?Sized>(p: &mut P, list: &PinList, image: &[bool], latches: Option<&[bool]>, watch: &[(String, usize)], extest: bool) -> Result<Measure, Error> {
    let t0 = std::time::Instant::now();
    let rep = pins::check(list, &mut PortRunner(p), Settings { walk: false, ..Default::default() })?;
    let classes: Vec<(String, String)> = rep.pins.iter().map(|r| (r.name.clone(), r.class.letter().to_string())).collect();
    let floating = drivable(list, &rep);
    let pull_only: Vec<&Pin> = list
        .pins
        .iter()
        .filter(|p| p.skip.is_none() && p.never_drive.is_some() && rep.pins.iter().any(|r| r.name == p.name && r.class == Class::F))
        .collect();
    let held: Vec<(&Pin, bool)> = list
        .pins.iter().filter(|p| p.skip.is_none() && p.never_drive.is_none())
        .filter_map(|p| rep.pins.iter().find(|r| r.name == p.name).and_then(|r| match r.class {
            Class::H => Some((p, true)),
            Class::L => Some((p, false)),
            _ => None,
        }))
        .collect();
    // only the held pins are watched: a floating one's input cell wanders with nothing driving it
    let watch: Vec<(String, usize)> = watch.iter().filter(|(n, _)| rep.pins.iter().any(|r| &r.name == n && matches!(r.class, Class::H | Class::L))).cloned().collect();
    let saved = pins::save(list, &mut PortRunner(p))?;
    let res = (|| -> Result<(Vec<usize>, Vec<bool>, Vec<MeasuredPin>), Error> {
        pins::hold_pulls(list, &mut PortRunner(p), &saved, false)?;
        let mut hold = Hold::new(list, &saved, false);
        let (noisy, safe) = noisy_cells(p, image, 16)?;
        let clean = |v: Vec<usize>| -> Vec<usize> { v.into_iter().filter(|c| !noisy.contains(c)).collect() };
        let mut map = vec![];
        for x in &floating {
            let settle = rep.pins.iter().find(|r| r.name == x.name).filter(|r| r.slow).map(|r| Duration::from_micros(r.settle_us as u64));
            let (inp, _) = learn_pin(p, image, |p, l| {
                hold.set(&mut PortRunner(p), if l { &x.ops.pull_up } else { &x.ops.pull_down })?;
                if let Some(d) = settle {
                    std::thread::sleep(d);
                }
                Ok(())
            })?;
            hold.set(&mut PortRunner(p), &x.ops.pull_down)?;
            let (out, _) = learn_pin(p, image, |p, l| hold.set(&mut PortRunner(p), if l { &x.ops.drive_high } else { &x.ops.drive_low }))?;
            hold.set(&mut PortRunner(p), &x.ops.pull_down)?;
            let (cf, ci) = learn_pin(p, image, |p, l| hold.set(&mut PortRunner(p), if l { &x.ops.drive_low } else { &x.ops.pull_down }))?;
            hold.set(&mut PortRunner(p), &x.ops.pull_down)?;
            let input = clean(inp);
            let control: Vec<(usize, bool)> = clean(cf).into_iter().map(|c| (c, true)).chain(clean(ci).into_iter().map(|c| (c, false))).filter(|(c, _)| !input.contains(c)).collect();
            let mut output: Vec<usize> = clean(out).into_iter().filter(|c| !input.contains(c) && !control.iter().any(|k| k.0 == *c)).collect();
            // a bidirectional cell: the drive moved only the input cell, so that cell is the output too
            if output.is_empty() && input.len() == 1 && control.len() == 1 {
                output = input.clone();
            }
            map.push(MeasuredPin { pin: bsdl_name(&x.name), input, output, control, extest: "not run".into() });
        }
        // held pads the board allows driving (an LED, a key's pull-up): a pull can't move them, so the cell is the
        // one the core's drive moves (the drive beats the board's resistor), and the control cell the one that
        // follows the output enable with the pad driven at the level it is held at (the wire doesn't move)
        for (x, high) in &held {
            let (out, oi) = learn_pin(p, image, |p, l| hold.set(&mut PortRunner(p), if l { &x.ops.drive_high } else { &x.ops.drive_low }))?;
            hold.set(&mut PortRunner(p), &x.ops.pull_down)?;
            let at = if *high { &x.ops.drive_high } else { &x.ops.drive_low };
            let (cf, ci) = learn_pin(p, image, |p, l| hold.set(&mut PortRunner(p), if l { at } else { &x.ops.pull_down }))?;
            hold.set(&mut PortRunner(p), &x.ops.pull_down)?;
            let control: Vec<(usize, bool)> = clean(cf).into_iter().map(|c| (c, true)).chain(clean(ci).into_iter().map(|c| (c, false))).collect();
            let cells: Vec<usize> = clean(out).into_iter().chain(clean(oi)).filter(|c| !control.iter().any(|k| k.0 == *c)).collect();
            let output = if cells.len() == 1 && control.len() == 1 { cells.clone() } else { vec![] };
            map.push(MeasuredPin { pin: bsdl_name(&x.name), input: cells, output, control, extest: format!("not run (held {}: learned by drive)", if *high { "high" } else { "low" }) });
        }
        // floating pads the board says never to drive (input-only ADC pads, another chip's input): their input
        // cell by the pulls alone, nothing driven
        for x in &pull_only {
            let (inp, _) = learn_pin(p, image, |p, l| hold.set(&mut PortRunner(p), if l { &x.ops.pull_up } else { &x.ops.pull_down }))?;
            hold.set(&mut PortRunner(p), &x.ops.pull_down)?;
            map.push(MeasuredPin { pin: bsdl_name(&x.name), input: clean(inp), output: vec![], control: vec![], extest: "not driven (the board says pull only): input cell by the pulls".into() });
        }
        Ok((noisy, safe, map))
    })();
    let back = pins::restore(list, &mut PortRunner(p), &saved);
    let (noisy, measured_safe, mut map) = res?;
    back?;
    let learn_s = t0.elapsed().as_secs_f64();

    let mut driven = 0;
    let mut stopped = None;
    let t1 = std::time::Instant::now();
    if extest {
        let lat: Vec<bool> = latches.map(|l| l.to_vec()).unwrap_or_else(|| measured_safe.clone());
        let r = p.jtagc(&[J::Ir(op::SAMPLE_PRELOAD), J::Dr(lat.clone()), J::Ir(op::EXTEST), J::Dr(lat.clone())]);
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
                let s = p.jtagc(&[J::Dr(hi), J::Dr(lat.clone()), J::Dr(lo), J::Dr(lat.clone())])?;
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
                c.extest = if c.extest.contains("held") { "drove high and low (a held pad)".into() } else { "drove high and low".into() };
                driven += 1;
            }
            Ok(())
        })();
        // the safe image back, EXTEST off (IDCODE ends the internal reset), the core reset into debug
        let end = p.jtagc(&[J::Dr(lat.clone()), J::Ir(op::IDCODE)]);
        let rh = p.reset_halt();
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
    use super::bsdl::CellFunction as F;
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
        if c.function == F::Internal {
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
