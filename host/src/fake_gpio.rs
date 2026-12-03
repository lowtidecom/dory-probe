//! STM32-style GPIO ports for the fake benches (docs/152 W8's tests): GPIOx_IDR read from MODER, PUPDR and ODR the
//! way RM0090 §8.3 has it. An output reads its ODR bit, an input with a pull reads the pull, an input with no pull
//! reads [`FLOATS_TO`] unless the board drives it ([`BOARD`]), and an alternate function or analog pin reads 0. Ports
//! A-K at 0x40020000 + 0x400 each, as on the STM32F4.
//!
//! The `bs-t8` bench also hands the core's drives and pulls to the boundary-scan device ([`link_t8`]), so a pin the
//! core sets is what SAMPLE sees, and the pins tests in tests/cli.rs (P0 = GPIOA 9, P1 = GPIOA 10) mean something.

use std::collections::BTreeMap;

pub const BASE: u32 = 0x4002_0000;
pub const PORTS: u32 = 11;
const MODER: u32 = 0x00;
const PUPDR: u32 = 0x0C;
const IDR: u32 = 0x10;
const ODR: u32 = 0x14;

/// What a pin with no pull and nothing driving it reads
pub const FLOATS_TO: bool = false;

thread_local! {
    /// Pins the board drives, as (port base, bit) -> level: an input reads this
    pub static BOARD: std::cell::RefCell<BTreeMap<(u32, u8), bool>> = const { std::cell::RefCell::new(BTreeMap::new()) };
}

/// The port an IDR address belongs to
pub fn idr_port(addr: u32) -> Option<u32> {
    let off = addr.checked_sub(BASE)?;
    (off / 0x400 < PORTS && off % 0x400 == IDR).then(|| addr - IDR)
}

/// A pin's state from the registers: (what the core drives it to, its pull)
pub fn pin(mem: &BTreeMap<u32, u32>, port: u32, bit: u8) -> (Option<bool>, Option<bool>) {
    let r = |o: u32| mem.get(&(port + o)).copied().unwrap_or(0);
    let f2 = |v: u32| (v >> (2 * bit as u32)) & 3;
    match f2(r(MODER)) {
        1 => (Some(r(ODR) >> bit & 1 == 1), None),
        0 => (
            None,
            match f2(r(PUPDR)) {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            },
        ),
        _ => (None, None),
    }
}

/// GPIOx_IDR as the pins are now
pub fn idr(mem: &BTreeMap<u32, u32>, port: u32) -> u32 {
    let mode = mem.get(&(port + MODER)).copied().unwrap_or(0);
    (0..16u8).fold(0, |w, b| {
        let level = match pin(mem, port, b) {
            (Some(l), _) => l,
            (None, pull) if (mode >> (2 * b as u32)) & 3 == 0 => BOARD.with(|m| m.borrow().get(&(port, b)).copied()).or(pull).unwrap_or(FLOATS_TO),
            _ => false,
        };
        if level {
            w | 1 << b
        } else {
            w
        }
    })
}

/// The T8 test part's P0 and P1 are GPIOA 9 and 10 (tests/cli.rs's t8-pins.json): what the core drives goes to the
/// boundary-scan device as its core's drive, and an input's pull as the pin's float level
pub fn link_t8(mem: &BTreeMap<u32, u32>, dev: &mut crate::fake_bs::FakeBsDevice) {
    for (name, bit) in [("P0", 9u8), ("P1", 10u8)] {
        let (drive, pull) = pin(mem, BASE, bit);
        match pull {
            Some(p) => {
                dev.pulls.insert(name.to_string(), p);
            }
            None => {
                dev.pulls.insert(name.to_string(), FLOATS_TO);
            }
        }
        if dev.core_drive.get(name).copied() != drive {
            dev.core_set(name, drive);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idr_follows_the_mode_pull_and_output() {
        let mut m = BTreeMap::new();
        // PA0 output high, PA1 input pulled up, PA2 input pulled down, PA3 input no pull, PA4 alternate function
        m.insert(BASE + MODER, 0b10_00_00_00_01);
        m.insert(BASE + PUPDR, 0b00_00_10_01_00);
        m.insert(BASE + ODR, 0b1);
        assert_eq!(idr(&m, BASE) & 0x1F, 0b00011);
        BOARD.with(|b| b.borrow_mut().insert((BASE, 3), true));
        assert_eq!(idr(&m, BASE) & 0x1F, 0b01011);
        BOARD.with(|b| b.borrow_mut().clear());
        assert_eq!(idr_port(BASE + 0x410), Some(BASE + 0x400));
        assert_eq!(idr_port(BASE + 0x414), None);
    }
}
