//! The cell map learned from the part itself (docs/142 §142.6 step 2): the core drives one pin
//! (through SWD, a write to the port's output register), SAMPLE runs with the pin low, high and
//! low again, and the cells that followed both ways are that pin's. Then the learned map is
//! checked against the BSDL's.
//!
//! In SAMPLE a pin's output cell usually captures what the core drives too, so a pin's learned
//! cells are its input cell and often its output cell. Both count as the pin's own. A learned cell
//! that the BSDL gives to another pin is a disagreement.
//!
//! The core must run while it drives, so the compliance pattern (NRST low on the STM32F4) must not
//! be held while learning.

use super::bsdl::Bsdl;
use super::{BsError, BsTap};
use crate::dap::{Dap, Transport};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Learned {
    pub pin: String,
    /// Cells that went 0, 1, 0 with the pin.
    pub followed: Vec<usize>,
    /// Cells that went 1, 0, 1 (an inverting cell, or a pin wired to an inverter).
    pub inverted: Vec<usize>,
}

/// Learns one pin. `drive(dap, level)` makes the core drive the pin at `level`; it is called with
/// false, true, false, true, false, true, false. Seven samples, so a cell on a free-running clock (the
/// NUCLEO-F429ZI's PA1 carries the Ethernet PHY's reference clock) fits the pattern by chance 1 time in 128,
/// not 1 in 8 as with three.
pub fn learn_pin<T, F>(tap: &mut BsTap, dap: &mut Dap<T>, pin: &str, mut drive: F) -> Result<Learned, BsError>
where
    T: Transport,
    F: FnMut(&mut Dap<T>, bool) -> Result<(), BsError>,
{
    const LEVELS: [bool; 7] = [false, true, false, true, false, true, false];
    let mut s = vec![];
    for level in LEVELS {
        drive(dap, level)?;
        // the drive may have gone through another TAP on the chain (the core's JTAG-DP, on the bench)
        tap.forget();
        s.push(tap.sample(dap)?.cells);
    }
    let n = s[0].len();
    let followed = (0..n).filter(|&c| LEVELS.iter().zip(&s).all(|(l, smp)| smp[c] == *l)).collect();
    let inverted = (0..n).filter(|&c| LEVELS.iter().zip(&s).all(|(l, smp)| smp[c] != *l)).collect();
    Ok(Learned { pin: pin.to_string(), followed, inverted })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Verdict {
    /// The BSDL's input cell followed, and nothing that belongs to another pin did.
    Agrees,
    /// The BSDL's input cell didn't follow, or cells of other pins did.
    Disagrees,
    /// Nothing followed (the core couldn't drive the pin, or it isn't bonded out).
    NotSeen,
    /// Cells followed, but the BSDL has no input cell for this pin.
    NotInBsdl,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub pin: String,
    pub bsdl_input: Option<usize>,
    pub learned: Vec<usize>,
    /// Learned cells the BSDL gives to something else: (cell, its port, None for a control or
    /// internal cell).
    pub foreign: Vec<(usize, Option<String>)>,
    pub verdict: Verdict,
}

fn own_cells(b: &Bsdl, pin: &str) -> Vec<usize> {
    let mut v = vec![];
    for c in &b.cells {
        if c.port.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(pin)) {
            v.push(c.num);
            if let Some(r) = c.control {
                v.push(r.cell);
            }
        }
    }
    v
}

/// Checks learned pins against the BSDL.
pub fn compare(b: &Bsdl, learned: &[Learned]) -> Vec<Check> {
    learned
        .iter()
        .map(|l| {
            let own = own_cells(b, &l.pin);
            let input = b.pin(&l.pin).input;
            let all: Vec<usize> = l.followed.iter().chain(&l.inverted).copied().collect();
            let foreign: Vec<(usize, Option<String>)> = all
                .iter()
                .filter(|c| !own.contains(c))
                .map(|&c| (c, b.cells.get(c).and_then(|x| x.port.clone())))
                .collect();
            let verdict = if all.is_empty() {
                Verdict::NotSeen
            } else if input.is_none() {
                Verdict::NotInBsdl
            } else if l.followed.contains(&input.unwrap()) && foreign.is_empty() {
                Verdict::Agrees
            } else {
                Verdict::Disagrees
            };
            Check { pin: l.pin.clone(), bsdl_input: input, learned: all, foreign, verdict }
        })
        .collect()
}
