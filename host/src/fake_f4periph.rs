//! The STM32F4 peripherals a bus routine drives (dulse-design docs/152 W10), for the fake benches: the DWT cycle
//! counter, the GPIO ports as the routine sees them (IDR, BSRR), USART2, I2C1 and SPI1. The routine's own bytes run
//! (host/flash/stm32f4_bus.c through fake_thumb.rs); these model the hardware under it, as RM0090 has it, so a
//! routine that leaves a step out (an ADDR not cleared, a NACK not sent, a clock not on) gets nothing back.
//!
//! What's wired on the f4-bus bench (fake_gpio.rs's [`BusBoard`](crate::fake_gpio::BusBoard)): the I2C device on PB8
//! (SCL) and PB9 (SDA), which on the F42x is I2C1 at AF4; the SPI NOR on PA5/PA6/PA7 (SPI1 at AF5) with its CS on
//! PA4. On every F4 bench PD5 is a UART TX line into the Dory's UART0 tap, as on the owner's F407 board: USART2 at
//! AF7, or a bit-bang on the pin, decoded at the tap's baud ([`TAP_BAUD`]) from the times on DWT_CYCCNT.
//!
//! Time: one instruction is one cycle of a 16 MHz core (the fake's RCC reads 0: the HSI, no prescalers).

use crate::fake_gpio::{self, BASE};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

pub const CYCCNT: u32 = 0xE000_1004;
const DWT_CTRL: u32 = 0xE000_1000;
const DEMCR: u32 = 0xE000_EDFC;
/// The fake core's clock (the HSI)
pub const HZ: f64 = 16e6;

const USART2: u32 = 0x4000_4400;
const I2C1: u32 = 0x4000_5400;
const SPI1: u32 = 0x4001_3000;
/// Every instance a part file may name: each answers as the hardware would, but only USART2, I2C1 and SPI1 have
/// anything wired to them
const USARTS: [u32; 8] = [0x4001_1000, USART2, 0x4000_4800, 0x4000_4C00, 0x4000_5000, 0x4001_1400, 0x4000_7800, 0x4000_7C00];
const I2CS: [u32; 3] = [I2C1, 0x4000_5800, 0x4000_5C00];
const SPIS: [u32; 6] = [SPI1, 0x4000_3800, 0x4000_3C00, 0x4001_3400, 0x4001_5000, 0x4001_5400];
const GPIOA: u32 = BASE;
const GPIOB: u32 = BASE + 0x400;
const GPIOD: u32 = BASE + 0xC00;

thread_local! {
    /// The Dory tap's baud on port 0 (the TAP op sets it; 0: not set, so nothing is decoded)
    pub static TAP_BAUD: Cell<u32> = const { Cell::new(0) };
    /// Bytes the tap heard on PD5, for fake_link's FakeDory to hand out as port 0's
    pub static UART_WIRE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static STATE: RefCell<State> = RefCell::new(State::default());
}

#[derive(Default)]
struct State {
    cyc: u32,
    /// PD5's edges as (cycle, level), for the decoder
    line: Vec<(u32, bool)>,
    level: Option<bool>,
    i2c: BTreeMap<u32, I2cP>,
    spi_rx: Option<u8>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    #[default]
    Idle,
    /// START sent: the next DR write is the address
    Start,
    /// the address NACKed, or a byte did
    Nacked,
    Tx,
    Rx,
}

#[derive(Default)]
struct I2cP {
    mode: Mode,
    busy: bool,
    sb: bool,
    addr: bool,
    /// SR1 read while ADDR was set: the SR2 read that follows clears it
    addr_seen: bool,
    af: bool,
    dr: Option<u8>,
    shift: Option<u8>,
    /// STOP asked while receiving: at most one more byte comes in first (the 1-byte read sets STOP before RXNE)
    stop_pending: bool,
    one_more: bool,
}

/// Whether this bench's pin is on `af` (MODER 10, AFRx the AF)
fn on_af(mem: &BTreeMap<u32, u32>, port: u32, bit: u32, af: u32) -> bool {
    let r = |o: u32| mem.get(&(port + o)).copied().unwrap_or(0);
    let mode = r(0x00) >> (2 * bit) & 3;
    let afr = if bit < 8 { r(0x20) >> (4 * bit) } else { r(0x24) >> (4 * (bit - 8)) } & 0xF;
    mode == 2 && afr == af
}

fn counting(mem: &BTreeMap<u32, u32>) -> bool {
    mem.get(&DEMCR).copied().unwrap_or(0) & (1 << 24) != 0 && mem.get(&DWT_CTRL).copied().unwrap_or(0) & 1 != 0
}

/// One instruction of a routine
pub fn tick(mem: &BTreeMap<u32, u32>) {
    if counting(mem) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.cyc = s.cyc.wrapping_add(1);
        });
    }
}

fn reg(mem: &BTreeMap<u32, u32>, a: u32) -> u32 {
    mem.get(&a).copied().unwrap_or(0)
}

/// A word the routine reads, when it's one of these; None for the rest (RAM and so on)
pub fn read(mem: &mut BTreeMap<u32, u32>, a: u32) -> Option<u32> {
    if a == CYCCNT {
        return Some(STATE.with(|s| s.borrow().cyc));
    }
    if let Some(port) = fake_gpio::idr_port(a) {
        return Some(fake_gpio::idr(mem, port));
    }
    let at = |list: &[u32]| list.iter().find(|&&b| (b..b + 0x400).contains(&a)).map(|&b| (b, a - b));
    // USARTx_SR: TXE and TC, as a transmitter with nothing queued always is (bytes go out as written)
    if let Some((_, 0)) = at(&USARTS) {
        return Some(0xC0);
    }
    if let Some((b, off)) = at(&I2CS) {
        return STATE.with(|s| {
            let mut s = s.borrow_mut();
            let p = s.i2c.entry(b).or_default();
            match off {
                0x14 => Some(i2c_sr1(p, mem, b)),
                0x18 => {
                    if p.addr && p.addr_seen {
                        p.addr = false;
                        p.addr_seen = false;
                    }
                    Some((p.busy as u32) << 1 | (p.mode != Mode::Idle) as u32)
                }
                0x10 => {
                    let v = p.dr.take().unwrap_or(0);
                    p.dr = p.shift.take();
                    Some(v as u32)
                }
                _ => None,
            }
        });
    }
    match at(&SPIS) {
        // SPIx_SR: TXE, RXNE when a byte came back
        Some((_, 0x08)) => Some(STATE.with(|s| 2 | s.borrow().spi_rx.is_some() as u32)),
        Some((_, 0x0C)) => Some(STATE.with(|s| s.borrow_mut().spi_rx.take().unwrap_or(0) as u32)),
        _ => None,
    }
}

/// A word the routine writes: true when it's handled here (the rest go to RAM as plain words)
pub fn write(mem: &mut BTreeMap<u32, u32>, a: u32, v: u32) -> bool {
    // a port's BSRR: set and reset its ODR bits
    if (BASE..BASE + 11 * 0x400).contains(&a) && a % 0x400 == 0x18 {
        let odr = a - 0x18 + 0x14;
        let o = reg(mem, odr);
        mem.insert(odr, (o | (v & 0xFFFF)) & !(v >> 16));
        after_gpio(mem);
        return true;
    }
    if (BASE..BASE + 11 * 0x400).contains(&a) {
        mem.insert(a, v);
        after_gpio(mem);
        return true;
    }
    let at = |list: &[u32]| list.iter().find(|&&b| (b..b + 0x400).contains(&a)).map(|&b| (b, a - b));
    if let Some((b, 0x04)) = at(&USARTS) {
        let cr1 = reg(mem, b + 0x0C);
        let brr = reg(mem, b + 0x08);
        // USART2 with UE and TE, its clock on (RCC_APB1ENR bit 17), and PD5 on AF7: then it's on the wire
        if b == USART2 && cr1 & (1 << 13) != 0 && cr1 & (1 << 3) != 0 && brr >= 16 && reg(mem, 0x4002_3840) & (1 << 17) != 0 && on_af(mem, GPIOD, 5, 7) {
            hear(HZ / brr as f64, v as u8);
        }
        return true;
    }
    if let Some((b, off)) = at(&I2CS) {
        return STATE.with(|s| {
            let mut s = s.borrow_mut();
            let p = s.i2c.entry(b).or_default();
            match off {
                0x00 => {
                    mem.insert(a, v);
                    i2c_cr1(p, mem, b, v);
                    true
                }
                0x10 => {
                    i2c_dr(p, mem, b, v as u8);
                    true
                }
                0x14 => {
                    // rc_w0: AF, ARLO, BERR cleared by writing 0
                    if v & (1 << 10) == 0 {
                        p.af = false;
                    }
                    true
                }
                _ => false,
            }
        });
    }
    match at(&SPIS) {
        Some((b, 0x0C)) => {
            let cr1 = reg(mem, b);
            let wired = b == SPI1 && cr1 & (1 << 6) != 0 && cr1 & (1 << 2) != 0 && reg(mem, 0x4002_3844) & (1 << 12) != 0 && [5, 6, 7].iter().all(|&k| on_af(mem, GPIOA, k, 5));
            let rx = if wired { spi_byte(mem, v as u8) } else { 0 };
            STATE.with(|s| s.borrow_mut().spi_rx = Some(rx));
            true
        }
        _ => false,
    }
}

/// After a GPIO write: the bus board sees the pins, and PD5's level is noted for the UART decoder
fn after_gpio(mem: &BTreeMap<u32, u32>) {
    fake_gpio::bus_step(mem);
    let level = match fake_gpio::pin(mem, GPIOD, 5) {
        (Some(l), _) => Some(l),
        _ => None,
    };
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if level != s.level {
            s.level = level;
            if let Some(l) = level {
                let c = s.cyc;
                s.line.push((c, l));
            }
        }
    });
}

/// A byte the tap hears, sent at `baud`: at the tap's own baud (within 3%) it's the byte, off it a framing mess
fn hear(baud: f64, b: u8) {
    let tap = TAP_BAUD.with(|t| t.get());
    if tap == 0 {
        return;
    }
    let byte = if (baud / tap as f64 - 1.0).abs() < 0.03 { b } else { 0xFF ^ b.rotate_left(3) };
    UART_WIRE.with(|w| w.borrow_mut().push(byte));
}

/// When a routine returns: PD5's edges decoded as 8N1 at the tap's baud, into the tap
pub fn routine_done() {
    let tap = TAP_BAUD.with(|t| t.get());
    let line = STATE.with(|s| std::mem::take(&mut s.borrow_mut().line));
    if tap == 0 || line.is_empty() {
        return;
    }
    let bit = HZ / tap as f64;
    let at = |t: f64| -> bool {
        let mut l = true;
        for &(c, v) in &line {
            if (c as f64) <= t {
                l = v;
            } else {
                break;
            }
        }
        l
    };
    let mut k = 0;
    while k < line.len() {
        let (c, v) = line[k];
        k += 1;
        if v {
            continue;
        }
        // a start bit's falling edge: the bits' middles from it
        let t0 = c as f64;
        if at(t0 + 0.5 * bit) {
            continue;
        }
        let mut b = 0u8;
        for n in 0..8 {
            if at(t0 + (1.5 + n as f64) * bit) {
                b |= 1 << n;
            }
        }
        UART_WIRE.with(|w| w.borrow_mut().push(b));
        // on to the edges after the stop bit's middle
        let end = t0 + 9.5 * bit;
        while k < line.len() && (line[k].0 as f64) < end {
            k += 1;
        }
    }
}

// ------------------------------------------------------------------ I2C1 (RM0090 §27.3.3, §27.6)

/// The device, when it's wired: PB8 and PB9 on AF4, I2C1's clock on
fn i2c_wired(mem: &BTreeMap<u32, u32>, base: u32) -> bool {
    base == I2C1 && reg(mem, 0x4002_3840) & (1 << 21) != 0 && on_af(mem, GPIOB, 8, 4) && on_af(mem, GPIOB, 9, 4) && reg(mem, I2C1) & 1 != 0
}

/// One step of the wire: SCL, the master's SDA; SDA as it is (the device may hold it low)
fn line(scl: bool, sda: bool) -> bool {
    fake_gpio::BUS.with(|b| {
        let mut b = b.borrow_mut();
        match b.as_mut() {
            Some(bb) => {
                let w = sda && !bb.i2c.pulls_low;
                bb.i2c.step(scl, w);
                sda && !bb.i2c.pulls_low
            }
            None => sda,
        }
    })
}

fn wire_start() {
    line(false, true);
    line(true, true);
    line(true, false);
    line(false, false);
}

fn wire_stop() {
    line(false, false);
    line(true, false);
    line(true, true);
}

/// A byte out: ACKed?
fn wire_write(b: u8) -> bool {
    for k in (0..8).rev() {
        let v = b >> k & 1 == 1;
        line(false, v);
        line(true, v);
        line(false, v);
    }
    line(false, true);
    let ack = !line(true, true);
    line(false, true);
    ack
}

/// A byte in, then the master's ACK (true) or NACK
fn wire_read(ack: bool) -> u8 {
    let mut v = 0u8;
    for _ in 0..8 {
        line(false, true);
        v = v << 1 | line(true, true) as u8;
        line(false, true);
    }
    line(false, !ack);
    line(true, !ack);
    line(false, !ack);
    line(false, true);
    v
}

fn i2c_cr1(p: &mut I2cP, mem: &mut BTreeMap<u32, u32>, base: u32, v: u32) {
    if v & (1 << 8) != 0 {
        // START (or a repeated one): the wire's only if the device is wired, the flags either way
        if i2c_wired(mem, base) {
            wire_start();
        }
        p.sb = true;
        p.busy = true;
        p.mode = Mode::Start;
        p.af = false;
        p.dr = None;
        p.shift = None;
        p.stop_pending = false;
        mem.insert(base, v & !(1 << 8));
    }
    if v & (1 << 9) != 0 {
        if p.mode == Mode::Rx && p.dr.is_none() && p.shift.is_none() && !p.stop_pending {
            // the 1-byte read: one more byte comes in (NACKed), then the STOP
            p.stop_pending = true;
            p.one_more = true;
            return;
        }
        if i2c_wired(mem, base) {
            wire_stop();
        }
        p.mode = Mode::Idle;
        p.busy = false;
        p.stop_pending = false;
        let c = reg(mem, base);
        mem.insert(base, c & !(1 << 9));
    }
}

fn i2c_dr(p: &mut I2cP, mem: &BTreeMap<u32, u32>, base: u32, b: u8) {
    match p.mode {
        Mode::Start if p.sb => {
            p.sb = false;
            let ack = i2c_wired(mem, base) && wire_write(b);
            if ack {
                p.addr = true;
                p.mode = if b & 1 == 1 { Mode::Rx } else { Mode::Tx };
            } else {
                p.af = true;
                p.mode = Mode::Nacked;
            }
        }
        Mode::Tx if !p.addr && !wire_write(b) => {
            p.af = true;
            p.mode = Mode::Nacked;
        }
        _ => {}
    }
}

/// SR1, with a receive's bytes coming in as they're waited for: the DR first (ACKed if ACK, or if POS, as the
/// 2-byte read has it), then the shift register (ACKed if ACK)
fn i2c_sr1(p: &mut I2cP, mem: &mut BTreeMap<u32, u32>, base: u32) -> u32 {
    let cr1 = reg(mem, base);
    let (ack, pos) = (cr1 & (1 << 10) != 0, cr1 & (1 << 11) != 0);
    if p.mode == Mode::Rx && !p.addr {
        let can = |p: &I2cP| !p.stop_pending || p.one_more;
        if p.dr.is_none() && can(p) {
            let last = p.stop_pending;
            p.dr = Some(wire_read(!last && (ack || pos)));
            if last {
                p.one_more = false;
                wire_stop();
                p.mode = Mode::Idle;
                p.busy = false;
                mem.insert(base, cr1 & !(1 << 9));
            }
        } else if p.dr.is_some() && p.shift.is_none() && !p.stop_pending {
            p.shift = Some(wire_read(ack));
        }
    }
    if p.addr {
        p.addr_seen = true;
    }
    let tx = p.mode == Mode::Tx && !p.addr;
    (p.sb as u32) | (p.addr as u32) << 1 | ((tx || p.dr.is_some() && p.shift.is_some()) as u32) << 2 | (p.dr.is_some() as u32) << 6 | (tx as u32) << 7 | (p.af as u32) << 10
}

// ------------------------------------------------------------------ SPI1 (RM0090 §28.3.5)

/// One byte through the NOR, mode 0, MSB first; CS is PA4 as the GPIO has it
fn spi_byte(mem: &BTreeMap<u32, u32>, out: u8) -> u8 {
    let cs = match fake_gpio::pin(mem, GPIOA, 4) {
        (Some(l), _) => l,
        _ => true,
    };
    fake_gpio::BUS.with(|b| {
        let mut b = b.borrow_mut();
        let Some(bb) = b.as_mut() else { return 0xFF };
        let mut v = 0u8;
        for k in (0..8).rev() {
            let m = out >> k & 1 == 1;
            bb.nor.pins(cs, false, m);
            bb.nor.pins(cs, true, m);
            v = v << 1 | bb.nor.miso.unwrap_or(true) as u8;
        }
        bb.nor.pins(cs, false, false);
        v
    })
}

/// A fresh start for a test (this thread's)
pub fn reset() {
    STATE.with(|s| *s.borrow_mut() = State::default());
    UART_WIRE.with(|w| w.borrow_mut().clear());
}
