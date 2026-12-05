//! MPC5777C C55 flash (C55FMC) erase and program through the debugger, driven from the host: the registers and
//! the array's interlock writes go over the core's Nexus 3 read/write access (e200_nexus.rs) with the core
//! halted, so nothing on the chip fetches from the flash while a partition is busy and no routine runs in
//! SRAM. MPC5777C RM Rev. 8 chapter 26 (C55FMC at 0xFFFE_8000) and chapter 25 (PFLASH).
//!
//! Erase (RM §26.6.1.3): the blocks unlocked in LOCKn, MCR[ERS], the blocks selected in SELn, an interlock
//! write to an address in one of them, MCR[EHV], MCR[DONE] polled, MCR[PEG] checked, EHV and ERS cleared,
//! the selects cleared, the locks put back as they were.
//!
//! Program (RM §26.6.1.2): MCR[PGM], then up to 128 bytes of one quad page (address bits 6:2) written as
//! 64-bit words, the first of them the interlock write, MCR[EHV], DONE polled, PEG checked, EHV cleared; then
//! the next quad page; PGM cleared at the end. Only whole erased doublewords are programmed: the RM allows
//! one program per 64-bit ECC segment between erases, and a doubleword that already holds data is refused
//! here before anything is written. Doublewords that would stay all ones are not written.
//!
//! The array is never read between an interlock write and DONE: on the MPC5777C-DEVB (2026-12-04) a program
//! whose interlock write was read back straight after it (dory's `e200 poke` and `e200 nexus write` both did)
//! latched the address (TDM_LFPAR showed it), ended with PEG set, and left the doublewords all ones.
//!
//! What this refuses, whatever is asked: the High blocks (the CSE's, LOCK1, RM §26.1.2), the UTest block
//! (0x0040_0000), anything outside LowMid (0x0000_0000-0x0003_FFFF) and Large (0x0080_0000-0x00FF_FFFF), and
//! a block whose OPPn bit marks it one time programmable. LOCK0's TSLOCK (UTest) is never cleared. PASS's
//! locks only act from the OEM Production life cycle on (RM §67.3.7); this module reads PASS_LCSTAT and refuses
//! to start unless it says Customer Delivery, where a failed erase or program can't lock anything for good.
//! The TDM may refuse an erase of a block in a tamper region whose diary hasn't been written (RM ch. 68); that
//! shows as PEG clear and is reported, never worked around (no diary or override writes).

use crate::dap::Error;
use crate::e200::{Jtag, Once};
use crate::e200_nexus::Size;
use crate::clock::Instant;
use std::time::Duration;

pub const BASE: u32 = 0xFFFE_8000;
pub const MCR: u32 = BASE;
pub const LOCK0: u32 = BASE + 0x10;
pub const LOCK2: u32 = BASE + 0x18;
pub const SEL0: u32 = BASE + 0x38;
pub const SEL2: u32 = BASE + 0x40;
pub const OPP0: u32 = BASE + 0x80;
pub const OPP2: u32 = BASE + 0x88;
/// PASS_LCSTAT: LIFE in bits 2:0 (RM Table 67, 011 Customer Delivery)
pub const PASS_LCSTAT: u32 = 0xFFFF_4000;
/// TDM_LFPAR: the last address the flash programmed (or tried to)
pub const TDM_LFPAR: u32 = 0xFFF1_8004;

pub mod mcr {
    pub const DONE: u32 = 0x0400;
    pub const PEG: u32 = 0x0200;
    pub const PGM: u32 = 0x0010;
    pub const PSUS: u32 = 0x0008;
    pub const ERS: u32 = 0x0004;
    pub const ESUS: u32 = 0x0002;
    pub const EHV: u32 = 0x0001;
}

/// One erase block: which LOCK/SEL/OPP register pair (0 or 2) and the bit in it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub base: u32,
    pub size: u32,
    /// 0: LOCK0/SEL0/OPP0 (Low and Mid), 2: LOCK2/SEL2/OPP2 (the first 32 of the 256 KB blocks)
    pub reg: u8,
    pub bit: u32,
    pub name: &'static str,
}

/// The blocks this module will touch (RM Table 4-2 and §26.1.3.1/3; Low blocks in LOCK0 bits 16-17 as integers,
/// Mid blocks in bits 0-1, Large block k in LOCK2 bit k)
pub fn blocks() -> Vec<Block> {
    let mut v = vec![
        Block { base: 0x0000_0000, size: 0x1_0000, reg: 0, bit: 1 << 16, name: "Low 0" },
        Block { base: 0x0001_0000, size: 0x1_0000, reg: 0, bit: 1 << 17, name: "Low 1" },
        Block { base: 0x0002_0000, size: 0x1_0000, reg: 0, bit: 1 << 0, name: "Mid 0" },
        Block { base: 0x0003_0000, size: 0x1_0000, reg: 0, bit: 1 << 1, name: "Mid 1" },
    ];
    for k in 0..32u32 {
        v.push(Block { base: 0x0080_0000 + k * 0x4_0000, size: 0x4_0000, reg: 2, bit: 1 << k, name: "Large" });
    }
    v
}

pub fn block_at(addr: u32) -> Result<Block, Error> {
    if (0x0040_0000..0x0040_4000).contains(&addr) {
        return Err(refuse(format!("{addr:#010x} is the UTest block: never written here")));
    }
    if (0x0060_0000..0x0060_8000).contains(&addr) {
        return Err(refuse(format!("{addr:#010x} is a High block, the CSE's: not written here")));
    }
    blocks().into_iter().find(|b| (b.base..b.base + b.size).contains(&addr)).ok_or_else(|| refuse(format!("{addr:#010x} isn't in the LowMid or Large blocks")))
}

fn refuse(m: String) -> Error {
    Error::Transport(format!("refused: {m}"))
}

fn err(m: String) -> Error {
    Error::Transport(m)
}

fn opp_reg(b: &Block) -> u32 {
    if b.reg == 0 {
        OPP0
    } else {
        OPP2
    }
}

/// What an operation did, for the CLI
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Report {
    pub erased: Vec<String>,
    pub programmed_bytes: usize,
    pub quad_pages: usize,
    pub seconds: f64,
    pub mcr_after: String,
}

fn r32<J: Jtag>(o: &mut Once<J>, a: u32) -> Result<u32, Error> {
    Ok(o.nexus_read_words(a, 1, Size::Word)?[0])
}

fn w32<J: Jtag>(o: &mut Once<J>, a: u32, v: u32) -> Result<(), Error> {
    o.nexus_write_words(a, &[v], Size::Word)
}

/// The checks every operation makes first: the core halted, the life cycle Customer Delivery, the controller
/// idle, and none of `blocks` one time programmable
fn preflight<J: Jtag>(o: &mut Once<J>, bl: &[Block]) -> Result<(), Error> {
    if !o.halted() {
        return Err(err("the core must be halted (it would fetch from a busy partition)".into()));
    }
    let lc = r32(o, PASS_LCSTAT)?;
    if lc & 7 != 0b011 {
        return Err(refuse(format!("PASS_LCSTAT {lc:#010x}: life cycle {:03b}, not Customer Delivery (011); PASS locks would act", lc & 7)));
    }
    let m = r32(o, MCR)?;
    if m & (mcr::PGM | mcr::ERS | mcr::EHV | mcr::PSUS | mcr::ESUS) != 0 {
        return Err(err(format!("C55FMC_MCR {m:#010x}: an operation is already under way")));
    }
    for b in bl {
        let opp = r32(o, opp_reg(b))?;
        if opp & b.bit != 0 {
            return Err(refuse(format!("{} at {:#010x} is one time programmable (OPP{} {opp:#010x})", b.name, b.base, b.reg)));
        }
    }
    Ok(())
}

fn wait_done<J: Jtag>(o: &mut Once<J>, timeout: Duration, what: &str) -> Result<u32, Error> {
    let t = Instant::now();
    loop {
        let m = r32(o, MCR)?;
        if m & mcr::DONE != 0 {
            return Ok(m);
        }
        if t.elapsed() > timeout {
            return Err(err(format!("{what}: MCR {m:#010x}, DONE not set in {timeout:?}")));
        }
    }
}

/// Unlock `bl` in their LOCK registers, run `f`, then put the LOCK registers back whatever happened
fn unlocked<J: Jtag, T>(o: &mut Once<J>, bl: &[Block], f: impl FnOnce(&mut Once<J>) -> Result<T, Error>) -> Result<T, Error> {
    let before0 = r32(o, LOCK0)?;
    let before2 = r32(o, LOCK2)?;
    let (mut c0, mut c2) = (0u32, 0u32);
    for b in bl {
        if b.reg == 0 {
            c0 |= b.bit;
        } else {
            c2 |= b.bit;
        }
    }
    if c0 != 0 {
        w32(o, LOCK0, before0 & !c0)?;
    }
    if c2 != 0 {
        w32(o, LOCK2, before2 & !c2)?;
    }
    let r = f(o);
    // the controller back to user mode read before the locks go back (a LOCK write isn't taken mid-operation)
    let m = r32(o, MCR).unwrap_or(0);
    if m & mcr::EHV != 0 {
        let _ = w32(o, MCR, m & (mcr::PGM | mcr::ERS));
    }
    let _ = w32(o, MCR, 0);
    if c0 != 0 {
        w32(o, LOCK0, before0)?;
    }
    if c2 != 0 {
        w32(o, LOCK2, before2)?;
    }
    r
}

/// Erase the blocks holding each of `addrs` (one block per address, each named once)
pub fn erase<J: Jtag>(o: &mut Once<J>, addrs: &[u32], timeout: Duration) -> Result<Report, Error> {
    let t = Instant::now();
    let mut bl: Vec<Block> = vec![];
    for &a in addrs {
        let b = block_at(a)?;
        if !bl.contains(&b) {
            bl.push(b);
        }
    }
    preflight(o, &bl)?;
    let (mut s0, mut s2) = (0u32, 0u32);
    for b in &bl {
        if b.reg == 0 {
            s0 |= b.bit;
        } else {
            s2 |= b.bit;
        }
    }
    let first = bl[0].base;
    let m = unlocked(o, &bl, |o| {
        w32(o, MCR, mcr::ERS)?;
        w32(o, SEL0, s0)?;
        w32(o, SEL2, s2)?;
        // the erase interlock write: any data, an address in a selected block
        o.nexus_write_words(first, &[0xFFFF_FFFF, 0xFFFF_FFFF], Size::Double)?;
        w32(o, MCR, mcr::ERS | mcr::EHV)?;
        let m = wait_done(o, timeout, "erase")?;
        w32(o, MCR, mcr::ERS)?;
        w32(o, MCR, 0)?;
        w32(o, SEL0, 0)?;
        w32(o, SEL2, 0)?;
        Ok(m)
    })?;
    if m & mcr::PEG == 0 {
        return Err(Error::Fault(format!("erase of {}: MCR {m:#010x}, PEG clear (a lock, a tamper region, or the TDM refused it)", names(&bl))));
    }
    Ok(Report { erased: bl.iter().map(|b| format!("{} {:#010x}", b.name, b.base)).collect(), seconds: t.elapsed().as_secs_f64(), mcr_after: format!("{:#010x}", r32(o, MCR)?), ..Default::default() })
}

fn names(bl: &[Block]) -> String {
    bl.iter().map(|b| format!("{} {:#010x}", b.name, b.base)).collect::<Vec<_>>().join(", ")
}

/// Program `words` (big-endian words in address order) at `addr` (8-byte aligned, a whole number of doublewords).
/// Every doubleword that changes must read all ones first.
pub fn program<J: Jtag>(o: &mut Once<J>, addr: u32, words: &[u32], timeout: Duration) -> Result<Report, Error> {
    let t = Instant::now();
    if addr & 7 != 0 || words.len() % 2 != 0 {
        return Err(err(format!("{addr:#010x}, {} words: program whole doublewords, 8-byte aligned", words.len())));
    }
    let end = addr.wrapping_add(4 * words.len() as u32);
    let mut bl: Vec<Block> = vec![];
    let mut a = addr;
    while a < end {
        let b = block_at(a)?;
        bl.push(b);
        a = b.base + b.size;
    }
    preflight(o, &bl)?;
    // what is there now: a doubleword to program must be erased (one program per ECC segment)
    let now = o.nexus_read_words(addr, words.len(), Size::Double)?;
    let mut todo: Vec<usize> = vec![];
    for d in 0..words.len() / 2 {
        let (want, have) = (&words[2 * d..2 * d + 2], &now[2 * d..2 * d + 2]);
        if want == [0xFFFF_FFFF, 0xFFFF_FFFF] || want == have {
            continue;
        }
        if have != [0xFFFF_FFFF, 0xFFFF_FFFF] {
            return Err(refuse(format!("{:#010x} holds {:#010x} {:#010x}, not erased: erase its block first", addr + 8 * d as u32, have[0], have[1])));
        }
        todo.push(d);
    }
    let mut pages = 0;
    unlocked(o, &bl, |o| {
        let mut i = 0;
        while i < todo.len() {
            let qp = (addr + 8 * todo[i] as u32) & !0x7F;
            let mut j = i;
            while j < todo.len() && (addr + 8 * todo[j] as u32) & !0x7F == qp {
                j += 1;
            }
            w32(o, MCR, mcr::PGM)?;
            // runs of consecutive doublewords, each one block write (RWA counts up): the first write is the
            // interlock write; nothing reads the array until DONE
            let mut k = i;
            while k < j {
                let mut e = k + 1;
                while e < j && todo[e] == todo[e - 1] + 1 {
                    e += 1;
                }
                let (d0, d1) = (todo[k], todo[e - 1] + 1);
                o.nexus_write_words(addr + 8 * d0 as u32, &words[2 * d0..2 * d1], Size::Double)?;
                k = e;
            }
            w32(o, MCR, mcr::PGM | mcr::EHV)?;
            let m = wait_done(o, timeout, "program")?;
            w32(o, MCR, mcr::PGM)?;
            if m & mcr::PEG == 0 {
                w32(o, MCR, 0)?;
                return Err(Error::Fault(format!("program of the quad page at {qp:#010x}: MCR {m:#010x}, PEG clear")));
            }
            pages += 1;
            i = j;
        }
        w32(o, MCR, 0)?;
        Ok(())
    })?;
    let back = o.nexus_read_words(addr, words.len(), Size::Double)?;
    if let Some(k) = (0..words.len()).find(|&k| back[k] != words[k] && !(words[k] == 0xFFFF_FFFF && back[k] == now[k])) {
        return Err(Error::Fault(format!("{:#010x} reads {:#010x} after programming {:#010x}", addr + 4 * k as u32, back[k], words[k])));
    }
    Ok(Report { programmed_bytes: 8 * todo.len(), quad_pages: pages, seconds: t.elapsed().as_secs_f64(), mcr_after: format!("{:#010x}", r32(o, MCR)?), ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;
    use crate::fake_e200::FakeE200;

    fn z7() -> Once<Dap<FakeE200>> {
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        o.halt().unwrap();
        o
    }

    const T: Duration = Duration::from_millis(200);

    #[test]
    fn program_erase_and_the_locks_put_back() {
        let mut o = z7();
        let w: Vec<u32> = (0..40u32).map(|k| 0xA500_0000 | k * 0x10203).collect();
        let r = program(&mut o, 0x0080_1000, &w, T).unwrap();
        assert_eq!((r.programmed_bytes, r.quad_pages), (160, 2));
        assert_eq!(o.nexus_read_words(0x0080_1000, 40, Size::Word).unwrap(), w);
        let c = o.j.transport.c55.clone();
        assert_eq!((c.lock0, c.lock2, c.mcr), (0xBFFF_FFFF, 0xFFFF_FFFF, 0x600), "locks back, controller idle");
        // a doubleword already programmed is refused before anything is written
        let before = o.j.transport.c55.programs;
        assert!(format!("{:?}", program(&mut o, 0x0080_1000, &[0, 0], T)).contains("not erased"));
        assert_eq!(o.j.transport.c55.programs, before);
        // the same data again is nothing to do
        assert_eq!(program(&mut o, 0x0080_1000, &w, T).unwrap().quad_pages, 0);
        let r = erase(&mut o, &[0x0080_1234], T).unwrap();
        assert_eq!(r.erased, ["Large 0x00800000"]);
        assert_eq!(o.nexus_read_words(0x0080_1000, 4, Size::Word).unwrap(), [0xFFFF_FFFF; 4]);
        assert_eq!(o.j.transport.c55.lock2, 0xFFFF_FFFF);
        // LowMid: Mid 1 in LOCK0 bit 1
        program(&mut o, 0x0003_0000, &[1, 2], T).unwrap();
        assert_eq!(o.nexus_read_words(0x0003_0000, 2, Size::Word).unwrap(), [1, 2]);
        assert_eq!(o.j.transport.c55.lock0, 0xBFFF_FFFF);
    }

    /// The DEVB's lesson as the fake has it: an array read between the interlock write and EHV leaves the program
    /// writing ones, PEG set all the same. program() never reads there; this is the control.
    #[test]
    fn a_read_before_ehv_loses_the_data() {
        let mut o = z7();
        w32(&mut o, LOCK2, 0xFFFF_FFFE).unwrap();
        w32(&mut o, MCR, mcr::PGM).unwrap();
        o.nexus_write_words(0x0080_2000, &[0x1234_5678, 0x9ABC_DEF0], Size::Double).unwrap();
        o.nexus_read_words(0x0080_2000, 2, Size::Double).unwrap();
        w32(&mut o, MCR, mcr::PGM | mcr::EHV).unwrap();
        assert_ne!(r32(&mut o, MCR).unwrap() & mcr::PEG, 0);
        w32(&mut o, MCR, mcr::PGM).unwrap();
        w32(&mut o, MCR, 0).unwrap();
        assert_eq!(o.nexus_read_words(0x0080_2000, 2, Size::Word).unwrap(), [0xFFFF_FFFF; 2]);
        assert_eq!(o.j.transport.c55.lfpar, 0x0080_2000);
    }

    #[test]
    fn what_is_refused_before_any_write() {
        let mut o = z7();
        o.j.transport.c55.opp2 = 1;
        assert!(format!("{:?}", erase(&mut o, &[0x0080_0000], T)).contains("one time programmable"));
        o.j.transport.c55.opp2 = 0;
        o.j.transport.c55.lcstat = 0x8000_0002;
        assert!(format!("{:?}", program(&mut o, 0x0080_0000, &[1, 2], T)).contains("Customer Delivery"));
        o.j.transport.c55.lcstat = 0x8000_0003;
        assert!(format!("{:?}", erase(&mut o, &[0x0060_0000], T)).contains("CSE"));
        assert!(format!("{:?}", program(&mut o, 0x0040_0000, &[1, 2], T)).contains("UTest"));
        assert_eq!((o.j.transport.c55.programs, o.j.transport.c55.erases), (0, 0));
        // a running core
        o.resume().unwrap();
        assert!(format!("{:?}", erase(&mut o, &[0x0080_0000], T)).contains("halted"));
        assert_eq!(o.j.transport.c55.erases, 0);
    }

    #[test]
    fn the_block_map_and_what_is_refused() {
        assert_eq!(block_at(0x0080_0000).unwrap().bit, 1);
        assert_eq!(block_at(0x0084_0010).unwrap().bit, 2);
        assert_eq!(block_at(0x00FF_FFFC).unwrap().bit, 1 << 31);
        assert_eq!(block_at(0x0000_0000).unwrap().bit, 1 << 16);
        assert_eq!(block_at(0x0003_FFFC).unwrap().bit, 1 << 1);
        for a in [0x0040_0000u32, 0x0060_0000, 0x0060_4000, 0x0004_0000, 0x0100_0000, 0x4000_0000] {
            assert!(format!("{:?}", block_at(a)).contains("refused"), "{a:#x}");
        }
    }
}
