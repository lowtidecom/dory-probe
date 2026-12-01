//! A simulated MPC5606BK on a board, at the level [`Port`] works at: the SIUL's PCR, PGPDO and PGPDI words, pads
//! with what the board puts on them, and the JTAGC with a boundary register laid out the way NXP's MPC5604B BSDL
//! lays it out (each bidirectional pad a bidir cell with its control cell beside it, input-only pads one input
//! cell). It models the RM's rules the e200 checks depend on:
//!
//! - SAMPLE and SAMPLE/PRELOAD turn the weak pulls off while loaded; a floating pad then keeps its last level
//!   (`hold_scans` scans of it, then it drifts to 0).
//! - EXTEST drives the pads from the update latches and holds the MCU in reset: the SIUL goes back to its reset
//!   values and core memory can't be reached until [`Port::reset_halt`].
//! - Only documented instructions: every IR value loaded is logged, and loading another is an error here.
//!
//! [`FakeMpc::bsdl_text`] writes a BSDL for the fake's own register, for the tests to check measure against.
//!
//! The silicon is modelled here from the RM on its own ([`siul`], [`op`]): the part file (parts/mpc5606b.toml) is
//! what the checks drive it with, so a wrong address or opcode in that file fails against this fake.

use super::target::{Opcodes, Target, J};
use crate::dap::Error;
use crate::pins::Step;

/// RM Rev. 2 Table 35-3: the JTAGC's documented instructions
pub mod op {
    pub const IDCODE: u64 = 0b00001;
    pub const SAMPLE_PRELOAD: u64 = 0b00010;
    pub const SAMPLE: u64 = 0b00011;
    pub const EXTEST: u64 = 0b00100;
    pub const ACCESS_AUX_TAP_ONCE: u64 = 0b10001;
    pub const BYPASS: u64 = 0b11111;
}

/// RM Rev. 2 ch. 20: PCR[n] 16 bits at SIUL + 0x40 + 2n (big-endian, two to a word), PGPDO/PGPDI at + 0xC00/0xC40
/// (the first pad of a word its MSB)
pub mod siul {
    pub const PCR0: u32 = 0xC3F9_0040;
    pub const PGPDO0: u32 = 0xC3F9_0C00;
    pub const PGPDI0: u32 = 0xC3F9_0C40;
    pub const PCRS: u16 = 149;

    pub mod pcr {
        pub const OBE: u16 = 1 << 9;
        pub const IBE: u16 = 1 << 8;
        pub const WPE: u16 = 1 << 1;
        pub const WPS: u16 = 1 << 0;
    }
}
use siul::pcr;

/// "PB4" to the BSDL's "PAD_20" (pad = port * 16 + bit), the NXP BSDL's names
fn bsdl_name(pin: &str) -> String {
    let b = pin.trim().as_bytes();
    if b.len() >= 3 && b[0].eq_ignore_ascii_case(&b'P') && b[1].is_ascii_alphabetic() {
        if let Ok(bit) = pin.trim()[2..].parse::<u16>() {
            return format!("PAD_{}", (b[1].to_ascii_uppercase() - b'A') as u16 * 16 + bit);
        }
    }
    pin.to_string()
}

/// The adapter's opcodes as the shipped part file gives them
fn opcodes() -> Opcodes {
    let f = &crate::parts::active().get("mpc5606b").expect("the built-in mpc5606b part file").file;
    Opcodes::from_part(f.bscan.as_ref().expect("its [bscan]"), "mpc5606b").unwrap()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ext {
    /// nothing on the net
    Float,
    /// a resistor to a rail, weaker than the MCU's drive and stronger than its pull
    Pulled(bool),
    /// another chip's output: the MCU driving it is a fight
    Driven(bool),
    /// joined to another pad (a short)
    Join(u16),
    /// a clock
    Clock,
}

#[derive(Debug, Clone)]
pub struct FakePad {
    pub n: u16,
    pub ext: Ext,
    pub input_only: bool,
    /// (bidir or input cell, control cell)
    pub cells: (usize, Option<usize>),
    last: bool,
    /// scans under SAMPLE since the pulls went off
    off_scans: u32,
}

pub struct FakeMpc {
    pub pads: Vec<FakePad>,
    pub pcr: Vec<u16>,
    pub gpdo: Vec<bool>,
    pub halted: bool,
    pub ir: u64,
    pub boundary_length: usize,
    latches: Vec<bool>,
    pub ir_log: Vec<u64>,
    /// (pad, what drove it against another chip's output)
    pub fights: Vec<(u16, &'static str)>,
    pub reset_halts: usize,
    pub hold_scans: u32,
    clock: u32,
    ops: Opcodes,
}

pub const IDCODE: u32 = 0x06A4_401D;

impl FakeMpc {
    /// Pads `(n, ext, input_only)` in boundary order from TDO: for each, a bidir cell then its control (or one input
    /// cell), and two internal cells at the end
    pub fn new(pads: &[(u16, Ext, bool)]) -> FakeMpc {
        let mut c = 0;
        let mut v = vec![];
        for &(n, ext, io) in pads {
            let cells = if io {
                c += 1;
                (c - 1, None)
            } else {
                c += 2;
                (c - 1, Some(c - 2))
            };
            v.push(FakePad { n, ext, input_only: io, cells, last: false, off_scans: 0 });
        }
        let len = c + 2;
        let mut f = FakeMpc {
            pads: v,
            pcr: vec![0; siul::PCRS as usize],
            gpdo: vec![false; siul::PCRS as usize],
            halted: true,
            ir: op::IDCODE,
            boundary_length: len,
            latches: vec![false; len],
            ir_log: vec![],
            fights: vec![],
            reset_halts: 0,
            hold_scans: 4,
            clock: 0x1234_5678,
            ops: opcodes(),
        };
        f.reset_siul();
        f
    }

    fn reset_siul(&mut self) {
        self.pcr.iter_mut().for_each(|p| *p = 0);
        self.gpdo.iter_mut().for_each(|g| *g = false);
    }

    fn pad(&self, n: u16) -> Option<usize> {
        self.pads.iter().position(|p| p.n == n)
    }

    fn pulls_on(&self) -> bool {
        !matches!(self.ir, op::SAMPLE | op::SAMPLE_PRELOAD)
    }

    /// What the MCU drives on pad k, if anything
    fn mcu_drive(&self, k: usize) -> Option<bool> {
        let p = &self.pads[k];
        if self.ir == op::EXTEST {
            let ctl = p.cells.1?;
            return self.latches[ctl].then(|| self.latches[p.cells.0]);
        }
        (!p.input_only && self.pcr[p.n as usize] & pcr::OBE != 0).then(|| self.gpdo[p.n as usize])
    }

    fn pull(&self, k: usize) -> Option<bool> {
        let x = self.pcr[self.pads[k].n as usize];
        (self.pulls_on() && self.ir != op::EXTEST && x & pcr::WPE != 0).then_some(x & pcr::WPS != 0)
    }

    /// Settle every pad's level now (a join's net drives both)
    fn settle(&mut self, scan: bool) {
        // a free-running clock seen at unrelated moments: random bits, not a toggle per step
        self.clock ^= self.clock << 13;
        self.clock ^= self.clock >> 17;
        self.clock ^= self.clock << 5;
        let n = self.pads.len();
        let mut lv = vec![false; n];
        for k in 0..n {
            let partner = match self.pads[k].ext {
                Ext::Join(m) => self.pad(m),
                _ => None,
            };
            let drive = self.mcu_drive(k).or_else(|| partner.and_then(|j| self.mcu_drive(j)));
            let ext = match self.pads[k].ext {
                Ext::Driven(v) => {
                    if drive.is_some_and(|d| d != v) {
                        self.fights.push((self.pads[k].n, if self.ir == op::EXTEST { "EXTEST" } else { "the core" }));
                    }
                    Some(v)
                }
                Ext::Pulled(v) => Some(drive.unwrap_or(v)),
                Ext::Clock => Some(self.clock & 1 != 0),
                _ => drive,
            };
            // two pulls on one net: the lower pad's wins (a fight the real net settles somewhere)
            let pull = match partner {
                Some(j) if self.pads[j].n < self.pads[k].n => self.pull(j).or_else(|| self.pull(k)),
                Some(j) => self.pull(k).or_else(|| self.pull(j)),
                None => self.pull(k),
            };
            lv[k] = match ext.or(pull) {
                Some(v) => {
                    self.pads[k].off_scans = 0;
                    v
                }
                None => {
                    if scan {
                        self.pads[k].off_scans += 1;
                    }
                    self.pads[k].last && self.pads[k].off_scans <= self.hold_scans
                }
            };
        }
        for k in 0..n {
            self.pads[k].last = lv[k];
        }
    }

    fn level(&self, k: usize) -> bool {
        self.pads[k].last
    }

    fn capture(&mut self) -> Vec<bool> {
        self.settle(true);
        let mut v = vec![false; self.boundary_length];
        for k in 0..self.pads.len() {
            let (c, ctl) = self.pads[k].cells;
            v[c] = self.level(k);
            if let Some(ctl) = ctl {
                v[ctl] = if self.ir == op::EXTEST { self.latches[ctl] } else { self.pcr[self.pads[k].n as usize] & pcr::OBE != 0 };
            }
        }
        v
    }

    fn read_word(&mut self, a: u32) -> Result<u32, Error> {
        self.settle(false);
        if (siul::PCR0..siul::PCR0 + 2 * siul::PCRS as u32 + 2).contains(&a) && a.is_multiple_of(4) {
            let n = ((a - siul::PCR0) / 2) as usize;
            let hi = self.pcr.get(n).copied().unwrap_or(0) as u32;
            let lo = self.pcr.get(n + 1).copied().unwrap_or(0) as u32;
            return Ok(hi << 16 | lo);
        }
        for (base, is_in) in [(siul::PGPDO0, false), (siul::PGPDI0, true)] {
            if (base..base + 20).contains(&a) && a.is_multiple_of(4) {
                let first = ((a - base) / 4 * 32) as u16;
                let mut w = 0;
                for b in 0..32u16 {
                    let n = first + b;
                    let v = if is_in {
                        self.pad(n).is_some_and(|k| self.pcr[n as usize] & pcr::IBE != 0 && self.level(k))
                    } else {
                        self.gpdo.get(n as usize).copied().unwrap_or(false)
                    };
                    if v {
                        w |= 1 << (31 - b);
                    }
                }
                return Ok(w);
            }
        }
        Err(Error::Transport(format!("fake: read at {a:#010x} is outside the SIUL words the fake has")))
    }

    fn write_word(&mut self, a: u32, v: u32) -> Result<(), Error> {
        if (siul::PCR0..siul::PCR0 + 2 * siul::PCRS as u32 + 2).contains(&a) && a.is_multiple_of(4) {
            let n = ((a - siul::PCR0) / 2) as usize;
            if n < self.pcr.len() {
                self.pcr[n] = (v >> 16) as u16;
            }
            if n + 1 < self.pcr.len() {
                self.pcr[n + 1] = v as u16;
            }
        } else if (siul::PGPDO0..siul::PGPDO0 + 20).contains(&a) && a.is_multiple_of(4) {
            let first = ((a - siul::PGPDO0) / 4 * 32) as usize;
            for b in 0..32 {
                if first + b < self.gpdo.len() {
                    self.gpdo[first + b] = v >> (31 - b) & 1 != 0;
                }
            }
        } else {
            return Err(Error::Transport(format!("fake: write at {a:#010x} is outside the SIUL words the fake has")));
        }
        self.settle(false);
        Ok(())
    }

    fn dr_len(&self) -> usize {
        match self.ir {
            op::IDCODE => 32,
            op::SAMPLE | op::SAMPLE_PRELOAD | op::EXTEST => self.boundary_length,
            _ => 1,
        }
    }

    /// A BSDL for the fake's register (NXP's layout and conventions: control off at 0, PAD_n ports)
    pub fn bsdl_text(&self) -> String {
        let mut cells = vec![String::new(); self.boundary_length];
        for p in &self.pads {
            let (c, ctl) = p.cells;
            match ctl {
                Some(k) => {
                    cells[c] = format!("BC_6, PAD_{}, bidir, X, {k}, 0, Z", p.n);
                    cells[k] = "BC_1, *, control, 0".into();
                }
                None => cells[c] = format!("BC_1, PAD_{}, input, X", p.n),
            }
        }
        for c in cells.iter_mut().filter(|c| c.is_empty()) {
            *c = "BC_1, *, internal, X".into();
        }
        let ports: Vec<String> = self.pads.iter().map(|p| format!("PAD_{} : inout bit;", p.n)).collect();
        let reg: Vec<String> = (0..self.boundary_length).rev().map(|n| format!("\"{n} ({})\"", cells[n])).collect();
        format!(
            "entity fake_mpc is\n generic (PHYSICAL_PIN_MAP : string := \"P\");\n port (TCK : in bit; TMS : in bit; TDI : in bit; TDO : out bit;\n {}\n VSS : linkage bit);\n use STD_1149_1_2001.all;\n attribute PIN_MAP of fake_mpc : entity is PHYSICAL_PIN_MAP;\n constant P : PIN_MAP_STRING := \"TCK:1\";\n attribute INSTRUCTION_LENGTH of fake_mpc : entity is 5;\n attribute INSTRUCTION_OPCODE of fake_mpc : entity is \"BYPASS (11111), EXTEST (00100), SAMPLE (00011), PRELOAD (00010), IDCODE (00001)\";\n attribute INSTRUCTION_CAPTURE of fake_mpc : entity is \"00001\";\n attribute IDCODE_REGISTER of fake_mpc : entity is \"{:032b}\";\n attribute BOUNDARY_LENGTH of fake_mpc : entity is {};\n attribute BOUNDARY_REGISTER of fake_mpc : entity is\n {};\nend fake_mpc;\n",
            ports.join("\n "),
            IDCODE,
            self.boundary_length,
            reg.join(" &\n ")
        )
    }
}

impl Target for FakeMpc {
    fn name(&self) -> String {
        "fake mpc5606b".into()
    }

    fn ops(&self) -> &Opcodes {
        &self.ops
    }

    fn bsdl_port(&self, pin: &str) -> String {
        bsdl_name(pin)
    }

    fn cpu(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, Error> {
        if !self.halted || self.ir == op::EXTEST {
            return Err(Error::Transport("fake: the core isn't halted (EXTEST reset it)".into()));
        }
        // the OnCE owns the TAP: the JTAGC's IR is ACCESS_AUX_TAP_ONCE, so the pulls are on
        self.ir = op::ACCESS_AUX_TAP_ONCE;
        self.ir_log.push(op::ACCESS_AUX_TAP_ONCE);
        let mut out = vec![];
        for s in steps {
            match s {
                Step::Write(a, v) => self.write_word(*a, *v)?,
                Step::Delay(_) => self.settle(false),
                Step::Sample(addrs, times) => {
                    let mut w = vec![];
                    for _ in 0..*times {
                        for &a in addrs {
                            w.push(self.read_word(a)?);
                        }
                    }
                    out.push(w);
                }
            }
        }
        Ok(out)
    }

    fn tap(&mut self, ops: &[J]) -> Result<Vec<Vec<bool>>, Error> {
        self.ops.check(ops)?;
        let mut out = vec![];
        for o in ops {
            match o {
                J::Ir(v) => {
                    self.ir_log.push(*v);
                    out.push(crate::e200::bits(0b00001, 5));
                    let was = self.ir;
                    self.ir = *v;
                    if *v == op::EXTEST && was != op::EXTEST {
                        // the internal reset
                        self.halted = false;
                        self.reset_siul();
                    }
                    self.settle(false);
                }
                J::Dr(bits) => {
                    let n = self.dr_len();
                    let cap = match self.ir {
                        op::IDCODE => crate::e200::bits(IDCODE as u128, 32),
                        op::SAMPLE | op::SAMPLE_PRELOAD | op::EXTEST => self.capture(),
                        _ => vec![false],
                    };
                    let mut all = cap;
                    all.extend_from_slice(bits);
                    out.push(all[..bits.len()].to_vec());
                    let reg = all[bits.len()..bits.len() + n].to_vec();
                    if matches!(self.ir, op::SAMPLE_PRELOAD | op::EXTEST) {
                        self.latches = reg;
                    }
                    self.settle(false);
                }
            }
        }
        Ok(out)
    }

    fn extest_begin(&mut self) -> Result<(), Error> {
        Ok(())
    }

    /// EXTEST reset the MCU: reset into debug
    fn extest_end(&mut self) -> Result<(), Error> {
        if self.ir == op::EXTEST {
            self.ir = op::IDCODE;
        }
        self.halted = true;
        self.reset_halts += 1;
        self.reset_siul();
        self.settle(false);
        Ok(())
    }

    fn finish(&mut self) -> Result<(), Error> {
        self.ir = op::IDCODE;
        self.halted = false;
        self.reset_siul();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::bsdl::Bsdl;

    use super::super::target::*;
    use super::super::measured::{write_bsdl, MeasuredMap};
    use super::*;
    use crate::pins::Class;
    use std::time::Duration;

    fn board() -> (FakeMpc, crate::pins::PinList) {
        // PA0-PA5 floating, PA6 an LED-like pull-up, PA7 another chip's output (high), PA8/PA9 shorted,
        // PB4 input-only floating, PB5 a clock, PC0 skipped (TDI)
        let pads = [
            (0, Ext::Float, false),
            (1, Ext::Float, false),
            (2, Ext::Float, false),
            (3, Ext::Float, false),
            (4, Ext::Float, false),
            (5, Ext::Float, false),
            (6, Ext::Pulled(true), false),
            (7, Ext::Driven(true), false),
            (8, Ext::Join(9), false),
            (9, Ext::Join(8), false),
            (20, Ext::Float, true),
            (21, Ext::Clock, true),
        ];
        let f = FakeMpc::new(&pads);
        // the shipped part file's pins, with a board file; only the pads this fake board has, and PC0 (TDI, left
        // alone by its role on the JTAG wire)
        let board = "pin,test,net,expect,why
PA0,yes,,,
PA1,yes,,,
PA2,yes,,,
PA3,yes,,,
PA4,yes,,,
PA5,yes,,,
PA6,yes,,,led
PA7,pull,,,sbc_out
PA8,yes,,,
PA9,yes,,,
PB4,pull,,,pot
PB5,pull,,,osc
";
        let b = crate::parts::Board::parse(board, "fake").unwrap();
        let part = &crate::parts::active().get("mpc5606b").unwrap().file;
        let mut l = part.pin_list(Some(&b), Some(crate::parts::Wire::Jtag)).unwrap();
        l.pins.retain(|p| p.name == "PC0" || b.rows.iter().any(|r| r.pin == p.name));
        assert!(l.pins.iter().find(|p| p.name == "PC0").unwrap().skip.is_some());
        (f, l)
    }

    fn documented_only(f: &FakeMpc) {
        let ops = opcodes();
        for v in &f.ir_log {
            assert!(ops.loadable.iter().any(|d| d.1 == *v) || *v == op::ACCESS_AUX_TAP_ONCE, "IR {v:#07b} loaded");
        }
    }

    #[test]
    fn refuses_undocumented_and_once_through_tap() {
        let (mut f, _) = board();
        for v in [0b00101, 0b00110, 0b01010, 0b10010, 0b00000] {
            assert!(f.tap(&[J::Ir(v)]).is_err(), "{v:#07b}");
        }
        assert!(f.tap(&[J::Ir(op::ACCESS_AUX_TAP_ONCE)]).is_err());
        assert!(f.ir_log.is_empty());
    }

    #[test]
    fn probe_ir_lengths_and_extest_resets() {
        let (mut f, _) = board();
        let b = Bsdl::parse(&f.bsdl_text()).unwrap();
        let safe = crate::bscan::safe_image(&b);
        let p = probe_ir(&mut f, Some(&safe), 256).unwrap();
        assert_eq!(p.capture, "00001");
        assert_eq!(p.idcode, IDCODE);
        let len = |n: &str| p.rows.iter().find(|x| x.name == n).unwrap().len;
        assert_eq!(len("IDCODE"), Some(32));
        assert_eq!(len("BYPASS"), Some(1));
        assert_eq!(len("SAMPLE"), Some(f.boundary_length));
        assert_eq!(len("SAMPLE/PRELOAD"), Some(f.boundary_length));
        assert_eq!(len("EXTEST"), Some(f.boundary_length));
        assert_eq!(len("ACCESS_AUX_TAP_ONCE"), None);
        assert_eq!(p.boundary_length, Some(f.boundary_length));
        assert_eq!(f.reset_halts, 1, "EXTEST reset the part: reset into debug after");
        assert!(f.fights.is_empty());
        documented_only(&f);
    }

    #[test]
    fn sample_reloads_idcode_so_pulls_stay_on() {
        let (mut f, l) = board();
        let b = Bsdl::parse(&f.bsdl_text()).unwrap();
        let s = survey(&mut f, &l, &b, Duration::ZERO).unwrap();
        // the clock pad disagrees sometimes; every other tested pad with a cell agrees both ways
        assert!(s.differ.iter().all(|d| d.starts_with("PB5")), "{:?}", s.differ);
        assert!(s.agree >= 2 * 9);
        documented_only(&f);
    }

    #[test]
    fn pulls_off_under_sample_lose_the_level() {
        let (mut f, l) = board();
        f.hold_scans = 2;
        let b = Bsdl::parse(&f.bsdl_text()).unwrap();
        let pads: Vec<&crate::pins::Pin> = l.pins.iter().filter(|p| p.name.starts_with("PA") && p.name.len() == 3 && p.name.as_bytes()[2] < b'6').collect();
        let r = pulls_off(&mut f, &l, &b, &pads, &[1, 2, 3, 4]).unwrap();
        assert_eq!(r[0].pads, 6);
        // the first scans keep the pull-up's level, later ones have lost it
        assert_eq!(r[0].kept[0].1, 6);
        assert_eq!(r[0].kept.last().unwrap().1, 0);
        // pulled down, a pad left floating drifts to 0 here: kept
        assert_eq!(r[1].kept.last().unwrap().1, 6);
    }

    #[test]
    fn measure_matches_the_bsdl_and_writes_it_back() {
        let (mut f, l) = board();
        let text = f.bsdl_text();
        let b = Bsdl::parse(&text).unwrap();
        let safe = crate::bscan::safe_image(&b);
        let watch: Vec<(String, usize)> = vec![("PA7".into(), b.pin("PAD_7").input.unwrap())];
        let m = measure(&mut f, &l, &safe, Some(&safe), &watch, MeasureOpts { extest: true, held: true }).unwrap();
        let names: Vec<&str> = m.pins.iter().map(|p| p.pin.as_str()).collect();
        // the floating, drivable bidirectional pads, and PA6 (held by its pull-up, learned by drive); not PA7
        // (never driven), the input-only pads
        assert!(["PAD_0", "PAD_1", "PAD_2", "PAD_3", "PAD_4", "PAD_5", "PAD_6"].iter().all(|n| names.contains(n)), "{names:?}");
        assert!(!names.contains(&"PAD_7"));
        // PB4, input-only and pull-only on the board: its input cell by the pulls, nothing driven
        let pb4 = m.pins.iter().find(|p| p.pin == "PAD_20").unwrap();
        assert_eq!((pb4.input.clone(), pb4.output.is_empty()), (vec![b.pin("PAD_20").input.unwrap()], true));
        let (agree, differ) = compare(&b, &m.pins);
        assert!(agree >= 7, "{differ:?}");
        assert!(m.driven >= 7);
        assert_eq!(m.pins.iter().find(|p| p.pin == "PAD_6").unwrap().extest, "drove high and low (a held pin)");
        assert!(m.stopped.is_none(), "{:?}", m.stopped);
        assert!(m.noisy.contains(&f.pads.iter().find(|p| p.n == 21).unwrap().cells.0), "the clock's cell is noisy");
        assert!(f.fights.is_empty(), "{:?}", f.fights);
        assert!(f.halted, "measure ends with the part reset into debug");
        documented_only(&f);
        // the BSDL written from the map reads back, and its measured cells are the reference's
        let map = MeasuredMap {
            noisy: m.noisy.clone(),
            safe_image_differs_at: vec![],
            pins: m.pins.clone(),
            boundary_length: Some(f.boundary_length),
            ir_length: Some(5),
            ir_capture: Some("00001".into()),
            idcode: Some(format!("{IDCODE:#010x}")),
            safe_image: Some(m.measured_safe.iter().map(|&x| if x { '1' } else { '0' }).collect()),
        };
        let w = write_bsdl(&map, Some(&b), "fake_measured", "test").unwrap();
        let back = Bsdl::parse(&w).unwrap();
        let (same, diff) = diff_bsdl(&back, &b);
        assert!(diff.iter().all(|d| !d.starts_with("cell")), "{diff:?}");
        assert!(same >= 12, "6 pads, a bidir and a control cell each: {same}");
        for n in 0..6 {
            assert_eq!(back.pin(&format!("PAD_{n}")), b.pin(&format!("PAD_{n}")));
        }
        // with the RM's opcodes and no reference BSDL: the same cells, and the five instructions
        let ops = crate::bscan::measured::Opcodes { list: vec![("BYPASS".into(), vec![31]), ("EXTEST".into(), vec![4]), ("SAMPLE".into(), vec![3]), ("PRELOAD".into(), vec![2]), ("IDCODE".into(), vec![1])], source: "test" };
        let w2 = crate::bscan::measured::write_bsdl_with(&map, None, Some(&ops), "fake_measured", "test").unwrap();
        let b2 = Bsdl::parse(&w2).unwrap();
        assert_eq!((b2.opcode("EXTEST"), b2.opcode("PRELOAD"), b2.instructions.len()), (Some(4), Some(2), 5));
        assert_eq!(b2.pin("PAD_3"), b.pin("PAD_3"));
    }

    #[test]
    fn walking_test_finds_the_short_and_drives_nothing_it_mustnt() {
        let (mut f, l) = board();
        let r = crate::pins::check(&l, &mut CpuRunner(&mut f), crate::pins::Settings { settle_us: 0, release_us: 0, drive_us: 0, ..Default::default() }).unwrap();
        assert!(r.shorts.iter().any(|s| s.contains(&"PA8".to_string()) && s.contains(&"PA9".to_string())), "{:?}", r.shorts);
        let class = |n: &str| r.pins.iter().find(|p| p.name == n).unwrap().class;
        assert_eq!(class("PA0"), Class::F);
        assert_eq!(class("PA6"), Class::H);
        assert_eq!(class("PA7"), Class::H);
        assert!(f.fights.is_empty());
        // put back as found
        assert!(f.pcr.iter().all(|&p| p == 0));
    }
}

#[cfg(test)]
mod nxp {
    /// NXP's MPC5604B LQFP144 BSDL, when it is unpacked under bsdl/nxp (gitignored: NXP's copyright, never committed)
    #[test]
    fn nxp_bsdl_parses_when_present() {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../bsdl/nxp/MPC5604BLQFP144BSDL/MPC5604BLQFP144BSDL.bsdl");
        let Ok(t) = std::fs::read_to_string(p) else { return };
        let b = super::super::bsdl::Bsdl::parse(&t).unwrap();
        assert_eq!((b.boundary_length, b.instruction_length), (236, 5));
        let c = b.pin("PAD_68");
        assert_eq!(c.input, c.output, "PE4 is one bidir cell");
        assert!(c.control.is_some());
    }
}
