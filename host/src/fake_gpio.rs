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
const OTYPER: u32 = 0x04;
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
    let high = r(ODR) >> bit & 1 == 1;
    // an open-drain output (OTYPER 1) set high is let go: its pull, or whatever else drives it
    let let_go = f2(r(MODER)) == 1 && r(OTYPER) >> bit & 1 == 1 && high;
    match f2(r(MODER)) {
        1 if !let_go => (Some(high), None),
        0 | 1 => (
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
            (None, pull) if (mode >> (2 * b as u32)) & 3 <= 1 => BOARD.with(|m| m.borrow().get(&(port, b)).copied()).or(pull).unwrap_or(FLOATS_TO),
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

// ------------------------------------------------------------------ the f4-bus bench's devices (docs/152 W9)

/// A made-up I2C device for the tests, BMP280-like: address 0x76, 256 registers, register 0xD0 (the ID) reads 0x58.
/// A write's first byte sets the register pointer, later bytes write registers; reads go on from the pointer. No
/// clock stretching.
#[derive(Debug, Clone)]
pub struct FakeI2c {
    pub addr: u8,
    pub regs: [u8; 256],
    ptr: u8,
    st: I2cState,
    scl: bool,
    sda: bool,
    /// the device holds SDA low now
    pub pulls_low: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum I2cState {
    Idle,
    /// receiving: bits so far, the byte, whether it's the address byte, whether the pointer is set
    Rx { bits: u8, acc: u8, first: bool, have_ptr: bool },
    /// holding the ACK, then reading (true) or receiving
    Ack { read: bool, have_ptr: bool },
    /// sending: the byte, the bit being sent
    Tx { byte: u8, bit: u8 },
    /// the master's ACK bit; its level when SCL rose
    AckIn(bool),
}

impl FakeI2c {
    pub fn new(addr: u8) -> FakeI2c {
        let mut regs = [0u8; 256];
        regs[0xD0] = 0x58;
        FakeI2c { addr, regs, ptr: 0, st: I2cState::Idle, scl: true, sda: true, pulls_low: false }
    }

    fn put_bit(&mut self, byte: u8, bit: u8) {
        self.pulls_low = byte >> (7 - bit) & 1 == 0;
    }

    /// The bus's levels now (SDA as the wire is: the master's and this device's together); edges against the last call
    pub fn step(&mut self, scl: bool, sda: bool) {
        use I2cState::*;
        let (ps, pd) = (self.scl, self.sda);
        self.scl = scl;
        self.sda = sda;
        if ps && scl && pd && !sda && !self.pulls_low {
            self.st = Rx { bits: 0, acc: 0, first: true, have_ptr: false };
            return;
        }
        if ps && scl && !pd && sda {
            self.st = Idle;
            self.pulls_low = false;
            return;
        }
        let rise = !ps && scl;
        let fall = ps && !scl;
        match self.st {
            Rx { bits, acc, first, have_ptr } if rise => self.st = Rx { bits: bits + 1, acc: acc << 1 | sda as u8, first, have_ptr },
            Rx { bits: 8, acc, first, have_ptr } if fall => {
                if first {
                    if acc >> 1 == self.addr {
                        self.pulls_low = true;
                        self.st = Ack { read: acc & 1 == 1, have_ptr: false };
                    } else {
                        self.st = Idle;
                    }
                } else {
                    if have_ptr {
                        self.regs[self.ptr as usize] = acc;
                        self.ptr = self.ptr.wrapping_add(1);
                    } else {
                        self.ptr = acc;
                    }
                    self.pulls_low = true;
                    self.st = Ack { read: false, have_ptr: true };
                }
            }
            Ack { read, have_ptr } if fall => {
                self.pulls_low = false;
                if read {
                    let b = self.regs[self.ptr as usize];
                    self.put_bit(b, 0);
                    self.st = Tx { byte: b, bit: 0 };
                } else {
                    self.st = Rx { bits: 0, acc: 0, first: false, have_ptr };
                }
            }
            Tx { byte, bit } if fall => {
                if bit == 7 {
                    self.pulls_low = false;
                    self.st = AckIn(true);
                } else {
                    self.put_bit(byte, bit + 1);
                    self.st = Tx { byte, bit: bit + 1 };
                }
            }
            AckIn(_) if rise => self.st = AckIn(sda),
            AckIn(nack) if fall => {
                self.ptr = self.ptr.wrapping_add(1);
                if nack {
                    self.st = Idle;
                } else {
                    let b = self.regs[self.ptr as usize];
                    self.put_bit(b, 0);
                    self.st = Tx { byte: b, bit: 0 };
                }
            }
            _ => {}
        }
    }
}

/// What the f4-bus bench has on its pins: the I2C device on PB8 (SCL) and PB9 (SDA), with board pull-ups; a SPI NOR
/// (JEDEC EF 40 18, 16 MB) on PA4 CS, PA5 SCK, PA6 MISO, PA7 MOSI
pub struct BusBoard {
    pub i2c: FakeI2c,
    pub nor: crate::fake_bs::FakeSpiNor,
}

thread_local! {
    pub static BUS: std::cell::RefCell<Option<BusBoard>> = const { std::cell::RefCell::new(None) };
}

const GPIOB: u32 = BASE + 0x400;

/// A pin's level on the wire: the core's drive, else what the board drives ([`BOARD`]), else its pull, else
/// `idle` (a board pull-up, or nothing)
fn wire(mem: &BTreeMap<u32, u32>, port: u32, bit: u8, idle: bool) -> bool {
    match pin(mem, port, bit) {
        (Some(l), _) => l,
        (None, pull) => BOARD.with(|b| b.borrow().get(&(port, bit)).copied()).or(pull).unwrap_or(idle),
    }
}

/// After each core write on the f4-bus bench: the devices see the pins, and what they drive goes on [`BOARD`]
pub fn bus_step(mem: &BTreeMap<u32, u32>) {
    BUS.with(|b| {
        let mut b = b.borrow_mut();
        let Some(bb) = b.as_mut() else { return };
        // I2C: open drain with board pull-ups, so SDA is low if either side pulls it
        let scl = match pin(mem, GPIOB, 8) {
            (Some(l), _) => l,
            _ => true,
        };
        let master_sda = match pin(mem, GPIOB, 9) {
            (Some(l), _) => l,
            _ => true,
        };
        bb.i2c.step(scl, master_sda && !bb.i2c.pulls_low);
        BOARD.with(|m| {
            let mut m = m.borrow_mut();
            if bb.i2c.pulls_low {
                m.insert((GPIOB, 9), false);
            } else {
                m.remove(&(GPIOB, 9));
            }
        });
        // SPI NOR
        let (cs, sck, mosi) = (wire(mem, BASE, 4, true), wire(mem, BASE, 5, false), wire(mem, BASE, 7, false));
        bb.nor.pins(cs, sck, mosi);
        BOARD.with(|m| {
            let mut m = m.borrow_mut();
            match bb.nor.miso {
                Some(l) => m.insert((BASE, 6), l),
                None => m.remove(&(BASE, 6)),
            };
        });
    });
}

/// The f4-bus bench's devices, fresh (this thread's)
pub fn install_bus() {
    BOARD.with(|b| b.borrow_mut().clear());
    BUS.with(|b| *b.borrow_mut() = Some(BusBoard { i2c: FakeI2c::new(0x76), nor: crate::fake_bs::FakeSpiNor::new([0xEF, 0x40, 0x18], 1 << 24) }));
}
