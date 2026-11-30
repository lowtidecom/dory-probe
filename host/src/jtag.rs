//! JTAG chain discovery over CMSIS-DAP JTAG_Sequence (IEEE 1149.1 TAP states).
//!
//! Order: everywhere in this crate a chain is listed in CMSIS-DAP device-index order, index 0 being
//! the device nearest TDO. That is the order bits come out of TDO, and the order DAP_JTAG_Configure
//! takes IR lengths in (DAP.c: `ir_before[n]` is the sum of the lengths below n, and those bits are
//! shifted first, so they end up at the TDO end).
//!
//! What discovery can find: how many devices, each one's IDCODE (or that it powers up in BYPASS),
//! and the total IR length. What it can't: how the total splits between devices. Every IR captures
//! `...01` (1149.1 §7.1.1 d), so the capture pattern gives candidate splits, and when exactly one
//! split fits it is reported as the guess. A chip model gives the real split (docs/141 §141.5).

use crate::dap::{Dap, Error, JtagSeq, Transport};
use serde::Serialize;

/// Longest chain scanned: devices x 32 bits of IDCODE, and the IR fill.
pub const MAX_DEVICES: usize = 16;
const IR_FILL: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScannedTap {
    /// CMSIS-DAP device index, 0 = nearest TDO.
    pub index: usize,
    /// None: the device came up in BYPASS (no IDCODE instruction at reset).
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub idcode: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IrScan {
    /// Total IR bits on the chain.
    pub total: usize,
    /// The Capture-IR values as shifted out, TDO end first, LSB first.
    pub capture: Vec<bool>,
    /// Every split of `total` into one length per device that fits the `...01` capture rule,
    /// in device-index order.
    pub candidates: Vec<Vec<usize>>,
}

impl IrScan {
    /// The split, when exactly one fits.
    pub fn guess(&self) -> Option<&[usize]> {
        if self.candidates.len() == 1 {
            Some(&self.candidates[0])
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChainScan {
    pub taps: Vec<ScannedTap>,
    pub ir: Option<IrScan>,
    /// Set when TDO reads all zeros: a stuck or unpowered line, not an empty chain.
    pub tdo_stuck_low: bool,
}

/// Shifting `n` bits in Shift-DR or Shift-IR: TMS low except on the last bit, which moves to
/// Exit1. Built as 64-TCK sequences, since that is the most one DAP_JTAG_Sequence entry holds.
pub(crate) fn shift_seqs(tdi: &[bool], capture: bool) -> Vec<JtagSeq> {
    let n = tdi.len();
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        let last_chunk_end = n - 1;
        // bits i..end with TMS 0, the final bit alone with TMS 1
        let end = if i < last_chunk_end { (i + 64).min(last_chunk_end) } else { n };
        let tms = i == last_chunk_end;
        let mut word = 0u64;
        for (k, &b) in tdi[i..end].iter().enumerate() {
            if b {
                word |= 1 << k;
            }
        }
        out.push(JtagSeq { tck: (end - i) as u8, tms, tdi: word, capture });
        i = end;
    }
    out
}

/// Bits from a DAP_JTAG_Sequence response: each captured sequence's TDO is its own run of
/// ceil(tck / 8) bytes.
fn unpack(seqs: &[JtagSeq], bytes: &[u8]) -> Vec<bool> {
    let mut bits = vec![];
    let mut off = 0;
    for s in seqs.iter().filter(|s| s.capture) {
        let nbytes = (s.tck as usize).div_ceil(8);
        for k in 0..s.tck as usize {
            let byte = bytes.get(off + k / 8).copied().unwrap_or(0);
            bits.push(byte >> (k % 8) & 1 != 0);
        }
        off += nbytes;
    }
    bits
}

/// Sends sequences in batches small enough for one 64-byte DAP packet.
pub(crate) fn run<T: Transport>(dap: &mut Dap<T>, seqs: &[JtagSeq]) -> Result<Vec<bool>, Error> {
    let mut bits = vec![];
    let mut batch: Vec<JtagSeq> = vec![];
    let mut len = 2;
    for s in seqs {
        let need = 1 + (s.tck as usize).div_ceil(8);
        if len + need > 64 || batch.len() == 255 {
            bits.extend(unpack(&batch, &dap.jtag_sequence(&batch)?));
            batch.clear();
            len = 2;
        }
        batch.push(*s);
        len += need;
    }
    if !batch.is_empty() {
        bits.extend(unpack(&batch, &dap.jtag_sequence(&batch)?));
    }
    Ok(bits)
}

/// Test-Logic-Reset (6 x TMS high), then Run-Test/Idle.
pub fn reset_to_idle<T: Transport>(dap: &mut Dap<T>) -> Result<(), Error> {
    run(dap, &[JtagSeq::tms(6, true), JtagSeq::tms(1, false)]).map(|_| ())
}

/// One scan from Run-Test/Idle back to it, as sequences
fn scan_seqs(ir: bool, tdi: &[bool]) -> Vec<JtagSeq> {
    let mut seqs = vec![JtagSeq::tms(1, true)]; // Select-DR-Scan
    if ir {
        seqs.push(JtagSeq::tms(1, true)); // Select-IR-Scan
    }
    seqs.push(JtagSeq::tms(2, false)); // Capture, then Shift
    seqs.extend(shift_seqs(tdi, true)); // ends in Exit1
    seqs.push(JtagSeq::tms(1, true)); // Update
    seqs.push(JtagSeq::tms(1, false)); // Run-Test/Idle
    seqs
}

/// From Run-Test/Idle: shift `tdi` through DR (or IR) and come back to Run-Test/Idle, returning TDO.
pub fn shift<T: Transport>(dap: &mut Dap<T>, ir: bool, tdi: &[bool]) -> Result<Vec<bool>, Error> {
    run(dap, &scan_seqs(ir, tdi))
}

/// Several [`shift`]s sent together (as few packets as they fit in): each scan's TDO, in order
pub fn shifts<T: Transport>(dap: &mut Dap<T>, scans: &[(bool, Vec<bool>)]) -> Result<Vec<Vec<bool>>, Error> {
    let seqs: Vec<JtagSeq> = scans.iter().flat_map(|(ir, tdi)| scan_seqs(*ir, tdi)).collect();
    let bits = run(dap, &seqs)?;
    let mut out = vec![];
    let mut at = 0;
    for (_, tdi) in scans {
        out.push(bits.get(at..at + tdi.len()).map(<[bool]>::to_vec).unwrap_or_default());
        at += tdi.len();
    }
    Ok(out)
}

fn word(bits: &[bool]) -> u32 {
    bits.iter().enumerate().fold(0, |w, (k, &b)| if b { w | 1 << k } else { w })
}

/// Parts named from the IDCODE alone (version nibble ignored). Only what has been read on a bench is
/// here, with where it was read.
pub const KNOWN_IDCODES: &[(u32, &str)] = &[
    // TRK-MPC560xB, 2026-11-29 (PRN 0, design centre 0x1A, part 0x244, Freescale); RM rev 2 Table 35-2
    (0x06A4_401D, "MPC5606BK (e200z0h; `dory e200` debugs it over OnCE)"),
];

pub fn known_part(idcode: u32) -> Option<&'static str> {
    KNOWN_IDCODES.iter().find(|k| k.0 & 0x0FFF_FFFF == idcode & 0x0FFF_FFFF).map(|k| k.1)
}

/// True for a TAP the table names as an e200 part's JTAGC (an MPC56xx). Its IR is 5 bits like an STM32's
/// boundary-scan TAP, but 01010 there is a factory-debug code (RM rev 2 Table 35-3), so nothing on the Arm
/// path may run on it: the first DAP_Transfer would load the JTAG-DP's DPACC opcode, 1010, into it.
pub fn is_e200(idcode: u32) -> bool {
    known_part(idcode).is_some_and(|n| n.contains("e200"))
}

/// The chain's IDCODEs alone: Test-Logic-Reset (which loads IDCODE or BYPASS), a DR scan of ones, Test-Logic-Reset
/// again. No IR is shifted, so nothing but each part's reset instruction is ever loaded. Ends in Run-Test/Idle.
pub fn idcodes<T: Transport>(dap: &mut Dap<T>) -> Result<Vec<ScannedTap>, Error> {
    reset_to_idle(dap)?;
    let dr = shift(dap, false, &vec![true; 32 * MAX_DEVICES + 32])?;
    reset_to_idle(dap)?;
    Ok(parse_idcodes(&dr).0)
}

/// Read the chain's IDCODEs ([`idcodes`]) and refuse an e200 TAP before any DAP_JTAG_Configure or DAP_Transfer.
pub fn refuse_e200<T: Transport>(dap: &mut Dap<T>) -> Result<(), Error> {
    let taps = idcodes(dap)?;
    match taps.iter().find_map(|t| t.idcode.filter(|&id| is_e200(id)).map(|id| (t.index, id))) {
        Some((index, id)) => Err(Error::Unsupported(format!(
            "JTAG device {index} is IDCODE {id:#010x}, {}: not an Arm JTAG-DP, and the Arm path would load a factory opcode into its JTAGC; use `dory bs` (it picks the e200 adapter) or `dory e200` on it",
            known_part(id).unwrap_or("an e200 part")
        ))),
        None => Ok(()),
    }
}

/// With the probe in JTAG and the JTAG-DP selected (the SWD-to-JTAG switch done): [`refuse_e200`], the chain's IR
/// lengths (CMSIS-DAP device 0 = the DP) and the debug domain powered.
pub fn arm_dp_up<T: Transport>(dap: &mut Dap<T>, irs: &[u8]) -> Result<(), Error> {
    // the switch ends in Test-Logic-Reset; DAP_Transfer starts from Run-Test/Idle
    refuse_e200(dap)?;
    dap.jtag_configure(irs)?;
    dap.transfer_configure(0, 64, 0)?;
    dap.transfer(&[crate::dap::Access::DpWrite(crate::adi::DP_CTRL_STAT, crate::adi::CDBGPWRUPREQ | crate::adi::CSYSPWRUPREQ | 0x32)])?;
    Ok(())
}

/// The DR after reset holds each device's IDCODE (LSB 1) or BYPASS (one 0 bit). Shifting ones in,
/// the devices come out TDO end first, then the ones fed in, which read as IDCODE 0xFFFFFFFF.
pub fn parse_idcodes(bits: &[bool]) -> (Vec<ScannedTap>, bool) {
    if bits.iter().all(|&b| !b) {
        return (vec![], true);
    }
    let mut taps = vec![];
    let mut pos = 0;
    while pos < bits.len() && taps.len() < MAX_DEVICES {
        if !bits[pos] {
            taps.push(ScannedTap { index: taps.len(), idcode: None });
            pos += 1;
            continue;
        }
        if pos + 32 > bits.len() {
            break;
        }
        let id = word(&bits[pos..pos + 32]);
        if id == 0xFFFF_FFFF {
            break;
        }
        taps.push(ScannedTap { index: taps.len(), idcode: Some(id) });
        pos += 32;
    }
    (taps, false)
}

/// Every way to cut the capture bits into `devices` lengths, each at least 2 and each starting
/// with the 1149.1 `1, 0`.
pub fn ir_candidates(capture: &[bool], devices: usize) -> Vec<Vec<usize>> {
    fn go(c: &[bool], at: usize, left: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if left == 0 {
            if at == c.len() {
                out.push(cur.clone());
            }
            return;
        }
        if at + 2 > c.len() || !c[at] || c[at + 1] {
            return;
        }
        let max_len = c.len() - at - 2 * (left - 1);
        for len in 2..=max_len {
            cur.push(len);
            go(c, at + len, left - 1, cur, out);
            cur.pop();
        }
    }
    let mut out = vec![];
    if devices > 0 {
        go(capture, 0, devices, &mut vec![], &mut out);
    }
    out
}

/// IR fill: shift IR_FILL ones then IR_FILL zeros in one pass. The first `total` bits out are the
/// captured IRs; the zeros reach TDO `total` bits after the IR_FILL-th bit.
pub fn parse_ir(bits: &[bool], devices: usize) -> Option<IrScan> {
    let first_zero = (IR_FILL..bits.len()).find(|&i| !bits[i])?;
    let total = first_zero - IR_FILL;
    if total == 0 {
        return None;
    }
    let capture = bits[..total].to_vec();
    let candidates = ir_candidates(&capture, devices);
    Some(IrScan { total, capture, candidates })
}

/// The whole scan: reset, IDCODEs, IR length, back to Run-Test/Idle. The probe must already be
/// connected in JTAG mode.
pub fn scan_chain<T: Transport>(dap: &mut Dap<T>) -> Result<ChainScan, Error> {
    reset_to_idle(dap)?;
    let dr = shift(dap, false, &vec![true; 32 * MAX_DEVICES + 32])?;
    let (taps, stuck) = parse_idcodes(&dr);
    let ir = if taps.is_empty() {
        None
    } else {
        reset_to_idle(dap)?;
        // ones to flush, zeros to find the length, and ones again last, so the scan's Update-IR loads all ones
        // (BYPASS on every 1149.1 TAP) and never all zeros: 00000 isn't one of an e200 JTAGC's documented opcodes
        let mut fill = vec![true; IR_FILL];
        fill.extend(vec![false; IR_FILL]);
        fill.extend(vec![true; IR_FILL]);
        let bits = shift(dap, true, &fill)?;
        parse_ir(&bits, taps.len())
    };
    reset_to_idle(dap)?;
    Ok(ChainScan { taps, ir, tdo_stuck_low: stuck })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits_of(v: u32, n: usize) -> Vec<bool> {
        (0..n).map(|k| v >> k & 1 != 0).collect()
    }

    #[test]
    fn shift_seqs_exit_on_last_bit() {
        let s = shift_seqs(&vec![true; 130], true);
        let total: usize = s.iter().map(|x| x.tck as usize).sum();
        assert_eq!(total, 130);
        assert!(s[..s.len() - 1].iter().all(|x| !x.tms));
        assert_eq!(s.last().unwrap().tck, 1);
        assert!(s.last().unwrap().tms);
        assert!(s.iter().all(|x| x.tck <= 64));
        let one = shift_seqs(&[false], true);
        assert_eq!(one.len(), 1);
        assert!(one[0].tms && one[0].tck == 1);
    }

    #[test]
    fn idcodes_bypass_and_end() {
        // device 0: IDCODE 0x4BA00477, device 1: BYPASS, then the fed ones
        let mut b = bits_of(0x4BA0_0477, 32);
        b.push(false);
        b.extend(vec![true; 64]);
        let (taps, stuck) = parse_idcodes(&b);
        assert!(!stuck);
        assert_eq!(taps, vec![ScannedTap { index: 0, idcode: Some(0x4BA0_0477) }, ScannedTap { index: 1, idcode: None }]);
        assert_eq!(parse_idcodes(&vec![true; 96]).0, vec![]);
        assert!(parse_idcodes(&vec![false; 96]).1);
    }

    #[test]
    fn ir_split_unique_and_ambiguous() {
        // two devices, IR 4 capturing 0b0001 and IR 5 capturing 0b00001: one split only
        let mut c = bits_of(0b0001, 4);
        c.extend(bits_of(0b00001, 5));
        assert_eq!(ir_candidates(&c, 2), vec![vec![4, 5]]);
        // a capture with a second "10" inside it: 0b0101 then 0b01: 4+2 and 2+... both fit
        let mut c = bits_of(0b0101, 4);
        c.extend(bits_of(0b01, 2));
        let cands = ir_candidates(&c, 2);
        assert!(cands.contains(&vec![4, 2]) && cands.contains(&vec![2, 4]), "{cands:?}");
        // a capture that breaks the rule fits nothing
        assert!(ir_candidates(&bits_of(0b11, 2), 1).is_empty());
    }

    /// What `dory bs` does on a Cortex-M chain: JTAG, the switch, then the DP up
    fn arm_setup<T: Transport>(d: &mut Dap<T>) -> Result<(), Error> {
        d.connect(crate::dap::Port::Jtag)?;
        d.jtag_from_swd()?;
        arm_dp_up(d, &[4, 5])
    }

    #[test]
    fn e200_named_from_the_table() {
        assert!(is_e200(0x06A4_401D));
        assert!(is_e200(0x16A4_401D)); // another mask revision
        assert!(!is_e200(0x4BA0_0477));
        assert!(!is_e200(0x0641_9041));
    }

    /// The Arm set-up on the MPC5606BK stops at the IDCODE read: no JTAG_Configure, no Transfer, so the
    /// JTAGC never sees the DPACC opcode, and its IR still holds IDCODE.
    #[test]
    fn arm_setup_refuses_an_e200() {
        use crate::dap::{ID_JTAG_CONFIGURE, ID_TRANSFER};
        let mut d = Dap::new(crate::fake_e200::FakeE200::new());
        let e = arm_setup(&mut d).unwrap_err();
        let msg = e.to_string();
        assert!(msg.contains("dory bs") && msg.contains("0x06a4401d"), "{msg}");
        let log = &d.transport.log;
        assert!(!log.iter().any(|r| r[0] == ID_TRANSFER || r[0] == ID_JTAG_CONFIGURE), "{log:02x?}");
        let s = scan_chain(&mut d).unwrap();
        assert_eq!(s.taps[0].idcode, Some(crate::fake_e200::IDCODE));
    }

    /// An STM32 chain gets past the guard to the DP (the fake answers DP transfers over SWD only, so the
    /// transfer's own result isn't checked here)
    #[test]
    fn arm_setup_passes_an_stm32() {
        use crate::dap::{ID_JTAG_CONFIGURE, ID_TRANSFER};
        let mut d = Dap::new(crate::fake::FakeProbe::stm32f4_like());
        let _ = arm_setup(&mut d);
        let log = &d.transport.log;
        assert!(log.iter().any(|r| r[0] == ID_JTAG_CONFIGURE) && log.iter().any(|r| r[0] == ID_TRANSFER));
    }
}
