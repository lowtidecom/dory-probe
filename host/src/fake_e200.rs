//! A simulated MPC5606BK on a CMSIS-DAP probe, for the e200 tests: the JTAGC (IR 5, IDCODE 0x06A4401D,
//! ACCESS_AUX_TAP_ONCE handing the TAP over, Pause-DR taking it back), the e200z0h OnCE (OCMD, OSR, OCR,
//! DBCR0 with its EDM-first rule, DBSR, IAC1-4, CPUSCR with Go and Go+Exit), and just enough of a VLE core
//! to run what the debugger injects and a two-instruction stub. Memory: flash at 0 (read only, a spin loop
//! at the entry), 80 KB SRAM at 0x4000_0000 whose words fault until written once (ECC), and the SIUL MIDR
//! and PFCR0 registers. Register values are this crate's guesses, not the silicon's, except PFCR0
//! (0x18C780ED, read on the board 2026-09-23, flashwhisperer results/mpc5606b).
//!
//! What the fake assumes and the bench must confirm: the CPUSCR word order (WBBRlow at TDO), that a
//! Test-Logic-Reset leaves a halted core halted, and the PC and CTL after a halt.

use crate::dap::*;
use crate::e200::{self, bits, ctl, dbcr0, ocr, osr, rs, value, Cpuscr};
use crate::fake::TapState;
use crate::fake_c90::C90;
use std::collections::{BTreeMap, BTreeSet};

pub const IDCODE: u32 = 0x06A4_401D;
/// The MPC5777C's JTAGC (mask 3N45H), for [`FakeE200::new_z7`]
pub const Z7_IDCODE: u32 = 0x1837_701D;
/// The OnCE JTAG ID read on the board 2026-11-29
pub const CORE_JTAG_ID: u32 = 0x07C1_C01D;
/// The MPC5777C's Core0 (e200z759n3), as read on the DEVB 2026-12-04
pub const Z7_JTAG_ID: u32 = 0x07C4_601D;
/// PVR and SVR as read on the board 2026-11-30 (dory check)
pub const PVR: u32 = 0x817F_0000;
pub const SVR: u32 = 0x0000_0000;
pub const MIDR1: u32 = 0x5606_3400;
pub const MIDR2: u32 = 0x3000_4210;
pub const PFCR0: u32 = 0x18C7_80ED;
pub const SRAM: u32 = 0x4000_0000;
pub const SRAM_LEN: u32 = 0x1_4000;

fn e200_nexus_ac() -> u32 {
    crate::e200_nexus::rwcs::AC
}

pub struct FakeE200 {
    pub jtagc_capture: u32,
    state: TapState,
    once_owns: bool,
    /// A bus Nexus client (NXDM, NXDM_B, NXSI: its JTAGC instruction) holding the TAP, z7 only
    client: Option<u32>,
    client_nexus: bool,
    client_sel: Option<(u8, bool)>,
    client_regs: BTreeMap<(u32, u8), u32>,
    /// The eTPU Nexus (NDEDI, NSEDI): CSC per interface, and each engine's state by (interface, CSC value)
    etpu_csc: BTreeMap<u32, u8>,
    pub etpu: BTreeMap<(u32, u8), FakeEtpu>,
    /// (client, address, write): that client's master makes this access again and again, so an armed watchpoint #1
    /// with WT DTS 0b101 on it starts data trace (DC1 TM's data bit) at the next register read
    pub client_bus: Option<(u32, u32, bool)>,
    paused: bool,
    jtagc_ir: u32,
    ocmd: u16,
    shift: Vec<bool>,
    pub ocr: u32,
    pub dbcr0: u32,
    /// DBERC0 (z7): kept as written
    pub dberc0: u32,
    pub dbsr: u32,
    pub iac: [u32; 4],
    pub dac: [u32; 2],
    /// DBCR2: DAC12M (range mode) and the DVC fields (DVCnM, DVCnBE) mean something here
    pub dbcr2: u32,
    /// DVC1-2, 64 bits (B0 the most significant byte, the doubleword's byte 0)
    pub dvc: [u64; 2],
    pub debug: bool,
    pub err: bool,
    pub cpuscr: Cpuscr,
    pub gpr: [u32; 32],
    pub sprs: BTreeMap<u32, u32>,
    /// TLB1 as tlbwe left it: ESEL -> MAS0-3 (MAS0's TLBSEL/ESEL as written)
    pub tlb1: BTreeMap<u32, [u32; 4]>,
    /// The MPC5777C's SIU pads (z7 only): PCR and GPDO bytes as written, GPDI (0xE00 + n) read from them (OBE: the GPDO
    /// level; else WPE: the pull, WPS; else 0, a floating pad read low). `siu_held` pins a pad's level, a board net.
    pub siu: BTreeMap<u32, u8>,
    /// The FCCU's words (0xC3F8_0000..0xC3F8_0200), plain read/write: no CONFIG state or keys. All 0, as reset
    pub fccu: BTreeMap<u32, u32>,
    pub siu_held: BTreeMap<u32, bool>,
    /// Pads joined by a wire (e200 pins follow): each reads the other's GPDO while that one drives (OBE)
    pub siu_wires: Vec<(u32, u32)>,
    /// The INTC's words (e200 intc): plain read/write. MCR HVEN_PRC0, a few PSRs and SSCIR1's flag set (see new_z7).
    /// IACKR/EOIR reads are counted, as `intc` must never make one
    pub intc: BTreeMap<u32, u32>,
    pub intc_ack_reads: usize,
    /// The z7's STM: STM_CR as written, and the count as (the count at `stm_t0`, when it last started or was written)
    pub stm_cr: u32,
    /// TCKs an injected instruction takes, for a core slower than the scans (a z7 just out of a reset into debug,
    /// G8478): the OSR reads without DEBUG, and the OnCE ignores a CPUSCR write or a Go, until they have passed
    pub slow_tcks: u32,
    busy: u32,
    /// The z7's PIT words: MCR (0xC3FF_0000) and the RTI and timer registers (0xC3FF_00F0..0xC3FF_0140), plain
    /// read/write. 0xC3FF_0004..0xC3FF_00F0 is a hole (a bus error), as on the board (RT1 run 1)
    pub pit: BTreeMap<u32, u32>,
    pub stm_cnt: (u32, crate::clock::Instant),
    /// eTPU_A's CSSR reads so far (the fake's eTPU_A goes round with each one)
    etpu_cssr_reads: usize,
    /// reads of eTPU_A ch1's first frame word (the fake's tooth count)
    etpu_sdm_reads: usize,
    /// A z7 after a plain RESET_B: its OnCE doesn't answer (OSR 0) until the JTAGC selects it again (DB36 D2, G9171)
    pub once_mute: bool,
    /// SDM words written (etpu set), over the fixed ones
    etpu_sdm: BTreeMap<u32, u32>,
    pub msr: u32,
    pub cr: u32,
    /// Where a running core is (it only ever spins)
    pub run_pc: u32,
    pub reset_pc: u32,
    pub in_reset: bool,
    pub reset_pulses: usize,
    /// G9209: a reset the part makes itself (SWT, software, FCCU), with RESET_B never asserted: it comes after this many
    /// OSR captures, running or halted, lasts [`INTERNAL_RESET_CAPTURES`] more, and leaves `internal_reset_rsr` in
    /// SIU_RSR. None: no such reset
    pub internal_reset_in: Option<u32>,
    pub internal_reset_rsr: u32,
    internal_reset_left: u32,
    /// SWT_CR (reset value read on the board after a reset into debug: WEN, SLK set) and the unlock key state
    pub swt_cr: u32,
    swt_keys: u8,
    flash: BTreeMap<u32, u8>,
    sram: BTreeMap<u32, u8>,
    sram_ok: BTreeSet<u32>,
    port: u8,
    pub log: Vec<Vec<u8>>,
    /// The largest request taken: 64 over USB, the engine's 1040 when driven by engine_model
    pub max_request: usize,
    pub cflash: C90,
    pub dflash: C90,
    /// The last load or store a running program made: (address, store)
    last_ea: Option<(u32, bool)>,
    /// and its value and size in bytes, where the fake knows them (D-form and D8 loads and stores)
    last_val: Option<(u32, u32)>,
    /// Instructions run by Go+Exit before the fake gives up (a long flash routine needs more)
    pub run_limit: usize,
    /// Every value an Update-IR loaded into the JTAGC
    pub jtagc_loads: Vec<u32>,
    /// An e200z759n3's OnCE, as the MPC5777C-DEVB showed it 2026-12-04: EDM lives in EDBCR0 (a DBCR0 write doesn't
    /// set it), events go to EDBSR0, IAC/DAC/DBCR0 writes take only while halted, and the JTAGC taking the TAP
    /// back resets EDBCR0 and EDBSR0 (DBCR0's enables stay)
    pub z7: bool,
    pub edbcr0: u32,
    pub edbsr0: u32,
    /// The OnCE JTAG ID to report instead of the core's own (a test's control: a z7 that says it's a z0h)
    pub jtag_id: Option<u32>,
    /// Nexus 3 read/write access (e200_nexus.rs): the select a first DR pass made, RWCS's control bits, RWA, a
    /// read's words not yet taken from RWD, a write's words given so far, and the status bits
    nexus_sel: Option<(u8, bool)>,
    rw_ctl: u32,
    rw_addr: u32,
    rw_out: Vec<u32>,
    rw_in: Vec<u32>,
    rw_dv: bool,
    rw_err: bool,
    /// Nexus accesses made (a test checks the core wasn't needed for them)
    pub nexus_accesses: usize,
    /// Halts asked of the running core through OCR[DR]
    pub halts: usize,
    /// EDBCR0 writes the active core's OnCE took (G9535: a read-only view makes none)
    pub edbcr0_writes: usize,
    /// IAC writes dropped even while halted (a test's stand-in for the MPC5777C's one unexplained refusal)
    pub iac_refused: bool,
    /// The MPC5777C's C55 flash controller (z7 only): see [`C55`]
    pub c55: C55,
    /// The z7's PC FIFO (CRM §12.4.10): the last eight change-of-flow targets, the slot the next one goes to (the
    /// oldest), and the copy of that pointer an OCMD selecting the FIFO takes
    pub pcfifo: [u32; 8],
    pcfifo_ptr: usize,
    pcfifo_tmp: usize,
    /// DBCR3 and DBCNT (z7, CONFIG mode only: one 32-bit counter on Counter 1's enables)
    pub dbcr3: u32,
    pub dbcnt: u32,
    /// DBCR1, DBCR4-6 and IAC5-8 (z7), stored only: no IAC5-8 events or IAC/DAC compare modes from them here
    pub dregs: BTreeMap<u16, u32>,
    /// The Nexus 3 registers past the read/write access ones (DC1, WT, DTC, DTSA1, DTEA1, DTSTC), by index
    pub nexus_regs: BTreeMap<u8, u32>,
    /// A test's stand-ins for the board's counter moving while the core runs: DBCNT down this much at each read,
    /// or (a control) up by one
    pub dbcnt_tick_on_read: u32,
    pub dbcnt_up_on_read: bool,
    /// The MPC5777C's second core (z7 only): its half of the state while Core0's is the one in the fields above
    /// (`active` 0), or Core0's while ACCESS_AUX_ONCE_1 has swapped Core1 in (`active` 1). ACCESS_AUX_PAR (`par`)
    /// gives every OCMD and DR update to both, Core0's OSR on TDO
    pub core1: Option<Box<CoreRegs>>,
    pub active: u8,
    par: bool,
    /// Core1 held in reset, as the DEVB's stock image leaves it (OSR 0x241): its OSR says RESET and it won't halt
    pub core1_held: bool,
    /// a core on a very slow clock (SIU_SYSDIV /16, P159): a stuffed instruction never completes, until a pin reset
    pub sick: bool,
    /// the eTPU switched off, as the DEVB's stock image leaves it: every read of its host registers bus-errors
    pub etpu_off: bool,
    /// SDM words (bus addresses) whose ECC is bad, as never-written SDM is after power-on (P297): a read bus-errors
    /// and sets the module's MESR DNCERR, which reads back until a w1c (EC50b, G9526)
    pub sdm_bad: Vec<std::ops::Range<u32>>,
    /// MESR of eTPU_A/B and eTPU_C
    pub etpu_mesr: [u32; 2],
    /// Address ranges an image's MPU table leaves out: a Nexus access there bus-errors, as the debugger has Core0's
    /// rights (G8082; MP25: devb_crc's table, W9341)
    pub mpu_refused: Vec<(u32, u32)>,
}

/// One core's half of the fake: its OnCE, registers, where it runs, and its Nexus 3 access
#[derive(Default)]
pub struct CoreRegs {
    pub ocmd: u16,
    pub ocr: u32,
    pub dbcr0: u32,
    pub dbsr: u32,
    pub iac: [u32; 4],
    pub dac: [u32; 2],
    /// DBCR2: DAC12M (range mode) and the DVC fields (DVCnM, DVCnBE) mean something here
    pub dbcr2: u32,
    /// DVC1-2, 64 bits (B0 the most significant byte, the doubleword's byte 0)
    pub dvc: [u64; 2],
    pub debug: bool,
    pub err: bool,
    pub cpuscr: Cpuscr,
    pub gpr: [u32; 32],
    pub sprs: BTreeMap<u32, u32>,
    pub msr: u32,
    pub cr: u32,
    pub run_pc: u32,
    pub edbcr0: u32,
    pub edbsr0: u32,
    pub halts: usize,
    /// EDBCR0 writes this core's OnCE took (G9535: a read-only view makes none)
    pub edbcr0_writes: usize,
    pub pcfifo: [u32; 8],
    pub pcfifo_ptr: usize,
    pub pcfifo_tmp: usize,
    pub dbcr3: u32,
    pub dbcnt: u32,
    pub tlb1: BTreeMap<u32, [u32; 4]>,
    pub nexus_sel: Option<(u8, bool)>,
    pub rw_ctl: u32,
    pub rw_addr: u32,
    pub rw_out: Vec<u32>,
    pub rw_in: Vec<u32>,
    pub rw_dv: bool,
    pub rw_err: bool,
    pub nexus_regs: BTreeMap<u8, u32>,
    pub last_ea: Option<(u32, bool)>,
    pub last_val: Option<(u32, u32)>,
}

/// The fake keeps the z7's performance monitor registers in `sprs` at this plus the PMR number
pub const PMR_KEY: u32 = 0x1_0000;

/// OSR captures a [`FakeE200::internal_reset_in`] reset lasts
const INTERNAL_RESET_CAPTURES: u32 = 3;
/// SIU_RSR (RM §8.2.2), where an internal reset leaves its flags
const SIU_RSR: u32 = 0xC3F9_000C;

/// Where the fake's Core1 spins (`e_b .`), out of reset
pub const CORE1_PC: u32 = 0x4001_0800;

/// The MPC5777C C55FMC as flash_c55.rs drives it (RM Rev. 8 ch. 26), and what the DEVB showed 2026-12-04: an
/// interlock write latches the address; a read of the array before EHV drops the data written so far, so the
/// program that follows writes all ones (TDM_LFPAR still names the address). Programming over data leaves the AND
/// unless the block's OPP2 bit is set (over-program protection: PEG clear). Whether the DEVB takes an over-program
/// with OPP clear is ecc-inject's question, not a known.
/// No ECC: the AND reads back clean. The array is the fake's own flash map.
#[derive(Debug, Clone)]
pub struct C55 {
    pub mcr: u32,
    pub lock0: u32,
    pub lock2: u32,
    pub sel0: u32,
    pub sel2: u32,
    pub opp2: u32,
    pub lcstat: u32,
    pub lfpar: u32,
    /// The words written since PGM or ERS rose: (address, word)
    pub buf: Vec<(u32, u32)>,
    pub programs: usize,
    pub erases: usize,
    /// MCR reads that still show DONE clear after EHV rises (the operation's time); `busy_left` counts them down
    pub busy: u32,
    pub busy_left: u32,
    /// The most MCR reads one operation took to show DONE
    pub polls_max: u32,
}

impl Default for C55 {
    fn default() -> Self {
        C55 { mcr: 0x600, lock0: 0xBFFF_FFFF, lock2: 0xFFFF_FFFF, sel0: 0, sel2: 0, opp2: 0, lcstat: 0x8000_0003, lfpar: 0, buf: vec![], programs: 0, erases: 0, busy: 0, busy_left: 0, polls_max: 0 }
    }
}

fn c55_block(a: u32) -> Option<(u8, u32, u32, u32)> {
    // (register, bit, base, size)
    match a {
        0x0000_0000..=0x0000_FFFF => Some((0, 1 << 16, 0, 0x1_0000)),
        0x0001_0000..=0x0001_FFFF => Some((0, 1 << 17, 0x1_0000, 0x1_0000)),
        0x0002_0000..=0x0002_FFFF => Some((0, 1, 0x2_0000, 0x1_0000)),
        0x0003_0000..=0x0003_FFFF => Some((0, 2, 0x3_0000, 0x1_0000)),
        0x0080_0000..=0x00FF_FFFF => {
            let k = (a - 0x0080_0000) / 0x4_0000;
            Some((2, 1 << k, 0x0080_0000 + k * 0x4_0000, 0x4_0000))
        }
        _ => None,
    }
}

impl Default for FakeE200 {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeE200 {
    pub fn new() -> Self {
        let mut f = FakeE200 {
            jtagc_capture: e200::JTAGC_IR_CAPTURE,
            state: TapState::Reset,
            once_owns: false,
            client: None,
            client_nexus: false,
            client_sel: None,
            client_regs: BTreeMap::new(),
            etpu_csc: BTreeMap::new(),
            etpu: [((crate::e200_etpu::IR_NDEDI, 2), FakeEtpu::running(0x0200)), ((crate::e200_etpu::IR_NDEDI, 3), FakeEtpu::running(0)), ((crate::e200_etpu::IR_NSEDI, 0xA), FakeEtpu::running(0))].into_iter().collect(),
            client_bus: None,
            paused: false,
            jtagc_ir: e200::IR_IDCODE,
            ocmd: 0x202,
            shift: vec![],
            ocr: 0,
            dbcr0: 0,
            dberc0: 0,
            dbsr: 0x1000_0000,
            iac: [0; 4],
            dac: [0; 2],
            dbcr2: 0,
            dvc: [0; 2],
            debug: false,
            err: false,
            cpuscr: Cpuscr::default(),
            gpr: [0; 32],
            sprs: BTreeMap::new(),
            msr: 0x0000_0000,
            cr: 0,
            run_pc: 0x3000,
            reset_pc: 0x3000,
            in_reset: false,
            reset_pulses: 0,
            internal_reset_in: None,
            internal_reset_rsr: 0,
            internal_reset_left: 0,
            swt_cr: 0x8000_011B,
            swt_keys: 0,
            flash: BTreeMap::new(),
            sram: BTreeMap::new(),
            sram_ok: BTreeSet::new(),
            port: 0,
            log: vec![],
            max_request: 64,
            cflash: C90::cflash(),
            dflash: C90::dflash(),
            last_ea: None,
            last_val: None,
            run_limit: 100_000,
            jtagc_loads: vec![],
            z7: false,
            edbcr0: 0,
            edbsr0: 0,
            jtag_id: None,
            nexus_sel: None,
            rw_ctl: 0,
            rw_addr: 0,
            rw_out: vec![],
            rw_in: vec![],
            rw_dv: false,
            rw_err: false,
            nexus_accesses: 0,
            halts: 0,
            edbcr0_writes: 0,
            iac_refused: false,
            tlb1: BTreeMap::new(),
            // SIU_LOCKSTEP LSE 1: the DEVB's DCF turns lockstep on (session H's P40)
            siu: BTreeMap::from([(0xC3F9_09D7, 1)]),
            // NCF_S1 as the DEVB reads after a reset: NCF 42 (Core1 held in reset) and 43 (ERROR_IN, always); the
            // configuration at its reset values (RM Table 62-1)
            fccu: [(0xC3F8_0084, 0x0000_0C00), (0xC3F8_004C, 0x2200_2000), (0xC3F8_0094, 0x0000_5040), (0xC3F8_00B4, 0xFFFF), (0xC3F8_00B8, 6)].into_iter().collect(),
            siu_held: BTreeMap::new(),
            siu_wires: vec![],
            // PSR8 PRI 3 Core0, PSR9 PRI 5 Core1, PSR11 PRI 2 Core0, PSR300 PRI 2 PRC_SEL 2; SSCIR1 CLR; CPR Core1 15
            intc: [(0xFFF4_8000, 1), (0xFFF4_800C, 0xF), (0xFFF4_8020, 0x0001_0000), (0xFFF4_8048, 0x0345_0002), (0xFFF4_816C, 0x8200_0000)].into_iter().collect(),
            intc_ack_reads: 0,
            stm_cr: 0,
            slow_tcks: 0,
            busy: 0,
            pit: BTreeMap::new(),
            stm_cnt: (0, crate::clock::Instant::now()),
            etpu_cssr_reads: 0,
            etpu_sdm_reads: 0,
            once_mute: false,
            etpu_sdm: BTreeMap::new(),
            c55: C55::default(),
            pcfifo: [0; 8],
            pcfifo_ptr: 0,
            pcfifo_tmp: 0,
            dbcr3: 0,
            dbcnt: 0,
            dregs: BTreeMap::new(),
            nexus_regs: BTreeMap::new(),
            dbcnt_tick_on_read: 0,
            dbcnt_up_on_read: false,
            core1: None,
            core1_held: false,
            sick: false,
            etpu_off: false,
            sdm_bad: vec![],
            etpu_mesr: [0; 2],
            mpu_refused: vec![],
            active: 0,
            par: false,
        };
        f.gpr[31] = 0x5A5A_5A5A;
        f.sprs.insert(e200::spr::PVR, PVR);
        f.sprs.insert(e200::spr::SVR, SVR);
        // e_b . at the entry
        f.poke_be(0x3000, &[0x78, 0, 0, 0]);
        f
    }

    /// Swap the per-core state with the other core's (z7 with a Core1 only)
    fn swap_core(&mut self) {
        let Some(mut o) = self.core1.take() else { return };
        macro_rules! sw { ($($f:ident),*) => { $(std::mem::swap(&mut self.$f, &mut o.$f);)* } }
        sw!(ocmd, ocr, dbcr0, dbsr, iac, dac, dbcr2, dvc, debug, err, cpuscr, gpr, sprs, msr, cr, run_pc, edbcr0, edbsr0, halts, edbcr0_writes, pcfifo, pcfifo_ptr, pcfifo_tmp, dbcr3, dbcnt, tlb1, nexus_sel, rw_ctl, rw_addr, rw_out, rw_in, rw_dv, rw_err, nexus_regs, last_ea, last_val);
        self.core1 = Some(o);
        self.active ^= 1;
    }

    /// Make `core`'s state the one in the fields (Core1 only if there is one)
    pub fn select(&mut self, core: u8) {
        if self.active != core && self.core1.is_some() {
            self.swap_core();
        }
    }

    /// Run `f` on the active core, and with ACCESS_AUX_PAR on the other one too
    fn each_core(&mut self, f: impl Fn(&mut Self)) {
        f(self);
        if self.par && self.core1.is_some() {
            self.swap_core();
            f(self);
            self.swap_core();
        }
    }

    /// Core1's state, Core0 put back in the fields first (z7 only)
    pub fn core1(&mut self) -> &mut CoreRegs {
        self.select(0);
        self.core1.as_mut().expect("a z7 fake has a Core1")
    }

    pub fn running(&self) -> bool {
        !self.debug && !self.in_reset
    }

    /// A z7 fake (see [`FakeE200::z7`])
    /// The MPC5777C-DEVB as the fake has it: two board nets on SIU pads, ETPUA0 (PCR 114) held high and TCRCLKA
    /// (PCR 113) held low, the rest floating
    /// and its clocks as the bench read them 2026-12-05: SIU_SYSDIV 0x04003110 (the system clock on PLL0, PLL1 from
    /// PLL0's PHI1), PCSIFR 0x7, PLL0 40 MHz x 10 / 2 / 4, PLL1 x 10 / 2 / 5 with the dithered fraction on; the STM
    /// counts 25 MHz (plat_clk) once started
    pub fn new_z7() -> Self {
        let mut f = FakeE200 { z7: true, siu_held: BTreeMap::from([(114, true), (113, false)]), ..Self::new() };
        let mut c1 = CoreRegs { ocmd: 0x202, dbsr: 0x1000_0000, run_pc: CORE1_PC, ..Default::default() };
        c1.sprs.insert(e200::spr::PVR, PVR);
        c1.sprs.insert(e200::spr::SVR, SVR);
        // PIR: each core its own, Core0 0 (PIR39, G9174), Core1 1 (P42/P196); the z7's Core0 has 0 from new() (G9205)
        c1.sprs.insert(e200::spr::PIR, 1);
        f.core1 = Some(Box::new(c1));
        // an RCHW at the BAM's second place (VLE, BOOTID 0x5A) and its image: `e_b .` at the start address
        f.poke_be(0x0002_0000, &[0x01, 0x5A, 0, 0, 0x00, 0x02, 0x00, 0x08, 0x78, 0, 0, 0]);
        f.poke_be(CORE1_PC, &[0x78, 0, 0, 0, 0x78, 0, 0, 0]);
        // SIU_HLT2 as stock leaves it: the STCU2 halted (bit 0x2000), which `safety` reads before the STCU2 (SP30b)
        for (a, w) in [(0xC3F9_09A0u32, 0x0400_3110u32), (0xC3F9_09DC, 0x7), (0xC3F9_09BC, 0x8000_E333)] {
            for i in 0..4 {
                f.siu.insert(a + i, (w >> (24 - 8 * i)) as u8);
            }
        }
        f
    }

    /// The z7's STM count now (25 MHz while TEN)
    fn stm_now(&self) -> u32 {
        let (c, t) = self.stm_cnt;
        if self.stm_cr & 1 == 0 { c } else { c.wrapping_add((t.elapsed().as_secs_f64() * 25e6) as u32) }
    }

    /// The eTPU engines' host registers, z7 only, for `etpu profile`: eTPU_A busy, its CSSR going round ch1, ch1,
    /// ch2, idle with each read (ch1 runs function 1, ch2 function 0, in CnCR CFS), ch2 waiting (CPSSR) on every read;
    /// eTPU_B and eTPU_C idle. Words only; None: not theirs
    fn etpu_bus_load(&mut self, a: u32, n: u32) -> Option<Option<u32>> {
        // SDM_AB (etpu params): ch1's frame (CPBA 0x40) at 0xC3FC_8200, its first byte going up with each read of it
        // (a tooth count), the next words fixed; the rest of SDM 0
        if (0xC3FC_8000..0xC3FC_C000).contains(&a) || (0xFFE0_8000..0xFFE0_A000).contains(&a) {
            if self.etpu_off || n != 4 || !a.is_multiple_of(4) {
                return Some(None);
            }
            if self.sdm_bad.iter().any(|r| r.contains(&a)) {
                self.etpu_mesr[(a >= 0xFFE0_0000) as usize] |= 0x8000;
                return Some(None);
            }
            if let Some(&w) = self.etpu_sdm.get(&a) {
                return Some(Some(w));
            }
            return Some(Some(match a {
                0xC3FC_8200 => {
                    self.etpu_sdm_reads += 1;
                    (self.etpu_sdm_reads as u32 & 0xFF) << 24 | 0x00AB_CDEF
                }
                0xC3FC_8204 => 0x3C00_0102,
                0xC3FC_8234 => 0x0102_0304,
                // eTPU_C ch2's INJ frame (CPBA 0x94) as P271's stalled image left it on the DEVB (ES38, ES39, G9201)
                0xFFE0_84A0 => 0x0200_04C8,
                0xFFE0_84A4 => 0x0200_04D0,
                0xFFE0_84A8 => 0x0100_04E0,
                _ => 0,
            }));
        }
        let base = match a {
            0xC3FC_0000..=0xC3FC_0FFF => 0xC3FC_0000,
            0xFFE0_0000..=0xFFE0_0FFF => 0xFFE0_0000,
            _ => return None,
        };
        if self.etpu_off || n != 4 || !a.is_multiple_of(4) {
            return Some(None);
        }
        let ab = base == 0xC3FC_0000;
        Some(Some(match a - base {
            0x290 if ab => {
                self.etpu_cssr_reads += 1;
                [2, 2, 4, 0][(self.etpu_cssr_reads - 1) % 4]
            }
            0x280 if ab => 4,
            0x120 => self.etpu_mesr[!ab as usize],
            0x410 if ab => 0x3001_0040,
            0x420 if ab => 0x3000_0050,
            // eTPU_C ch2: INJ (CFS 4), CPBA 0x94, as on the DEVB with P271's image (G9201)
            0x420 => 0x2104_0094,
            _ => 0,
        }))
    }

    /// PLLDIG and the STM, z7 only: words; None: not theirs; Some(None): PLLDIG's reserved words (a bus error)
    fn z7_clock_load(&self, a: u32, n: u32) -> Option<Option<u32>> {
        let w = match a & !3 {
            0xFFE7_4000 | 0xFFE7_4020 => 0x0000_0300,
            0xFFE7_4004 | 0xFFE7_4024 => 0x0000_0004,
            0xFFE7_4008 => 0x2004_200A,
            0xFFE7_4028 => 0x0005_000A,
            0xFFE7_402C => 0,
            0xFFE7_4030 => 0x4000_0000,
            0xFFE7_400C..=0xFFE7_401C => return Some(None),
            0xFFF3_C000 => self.stm_cr,
            0xFFF3_C004 => self.stm_now(),
            _ => return None,
        };
        let sh = 8 * (4 - n - (a & 3));
        Some(Some((w >> sh) & if n == 4 { u32::MAX } else { (1 << (8 * n)) - 1 }))
    }

    fn edm(&self) -> bool {
        if self.z7 { self.edbcr0 & e200::edbcr0::EDM != 0 } else { self.dbcr0 & dbcr0::EDM != 0 }
    }

    fn event(&mut self, bit: u32) {
        if self.z7 {
            self.edbsr0 |= bit;
        } else {
            self.dbsr |= bit;
        }
    }

    /// Bytes into flash or SRAM (SRAM words written this way count as initialised)
    pub fn poke_be(&mut self, addr: u32, b: &[u8]) {
        for (i, &x) in b.iter().enumerate() {
            let a = addr + i as u32;
            if (SRAM..SRAM + SRAM_LEN).contains(&a) {
                self.sram.insert(a, x);
                self.sram_ok.insert(a & !3);
            } else {
                self.flash.insert(a, x);
            }
        }
    }

    fn is_flash(&self, a: u32) -> bool {
        if self.z7 {
            // the MPC5777C's LowMid, UTest, High and Large (RM Table 4-2)
            return a < 0x0004_0000 || (0x0040_0000..0x0040_4000).contains(&a) || (0x0060_0000..0x0060_8000).contains(&a) || (0x0080_0000..0x0100_0000).contains(&a);
        }
        a < 0x0010_0000 || (0x0020_0000..0x0020_4000).contains(&a) || (0x0040_0000..0x0040_4000).contains(&a) || (0x0080_0000..0x0081_0000).contains(&a) || (0x00C0_0000..0x00C0_4000).contains(&a)
    }

    /// The C55's registers, PASS_LCSTAT and TDM_LFPAR, and reads of the array during a program; None: not the C55's
    /// The SIU's PCR (0x40 + 2n), GPDO (0x600 + n) and GPDI (0xE00 + n) for pad n, z7 only
    fn siu_load(&mut self, a: u32, n: u32) -> Option<u32> {
        // up to the IMUX registers (0x1200-0x1230), which read 0 as after reset
        if !(0xC3F9_0000..0xC3F9_1234).contains(&a) {
            return None;
        }
        let mut v = 0u32;
        for i in 0..n {
            let x = a + i;
            let b = if (0xC3F9_0E00..0xC3F9_1000).contains(&x) {
                let pad = x - 0xC3F9_0E00;
                let pcr = (self.siu.get(&(0xC3F9_0040 + 2 * pad)).copied().unwrap_or(0) as u16) << 8 | self.siu.get(&(0xC3F9_0041 + 2 * pad)).copied().unwrap_or(0) as u16;
                let pcr_of = |p: u32| (self.siu.get(&(0xC3F9_0040 + 2 * p)).copied().unwrap_or(0) as u16) << 8 | self.siu.get(&(0xC3F9_0041 + 2 * p)).copied().unwrap_or(0) as u16;
                let wired = self.siu_wires.iter().filter_map(|&(a, b)| if a == pad { Some(b) } else if b == pad { Some(a) } else { None }).find(|&q| pcr_of(q) & 0x200 != 0);
                let lvl = match self.siu_held.get(&pad) {
                    Some(&h) => h,
                    None if wired.is_some() => self.siu.get(&(0xC3F9_0600 + wired.unwrap())).copied().unwrap_or(0) & 1 != 0,
                    None if pcr & 0x200 != 0 => self.siu.get(&(0xC3F9_0600 + pad)).copied().unwrap_or(0) & 1 != 0,
                    None if pcr & 0x2 != 0 => pcr & 0x1 != 0,
                    None => false,
                };
                lvl as u8
            } else if (0xC3F9_09C0..0xC3F9_09C4).contains(&x) || (0xC3F9_09A8..0xC3F9_09AC).contains(&x) {
                // SIU_HLTACK2 acks SIU_HLT2 at once (G9211), SIU_HLTACK1 SIU_HLT1 (G9401)
                self.siu.get(&(x - 4)).copied().unwrap_or(0)
            } else {
                self.siu.get(&x).copied().unwrap_or(0)
            };
            v = v << 8 | b as u32;
        }
        Some(v)
    }

    fn c55_load(&mut self, a: u32, n: u32) -> Option<Option<u32>> {
        let c = &mut self.c55;
        let v = match a {
            0xFFFE_8000 if c.busy_left > 0 => {
                c.busy_left -= 1;
                c.polls_max = c.polls_max.max(c.busy - c.busy_left);
                c.mcr & !0x600
            }
            0xFFFE_8000 => c.mcr,
            0xFFFE_8010 => c.lock0,
            0xFFFE_8018 => c.lock2,
            0xFFFE_8038 => c.sel0,
            0xFFFE_8040 => c.sel2,
            0xFFFE_8080 | 0xFFFE_8084 | 0xFFFE_808C => 0,
            0xFFFE_8088 => c.opp2,
            0xFFFF_4000 => c.lcstat,
            0xFFF1_8004 => c.lfpar,
            _ if (0xFFFE_8000..0xFFFE_8100).contains(&a) => 0,
            _ => {
                if c.mcr & 0x10 != 0 && c55_block(a).is_some() && c.mcr & 1 == 0 {
                    // the DEVB: a read of the array between the interlock write and EHV loses the data
                    for w in c.buf.iter_mut() {
                        w.1 = 0xFFFF_FFFF;
                    }
                }
                return None;
            }
        };
        if n != 4 {
            return Some(None);
        }
        Some(Some(v))
    }

    fn c55_store(&mut self, a: u32, n: u32, v: u32) -> Option<bool> {
        if (0xFFFE_8000..0xFFFE_8100).contains(&a) {
            if n != 4 {
                return Some(false);
            }
            let c = &mut self.c55;
            match a - 0xFFFE_8000 {
                0x00 => {
                    let (was, now) = (c.mcr, (c.mcr & !0x1F) | (v & 0x1F));
                    if (now & 0x14) != (was & 0x14) && now & 1 == 0 {
                        c.buf.clear();
                    }
                    c.mcr = now;
                    if was & 1 == 0 && now & 1 != 0 {
                        self.c55_run();
                    }
                }
                0x10 if self.c55.mcr & 0x15 == 0 => self.c55.lock0 = (v & !0x8000_0000) | (self.c55.lock0 & 0x8000_0000),
                0x18 if self.c55.mcr & 0x15 == 0 => self.c55.lock2 = v,
                0x38 => self.c55.sel0 = v,
                0x40 => self.c55.sel2 = v,
                _ => {}
            }
            return Some(true);
        }
        if c55_block(a).is_some() && self.c55.mcr & 0x14 != 0 {
            if n != 4 {
                return Some(false);
            }
            if self.c55.buf.is_empty() {
                self.c55.lfpar = a;
            }
            self.c55.buf.push((a, v));
            return Some(true);
        }
        if c55_block(a).is_some() {
            // the array isn't written by a store outside a program sequence
            return Some(false);
        }
        None
    }

    /// EHV rose: run the program or erase now, and set DONE and PEG
    fn c55_run(&mut self) {
        let c = self.c55.clone();
        let locked = |a: u32| match c55_block(a) {
            Some((0, bit, ..)) => c.lock0 & bit != 0,
            Some((_, bit, ..)) => c.lock2 & bit != 0,
            None => true,
        };
        let mut peg = !c.buf.is_empty();
        if c.mcr & 0x10 != 0 {
            for &(a, w) in &c.buf {
                if locked(a) {
                    peg = false;
                    continue;
                }
                for i in 0..4 {
                    let x = a + i;
                    let old = *self.flash.get(&x).unwrap_or(&0xFF);
                    let new = (w >> (8 * (3 - i))) as u8;
                    if old != 0xFF && new != 0xFF && c55_block(a).is_some_and(|(r, bit, ..)| r == 2 && c.opp2 & bit != 0) {
                        peg = false;
                        continue;
                    }
                    self.flash.insert(x, old & new);
                }
            }
            self.c55.programs += 1;
        } else if c.mcr & 0x04 != 0 {
            let mut any = false;
            for b in [0x0u32, 0x1_0000, 0x2_0000, 0x3_0000].into_iter().chain((0..32).map(|k| 0x0080_0000 + k * 0x4_0000)) {
                let (reg, bit, base, size) = c55_block(b).unwrap();
                let sel = if reg == 0 { c.sel0 } else { c.sel2 };
                if sel & bit == 0 {
                    continue;
                }
                if locked(b) {
                    peg = false;
                    continue;
                }
                any = true;
                let keys: Vec<u32> = self.flash.range(base..base + size).map(|(k, _)| *k).collect();
                for k in keys {
                    self.flash.remove(&k);
                }
            }
            peg &= any;
            self.c55.erases += 1;
        }
        self.c55.buf.clear();
        self.c55.busy_left = self.c55.busy;
        self.c55.mcr = (self.c55.mcr & !0x600) | 0x400 | if peg { 0x200 } else { 0 };
    }

    /// The FCCU (RM ch. 62), as much as Dory uses: an operation on CTRL finishes at once (OPS 3); OP1 enters CONFIG
    /// with TRANS_LOCK 0xBC and the OP1 key in CTRLK, OP2 with its key leaves it, OP3 latches the state into STAT; the
    /// configuration registers take writes only in CONFIG; NCFF sets the NCF's status bit and, if it's enabled, moves
    /// to ALARM (timeout enabled; ALRM_STAT with IRQ_ALARM_EN) or FAULT; NCF_S0/1 are write 1 to clear (the NCFK key
    /// isn't checked), and with no enabled NCF left set the state goes back to Normal. The state is kept at +0x1FC.
    fn fccu_store(&mut self, a: u32, v: u32) {
        const B: u32 = 0xC3F8_0000;
        const STATE: u32 = B + 0x1FC;
        let g = |m: &BTreeMap<u32, u32>, o: u32| m.get(&(B + o)).copied().unwrap_or(0);
        let state = g(&self.fccu, 0x1FC);
        let o = a - B;
        let config_reg = matches!(o, 0x1C..=0x54 | 0x94..=0x98 | 0xA4..=0xA8 | 0xB4 | 0xFC..=0x100 | 0x10C..=0x110 | 0x11C..=0x120);
        if config_reg && state != 1 {
            return;
        }
        match o {
            0x00 => {
                let op = v & 0x1F;
                let key = g(&self.fccu, 0x04);
                let next = match op {
                    1 if g(&self.fccu, 0xF0) == 0xBC && key == 0x9137_56AF => Some(1),
                    2 if state == 1 && key == 0x825A_132B => Some(0),
                    _ => None,
                };
                if let Some(s) = next {
                    self.fccu.insert(STATE, s);
                }
                if op == 3 {
                    let s = g(&self.fccu, 0x1FC);
                    self.fccu.insert(B + 0xC0, s);
                }
                self.fccu.insert(a, (v & !0xC0) | 0xC0);
            }
            0x80 | 0x84 => {
                let old = self.fccu.get(&a).copied().unwrap_or(0);
                self.fccu.insert(a, old & !v);
                self.fccu_settle();
            }
            0xDC => {
                let n = v & 0x7F;
                let (bank, bit) = (4 * (n / 32), 1u32 << (n % 32));
                let s = g(&self.fccu, 0x80 + bank);
                self.fccu.insert(B + 0x80 + bank, s | bit);
                if g(&self.fccu, 0x94 + bank) & bit != 0 && state != 1 {
                    let alarm = g(&self.fccu, 0xA4 + bank) & bit != 0;
                    self.fccu.insert(STATE, if alarm { 2 } else { 3 });
                    if alarm && g(&self.fccu, 0xFC + bank) & bit != 0 {
                        let i = g(&self.fccu, 0xE0);
                        self.fccu.insert(B + 0xE0, i | 2);
                    }
                }
            }
            _ => {
                self.fccu.insert(a, v);
            }
        }
    }

    /// Back to Normal from ALARM or FAULT once no enabled NCF is set
    fn fccu_settle(&mut self) {
        const B: u32 = 0xC3F8_0000;
        let g = |m: &BTreeMap<u32, u32>, o: u32| m.get(&(B + o)).copied().unwrap_or(0);
        if !matches!(g(&self.fccu, 0x1FC), 2 | 3) {
            return;
        }
        if (0..2).all(|k| g(&self.fccu, 0x80 + 4 * k) & g(&self.fccu, 0x94 + 4 * k) == 0) {
            self.fccu.insert(B + 0x1FC, 0);
            let i = g(&self.fccu, 0xE0);
            self.fccu.insert(B + 0xE0, i & !2);
        }
    }

    /// A load the core itself makes (an instruction run in debug): on the z7, one from a reserved offset of a
    /// peripheral block machine-checks it as H's P461 saw at FlexCAN_A +0x0C (G9566); in tests a stop
    fn core_load(&mut self, a: u32, n: u32) -> Option<u32> {
        if self.z7 && crate::e200::reserved_5777c(a, n).iter().map(|(x, y)| y - x).sum::<u32>() == n {
            if strict_fake() {
                panic!("G9566: a core load at {a:#010x}, a reserved offset (no register in the SVD): the chip machine-checks (P461)");
            }
            return None;
        }
        self.load(a, n)
    }

    fn load(&mut self, a: u32, n: u32) -> Option<u32> {
        if self.z7 {
            // G9831: FlexCAN RXFIR's ECC RAM word as at power-on (nothing in the fake writes it): a host read fails ECC,
            // a bus error here (the core's load a machine check, P514). Dory reads it only on --raw or by name in
            // `periph`, so in tests a read without that stops
            if let Some((r, b, w, _)) = crate::e200::flexcan_no_read_5777c(a, n as u64).filter(|x| crate::e200::flexcan_ram_part(x.2)) {
                if strict_fake() && !crate::e200::raw_reads() {
                    panic!("G9831: a read at {a:#010x}, {b} {w} ({r:#010x}): its ECC RAM word unwritten since power-on, the chip machine-checks (P514, G9845)");
                }
                return None;
            }
            if !on_map_5777c(a, n, "read") || self.halted_5777c(a, "read").is_some() || cse_5777c(a, "read") || reserved_access(a, n, "read") {
                return None;
            }
            if self.mpu_refused.iter().any(|&(lo, hi)| (lo..hi).contains(&a)) {
                return None;
            }
            // SIU_MIDR as the DEVB reads it (ID50, G9529): MPC5777, 516-pin, mask 3N45H
            if a == 0xC3F9_0004 && n == 4 {
                return Some(0x5777_E010);
            }
            if let Some(v) = self.c55_load(a, n) {
                return v;
            }
            if let Some(v) = self.siu_load(a, n) {
                return Some(v);
            }
            // the STCU2 (0xC3FF_4000): a bus error while SIU_HLT2 halts it (bit 0x2000, stock), else ERR_STAT 0x108
            // (RFSF + WDTO, as H's P251 read after a power-on) and 0 elsewhere (G9211)
            if (0xC3FF_4000..0xC3FF_4100).contains(&a) {
                let halted = self.siu.get(&0xC3F9_09BE).copied().unwrap_or(0) & 0x20 != 0;
                return (!halted && n == 4 && a.is_multiple_of(4)).then_some(if a == 0xC3FF_4024 { 0x108 } else { 0 });
            }
            if (0xC3F8_0000..0xC3F8_0200).contains(&a) {
                return (n == 4 && a.is_multiple_of(4)).then(|| self.fccu.get(&a).copied().unwrap_or(0));
            }
            if let Some(v) = self.etpu_bus_load(a, n) {
                return v;
            }
            if (0xC3FF_0000..0xC3FF_4000).contains(&a) {
                return (n == 4 && Self::pit_reg(a)).then(|| self.pit.get(&a).copied().unwrap_or(0));
            }
            if (0xFFF4_8000..0xFFF4_8240).contains(&a) {
                // an IACKR/EOIR read is counted and bus-errors here, so a test sees one
                if (0xFFF4_8010..0xFFF4_8020).contains(&a) {
                    self.intc_ack_reads += 1;
                    return None;
                }
                return (n == 4 && a.is_multiple_of(4)).then(|| self.intc.get(&a).copied().unwrap_or(0));
            }
            // FlexCAN A-D's memory error words (safety's ECC report, G8870) at their reset values: MECR 0x800C_0080, the
            // reports 0; the rest of FlexCAN isn't in the fake
            if [0xFFFC_0000u32, 0xFFFC_4000, 0xC3E6_0000, 0xC3E6_4000].iter().any(|b| (b + 0xAE0..b + 0xB00).contains(&a)) {
                return (n == 4 && a.is_multiple_of(4)).then_some(if a & 0xFFF == 0xAE0 { 0x800C_0080 } else { 0 });
            }
            // the rest of FlexCAN_A: its documented registers as after reset (MCR 0x5980_000F: MDIS, FRZ, HALT, NOTRDY...,
            // the rest 0), its reserved offsets a bus error over Nexus (a core load there machine-checks, `core_load`: G9566)
            if (0xFFFC_0000..0xFFFC_0B00).contains(&a) {
                return (n == 4 && a.is_multiple_of(4) && crate::e200::reserved_5777c(a, 4).is_empty()).then_some(if a == 0xFFFC_0000 { 0x5980_000F } else { 0 });
            }
            // XBIC, PCU and SSCM as the DEVB read them on stock (SP30/SP30b 2026-12-07); the PCU's and SSCM's gaps bus-error
            if (0xFFF0_8000..0xFFF0_8010).contains(&a) {
                return (n == 4 && a.is_multiple_of(4)).then_some(if a == 0xFFF0_8000 { 0xFFFF_0000 } else { 0 });
            }
            if (0xFFF5_0000..0xFFF5_4000).contains(&a) {
                let w = match a - 0xFFF5_0000 {
                    0 => Some(0x0300_0000),
                    0x10 | 0x14 | 0x20 | 0x24 | 0x30 | 0x34 => Some(0),
                    _ => None,
                };
                return if n == 4 { w } else { None };
            }
            if (0xFFFF_8000..0xFFFF_8020).contains(&a) {
                let w = match a - 0xFFFF_8000 {
                    0 => Some(0x0E70_0020),
                    4 | 0xC | 0x10 => Some(0),
                    _ => None,
                };
                return if n == 4 { w } else { None };
            }
            // eDMA_A/B as after reset (e200 edma): CR's group priorities, everything else 0
            if (0xFFF4_4000..0xFFF4_5800).contains(&a) || (0xFFF5_4000..0xFFF5_5800).contains(&a) {
                return (n == 4 && a.is_multiple_of(4)).then_some(if a & 0xFFFF == 0x4000 { 0xE400 } else { 0 });
            }
            // ERM, PMC and the CMUs read as a clean part (e200 safety), and PFLASH's PFCR1-3 (e200 ecc-inject)
            if [(0xFFF6_0000, 0xFFF6_0240), (0xC3FB_C000, 0xC3FB_C100), (0xC3E6_C200, 0xC3E6_C440), (0xFFF6_8000, 0xFFF6_8010)]
                .iter()
                .any(|&(lo, hi)| (lo..hi).contains(&a))
            {
                return (n == 4 && a.is_multiple_of(4)).then_some(0);
            }
            if let Some(v) = self.z7_clock_load(a, n) {
                return v;
            }
        }
        if n == 4 && self.cflash.is_regs(a) {
            return Some(self.cflash.read_reg(a));
        }
        if n == 4 && self.dflash.is_regs(a) {
            return Some(self.dflash.read_reg(a));
        }
        let periph = match a & !3 {
            e200::SIUL_MIDR1 => Some(MIDR1),
            e200::SIUL_MIDR2 => Some(MIDR2),
            e200::PFLASH_PFCR0 => Some(PFCR0),
            // PFCR1, read on the board 2026-11-29
            0xC3F8_8020 => Some(0x18C7_8081),
            e200::SWT_CR => Some(self.swt_cr),
            // RGM_FES (high half), RGM_DES (low): a power-on reset
            0xC3FE_4000 => Some(0x0000_8000),
            // ME_GS on the FMPLL (S_SYSCLK 4), and FMPLL_CR as the bench read it 2026-11-30 (8 MHz x 64 / 2 / 4)
            0xC3FD_C000 => Some(0x0000_00F4),
            0xC3FE_00A0 => Some(0x0240_0100),
            _ => None,
        };
        if let Some(w) = periph {
            let sh = 8 * (4 - n - (a & 3));
            return Some((w >> sh) & if n == 4 { u32::MAX } else { (1 << (8 * n)) - 1 });
        }
        let mut v = 0u32;
        for i in 0..n {
            let x = a + i;
            let byte = if self.is_flash(x) {
                *self.flash.get(&x).unwrap_or(&0xFF)
            } else if (SRAM..SRAM + SRAM_LEN).contains(&x) {
                if !self.sram_ok.contains(&(x & !3)) || self.z7 && !self.dw_ok(x) {
                    return None;
                }
                *self.sram.get(&x).unwrap_or(&0)
            } else {
                return None;
            };
            v = v << 8 | byte as u32;
        }
        Some(v)
    }

    /// A PIT word that answers (see [`FakeE200::pit`])
    fn pit_reg(a: u32) -> bool {
        a == 0xC3FF_0000 || (0xC3FF_00F0..0xC3FF_0140).contains(&a) && a.is_multiple_of(4)
    }

    fn sram_dw(&self, a: u32) -> bool {
        (SRAM..SRAM + SRAM_LEN).contains(&a)
    }

    /// The z7's SRAM ECC is per doubleword: both of its words written by a 64-bit store
    fn dw_ok(&self, a: u32) -> bool {
        self.sram_ok.contains(&(a & !7)) && self.sram_ok.contains(&((a & !7) + 4))
    }

    fn store(&mut self, a: u32, n: u32, v: u32) -> bool {
        if self.z7 {
            if !on_map_5777c(a, n, "write") || self.halted_5777c(a, "write").is_some() || cse_5777c(a, "write") || reserved_access(a, n, "write") {
                return false;
            }
            if let Some(ok) = self.c55_store(a, n, v) {
                return ok;
            }
            // SIU_SRCR SSR (bit 31): a software system reset a couple of OSR reads later, SIU_RSR SSRS (G9209); the
            // bit isn't kept
            if a == 0xC3F9_0010 && n == 4 && v & 0x8000_0000 != 0 {
                self.internal_reset_in = Some(2);
                self.internal_reset_rsr = 0x0002_8080;
                return true;
            }
            if (0xC3F9_0000..0xC3F9_1000).contains(&a) {
                for i in 0..n {
                    self.siu.insert(a + i, (v >> (8 * (n - 1 - i))) as u8);
                }
                return true;
            }
            if (0xC3F8_0000..0xC3F8_0200).contains(&a) {
                if n != 4 || !a.is_multiple_of(4) {
                    return false;
                }
                self.fccu_store(a, v);
                return true;
            }
            // SDM_AB and its PSE mirror (RM §37.15.2.3.4: the top byte isn't written there); bytes and halfwords into
            // their word (SDM is host-accessible by 8, 16 or 32 bits, RM §37.15.2.3.1)
            // eTPU_C's SDM the same way at 0xFFE0_8000, its PSE mirror at 0xFFE0_C000 (G9201)
            let sdm = (0xC3FC_8000..0xC3FC_C000).contains(&a) || (0xFFE0_8000..0xFFE0_A000).contains(&a);
            let pse = (0xC3FC_C000..0xC3FD_0000).contains(&a) || (0xFFE0_C000..0xFFE0_E000).contains(&a);
            if sdm && (n == 1 || n == 2) && a.is_multiple_of(n) && !self.etpu_off {
                let w = a & !3;
                let old = self.etpu_bus_load(w, 4).flatten().unwrap_or(0);
                let sh = 8 * (4 - n - (a & 3));
                let m = if n == 1 { 0xFFu32 } else { 0xFFFF } << sh;
                self.etpu_sdm.insert(w, old & !m | (v << sh) & m);
                return true;
            }
            if sdm || pse {
                if self.etpu_off || n != 4 || !a.is_multiple_of(4) {
                    return false;
                }
                let (w, v) = if pse {
                    let w = a - 0x4000;
                    let old = self.etpu_bus_load(w, 4).flatten().unwrap_or(0);
                    (w, old & 0xFF00_0000 | v & 0x00FF_FFFF)
                } else {
                    (a, v)
                };
                self.etpu_sdm.insert(w, v);
                return true;
            }
            if (0xC3FF_0000..0xC3FF_4000).contains(&a) {
                if n != 4 || !Self::pit_reg(a) {
                    return false;
                }
                self.pit.insert(a, v);
                return true;
            }
            if n == 4 && a == 0xFFF3_C000 {
                self.stm_cnt = (self.stm_now(), crate::clock::Instant::now());
                self.stm_cr = v;
                return true;
            }
            if n == 4 && a == 0xFFF3_C004 {
                self.stm_cnt = (v, crate::clock::Instant::now());
                return true;
            }
        }
        if n == 4 && self.cflash.is_regs(a) {
            self.cflash.write_reg(a, v, &mut self.flash);
            return true;
        }
        if n == 4 && self.dflash.is_regs(a) {
            self.dflash.write_reg(a, v, &mut self.flash);
            return true;
        }
        if n == 4 && self.cflash.owns(a) {
            return self.cflash.array_store(a, v);
        }
        if n == 4 && self.dflash.owns(a) {
            return self.dflash.array_store(a, v);
        }
        if a == e200::SWT_SR && n == 4 {
            self.swt_keys = match (self.swt_keys, v) {
                (_, 0xC520) => 1,
                (1, 0xD928) => 2,
                _ => 0,
            };
            return true;
        }
        if a == e200::SWT_CR && n == 4 {
            // soft locked until the two keys (a write while locked is ignored, as the RM's SLK)
            if self.swt_cr & e200::SWT_CR_SLK == 0 || self.swt_keys == 2 {
                self.swt_cr = v;
                // enabled with FRZ clear, it counts through the debug freeze and runs out unserviced: with ITR 0 a
                // reset through FCCU NCF 14 at its reset reaction, SIU_RSR FCCURS, as P260 (G9213)
                if self.z7 && v & e200::SWT_CR_WEN != 0 && v & 0x2 == 0 {
                    self.internal_reset_in = Some(2);
                    self.internal_reset_rsr = 0x0008_8080;
                }
            }
            return true;
        }
        if !(SRAM..SRAM + SRAM_LEN).contains(&a) {
            return false;
        }
        // a narrow store into a word never written is a read-modify-write of bad ECC (a doubleword, on the z7)
        if n < 4 && !self.sram_ok.contains(&(a & !3)) || self.z7 && !self.dw_ok(a) {
            return false;
        }
        for i in 0..n {
            self.sram.insert(a + i, (v >> (8 * (n - 1 - i))) as u8);
        }
        self.sram_ok.insert(a & !3);
        true
    }

    fn fetch(&mut self, pc: u32) -> u32 {
        let hw = self.load(pc, 2).unwrap_or(0);
        if matches!(hw >> 12, 1 | 3 | 5 | 7) {
            self.load(pc, 4).unwrap_or(0)
        } else {
            hw << 16
        }
    }

    fn reg16(x: u32) -> usize {
        (if x < 8 { x } else { x + 16 }) as usize
    }

    fn set_cr0(&mut self, v: u32) {
        let v = v as i32;
        let f = if v < 0 { 8 } else if v > 0 { 4 } else { 2 };
        self.cr = (self.cr & 0x0FFF_FFFF) | f << 28;
    }

    /// The SCI8 immediate: UI8 shifted by SCL bytes, the other bytes F
    fn sci8(insn: u32) -> u32 {
        let (ui8, scl, f) = (insn & 0xFF, insn >> 8 & 3, insn >> 10 & 1);
        let fill = if f != 0 { !(0xFFu32 << (8 * scl)) } else { 0 };
        ui8 << (8 * scl) | fill
    }

    /// One instruction at `pc` (`insn` left-justified if 16-bit). Some(next pc, result) or None: an
    /// exception (the caller reports ERR). `spin` = the instruction branches to itself.
    fn execute(&mut self, pc: u32, insn: u32, wbbr: u32, ffra: bool) -> Option<(u32, u32, bool)> {
        let hw = insn >> 16;
        if !matches!(hw >> 12, 1 | 3 | 5 | 7) {
            return match hw {
                0x0004 => Some((self.sprs.get(&e200::spr::LR).copied().unwrap_or(0), 0, false)),
                0x4400 => Some((pc.wrapping_add(2), 0, false)),
                h if h >> 8 == 0x01 => {
                    let (rx, ry) = (Self::reg16(h & 0xF), Self::reg16(h >> 4 & 0xF));
                    self.gpr[rx] = self.gpr[ry];
                    Some((pc.wrapping_add(2), self.gpr[rx], false))
                }
                h if h >> 8 == 0x04 => {
                    let (rx, ry) = (Self::reg16(h & 0xF), Self::reg16(h >> 4 & 0xF));
                    self.gpr[rx] = self.gpr[rx].wrapping_add(self.gpr[ry]);
                    Some((pc.wrapping_add(2), self.gpr[rx], false))
                }
                _ => None,
            };
        }
        let prim = insn >> 26;
        let (rd, ra) = ((insn >> 21 & 31) as usize, (insn >> 16 & 31) as usize);
        match prim {
            6 if insn >> 12 & 0xF == 0 => {
                // D8 form: e_lwzu, e_stwu
                let d = insn as u8 as i8 as i32 as u32;
                let ea = if ffra { wbbr } else { self.gpr[ra] }.wrapping_add(d);
                match insn >> 8 & 0xFF {
                    0x02 => {
                        let v = self.core_load(ea, 4)?;
                        self.last_ea = Some((ea, false));
                        self.last_val = Some((v, 4));
                        self.gpr[rd] = v;
                        self.gpr[ra] = ea;
                        Some((pc.wrapping_add(4), v, false))
                    }
                    0x06 => {
                        let v = self.gpr[rd];
                        if !self.store(ea, 4, v) {
                            return None;
                        }
                        self.last_ea = Some((ea, true));
                        self.last_val = Some((v, 4));
                        self.gpr[ra] = ea;
                        Some((pc.wrapping_add(4), v, false))
                    }
                    0x09 => {
                        // e_stmw rS,D8(rA): rS..r31 to consecutive words (rA not updated); on the z7 an aligned pair
                        // goes as one 64-bit store, which needs no ECC there before it
                        let regs: Vec<usize> = (rd..32).collect();
                        let mut k = 0;
                        while k < regs.len() {
                            let a = ea.wrapping_add(4 * k as u32);
                            if self.z7 && a & 7 == 0 && k + 1 < regs.len() && self.sram_dw(a) {
                                for (j, r) in [regs[k], regs[k + 1]].iter().enumerate() {
                                    let v = self.gpr[*r];
                                    for i in 0..4 {
                                        self.sram.insert(a + 4 * j as u32 + i, (v >> (8 * (3 - i))) as u8);
                                    }
                                    self.sram_ok.insert(a + 4 * j as u32);
                                }
                                k += 2;
                                continue;
                            }
                            if !self.store(a, 4, self.gpr[regs[k]]) {
                                return None;
                            }
                            k += 1;
                        }
                        self.last_ea = Some((ea, true));
                        Some((pc.wrapping_add(4), 0, false))
                    }
                    _ => None,
                }
            }
            6 if insn >> 12 & 0xF == 0x8 => {
                // e_addi (e_addic and the Rc forms aren't used)
                let v = self.gpr[ra].wrapping_add(Self::sci8(insn));
                self.gpr[rd] = v;
                if insn >> 11 & 1 != 0 {
                    self.set_cr0(v);
                }
                Some((pc.wrapping_add(4), v, false))
            }
            6 if insn >> 12 & 0xF == 0xC => {
                // e_andi[.]: rS in bits 6-10, rA in 11-15
                let v = self.gpr[rd] & Self::sci8(insn);
                self.gpr[ra] = v;
                if insn >> 11 & 1 != 0 {
                    self.set_cr0(v);
                }
                Some((pc.wrapping_add(4), v, false))
            }
            29 if insn & 1 == 1 => {
                // e_rlwinm rA,rS,SH,MB,ME
                let (sh, mb, me) = (insn >> 11 & 31, insn >> 6 & 31, insn >> 1 & 31);
                let mask = if mb <= me { (u32::MAX >> mb) & (u32::MAX << (31 - me)) } else { (u32::MAX >> mb) | (u32::MAX << (31 - me)) };
                let v = self.gpr[rd].rotate_left(sh) & mask;
                self.gpr[ra] = v;
                Some((pc.wrapping_add(4), v, false))
            }
            28 if insn >> 15 & 1 == 0 => {
                // e_li rD, LI20
                let li = (insn >> 11 & 0xF) << 16 | (insn >> 16 & 0x1F) << 11 | (insn & 0x7FF);
                let v = ((li << 12) as i32 >> 12) as u32;
                self.gpr[rd] = v;
                Some((pc.wrapping_add(4), v, false))
            }
            28 if insn >> 11 & 0x1F == 0x1C || insn >> 11 & 0x1F == 0x18 => {
                // e_lis rD,UI16 / e_or2i rD,UI16 (I16L form: UI16 in bits 11-15 and 21-31)
                let ui = (insn >> 16 & 0x1F) << 11 | (insn & 0x7FF);
                let v = if insn >> 11 & 0x1F == 0x1C { ui << 16 } else { self.gpr[rd] | ui };
                self.gpr[rd] = v;
                Some((pc.wrapping_add(4), v, false))
            }
            28 if insn >> 11 & 0x1F == 0x13 => {
                // e_cmp16i rA, SI
                let si = ((insn >> 21 & 0x1F) << 11 | (insn & 0x7FF)) as u16 as i16 as i32;
                let a = self.gpr[ra] as i32;
                let f = if a < si { 8 } else if a > si { 4 } else { 2 };
                self.cr = (self.cr & 0x0FFF_FFFF) | f << 28;
                Some((pc.wrapping_add(4), 0, false))
            }
            30 if insn >> 25 & 1 == 1 => {
                // e_bc BO32, BI32, BD15 (the CTR forms aren't used)
                let (bo, bi) = (insn >> 20 & 3, insn >> 16 & 0xF);
                let off = insn as u16 as i16 as i32 as u32 & !1;
                let bit = self.cr >> (31 - bi) & 1 != 0;
                let take = match bo {
                    0 => !bit,
                    1 => bit,
                    _ => return None,
                };
                Some((if take { pc.wrapping_add(off) } else { pc.wrapping_add(4) }, 0, false))
            }
            30 if insn & 1 == 1 && insn >> 25 & 1 == 0 => {
                // e_bl
                let off = (((insn & 0x01FF_FFFE) << 7) as i32 >> 7) as u32;
                self.sprs.insert(e200::spr::LR, pc.wrapping_add(4));
                Some((pc.wrapping_add(off), 0, false))
            }
            30 if insn & 1 == 0 && insn & 0x01FF_FFFE != 0 => {
                // e_b
                let off = (((insn & 0x01FF_FFFE) << 7) as i32 >> 7) as u32;
                Some((pc.wrapping_add(off), 0, false))
            }
            6 if insn >> 12 & 0xF == 0xD => {
                let imm = (insn & 0xFF) << (8 * (insn >> 8 & 3));
                let src = if ffra { wbbr } else { self.gpr[rd] };
                self.gpr[ra] = src | imm;
                Some((pc.wrapping_add(4), self.gpr[ra], false))
            }
            20 | 21 | 22 | 23 | 12 | 13 => {
                let d = insn as u16 as i16 as i32 as u32;
                let base = if ffra { wbbr } else if ra == 0 { 0 } else { self.gpr[ra] };
                let ea = base.wrapping_add(d);
                let n = match prim {
                    20 | 21 => 4,
                    22 | 23 => 2,
                    _ => 1,
                };
                if matches!(prim, 21 | 23 | 13) {
                    let v = self.gpr[rd];
                    let r = self.store(ea, n, v).then_some((pc.wrapping_add(4), v, false));
                    self.last_ea = r.map(|_| (ea, true));
                    self.last_val = r.map(|_| (v & if n == 4 { u32::MAX } else { (1 << (8 * n)) - 1 }, n));
                    r
                } else {
                    let v = self.core_load(ea, n)?;
                    self.last_ea = Some((ea, false));
                    self.last_val = Some((v, n));
                    self.gpr[rd] = v;
                    Some((pc.wrapping_add(4), v, false))
                }
            }
            31 => {
                let sprn = (insn >> 16 & 31) | (insn >> 11 & 31) << 5;
                match insn >> 1 & 0x3FF {
                    339 => {
                        let v = self.sprs.get(&sprn).copied().unwrap_or(0);
                        self.gpr[rd] = v;
                        Some((pc.wrapping_add(4), v, false))
                    }
                    467 => {
                        self.sprs.insert(sprn, self.gpr[rd]);
                        Some((pc.wrapping_add(4), self.gpr[rd], false))
                    }
                    // mfpmr, mtpmr (z7 only): the PMRs kept beside the SPRs, at PMR_KEY + n
                    334 if self.z7 => {
                        let v = self.sprs.get(&(PMR_KEY + sprn)).copied().unwrap_or(0);
                        self.gpr[rd] = v;
                        Some((pc.wrapping_add(4), v, false))
                    }
                    462 if self.z7 => {
                        self.sprs.insert(PMR_KEY + sprn, self.gpr[rd]);
                        Some((pc.wrapping_add(4), self.gpr[rd], false))
                    }
                    // tlbwe and tlbre on TLB1, entry MAS0[ESEL]
                    978 | 946 => {
                        let mas = [e200::spr::MAS0, e200::spr::MAS1, e200::spr::MAS2, e200::spr::MAS3];
                        let m0 = self.sprs.get(&mas[0]).copied().unwrap_or(0);
                        let esel = m0 >> 16 & 0x1F;
                        if insn >> 1 & 0x3FF == 978 {
                            let v = mas.map(|r| self.sprs.get(&r).copied().unwrap_or(0));
                            self.tlb1.insert(esel, v);
                        } else {
                            let v = self.tlb1.get(&esel).copied().unwrap_or([m0, 0, 0, 0]);
                            for (r, x) in mas.iter().zip(v).skip(1) {
                                self.sprs.insert(*r, x);
                            }
                        }
                        Some((pc.wrapping_add(4), 0, false))
                    }
                    83 => {
                        self.gpr[rd] = self.msr;
                        Some((pc.wrapping_add(4), self.msr, false))
                    }
                    146 => {
                        self.msr = self.gpr[rd];
                        Some((pc.wrapping_add(4), self.msr, false))
                    }
                    19 => {
                        self.gpr[rd] = self.cr;
                        Some((pc.wrapping_add(4), self.cr, false))
                    }
                    144 => {
                        self.cr = self.gpr[rd];
                        Some((pc.wrapping_add(4), self.cr, false))
                    }
                    28 | 124 | 316 | 444 | 476 => {
                        // and, nor, xor, or, nand (rS in bits 6-10, rA 11-15, rB 16-20)
                        let (a, b) = (self.gpr[rd], self.gpr[(insn >> 11 & 31) as usize]);
                        let v = match insn >> 1 & 0x3FF {
                            28 => a & b,
                            124 => !(a | b),
                            316 => a ^ b,
                            444 => a | b,
                            _ => !(a & b),
                        };
                        self.gpr[ra] = v;
                        if insn & 1 != 0 {
                            self.set_cr0(v);
                        }
                        Some((pc.wrapping_add(4), v, false))
                    }
                    _ => None,
                }
            }
            30 if insn & 0x03FF_FFFE == 0 => Some((pc, 0, true)),
            _ => None,
        }
    }

    fn enter_debug(&mut self, pc: u32) {
        self.debug = true;
        self.err = false;
        self.cpuscr = Cpuscr { wbbr_lo: 0, wbbr_hi: 0, msr: self.msr, pc, ir: self.fetch(pc), ctl: ctl::IRSTAT8 };
    }

    /// Go+Exit: the image's instruction first, then the program from its next PC, until a breakpoint
    /// (debug mode) or a spin (left running)
    fn run(&mut self, img: Cpuscr) {
        self.debug = false;
        self.msr = img.msr;
        let Some((mut pc, _, _)) = (img.ctl & ctl::IRSTAT8 != 0).then(|| self.execute(img.pc, img.ir, img.wbbr_lo, img.ctl & ctl::FFRA != 0)).flatten() else {
            self.run_pc = img.pc;
            return;
        };
        for _ in 0..self.run_limit {
            if self.ocr & ocr::DR != 0 {
                return self.enter_debug(pc);
            }
            // the z7's BAM, in one step: from the reset vector to the first RCHW's start address
            if self.z7 && pc == 0xFFFF_FFFC {
                pc = [0x0080_0000u32, 0x0002_0000, 0x0003_0000, 0, 0x0001_0000]
                    .iter()
                    .find(|&&a| self.flash.get(&(a + 1)) == Some(&0x5A))
                    .map(|&a| (0..4).fold(0u32, |w, i| w << 8 | *self.flash.get(&(a + 4 + i)).unwrap_or(&0) as u32))
                    .unwrap_or(pc);
            }
            if self.edm() {
                for k in 0..4 {
                    if self.dbcr0 & (dbcr0::IAC1 >> k) != 0 && self.iac[k] & !1 == pc {
                        self.event(0x0080_0000 >> k);
                        return self.enter_debug(pc);
                    }
                }
                // IAC5-8 (z7, set through `dreg`): DBSR has one bit for IAC4-8 (CRM Table 12-13, G9857)
                for (r, bit) in [(rs::IAC5, dbcr0::IAC5), (rs::IAC6, dbcr0::IAC6), (rs::IAC7, dbcr0::IAC7), (rs::IAC8, dbcr0::IAC8)] {
                    if self.z7 && self.dbcr0 & bit != 0 && self.dregs.get(&r).is_some_and(|a| a & !1 == pc) {
                        self.event(dbcr0::IAC4);
                        return self.enter_debug(pc);
                    }
                }
            }
            let insn = self.fetch(pc);
            if insn == 0 && self.ocr & ocr::FDB != 0 {
                return self.enter_debug(pc);
            }
            self.last_ea = None;
            self.last_val = None;
            match self.execute(pc, insn, 0, false) {
                Some((_, _, true)) | None => break,
                Some((n, _, false)) => {
                    self.after_insn(pc, insn, n);
                    pc = n
                }
            }
            if self.edm() {
                if let Some((ea, store)) = self.last_ea {
                    // DBCR2 DAC12M 0b10: DAC1 <= EA < DAC2 on DAC1's enables
                    if self.dbcr2 & 0x00C0_0000 == 0x0080_0000 {
                        let (r, w) = (dbcr0::DAC1R, dbcr0::DAC1W);
                        if (self.dac[0]..self.dac[1]).contains(&ea) && self.dbcr0 & if store { w } else { r } != 0 {
                            self.event(if store { w } else { r });
                            return self.enter_debug(pc);
                        }
                    }
                    for k in 0..2 {
                        if self.dbcr2 & 0x00C0_0000 == 0x0080_0000 {
                            break;
                        }
                        let (r, w) = (dbcr0::DAC1R >> (2 * k), dbcr0::DAC1W >> (2 * k));
                        // exact compare is on the access's own address, as the part does (G9858): a byte at X+1
                        // doesn't hit a DAC at X, and a word at X doesn't hit one at X+1
                        let hit = self.dac[k] == ea && self.dbcr0 & if store { w } else { r } != 0 && self.dvc_ok(k, ea);
                        if hit {
                            self.event(if store { w } else { r });
                            return self.enter_debug(pc);
                        }
                    }
                }
            }
        }
        self.run_pc = pc;
    }

    /// What the z7 does as an instruction completes at `pc`, going to `next`: the PC FIFO takes a change of flow,
    /// the debug counter counts (with EDM), and data-trace range 1's watchpoint sets DC1's data trace bit
    /// through WT and DTSTC (CRM §12.4.10, §12.3.3.4, §13.4.7)
    fn after_insn(&mut self, pc: u32, insn: u32, next: u32) {
        if !self.z7 {
            return;
        }
        let len = if matches!(insn >> 28, 1 | 3 | 5 | 7) { 4 } else { 2 };
        if next != pc.wrapping_add(len) && self.ocmd & 0x7F != rs::PCFIFO {
            self.pcfifo[self.pcfifo_ptr] = next;
            self.pcfifo_ptr = (self.pcfifo_ptr + 1) % 8;
        }
        self.pmc_count(pc, insn, next, len);
        use crate::e200_watch::{dbcr3, nx};
        if self.edm() && self.dbcr3 & dbcr3::CONFIG != 0 && self.dbcnt != 0 {
            let mut hit = self.dbcr3 & dbcr3::ICMPC1 != 0;
            if let Some((ea, store)) = self.last_ea {
                let bit = if store { dbcr3::DAC1WC1 } else { dbcr3::DAC1RC1 };
                // DBCR2 DAC12M 0b10: DAC1's event is DAC1 <= EA < DAC2
                let inside = if self.dbcr2 & 0x00C0_0000 == 0x0080_0000 { (self.dac[0]..self.dac[1]).contains(&ea) } else { self.dac[0] == ea };
                hit |= self.dbcr3 & bit != 0 && inside;
            }
            hit |= self.dbcr3 & dbcr3::IAC1C1 != 0 && self.iac[0] & !1 == pc;
            if hit {
                self.dbcnt -= 1;
            }
        }
        let r = |k: u8| self.nexus_regs.get(&k).copied().unwrap_or(0);
        if let Some((ea, store)) = self.last_ea {
            let rwt = if store { nx::DTC_RWT1_WRITE } else { nx::DTC_RWT1_READ };
            let (sa, ea1) = (r(nx::DTSA1), r(nx::DTEA1));
            if r(nx::DTC) & rwt != 0 && sa < ea1 && (sa..=ea1).contains(&ea) && r(nx::WT) >> 20 & 0xF == 0xF && r(nx::DTSTC) >> nx::WP_DTC1 & 1 != 0 {
                *self.nexus_regs.entry(crate::e200_nexus::reg::DC1).or_insert(0) |= nx::DC1_TM_DATA;
            }
        }
    }

    /// The performance monitor (CRM ch. 8) on the events crate::e200_pmc names: cycles (one an instruction here),
    /// instructions, branches and taken branches, loads and stores; PMGC0[FAC] and PMLCa[FC] freeze
    fn pmc_count(&mut self, pc: u32, insn: u32, next: u32, len: u32) {
        let r = |f: &Self, n: u32| f.sprs.get(&(PMR_KEY + n)).copied().unwrap_or(0);
        if r(self, crate::e200_pmc::pmr::PMGC0) & crate::e200_pmc::FAC != 0 {
            return;
        }
        let taken = next != pc.wrapping_add(len);
        let branch = taken || insn >> 26 == 30 && insn >> 25 & 1 == 0;
        for k in 0..4 {
            let lca = r(self, crate::e200_pmc::pmr::PMLCA0 + k);
            if lca & 0x8000_0000 != 0 {
                continue;
            }
            let hit = match lca >> 16 & 0xFF {
                1 | 2 => true,
                10 => branch,
                13 => taken,
                15 => matches!(self.last_ea, Some((_, false))),
                16 => matches!(self.last_ea, Some((_, true))),
                _ => false,
            };
            if hit {
                let was = r(self, crate::e200_pmc::pmr::PMC0 + k);
                let c = was.wrapping_add(1);
                self.sprs.insert(PMR_KEY + crate::e200_pmc::pmr::PMC0 + k, c);
                // PMLCa[PMP]'s bit changing asserts watchpoint #23 + k (CRM Table 8-5, Table 12-28); with WT's data
                // trace start at 0xF and that DTSTC bit, it sets DC1's data trace bit as #27 does
                let pmp = lca >> 12 & 7;
                let bit = crate::e200_pmc::PMP_BITS.iter().find(|x| x.0 == pmp).map(|x| x.1).unwrap_or(0);
                let nr = |n: u8| self.nexus_regs.get(&n).copied().unwrap_or(0);
                use crate::e200_watch::nx;
                if (was ^ c) >> bit & 1 != 0 && nr(nx::WT) >> 20 & 0xF == 0xF && nr(nx::DTSTC) >> (23 + k) & 1 != 0 {
                    *self.nexus_regs.entry(crate::e200_nexus::reg::DC1).or_insert(0) |= nx::DC1_TM_DATA;
                }
            }
        }
    }

    /// DAC k's data value compare (Book E DBCR2: DVC1M bits 19:18, DVC2M 17:16, DVC1BE 15:8, DVC2BE 7:0): 00 off,
    /// 01 every enabled byte lane the access drives must match DVCk, 10 any of them; an access whose value the
    /// fake doesn't know never matches
    fn dvc_ok(&self, k: usize, ea: u32) -> bool {
        let m = self.dbcr2 >> (18 - 2 * k) & 3;
        if m == 0 {
            return true;
        }
        let be = (self.dbcr2 >> (8 - 8 * k) & 0xFF) as u8;
        let Some((v, n)) = self.last_val else { return false };
        let o = ea & 7;
        let lanes: Vec<bool> = (0..8u32)
            .filter(|i| be >> (7 - i) & 1 != 0 && (o..o + n).contains(i))
            .map(|i| (v >> (8 * (o + n - 1 - i))) as u8 == (self.dvc[k] >> (8 * (7 - i))) as u8)
            .collect();
        if lanes.is_empty() {
            return false;
        }
        if m == 2 { lanes.iter().any(|x| *x) } else { lanes.iter().all(|x| *x) }
    }

    fn reg_len(rs: u16) -> usize {
        match rs {
            rs::CPUSCR => 192,
            rs::JTAG_ID | rs::OCR | rs::DBSR | rs::DBCR0 | rs::DBCR1 | rs::DBCR2 | rs::IAC1..=rs::DAC2 | rs::IAC5..=rs::IAC8 | rs::DBCR4..=rs::DBCR6 | rs::EDBCR0 | rs::EDBSR0 | rs::DBCR3 | rs::DBCNT | rs::PCFIFO | rs::DBERC0 => 32,
            rs::DVC1 | rs::DVC2 => 64,
            _ => 1,
        }
    }

    fn reg_value(&self, rs: u16) -> u128 {
        match rs {
            rs::JTAG_ID => self.jtag_id.unwrap_or(if self.z7 { Z7_JTAG_ID } else { CORE_JTAG_ID }) as u128,
            rs::OCR => self.ocr as u128,
            rs::DBSR => self.dbsr as u128,
            rs::DBCR0 if self.z7 => ((self.dbcr0 & !dbcr0::EDM) | (self.edbcr0 & e200::edbcr0::EDM)) as u128,
            rs::DBCR0 => self.dbcr0 as u128,
            rs::EDBCR0 if self.z7 => self.edbcr0 as u128,
            rs::EDBSR0 if self.z7 => self.edbsr0 as u128,
            rs::IAC1..=rs::IAC4 => self.iac[(rs - rs::IAC1) as usize] as u128,
            rs::DAC1 | rs::DAC2 => self.dac[(rs - rs::DAC1) as usize] as u128,
            rs::DBCR2 => self.dbcr2 as u128,
            rs::DBERC0 if self.z7 => self.dberc0 as u128,
            rs::DVC1 | rs::DVC2 if self.z7 => self.dvc[(rs - rs::DVC1) as usize] as u128,
            rs::DBCR3 if self.z7 => self.dbcr3 as u128,
            rs::DBCNT if self.z7 => self.dbcnt as u128,
            rs::DBCR1 | rs::DBCR4..=rs::DBCR6 | rs::IAC5..=rs::IAC8 if self.z7 => self.dregs.get(&rs).copied().unwrap_or(0) as u128,
            rs::PCFIFO if self.z7 => self.pcfifo[self.pcfifo_tmp] as u128,
            _ => 0,
        }
    }

    fn osr(&self) -> u16 {
        let mut s = osr::FIXED | osr::MCLK;
        if self.err {
            s |= osr::ERR;
        }
        if self.in_reset || (self.core1_held && self.active == 1) {
            s |= osr::RESET;
        }
        if self.debug && self.busy == 0 {
            s |= osr::DEBUG;
        }
        s
    }

    /// An 8- or 16-bit access's size in bytes (RWCS SZ 0, 1); None for 32 and 64
    fn rw_sub(&self) -> Option<u32> {
        match self.rw_ctl >> 27 & 7 {
            0 => Some(1),
            1 => Some(2),
            _ => None,
        }
    }

    fn rw_words(&self) -> usize {
        if self.rw_ctl >> 27 & 7 == 3 {
            2
        } else {
            1
        }
    }

    fn rw_cnt(&self) -> u32 {
        self.rw_ctl >> 2 & 0x3FFF
    }

    fn nexus_reg(&self, idx: u8) -> u32 {
        match idx {
            crate::e200_nexus::reg::RWCS => self.rw_ctl & !3 | (self.rw_err as u32) << 1 | self.rw_dv as u32,
            crate::e200_nexus::reg::RWA => self.rw_addr,
            // RWD carries the bus's bytes little end first (bench 2026-12-04)
            crate::e200_nexus::reg::RWD => self.rw_out.first().copied().unwrap_or(0).swap_bytes(),
            k => self.nexus_regs.get(&k).copied().unwrap_or(0),
        }
    }

    /// One access of the block RWCS started, at RWA: a read fills RWD
    fn nexus_read_access(&mut self) {
        self.nexus_accesses += 1;
        if let Some(b) = self.rw_sub() {
            match self.load(self.rw_addr, b) {
                Some(v) => {
                    // RWD shows words swapped back, so store the guess pre-swapped
                    self.rw_out = vec![crate::e200_nexus::sub_rwd(v, b).swap_bytes()];
                    self.rw_dv = true;
                }
                None => {
                    self.rw_err = true;
                    self.rw_dv = false;
                    self.rw_ctl &= !e200_nexus_ac();
                }
            }
            return;
        }
        let n = self.rw_words();
        let words: Option<Vec<u32>> = (0..n).map(|k| self.load(self.rw_addr + 4 * k as u32, 4)).collect();
        match words {
            Some(w) => {
                self.rw_out = w;
                self.rw_dv = true;
            }
            None => {
                self.rw_err = true;
                self.rw_dv = false;
                self.rw_ctl &= !e200_nexus_ac();
            }
        }
    }

    fn nexus_next(&mut self) {
        let n = self.rw_words() as u32;
        self.rw_addr = self.rw_addr.wrapping_add(4 * n);
        let cnt = self.rw_cnt().saturating_sub(1);
        self.rw_ctl = self.rw_ctl & !(0x3FFF << 2) | cnt << 2;
        if cnt == 0 {
            self.rw_ctl &= !e200_nexus_ac();
        }
    }

    fn nexus_write_reg(&mut self, idx: u8, v: u32) {
        use crate::e200_nexus::{reg, rwcs};
        match idx {
            reg::RWA => self.rw_addr = v,
            reg::RWCS => {
                self.rw_ctl = v & !3;
                self.rw_err = false;
                self.rw_dv = false;
                self.rw_out.clear();
                self.rw_in.clear();
                if v & rwcs::AC != 0 && v & rwcs::RW == 0 && self.rw_cnt() > 0 {
                    self.nexus_read_access();
                }
            }
            reg::RWD if self.rw_ctl & rwcs::AC != 0 && self.rw_ctl & rwcs::RW != 0 && self.rw_sub().is_some() => {
                let b = self.rw_sub().unwrap();
                self.nexus_accesses += 1;
                let x = crate::e200_nexus::sub_rwd(v, b);
                if self.store(self.rw_addr, b, x) {
                    let n = self.rw_cnt().saturating_sub(1);
                    self.rw_addr = self.rw_addr.wrapping_add(b);
                    self.rw_ctl = self.rw_ctl & !(0x3FFF << 2) | n << 2;
                    if n == 0 {
                        self.rw_ctl &= !rwcs::AC;
                    }
                } else {
                    self.rw_err = true;
                    self.rw_ctl &= !rwcs::AC;
                }
            }
            reg::RWD if self.rw_ctl & rwcs::AC != 0 && self.rw_ctl & rwcs::RW != 0 => {
                self.rw_in.push(v.swap_bytes());
                if self.rw_in.len() == self.rw_words() {
                    self.nexus_accesses += 1;
                    let w = std::mem::take(&mut self.rw_in);
                    let a = self.rw_addr;
                    let ok = if w.len() == 2 && a & 7 == 0 && self.sram_dw(a) {
                        // a 64-bit write gives the doubleword its ECC
                        self.sram_ok.insert(a);
                        self.sram_ok.insert(a + 4);
                        self.store(a, 4, w[0]) && self.store(a + 4, 4, w[1])
                    } else {
                        w.iter().enumerate().all(|(k, &x)| self.store(a + 4 * k as u32, 4, x))
                    };
                    if ok {
                        self.nexus_next();
                    } else {
                        self.rw_err = true;
                        self.rw_ctl &= !rwcs::AC;
                    }
                }
            }
            reg::RWD => {}
            k => {
                self.nexus_regs.insert(k, v);
            }
        }
    }

    /// A read of RWD takes the word it showed; the last of an access starts the next one
    fn nexus_after_read(&mut self, idx: u8) {
        if idx != crate::e200_nexus::reg::RWD || self.rw_out.is_empty() {
            return;
        }
        self.rw_out.remove(0);
        if self.rw_out.is_empty() {
            self.rw_dv = false;
            self.nexus_next();
            if self.rw_ctl & crate::e200_nexus::rwcs::AC != 0 {
                self.nexus_read_access();
            }
        }
    }

    fn capture_dr(&mut self) {
        self.paused = false;
        if let Some(c) = self.client {
            if Self::is_etpu(c) {
                self.shift = match (self.client_nexus, self.client_sel) {
                    (false, _) => vec![false],
                    (true, Some((idx, false))) => bits(self.etpu_read(c, idx) as u128, 32),
                    (true, Some((idx, true))) => vec![false; if idx == crate::e200_etpu::reg::CSC { 8 } else { 32 }],
                    (true, None) => vec![false; 8],
                };
                return;
            }
            self.client_hit();
            self.shift = match (self.client_nexus, self.client_sel) {
                (false, _) => vec![false],
                (true, Some((idx, false))) => bits(self.client_regs.get(&(c, idx)).copied().unwrap_or(0) as u128, 32),
                (true, Some((_, true))) => vec![false; 32],
                (true, None) => vec![false; 8],
            };
            return;
        }
        if self.once_owns && self.once_mute {
            self.shift = vec![true; 64];
            return;
        }
        self.shift = if !self.once_owns {
            if self.jtagc_ir == e200::IR_IDCODE {
                bits(if self.z7 { Z7_IDCODE } else { IDCODE } as u128, 32)
            } else {
                vec![false]
            }
        } else {
            let rs = self.ocmd & 0x7F;
            if self.ocmd == rs::NEXUS3 && self.z7 {
                self.shift = match self.nexus_sel {
                    Some((idx, false)) => bits(self.nexus_reg(idx) as u128, 32),
                    Some((_, true)) => vec![false; 32],
                    None => vec![false; 8],
                };
                return;
            }
            if rs == rs::DBCNT && self.z7 && self.running() {
                self.dbcnt = if self.dbcnt_up_on_read { self.dbcnt.wrapping_add(1) } else { self.dbcnt.saturating_sub(self.dbcnt_tick_on_read) };
            }
            if rs == rs::CPUSCR {
                self.cpuscr.to_bits()
            } else {
                bits(self.reg_value(rs), Self::reg_len(rs))
            }
        };
    }

    /// The client's master made its access: watchpoint #1 armed on it, with WT starting data trace, sets DC1's data
    /// trace bit (the fake's guess at what the silicon might show; the bench decides)
    fn client_hit(&mut self) {
        use crate::e200_client::{bwc, reg, WT_DTS_WP1};
        let Some((c, addr, w)) = self.client_bus else { return };
        let r = |k: u8| self.client_regs.get(&(c, k)).copied().unwrap_or(0);
        let brw = r(reg::BWC1) & (0b11 << 28);
        let kind = if w { brw == bwc::BRW_WRITE || brw == bwc::BRW_ANY } else { brw == bwc::BRW_READ || brw == bwc::BRW_ANY };
        if r(reg::BWC1) & bwc::BWE == bwc::BWE && r(reg::BWA1) == addr && kind && r(reg::WT) & (0b111 << 23) == WT_DTS_WP1 {
            *self.client_regs.entry((c, reg::DC1)).or_insert(0) |= 0b010;
        }
    }

    fn is_etpu(c: u32) -> bool {
        c == crate::e200_etpu::IR_NDEDI || c == crate::e200_etpu::IR_NSEDI
    }

    fn etpu_read(&mut self, c: u32, idx: u8) -> u32 {
        use crate::e200_etpu::{reg, DID_NDEDI, DID_NSEDI, IR_NDEDI};
        let src = self.etpu_csc.get(&c).copied().unwrap_or(0);
        match idx {
            reg::DID => if c == IR_NDEDI { DID_NDEDI } else { DID_NSEDI },
            reg::CSC => src as u32,
            // LS46: an engine stopped by SIU_HLT1 (ETPUA for NDEDI's, ETPUC for NSEDI's) shows DS STP, as on silicon
            reg::DS => {
                let hlt1 = self.load(0xC3F9_09A4, 4).unwrap_or(0);
                let bit = if c == IR_NDEDI { 1 << 26 } else { 1 << 27 };
                let stp = if hlt1 & bit != 0 { crate::e200_etpu::ds::STP } else { 0 };
                self.etpu.get_mut(&(c, src)).map_or(0, |e| e.read(idx)) | stp
            }
            _ => self.etpu.get_mut(&(c, src)).map_or(0, |e| e.read(idx)),
        }
    }

    fn etpu_write(&mut self, c: u32, idx: u8, v: u32) {
        use crate::e200_etpu::reg;
        if idx == reg::CSC {
            self.etpu_csc.insert(c, v as u8);
            return;
        }
        let src = self.etpu_csc.get(&c).copied().unwrap_or(0);
        if let Some(e) = self.etpu.get_mut(&(c, src)) {
            e.write(idx, v);
        }
    }

    fn update_dr(&mut self) {
        if let Some(c) = self.client {
            if self.client_nexus {
                let v = value(&self.shift) as u32;
                match self.client_sel.take() {
                    None => self.client_sel = Some(((v >> 1 & 0x7F) as u8, v & 1 != 0)),
                    Some((idx, true)) if Self::is_etpu(c) => self.etpu_write(c, idx, v),
                    Some((idx, true)) => {
                        self.client_regs.insert((c, idx), v);
                    }
                    Some((_, false)) => {}
                }
            }
            if self.paused {
                self.client = None;
                self.client_sel = None;
            }
            return;
        }
        self.each_core(|f| f.update_dr_core());
        if self.paused {
            if self.once_owns && self.z7 {
                self.each_core(|f| {
                    f.edbcr0 = 0;
                    f.edbsr0 = 0;
                });
            }
            self.once_owns = false;
            self.par = false;
            self.select(0);
        }
    }

    fn update_dr_core(&mut self) {
        if self.once_owns && self.z7 && self.ocmd == rs::NEXUS3 {
            let v = value(&self.shift) as u32;
            match self.nexus_sel.take() {
                None => self.nexus_sel = Some(((v >> 1 & 0x7F) as u8, v & 1 != 0)),
                Some((idx, true)) => self.nexus_write_reg(idx, v),
                Some((idx, false)) => self.nexus_after_read(idx),
            }
        } else if self.once_owns {
            let (read, go, ex, rs) = (self.ocmd & 0x200 != 0, self.ocmd & 0x100 != 0, self.ocmd & 0x80 != 0, self.ocmd & 0x7F);
            let v = value(&self.shift) as u32;
            if !read {
                match rs {
                    rs::CPUSCR if self.debug && self.busy == 0 => self.cpuscr = Cpuscr::from_bits(&self.shift),
                    rs::OCR => {
                        self.ocr = v;
                        if v & ocr::DR != 0 && self.running() {
                            self.halts += 1;
                            let pc = self.run_pc;
                            self.enter_debug(pc);
                        }
                    }
                    rs::DBSR => self.dbsr &= !v,
                    rs::EDBCR0 if self.z7 => {
                        self.edbcr0_writes += 1;
                        self.edbcr0 = v & 0xF000_0000;
                        if self.edbcr0 & e200::edbcr0::EDM == 0 {
                            self.edbsr0 = 0;
                        }
                    }
                    rs::EDBSR0 if self.z7 => self.edbsr0 &= !v,
                    // the z7 drops these while it runs, and its DBCR0 EDM is EDBCR0's (written there, not here)
                    // (and, on the board, while EDM is clear, as it is after a reset: IAC1 read back 0)
                    rs::IAC1..=rs::IAC4 if self.iac_refused || (self.z7 && self.edbcr0 & e200::edbcr0::EDM == 0) => {}
                    rs::DBCR0 | rs::IAC1..=rs::IAC4 | rs::DAC1 | rs::DAC2 | rs::DBCR3 | rs::DBCNT if self.z7 && !self.debug => {}
                    rs::DBCR1 | rs::DBCR4..=rs::DBCR6 | rs::IAC5..=rs::IAC8 if self.z7 && !self.debug => {}
                    rs::DBCR1 | rs::DBCR4..=rs::DBCR6 | rs::IAC5..=rs::IAC8 if self.z7 => {
                        self.dregs.insert(rs, v);
                    }
                    rs::DBCR3 if self.z7 => self.dbcr3 = v,
                    rs::DBCNT if self.z7 => self.dbcnt = v,
                    rs::DBCR0 if self.z7 => self.dbcr0 = v & !dbcr0::EDM,
                    rs::DBCR0 => {
                        self.dbcr0 = if self.dbcr0 & dbcr0::EDM == 0 { (self.dbcr0 & !dbcr0::EDM) | (v & dbcr0::EDM) } else { v };
                    }
                    rs::IAC1..=rs::IAC4 => self.iac[(rs - rs::IAC1) as usize] = v,
                    rs::DAC1 | rs::DAC2 => self.dac[(rs - rs::DAC1) as usize] = v,
                    rs::DBCR2 => self.dbcr2 = v,
                    rs::DBERC0 if self.z7 => self.dberc0 = v,
                    // DVC1-2 only halted, as the DACs
                    rs::DVC1 | rs::DVC2 if self.z7 && self.debug => self.dvc[(rs - rs::DVC1) as usize] = value(&self.shift) as u64,
                    _ => {}
                }
            }
            if rs == rs::PCFIFO && self.z7 {
                self.pcfifo_tmp = (self.pcfifo_tmp + 1) % 8;
            }
            if go && self.debug && self.busy == 0 && (rs == rs::CPUSCR || rs == rs::NONE) {
                let img = self.cpuscr;
                self.busy = self.slow_tcks;
                if ex {
                    self.run(img);
                } else if self.sick {
                    // the instruction is still going when the host looks: no debug mode, OSR as running
                    self.debug = false;
                    self.run_pc = img.pc;
                } else {
                    // a Go loads the image's MSR, exit or not (the masked step, Q12, runs with EE/CE off)
                    self.msr = img.msr;
                    // the z0h reads IR as Book E (which it hasn't) unless IRSTAT8 says VLE
                    match (img.ctl & ctl::IRSTAT8 != 0).then(|| self.execute(img.pc, img.ir, img.wbbr_lo, img.ctl & ctl::FFRA != 0)).flatten() {
                        Some((next, result, _)) => {
                            self.enter_debug(next);
                            self.cpuscr.wbbr_lo = result;
                        }
                        None => self.err = true,
                    }
                }
            }
        }
    }

    fn tck(&mut self, tms: bool, tdi: bool) -> bool {
        use TapState::*;
        let mut tdo = true;
        self.busy = self.busy.saturating_sub(1);
        match self.state {
            CaptureDr => self.capture_dr(),
            CaptureIr => {
                self.shift = if self.client.is_some() {
                    bits(0b0001, crate::e200_client::CLIENT_IR_LEN)
                } else if self.once_owns && self.once_mute {
                    vec![false; e200::OCMD_LEN]
                } else if self.once_owns {
                    self.internal_reset_tick();
                    bits(self.osr() as u128, e200::OCMD_LEN)
                } else {
                    bits(self.jtagc_capture as u128, e200::JTAGC_IR_LEN)
                };
            }
            ShiftDr | ShiftIr => {
                if !self.shift.is_empty() {
                    tdo = self.shift.remove(0);
                }
                self.shift.push(tdi);
            }
            _ => {}
        }
        self.state = self.state.next(tms);
        match self.state {
            Reset => {
                // the OnCE keeps the TAP (bench, 2026-11-29); its OCMD goes back to reading the JTAG ID
                self.jtagc_ir = e200::IR_IDCODE;
                self.client = None;
                self.client_sel = None;
                self.ocmd = 0x202;
                self.ocr = 0;
                self.nexus_sel = None;
                self.dbcr0 &= !dbcr0::EDM;
            }
            PauseDr => self.paused = true,
            UpdateDr => self.update_dr(),
            UpdateIr => {
                let v = value(&self.shift) as u32;
                if self.client.is_some() {
                    self.client_nexus = v & 0xF == crate::e200_client::NEXUS_ENABLE as u32;
                    self.client_sel = None;
                } else if self.once_owns {
                    self.each_core(|f| {
                        // selecting the PC FIFO takes its pointer (CRM §12.4.10.1)
                        if v as u16 & 0x7F == rs::PCFIFO && f.ocmd & 0x7F != rs::PCFIFO {
                            f.pcfifo_tmp = f.pcfifo_ptr;
                        }
                        f.ocmd = v as u16 & 0x3FF;
                        // an OCMD load starts a Nexus register access over at its select (G9671): a DR update
                        // left from a Pause-DR hand-off (to an eTPU or other Nexus client) isn't half an access
                        f.nexus_sel = None;
                    });
                } else {
                    self.jtagc_ir = v & 0x1F;
                    self.jtagc_loads.push(self.jtagc_ir);
                    self.once_mute = false;
                    let two = self.z7 && self.core1.is_some();
                    match self.jtagc_ir {
                        e200::IR_ACCESS_AUX_TAP_ONCE => {
                            self.select(0);
                            self.once_owns = true;
                        }
                        e200::IR_ACCESS_AUX_ONCE_1 if two => {
                            self.select(1);
                            self.once_owns = true;
                        }
                        crate::e200_multi::IR_ACCESS_AUX_PAR if two => {
                            self.select(0);
                            self.par = true;
                            self.once_owns = true;
                        }
                        crate::e200_client::IR_NXDM | crate::e200_client::IR_NXDM_B | crate::e200_client::IR_SIPI | crate::e200_etpu::IR_NDEDI | crate::e200_etpu::IR_NSEDI if self.z7 => {
                            self.client = Some(self.jtagc_ir);
                            self.client_nexus = false;
                            self.client_sel = None;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        tdo
    }

    fn set_reset(&mut self, asserted: bool) {
        // a pin reset leaves SIU_RSR with ERS alone (RM §8.2.2); an internal one writes its own after this
        if self.z7 && asserted && !self.in_reset {
            for (i, b) in (1u32 << 30).to_be_bytes().into_iter().enumerate() {
                self.siu.insert(SIU_RSR + i as u32, b);
            }
        }
        if asserted != self.in_reset && self.core1.is_some() {
            // RESET_B resets both cores (the fake's Core1 isn't held in reset after it: it spins where it was)
            self.swap_core();
            let (was, pc, pulses) = (self.in_reset, self.run_pc, self.reset_pulses);
            self.set_reset_core(asserted);
            (self.in_reset, self.run_pc, self.reset_pulses) = (was, pc, pulses);
            self.swap_core();
        }
        self.set_reset_core(asserted);
        if self.z7 && !asserted && !self.debug {
            self.once_mute = true;
        }
    }

    /// One OSR capture's worth of [`FakeE200::internal_reset_in`]: count down, then hold the part
    /// in reset for a few captures (the OnCE's OSR says RESET, as it does under RESET_B) and let it go
    fn internal_reset_tick(&mut self) {
        if self.internal_reset_left > 0 {
            self.internal_reset_left -= 1;
            if self.internal_reset_left == 0 {
                self.set_reset(false);
            }
            return;
        }
        match self.internal_reset_in {
            Some(0) => {
                self.internal_reset_in = None;
                self.set_reset(true);
                self.internal_reset_left = INTERNAL_RESET_CAPTURES;
                let w = self.internal_reset_rsr;
                for i in 0..4 {
                    self.siu.insert(SIU_RSR + i, (w >> (24 - 8 * i)) as u8);
                }
            }
            Some(n) => self.internal_reset_in = Some(n - 1),
            _ => {}
        }
    }

    fn set_reset_core(&mut self, asserted: bool) {
        if asserted && !self.in_reset {
            self.in_reset = true;
            self.debug = false;
            self.err = false;
            self.dbcr0 &= dbcr0::EDM;
            // RESET_B clears DBERC0 on the DEVB, though the CRM says p_reset_b leaves it (DB36, G9161)
            if self.z7 {
                self.dberc0 = 0;
            }
        } else if !asserted && self.in_reset {
            self.in_reset = false;
            self.sick = false;
            self.reset_pulses += 1;
            self.msr = 0;
            // the MPC5777C's reset sequence loses a debug request made while RESET_B was held (DEVB, 2026-12-04)
            if self.z7 {
                self.ocr = 0;
            }
            if self.ocr & ocr::DR != 0 {
                self.debug = true;
                self.cpuscr = Cpuscr { pc: 0xFFFF_FFFC, ctl: ctl::PCINV, ..Default::default() };
            } else {
                self.run_pc = self.reset_pc;
            }
        }
    }
}

impl Transport for FakeE200 {
    fn command(&mut self, req: &[u8]) -> Result<Vec<u8>, Error> {
        self.log.push(req.to_vec());
        if req.len() > self.max_request {
            return Err(Error::Transport(format!("request of {} bytes, the packet is {}", req.len(), self.max_request)));
        }
        let id = req[0];
        Ok(match id {
            ID_INFO => match req[1] {
                info::CAPABILITIES => vec![ID_INFO, 1, 0x03],
                _ => vec![ID_INFO, 0],
            },
            ID_CONNECT => {
                self.port = if req[1] == 2 { 2 } else { 1 };
                vec![ID_CONNECT, self.port]
            }
            ID_DISCONNECT => vec![id, DAP_OK],
            ID_TRANSFER_CONFIGURE | ID_SWJ_CLOCK | ID_JTAG_CONFIGURE => vec![id, DAP_OK],
            ID_SWJ_PINS => {
                if req[2] & 0x80 != 0 {
                    self.set_reset(req[1] & 0x80 == 0);
                }
                vec![id, if self.in_reset { 0x00 } else { 0x80 }]
            }
            ID_SWJ_SEQUENCE => {
                let bits = if req[1] == 0 { 256 } else { req[1] as usize };
                for k in 0..bits {
                    let tms = req[2 + k / 8] >> (k % 8) & 1 != 0;
                    self.tck(tms, true);
                }
                vec![id, DAP_OK]
            }
            ID_JTAG_SEQUENCE => {
                if self.port != 2 {
                    return Ok(vec![id, DAP_ERROR]);
                }
                let n = req[1] as usize;
                let mut i = 2;
                let mut out = vec![id, DAP_OK];
                for _ in 0..n {
                    let info = req[i];
                    i += 1;
                    let tck = if info & 0x3F == 0 { 64 } else { (info & 0x3F) as usize };
                    let tms = info & 0x40 != 0;
                    let capture = info & 0x80 != 0;
                    let nbytes = tck.div_ceil(8);
                    let tdi = req[i..i + nbytes].to_vec();
                    i += nbytes;
                    let mut cap = vec![0u8; nbytes];
                    for k in 0..tck {
                        if self.tck(tms, tdi[k / 8] >> (k % 8) & 1 != 0) {
                            cap[k / 8] |= 1 << (k % 8);
                        }
                    }
                    if capture {
                        out.extend(cap);
                    }
                }
                out
            }
            _ => vec![0xFF],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;

    #[test]
    fn jtagc_idcode_and_hand_over() {
        let mut d = Dap::new(FakeE200::new());
        d.connect(Port::Jtag).unwrap();
        let s = crate::jtag::scan_chain(&mut d).unwrap();
        assert_eq!(s.taps[0].idcode, Some(IDCODE));
        assert_eq!(s.ir.unwrap().total, 5);
        // the IR length scan's Update-IR loads BYPASS, never 00000 (not one of RM Table 35-3's opcodes)
        assert_eq!(d.transport.jtagc_loads, vec![0x1F]);
        // and `dory scan` doesn't try SWD on the chain
        let sc = crate::scan(&mut d, crate::ScanOptions::default()).unwrap();
        assert!(matches!(&sc.swd, Some(Err(e)) if e.contains("e200")), "{:?}", sc.swd);
        assert_eq!(d.transport.jtagc_loads, vec![0x1F, 0x1F]);
        // after ACCESS_AUX_TAP_ONCE the IR is ten bits and captures the OSR
        use crate::e200::{Jtag, Scan};
        let r = d.scans(&[Scan::ir(0x11, 5), Scan::ir(0x211, 10)]).unwrap();
        assert_eq!(value(&r[0]) as u32, e200::JTAGC_IR_CAPTURE);
        assert_eq!(value(&r[1]) as u16 & 7, 1);
        // a Pause-DR pass gives the TAP back: the IR is five bits again
        d.pause_dr().unwrap();
        let r = d.scans(&[Scan::ir(0x01, 5), Scan::dr(0, 32)]).unwrap();
        assert_eq!(value(&r[0]) as u32, e200::JTAGC_IR_CAPTURE);
        assert_eq!(value(&r[1]) as u32, IDCODE);
    }

    #[test]
    fn reset_b_clears_dberc0_on_a_z7() {
        let mut f = FakeE200::new_z7();
        f.dberc0 = 0x400A_0000;
        f.set_reset(true);
        f.set_reset(false);
        assert_eq!(f.dberc0, 0, "G9161: the DEVB clears it");
    }

    #[test]
    fn dbcr0_first_write_sets_only_edm() {
        let mut f = FakeE200::new();
        f.once_owns = true;
        f.ocmd = rs::DBCR0;
        f.shift = bits(0xFFFF_FFFF, 32);
        f.update_dr();
        assert_eq!(f.dbcr0, dbcr0::EDM);
        f.update_dr();
        assert_eq!(f.dbcr0, 0xFFFF_FFFF);
    }
}

/// An eTPU engine as its Nexus sees it: a microPC that moves 4 a microcycle (the fake's own guess; P104's F0 spins on
/// one word), DC as written, halt/step/resume as §60.8.3 has them
#[derive(Clone, Debug)]
pub struct FakeEtpu {
    pub dc: u32,
    pub halted: bool,
    pub mpc: u32,
    pub stepped: bool,
    /// microcycles run while not halted, at each register read (stands in for time)
    pub per_read: u32,
    /// the breakpoint registers etc., as written
    pub regs: std::collections::BTreeMap<u8, u32>,
    /// halted by instruction breakpoint 1 or 2 (DS HWB and its BP bit)
    pub hit: Option<u8>,
    /// resumed since the last read: a breakpoint at the microPC it resumed from doesn't halt it again at once
    pub resumed: bool,
}

impl FakeEtpu {
    pub fn running(mpc: u32) -> FakeEtpu {
        FakeEtpu { dc: 0, halted: false, mpc, stepped: false, per_read: 1, regs: Default::default(), hit: None, resumed: false }
    }

    fn read(&mut self, idx: u8) -> u32 {
        use crate::e200_etpu::{bw, dc, ds, reg};
        if !self.halted && self.dc & dc::DBE != 0 && !std::mem::take(&mut self.resumed) {
            // an armed breakpoint: the running thread gets there between two reads (time stands still
            // otherwise), and halts before the word runs, as on the DEVB (etpu-nexus.md run 3)
            for (slot, c, a) in [(1u8, reg::BWC1, reg::BWA1), (2, reg::BWC2, reg::BWA2)] {
                let bwc = self.regs.get(&c).copied().unwrap_or(0);
                let bwo = bwc & bw::BWO_MASK;
                if bwc & (0b11 << 30) != bw::BWE_BREAK || ![bw::BWO_INSN, bw::BWO_DATA_ADDR, bw::BWO_DATA_BOTH].contains(&bwo) {
                    continue;
                }
                // an instruction breakpoint halts at its word; a data one wherever the thread is (the fake has no
                // SPRAM traffic, so any data breakpoint is taken as met)
                if bwo == bw::BWO_INSN {
                    self.mpc = self.regs.get(&a).copied().unwrap_or(0) & 0xFFFC;
                }
                self.halted = true;
                self.stepped = false;
                self.hit = Some(slot);
                break;
            }
        }
        if !self.halted {
            self.mpc = (self.mpc + 4 * self.per_read) & 0x3FFF;
        }
        match idx {
            reg::DC => self.dc,
            reg::DS => {
                if self.halted {
                    let bp = self.hit.map_or(0, |s| ds::HWB | (0x40 >> (s - 1)) << ds::BP_SHIFT);
                    ds::DBS | if self.stepped { ds::SSS } else { 0 } | ds::HAT | bp
                } else {
                    0
                }
            }
            reg::MPC if self.halted => self.mpc,
            // halted: Z and the channel's FLAG0, HSR 0b011 (made up)
            reg::CFSR if self.halted => 1 << 28 | 0b011 << 12 | 1 << 11,
            reg::BWC1 | reg::BWC2 | reg::BWA1 | reg::BWA2 | reg::BWD1 | reg::BWD2 => self.regs.get(&idx).copied().unwrap_or(0),
            _ => 0,
        }
    }

    fn write(&mut self, idx: u8, v: u32) {
        use crate::e200_etpu::{dc, reg};
        if idx == reg::INST && self.halted {
            // an E4 jump (top bits 0b1111_0111_11, FLS bit 4 0): microPC = BAF (bits 18:5) as a byte address
            if v & 0xFFC0_0000 == 0xF7C0_0000 {
                self.mpc = ((v >> 5 & 0x3FFF) * 4) & 0x3FFF;
            }
            return;
        }
        if idx != reg::DC {
            self.regs.insert(idx, v);
            return;
        }
        let dbe = v & dc::DBE != 0;
        if dbe && v & dc::DBR != 0 {
            self.halted = true;
            self.stepped = false;
        } else if self.halted && dbe && v & dc::SS != 0 && v & dc::CBR != 0 {
            self.mpc = (self.mpc + 4) & 0x3FFF;
            self.stepped = true;
        } else if self.halted && (v & dc::CBR != 0 || !dbe) {
            self.halted = false;
            self.stepped = false;
            self.hit = None;
            self.resumed = true;
        }
        self.dc = v & !dc::CBR;
    }
}

/// G9534: whether an access is on the MPC5777C's map; off it, a bus error, as on the chip. In tests (and with
/// DORY_FAKE_STRICT set, as tests/cli.rs does) the fake stops instead: Dory itself never goes off the map (an
/// MPC560xB address on the z7 path, as G9531 found by hand), so every z7 test checks that
fn on_map_5777c(a: u32, n: u32, what: &str) -> bool {
    // an end of 0 is the top of the 4 GB space
    let hit = |lo: u32, hi: u32| {
        let hi = if hi == 0 { 1u64 << 32 } else { hi as u64 };
        (lo as u64..hi).contains(&(a as u64)) && a as u64 + n as u64 <= hi
    };
    let on = crate::fake_map_5777c::SLOTS_5777C.iter().any(|&(lo, hi)| hit(lo, hi)) || MEMORY_5777C.iter().any(|&(lo, hi, _)| hit(lo, hi));
    if !on && strict_fake() {
        panic!("G9534: a {what} of {n} bytes at {a:#010x}, outside the MPC5777C's map (the SVD's slots and RM Table 4-1's memories): an MPC560xB address on the z7 path?");
    }
    on
}

/// The MPC5777C's memories, which the SVD has no address block for: (start, end, what)
const MEMORY_5777C: &[(u32, u32, &str)] = &[
    (0x0000_0000, 0x0100_0000, "flash, the part file's [memory]"),
    (0x4000_0000, 0x4008_0000, "SRAM, the part file's [memory]"),
    (0xFFFF_C000, 0x0000_0000, "BAM, the part file's [memory]"),
    // MPC5777CRM Rev. 8 Table 4-1: each a 16 KB slot of its own, no SVD address block
    (0xC3FC_8000, 0xC3FD_8000, "eTPU_A/B parameter RAM, its mirror and code RAM"),
    (0xFFE0_8000, 0xFFE1_4000, "eTPU_C parameter RAM, its mirror and code RAM"),
];

/// G9568: an access, any path, to a reserved word of a peripheral block (no register there in the SVD): a bus error
/// (Nexus) or a machine check (the core, `core_load`); in tests a stop, so every command is held to the registers
/// (whole: every byte accessed is reserved. A word read of a 16-bit register with a reserved half next to it, SSCM
/// STATUS or a SIU PCR pair, is how Dory reads those, with no 16-bit path, and the board has answered it many times)
fn reserved_access(a: u32, n: u32, what: &str) -> bool {
    if crate::e200::reserved_5777c(a, n).iter().map(|(x, y)| y - x).sum::<u32>() < n {
        return false;
    }
    // what Dory reads there on purpose over Nexus (this path; a core load stops earlier, in `core_load`)
    if crate::e200::NEXUS_RESERVED_OK_5777C.iter().any(|&(lo, hi)| lo <= a && a + n <= hi) {
        return false;
    }
    if strict_fake() {
        panic!("G9568: a {what} at {a:#010x}, a reserved offset (no register in the SVD): Dory should go around it");
    }
    true
}

/// G9564: the CSE slot is G4: Dory refuses it before the probe, so reaching the fake there means a path around
/// the gate. In tests a stop; otherwise a bus error
fn cse_5777c(a: u32, what: &str) -> bool {
    let Some((_, _, name, g)) = crate::e200::g4_never_5777c(a, 1) else {
        return false;
    };
    if strict_fake() {
        panic!("{g}: a {what} at {a:#010x} in {name}, which Dory never touches (G4)");
    }
    true
}

/// In tests (cfg(test), or DORY_FAKE_STRICT as tests/cli.rs sets it) the z7 fake stops where the chip would only
/// bus-error or machine-check, so a test sees Dory going there (G9534, G9539)
fn strict_fake() -> bool {
    cfg!(test) || std::env::var_os("DORY_FAKE_STRICT").is_some()
}

impl FakeE200 {
    /// G9539: the block at `a` when its SIU_HLTn bits (dulse's model, fake_map_5777c.rs) are all set: the chip
    /// bus-errors a Nexus access there and machine-checks a core one (G7605, G8530). Dory skips halted blocks, so in
    /// tests the fake stops on one
    fn halted_5777c(&self, a: u32, what: &str) -> Option<&'static str> {
        let word = |w: u32| (0..4).fold(0u32, |v, i| v << 8 | *self.siu.get(&(w + i)).unwrap_or(&0) as u32);
        let b = crate::fake_map_5777c::HALTS_5777C.iter().find(|(lo, hi, c, _)| (*lo..*hi).contains(&a) && c.iter().all(|&(w, m)| word(w) & m != 0)).map(|x| x.3)?;
        if strict_fake() {
            panic!("G9539: a {what} at {a:#010x} in {b}, which its SIU_HLTn bit halts: Dory should skip a halted block");
        }
        Some(b)
    }
}
