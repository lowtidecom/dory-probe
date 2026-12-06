//! `dory e200 edma`: an MPC5777C eDMA instance as it stands, read over Core0's Nexus with nothing halted. The
//! control block (CR, ES, the request/interrupt/error/hardware-request bit sets, DCHPRI) and every channel's TCD,
//! decoded in the view the bits select (Q7): word 2 as NBYTES_MLNO, MLOFFNO or MLOFFYES by CR.EMLM and SMLOE/DMLOE,
//! CITER and BITER as ELINKNO or ELINKYES by their own ELINK bit. RM Rev. 8 ch. 16 (§16.4). A TCD read while its
//! channel runs can be torn between words: the ACTIVE bit says when that might be.

use crate::dap::Error;
use crate::e200::{Jtag, Once};
use crate::e200_nexus::Size;
use serde_json::{json, Value};

pub const CR: u32 = 0x00;
pub const ES: u32 = 0x04;
pub const ERQH: u32 = 0x08;
pub const EEIH: u32 = 0x10;
pub const INTH: u32 = 0x20;
pub const ERRH: u32 = 0x28;
pub const HRSH: u32 = 0x30;
pub const DCHPRI: u32 = 0x100;
pub const TCD: u32 = 0x1000;

/// One instance as read
#[derive(Debug, Clone, Default)]
pub struct Raw {
    pub cr: u32,
    pub es: u32,
    /// ERQ, EEI, INT, ERR, HRS as 64-bit sets (H:L)
    pub erq: u64,
    pub eei: u64,
    pub int: u64,
    pub err: u64,
    pub hrs: u64,
    pub dchpri: Vec<u8>,
    pub tcd: Vec<[u32; 8]>,
}

fn pair(w: &[u32]) -> u64 {
    (w[0] as u64) << 32 | w[1] as u64
}

/// Read an instance at `base` with `n` channels (two block reads: the control words, then the TCDs)
pub fn read<J: Jtag>(o: &mut Once<J>, base: u32, n: usize) -> Result<Raw, Error> {
    let c = o.nexus_read_words(base, 14, Size::Word)?;
    let p = o.nexus_read_words(base + DCHPRI, n.div_ceil(4), Size::Word)?;
    let t = o.nexus_read_words(base + TCD, 8 * n, Size::Word)?;
    Ok(Raw {
        cr: c[0],
        es: c[1],
        erq: pair(&c[2..4]),
        eei: pair(&c[4..6]),
        int: pair(&c[8..10]),
        err: pair(&c[10..12]),
        hrs: pair(&c[12..14]),
        dchpri: p.iter().flat_map(|w| w.to_be_bytes()).take(n).collect(),
        tcd: t.chunks(8).map(|w| w.try_into().unwrap()).collect(),
    })
}

fn size(code: u32) -> String {
    match code {
        0 => "8-bit".into(),
        1 => "16-bit".into(),
        2 => "32-bit".into(),
        3 => "64-bit".into(),
        5 => "32-byte burst".into(),
        c => format!("reserved {c}"),
    }
}

fn sext(v: u32, bits: u32) -> i32 {
    ((v << (32 - bits)) as i32) >> (32 - bits)
}

/// ES flags, RM §16.4.6
pub fn es_flags(es: u32) -> Vec<&'static str> {
    let names = [
        (31, "VLD"), (17, "UCE"), (16, "ECX"), (15, "GPE"), (14, "CPE"), (7, "SAE"), (6, "SOE"), (5, "DAE"), (4, "DOE"),
        (3, "NCE"), (2, "SGE"), (1, "SBE"), (0, "DBE"),
    ];
    names.iter().filter(|(b, _)| es >> b & 1 == 1).map(|&(_, n)| n).collect()
}

/// CR fields, RM §16.4.5
pub fn cr_flags(cr: u32) -> Vec<&'static str> {
    let names = [(17, "CX"), (16, "ECX"), (7, "EMLM"), (6, "CLM"), (5, "HALT"), (4, "HOE"), (3, "ERGA"), (2, "ERCA"), (1, "EDBG")];
    names.iter().filter(|(b, _)| cr >> b & 1 == 1).map(|&(_, n)| n).collect()
}

/// A CITER/BITER half (the top 16 bits of word 5 or 7): (ELINK, LINKCH, count)
fn iter_view(h: u32) -> (bool, Option<u32>, u32) {
    if h >> 15 & 1 == 1 { (true, Some(h >> 9 & 0x3F), h & 0x1FF) } else { (false, None, h & 0x7FFF) }
}

/// One TCD decoded: the words named in the view its bits select
pub fn tcd_json(t: &[u32; 8], emlm: bool) -> Value {
    let attr = t[1] >> 16;
    let (nview, nbytes, smloe, dmloe, mloff) = if !emlm {
        ("NBYTES_MLNO", t[2], false, false, None)
    } else {
        let (s, d) = (t[2] >> 31 == 1, t[2] >> 30 & 1 == 1);
        if s || d {
            ("NBYTES_MLOFFYES", t[2] & 0x3FF, s, d, Some(sext(t[2] >> 10 & 0xF_FFFF, 20)))
        } else {
            ("NBYTES_MLOFFNO", t[2] & 0x3FFF_FFFF, s, d, None)
        }
    };
    // with EMLM off, a word whose top bits are set reads very differently once EMLM is on: say what it'd be (Q7)
    let alt = (!emlm && t[2] >> 30 != 0).then(|| {
        json!({"view": "NBYTES_MLOFFYES", "nbytes": t[2] & 0x3FF, "smloe": t[2] >> 31 == 1, "dmloe": t[2] >> 30 & 1 == 1, "mloff": sext(t[2] >> 10 & 0xF_FFFF, 20)})
    });
    let (ce, cl, citer) = iter_view(t[5] >> 16);
    let (be, bl, biter) = iter_view(t[7] >> 16);
    let csr = t[7] & 0xFFFF;
    let bits = [(7, "DONE"), (6, "ACTIVE"), (5, "MAJORELINK"), (4, "ESG"), (3, "DREQ"), (2, "INTHALF"), (1, "INTMAJOR"), (0, "START")];
    let set: Vec<&str> = bits.iter().filter(|(b, _)| csr >> b & 1 == 1).map(|&(_, n)| n).collect();
    json!({
        "words": t.iter().map(|w| format!("{w:#010x}")).collect::<Vec<_>>(),
        "saddr": format!("{:#010x}", t[0]), "soff": sext(t[1] & 0xFFFF, 16),
        "smod": attr >> 11, "ssize": size(attr >> 8 & 7), "dmod": attr >> 3 & 0x1F, "dsize": size(attr & 7),
        "nbytes_view": nview, "nbytes": nbytes, "smloe": smloe, "dmloe": dmloe, "mloff": mloff, "with_emlm": alt,
        "slast": t[3] as i32, "daddr": format!("{:#010x}", t[4]), "doff": sext(t[5] & 0xFFFF, 16),
        "citer_view": if ce { "CITER_ELINKYES" } else { "CITER_ELINKNO" }, "citer": citer, "citer_linkch": cl,
        "dlast_sga": format!("{:#010x}", t[6]),
        "biter_view": if be { "BITER_ELINKYES" } else { "BITER_ELINKNO" }, "biter": biter, "biter_linkch": bl,
        "elink_mismatch": ce != be,
        "csr": format!("{csr:#06x}"), "csr_bits": set, "bwc": csr >> 14, "majorlinkch": csr >> 8 & 0x3F,
    })
}

/// Worth showing: a TCD that isn't all zero, or any of the channel's bits set
pub fn in_use(r: &Raw, ch: usize) -> bool {
    let b = 1u64 << ch;
    r.tcd[ch].iter().any(|&w| w != 0) || (r.erq | r.int | r.err | r.hrs) & b != 0
}

/// Lines and JSON for one instance; `only` picks channels (else the ones `in_use`)
pub fn report(name: &str, base: u32, r: &Raw, only: Option<&[usize]>) -> (Vec<String>, Value) {
    let emlm = r.cr >> 7 & 1 == 1;
    let mut lines = vec![];
    let es = es_flags(r.es);
    let errchn = r.es >> 8 & 0x3F;
    lines.push(format!(
        "{name} at {base:#010x}: CR {:#010x} [{}], ES {:#010x}{}",
        r.cr,
        cr_flags(r.cr).join(" "),
        r.es,
        if r.es >> 31 == 1 {
            format!(" [{}] channel {errchn}", es.join(" "))
        } else if r.es != 0 {
            // VLD clear but the fields kept (P66 G: CERR leaves them)
            format!(" (no error since the last clear; the fields still read [{}] channel {errchn})", es.join(" "))
        } else {
            " (no error)".into()
        }
    ));
    let set = |v: u64| (0..64).filter(|c| v >> c & 1 == 1).map(|c: u32| c.to_string()).collect::<Vec<_>>().join(",");
    for (n, v) in [("ERQ", r.erq), ("EEI", r.eei), ("INT", r.int), ("ERR", r.err), ("HRS", r.hrs)] {
        if v != 0 {
            lines.push(format!("  {n} {}", set(v)));
        }
    }
    let chans: Vec<usize> = match only {
        Some(c) => c.to_vec(),
        None => (0..r.tcd.len()).filter(|&c| in_use(r, c)).collect(),
    };
    let mut cj = serde_json::Map::new();
    for &c in &chans {
        let t = &r.tcd[c];
        let j = tcd_json(t, emlm);
        let mut l = format!(
            "  ch{c:<2} {} {:+} {} -> {} {:+} {}, {} {}",
            j["saddr"].as_str().unwrap(),
            j["soff"],
            j["ssize"].as_str().unwrap(),
            j["daddr"].as_str().unwrap(),
            j["doff"],
            j["dsize"].as_str().unwrap(),
            j["nbytes_view"].as_str().unwrap(),
            j["nbytes"]
        );
        if let Some(m) = j["mloff"].as_i64() {
            l += &format!(
                " MLOFF {m:+} on{}{}",
                if j["smloe"] == true { " src" } else { "" },
                if j["dmloe"] == true { " dst" } else { "" }
            );
        }
        if let Some(a) = j["with_emlm"].as_object() {
            l += &format!(
                " (EMLM is off; with it on: {} MLOFF {:+} on{}{})",
                a["nbytes"],
                a["mloff"].as_i64().unwrap_or(0),
                if a["smloe"] == true { " src" } else { "" },
                if a["dmloe"] == true { " dst" } else { "" }
            );
        }
        l += &format!(", CITER {}", j["citer"]);
        if let Some(k) = j["citer_linkch"].as_u64() {
            l += &format!(" (link ch{k})");
        }
        l += &format!(" / BITER {}", j["biter"]);
        if let Some(k) = j["biter_linkch"].as_u64() {
            l += &format!(" (link ch{k})");
        }
        if j["elink_mismatch"] == true {
            l += " ELINK MISMATCH";
        }
        if t[3] != 0 {
            l += &format!(", SLAST {}", t[3] as i32);
        }
        let csr_bits: Vec<&str> = j["csr_bits"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        if csr_bits.contains(&"ESG") {
            l += &format!(", next TCD at {}", j["dlast_sga"].as_str().unwrap());
        } else if t[6] != 0 {
            l += &format!(", DLAST {}", t[6] as i32);
        }
        if csr_bits.contains(&"MAJORELINK") {
            l += &format!(", major link ch{}", j["majorlinkch"]);
        }
        l += &format!(", CSR {}", if csr_bits.is_empty() { "0".into() } else { csr_bits.join(" ") });
        let b = 1u64 << c;
        let flags: Vec<&str> =
            [("ERQ", r.erq), ("INT", r.int), ("ERR", r.err), ("HRS", r.hrs)].iter().filter(|(_, v)| v & b != 0).map(|&(n, _)| n).collect();
        if !flags.is_empty() {
            l += &format!(" [{}]", flags.join(" "));
        }
        lines.push(l);
        let mut j = j;
        j["dchpri"] = json!(format!("{:#04x}", r.dchpri.get(c).copied().unwrap_or(0)));
        cj.insert(c.to_string(), j);
    }
    if chans.is_empty() {
        lines.push("  no channel in use (every TCD zero, no request, interrupt or error bit)".into());
    }
    let hx = |v: u64| format!("{v:#018x}");
    let v = json!({
        "base": format!("{base:#010x}"), "cr": format!("{:#010x}", r.cr), "cr_flags": cr_flags(r.cr), "emlm": emlm,
        "es": format!("{:#010x}", r.es), "es_flags": es, "errchn": errchn, "vld": r.es >> 31 == 1,
        "erq": hx(r.erq), "eei": hx(r.eei), "int": hx(r.int), "err": hx(r.err), "hrs": hx(r.hrs),
        "channels": cj,
    });
    (lines, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(n: usize) -> Raw {
        Raw { cr: 0xE400, dchpri: (0..n as u8).collect(), tcd: vec![[0; 8]; n], ..Default::default() }
    }

    #[test]
    fn a_quiet_instance() {
        let (l, v) = report("eDMA_A", 0xFFF4_4000, &raw(64), None);
        assert_eq!(l[0], "eDMA_A at 0xfff44000: CR 0x0000e400 [], ES 0x00000000 (no error)");
        assert!(l[1].contains("no channel in use"));
        assert_eq!(v["channels"].as_object().unwrap().len(), 0);
    }

    #[test]
    fn p66_views() {
        // P66: ch1 after A (CITER ELINK off, 5 left of 8), ch0 linking to ch1 with MAJORELINK, ch5 under EMLM with
        // DMLOE and MLOFF +16, ch4 with its ELINK mismatch and ES NCE on channel 4
        let mut r = raw(64);
        r.cr = 0xE480;
        r.es = 0x8000_0408;
        r.err = 1 << 4;
        r.tcd[0] = [0x4007_F000, 0x0202_0004, 4, 0, 0x4007_F100, 0x8204_0004, 0, 0x8204_0120 | 0x80];
        r.tcd[1] = [0x4007_F040, 0x0202_0004, 4, 0, 0x4007_F18C, 0x0005_0004, 0, 0x0008_0080];
        r.tcd[4] = [0x4007_F000, 0x0202_0004, 4, 0, 0x4007_F104, 0x8203_0004, 0, 0x0004_0000];
        r.tcd[5] = [0x4007_F000, 0x0202_0004, 0x4000_0000 | 16 << 10 | 8, 0, 0x4007_F330, 0x0000_0004, 0, 0x0003_0080];
        let (l, v) = report("eDMA_A", 0xFFF4_4000, &r, None);
        assert!(l[0].contains("[EMLM]") && l[0].contains("[VLD NCE] channel 4"), "{}", l[0]);
        let c = &v["channels"];
        assert_eq!(c["0"]["citer_view"], "CITER_ELINKYES");
        assert_eq!(c["0"]["citer_linkch"], 1);
        assert_eq!(c["0"]["citer"], 4);
        assert_eq!(c["0"]["majorlinkch"], 1);
        assert_eq!(c["1"]["citer"], 5);
        assert_eq!(c["1"]["biter"], 8);
        assert_eq!(c["1"]["citer_view"], "CITER_ELINKNO");
        assert_eq!(c["4"]["elink_mismatch"], true);
        assert_eq!(c["5"]["nbytes_view"], "NBYTES_MLOFFYES");
        assert_eq!(c["5"]["nbytes"], 8);
        assert_eq!(c["5"]["mloff"], 16);
        assert_eq!(c["5"]["dmloe"], true);
        assert_eq!(c["1"]["nbytes_view"], "NBYTES_MLOFFNO");
        let ch0 = l.iter().find(|x| x.starts_with("  ch0 ")).unwrap();
        assert!(ch0.contains("CITER 4 (link ch1)") && ch0.contains("major link ch1") && ch0.contains("DONE"), "{ch0}");
        let ch4 = l.iter().find(|x| x.starts_with("  ch4 ")).unwrap();
        assert!(ch4.contains("ELINK MISMATCH") && ch4.ends_with("[ERR]"), "{ch4}");
        let ch5 = l.iter().find(|x| x.starts_with("  ch5 ")).unwrap();
        assert!(ch5.contains("NBYTES_MLOFFYES 8 MLOFF +16 on dst"), "{ch5}");
    }

    #[test]
    fn a_negative_mloff_and_offsets() {
        let t = [0, 0x0202_FFFC, 0x8000_0000 | (0xF_FFF0 << 10) | 4, 0xFFFF_FFF0, 0, 0x0001_FFFC, 0, 0x0001_0000];
        let j = tcd_json(&t, true);
        assert_eq!(j["mloff"], -16);
        assert_eq!(j["soff"], -4);
        assert_eq!(j["doff"], -4);
        assert_eq!(j["smloe"], true);
        assert_eq!(tcd_json(&t, false)["nbytes_view"], "NBYTES_MLNO");
        assert_eq!(tcd_json(&t, false)["with_emlm"]["mloff"], -16);
        assert!(tcd_json(&t, true)["with_emlm"].is_null());
    }

    #[test]
    fn es_kept_after_a_clear_and_the_other_view() {
        // P66's end: CR back to 0xE400 with ch5's mapped word still in place, ES 0x508 with VLD clear
        let mut r = raw(64);
        r.es = 0x508;
        r.tcd[5] = [0x4007_F000, 0x0202_0004, 0x4000_4008, 0, 0x4007_F318, 0x0002_0004, 0, 0x0003_0000];
        let (l, v) = report("eDMA_A", 0xFFF4_4000, &r, None);
        assert!(l[0].ends_with("(no error since the last clear; the fields still read [NCE] channel 5)"), "{}", l[0]);
        assert_eq!(v["vld"], false);
        let ch5 = l.iter().find(|x| x.starts_with("  ch5 ")).unwrap();
        assert!(ch5.contains("NBYTES_MLNO 1073758216 (EMLM is off; with it on: 8 MLOFF +16 on dst), CITER 2 / BITER 3"), "{ch5}");
    }
}
