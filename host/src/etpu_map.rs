//! G9662: an eTPU image's code names from ETEC's output, so a microPC reads as `SPARK.INIT+0x8` and a breakpoint can
//! be given as one. The .map lists each eTPU function's entry (`etpu_func_06 0x0180 ... SPARK (..\src\etpuc_spark.c)`)
//! and, under each object (`obj\etpuc_spark.eao`), its threads, fragments and C functions with their code ranges
//! (`etpu_thread 0x24b4 0x0038, 14 INIT`). The .lst files (ETEC's lst folder) give each microinstruction's text
//! (`2354: 0x00287419   alu    p = p+0x8;;`). Check the map belongs to the image on the engine before trusting it.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Sym {
    /// `SPARK.INIT`: the eTPU function (or the object's stem when it has none) and the code item
    pub name: String,
    pub kind: String,
    pub start: u32,
    pub size: u32,
}

#[derive(Debug, Default, Clone)]
pub struct Map {
    pub syms: Vec<Sym>,
    /// microinstruction text by byte address, from the .lst files
    pub lines: BTreeMap<u32, String>,
    /// G9665: the eTPU functions by number (`etpu_func_06 ... SPARK`), as CnCR's CFS gives it
    pub funcs: BTreeMap<u32, String>,
    /// G9665: the globals (`.data (SDM)`, function None) and each function's channel frame fields
    pub vars: Vec<Var>,
    /// G9665: each function's channel frame size in bytes (`0x0000 0x0058 CRANK (.chanframe_CRANK)`)
    pub frames: BTreeMap<String, u32>,
}

/// A global or a channel frame field: `uint24 0x0001 0x0003 eng_cycle_tcr2_ticks`
#[derive(Debug, Clone, PartialEq)]
pub struct Var {
    pub func: Option<String>,
    pub name: String,
    pub offset: u32,
    pub size: u32,
    /// ETEC's type: uint8, sint24, ufract24, fract24, pointer, struct...
    pub ty: String,
}

impl Var {
    /// sint* and fract* are two's complement; uint*, ufract*, pointer and struct aren't
    pub fn signed(&self) -> bool {
        self.ty.starts_with("sint") || self.ty.starts_with("fract") || self.ty == "int8" || self.ty == "int16" || self.ty == "int24" || self.ty == "int32"
    }
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim_end_matches(',').strip_prefix("0x")?, 16).ok()
}

/// `obj\etpuc_spark.eao` or `..\src\etpuc_spark.c` --> `etpuc_spark`
fn stem(path: &str) -> String {
    let f = path.rsplit(['\\', '/']).next().unwrap_or(path);
    f.split('.').next().unwrap_or(f).to_string()
}

impl Map {
    pub fn parse_map(text: &str) -> Map {
        // the eTPU function's name for each source stem, from the entry lines
        let mut func: BTreeMap<String, String> = BTreeMap::new();
        for l in text.lines() {
            let w: Vec<&str> = l.split_whitespace().collect();
            if w.len() >= 6 && w[0].starts_with("etpu_func_") && w[5].starts_with('(') {
                func.insert(stem(w[5].trim_matches(['(', ')'])), w[4].to_string());
            }
        }
        let mut syms = vec![];
        let mut obj = String::new();
        for l in text.lines() {
            let w: Vec<&str> = l.split_whitespace().collect();
            // an object line: start, size, words, then the .eao path
            if w.len() == 4 && w[3].ends_with(".eao") && hex(w[0]).is_some() {
                let s = stem(w[3]);
                obj = func.get(&s).cloned().unwrap_or_else(|| s.trim_start_matches("etpuc_").to_string());
                continue;
            }
            if w.len() == 5 && matches!(w[0], "etpu_thread" | "etpu_fragment" | "c_function") && !obj.is_empty() {
                if let (Some(start), Some(size)) = (hex(w[1]), hex(w[2])) {
                    syms.push(Sym { name: format!("{obj}.{}", w[4]), kind: w[0].to_string(), start, size });
                }
            }
        }
        syms.sort_by_key(|s| s.start);
        let mut funcs = BTreeMap::new();
        for l in text.lines() {
            let w: Vec<&str> = l.split_whitespace().collect();
            if w.len() >= 5 && hex(w[1]).is_some() {
                if let Some(n) = w[0].strip_prefix("etpu_func_").and_then(|n| n.parse::<u32>().ok()) {
                    funcs.insert(n, w[4].to_string());
                }
            }
        }
        // the data part: `.data (SDM)` the globals, then `Channel Frame Address Space` with a
        // `0x0000 0xSIZE NAME (.chanframe_NAME)` line before each function's fields
        let (mut vars, mut frames) = (vec![], BTreeMap::new());
        let mut part = 0; // 1 globals, 2 frames
        let mut frame: Option<String> = None;
        for l in text.lines() {
            let w: Vec<&str> = l.split_whitespace().collect();
            if l.starts_with(".data (SDM)") {
                part = 1;
                continue;
            }
            if l.starts_with("Channel Frame Address Space") {
                part = 2;
                continue;
            }
            if part == 0 || w.is_empty() {
                continue;
            }
            // another section's heading ends the data part
            if !l.starts_with(' ') && w.len() != 4 {
                part = 0;
                continue;
            }
            if part == 2 && w.len() == 4 && w[3].starts_with("(.chanframe_") {
                if let Some(sz) = hex(w[1]) {
                    frames.insert(w[2].to_string(), sz);
                    frame = Some(w[2].to_string());
                }
                continue;
            }
            if w.len() == 4 && !w[0].starts_with("0x") && !l.starts_with(' ') {
                if let (Some(offset), Some(size)) = (hex(w[1]), hex(w[2])) {
                    let func = if part == 2 { frame.clone() } else { None };
                    if part == 2 && func.is_none() {
                        continue;
                    }
                    vars.push(Var { func, name: w[3].to_string(), offset, size, ty: w[0].to_string() });
                }
            }
        }
        Map { syms, lines: BTreeMap::new(), funcs, vars, frames }
    }

    /// One .lst's microinstruction lines: `ADDR: 0xWORD   text`
    pub fn add_lst(&mut self, text: &str) {
        for l in text.lines() {
            let Some((a, rest)) = l.split_once(": 0x") else { continue };
            // the address starts the line: four or so hex digits, nothing else
            if a.is_empty() || a.len() > 8 || !a.bytes().all(|b| b.is_ascii_hexdigit()) || rest.len() < 8 {
                continue;
            }
            let Ok(a) = u32::from_str_radix(a, 16) else { continue };
            let text = rest[8..].trim().trim_end_matches(';').trim();
            self.lines.insert(a, text.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }

    /// The code item holding `mpc`
    pub fn at(&self, mpc: u32) -> Option<&Sym> {
        self.syms.iter().rev().find(|s| s.start <= mpc && mpc < s.start + s.size.max(4))
    }

    /// `SPARK.INIT+0x8: alu p = p+0x8`, or what of it is known
    pub fn describe(&self, mpc: u32) -> Option<String> {
        let s = self.at(mpc);
        let line = self.lines.get(&mpc);
        if s.is_none() && line.is_none() {
            return None;
        }
        let mut t = match s {
            Some(s) if mpc == s.start => s.name.clone(),
            Some(s) => format!("{}+{:#x}", s.name, mpc - s.start),
            None => format!("{mpc:#06x}"),
        };
        if let Some(l) = line {
            t.push_str(": ");
            t.push_str(l);
        }
        Some(t)
    }

    /// `SPARK.INIT` or `SPARK.INIT+0x8` (case as in the map) to a byte address
    pub fn resolve(&self, name: &str) -> Option<u32> {
        let (base, off) = match name.split_once('+') {
            Some((b, o)) => (b, hex(o).or_else(|| o.parse().ok())?),
            None => (name, 0),
        };
        let s = self.syms.iter().find(|s| s.name == base)?;
        (off < s.size.max(4)).then_some(s.start + off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "etpu_func_06        0x0180    0x0040,   64        SPARK (..\\src\\etpuc_spark.c)\n\
                    0x233c    0x0014,    5        obj\\etpuc_set.eao\n\
c_function          0x233c    0x0014,    5            Link4\n\
                    0x2350    0x02b8,  174        obj\\etpuc_spark.eao\n\
etpu_fragment       0x2350    0x0060,   24            ScheduleNextRecalcAngle_NoReturn\n\
etpu_thread         0x24b4    0x0038,   14            INIT\n\
etpu_thread         0x24ec    0x0050,   20            UPDATE\n";

    const LST: &str = "2350: 0xBFEFFB88   ram   p_23_0 = *((channel int24 *) 0x21);;\n\
2354: 0x00287419   alu    p = p+0x8;;\n\
    * not a line: 0x12\n";

    const DATA: &str = r"etpu_func_01        0x0040    0x0040,   64        CRANK (..\src\etpuc_crank.c)
.data (SDM)

                    Origin    Size      Scope             Name
                    0x0000    0x000a                      obj\etpuc_crank.eao
uint8               0x0000    0x0001                          eng_pos_state
uint24              0x0001    0x0003                          eng_cycle_tcr2_ticks
struct              0x0010    0x0004                          inj_global
sint32              0x0014    0x0004                          _Global_error_data


SDM Segment Summary
                    Origin    Size
.data               0x0000    0x0018

Channel Frame Address Space Segments (one per eTPU Function / Class)

                    Origin    Size      Scope             Name
                                                          obj\etpuc_cam.eao
                    0x0000    0x0058                          CRANK (.chanframe_CRANK)
uint24              0x0001    0x0003                              blank_time
sint24              0x0021    0x0003                              tcr2_adjustment
uint8               0x0024    0x0001                              error

Some Later Section
uint8               0x0000    0x0001                              not_a_field
";

    /// G9665: the function numbers, globals and channel frame fields from ETEC's .map
    #[test]
    fn data_from_etec_output() {
        let m = Map::parse_map(DATA);
        assert_eq!(m.funcs.get(&1).map(String::as_str), Some("CRANK"));
        assert_eq!(m.frames.get("CRANK"), Some(&0x58));
        let g: Vec<_> = m.vars.iter().filter(|v| v.func.is_none()).map(|v| (v.name.as_str(), v.offset, v.size)).collect();
        assert_eq!(g, vec![("eng_pos_state", 0, 1), ("eng_cycle_tcr2_ticks", 1, 3), ("inj_global", 0x10, 4), ("_Global_error_data", 0x14, 4)]);
        let c: Vec<_> = m.vars.iter().filter(|v| v.func.as_deref() == Some("CRANK")).map(|v| (v.name.as_str(), v.offset, v.signed())).collect();
        assert_eq!(c, vec![("blank_time", 1, false), ("tcr2_adjustment", 0x21, true), ("error", 0x24, false)]);
    }

    /// G9662: ETEC's .map and .lst as the v100 Engine-Control-eTPU build writes them
    #[test]
    fn names_and_lines_from_etec_output() {
        let mut m = Map::parse_map(MAP);
        m.add_lst(LST);
        assert_eq!(m.syms.len(), 4);
        assert_eq!(m.describe(0x24b4).as_deref(), Some("SPARK.INIT"));
        assert_eq!(m.describe(0x24bc).as_deref(), Some("SPARK.INIT+0x8"));
        assert_eq!(m.describe(0x2354).as_deref(), Some("SPARK.ScheduleNextRecalcAngle_NoReturn+0x4: alu p = p+0x8"));
        assert_eq!(m.describe(0x233c).as_deref(), Some("set.Link4"));
        assert_eq!(m.describe(0x0100), None);
        assert_eq!(m.resolve("SPARK.UPDATE"), Some(0x24ec));
        assert_eq!(m.resolve("SPARK.INIT+0x8"), Some(0x24bc));
        assert_eq!(m.resolve("SPARK.INIT+0x40"), None, "past the thread");
        assert_eq!(m.resolve("SPARK.NOPE"), None);
    }
}
