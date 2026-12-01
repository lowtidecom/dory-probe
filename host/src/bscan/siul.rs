//! The MPC560xB SIUL as a [`PinList`] (dulse-design docs/144 §144.2 on an e200 part), so `dory pins` and the
//! boundary-scan checks drive the pads the way they drive an STM32's GPIO: field writes the probe makes with the
//! core halted. There's no dulse model for this part's GPIO yet, so the list is built here from the RM:
//!
//! - PCR[n] (16 bits, SIUL + 0x40 + 2n, RM Rev. 2 §20.5.3.8): pad n is port n / 16, bit n % 16 (PCR[20] is PB[4]).
//!   32-bit accesses are allowed ("16- and 32-bit accesses to the PCRx registers are supported"), and the core is
//!   big-endian, so the word at SIUL + 0x40 + 4k holds PCR[2k] in bits 31:16 and PCR[2k+1] in bits 15:0.
//!   Fields (LSB 0): SMC 14, APC 13, PA 11:10, OBE 9, IBE 8, ODE 5, SRC 2, WPE 1, WPS 0.
//! - PGPDO / PGPDI (SIUL + 0xC00 / 0xC40, §20.5.3.12-13): two ports a word, "the most significant bit of the
//!   parallel port register corresponds to the least significant pin", so pad n is bit 31 - n % 32 of word n / 32.
//!
//! A pull is IBE with WPE (and WPS for up), OBE off; a drive is OBE and IBE with the level in PGPDO, written
//! before the PCR (the list's register order). APC, PA and ODE are cleared in every state, so the pad is a GPIO
//! while it is tested, and put back after by the check's restore. SMC and SRC are left alone.

use crate::pins::{FieldOp, Pin, PinList, PinOps};
use serde::Deserialize;

pub const SIUL: u32 = 0xC3F9_0000;
pub const PCR0: u32 = SIUL + 0x40;
pub const PGPDO0: u32 = SIUL + 0xC00;
pub const PGPDI0: u32 = SIUL + 0xC40;
/// PCR[0..148] (RM: 149 registers)
pub const PCRS: u16 = 149;

pub mod pcr {
    pub const SMC: u16 = 1 << 14;
    pub const APC: u16 = 1 << 13;
    pub const PA: u16 = 0b11 << 10;
    pub const OBE: u16 = 1 << 9;
    pub const IBE: u16 = 1 << 8;
    pub const ODE: u16 = 1 << 5;
    pub const SRC: u16 = 1 << 2;
    pub const WPE: u16 = 1 << 1;
    pub const WPS: u16 = 1 << 0;
    /// the fields every test state sets
    pub const TESTED: u16 = APC | PA | OBE | IBE | ODE | WPE | WPS;
}

/// "PB4" for PCR[20]
pub fn port_name(n: u16) -> String {
    format!("P{}{}", (b'A' + (n / 16) as u8) as char, n % 16)
}

/// PCR index from "PB4" / "pb[4]" / "PAD_20"
pub fn pcr_of(name: &str) -> Option<u16> {
    let s = name.trim().to_ascii_uppercase();
    if let Some(n) = s.strip_prefix("PAD_") {
        return n.parse().ok().filter(|&n| n < PCRS);
    }
    let b = s.as_bytes();
    if b.len() < 3 || b[0] != b'P' || !(b'A'..=b'J').contains(&b[1]) {
        return None;
    }
    let bit: u16 = s[2..].trim_matches(|c| c == '[' || c == ']').parse().ok()?;
    let n = (b[1] - b'A') as u16 * 16 + bit;
    (bit < 16 && n < PCRS).then_some(n)
}

/// The NXP BSDL's port for a pad ("PAD_20")
pub fn bsdl_port(n: u16) -> String {
    format!("PAD_{n}")
}

/// (word address, shift of the pad's 16 bits in it)
pub fn pcr_word(n: u16) -> (u32, u32) {
    (PCR0 + 4 * (n as u32 / 2), if n.is_multiple_of(2) { 16 } else { 0 })
}

/// (word address, bit) of the pad in a parallel port register based at `base`
pub fn parallel_bit(base: u32, n: u16) -> (u32, u8) {
    (base + 4 * (n as u32 / 32), (31 - n % 32) as u8)
}

fn pcr_op(n: u16, value: u16) -> FieldOp {
    let (addr, sh) = pcr_word(n);
    FieldOp { addr, mask: (pcr::TESTED as u32) << sh, value: (value as u32) << sh }
}

fn level_op(n: u16, high: bool) -> FieldOp {
    let (addr, bit) = parallel_bit(PGPDO0, n);
    FieldOp { addr, mask: 1 << bit, value: (high as u32) << bit }
}

/// The four states of pad `n`
pub fn ops(n: u16) -> PinOps {
    PinOps {
        pull_up: vec![pcr_op(n, pcr::IBE | pcr::WPE | pcr::WPS)],
        pull_down: vec![pcr_op(n, pcr::IBE | pcr::WPE)],
        drive_high: vec![level_op(n, true), pcr_op(n, pcr::OBE | pcr::IBE)],
        drive_low: vec![level_op(n, false), pcr_op(n, pcr::OBE | pcr::IBE)],
    }
}

/// One board row: what the schematic says is on a pad (`bench/mpc5606bk/trk-pins.csv`)
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct BoardPad {
    pub port: String,
    /// free, led, button, dipswitch, pot, sensor, sbc_out, sbc_in, osjtag, jtag, boot, osc, rs232, other, absent
    pub class: String,
    /// yes: the pull pass and drives (walking test, learn, EXTEST) are allowed; pull: pulled and read only;
    /// skip: not touched at all
    pub test: String,
    #[serde(default)]
    pub net: String,
    #[serde(default)]
    pub why: String,
    /// the classes the board allows ("F", "H|L|?")
    #[serde(default)]
    pub expect: String,
}

/// Reads the board CSV: a header line naming the columns (port, class, test, net, why, expect, in any order),
/// `#` comments, commas inside a field quoted.
pub fn read_board(text: &str) -> Result<Vec<BoardPad>, String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let head: Vec<String> = split_csv(lines.next().ok_or("empty board file")?).into_iter().map(|h| h.to_ascii_lowercase()).collect();
    let col = |n: &str| head.iter().position(|h| h == n);
    let (pc, cc, tc) = (col("port").ok_or("no port column")?, col("class").ok_or("no class column")?, col("test").ok_or("no test column")?);
    let mut out = vec![];
    for (k, l) in lines.enumerate() {
        let f = split_csv(l);
        let get = |i: Option<usize>| i.and_then(|i| f.get(i)).cloned().unwrap_or_default();
        let p = BoardPad { port: get(Some(pc)), class: get(Some(cc)), test: get(Some(tc)), net: get(col("net")), why: get(col("why")), expect: get(col("expect")) };
        if pcr_of(&p.port).is_none() {
            return Err(format!("row {}: {:?} is not a pad name", k + 2, p.port));
        }
        if !["yes", "pull", "skip"].contains(&p.test.as_str()) {
            return Err(format!("row {}: test {:?} (yes, pull or skip)", k + 2, p.test));
        }
        out.push(p);
    }
    Ok(out)
}

fn split_csv(l: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    for c in l.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// The pin list for the pads the board file names (in PCR order). Pads marked `skip` stay in the list as skipped,
/// so the report says why; `pull` pads get `never_drive`.
pub fn pin_list(part: &str, board: &[BoardPad], source: &str) -> PinList {
    let mut pads: Vec<(u16, &BoardPad)> = board.iter().map(|b| (pcr_of(&b.port).unwrap(), b)).collect();
    pads.sort_by_key(|p| p.0);
    let mut registers = vec![];
    let mut add = |a: u32| {
        if !registers.contains(&a) {
            registers.push(a)
        }
    };
    // the levels first, so a pad's drive starts at the level asked for
    for &(n, _) in &pads {
        add(parallel_bit(PGPDO0, n).0);
    }
    for &(n, _) in &pads {
        add(pcr_word(n).0);
    }
    let pins = pads
        .iter()
        .map(|&(n, b)| {
            let (read, bit) = parallel_bit(PGPDI0, n);
            let why = if b.why.is_empty() { b.class.clone() } else { format!("{}: {}", b.class, b.why) };
            Pin {
                name: port_name(n),
                read,
                bit,
                ops: ops(n),
                skip: (b.test == "skip").then(|| why.clone()),
                never_drive: (b.test == "pull").then(|| why.clone()),
                expect: (!b.expect.is_empty()).then(|| b.expect.clone()),
                expect_why: (!b.expect.is_empty()).then(|| why.clone()),
                net: None,
                label: if b.net.is_empty() { b.class.clone() } else { format!("{} {}", b.class, b.net) },
            }
        })
        .collect();
    PinList { part: part.into(), source: source.into(), setup: vec![], registers, pins }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_addresses() {
        assert_eq!(port_name(20), "PB4");
        assert_eq!(pcr_of("PB4"), Some(20));
        assert_eq!(pcr_of("pb[4]"), Some(20));
        assert_eq!(pcr_of("PAD_20"), Some(20));
        assert_eq!(pcr_of("PJ5"), None, "PCR[149] is past the 149 registers");
        assert_eq!(pcr_of("PJ4"), Some(148));
        // PCR[0] is the high half of the first word, PCR[1] the low half (big-endian)
        assert_eq!(pcr_word(0), (0xC3F9_0040, 16));
        assert_eq!(pcr_word(1), (0xC3F9_0040, 0));
        assert_eq!(pcr_word(20), (0xC3F9_0068, 16));
        // PA[0] is the MSB of PGPDI0, PB[0] bit 15, PC[0] the MSB of PGPDI1
        assert_eq!(parallel_bit(PGPDI0, 0), (0xC3F9_0C40, 31));
        assert_eq!(parallel_bit(PGPDI0, 16), (0xC3F9_0C40, 15));
        assert_eq!(parallel_bit(PGPDI0, 32), (0xC3F9_0C44, 31));
        assert_eq!(parallel_bit(PGPDO0, 71), (0xC3F9_0C08, 24));
    }

    #[test]
    fn pull_and_drive_values() {
        let o = ops(1);
        assert_eq!(o.pull_up[0], FieldOp { addr: 0xC3F9_0040, mask: 0x2F23, value: 0x0103 });
        assert_eq!(o.pull_down[0].value, 0x0102);
        assert_eq!(o.drive_high[0], FieldOp { addr: PGPDO0, mask: 1 << 30, value: 1 << 30 });
        assert_eq!(o.drive_high[1].value, 0x0300);
        assert_eq!(ops(0).pull_up[0].mask, 0x2F23 << 16);
    }

    #[test]
    fn board_csv_to_list() {
        let csv = "# a comment\nport,class,test,net,why,expect\nPE4,led,yes,LED1,\"cathode, via J27\",\nPC0,jtag,skip,TDI,,\nPA1,sbc_out,pull,INT,the SBC drives it,H\n";
        let b = read_board(csv).unwrap();
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].why, "cathode, via J27");
        let l = pin_list("mpc5606bk", &b, "test");
        l.check().unwrap();
        assert_eq!(l.pins.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["PA1", "PC0", "PE4"]);
        assert!(l.pins[0].never_drive.is_some() && l.pins[0].skip.is_none());
        assert!(l.pins[1].skip.is_some());
        assert_eq!(l.pins[0].expect.as_deref(), Some("H"));
        // levels before modes
        let first_pcr = l.registers.iter().position(|&a| a < PGPDO0).unwrap();
        assert!(l.registers[..first_pcr].iter().all(|&a| a >= PGPDO0));
        assert!(read_board("port,class,test\nPZ1,free,yes\n").is_err());
        assert!(read_board("port,class,test\nPA2,free,maybe\n").is_err());
    }
}
