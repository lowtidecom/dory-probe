//! `dory doctor` (dulse-design docs/142 §142.3): what is on each wire, which wires are swapped, how fast the
//! link runs without errors, and which pad settings it likes. Each step says what it found in words.
//!
//! The pin test pulls each debug pin one way, releases it and reads it, then the other way. A pin nothing holds
//! keeps what Dory left on it (its own capacitance); a pin the target holds goes back to the target's level.
//! The speed sweep reads one block of the target's memory many times at each clock and counts failed
//! transfers and words that differ from a slow reference read; it reads only, so a running target is safe.

use crate::adi;
use crate::dap::{Dap, Error, Port};
use crate::engine::{self, Event, Script};
use crate::jtag;
use crate::link::Link;
use crate::dap::Transport;
use std::time::Duration;

/// Dory's debug pins on a Pico: (GPIO, name)
pub const PINS: [(u8, &str); 5] = [(1, "nRESET"), (2, "SWCLK/TCK"), (3, "SWDIO/TMS"), (6, "TDI"), (7, "TDO")];
/// Pins nothing of Dory's is on, read as a control
pub const CONTROLS: [u8; 2] = [8, 9];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinState {
    Floating,
    HeldHigh,
    HeldLow,
    Odd,
}

impl PinState {
    pub fn words(self) -> &'static str {
        match self {
            PinState::Floating => "nothing holds it (unconnected, or the target unpowered)",
            PinState::HeldHigh => "the target holds it high",
            PinState::HeldLow => "the target holds it low",
            PinState::Odd => "goes opposite to what Dory left (noisy or oscillating)",
        }
    }
}

pub fn pads(d: &mut dyn Link, mask: u32, pull: u8, settle_us: u16) -> Result<u32, Error> {
    let mut req = vec![0x03];
    req.extend(mask.to_le_bytes());
    req.push(pull);
    req.extend(settle_us.to_le_bytes());
    let f = d.request(&req)?;
    if f.len() < 5 {
        return Err(Error::Transport(format!("short PADS reply {f:02x?}")));
    }
    Ok(u32::from_le_bytes([f[1], f[2], f[3], f[4]]))
}

/// Each pin's state, by pull-up-release-read then pull-down-release-read
pub fn pin_states(d: &mut dyn Link, pins: &[u8]) -> Result<Vec<(u8, PinState)>, Error> {
    let mask = pins.iter().fold(0u32, |m, p| m | 1 << p);
    pads(d, mask, 1, 200)?;
    let up = pads(d, mask, 0, 200)?;
    pads(d, mask, 2, 200)?;
    let down = pads(d, mask, 0, 200)?;
    Ok(pins
        .iter()
        .map(|&p| {
            let s = match ((up >> p) & 1, (down >> p) & 1) {
                (1, 0) => PinState::Floating,
                (1, 1) => PinState::HeldHigh,
                (0, 0) => PinState::HeldLow,
                _ => PinState::Odd,
            };
            (p, s)
        })
        .collect())
}

/// Set the debug pins for the next connect (0xFF keeps one); the probe refuses while a port is connected
pub fn pinmap(d: &mut dyn Link, swclk: u8, swdio: u8, tdi: u8, tdo: u8) -> Result<(), Error> {
    let f = d.request(&[0x06, swclk, swdio, tdi, tdo])?;
    match f.get(1) {
        Some(0) => Ok(()),
        Some(2) => Err(Error::Transport("PINMAP refused by the probe's lock: it needs level full (dory lock status)".into())),
        _ => Err(Error::Transport("PINMAP refused: a debug port is connected".into())),
    }
}

pub const DEFAULT_MAP: (u8, u8, u8, u8) = (2, 3, 6, 7);

/// The probe's clk_sys (Dory INFO); SWCLK is clk_sys / (4 n) for a whole n (firmware probe.c)
pub fn clk_sys(d: &mut dyn Link) -> Result<u32, Error> {
    let f = d.request(&[0x00])?;
    if f.len() >= 15 {
        Ok(u32::from_le_bytes([f[11], f[12], f[13], f[14]]))
    } else {
        Err(Error::Transport("INFO without clk_sys: firmware older than this host".into()))
    }
}

/// The SWCLK the probe really runs for a request of `hz` (probe.c's rounding: the divider rounds up)
pub fn actual_swclk(clk_sys: u32, hz: u32) -> u32 {
    let (sys_khz, khz) = (clk_sys / 1000, (hz / 1000).max(1));
    let div = sys_khz.div_ceil(khz).div_ceil(4);
    clk_sys / (4 * div.clamp(1, 65535))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swclk_steps_on_a_150_mhz_pico_2() {
        let s = 150_000_000;
        assert_eq!(actual_swclk(s, 40_000_000), 37_500_000);
        assert_eq!(actual_swclk(s, 30_000_000), 18_750_000);
        assert_eq!(actual_swclk(s, 20_000_000), 18_750_000);
        assert_eq!(actual_swclk(s, 10_000_000), 9_375_000);
        assert_eq!(actual_swclk(s, 4_000_000), 3_750_000);
        assert_eq!(actual_swclk(s, 1_000_000), 986_842);
    }
}

/// SWD answered: its DPIDR
pub fn try_swd(dap: &mut Dap<impl Transport>, hz: u32) -> Result<u32, Error> {
    dap.swj_clock(hz)?;
    let r = adi::scan_swd(dap).map(|s| s.dpidr.raw);
    let _ = dap.disconnect();
    r
}

/// The JTAG chain's IDCODEs, empty when no TAP answered
pub fn try_jtag(dap: &mut Dap<impl Transport>, hz: u32) -> Result<Vec<Option<u32>>, Error> {
    dap.connect(Port::Jtag)?;
    dap.swj_clock(hz)?;
    dap.jtag_from_swd()?;
    let r = jtag::scan_chain(dap).map(|c| c.taps.iter().map(|t| t.idcode).collect());
    let _ = dap.disconnect();
    r
}

#[derive(Debug, Clone)]
pub struct SweepPoint {
    pub hz: u32,
    pub reads: u32,
    /// reads whose transfer failed (no ACK, WAIT past the retries, FAULT, parity)
    pub failed: u32,
    /// words that differ from the reference
    pub wrong_words: u32,
    pub first_error: Option<String>,
}

/// Read `words` words at `addr` `reads` times at `hz` through the engine; compare with `reference`
pub fn sweep_point(dap: &mut Dap<impl Transport>, d: &mut dyn Link, hz: u32, addr: u32, words: u32, reads: u32, reference: &[u32]) -> Result<SweepPoint, Error> {
    let mut p = SweepPoint { hz, reads, failed: 0, wrong_words: 0, first_error: None };
    dap.swj_clock(hz)?;
    if let Err(e) = adi::scan_swd(dap) {
        p.failed = reads;
        p.first_error = Some(format!("connect: {e}"));
        return Ok(p);
    }
    let mut s = Script::new();
    s.repeat(reads);
    engine::read_script(&mut s, 0, addr, words, false);
    s.end();
    let got = run_collect(d, &s.0)?;
    let per = words.div_ceil(256).max(1) as usize;
    for read in got.chunks(per) {
        let mut ws = vec![];
        let mut bad = None;
        for rec in read {
            match engine::block_words(rec) {
                Ok(w) => ws.extend(w),
                Err(e) => bad = Some(e.to_string()),
            }
        }
        if let Some(e) = bad {
            p.failed += 1;
            p.first_error.get_or_insert(e);
            continue;
        }
        let wrong = ws.iter().zip(reference).filter(|(a, b)| a != b).count() as u32 + (reference.len().saturating_sub(ws.len())) as u32;
        if wrong > 0 && p.first_error.is_none() {
            p.first_error = Some(format!("{wrong} word(s) differ from the reference"));
        }
        p.wrong_words += wrong;
    }
    // a transfer that stops early also stops the reads after it in that script
    p.failed += reads.saturating_sub(got.len().div_ceil(per) as u32);
    // clear sticky errors for the next point
    let _ = adi::scan_swd(dap);
    let _ = dap.disconnect();
    Ok(p)
}

/// Run a script and collect every record's data until it ends
pub fn run_collect(d: &mut dyn Link, script: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    Ok(run_collect_timed(d, script)?.0)
}

/// [`run_collect`], and how long the script ran on the probe (its Done frame's microseconds: no USB in it)
pub fn run_collect_timed(d: &mut dyn Link, script: &[u8]) -> Result<(Vec<Vec<u8>>, u32), Error> {
    let f = d.request(&[&[0x01u8][..], script].concat())?;
    if f.get(1) != Some(&0) {
        return Err(Error::Transport(format!("script refused: {f:02x?}")));
    }
    let mut out = vec![];
    engine::set_split(None);
    loop {
        let f = d.recv(Duration::from_secs(30))?;
        match engine::decode(&f) {
            Some(Event::Record { data, .. }) => out.push(data),
            Some(Event::Done { us, .. }) => {
                engine::set_split(engine::done_split(&f));
                return Ok((out, us));
            }
            None => {}
        }
    }
}

/// Set drive strength (0-3: 2, 4, 8, 12 mA), fast slew and the Schmitt trigger on Dory's SWCLK and SWDIO
pub fn padcfg(d: &mut dyn Link, pins: &[u8], drive: u8, fast: bool, schmitt: bool) -> Result<(), Error> {
    for &p in pins {
        d.request(&[0x04, p, drive, fast as u8, schmitt as u8])?;
    }
    Ok(())
}

/// The PIO's input synchroniser on `pin`: bypassed (sample now) or not (sample 2 clk_sys cycles late)
pub fn insync(d: &mut dyn Link, pin: u8, bypass: bool) -> Result<(), Error> {
    d.request(&[0x07, pin, bypass as u8])?;
    Ok(())
}

/// A slow reference read of `words` words at `addr`
pub fn reference(dap: &mut Dap<impl Transport>, d: &mut dyn Link, addr: u32, words: u32) -> Result<Vec<u32>, Error> {
    dap.swj_clock(500_000)?;
    adi::scan_swd(dap)?;
    let mut s = Script::new();
    engine::read_script(&mut s, 0, addr, words, false);
    let recs = run_collect(d, &s.0)?;
    let _ = dap.disconnect();
    let mut w = vec![];
    for r in recs {
        w.extend(engine::block_words(&r)?);
    }
    Ok(w)
}
