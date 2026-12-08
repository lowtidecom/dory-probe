//! `e200 intc` (G8865): the MPC5777C's INTC as it stands on a running chip, read over Core0's Nexus with nothing halted
//! or written. MCR, CPR_PRC0/1, SSCIR0-7 and PSR0-511 are plain words; IACKR_PRCn and EOIR_PRCn (0x10-0x1F) are never
//! read, as an IACKR read acknowledges the request in software vector mode (RM §15.7.3). With dulse's model the vectors
//! get Table 4-4's names and each one's enables ([interrupt_enables]) are read too, so a priority set on a source that
//! isn't enabled, and a source enabled with priority 0, both show.
use std::collections::BTreeMap;
use std::path::Path;

pub const BASE: u32 = 0xFFF4_8000;
/// IACKR_PRC0/1 and EOIR_PRC0/1
pub const NEVER: std::ops::Range<u32> = 0xFFF4_8010..0xFFF4_8020;
pub const PSR_N: usize = 512;

/// (address, words) runs to read: MCR, CPR_PRC0/1, SSCIR0-7, PSR0-511. Nothing in [`NEVER`]
pub fn runs() -> [(u32, usize); 4] {
    [(BASE, 1), (BASE + 0x8, 2), (BASE + 0x20, 2), (BASE + 0x40, PSR_N / 4)]
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct Intc {
    pub mcr: u32,
    pub cpr: [u32; 2],
    pub sscir: Vec<u8>,
    pub psr: Vec<u8>,
}

/// A byte of a big-endian word map
fn byte(words: &BTreeMap<u32, u32>, a: u32) -> Option<u8> {
    words.get(&(a & !3)).map(|w| (w >> (8 * (3 - (a & 3)))) as u8)
}

impl Intc {
    /// From the words of [`runs`]; None if any is missing
    pub fn decode(words: &BTreeMap<u32, u32>) -> Option<Intc> {
        let w = |o: u32| words.get(&(BASE + o)).copied();
        Some(Intc {
            mcr: w(0)?,
            cpr: [w(8)?, w(0xC)?],
            sscir: (0..8).map(|i| byte(words, BASE + 0x20 + i)).collect::<Option<_>>()?,
            psr: (0..PSR_N as u32).map(|i| byte(words, BASE + 0x40 + i)).collect::<Option<_>>()?,
        })
    }
    /// MCR.HVEN_PRCn (SVD bit 0 / 8)
    pub fn hven(&self, core: u32) -> bool {
        self.mcr >> (8 * core) & 1 != 0
    }
    /// MCR.VTES_PRCn (SVD bit 5 / 13)
    pub fn vtes(&self, core: u32) -> bool {
        self.mcr >> (5 + 8 * core) & 1 != 0
    }
    pub fn pri(&self, n: usize) -> u8 {
        self.psr[n] & 0xF
    }
    pub fn sel(&self, n: usize) -> u8 {
        self.psr[n] >> 6
    }
}

/// PRC_SELn: M's ledger takes 0, 1 and 3 (10 reserved); the RM's field table gives no encodings, so these names are
/// the MPC5676R's, which the INTC chapter is shared with
pub fn sel_name(sel: u8) -> &'static str {
    match sel {
        0 => "Core0",
        1 => "Core1",
        3 => "both",
        _ => "PRC_SEL 2 (reserved)",
    }
}

#[derive(Debug, Default, Clone)]
pub struct Vectors {
    pub names: BTreeMap<u32, String>,
    /// interrupt name -> its enable fields (PERIPH.REG.FIELD)
    pub enables: BTreeMap<String, Vec<String>>,
}

impl Vectors {
    pub fn name(&self, n: u32) -> Option<&str> {
        self.names.get(&n).map(String::as_str)
    }
    pub fn enables_of(&self, n: u32) -> &[String] {
        self.name(n).and_then(|x| self.enables.get(x)).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// [interrupts] and [interrupt_enables] from the part's protocols files
pub fn load_vectors(hw: &Path, part: &str) -> Result<Vectors, String> {
    let rd = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let pp = hw.join(format!("{part}.protocols.toml"));
    let proto: toml::Table = rd(&pp)?.parse().map_err(|e| format!("{}: {e}", pp.display()))?;
    let files: Vec<String> = proto.get("protocols_files").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let mut v = Vectors::default();
    let mut tables = vec![proto.clone()];
    for f in files {
        let p = hw.join(&f);
        tables.push(rd(&p)?.parse().map_err(|e| format!("{}: {e}", p.display()))?);
    }
    for t in &tables {
        if let Some(x) = t.get("interrupts").and_then(|x| x.as_table()) {
            for (name, e) in x {
                if let Some(n) = e.get("value").and_then(|n| n.as_integer()) {
                    v.names.insert(n as u32, name.clone());
                }
            }
        }
        if let Some(x) = t.get("interrupt_enables").and_then(|x| x.as_table()) {
            for (name, e) in x {
                let fs = e.get("fields").and_then(|f| f.as_array()).map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default();
                v.enables.insert(name.clone(), fs);
            }
        }
    }
    Ok(v)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// a priority, and an enable at the source is 1 (or the model gives it no enable field)
    Live,
    /// a priority, every enable read 0: nothing requests it until the image enables it
    NotEnabled,
    /// a priority, and its enables weren't all read (a halted block, a read effect, a bus error), none of those read 1
    Unread,
    /// enabled at the source with priority 0: the INTC never takes it (polled, a DMA request, or a PSR not written)
    EnabledPri0,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Source {
    pub vector: u32,
    pub name: Option<String>,
    pub pri: u8,
    pub sel: u8,
    /// (field, value read or None)
    pub enables: Vec<(String, Option<u64>)>,
    pub verdict: Verdict,
}

/// The sources worth a line: every one with a priority, and every one enabled at the source with priority 0.
/// `enable` gives a field's value as read (None: not read)
pub fn sources(i: &Intc, v: &Vectors, enable: &dyn Fn(&str) -> Option<u64>) -> Vec<Source> {
    let mut out = vec![];
    for n in 0..PSR_N {
        let fs: Vec<(String, Option<u64>)> = v.enables_of(n as u32).iter().map(|f| (f.clone(), enable(f))).collect();
        let on = fs.iter().any(|(_, x)| x.is_some_and(|x| x != 0));
        let all_read = fs.iter().all(|(_, x)| x.is_some());
        let pri = i.pri(n);
        let verdict = if pri > 0 {
            if fs.is_empty() || on {
                Verdict::Live
            } else if all_read {
                Verdict::NotEnabled
            } else {
                Verdict::Unread
            }
        } else if on {
            Verdict::EnabledPri0
        } else {
            continue;
        };
        out.push(Source { vector: n as u32, name: v.name(n as u32).map(str::to_string), pri, sel: i.sel(n), enables: fs, verdict });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(psr: &[(u32, u8)], mcr: u32, sscir1: bool) -> BTreeMap<u32, u32> {
        let mut m = BTreeMap::new();
        for (a, n) in runs() {
            for k in 0..n as u32 {
                m.insert(a + 4 * k, 0);
            }
        }
        m.insert(BASE, mcr);
        m.insert(BASE + 8, 0);
        m.insert(BASE + 0xC, 0xF);
        if sscir1 {
            m.insert(BASE + 0x20, 0x0001_0000);
        }
        for &(n, b) in psr {
            let a = BASE + 0x40 + n;
            let w = m.get_mut(&(a & !3)).unwrap();
            *w |= (b as u32) << (8 * (3 - (a & 3)));
        }
        m
    }

    #[test]
    fn the_runs_never_touch_iackr_or_eoir() {
        for (a, n) in runs() {
            for k in 0..n as u32 {
                assert!(!NEVER.contains(&(a + 4 * k)), "{:#x}", a + 4 * k);
            }
        }
    }

    #[test]
    fn psr_bytes_come_out_big_endian_and_split() {
        let i = Intc::decode(&words(&[(8, 0x03), (9, 0x45), (511, 0xC2)], 0x0000_0021, true)).unwrap();
        assert_eq!((i.pri(8), i.sel(8)), (3, 0));
        assert_eq!((i.pri(9), i.sel(9)), (5, 1));
        assert_eq!((i.pri(511), i.sel(511)), (2, 3));
        assert_eq!((i.pri(10), i.sel(10)), (0, 0));
        assert!(i.hven(0) && i.vtes(0) && !i.hven(1) && !i.vtes(1));
        assert_eq!(i.sscir[1], 1);
        assert_eq!(i.sscir[0], 0);
        assert_eq!(i.cpr, [0, 0xF]);
        // a word missing: no decode
        let mut w = words(&[], 0, false);
        w.remove(&(BASE + 0x40 + 0x100));
        assert!(Intc::decode(&w).is_none());
    }

    #[test]
    fn each_verdict_and_the_quiet_ones_left_out() {
        let i = Intc::decode(&words(&[(8, 3), (9, 5), (11, 2), (12, 1)], 0, false)).unwrap();
        let mut v = Vectors::default();
        for (n, s) in [(8, "A"), (9, "B"), (10, "C"), (11, "D"), (12, "E"), (13, "F")] {
            v.names.insert(n, s.into());
        }
        v.enables.insert("A".into(), vec!["A.R.EN".into(), "A.R.EN2".into()]);
        v.enables.insert("B".into(), vec!["B.R.EN".into()]);
        v.enables.insert("C".into(), vec!["C.R.EN".into()]);
        v.enables.insert("D".into(), vec!["D.R.EN".into()]);
        v.enables.insert("F".into(), vec!["F.R.EN".into()]);
        let en = |f: &str| match f {
            "A.R.EN" => Some(0),
            "A.R.EN2" => Some(1),
            "B.R.EN" | "F.R.EN" => Some(0),
            "C.R.EN" => Some(1),
            _ => None,
        };
        let s = sources(&i, &v, &en);
        let got: Vec<(u32, Verdict)> = s.iter().map(|x| (x.vector, x.verdict.clone())).collect();
        assert_eq!(got, vec![(8, Verdict::Live), (9, Verdict::NotEnabled), (10, Verdict::EnabledPri0), (11, Verdict::Unread), (12, Verdict::Live)]);
        // the control: F has an enable read 0 and priority 0, so it isn't listed; no name for 12 is fine
        assert!(!s.iter().any(|x| x.vector == 13));
    }
}
