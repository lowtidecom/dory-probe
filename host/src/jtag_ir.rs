//! Which register each instruction puts between TDI and TDO, and how long it is (dulse-design docs/144 §144.8): load
//! an opcode, shift a 64-bit marker through DR and see where it comes out. Also what the register captured
//! (IDCODE's value, BYPASS's 0). Only opcodes a document lists are loaded; an undocumented opcode on a part can be a
//! vendor's test mode, and nothing here tries one.
//!
//! Every DR scan ends in Update-DR (there is no way back to Idle without it), so what is left in the register
//! matters: the scan ends with `tail` in it. For the boundary register under SAMPLE/PRELOAD that is harmless (the
//! update latches don't reach the pins); EXTEST is only measured from the safe image, with the length SAMPLE
//! measured, and the tail is the safe image again. On an ADIv5 JTAG-DP, DPACC and APACC tails are a read of
//! register 0x4 (DP CTRL/STAT, AP TAR in bank 0), so the update does nothing a debugger wouldn't.

use crate::bscan::ChainPos;
use crate::dap::{Dap, Error, Transport};
use crate::jtag;
use serde::Serialize;

pub const MARKER_BITS: usize = 64;

/// 64 bits of a maximal LFSR (x^64 + x^63 + x^61 + x^60 + 1) from a fixed seed: no short period for a captured
/// prefix to match by chance
pub fn marker() -> Vec<bool> {
    let mut s: u64 = 0xD0F1_A5C3_9E27_4B68;
    (0..MARKER_BITS)
        .map(|_| {
            let b = ((s >> 63) ^ (s >> 62) ^ (s >> 60) ^ (s >> 59)) & 1;
            s = (s << 1) | b;
            s & 1 != 0
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Measured {
    /// This TAP's register length (the chain's less one bit for each bypassed TAP), None when the marker didn't come
    /// out within the limit
    pub len: Option<usize>,
    /// What this TAP's register captured (first bit nearest TDO), up to 64 bits
    pub capture: Vec<bool>,
}

impl Measured {
    pub fn capture_word(&self) -> u64 {
        self.capture.iter().take(64).enumerate().fold(0, |w, (k, &b)| if b { w | 1 << k } else { w })
    }
}

/// Load `opcode` into the TAP at `pos` (the rest BYPASS) and measure its DR, up to `max` bits. `tail` is what
/// the register should hold at the scan's Update-DR (its expected length's worth; a register of another length
/// ends up with part of it and zeros).
pub fn measure<T: Transport>(dap: &mut Dap<T>, pos: &ChainPos, opcode: u64, tail: &[bool], max: usize) -> Result<Measured, Error> {
    jtag::reset_to_idle(dap)?;
    jtag::shift(dap, true, &pos.ir_bits(opcode))?;
    measure_loaded(dap, pos, tail, max)
}

/// [`measure`] with the instruction already loaded (EXTEST, after the safe image is in the latches)
pub fn measure_loaded<T: Transport>(dap: &mut Dap<T>, pos: &ChainPos, tail: &[bool], max: usize) -> Result<Measured, Error> {
    let others = pos.ir_lens.len() - 1;
    let after = others - pos.index; // bypassed TAPs nearer TDI
    let mk = marker();
    // the chain at Update-DR, nearest TDO first: the lower TAPs' bypass bits, the tail, the higher ones'
    let mut end = vec![false; pos.index];
    end.extend_from_slice(tail);
    end.extend(vec![false; after]);
    let fill = (max + others).saturating_sub(end.len());
    let mut v = mk.clone();
    v.extend(vec![false; fill]);
    v.extend(end);
    let out = jtag::shift(dap, false, &v)?;
    let total = (1..=max + others).find(|&l| l + MARKER_BITS <= out.len() && out[l..l + MARKER_BITS] == mk[..]);
    let len = total.and_then(|t| t.checked_sub(others));
    let capture = match len {
        Some(n) => out[pos.index..pos.index + n.min(64)].to_vec(),
        None => vec![],
    };
    Ok(Measured { len, capture })
}

/// What a document says an instruction is, for the comparison
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Documented {
    pub name: String,
    pub opcode: u64,
    pub register: &'static str,
    pub len: Option<usize>,
    /// Where the opcode comes from ("ST BSDL", "ADIv5 JTAG-DP")
    pub source: &'static str,
    /// The register has cells that drive pins (a BSDL boundary register with output cells): EXTEST then needs the
    /// safe image and the compliance pattern. ST's CortexMx.bsd gives the JTAG-DP a one-cell boundary register with
    /// no pins, so its EXTEST is loaded like any other instruction.
    pub drives_pins: bool,
}

/// The JTAG-DP's instructions as ADIv5 documents them (ARM IHI 0031, §B3.2.1 Table B3-1): ABORT, DPACC and APACC
/// 35 bits, IDCODE 32, BYPASS 1. Values not listed act as BYPASS, which the standard requires.
pub fn adiv5_jtag_dp() -> Vec<Documented> {
    let d = |name: &str, opcode, register, len| Documented { name: name.into(), opcode, register, len: Some(len), source: "ADIv5 JTAG-DP", drives_pins: false };
    vec![
        d("ABORT", 0b1000, "ABORT", 35),
        d("DPACC", 0b1010, "DPACC", 35),
        d("APACC", 0b1011, "APACC", 35),
        d("IDCODE", 0b1110, "IDCODE", 32),
        d("BYPASS", 0b1111, "BYPASS", 1),
    ]
}

/// The register a BSDL instruction selects, by 1149.1's standard names (REGISTER_ACCESS isn't parsed: the F4 files
/// only restate the standard's)
pub fn from_bsdl(b: &crate::bscan::bsdl::Bsdl, source: &'static str) -> Vec<Documented> {
    let mut v = vec![];
    let pins = b.cells.iter().any(|c| c.function.drives_pin());
    for i in &b.instructions {
        let name = i.name.to_ascii_uppercase();
        let (register, len) = match name.as_str() {
            "BYPASS" | "HIGHZ" | "CLAMP" => ("BYPASS", Some(1)),
            "IDCODE" => ("IDCODE", Some(32)),
            "USERCODE" => ("USERCODE", Some(32)),
            "EXTEST" | "SAMPLE" | "PRELOAD" | "INTEST" => ("BOUNDARY", Some(b.boundary_length)),
            _ => ("(private)", None),
        };
        for &op in &i.opcodes {
            v.push(Documented { name: name.clone(), opcode: op, register, len, source, drives_pins: register == "BOUNDARY" && pins });
        }
    }
    v
}

/// The tail that leaves a register harmless at Update-DR (see the module comment)
pub fn safe_tail(d: &Documented, boundary_safe: Option<&[bool]>) -> Vec<bool> {
    match (d.register, d.len) {
        ("DPACC" | "APACC", _) => {
            let mut t = vec![true, true, false]; // RnW 1, A[3:2] = 01: register 0x4
            t.extend(vec![false; 32]);
            t
        }
        ("BOUNDARY", Some(n)) => boundary_safe.map(<[bool]>::to_vec).unwrap_or_else(|| vec![false; n]),
        (_, Some(n)) => vec![false; n],
        (_, None) => vec![false; 32],
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub doc: Documented,
    pub measured: Option<Measured>,
    /// Not measured, and why (EXTEST with nothing to hold the compliance pattern, say)
    pub skipped: Option<String>,
}

impl Row {
    pub fn agrees(&self) -> Option<bool> {
        let m = self.measured.as_ref()?;
        Some(self.doc.len.is_some() && m.len == self.doc.len)
    }
}

/// Every documented instruction measured, EXTEST last and only through `extest` (the boundary-scan TAP, which
/// holds the compliance pattern and loads the safe image first) after SAMPLE measured the BSDL's length. An opcode
/// listed under two names (SAMPLE and PRELOAD on the STM32F4) is loaded once.
pub fn probe<T: Transport>(
    dap: &mut Dap<T>,
    pos: &ChainPos,
    docs: &[Documented],
    max: usize,
    mut extest: Option<(&mut crate::bscan::BsTap, &mut dyn crate::bscan::Compliance<T>)>,
) -> Result<Vec<Row>, Error> {
    let bs_err = |e: crate::bscan::BsError| Error::Transport(format!("{e:?}"));
    let safe: Option<Vec<bool>> = extest.as_ref().map(|(t, _)| t.image().to_vec());
    let mut rows: Vec<Row> = vec![];
    let mut order: Vec<&Documented> = docs.iter().filter(|d| d.name != "EXTEST").collect();
    order.extend(docs.iter().filter(|d| d.name == "EXTEST"));
    for d in order {
        if let Some(r) = rows.iter().find(|r| r.doc.opcode == d.opcode && r.measured.is_some()) {
            let m = r.measured.clone();
            rows.push(Row { doc: d.clone(), measured: m, skipped: None });
            continue;
        }
        if d.name != "EXTEST" || !d.drives_pins {
            let m = measure(dap, pos, d.opcode, &safe_tail(d, safe.as_deref()), max)?;
            rows.push(Row { doc: d.clone(), measured: Some(m), skipped: None });
            continue;
        }
        let sampled = rows.iter().find(|r| r.doc.register == "BOUNDARY" && r.doc.name != "EXTEST").and_then(|r| r.measured.as_ref()).and_then(|m| m.len);
        let skip = match (&extest, sampled) {
            (None, _) => Some("not loaded: nothing to hold the compliance pattern and the safe image (needs the BSDL's TAP)".to_string()),
            (Some(_), l) if l != d.len => Some(format!("not loaded: SAMPLE measured {l:?} cells, the BSDL says {:?}", d.len)),
            _ => None,
        };
        if let Some(why) = skip {
            rows.push(Row { doc: d.clone(), measured: None, skipped: Some(why) });
            continue;
        }
        let (t, comp) = extest.as_mut().unwrap();
        t.forget();
        t.extest_begin(dap, &mut **comp).map_err(bs_err)?;
        let img = t.image().to_vec();
        let m = measure_loaded(dap, pos, &img, max);
        t.extest_end(dap, &mut **comp).map_err(bs_err)?;
        rows.push(Row { doc: d.clone(), measured: Some(m?), skipped: None });
    }
    // back in document order
    rows.sort_by_key(|r| docs.iter().position(|d| d == &r.doc));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_has_no_short_period() {
        let m = marker();
        assert_eq!(m.len(), 64);
        // no shift of 48 bits or fewer lines it up with itself (16 or more bits of overlap): a false match would
        // need the captured bits to supply the rest
        for p in 1..=48 {
            assert!((0..64 - p).any(|i| m[i] != m[i + p]), "period {p}");
        }
        assert!(m.iter().filter(|b| **b).count() > 16);
    }
}
