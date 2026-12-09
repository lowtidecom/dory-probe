//! The fake benches `--fake NAME` runs against (the CLI, and its tests in tests/cli.rs): a probe and a target in
//! one [`Transport`], which the CMSIS-DAP side and the Dory interface's fake ([`crate::fake_link`]) share.
//!
//! - `f4`: the STM32F4-like chain and DP of [`FakeProbe::stm32f4_like`], with a Cortex-M core and its memory
//!   ([`FakeCore`]) behind the MEM-AP: run control, breakpoints, watchpoints, the option bytes' registers.
//! - `e200`: the MPC5606BK of [`crate::fake_e200::FakeE200`]: the JTAGC, the OnCE, a little VLE, the flash modules.
//! - `bs-t8`: a JTAG-DP-like TAP and the DORY_T8 of tests/data/dory_t8.bsd (a hand-written test part, no
//!   vendor's), for `dory bs` on the stm32f4 adapter with `--bsdl` that file.

use crate::dap::{info, Error, Transport, ID_INFO, ID_TRANSFER};
use crate::fake::FakeProbe;
use crate::fake_core::FakeCore;

pub const SERIAL: &str = "FAKE0001";

/// (name, what it is)
pub const BENCHES: &[(&str, &str)] = &[
    ("f4", "an STM32F4-like chain, SWD DP and Cortex-M core"),
    ("f4-rst", "the f4 with its NRST on GP9 (for dory pins find --reset-search)"),
    ("f4-live", "the f4 with the engine's records sent at their own times, as a probe sends them (a live watch, and a stop)"),
    ("f4-bus", "the f4 with an I2C device (0x76, ID 0x58 at 0xD0) on PB8/PB9 and a SPI NOR (EF 40 18) on PA4-PA7"),
    ("f407", "the f4 as an STM32F407: DEV_ID 0x413, 1 MB of flash"),
    ("e200", "an MPC5606BK: the JTAGC and the e200z0h's OnCE"),
    ("e200z7", "an MPC5777C's Core0 as the e200 fake sees it: the e200z759n3's OnCE (EDBCR0, 64-bit SRAM ECC) with Nexus 3 read/write access"),
    ("e200z7-sdmecc", "the e200z7 fake with ETPU_AB SDM 0x280-0x2FF ECC-bad, as never-written SDM is after power-on (P297): a read bus-errors and sets MESR DNCERR (EC50b)"),
    ("e200z7-sick", "the e200z7 fake halted on a too-slow core clock (SIU_SYSDIV /16): stuffed instructions never complete until a pin reset"),
    ("e200z7-c1reset", "the e200z7 fake with Core1 held in reset, as the MPC5777C-DEVB's stock image leaves it (OSR 0x241)"),
    ("e200z7-ncf42", "the e200z7 fake with the FCCU's NCF 42 armed as session H's P46 leaves it (NCF_E1, NCF_TOE1, IRQ_ALARM_EN1 0x400): a Core1 halt is refused (G7398)"),
    ("e200z7-ncf9", "the e200z7 fake with the FCCU's NCF 9 (SPURIOUS_DEBUG) enabled and a reset in FAULT (NCFS_CFG0 field 2), NCF 9 latched in NCF_S0 as after a rise: Dory warns, since its JCOMP rises set NCF 9 (G9571)"),
    ("e200z7-intreset", "the e200z7 fake that resets itself (SIU_RSR SSRS, RESET_B never asserted) 40 OSR reads into a running wait: for `reset --catch`"),
    ("e200z7-vector", "the e200z7 fake with the reset into debug at the vector, as the DEVB's is (G7376), and an RCHW at 0x20000: for `reset --halt --entry`"),
    ("e200z7-mpu-all", "the e200z7 fake under an MPU table that gives the debugger no peripheral at all (G8082): the audit reads nothing"),
    ("e200z7-mpu", "the e200z7 fake running an image whose MPU table leaves out SIU and PLLDIG, as dulse's devb_crc does (W9341): the TCK check's clock reads bus-error"),
    ("e200z7-etpuoff", "the e200z7 fake with the eTPU switched off, as the MPC5777C-DEVB's stock image leaves it: its host registers bus-error"),
    ("bs-t8", "a JTAG-DP and the DORY_T8 test part of tests/data/dory_t8.bsd"),
    ("not-arm", "a JTAG chain with no Arm TAP (JEP106 0x049 and 0x021) and no part file, an SW-DP behind it all the same"),
];

pub fn bench(name: &str) -> Option<Box<dyn Transport>> {
    Some(match name {
        "f4" => Box::new(Wired::new(Box::new(FakeF4::new()), Some([2, 3, 6, 7]))),
        "f4-rst" => Box::new(Wired::new(Box::new(FakeF4::new()), Some([2, 3, 6, 7])).with_nrst(9)),
        // the pacing is the Dory interface's (fake_link::FakeDory::paced): the target is the f4's
        "f4-live" => return bench("f4"),
        "f407" => Box::new(Wired::new(Box::new(FakeF4::f40x()), Some([2, 3, 6, 7]))),
        "f4-bus" => {
            crate::fake_gpio::install_bus();
            let mut f = FakeF4::new();
            f.gpio_link = Some(|m, _| crate::fake_gpio::bus_step(m));
            Box::new(Wired::new(Box::new(f), Some([2, 3, 6, 7])))
        }
        "e200" => {
            let mut f = crate::fake_e200::FakeE200::new();
            // the engine model sends a whole script's commands at once
            f.max_request = 1040;
            // the flash routines run long (flash_mpc56.rs's tests)
            f.run_limit = 10_000_000;
            Box::new(Named(f))
        }
        "e200z7" => {
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            Box::new(Named(f))
        }
        "e200z7-sdmecc" => {
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            f.sdm_bad.push(0xC3FC_8280..0xC3FC_8300);
            Box::new(Named(f))
        }
        "e200z7-sick" => {
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            f.sick = true;
            // halted, as P159's run-ram --stop left it, so a TCK check would stuff instructions
            f.debug = true;
            f.cpuscr.pc = 0x4007_E51A;
            f.cpuscr.ctl = 0x2;
            Box::new(Named(f))
        }
        "e200z7-mpu" => {
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            f.mpu_refused = vec![(0xC3F9_0000, 0xC3F9_4000), (0xFFE7_4000, 0xFFE7_4040)];
            Box::new(Named(f))
        }
        "e200z7-mpu-all" => {
            // an MPU table that leaves the debugger no peripheral at all (G8082), for the audit's hint
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            f.mpu_refused = vec![(0xC000_0000, 0xFFFF_FFFF)];
            Box::new(Named(f))
        }
        "e200z7-c1reset" => {
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            f.core1_held = true;
            Box::new(Named(f))
        }
        "e200z7-ncf42" => {
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            for a in [0xC3F8_0098, 0xC3F8_00A8, 0xC3F8_0100] {
                f.fccu.insert(a, 0x400);
            }
            f.fccu.insert(0xC3F8_00B4, 4000);
            Box::new(Named(f))
        }
        "e200z7-ncf9" => {
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            f.fccu.insert(0xC3F8_0094, 1 << 9);
            f.fccu.insert(0xC3F8_004C, 2 << 18);
            f.fccu.insert(0xC3F8_0080, 1 << 9);
            Box::new(Named(f))
        }
        "e200z7-vector" => {
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            f.reset_pc = 0xFFFF_FFFC;
            Box::new(Named(f))
        }
        "e200z7-intreset" => {
            // G9209: the part resets itself (an SSRS software system reset) 40 OSR captures into a running wait
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            f.internal_reset_in = Some(40);
            f.internal_reset_rsr = 0x0002_8080;
            Box::new(Named(f))
        }
        "e200z7-etpuoff" => {
            let mut f = crate::fake_e200::FakeE200::new_z7();
            f.jtag_id = Some(0x07C4_601D);
            f.max_request = 1040;
            f.run_limit = 10_000_000;
            f.etpu_off = true;
            // stock's SIU_HLT1, which is why the eTPU is off there: ETPUA and ETPUC among others (DEVB, EC50, G9525)
            for (i, b) in 0x5F38_FF80u32.to_be_bytes().into_iter().enumerate() {
                f.siu.insert(0xC3F9_09A4 + i as u32, b);
            }
            Box::new(Named(f))
        }
        "not-arm" => {
            use crate::fake::{FakeDp, FakeTap};
            let p = FakeProbe::new(
                vec![
                    FakeTap { ir_len: 6, ir_capture: 0b000001, idcode: Some(0x1363_1093), idcode_opcode: 0b001001 },
                    FakeTap { ir_len: 8, ir_capture: 0b00000001, idcode: Some(0x0128_1043), idcode_opcode: 0b11100000 },
                ],
                Some(FakeDp { dpidr: 0x2BA0_1477, aps: vec![(0, 0x2477_0011)], powers_up: true }),
            );
            Box::new(FakeF4::with(p, None))
        }
        "bs-t8" => {
            use crate::fake::FakeTap;
            use crate::fake_bs::{ChainDevice, FakeBsDevice, FakeBsProbe, PlainTap};
            let t8 = crate::bscan::bsdl::Bsdl::parse(T8).expect("tests/data/dory_t8.bsd");
            let dp = PlainTap::new(FakeTap { ir_len: 4, ir_capture: 0b0001, idcode: Some(0x4BA0_0477), idcode_opcode: 0b1110 });
            let chain = Named(FakeBsProbe::new(vec![ChainDevice::Plain(dp), ChainDevice::Bs(Box::new(FakeBsDevice::new(t8)))], "RSTN"));
            // DAP_Transfer through the JTAG-DP to a core: the stm32f4 adapter powers the DP and halts the core; its
            // GPIOA 9 and 10 are the T8's P0 and P1 (fake_gpio.rs)
            let mut f = FakeF4::with(chain, Some(0x4BA0_0477));
            f.gpio_link = Some(|m, p| {
                if m.range(crate::fake_gpio::BASE..crate::fake_gpio::BASE + 0x400).next().is_some() {
                    crate::fake_gpio::link_t8(m, p.0.bs(0))
                }
            });
            Box::new(f)
        }
        _ => return None,
    })
}

thread_local! {
    /// The fake probe's PINMAP (SWCLK/TCK, SWDIO/TMS, TDI, TDO): [`crate::fake_link::FakeDory`] sets it, [`Wired`]
    /// reads it. Per thread, so each test has its own.
    pub static PINMAP: std::cell::Cell<[u8; 4]> = const { std::cell::Cell::new([2, 3, 6, 7]) };
    /// Pins the fake probe has driven low (PINDRIVE) since [`Wired`] last looked: one bit per GP
    pub static PULLED_LOW: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// each pin's PINDRIVE mode (2 bits a pin: 0 input, 1 low, 2 high), for PINDRIVE's 'mode before'
    pub static DRIVEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A target that answers only on the pins it is wired to (SWCLK/TCK, SWDIO/TMS, TDI, TDO), as a real one does:
/// with the probe's map elsewhere, SWD reads no ACK, JTAG's TDO reads all ones (Dory's pull-up), and a wrong TDI
/// leaves the target's own TDI pulled up (ones go in). `None`: the target is unpowered.
pub struct Wired {
    pub inner: Box<dyn Transport>,
    pub wiring: Option<[u8; 4]>,
    /// the target's NRST: pulled low, the core resets, and the next read of DHCSR has S_RESET_ST set
    pub nrst: Option<u8>,
    /// the core reset since DHCSR was last read
    reset_st: bool,
    tar: u32,
}

impl Wired {
    pub fn new(inner: Box<dyn Transport>, wiring: Option<[u8; 4]>) -> Wired {
        PINMAP.with(|m| m.set([2, 3, 6, 7]));
        PULLED_LOW.with(|m| m.set(0));
        Wired { inner, wiring, nrst: None, reset_st: false, tar: 0 }
    }

    pub fn with_nrst(mut self, pin: u8) -> Wired {
        self.nrst = Some(pin);
        self
    }

    /// DAP_Transfer through to the target, with S_RESET_ST put into a read of DHCSR (the MEM-AP's TAR followed from
    /// the request: AP writes to 0x4, reads of 0xC)
    fn transfer(&mut self, req: &[u8]) -> Result<Vec<u8>, Error> {
        let mut reads = vec![];
        let (mut i, mut k) = (3, 0);
        for _ in 0..req.get(2).copied().unwrap_or(0) {
            let Some(&r) = req.get(i) else { break };
            i += 1;
            let (ap, rnw, a) = (r & 1 != 0, r & 2 != 0, (r >> 2) & 3);
            let data = if !rnw || r & 0x10 != 0 {
                let Some(b) = req.get(i..i + 4) else { break };
                i += 4;
                Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            } else {
                None
            };
            if ap && !rnw && a == 1 {
                self.tar = data.unwrap_or(0);
            }
            if rnw && r & 0x10 == 0 {
                if ap && a == 3 && self.tar == crate::cortexm::DHCSR {
                    reads.push(k);
                }
                k += 1;
            }
        }
        let mut resp = self.inner.command(req)?;
        if resp.get(2) == Some(&1) {
            for k in reads {
                let at = 3 + 4 * k;
                if self.reset_st && resp.len() >= at + 4 {
                    resp[at + 3] |= (crate::cortexm::S_RESET_ST >> 24) as u8;
                }
                self.reset_st = false;
            }
        }
        Ok(resp)
    }


    /// (SWCLK and SWDIO reach it, TCK/TMS/TDO reach it, TDI reaches it)
    fn reach(&self) -> (bool, bool, bool) {
        let m = PINMAP.with(|m| m.get());
        match self.wiring {
            None => (false, false, false),
            Some(w) => {
                let clk = m[0] == w[0] && m[1] == w[1];
                (clk, clk && m[3] == w[3], m[2] == w[2])
            }
        }
    }
}

impl Transport for Wired {
    fn command(&mut self, req: &[u8]) -> Result<Vec<u8>, Error> {
        let pulled = PULLED_LOW.with(|m| m.replace(0));
        if self.wiring.is_some() && self.nrst.is_some_and(|n| pulled & (1 << n) != 0) {
            self.reset_st = true;
        }
        let (swd, jtag, tdi) = self.reach();
        match req.first() {
            // DAP_SWJ_Sequence: never reaches a target that isn't on the pins
            Some(0x12) if !swd => Ok(vec![0x12, 0]),
            // DAP_Transfer, DAP_TransferBlock: no ACK
            Some(&ID_TRANSFER) if !swd => Ok(vec![ID_TRANSFER, 0, 0x07]),
            Some(0x06) if !swd => Ok(vec![0x06, 0, 0, 0x07]),
            Some(&ID_TRANSFER) => self.transfer(req),

            // DAP_JTAG_Sequence
            Some(0x14) if !jtag || !tdi => {
                let mut out = vec![0x14, 0];
                let mut fixed = req[..2].to_vec();
                let mut i = 2;
                for _ in 0..req.get(1).copied().unwrap_or(0) {
                    let info = req[i];
                    let n = if info & 0x3F == 0 { 64 } else { (info & 0x3F) as usize };
                    let b = n.div_ceil(8);
                    fixed.push(info);
                    // the target's TDI pulled up: ones go in
                    fixed.extend(vec![0xFF; b]);
                    if !jtag && info & 0x80 != 0 {
                        out.extend(vec![0xFF; b]);
                    }
                    i += 1 + b;
                }
                if jtag {
                    self.inner.command(&fixed)
                } else {
                    Ok(out)
                }
            }
            Some(0x16) if !jtag => Ok(vec![0x16, 0, 0xFF, 0xFF, 0xFF, 0xFF]),
            _ => self.inner.command(req),
        }
    }
}

const T8: &str = include_str!("../tests/data/dory_t8.bsd");

/// A fake with DAP_Info's strings answered the way a Dory answers them
pub struct Named<T: Transport>(pub T);

fn info_reply(req: &[u8]) -> Option<Vec<u8>> {
    let s = |v: &str| {
        let mut out = vec![ID_INFO, v.len() as u8 + 1];
        out.extend(v.as_bytes());
        out.push(0);
        out
    };
    match (req.first(), req.get(1)) {
        (Some(&ID_INFO), Some(&info::VENDOR)) => Some(s("Dulse")),
        (Some(&ID_INFO), Some(&info::PRODUCT)) => Some(s("Dory fake (CMSIS-DAP)")),
        (Some(&ID_INFO), Some(&info::SERIAL)) => Some(s(SERIAL)),
        (Some(&ID_INFO), Some(&info::FIRMWARE_VERSION)) => Some(s("fake")),
        _ => None,
    }
}

impl<T: Transport> Transport for Named<T> {
    fn command(&mut self, req: &[u8]) -> Result<Vec<u8>, Error> {
        match info_reply(req) {
            Some(r) => Ok(r),
            None => self.0.command(req),
        }
    }
}

/// A probe that also sees what the probe side of the bench does: whether its SWD port is connected
pub trait Wires: Transport {
    /// DAP_Transfer can reach the DP now
    fn transfers(&self) -> bool;
}

impl Wires for FakeProbe {
    fn transfers(&self) -> bool {
        self.port() == 1
    }
}

impl Wires for Named<crate::fake_bs::FakeBsProbe> {
    fn transfers(&self) -> bool {
        true
    }
}

/// A probe for the wires (DAP_Info, JTAG, and on the `f4` bench the DP and the AP's IDR) and [`FakeCore`] for what
/// is behind the MEM-AP (its CSW, TAR, DRW and BASE): each access of a DAP_Transfer goes to the one it is for. With
/// `own_dp` (a JTAG-DP's DPIDR) the DP is answered here, for a probe that has no DP of its own (`bs-t8`).
pub struct FakeF4<P: Wires = FakeProbe> {
    pub probe: P,
    pub core: FakeCore,
    /// the flash interface (FLASH_KEYR/SR/CR) and the flash it programs, shared with the core's memory and routine
    pub flash: std::rc::Rc<std::cell::RefCell<crate::fake_f4flash::F4Flash>>,
    select: u32,
    own_dp: Option<u32>,
    ctrl_stat: u32,
    /// After each access the core makes, what its GPIO registers drive is handed to the probe's side (the `bs-t8`
    /// bench's boundary-scan device: fake_gpio.rs)
    pub gpio_link: Option<fn(&std::collections::BTreeMap<u32, u32>, &mut P)>,
}

impl Default for FakeF4 {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the f4 bench's ROM table is (an STM32F4's)
const ROM_TABLE: u32 = 0xE00F_F000;

impl FakeF4 {
    pub fn new() -> Self {
        FakeF4::with(FakeProbe::stm32f4_like(), None)
    }

    /// An STM32F407 (1 MB, DEV_ID 0x413, REV_ID 0x101F as the owner's board reads) on the same chain
    pub fn f40x() -> Self {
        let mut f = FakeF4::with(FakeProbe::stm32f4_like(), None);
        f.core.mem.mem.insert(0xE004_2000, 0x101F_6413);
        f.core.mem.mem.insert(0x1FFF_7A20, 0x0400_0000);
        *f.flash.borrow_mut() = crate::fake_f4flash::F4Flash::new(1024);
        f
    }

    /// The IWDG on from reset: FLASH_OPTCR WDG_SW cleared, and the watchdog counting
    pub fn hardware_watchdog(&mut self) {
        let o = self.core.mem.mem.get(&0x4002_3C14).copied().unwrap_or(0);
        self.core.mem.mem.insert(0x4002_3C14, o & !(1 << 5));
        self.flash.borrow_mut().hardware_watchdog();
    }
}

impl<P: Wires> FakeF4<P> {
    pub fn with(probe: P, own_dp: Option<u32>) -> Self {
        // a loop of four instructions in flash; the third stores to 0x20000010 (for `capture`)
        let mut core = FakeCore::new(vec![0x0800_0100, 0x0800_0102, 0x0800_0104, 0x0800_0106], vec![(2, 0x2000_0010)]);
        for (a, v) in [
            (0xE000_ED00, 0x410F_C241), // CPUID: Cortex-M4 r0p1
            (0x4002_3C14, 0x0FFF_AAED), // FLASH_OPTCR: RDP level 0, no write protection
            (0x4002_3C18, 0x0FFF_0000), // FLASH_OPTCR1
            (0x1FFF_7A20, 0x0800_0000), // flash size, 2048 KB, in the upper half
            (0x1FFF_7A10, 0x0034_0021),
            (0x1FFF_7A14, 0x3436_5111),
            (0x1FFF_7A18, 0x3138_3332),
            (0x2000_0010, 0x0000_002A),
        ] {
            core.mem.mem.insert(a, v);
        }
        // an STM32F42x as the NUCLEO-F429ZI reads (parts/stm32f42x.toml picks it): DBGMCU_IDCODE DEV_ID 0x419
        // REV_ID 0x2003, and a ROM table at 0xE00FF000 whose PIDR says designer 0x020 (ST), part 0x411
        core.mem.mem.insert(0xE004_2000, 0x2003_6419);
        let pidr: u64 = 0x411 | (0x2 << 16) | (1 << 19);
        let cidr: u32 = 0xB105_100D;
        for i in 0..4 {
            core.mem.mem.insert(ROM_TABLE + 0xFE0 + 4 * i, ((pidr >> (8 * i)) & 0xFF) as u32);
            core.mem.mem.insert(ROM_TABLE + 0xFF0 + 4 * i, (cidr >> (8 * i)) & 0xFF);
        }
        // debug enabled, as a debugger's earlier session leaves it: a watchpoint halts the core only then
        core.mem.mem.insert(crate::cortexm::DHCSR, crate::cortexm::C_DEBUGEN);
        // the flash interface: reads and writes of FLASH_* and the flash go to it, and a resume at the routine's
        // entry points runs it there (fake_f4flash.rs)
        let flash = std::rc::Rc::new(std::cell::RefCell::new(crate::fake_f4flash::F4Flash::new(2048)));
        let f = flash.clone();
        // and the GPIO ports' input registers follow their mode, pull and output (fake_gpio.rs)
        core.mem.read_as = Some(Box::new(move |a, m| match crate::fake_gpio::idr_port(a) {
            Some(port) => Some(crate::fake_gpio::idr(m, port)),
            None => f.borrow().read(a),
        }));
        let f = flash.clone();
        core.mem.write_ok = Some(Box::new(move |a, v, _| !f.borrow_mut().write(a, v)));
        let f = flash.clone();
        core.routine = Some(Box::new(move |pc, regs, mem| crate::fake_f4flash::run_routine(pc, regs, mem, &mut f.borrow_mut())));
        FakeF4 { probe, core, flash, select: 0, own_dp, ctrl_stat: 0, gpio_link: None }
    }

    /// The DP's registers when this bench answers them: DPIDR, CTRL/STAT with the power-up acknowledged, SELECT,
    /// RDBUFF; and the AP's IDR
    fn dp(&mut self, dpidr: u32, ap: bool, addr: u8, value: Option<u32>) -> Option<u32> {
        match (ap, addr, value) {
            (false, 0x0, None) => Some(dpidr),
            (false, 0x4, Some(v)) => {
                self.ctrl_stat = v;
                None
            }
            (false, 0x4, None) => {
                let mut cs = self.ctrl_stat;
                if cs & (1 << 28) != 0 {
                    cs |= 1 << 29;
                }
                if cs & (1 << 30) != 0 {
                    cs |= 1 << 31;
                }
                Some(cs)
            }
            (true, 0xC, None) => Some(if self.select >> 24 == 0 { 0x2477_0011 } else { 0 }),
            (_, _, None) => Some(0),
            _ => None,
        }
    }

    fn one(&mut self, r: u8, value: Option<u32>) -> Result<(u8, Option<u32>), Error> {
        let (ap, addr) = (r & 1 != 0, r & 0x0C);
        if !ap && addr == 0x8 {
            if let Some(v) = value {
                self.select = v;
            }
        }
        let to_core = ap && (self.select >> 4) & 0xF != 0xF;
        // MEM-AP 0's BASE (bank 0xF, register 0x8): the ROM table, present, ADIv5 format
        if ap && addr == 0x8 && value.is_none() && (self.select >> 4) & 0xF == 0xF && self.select >> 24 == 0 && self.probe.transfers() {
            return Ok((0x01, Some(ROM_TABLE | 3)));
        }
        if !self.probe.transfers() {
            return Ok((0x07, None));
        }
        if let (Some(dpidr), false) = (self.own_dp, to_core) {
            return Ok((0x01, self.dp(dpidr, ap, addr, value)));
        }
        let mut req = vec![ID_TRANSFER, 0, 1, r];
        if let Some(v) = value {
            req.extend(v.to_le_bytes());
        }
        let resp = if to_core { self.core.command(&req)? } else { self.probe.command(&req)? };
        if let (true, Some(f)) = (to_core && value.is_some(), self.gpio_link) {
            f(&self.core.mem.mem, &mut self.probe);
        }
        let ack = resp.get(2).copied().unwrap_or(0x07);
        let data = (resp.len() >= 7).then(|| u32::from_le_bytes([resp[3], resp[4], resp[5], resp[6]]));
        Ok((ack, data))
    }
}

impl<P: Wires> Transport for FakeF4<P> {
    fn command(&mut self, req: &[u8]) -> Result<Vec<u8>, Error> {
        // a running core moves on between the debugger's looks
        self.core.tick();
        match req.first() {
            Some(&ID_TRANSFER) => {
                let count = req[2] as usize;
                let (mut i, mut done, mut ack, mut data) = (3, 0u8, 0x01u8, vec![]);
                for _ in 0..count {
                    let r = req[i];
                    i += 1;
                    let value = if r & 2 == 0 {
                        let v = u32::from_le_bytes([req[i], req[i + 1], req[i + 2], req[i + 3]]);
                        i += 4;
                        Some(v)
                    } else {
                        None
                    };
                    let (a, d) = self.one(r, value)?;
                    ack = a;
                    if a != 0x01 {
                        break;
                    }
                    if let Some(d) = d {
                        data.extend(d.to_le_bytes());
                    }
                    done += 1;
                }
                let mut out = vec![ID_TRANSFER, done, ack];
                out.extend(data);
                Ok(out)
            }
            // DAP_TransferBlock: only ever the MEM-AP's DRW
            Some(0x06) => {
                if !self.probe.transfers() {
                    return Ok(vec![0x06, 0, 0, 0x07]);
                }
                self.core.command(req)
            }
            // DAP_TransferConfigure, DAP_JTAG_Configure: nothing to keep
            Some(&c) if self.own_dp.is_some() && (c == 0x04 || c == 0x15) => Ok(vec![c, 0]),
            // DAP_SWJ_Pins: nRESET reads high (the bs bench's chain has its own)
            Some(0x10) if self.own_dp.is_none() => Ok(vec![0x10, 0x80]),
            _ => self.probe.command(req),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;

    #[test]
    fn the_f4_bench_scans_and_reads_memory() {
        let mut dap = Dap::new(FakeF4::new());
        let s = crate::scan(&mut dap, crate::ScanOptions::default()).unwrap();
        assert!(matches!(&s.jtag, Some(Ok(c)) if c.taps.len() == 2));
        assert!(matches!(&s.swd, Some(Ok(w)) if w.aps.len() == 1));
        crate::adi::scan_swd(&mut dap).unwrap();
        assert_eq!(crate::cortexm::read32(&mut dap, 0xE000_ED00).unwrap(), 0x410F_C241);
        crate::cortexm::halt(&mut dap).unwrap();
        assert_eq!(crate::cortexm::read_reg(&mut dap, crate::cortexm::REG_PC).unwrap() & 0xFFFF_FF00, 0x0800_0100);
    }

    #[test]
    fn every_bench_answers_info() {
        for (n, _) in BENCHES {
            let mut dap = Dap::new(bench(n).unwrap());
            assert_eq!(dap.info_string(info::SERIAL).unwrap(), SERIAL, "{n}");
        }
    }
}
