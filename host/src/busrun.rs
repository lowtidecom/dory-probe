//! `dory bus` on the target's own core (dulse-design docs/152 W10): a routine in its RAM moves the bytes, on the
//! chip's own USART, I2C or SPI when the pins have an AF for one, else as a bit-bang timed on the DWT cycle counter.
//! The routine is host/flash/stm32f4_bus.c (the part file's `[bus] routine`); this side does the rest:
//!
//! 1. The clocks from RCC ([`clocks`]): SYSCLK from HSI, HSE or the PLL, then the AHB and APB prescalers. The HSE's
//!    frequency is the board's, so it comes from `--hse-hz` (docs/152 Q10).
//! 2. The peripheral ([`pick`]): one instance with every signal the bus needs on the pins given, else the bit-bang.
//! 3. The rate ([`uart_rate`], [`i2c_rate`], [`spi_rate`], [`bang_cycles`]) from that peripheral's clock, and what
//!    the dividers really give.
//! 4. A plan ([`Plan`]): which registers are saved before anything (RCC enables, DBGMCU, DEMCR, DWT_CTRL), which
//!    after the clocks are on (the ports' and the peripheral's own registers, so they read as they are), what's
//!    written for the run, and the put-back order.
//! 5. The run ([`run`]): the core's registers saved (r0-r12, SP, LR, PC, xPSR, MSP, PSP, CONTROL/PRIMASK), the RAM
//!    the routine uses read out, the plan's writes, PRIMASK set, the routine and its job loaded, run to the BKPT,
//!    the job read back; then everything put back whatever happened, the RAM and the core's registers last.
//!
//! The caller halts the core first and resumes it after, as it found it.

use crate::clock::Instant;
use crate::cortexm::*;
use crate::dap::{Dap, Error, Transport};
use crate::flm::Routine;
use crate::link::Link;
use crate::parts::{BusKind, BusSection, Op, Periph};
use std::time::Duration;

/// The job block's header, words (host/flash/stm32f4_bus.c `struct job`); the bytes follow it
pub const JOB_WORDS: u32 = 20;
const STACK: u32 = 0x400;
/// DWT_CYCCNT
pub const CYCCNT: u32 = 0xE000_1004;
/// CONTROL/FAULTMASK/BASEPRI/PRIMASK through DCRSR (ARM DDI 0403E C1.6.3)
pub const REG_SPECIAL: u16 = 0x14;
const REG_MSP: u16 = 0x11;
const REG_PSP: u16 = 0x12;
/// MPU_CTRL (ARM DDI 0403E B3.5.6): RAZ/WI where there's no MPU
pub const MPU_CTRL: u32 = 0xE000_ED94;
/// DEMCR's fault vector catches (§C1.6.5): VC_HARDERR, INTERR, BUSERR, STATERR, CHKERR, NOCPERR, MMERR
pub const VC_FAULTS: u32 = 0x7F0;

/// The routine's statuses (ST_* in the C)
pub fn status_words(st: u32) -> &'static str {
    match st {
        0 => "done",
        1 => "a wait ran out",
        2 => "no ACK to the address",
        3 => "a data byte was NACKed",
        4 => "the bus was busy (SDA or SCL held low)",
        5 => "arbitration lost (another master, or a line held)",
        6 => "a bus error (a misplaced START or STOP)",
        _ => "an unknown status",
    }
}

/// Which wait ran out (W_* in the C)
pub fn where_words(w: u32) -> &'static str {
    match w {
        1 => "TXE",
        2 => "TC",
        3 => "SB (the START)",
        4 => "ADDR",
        5 => "BTF",
        6 => "RXNE",
        7 => "the STOP",
        8 => "BUSY to clear",
        9 => "SCL to come up (held low, or stretched too long)",
        10 => "BSY to clear",
        _ => "?",
    }
}

// ------------------------------------------------------------------ clocks

#[derive(Debug, Clone, PartialEq)]
pub struct Clocks {
    pub sysclk: u32,
    pub hclk: u32,
    pub pclk1: u32,
    pub pclk2: u32,
    /// where SYSCLK comes from, in words
    pub source: String,
}

impl Clocks {
    pub fn pclk(&self, apb: &str) -> u32 {
        if apb == "apb2" {
            self.pclk2
        } else {
            self.pclk1
        }
    }
}

fn mhz(hz: u32) -> String {
    let m = hz as f64 / 1e6;
    if (m - m.round()).abs() < 1e-6 {
        format!("{} MHz", m.round())
    } else {
        format!("{m:.3} MHz")
    }
}

/// An STM32F4's clocks from RCC_CFGR and RCC_PLLCFGR (RM0090 §6.3.2-6.3.3, §7.3.2-7.3.3): SWS picks HSI, HSE or the
/// PLL (PLLSRC, /M, xN, /P); HPRE, PPRE1 and PPRE2 divide from there. `hse`: the crystal, which RCC doesn't say.
pub fn clocks(cfgr: u32, pllcfgr: u32, hsi: u32, hse: Option<u32>) -> Result<Clocks, String> {
    let need_hse = |what: &str| format!("{what}, and the HSE crystal's frequency is the board's, not something RCC says: pass --hse-hz HZ (the crystal on the board, e.g. 8000000)");
    let (sys, source) = match (cfgr >> 2) & 3 {
        0 => (hsi as u64, format!("HSI {}", mhz(hsi))),
        1 => {
            let h = hse.ok_or_else(|| need_hse("the core runs from the HSE (RCC_CFGR SWS 01)"))?;
            (h as u64, format!("HSE {} (--hse-hz)", mhz(h)))
        }
        2 => {
            let m = pllcfgr & 0x3F;
            let n = (pllcfgr >> 6) & 0x1FF;
            let p = ((pllcfgr >> 16) & 3) * 2 + 2;
            let from_hse = pllcfgr & (1 << 22) != 0;
            let (src, what) = if from_hse {
                let h = hse.ok_or_else(|| need_hse("the core runs from the PLL fed by the HSE (RCC_CFGR SWS 10, PLLCFGR PLLSRC 1)"))?;
                (h, format!("HSE {} (--hse-hz)", mhz(h)))
            } else {
                (hsi, format!("HSI {}", mhz(hsi)))
            };
            if m < 2 || !(50..=432).contains(&n) {
                return Err(format!("RCC_PLLCFGR {pllcfgr:#010x}: PLLM {m}, PLLN {n} aren't settings the PLL runs at (M 2-63, N 50-432), so the clock can't be worked out"));
            }
            (src as u64 * n as u64 / m as u64 / p as u64, format!("PLL from {what} /{m} x{n} /{p}"))
        }
        _ => return Err(format!("RCC_CFGR {cfgr:#010x}: SWS 11 isn't a clock source")),
    };
    let hpre = (cfgr >> 4) & 0xF;
    let ahb = if hpre < 8 { 1 } else { [2, 4, 8, 16, 64, 128, 256, 512][(hpre - 8) as usize] };
    let apb = |p: u32| if p < 4 { 1 } else { 1 << (p - 3) };
    let hclk = (sys / ahb) as u32;
    let pclk1 = hclk / apb((cfgr >> 10) & 7);
    let pclk2 = hclk / apb((cfgr >> 13) & 7);
    Ok(Clocks { sysclk: sys as u32, hclk, pclk1, pclk2, source })
}

// ------------------------------------------------------------------ pins and the peripheral

/// A GPIO pin: its port's base, the bit, the port's clock
#[derive(Debug, Clone)]
pub struct Gp {
    pub name: String,
    pub port: u32,
    pub bit: u32,
    pub enable: Op,
}

pub fn gpio_pin(bus: &BusSection, name: &str) -> Result<Gp, String> {
    let n = name.to_ascii_uppercase();
    let bad = || format!("{name}: not a GPIO pin of this part (P, the port letter, the number)");
    if n.len() < 3 || !n.starts_with('P') {
        return Err(bad());
    }
    let port = bus.ports.iter().find(|p| p.name == n[1..2]).ok_or_else(bad)?;
    let bit: u32 = n[2..].parse().map_err(|_| bad())?;
    if bit > 15 {
        return Err(bad());
    }
    Ok(Gp { name: n, port: port.base, bit, enable: port.enable })
}

/// The peripheral of `kind` with every one of `roles` (signal, pin) on its pins: it and each role's AF. `Err`:
/// why none, for the result.
pub fn pick<'a>(bus: &'a BusSection, kind: BusKind, roles: &[(&str, &str)]) -> Result<(&'a Periph, Vec<u8>), String> {
    let on = |p: &Periph, sig: &str, pin: &str| p.pins.iter().find(|q| q.signal == sig && q.pin.eq_ignore_ascii_case(pin)).map(|q| q.af);
    for p in bus.periph.iter().filter(|p| p.kind == kind) {
        let afs: Vec<Option<u8>> = roles.iter().map(|(sig, pin)| on(p, sig, pin)).collect();
        if afs.iter().all(Option::is_some) {
            return Ok((p, afs.into_iter().flatten().collect()));
        }
    }
    // why not: each pin's instances, or that it has none
    let each: Vec<String> = roles
        .iter()
        .map(|(sig, pin)| {
            let names: Vec<&str> = bus.periph.iter().filter(|p| p.kind == kind && on(p, sig, pin).is_some()).map(|p| p.name.as_str()).collect();
            if names.is_empty() {
                format!("{} has no {sig} AF", pin.to_ascii_uppercase())
            } else {
                format!("{} {sig} is on {}", pin.to_ascii_uppercase(), names.join(" or "))
            }
        })
        .collect();
    let kind_s = match kind {
        BusKind::Uart => "UART",
        BusKind::I2c => "I2C",
        BusKind::Spi => "SPI",
    };
    Err(if each.iter().any(|e| e.contains(" has no ")) { each.join(", ") } else { format!("no one {kind_s} has them all: {}", each.join(", ")) })
}

// ------------------------------------------------------------------ rates

/// The peripheral's registers for a rate: (offset, value), written in this order after its on-register is 0, the
/// last one turning it on; and the rate it really gives
#[derive(Debug, Clone, PartialEq)]
pub struct Rate {
    pub regs: Vec<(u32, u32)>,
    pub got_hz: f64,
    /// the dividers, in words
    pub words: String,
}

/// USART, 16x oversampling (RM0090 §30.6.3): BRR = fCK / baud, rounded (mantissa and fraction together)
pub fn uart_rate(pclk: u32, baud: u32) -> Result<Rate, String> {
    let brr = ((pclk as u64 + baud as u64 / 2) / baud.max(1) as u64) as u32;
    if !(16..=0xFFFF).contains(&brr) {
        return Err(format!("{baud} baud from a {} clock: BRR {brr} is out of range (16-65535)", mhz(pclk)));
    }
    let got = pclk as f64 / brr as f64;
    // CR1: UE, TE
    Ok(Rate { regs: vec![(0x08, brr), (0x10, 0), (0x14, 0), (0x0C, (1 << 13) | (1 << 3))], got_hz: got, words: format!("BRR {brr:#x}") })
}

/// I2C (RM0090 §27.6.2, 27.6.8, 27.6.9): CR2 FREQ the APB1 clock in MHz; standard mode to 100 kHz (CCR =
/// fPCLK / 2f), fast mode to 400 kHz (F/S, duty 2:1, CCR = fPCLK / 3f); TRISE 1000 ns or 300 ns of clocks, plus one
pub fn i2c_rate(pclk1: u32, hz: u32) -> Result<Rate, String> {
    let freq = pclk1 / 1_000_000;
    if !(2..=50).contains(&freq) {
        return Err(format!("the I2C needs its APB1 clock at 2-50 MHz (CR2 FREQ), and it's {}", mhz(pclk1)));
    }
    if hz == 0 || hz > 400_000 {
        return Err(format!("--hz {hz}: the I2C goes to 400 kHz"));
    }
    let (ccr, got, trise, mode) = if hz <= 100_000 {
        let c = pclk1.div_ceil(2 * hz).max(4);
        (c, pclk1 as f64 / (2.0 * c as f64), freq + 1, "standard mode")
    } else {
        let c = pclk1.div_ceil(3 * hz).max(1);
        (c | (1 << 15), pclk1 as f64 / (3.0 * c as f64), freq * 300 / 1000 + 1, "fast mode")
    };
    Ok(Rate { regs: vec![(0x04, freq), (0x08, 1 << 14), (0x0C, 0), (0x1C, ccr), (0x20, trise), (0x00, 1)], got_hz: got, words: format!("{mode}, CR2 FREQ {freq}, CCR {:#x}, TRISE {trise} (a ceiling: the board's rise time slows it)", ccr) })
}

/// SPI master, mode 0, 8 bits, software NSS (RM0090 §28.5.1): fPCLK / 2^(BR+1), the fastest at or under `hz`
pub fn spi_rate(pclk: u32, hz: u32) -> Result<Rate, String> {
    let br = (0..8u32).find(|b| pclk >> (b + 1) <= hz).ok_or_else(|| format!("--hz {hz}: the slowest the SPI goes from a {} clock is {} Hz (/256)", mhz(pclk), pclk / 256))?;
    let got = (pclk >> (br + 1)) as f64;
    // CR1: MSTR, BR, SSI, SSM, SPE
    let cr1 = (1 << 2) | (br << 3) | (1 << 8) | (1 << 9) | (1 << 6);
    Ok(Rate { regs: vec![(0x04, 0), (0x00, cr1)], got_hz: got, words: format!("/{} (BR {br})", 2u32 << br) })
}

/// The bit-bang's time: a UART bit, or half an I2C/SPI clock, in core cycles
pub fn bang_cycles(hclk: u32, kind: BusKind, hz: u32) -> Result<u32, String> {
    let per = match kind {
        BusKind::Uart => hclk as f64 / hz as f64,
        _ => hclk as f64 / (2.0 * hz as f64),
    };
    // the loop between deadlines is a few tens of cycles; under that the timing is the loop's, not the counter's
    let floor = if kind == BusKind::Uart { 60.0 } else { 40.0 };
    if per < floor {
        return Err(format!("{hz} Hz is {per:.0} cycles {} at {}: too few for a bit-bang (at least {floor:.0})", if kind == BusKind::Uart { "a bit" } else { "a half clock" }, mhz(hclk)));
    }
    Ok(per.round() as u32)
}

// ------------------------------------------------------------------ the plan

/// One pin's part in the run
#[derive(Debug, Clone)]
pub enum PinUse {
    /// the peripheral's AF; open drain for I2C; `pull` the PUPDR value; `fast` OSPEEDR high
    Af { af: u8, open_drain: bool, pull: u32, fast: bool },
    /// a GPIO output at `level` (push-pull)
    Out { level: bool },
    /// open drain, let go (ODR 1), with `pull`
    OpenDrain { pull: u32 },
    /// an input with `pull`
    In { pull: u32 },
}

/// A put-back step: the saved word, or a fixed value (a peripheral's on-register to 0 first)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Back {
    Saved(u32),
    Zero(u32),
    /// a read-modify-write (the pins let go to inputs before their registers go back)
    Field(Op),
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// read before anything is written; put back last, in this order
    pub save_first: Vec<u32>,
    /// written (read-modify-write) before `save_after` is read: the clocks, DBGMCU, the DWT
    pub turn_on: Vec<Op>,
    /// read once the clocks are on (so a gated register reads as it is)
    pub save_after: Vec<u32>,
    /// the run's writes, after `save_after`: the peripheral, then the pins
    pub writes: Vec<Op>,
    /// the put-back of `save_after`'s registers, in order
    pub back_after: Vec<Back>,
}

fn whole(addr: u32, value: u32) -> Op {
    Op { addr, mask: u32::MAX, value }
}

fn field(addr: u32, bit: u32, width: u32, value: u32) -> Op {
    let m = ((1u32 << width) - 1) << (bit * width);
    Op { addr, mask: m, value: (value << (bit * width)) & m }
}

impl Plan {
    /// The plan for a run on `pins` (each with its use), with `periph` set to `rate` when it's the peripheral
    pub fn new(bus: &BusSection, pins: &[(Gp, PinUse)], periph: Option<(&Periph, &Rate)>) -> Plan {
        let mut p = Plan::default();
        let g = &bus.gpio;
        // first: DBGMCU (the IWDG frozen while halted), DEMCR's TRCENA and DWT_CTRL's CYCCNTENA, the clocks
        let mut ons: Vec<Op> = bus.setup.iter().map(|o| Op { addr: o.addr, mask: o.mask, value: o.value }).collect();
        // vector catch on the faults: a fault in the routine halts the core before the firmware's handler runs
        ons.push(Op { addr: DEMCR, mask: DEMCR_TRCENA | VC_FAULTS, value: DEMCR_TRCENA | VC_FAULTS });
        ons.push(Op { addr: DWT_CTRL, mask: 1, value: 1 });
        // the MPU off for the run: firmware that marks SRAM execute-never faults the routine's first instruction
        // (the F407 board's did, 2026-12-03: IACCVIOL at the entry)
        ons.push(Op { addr: MPU_CTRL, mask: u32::MAX, value: 0 });
        for (gp, _) in pins {
            ons.push(gp.enable);
        }
        if let Some((per, _)) = periph {
            ons.push(per.enable);
        }
        for o in &ons {
            if !p.save_first.contains(&o.addr) {
                p.save_first.push(o.addr);
            }
        }
        p.turn_on = ons;
        // after: each port's registers, the peripheral's
        let mut ports: Vec<u32> = vec![];
        for (gp, _) in pins {
            if !ports.contains(&gp.port) {
                ports.push(gp.port);
            }
        }
        // put back: the bus's pins let go to inputs first, then each port's registers with the mode last. Without the
        // let-go, the AFR (back to AF0) and ODR (back to 0) writes reached the pad before the mode did, a ~50 us low
        // on the F407's PD5 (an input as found) that Dory's tap heard as a 0x00 byte after every line (2026-12-03)
        for (gp, _) in pins {
            p.back_after.push(Back::Field(field(gp.port + g.moder, gp.bit, 2, 0)));
        }
        for &port in &ports {
            for off in [g.afr, g.afr + 4, g.otyper, g.ospeedr, g.pupdr, g.odr, g.moder] {
                p.save_after.push(port + off);
                p.back_after.push(Back::Saved(port + off));
            }
        }
        if let Some((per, rate)) = periph {
            let on = *per.save.last().unwrap_or(&0);
            for off in &per.save {
                p.save_after.push(per.base + off);
            }
            p.back_after.push(Back::Zero(per.base + on));
            p.back_after.extend(per.save.iter().map(|o| Back::Saved(per.base + o)));
            // the run: the peripheral off, its rate, on (before the pins go over to it, so a UART's TX is already
            // idling high when the pin switches)
            p.writes.push(whole(per.base + on, 0));
            p.writes.extend(rate.regs.iter().map(|&(o, v)| whole(per.base + o, v)));
        }
        // the pins: the level, type, speed, pull and AF first, the mode last
        let mut modes = vec![];
        for (gp, u) in pins {
            let (b, port) = (gp.bit, gp.port);
            match *u {
                PinUse::Af { af, open_drain, pull, fast } => {
                    let afr = if b < 8 { port + g.afr } else { port + g.afr + 4 };
                    p.writes.push(field(afr, b % 8, 4, af as u32));
                    p.writes.push(field(port + g.otyper, b, 1, open_drain as u32));
                    p.writes.push(field(port + g.ospeedr, b, 2, if fast { 2 } else { 1 }));
                    p.writes.push(field(port + g.pupdr, b, 2, pull));
                    modes.push(field(port + g.moder, b, 2, 2));
                }
                PinUse::Out { level } => {
                    p.writes.push(field(port + g.odr, b, 1, level as u32));
                    p.writes.push(field(port + g.otyper, b, 1, 0));
                    p.writes.push(field(port + g.ospeedr, b, 2, 1));
                    p.writes.push(field(port + g.pupdr, b, 2, 0));
                    modes.push(field(port + g.moder, b, 2, 1));
                }
                PinUse::OpenDrain { pull } => {
                    p.writes.push(field(port + g.odr, b, 1, 1));
                    p.writes.push(field(port + g.otyper, b, 1, 1));
                    p.writes.push(field(port + g.ospeedr, b, 2, 1));
                    p.writes.push(field(port + g.pupdr, b, 2, pull));
                    modes.push(field(port + g.moder, b, 2, 1));
                }
                PinUse::In { pull } => {
                    p.writes.push(field(port + g.pupdr, b, 2, pull));
                    modes.push(field(port + g.moder, b, 2, 0));
                }
            }
        }
        p.writes.extend(modes);
        p
    }
}

// ------------------------------------------------------------------ the job

/// What the routine is asked (the C's `struct job`)
#[derive(Debug, Clone, Default)]
pub struct Job {
    pub entry: &'static str,
    pub base: u32,
    pub spin: u32,
    pub n_w: u32,
    pub n_r: u32,
    pub addr: u32,
    pub cycles: u32,
    /// (port base, bit) x 4
    pub pins: [u32; 8],
    /// the bytes written; room is made for n_r more (16 for a scan)
    pub data: Vec<u8>,
}

impl Job {
    pub fn words(&self) -> Vec<u32> {
        let mut w = vec![0, 0, self.base, self.spin, self.n_w, self.n_r, self.addr, self.cycles];
        w.extend(self.pins);
        w.extend([0, 0, 0, 0]);
        debug_assert_eq!(w.len() as u32, JOB_WORDS);
        let mut bytes = self.data.clone();
        let room = if self.entry == "i2c_scan" { 16 } else { self.n_r as usize };
        bytes.resize(self.data.len() + room, 0);
        bytes.resize(bytes.len().div_ceil(4) * 4, 0);
        w.extend(bytes.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])));
        w
    }
}

/// What came back
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub status: u32,
    pub at: u32,
    pub acks: u32,
    /// core cycles the call took
    pub took: u32,
    /// the bytes read (or the scan's 16)
    pub read: Vec<u8>,
    /// the RAM saved and put back: (base, bytes)
    pub ram: (u32, u32),
    /// where the routine and the job went
    pub entry_at: u32,
    pub job_at: u32,
    /// the saved words of the peripheral's registers: whether its clock was on before
    pub periph_was_on: Option<bool>,
}

/// Where things go in `[bus] ram`: the BKPT, the routine at +0x20, its stack, the job
pub struct Layout {
    pub bkpt: u32,
    pub load: u32,
    pub stack_top: u32,
    pub job: u32,
    /// bytes used from the base
    pub used: u32,
}

impl Layout {
    pub fn new(bus: &BusSection, r: &Routine, job_words: usize) -> Result<Layout, String> {
        let base = bus.ram.base;
        let load = base + 0x20;
        let stack_top = (load + ((r.image.len() as u32 + 7) & !7) + STACK + 7) & !7;
        let job = stack_top;
        let used = job + 4 * job_words as u32 - base;
        if used > bus.ram.size {
            return Err(format!("the routine, its stack and this job need {used} bytes, and [bus] ram is {} (fewer bytes a transfer)", bus.ram.size));
        }
        Ok(Layout { bkpt: base, load, stack_top, job, used })
    }
}

/// Read-modify-write
fn apply<T: Transport>(dap: &mut Dap<T>, o: &Op) -> Result<(), Error> {
    if o.mask == u32::MAX {
        return write32(dap, o.addr, o.value);
    }
    let v = read32(dap, o.addr)?;
    write32(dap, o.addr, (v & !o.mask) | (o.value & o.mask))
}

/// Run `job` on a halted core: everything saved, set, run, put back (see the module's doc). `timeout`: how long the
/// routine may take before it's halted.
#[allow(clippy::too_many_arguments)]
pub fn run<T: Transport>(dap: &mut Dap<T>, d: &mut dyn Link, bus: &BusSection, r: &Routine, plan: &Plan, job: &Job, periph_enable: Option<Op>, timeout: Duration) -> Result<Outcome, Error> {
    let words = job.words();
    let lay = Layout::new(bus, r, words.len()).map_err(Error::Transport)?;
    let entry = *r.entries.get(job.entry).ok_or_else(|| Error::Transport(format!("the routine has no {} entry point", job.entry)))?;
    // the core's registers: r0-r12, SP, LR, PC, xPSR, MSP, PSP, CONTROL/FAULTMASK/BASEPRI/PRIMASK
    let regs: Vec<u16> = (0..=16).chain([REG_MSP, REG_PSP, REG_SPECIAL]).collect();
    let mut saved_regs = vec![];
    for &k in &regs {
        saved_regs.push(read_reg(dap, k)?);
    }
    let mut first = vec![];
    for &a in &plan.save_first {
        first.push(read32(dap, a)?);
    }
    let mut out = Outcome { ram: (bus.ram.base, lay.used.div_ceil(4) * 4), entry_at: lay.load + entry, job_at: lay.job, ..Default::default() };
    if let Some(en) = periph_enable {
        let k = plan.save_first.iter().position(|&a| a == en.addr).unwrap_or(0);
        out.periph_was_on = Some(first.get(k).is_some_and(|v| v & en.mask == en.mask & en.value));
    }
    let mut after = vec![];
    let mut ram: Option<Vec<u8>> = None;
    let x = (|| -> Result<(), Error> {
        for o in &plan.turn_on {
            apply(dap, o)?;
        }
        for &a in &plan.save_after {
            after.push(read32(dap, a)?);
        }
        ram = Some(crate::flash::read_bytes(d, out.ram.0, out.ram.1)?);
        for o in &plan.writes {
            apply(dap, o)?;
        }
        // interrupts masked, thread mode on the MSP
        let special = saved_regs[regs.len() - 1];
        write_reg(dap, REG_SPECIAL, (special & 0x00FF_FF00) | 1)?;
        write32(dap, lay.bkpt, crate::flash::BKPT_WORD)?;
        let code: Vec<u32> = r.image.chunks(4).map(|c| {
            let mut w = [0u8; 4];
            w[..c.len()].copy_from_slice(c);
            u32::from_le_bytes(w)
        }).collect();
        write_words(dap, lay.load, &code)?;
        write_words(dap, lay.job, &words)?;
        if read_words(dap, lay.load, code.len())? != code {
            return Err(Error::Transport(format!("the routine didn't read back at {:#010x}", lay.load)));
        }
        write_reg(dap, 0, lay.job)?;
        write_reg(dap, REG_SP, lay.stack_top)?;
        write_reg(dap, REG_LR, lay.bkpt | 1)?;
        write_reg(dap, REG_PC, lay.load + entry)?;
        write_reg(dap, REG_XPSR, 1 << 24)?;
        write32(dap, DFSR, 0x1F)?;
        resume(dap)?;
        let t0 = Instant::now();
        while read32(dap, DHCSR)? & S_HALT == 0 {
            if t0.elapsed() > timeout {
                halt(dap)?;
                let pc = read_reg(dap, REG_PC)?;
                return Err(Error::Transport(format!("{}: the routine didn't come back in {timeout:?} (halted at pc {pc:#010x})", job.entry)));
            }
        }
        let pc = read_reg(dap, REG_PC)?;
        if pc & !1 != lay.bkpt {
            let ipsr = read_reg(dap, REG_XPSR)? & 0x1FF;
            if ipsr != 0 {
                // the vector catch: halted on the handler's first instruction, the exception taken (stacked in the
                // routine's RAM, which is put back) but nothing of the firmware's run
                let (cfsr, hfsr) = (read32(dap, CFSR)?, read32(dap, HFSR)?);
                return Err(Error::Transport(format!("{}: the routine took a fault (exception {ipsr}, CFSR {cfsr:#010x}, HFSR {hfsr:#010x}); the core halted at its handler before it ran and everything was put back, but the core still has that exception active, so reset the target before trusting the firmware", job.entry)));
            }
            return Err(Error::Transport(format!("{}: the core stopped at pc {pc:#010x}, not the BKPT at {:#010x}", job.entry, lay.bkpt)));
        }
        let back = read_words(dap, lay.job, words.len())?;
        out.status = back[0];
        out.at = back[1];
        out.acks = back[16];
        out.took = back[17];
        let bytes: Vec<u8> = back[JOB_WORDS as usize..].iter().flat_map(|w| w.to_le_bytes()).collect();
        let (from, n) = if job.entry == "i2c_scan" { (0, 16) } else { (job.n_w as usize, job.n_r as usize) };
        out.read = bytes[from..from + n].to_vec();
        Ok(())
    })();
    // put back, whatever happened: the ports and the peripheral (while their clocks are still on), the first
    // registers (the clocks last of all), the RAM, the core's registers
    let mut back = || -> Result<(), Error> {
        for b in &plan.back_after {
            match *b {
                Back::Zero(a) => write32(dap, a, 0)?,
                Back::Field(o) => apply(dap, &o)?,
                Back::Saved(a) => {
                    if let Some(k) = plan.save_after.iter().position(|&x| x == a) {
                        if let Some(v) = after.get(k) {
                            write32(dap, a, *v)?;
                        }
                    }
                }
            }
        }
        for (k, &a) in plan.save_first.iter().enumerate().rev() {
            write32(dap, a, first[k])?;
        }
        if let Some(bytes) = &ram {
            let w: Vec<u32> = bytes.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            write_words(dap, out.ram.0, &w)?;
        }
        // CONTROL first (it picks which stack SP is), then MSP and PSP, then r0-r12, LR, PC, xPSR (SP is MSP or
        // PSP, already back)
        let n = regs.len();
        write_reg(dap, REG_SPECIAL, saved_regs[n - 1])?;
        write_reg(dap, REG_MSP, saved_regs[n - 3])?;
        write_reg(dap, REG_PSP, saved_regs[n - 2])?;
        for k in (0..=16u16).filter(|&k| k != REG_SP) {
            write_reg(dap, k, saved_regs[k as usize])?;
        }
        write32(dap, DFSR, 0x1F)?;
        Ok(())
    };
    let b = back();
    x?;
    b?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_turns_the_mpu_off_and_catches_faults_and_puts_both_back() {
        // the F407 board's firmware has the MPU on with SRAM execute-never: without MPU_CTRL 0 the routine's first
        // instruction faulted into the firmware's handler (2026-12-03, bench/pkg-2026-12-03/f407-w10)
        let set = crate::parts::Set::builtin().unwrap();
        let bus = set.get("stm32f40x").unwrap().file.bus.as_ref().unwrap();
        let gp = gpio_pin(bus, "PD5").unwrap();
        let plan = Plan::new(bus, &[(gp.clone(), PinUse::Out { level: true })], None);
        assert!(plan.turn_on.iter().any(|o| o.addr == MPU_CTRL && o.mask == u32::MAX && o.value == 0));
        assert!(plan.turn_on.iter().any(|o| o.addr == DEMCR && o.value & VC_FAULTS == VC_FAULTS));
        assert!(plan.save_first.contains(&MPU_CTRL) && plan.save_first.contains(&DEMCR));
        // put back: PD5 let go to an input before any of port D's registers (AFR to AF0, ODR to 0) go back, or the
        // pad sees them first: a ~50 us low on the board, a 0x00 byte to a receiver
        let first_saved = plan.back_after.iter().position(|b| matches!(b, Back::Saved(_))).unwrap();
        let release = plan.back_after.iter().position(|b| matches!(b, Back::Field(o) if o.addr == gp.port + bus.gpio.moder && o.mask == 3 << 10 && o.value == 0)).unwrap();
        assert!(release < first_saved);
    }

    #[test]
    fn clocks_from_hsi_hse_and_the_pll() {
        // reset: HSI 16 MHz, no prescalers
        let c = clocks(0, 0x2400_3010, 16_000_000, None).unwrap();
        assert_eq!((c.sysclk, c.hclk, c.pclk1, c.pclk2), (16_000_000, 16_000_000, 16_000_000, 16_000_000));
        // 168 MHz from a 8 MHz HSE: M 8, N 336, P 2; APB1 /4, APB2 /2 (CubeF4's usual F407 setup)
        let pll = 8 | (336 << 6) | (1 << 22); // P = 2 (field 0)
        let cfgr = (2 << 2) | (5 << 10) | (4 << 13);
        assert!(clocks(cfgr, pll, 16_000_000, None).unwrap_err().contains("--hse-hz"));
        let c = clocks(cfgr, pll, 16_000_000, Some(8_000_000)).unwrap();
        assert_eq!((c.sysclk, c.hclk, c.pclk1, c.pclk2), (168_000_000, 168_000_000, 42_000_000, 84_000_000));
        assert!(c.source.contains("PLL from HSE 8 MHz"));
        // straight from the HSE
        assert!(clocks(1 << 2, 0, 16_000_000, None).is_err());
        assert_eq!(clocks(1 << 2, 0, 16_000_000, Some(20_000_000)).unwrap().sysclk, 20_000_000);
    }

    #[test]
    fn rates_say_what_the_dividers_give() {
        let u = uart_rate(16_000_000, 115_200).unwrap();
        assert_eq!(u.regs[0], (0x08, 139));
        assert!((u.got_hz - 115_107.9).abs() < 1.0);
        assert!(uart_rate(16_000_000, 2_000_000).is_err());
        let i = i2c_rate(16_000_000, 100_000).unwrap();
        assert_eq!(i.regs.iter().find(|r| r.0 == 0x1C).unwrap().1, 80);
        assert_eq!(i.regs.iter().find(|r| r.0 == 0x20).unwrap().1, 17);
        assert_eq!(i.got_hz, 100_000.0);
        let f = i2c_rate(42_000_000, 400_000).unwrap();
        assert_eq!(f.regs.iter().find(|r| r.0 == 0x1C).unwrap().1, (1 << 15) | 35);
        assert!(i2c_rate(1_000_000, 100_000).is_err());
        let s = spi_rate(16_000_000, 1_000_000).unwrap();
        assert_eq!(s.got_hz, 1_000_000.0);
        assert_eq!(s.regs[1].1 >> 3 & 7, 3);
        assert_eq!(spi_rate(16_000_000, 3_000_000).unwrap().got_hz, 2_000_000.0);
        assert_eq!(bang_cycles(16_000_000, BusKind::Uart, 115_200).unwrap(), 139);
        assert!(bang_cycles(16_000_000, BusKind::Uart, 1_000_000).is_err());
    }
}
