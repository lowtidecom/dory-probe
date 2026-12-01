//! `dory pins find`: which of the Pico's pins a target's SWD (then JTAG) is on, JTAGulator style.
//!
//! SWD: every ordered pair (SWCLK, SWDIO) of the listed pins gets PINMAP, a line reset, the JTAG-to-SWD switch, a
//! line reset and a DPIDR read; no answer, and the same again after a dormant wake (selection alert + the SWD
//! activation code, for an SWJ-DPv2 left dormant). A hit is ACK OK, parity good (the probe checks it) and a DPIDR
//! that looks like one: bit 0 set, a designer that isn't 0 or 0x7FF, version 1-3. A hit is read again, and once at
//! a tenth of the clock, and counts only when all three agree. Every hit is kept, not just the first.
//!
//! JTAG: TDI doesn't matter for reading an IDCODE (Test-Logic-Reset loads IDCODE, or BYPASS, into DR), so the
//! search is over ordered triples (TCK, TMS, TDO), some other listed pin standing in as TDI. A hit is 32 bits with
//! bit 0 set and a JEP106 code that isn't 0x7F, read the same twice. Then TDI: each remaining pin is tried with the
//! chain put in BYPASS and a pattern sent through; it has to come out delayed by one bit for each TAP.
//!
//! Electrical: only the listed pins are driven, each try is a few hundred clocks, and every try ends with a
//! DAP_Disconnect (the debug pins go back to inputs, no pulls). At the end the listed pins are inputs with no pulls
//! and the probe's own PINMAP (2, 3, 6, 7) is back.

use crate::adi;
use crate::dap::{Access, Dap, Error, Port, Transport};
use crate::doctor;
use crate::jtag;
use crate::link::Link;
use serde::Serialize;

/// The Pico 2's pins Dory (or the board) uses itself: never driven by a search
pub const DORY_OWN: &[(u8, &str)] = &[
    (1, "Dory's nRESET (wire the target's reset here and it is used as is)"),
    (4, "CDC port 0's UART TX"),
    (5, "CDC port 0's UART RX"),
    (12, "CDC port 1's UART TX"),
    (13, "CDC port 1's UART RX"),
    (23, "the Pico 2's SMPS mode pin (not on the header)"),
    (24, "VBUS sense (not on the header)"),
    (25, "the LED"),
    (29, "VSYS/3 (not on the header)"),
];

/// The listed pins, checked: GP numbers, none of Dory's own, no repeats
pub fn parse_pins(list: &str) -> Result<Vec<u8>, String> {
    let mut v: Vec<u8> = vec![];
    let mut refused = vec![];
    for x in list.split(',').map(str::trim).filter(|x| !x.is_empty()) {
        let x = x.trim_start_matches("GP").trim_start_matches("gp");
        let p: u8 = x.parse().map_err(|_| format!("--pins {list}: `{x}` isn't a GP number"))?;
        if p >= 30 {
            return Err(format!("--pins {list}: GP{p}: the Pico 2 has GP0-GP29"));
        }
        if let Some((_, what)) = DORY_OWN.iter().find(|o| o.0 == p) {
            refused.push(format!("GP{p} ({what})"));
            continue;
        }
        if v.contains(&p) {
            return Err(format!("--pins {list}: GP{p} twice"));
        }
        v.push(p);
    }
    if !refused.is_empty() {
        return Err(format!("refused, Dory uses these itself: {}", refused.join(", ")));
    }
    if v.len() < 2 {
        return Err(format!("--pins {list}: at least two pins (SWD needs two, JTAG four)"));
    }
    Ok(v)
}

/// What a search can do to the wires: the probe in real life, a fake in the tests
pub trait Wires {
    /// SWD on (swclk, swdio) at `hz`: the DPIDR, or None when nothing answered OK
    fn swd(&mut self, swclk: u8, swdio: u8, hz: u32) -> Result<Option<u32>, Error>;
    /// JTAG: the first 32 bits out of DR after Test-Logic-Reset, None when the read itself failed
    fn jtag_dr32(&mut self, tck: u8, tms: u8, tdi: u8, tdo: u8, hz: u32) -> Result<Option<u32>, Error>;
    /// JTAG: the chain's IDCODEs (scan_chain), then the BYPASS check: true when a pattern sent in on TDI comes out
    /// on TDO one bit late for each TAP
    fn jtag_bypass(&mut self, tck: u8, tms: u8, tdi: u8, tdo: u8, hz: u32) -> Result<(Vec<Option<u32>>, bool), Error>;
    /// The listed pins inputs with no pulls, the probe's own map back
    fn release(&mut self, pins: &[u8]) -> Result<(), Error>;
}

/// A DPIDR that looks like one (ADIv5 B2.2.5): RAO bit 0, a JEP106 designer, version 1-3
pub fn dpidr_sane(v: u32) -> bool {
    let designer = (v >> 1) & 0x7FF;
    let version = (v >> 12) & 0xF;
    v & 1 == 1 && v != u32::MAX && designer != 0 && designer != 0x7FF && (1..=3).contains(&version)
}

/// An IDCODE that looks like one (IEEE 1149.1 12.1.1): bit 0 set, a manufacturer code that isn't 0x7F (the JEP106
/// continuation byte, never a code) or 0
pub fn idcode_sane(v: u32) -> bool {
    let mfr = (v >> 1) & 0x7FF;
    v & 1 == 1 && v != u32::MAX && mfr & 0x7F != 0x7F && mfr != 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SwdHit {
    pub swclk: u8,
    pub swdio: u8,
    #[serde(serialize_with = "hex32")]
    pub dpidr: u32,
    /// read the same twice at the search clock and once at a tenth of it
    pub confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JtagHit {
    pub tck: u8,
    pub tms: u8,
    pub tdo: u8,
    /// None: no remaining listed pin passed the BYPASS check
    pub tdi: Option<u8>,
    #[serde(serialize_with = "hex32")]
    pub idcode: u32,
    /// the chain's IDCODEs with the TDI found (None for a TAP in BYPASS at reset)
    pub taps: Vec<Option<u32>>,
}

fn hex32<S: serde::Serializer>(v: &u32, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format!("{v:#010x}"))
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Found {
    pub swd: Vec<SwdHit>,
    pub jtag: Vec<JtagHit>,
    /// how many pin assignments were tried
    pub swd_tries: u32,
    pub jtag_tries: u32,
}

/// Every ordered pair (SWCLK, SWDIO)
pub fn find_swd(w: &mut dyn Wires, pins: &[u8], hz: u32, progress: &mut dyn FnMut(&str)) -> Result<(Vec<SwdHit>, u32), Error> {
    let mut hits = vec![];
    let mut tries = 0;
    for &c in pins {
        for &io in pins {
            if c == io {
                continue;
            }
            tries += 1;
            let Some(id) = w.swd(c, io, hz)? else { continue };
            if !dpidr_sane(id) {
                progress(&format!("SWCLK GP{c}, SWDIO GP{io}: ACK OK but DPIDR {id:#010x} doesn't look like one, not counted"));
                continue;
            }
            let again = w.swd(c, io, hz)?;
            let slow = w.swd(c, io, (hz / 10).max(100_000))?;
            let confirmed = again == Some(id) && slow == Some(id);
            progress(&format!("SWCLK GP{c}, SWDIO GP{io}: DPIDR {id:#010x}{}", if confirmed { "" } else { " (didn't read the same again: not confirmed)" }));
            hits.push(SwdHit { swclk: c, swdio: io, dpidr: id, confirmed });
        }
    }
    Ok((hits, tries))
}

/// Every ordered triple (TCK, TMS, TDO) for an IDCODE, then TDI by BYPASS. Needs four pins.
pub fn find_jtag(w: &mut dyn Wires, pins: &[u8], hz: u32, progress: &mut dyn FnMut(&str)) -> Result<(Vec<JtagHit>, u32), Error> {
    let mut hits = vec![];
    let mut tries = 0;
    if pins.len() < 4 {
        return Ok((hits, 0));
    }
    for &tck in pins {
        for &tms in pins {
            for &tdo in pins {
                if tck == tms || tck == tdo || tms == tdo {
                    continue;
                }
                // TDI isn't read for an IDCODE: any other listed pin stands in
                let stand_in = *pins.iter().find(|p| ![tck, tms, tdo].contains(p)).expect("four pins");
                tries += 1;
                let Some(id) = w.jtag_dr32(tck, tms, stand_in, tdo, hz)? else { continue };
                if !idcode_sane(id) {
                    continue;
                }
                if w.jtag_dr32(tck, tms, stand_in, tdo, hz)? != Some(id) {
                    progress(&format!("TCK GP{tck}, TMS GP{tms}, TDO GP{tdo}: {id:#010x} once, then something else: not counted"));
                    continue;
                }
                let mut hit = JtagHit { tck, tms, tdo, tdi: None, idcode: id, taps: vec![Some(id)] };
                for &tdi in pins.iter().filter(|p| ![tck, tms, tdo].contains(p)) {
                    let (taps, ok) = w.jtag_bypass(tck, tms, tdi, tdo, hz)?;
                    if ok && taps.first() == Some(&Some(id)) {
                        hit.tdi = Some(tdi);
                        hit.taps = taps;
                        break;
                    }
                }
                progress(&match hit.tdi {
                    Some(t) => format!("TCK GP{tck}, TMS GP{tms}, TDI GP{t}, TDO GP{tdo}: IDCODE {id:#010x}, {} TAP(s)", hit.taps.len()),
                    None => format!("TCK GP{tck}, TMS GP{tms}, TDO GP{tdo}: IDCODE {id:#010x}, but no listed pin passes as TDI"),
                });
                hits.push(hit);
            }
        }
    }
    Ok((hits, tries))
}

/// The whole search; the pins are released whatever happens
pub fn find(w: &mut dyn Wires, pins: &[u8], hz: u32, jtag: bool, progress: &mut dyn FnMut(&str)) -> Result<Found, Error> {
    let r = (|| {
        let (swd, swd_tries) = find_swd(w, pins, hz, progress)?;
        let (jtag, jtag_tries) = if jtag { find_jtag(w, pins, hz, progress)? } else { (vec![], 0) };
        Ok(Found { swd, jtag, swd_tries, jtag_tries })
    })();
    let rel = w.release(pins);
    let f = r?;
    rel?;
    Ok(f)
}

/// The selection alert (ADIv6 B5.3.4), 128 bits LSB first, then 4 idle cycles low and the SWD activation code 0x1A
const ALERT: [u8; 16] = [0x92, 0xF3, 0x09, 0x62, 0x95, 0x2D, 0x85, 0x86, 0xE9, 0xAF, 0xDD, 0xE3, 0xA2, 0x0E, 0xBC, 0x19];

/// The probe: Dory's PINMAP and pads on its own interface, CMSIS-DAP for the wires
pub struct Live<'a, T: Transport> {
    pub d: &'a mut dyn Link,
    pub dap: &'a mut Dap<T>,
}

impl<T: Transport> Live<'_, T> {
    fn dpidr(&mut self) -> Option<u32> {
        self.dap.transfer(&[Access::DpRead(adi::DP_DPIDR)]).ok().map(|v| v[0])
    }

    fn jtag_on(&mut self, tck: u8, tms: u8, tdi: u8, tdo: u8, hz: u32) -> Result<(), Error> {
        let _ = self.dap.disconnect();
        doctor::pinmap(self.d, tck, tms, tdi, tdo)?;
        self.dap.connect(Port::Jtag)?;
        self.dap.swj_clock(hz)?;
        // an SWJ-DP left in SWD answers JTAG only after the SWD-to-JTAG switch (ends in Test-Logic-Reset)
        self.dap.jtag_from_swd()
    }
}

impl<T: Transport> Wires for Live<'_, T> {
    fn swd(&mut self, swclk: u8, swdio: u8, hz: u32) -> Result<Option<u32>, Error> {
        let _ = self.dap.disconnect();
        doctor::pinmap(self.d, swclk, swdio, 0xFF, 0xFF)?;
        self.dap.connect(Port::Swd)?;
        self.dap.swj_clock(hz)?;
        self.dap.transfer_configure(0, 8, 0)?;
        self.dap.swd_line_reset_from_jtag()?;
        let mut id = self.dpidr();
        if id.is_none() {
            // a DP left dormant: 8 ones, the selection alert, 4 low, SWD's activation code, a line reset
            self.dap.swj_sequence(8, &[0xFF])?;
            self.dap.swj_sequence(128, &ALERT)?;
            self.dap.swj_sequence(12, &[0xA0, 0x01])?;
            self.dap.swj_sequence(51, &[0xFF; 7])?;
            self.dap.swj_sequence(8, &[0x00])?;
            id = self.dpidr();
        }
        let _ = self.dap.disconnect();
        Ok(id)
    }

    fn jtag_dr32(&mut self, tck: u8, tms: u8, tdi: u8, tdo: u8, hz: u32) -> Result<Option<u32>, Error> {
        self.jtag_on(tck, tms, tdi, tdo, hz)?;
        let r = jtag::reset_to_idle(self.dap).and_then(|_| jtag::shift(self.dap, false, &[true; 32]));
        let _ = self.dap.disconnect();
        Ok(r.ok().map(|b| b.iter().enumerate().fold(0u32, |v, (i, &x)| v | (x as u32) << i)))
    }

    fn jtag_bypass(&mut self, tck: u8, tms: u8, tdi: u8, tdo: u8, hz: u32) -> Result<(Vec<Option<u32>>, bool), Error> {
        self.jtag_on(tck, tms, tdi, tdo, hz)?;
        let r = (|| {
            let c = jtag::scan_chain(self.dap)?;
            let taps: Vec<Option<u32>> = c.taps.iter().map(|t| t.idcode).collect();
            if taps.is_empty() {
                return Ok((taps, false));
            }
            // every TAP in BYPASS (all ones into IR), then a pattern through DR
            jtag::reset_to_idle(self.dap)?;
            jtag::shift(self.dap, true, &[true; 256])?;
            Ok((taps.clone(), bypass_ok(self.dap, taps.len())?))
        })();
        let _ = self.dap.disconnect();
        r
    }

    fn release(&mut self, pins: &[u8]) -> Result<(), Error> {
        let _ = self.dap.disconnect();
        let (c, io, i, o) = doctor::DEFAULT_MAP;
        let r = doctor::pinmap(self.d, c, io, i, o);
        let mask = pins.iter().fold(0u32, |m, p| m | 1 << p);
        doctor::pads(self.d, mask, 0, 0)?;
        r
    }
}

/// The BYPASS pattern: zeros and ones mixed, so neither a pulled-up nor a stuck-low TDO passes
pub const PATTERN: u64 = 0x5A3C_96E1_0FF0_A5C3;

fn bypass_ok<T: Transport>(dap: &mut Dap<T>, n: usize) -> Result<bool, Error> {
    let mut tdi: Vec<bool> = (0..64).map(|k| PATTERN >> k & 1 != 0).collect();
    tdi.extend(vec![false; n + 8]);
    let tdo = jtag::shift(dap, false, &tdi)?;
    Ok((0..64).all(|k| tdo.get(n + k) == Some(&tdi[k])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_refused_by_name() {
        let e = parse_pins("2,3,4,25").unwrap_err();
        assert!(e.contains("GP4 (CDC port 0") && e.contains("GP25 (the LED)"), "{e}");
        assert_eq!(parse_pins("GP2, 3,6 ,7").unwrap(), vec![2, 3, 6, 7]);
        assert!(parse_pins("2,2").is_err());
        assert!(parse_pins("2").is_err());
        assert!(parse_pins("30,2").is_err());
    }

    #[test]
    fn sane_ids() {
        assert!(dpidr_sane(0x2BA0_1477)); // STM32F4's SW-DP
        assert!(!dpidr_sane(0xFFFF_FFFF));
        assert!(!dpidr_sane(0x0000_0000));
        assert!(!dpidr_sane(0x2BA0_0477 & !1));
        assert!(idcode_sane(0x4BA0_0477));
        assert!(idcode_sane(0x0641_9041));
        assert!(!idcode_sane(0xFFFF_FFFF));
        assert!(!idcode_sane(0x0000_00FF)); // 0x7F
    }

    /// A table-driven target: SWD on one pair, JTAG on one set of four
    struct Table {
        swd: Option<(u8, u8, u32)>,
        jtag: Option<([u8; 4], u32)>,
        released: Vec<u8>,
        driven: std::collections::BTreeSet<u8>,
    }

    impl Wires for Table {
        fn swd(&mut self, c: u8, io: u8, _hz: u32) -> Result<Option<u32>, Error> {
            self.driven.extend([c, io]);
            Ok(self.swd.filter(|s| (s.0, s.1) == (c, io)).map(|s| s.2))
        }
        fn jtag_dr32(&mut self, tck: u8, tms: u8, tdi: u8, tdo: u8, _hz: u32) -> Result<Option<u32>, Error> {
            self.driven.extend([tck, tms, tdi, tdo]);
            Ok(Some(match self.jtag {
                Some((m, id)) if (m[0], m[1], m[3]) == (tck, tms, tdo) => id,
                _ => u32::MAX,
            }))
        }
        fn jtag_bypass(&mut self, tck: u8, tms: u8, tdi: u8, tdo: u8, _hz: u32) -> Result<(Vec<Option<u32>>, bool), Error> {
            Ok(match self.jtag {
                Some((m, id)) if (m[0], m[1], m[3]) == (tck, tms, tdo) => (vec![Some(id)], m[2] == tdi),
                _ => (vec![], false),
            })
        }
        fn release(&mut self, pins: &[u8]) -> Result<(), Error> {
            self.released = pins.to_vec();
            Ok(())
        }
    }

    #[test]
    fn finds_the_pair_and_not_its_swap() {
        let mut t = Table { swd: Some((7, 9, 0x2BA0_1477)), jtag: None, released: vec![], driven: Default::default() };
        let pins = [2, 7, 9, 10];
        let f = find(&mut t, &pins, 1_000_000, true, &mut |_| {}).unwrap();
        assert_eq!(f.swd, vec![SwdHit { swclk: 7, swdio: 9, dpidr: 0x2BA0_1477, confirmed: true }]);
        assert_eq!(f.swd_tries, 12);
        assert!(f.jtag.is_empty());
        assert_eq!(t.released, pins);
        assert!(t.driven.iter().all(|p| pins.contains(p)));
    }

    #[test]
    fn finds_jtag_with_its_tdi() {
        let mut t = Table { swd: None, jtag: Some(([10, 2, 9, 7], 0x4BA0_0477)), released: vec![], driven: Default::default() };
        let f = find(&mut t, &[2, 7, 9, 10, 11], 1_000_000, true, &mut |_| {}).unwrap();
        assert_eq!(f.jtag.len(), 1);
        let h = &f.jtag[0];
        assert_eq!((h.tck, h.tms, h.tdi, h.tdo, h.idcode), (10, 2, Some(9), 7, 0x4BA0_0477));
        assert_eq!(f.jtag_tries, 60);
    }

    #[test]
    fn nothing_on_a_dead_target() {
        let mut t = Table { swd: None, jtag: None, released: vec![], driven: Default::default() };
        let f = find(&mut t, &[2, 3, 6, 7], 1_000_000, true, &mut |_| {}).unwrap();
        assert!(f.swd.is_empty() && f.jtag.is_empty());
        assert_eq!(t.released, vec![2, 3, 6, 7]);
    }

    /// The f4 bench (wired 2, 3, 6, 7 as the F429 is) through the real `Live` path: the fake answers only on its
    /// wiring, as a target would
    fn f4(wired: Option<[u8; 4]>) -> (Dap<crate::fake_link::Shared<Box<dyn Transport>>>, crate::fake_link::FakeDory<Box<dyn Transport>>) {
        let w = crate::fake_bench::Wired::new(Box::new(crate::fake_bench::FakeF4::new()), wired);
        let t = crate::fake_link::Shared(std::rc::Rc::new(std::cell::RefCell::new(Box::new(w) as Box<dyn Transport>)));
        let mut dap = Dap::new(t.clone());
        dap.wire_retry = false;
        (dap, crate::fake_link::FakeDory::new(t, "FAKE"))
    }

    #[test]
    fn the_f4_bench_through_the_probe_path() {
        let (mut dap, mut d) = f4(Some([2, 3, 6, 7]));
        // 8 before 6: the BYPASS check, not the order, has to pick TDI
        let pins = [2, 3, 8, 7, 6, 9];
        let f = find(&mut Live { d: &mut d, dap: &mut dap }, &pins, 1_000_000, true, &mut |_| {}).unwrap();
        assert_eq!(f.swd.len(), 1, "{f:?}");
        assert_eq!((f.swd[0].swclk, f.swd[0].swdio, f.swd[0].confirmed), (2, 3, true));
        assert_eq!(f.jtag.len(), 1, "{f:?}");
        let h = &f.jtag[0];
        assert_eq!((h.tck, h.tms, h.tdi, h.tdo), (2, 3, Some(6), 7));
        // the probe's own map is back, and the pins were let go with no pulls
        let maps: Vec<&Vec<u8>> = d.log.iter().filter(|r| r[0] == 0x06).collect();
        assert_eq!(maps.last().unwrap()[1..], [2, 3, 6, 7]);
        let last = d.log.last().unwrap();
        assert_eq!((last[0], last[5]), (0x03, 0));
    }

    #[test]
    fn the_f4_bench_unpowered_finds_nothing() {
        let (mut dap, mut d) = f4(None);
        let f = find(&mut Live { d: &mut d, dap: &mut dap }, &[2, 3, 6, 7], 1_000_000, true, &mut |_| {}).unwrap();
        assert!(f.swd.is_empty() && f.jtag.is_empty(), "{f:?}");
    }

    #[test]
    fn the_f4_bench_with_its_pins_left_out_finds_nothing() {
        let (mut dap, mut d) = f4(Some([2, 3, 6, 7]));
        let f = find(&mut Live { d: &mut d, dap: &mut dap }, &[8, 9, 10, 11], 1_000_000, true, &mut |_| {}).unwrap();
        assert!(f.swd.is_empty() && f.jtag.is_empty(), "{f:?}");
    }
}
