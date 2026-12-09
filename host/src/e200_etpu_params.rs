//! `e200 etpu params` (G8866): a running eTPU channel's parameter frame, read from SDM over Core0's Nexus with nothing
//! halted (the engine nor the core), named from NXP's `etpu_<fn>_auto.h` headers. The frame is at SDM + CPBA * 8, the
//! CPBA and the function (CFS) from the channel's CnCR. The headers give each parameter's byte offset in the frame
//! (`FS_ETPU_<FN>_<NAME>_OFFSET`), not its size, so the size comes from the eTPU's alignment: an offset at 4n+1 is a
//! 24-bit value (the low three bytes of its word), 4n+2 16-bit, 4n+3 8-bit, and 4n 8-bit when 4n+1 is another
//! parameter's offset, else 32-bit. `..._GLOBAL_OFFSET` names, and any define under a "Global Parameter"
//! comment, are globals, not the frame's, and are left out.
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Param {
    pub name: String,
    pub offset: u32,
    pub bits: u32,
    /// G9665: two's complement (ETEC's sint*/fract*, from --map); the headers don't say, so false from them
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub signed: bool,
}

impl Param {
    /// The value as the eTPU means it: sign-extended when signed
    pub fn show(&self, v: u32) -> String {
        if self.signed && self.bits < 32 && v >> (self.bits - 1) & 1 == 1 {
            format!("{v:#0w$x} ({})", v as i64 - (1i64 << self.bits), w = (self.bits / 4 + 2) as usize)
        } else if self.signed && self.bits == 32 {
            format!("{v:#010x} ({})", v as i32)
        } else {
            format!("{v:#0w$x} ({v})", w = (self.bits / 4 + 2) as usize)
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Funcs {
    /// function number (CFS) -> name (CRANK)
    pub names: BTreeMap<u32, String>,
    /// name -> its parameters, by offset
    pub params: BTreeMap<String, Vec<Param>>,
    /// name -> FS_ETPU_<FN>_NUM_PARMS (the frame's size in bytes)
    pub num_parms: BTreeMap<String, u32>,
    /// The globals, at SDM + offset (G8869): `..._GLOBAL_OFFSET` defines and those under a "Global Parameter" comment,
    /// named by the define less FS_ETPU_ and _OFFSET (FUEL_DROP_DEAD_ANGLE, ENG_POS_SYNC_STATUS_GLOBAL), sized by
    /// alignment among all of them
    pub globals: Vec<Param>,
}

fn num(t: &str) -> Option<u32> {
    let t = t.trim_end_matches(['u', 'U']);
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u32::from_str_radix(h, 16).ok()
    } else {
        t.parse().ok()
    }
}

/// The size of the parameter at `off`, given every offset of its function
pub fn bits_at(off: u32, all: &[u32]) -> u32 {
    match off % 4 {
        1 => 24,
        2 => 16,
        3 => 8,
        _ if all.contains(&(off + 1)) => 8,
        _ => 32,
    }
}

impl Funcs {
    /// Adds one header's defines (several headers make one Funcs)
    pub fn add(&mut self, text: &str) {
        // the headers put globals under a "Global Parameter Definitions" comment, and not every one of those has
        // _GLOBAL in its name (Set 2's FUEL); "Channel Parameter Definitions" starts the frame's again
        let mut global = false;
        let defs: Vec<(String, u32, bool)> = text
            .lines()
            .filter_map(|l| {
                if l.contains("Global Parameter") {
                    global = true;
                } else if l.contains("Channel Parameter") {
                    global = false;
                }
                let w: Vec<&str> = l.split_whitespace().collect();
                match w.as_slice() {
                    ["#define", id, n, ..] => num(n).map(|n| (id.to_string(), n, global)),
                    _ => None,
                }
            })
            .collect();
        for (id, n, _) in &defs {
            if let Some(f) = id.strip_suffix("_FUNCTION_NUMBER") {
                let f = f.trim_start_matches("FS_ETPU_").trim_start_matches("FS_");
                self.names.insert(*n, f.to_string());
            }
        }
        // a parameter belongs to the function whose `FS_ETPU_<FN>_` is its longest prefix
        let mut fns: Vec<String> = self.names.values().cloned().collect();
        fns.sort_by_key(|f| std::cmp::Reverse(f.len()));
        let mut offs: BTreeMap<String, Vec<(String, u32)>> = BTreeMap::new();
        for (id, n, global) in &defs {
            let Some(rest) = id.strip_prefix("FS_ETPU_") else { continue };
            if let Some(f) = fns.iter().find(|f| rest.strip_prefix(f.as_str()).is_some_and(|r| r.starts_with('_'))) {
                let tail = &rest[f.len() + 1..];
                if tail == "NUM_PARMS" {
                    self.num_parms.insert(f.clone(), *n);
                } else if let Some(p) = tail.strip_suffix("_OFFSET") {
                    if !p.ends_with("_GLOBAL") && !global {
                        offs.entry(f.clone()).or_default().push((p.to_string(), *n));
                    }
                }
            }
        }
        for (id, n, global) in &defs {
            let Some(p) = id.strip_prefix("FS_ETPU_").and_then(|r| r.strip_suffix("_OFFSET")) else { continue };
            if *global || p.ends_with("_GLOBAL") {
                self.globals.push(Param { name: p.to_string(), offset: *n, bits: 0, signed: false });
            }
        }
        let all: Vec<u32> = self.globals.iter().map(|p| p.offset).collect();
        for g in &mut self.globals {
            g.bits = bits_at(g.offset, &all);
        }
        self.globals.sort_by_key(|p| (p.offset, p.name.clone()));
        self.globals.dedup();
        for (f, ps) in offs {
            let all: Vec<u32> = ps.iter().map(|p| p.1).collect();
            let mut v: Vec<Param> = ps.iter().map(|(name, o)| Param { name: name.clone(), offset: *o, bits: bits_at(*o, &all), signed: false }).collect();
            v.sort_by_key(|p| (p.offset, p.name.clone()));
            v.dedup();
            self.params.insert(f, v);
        }
    }

    /// G9665: ETEC's .map instead of the headers: the function numbers, each channel frame's fields and size, and
    /// the globals, named upper case as the headers' are (eng_pos_state --> ENG_POS_STATE). Fields bigger than a
    /// word (arrays, structs past 4 bytes) are left out; a pointer or struct of 3 or 4 bytes is read as a number
    pub fn add_map(&mut self, m: &crate::etpu_map::Map) {
        for (n, f) in &m.funcs {
            self.names.insert(*n, f.clone());
        }
        for (f, sz) in &m.frames {
            self.num_parms.insert(f.clone(), *sz);
        }
        for v in &m.vars {
            if !(1..=4).contains(&v.size) {
                continue;
            }
            let p = Param { name: v.name.to_ascii_uppercase(), offset: v.offset, bits: 8 * v.size, signed: v.signed() };
            match &v.func {
                Some(f) => self.params.entry(f.clone()).or_default().push(p),
                None => self.globals.push(p),
            }
        }
        for ps in self.params.values_mut() {
            ps.sort_by_key(|p| (p.offset, p.name.clone()));
            ps.dedup();
        }
        self.globals.sort_by_key(|p| (p.offset, p.name.clone()));
        self.globals.dedup();
    }

    /// The frame's length to read for `f`: NUM_PARMS, else past the last parameter, rounded up to words; 64 bytes
    /// for a function the headers don't give
    pub fn frame_len(&self, f: Option<&str>) -> u32 {
        let end = f.and_then(|f| {
            let last = self.params.get(f).and_then(|ps| ps.iter().map(|p| p.offset - p.offset % 4 + 4).max());
            match (self.num_parms.get(f), last) {
                (Some(&n), Some(l)) => Some(n.max(l)),
                (Some(&n), None) => Some(n),
                (None, l) => l,
            }
        });
        end.unwrap_or(64).div_ceil(4) * 4
    }
}

/// A parameter's value from the frame's bytes (big-endian); None past the end
pub fn value(frame: &[u8], p: &Param) -> Option<u32> {
    let (start, len) = match p.bits {
        24 => (p.offset as usize, 3),
        16 => (p.offset as usize, 2),
        8 => (p.offset as usize, 1),
        _ => (p.offset as usize, 4),
    };
    let b = frame.get(start..start + len)?;
    Some(b.iter().fold(0u32, |a, x| a << 8 | *x as u32))
}

/// The PSE mirror's distance from SDM (RM Rev. 8 §37.15.2.3.4, CnCR's CPBA: eTPU_Base + 0xC000 against + 0x8000):
/// a host write there leaves the parameter's most significant byte alone
pub const PSE: u32 = 0x4000;

/// A set's access: where, RWD's value as sent, the bytes it changes in the word (as the word reads), and the size in
/// bytes (4 a word access, 1 or 2 a sub-word one)
#[derive(Debug, PartialEq, Eq)]
pub struct SetAt {
    pub addr: u32,
    pub rwd: u32,
    pub mask: u32,
    pub bytes: u32,
}

/// Where a `--set` of `p` goes (G9165, G9169): a 24-bit one through the PSE mirror, a 32-bit one as itself, 8- and
/// 16-bit ones as sub-word Nexus writes, RWD as SW37 found it (a byte in bits 7:0, a halfword's bytes swapped as a
/// word's are). Err for a value too wide or an offset its size can't have
/// `--param FN=N[/LEN]:NAME@OFF[/BITS][,...]` (G9176) as the header defines `Funcs::add` reads, for a function with no
/// `etpu_<fn>_auto.h` at hand: `CRANK=5:TOOTH_TIME@1,TEETH@4`. Sizes come from alignment as for a header, so
/// a 4n offset is 8-bit only when 4n+1 is named too, unless /BITS says (G9200): `FLAGS@8/16`. `/LEN` after
/// the number is the frame's length in bytes, as NUM_PARMS (G9207). Returns the defines and the names with a /BITS
pub fn inline_header(spec: &str) -> Result<(String, Vec<(String, String, u32)>), String> {
    let bad = |m: &str| format!("--param {spec}: {m} (FN=N[/LEN]:NAME@OFF[/BITS][,NAME@OFF[/BITS]...])");
    let (head, list) = spec.split_once(':').ok_or_else(|| bad("no ':' before the parameters"))?;
    let (f, n) = head.split_once('=').ok_or_else(|| bad("no '=' between the function and its number"))?;
    let f = f.trim().to_ascii_uppercase();
    let (n, len) = match n.split_once('/') {
        Some((n, l)) => (n, Some(num(l.trim()).filter(|l| (1..0x400).contains(l)).ok_or_else(|| bad("/LEN is the frame's length in bytes"))?)),
        None => (n, None),
    };
    let n = num(n.trim()).filter(|n| *n < 32).ok_or_else(|| bad("the function number is 0-31"))?;
    if f.is_empty() || !f.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(bad("the function's name is letters, digits and _"));
    }
    let mut t = format!("#define FS_ETPU_{f}_FUNCTION_NUMBER {n}
");
    if let Some(l) = len {
        t += &format!("#define FS_ETPU_{f}_NUM_PARMS {l}
");
    }
    let mut sized = vec![];
    for p in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, off) = p.split_once('@').ok_or_else(|| bad(&format!("{p}: no '@' before the offset")))?;
        let (off, bits) = match off.split_once('/') {
            Some((o, b)) => (o, Some(num(b.trim()).filter(|b| [8, 16, 24, 32].contains(b)).ok_or_else(|| bad(&format!("{p}: /BITS is 8, 16, 24 or 32")))?)),
            None => (off, None),
        };
        let name = name.trim().to_ascii_uppercase();
        let off = num(off.trim()).filter(|o| *o < 0x400).ok_or_else(|| bad(&format!("{p}: the offset is a byte offset in the frame")))?;
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(bad(&format!("{p}: a name is letters, digits and _")));
        }
        if let Some(b) = bits {
            // the places set_target takes: 32 at 4n, 24 at 4n+1, 16 at 4n or 4n+2, 8 anywhere
            if !fits(b, off) {
                return Err(bad(&format!("{p}: {b} bits at offset {off:#x}: not a place the eTPU puts one")));
            }
            sized.push((f.clone(), name.clone(), b));
        }
        t += &format!("#define FS_ETPU_{f}_{name}_OFFSET {off}
");
    }
    Ok((t, sized))
}

/// Whether the eTPU puts a `bits`-bit value at byte offset `off`: 32 at 4n, 24 at 4n+1, 16 at 4n or 4n+2, 8 anywhere
fn fits(bits: u32, off: u32) -> bool {
    matches!((bits, off % 4), (32, 0) | (24, 1) | (16, 0 | 2) | (8, _))
}

impl Funcs {
    /// `--global NAME@OFF[/BITS][,...]` (G9206): globals at SDM + offset without a header, sized by alignment among
    /// every global's offset unless /BITS says
    pub fn add_globals_inline(&mut self, spec: &str) -> Result<(), String> {
        let bad = |m: &str| format!("--global {spec}: {m} (NAME@OFF[/BITS][,NAME@OFF[/BITS]...])");
        let mut new = vec![];
        for p in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (name, off) = p.split_once('@').ok_or_else(|| bad(&format!("{p}: no '@' before the offset")))?;
            let name = name.trim().to_ascii_uppercase();
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(bad(&format!("{p}: a name is letters, digits and _")));
            }
            let (off, bits) = match off.split_once('/') {
                Some((o, b)) => (o, Some(num(b.trim()).filter(|b| [8, 16, 24, 32].contains(b)).ok_or_else(|| bad(&format!("{p}: /BITS is 8, 16, 24 or 32")))?)),
                None => (off, None),
            };
            // SDM_AB is 16 KB (a global past it is a typo)
            let off = num(off.trim()).filter(|o| *o < 0x4000).ok_or_else(|| bad(&format!("{p}: the offset is a byte offset in SDM")))?;
            if let Some(b) = bits {
                if !fits(b, off) {
                    return Err(bad(&format!("{p}: {b} bits at offset {off:#x}: not a place the eTPU puts one")));
                }
            }
            new.push((name, off, bits));
        }
        let all: Vec<u32> = self.globals.iter().map(|g| g.offset).chain(new.iter().map(|n| n.1)).collect();
        for (name, off, bits) in new {
            self.globals.retain(|g| g.name != name);
            self.globals.push(Param { bits: bits.unwrap_or_else(|| bits_at(off, &all)), name, offset: off, signed: false });
        }
        self.globals.sort_by_key(|p| (p.offset, p.name.clone()));
        Ok(())
    }

    /// One `--param` (G9176, G9200): its defines added, then any /BITS laid over the alignment's guess
    pub fn add_inline(&mut self, spec: &str) -> Result<(), String> {
        let (t, sized) = inline_header(spec)?;
        self.add(&t);
        for (f, n, b) in sized {
            if let Some(p) = self.params.get_mut(&f).and_then(|ps| ps.iter_mut().find(|p| p.name == n)) {
                p.bits = b;
            }
        }
        Ok(())
    }
}

pub fn set_target(base: u32, p: &Param, v: u32) -> Result<SetAt, String> {
    if p.bits < 32 && v >> p.bits != 0 {
        return Err(format!("{}: {v:#x} doesn't fit in {} bits", p.name, p.bits));
    }
    let word = base + p.offset / 4 * 4;
    let lane = p.offset % 4;
    match (p.bits, lane) {
        (32, 0) => Ok(SetAt { addr: word, rwd: v, mask: 0xFFFF_FFFF, bytes: 4 }),
        (24, 1) => Ok(SetAt { addr: word + PSE, rwd: v, mask: 0x00FF_FFFF, bytes: 4 }),
        (16, 0 | 2) => Ok(SetAt { addr: base + p.offset, rwd: crate::e200_nexus::sub_rwd(v, 2), mask: 0xFFFF << (8 * (2 - lane)), bytes: 2 }),
        (8, _) => Ok(SetAt { addr: base + p.offset, rwd: v, mask: 0xFF << (8 * (3 - lane)), bytes: 1 }),
        _ => Err(format!("{}: {} bits at offset {:#x}: not a place the eTPU puts one", p.name, p.bits, p.offset)),
    }
}

/// Words (big-endian, as read over the bus) to bytes
pub fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_be_bytes()).collect()
}

#[cfg(test)]
mod tests {

    /// G9665: a signed field (ETEC's sint24, from --map) shows its sign; an unsigned one doesn't
    #[test]
    fn signed_values_show_their_sign() {
        let p = |bits, signed| Param { name: "X".into(), offset: 1, bits, signed };
        assert_eq!(p(24, true).show(0x00FF_FFFE), "0xfffffe (-2)");
        assert_eq!(p(24, false).show(0x00FF_FFFE), "0xfffffe (16777214)");
        assert_eq!(p(8, true).show(0x7F), "0x7f (127)");
        assert_eq!(p(32, true).show(0xFFFF_FFFF), "0xffffffff (-1)");
    }
    #[test]
    fn inline_param_reads_as_a_header() {
        let mut f = super::Funcs::default();
        f.add(&super::inline_header("crank=5:tooth_time@1,teeth@4,flag@0x8,b@9").unwrap().0);
        assert_eq!(f.names.get(&5).map(String::as_str), Some("CRANK"));
        let ps: Vec<(String, u32, u32)> = f.params["CRANK"].iter().map(|p| (p.name.clone(), p.offset, p.bits)).collect();
        assert_eq!(ps, [("TOOTH_TIME".into(), 1, 24), ("TEETH".into(), 4, 32), ("FLAG".into(), 8, 8), ("B".into(), 9, 24)]);
        let mut g = super::Funcs::default();
        g.add_inline("crank=5:half@0/16,lo@2/16,byte@8/8,word@12").unwrap();
        let ps: Vec<(String, u32)> = g.params["CRANK"].iter().map(|p| (p.name.clone(), p.bits)).collect();
        assert_eq!(ps, [("HALF".into(), 16), ("LO".into(), 16), ("BYTE".into(), 8), ("WORD".into(), 32)]);
        let mut h = super::Funcs::default();
        h.add_inline("inj=4/16:c@4").unwrap();
        assert_eq!(h.num_parms.get("INJ"), Some(&16));
        assert_eq!(h.frame_len(Some("INJ")), 16);
        h.add_globals_inline("sync@4,flags@8/16,tdc@0x11").unwrap();
        let gs: Vec<(String, u32, u32)> = h.globals.iter().map(|p| (p.name.clone(), p.offset, p.bits)).collect();
        assert_eq!(gs, [("SYNC".into(), 4, 32), ("FLAGS".into(), 8, 16), ("TDC".into(), 0x11, 24)]);
        for b in ["x", "x@q", "x@1/32", "-@4", "x@0x4000"] {
            assert!(h.add_globals_inline(b).is_err(), "{b}");
        }
        for b in ["inj=4/0:c@4", "inj=4/q:c@4"] {
            assert!(super::inline_header(b).is_err(), "{b}");
        }
        for b in ["crank:x@1", "crank=40:x@1", "crank=5", "crank=5:x", "cr-ank=5:x@1", "crank=5:x@q", "crank=5:x@1/16", "crank=5:x@2/32", "crank=5:x@0/12", "crank=5:x@3/24"] {
            assert!(super::inline_header(b).is_err(), "{b}");
        }
    }

    use super::*;

    const CRANK: &str = "#define FS_ETPU_CRANK_FUNCTION_NUMBER  1 \n#define FS_ETPU_CRANK_NUM_PARMS       0x0060 \n\
#define FS_ETPU_CRANK_TICKS_PER_TOOTH_OFFSET                0x0005\n#define FS_ETPU_CRANK_TOOTH_COUNT_OFFSET                    0x0000\n\
#define FS_ETPU_CRANK_TOOTH_TIME_OFFSET                     0x0001\n#define FS_ETPU_CRANK_PHYSICAL_CRANK_TEETH_OFFSET           0x0004\n\
#define FS_ETPU_CRANK_LINK_1_OFFSET                         0x0034\n#define FS_ETPU_CRANK_TOOTH_ANGLE_TARGET_OFFSET   0x0049\n\
#define FS_ETPU_CRANK_INIT        7 \n#define FS_ETPU_ENG_POS_SYNC_STATUS_GLOBAL_OFFSET             0x0005\n";
    // a function whose name is another's prefix: CAM's parameters mustn't go to a CA, nor CAM_X's to CAM
    const CAM: &str = "#define FS_ETPU_CAM_FUNCTION_NUMBER 3\n#define FS_ETPU_CAM_X_FUNCTION_NUMBER 4\n#define FS_ETPU_CAM_EDGE_TIME_OFFSET 0x0001\n#define FS_ETPU_CAM_X_EDGE_TIME_OFFSET 0x0009\n";

    #[test]
    fn offsets_get_their_function_and_size_and_globals_are_left_out() {
        let mut f = Funcs::default();
        f.add(CRANK);
        f.add(CAM);
        assert_eq!(f.names.get(&1).map(String::as_str), Some("CRANK"));
        let ps = &f.params["CRANK"];
        let got: Vec<(&str, u32, u32)> = ps.iter().map(|p| (p.name.as_str(), p.offset, p.bits)).collect();
        assert_eq!(
            got,
            vec![("TOOTH_COUNT", 0, 8), ("TOOTH_TIME", 1, 24), ("PHYSICAL_CRANK_TEETH", 4, 8), ("TICKS_PER_TOOTH", 5, 24), ("LINK_1", 0x34, 32), ("TOOTH_ANGLE_TARGET", 0x49, 24)]
        );
        // the global and a non-offset define (INIT 7) aren't parameters
        assert!(!ps.iter().any(|p| p.name.contains("SYNC") || p.name == "INIT"));
        assert_eq!(f.params["CAM"], vec![Param { name: "EDGE_TIME".into(), offset: 1, bits: 24, signed: false }]);
        assert_eq!(f.params["CAM_X"], vec![Param { name: "EDGE_TIME".into(), offset: 9, bits: 24, signed: false }]);
        assert_eq!(f.frame_len(Some("CRANK")), 0x60);
        assert_eq!(f.frame_len(Some("CAM_X")), 12);
        assert_eq!(f.frame_len(None), 64);
    }

    #[test]
    fn values_come_out_of_the_big_endian_frame() {
        let fr = bytes(&[0x12AB_CDEF, 0x3C00_0102, 0xDEAD_BEEF]);
        let p = |o, b| Param { name: String::new(), offset: o, bits: b, signed: false };
        assert_eq!(value(&fr, &p(0, 8)), Some(0x12));
        assert_eq!(value(&fr, &p(1, 24)), Some(0xAB_CDEF));
        assert_eq!(value(&fr, &p(4, 8)), Some(0x3C));
        assert_eq!(value(&fr, &p(5, 24)), Some(0x00_0102));
        assert_eq!(value(&fr, &p(8, 32)), Some(0xDEAD_BEEF));
        assert_eq!(value(&fr, &p(10, 16)), Some(0xBEEF));
        assert_eq!(value(&fr, &p(12, 8)), None);
    }

    #[test]
    fn a_set_goes_through_pse_for_24_bits_and_sub_word_for_bytes() {
        let p = |o, b| Param { name: "P".into(), offset: o, bits: b, signed: false };
        let at = |addr, rwd, mask, bytes| Ok(SetAt { addr, rwd, mask, bytes });
        assert_eq!(set_target(0xC3FC_8200, &p(1, 24), 0x12_3456), at(0xC3FC_C200, 0x12_3456, 0x00FF_FFFF, 4));
        assert_eq!(set_target(0xC3FC_8200, &p(0x34, 32), 0xDEAD_BEEF), at(0xC3FC_8234, 0xDEAD_BEEF, 0xFFFF_FFFF, 4));
        // SW37: a byte in RWD 7:0, a halfword's bytes swapped
        assert_eq!(set_target(0xC3FC_8200, &p(4, 8), 0x3C), at(0xC3FC_8204, 0x3C, 0xFF00_0000, 1));
        assert_eq!(set_target(0xC3FC_8200, &p(0xA, 16), 0xBBCC), at(0xC3FC_820A, 0xCCBB, 0x0000_FFFF, 2));
        assert!(set_target(0xC3FC_8200, &p(1, 24), 0x100_0000).unwrap_err().contains("doesn't fit"));
        assert!(set_target(0xC3FC_8200, &p(1, 16), 1).unwrap_err().contains("not a place"));
    }

    /// ETPU_SET2=.../ref_docs/nxp/etpu/AN3768SW/etpu_set2_AN3768SW/etpu_set2/cpu cargo test --lib e200_etpu_params -- --ignored
    #[test]
    #[ignore]
    fn the_real_set2_crank_header() {
        let d = std::env::var("ETPU_SET2").expect("ETPU_SET2: Set 2's cpu folder");
        let t = std::fs::read_to_string(format!("{d}/etpu_crank_auto.h")).unwrap();
        let mut f = Funcs::default();
        f.add(&t);
        let ps = &f.params["CRANK"];
        let by = |n: &str| ps.iter().find(|p| p.name == n).map(|p| (p.offset, p.bits));
        assert_eq!(by("TOOTH_COUNT"), Some((0, 8)));
        assert_eq!(by("TOOTH_TIME"), Some((1, 24)));
        assert_eq!(by("STATE"), Some((0x1C, 8)));
        assert_eq!(f.frame_len(Some("CRANK")), 0x60);
    }

    /// EP33: FUEL's globals sit under a "Global Parameter Definitions" comment without _GLOBAL in their names, at the
    /// same offsets as channel parameters (DROP_DEAD_ANGLE and INJECTION_TIME both 0x09); only the channel ones are
    /// the frame's
    #[test]
    fn a_global_section_keeps_its_names_out_of_the_frame() {
        let t = "#define FS_ETPU_FUEL_FUNCTION_NUMBER  2 
#define FS_ETPU_FUEL_NUM_PARMS 0x0020 
/* Global Parameter Definitions. */
#define FS_ETPU_FUEL_DROP_DEAD_ANGLE_OFFSET 0x0009
#define FS_ETPU_FUEL_RECALCULATION_OFFSET_ANGLE_OFFSET 0x0021
/* Channel Parameter Definitions. */
#define FS_ETPU_FUEL_CYLINDER_OFFSET_ANGLE_OFFSET 0x0001
#define FS_ETPU_FUEL_INJECTION_TIME_OFFSET 0x0009
";
        let mut f = Funcs::default();
        f.add(t);
        let names: Vec<&str> = f.params["FUEL"].iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["CYLINDER_OFFSET_ANGLE", "INJECTION_TIME"]);
        let g: Vec<(&str, u32, u32)> = f.globals.iter().map(|p| (p.name.as_str(), p.offset, p.bits)).collect();
        assert_eq!(g, vec![("FUEL_DROP_DEAD_ANGLE", 9, 24), ("FUEL_RECALCULATION_OFFSET_ANGLE", 0x21, 24)]);
    }
}
