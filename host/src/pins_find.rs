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
//!
//! Reset (`--reset-search`, after SWD is found): each listed pin that isn't SWD's or JTAG's is pulled low for
//! [`PULSE_MS`] and let go, then DHCSR's S_RESET_ST is read over the SWD found (it says the core was reset since the
//! last read). A target that stops answering and comes back counts as reset too. Before the first pull, the same
//! wait with nothing pulled has to show no reset, or the search stops: a target resetting by itself (a watchdog)
//! would make every pin look like its reset. Each hit is pulled a second time, after another control.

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
    /// `pin` driven low for `ms`, then an input again (the reset search)
    fn pulse_low(&mut self, _pin: u8, _ms: u32) -> Result<(), Error> {
        Ok(())
    }
    /// SWD on (swclk, swdio): DHCSR's S_RESET_ST (reading clears it), or None when the target didn't answer
    fn reset_seen(&mut self, _swclk: u8, _swdio: u8, _hz: u32) -> Result<Option<bool>, Error> {
        Ok(None)
    }
    fn wait_ms(&mut self, ms: u32) {
        crate::clock::sleep(std::time::Duration::from_millis(ms as u64));
    }
}

/// How long the reset search holds a pin low, how long it waits after, and how long it gives a target that dropped
/// off to come back
pub const PULSE_MS: u32 = 5;
pub const SETTLE_MS: u32 = 20;
pub const BACK_MS: u32 = 300;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ResetSearch {
    /// the pins pulled low, in order
    pub tried: Vec<u8>,
    /// pulling it low reset the core, both times
    pub reset: Vec<u8>,
    /// reset the core the first time only
    pub once: Vec<u8>,
    /// the core reset with nothing pulled, so the search couldn't tell and stopped
    pub resets_by_itself: bool,
    /// the target stopped answering after this pin was pulled and didn't come back; the search stopped there
    pub lost_after: Option<u8>,
}

enum Pulled {
    Reset,
    Nothing,
    Lost,
}

fn pull(w: &mut dyn Wires, p: u8, c: u8, io: u8, hz: u32) -> Result<Pulled, Error> {
    w.pulse_low(p, PULSE_MS)?;
    w.wait_ms(SETTLE_MS);
    Ok(match w.reset_seen(c, io, hz)? {
        Some(true) => Pulled::Reset,
        Some(false) => Pulled::Nothing,
        // dropped off: a reset that took the debug port with it, if it comes back
        None => {
            w.wait_ms(BACK_MS);
            if w.reset_seen(c, io, hz)?.is_some() {
                Pulled::Reset
            } else {
                Pulled::Lost
            }
        }
    })
}

/// The same wait as a pull, with nothing pulled: true when the core reset anyway
fn control(w: &mut dyn Wires, c: u8, io: u8, hz: u32) -> Result<bool, Error> {
    w.wait_ms(PULSE_MS + SETTLE_MS);
    Ok(w.reset_seen(c, io, hz)? == Some(true))
}

/// The reset search over `pins` less `skip` (the debug pins found), through the SWD in `swd`. The listed pins are
/// let go at the end, whatever happened.
pub fn find_reset(w: &mut dyn Wires, pins: &[u8], swd: &SwdHit, skip: &[u8], hz: u32, progress: &mut dyn FnMut(&str)) -> Result<ResetSearch, Error> {
    let r = (|| {
        let (c, io) = (swd.swclk, swd.swdio);
        let mut s = ResetSearch::default();
        // the first read clears S_RESET_ST
        if w.reset_seen(c, io, hz)?.is_none() {
            return Err(Error::Transport(format!("the reset search: SWD on GP{c}/GP{io} didn't answer before it started")));
        }
        if control(w, c, io, hz)? {
            s.resets_by_itself = true;
            return Ok(s);
        }
        let mut hits = vec![];
        for &p in pins.iter().filter(|p| !skip.contains(p) && **p != c && **p != io) {
            progress(&format!("reset search: GP{p} low for {PULSE_MS} ms"));
            s.tried.push(p);
            match pull(w, p, c, io, hz)? {
                Pulled::Reset => hits.push(p),
                Pulled::Nothing => {}
                Pulled::Lost => {
                    s.lost_after = Some(p);
                    return Ok(s);
                }
            }
        }
        for p in hits {
            if control(w, c, io, hz)? {
                s.resets_by_itself = true;
                return Ok(s);
            }
            progress(&format!("reset search: GP{p} again"));
            match pull(w, p, c, io, hz)? {
                Pulled::Reset => s.reset.push(p),
                Pulled::Nothing => s.once.push(p),
                Pulled::Lost => {
                    s.lost_after = Some(p);
                    return Ok(s);
                }
            }
        }
        Ok(s)
    })();
    let rel = w.release(pins);
    let s = r?;
    rel?;
    Ok(s)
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

    fn pulse_low(&mut self, pin: u8, ms: u32) -> Result<(), Error> {
        let _ = self.dap.disconnect();
        // PINDRIVE: 1 low, 0 an input again (no pull change; release() takes the pulls off at the end)
        let low = self.d.request(&[0x05, pin, 1]);
        crate::clock::sleep(std::time::Duration::from_millis(ms as u64));
        let back = self.d.request(&[0x05, pin, 0]);
        low?;
        back.map(|_| ())
    }

    fn reset_seen(&mut self, swclk: u8, swdio: u8, hz: u32) -> Result<Option<bool>, Error> {
        let _ = self.dap.disconnect();
        doctor::pinmap(self.d, swclk, swdio, 0xFF, 0xFF)?;
        self.dap.connect(Port::Swd)?;
        self.dap.swj_clock(hz)?;
        self.dap.transfer_configure(0, 64, 0)?;
        self.dap.swd_line_reset_from_jtag()?;
        let dap = &mut *self.dap;
        let r = (|| -> Result<u32, Error> {
            dap.transfer(&[Access::DpRead(adi::DP_DPIDR)])?;
            dap.transfer(&[Access::DpWrite(adi::DP_ABORT, 0x1E)])?;
            dap.transfer(&[Access::DpWrite(adi::DP_CTRL_STAT, adi::CDBGPWRUPREQ | adi::CSYSPWRUPREQ)])?;
            for _ in 0..50 {
                let cs = dap.transfer(&[Access::DpRead(adi::DP_CTRL_STAT)])?[0];
                if cs & (adi::CDBGPWRUPACK | adi::CSYSPWRUPACK) == (adi::CDBGPWRUPACK | adi::CSYSPWRUPACK) {
                    return crate::cortexm::read32(dap, crate::cortexm::DHCSR);
                }
            }
            Err(Error::Transport("debug power-up not acknowledged".into()))
        })();
        let _ = self.dap.disconnect();
        Ok(r.ok().map(|v| v & crate::cortexm::S_RESET_ST != 0))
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

    /// A target for the reset search: NRST on one pin, or resetting by itself, or lost after a pin, or a pin that
    /// resets it once only
    #[derive(Default)]
    struct Rst {
        nrst: Option<u8>,
        by_itself: bool,
        lost_after: Option<u8>,
        once: Option<u8>,
        reset_st: bool,
        lost: bool,
        pulls: Vec<u8>,
        released: Vec<u8>,
    }

    impl Wires for Rst {
        fn swd(&mut self, _: u8, _: u8, _: u32) -> Result<Option<u32>, Error> {
            Ok(None)
        }
        fn jtag_dr32(&mut self, _: u8, _: u8, _: u8, _: u8, _: u32) -> Result<Option<u32>, Error> {
            Ok(None)
        }
        fn jtag_bypass(&mut self, _: u8, _: u8, _: u8, _: u8, _: u32) -> Result<(Vec<Option<u32>>, bool), Error> {
            Ok((vec![], false))
        }
        fn release(&mut self, pins: &[u8]) -> Result<(), Error> {
            self.released = pins.to_vec();
            Ok(())
        }
        fn pulse_low(&mut self, pin: u8, _: u32) -> Result<(), Error> {
            let first = !self.pulls.contains(&pin);
            self.pulls.push(pin);
            if Some(pin) == self.nrst || (Some(pin) == self.once && first) {
                self.reset_st = true;
            }
            if Some(pin) == self.lost_after {
                self.lost = true;
            }
            Ok(())
        }
        fn reset_seen(&mut self, _: u8, _: u8, _: u32) -> Result<Option<bool>, Error> {
            if self.lost {
                return Ok(None);
            }
            Ok(Some(std::mem::take(&mut self.reset_st) || self.by_itself))
        }
        fn wait_ms(&mut self, _: u32) {}
    }

    fn swd23() -> SwdHit {
        SwdHit { swclk: 2, swdio: 3, dpidr: 0x2BA0_1477, confirmed: true }
    }

    #[test]
    fn the_reset_search_finds_nrst_twice_and_skips_the_debug_pins() {
        let mut t = Rst { nrst: Some(9), ..Default::default() };
        let pins = [2, 3, 6, 7, 8, 9, 10];
        let r = find_reset(&mut t, &pins, &swd23(), &[6, 7], 1_000_000, &mut |_| {}).unwrap();
        assert_eq!(r.tried, vec![8, 9, 10]);
        assert_eq!(r.reset, vec![9]);
        assert!(r.once.is_empty() && !r.resets_by_itself && r.lost_after.is_none());
        assert_eq!(t.pulls, vec![8, 9, 10, 9]);
        assert_eq!(t.released, pins);
    }

    #[test]
    fn the_reset_search_finds_nothing_without_nrst() {
        let mut t = Rst::default();
        let r = find_reset(&mut t, &[2, 3, 8, 9], &swd23(), &[], 1_000_000, &mut |_| {}).unwrap();
        assert_eq!((r.tried, r.reset), (vec![8, 9], vec![]));
    }

    #[test]
    fn a_target_resetting_by_itself_stops_the_search_before_any_pull() {
        let mut t = Rst { nrst: Some(9), by_itself: true, ..Default::default() };
        let r = find_reset(&mut t, &[2, 3, 8, 9], &swd23(), &[], 1_000_000, &mut |_| {}).unwrap();
        assert!(r.resets_by_itself);
        assert!(t.pulls.is_empty() && r.reset.is_empty());
        assert_eq!(t.released, vec![2, 3, 8, 9]);
    }

    #[test]
    fn a_target_lost_after_a_pull_stops_the_search_there() {
        let mut t = Rst { lost_after: Some(8), ..Default::default() };
        let r = find_reset(&mut t, &[2, 3, 8, 9], &swd23(), &[], 1_000_000, &mut |_| {}).unwrap();
        assert_eq!(r.lost_after, Some(8));
        assert_eq!(t.pulls, vec![8]);
        assert_eq!(t.released, vec![2, 3, 8, 9]);
    }

    #[test]
    fn a_pin_that_resets_once_only_is_not_counted() {
        let mut t = Rst { once: Some(10), ..Default::default() };
        let r = find_reset(&mut t, &[2, 3, 10], &swd23(), &[], 1_000_000, &mut |_| {}).unwrap();
        assert!(r.reset.is_empty());
        assert_eq!(r.once, vec![10]);
    }

    #[test]
    fn the_reset_search_through_the_probe_path() {
        let w = crate::fake_bench::Wired::new(Box::new(crate::fake_bench::FakeF4::new()), Some([2, 3, 6, 7])).with_nrst(9);
        let t = crate::fake_link::Shared(std::rc::Rc::new(std::cell::RefCell::new(Box::new(w) as Box<dyn Transport>)));
        let mut dap = Dap::new(t.clone());
        dap.wire_retry = false;
        let mut d = crate::fake_link::FakeDory::new(t, "FAKE");
        let pins = [2, 3, 6, 7, 8, 9, 10];
        let mut live = Live { d: &mut d, dap: &mut dap };
        let f = find(&mut live, &pins, 1_000_000, true, &mut |_| {}).unwrap();
        let skip: Vec<u8> = f.jtag.iter().flat_map(|h| [h.tck, h.tms, h.tdo].into_iter().chain(h.tdi)).collect();
        let r = find_reset(&mut live, &pins, &f.swd[0], &skip, 1_000_000, &mut |_| {}).unwrap();
        assert_eq!(r.tried, vec![8, 9, 10]);
        assert_eq!(r.reset, vec![9], "{r:?}");
        // every pull let go again, nothing left driven, and the pins released at the end
        let drives: Vec<&Vec<u8>> = d.log.iter().filter(|q| q[0] == 0x05 && q.len() == 3).collect();
        assert_eq!(drives.len(), 8);
        assert!(drives.chunks(2).all(|c| c[0][1] == c[1][1] && c[0][2] == 1 && c[1][2] == 0));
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
