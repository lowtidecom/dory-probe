//! A probe's results block, read live (G8874, H's list 35 ask): session H's errata probes write a block at RES
//! (0x4007_E800 by their run.py): magic 0x48373737, the probe's id, a status (1 when done), a spare word, then the
//! slots, slot n at RES + 0x10 + 4n. The probe's source names the slots in `#@ n | name | expr | why` lines (and
//! `#@control n | ..`), and `#@slots N` says how many a `*` line reads past the numbered ones.

use std::collections::BTreeMap;

/// run.py's RES and MAGIC
pub const RES: u32 = 0x4007_E800;
pub const MAGIC: u32 = 0x4837_3737;
/// The slots read when nothing says how many: H's probes go up to 200
pub const DEFAULT_SLOTS: u32 = 200;

/// Slot names from a probe source, and the slot count it implies (None: no numbered line and no `#@slots`)
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Slots {
    pub names: BTreeMap<u32, Vec<String>>,
    pub count: Option<u32>,
}

pub fn parse(src: &str) -> Slots {
    let mut s = Slots::default();
    let mut most = None::<u32>;
    for ln in src.lines() {
        let ln = ln.trim_start();
        if let Some(r) = ln.strip_prefix("#@slots") {
            if let Ok(n) = r.trim().parse::<u32>() {
                most = Some(most.map_or(n, |m| m.max(n)));
            }
            continue;
        }
        let Some(r) = ln.strip_prefix("#@control").or_else(|| ln.strip_prefix("#@")) else { continue };
        // `#@ n | name | ...` (or `#@control n | ...`): a number first, then a bar; `#@step`, `#@read`, `#@host` and
        // `#@ * |` lines don't start with one
        let mut f = r.splitn(3, '|');
        let (Some(a), Some(b)) = (f.next(), f.next()) else { continue };
        let Ok(n) = a.trim().parse::<u32>() else { continue };
        let name = b.trim().to_string();
        let v = s.names.entry(n).or_default();
        if !name.is_empty() && !v.contains(&name) {
            v.push(name);
        }
        most = Some(most.map_or(n + 1, |m| m.max(n + 1)));
    }
    s.count = most;
    s
}

impl Slots {
    pub fn name(&self, n: u32) -> Option<String> {
        self.names.get(&n).filter(|v| !v.is_empty()).map(|v| v.join(" / "))
    }
}

/// The header words: whether the magic is there, the probe id, the status, the spare word
pub fn header(w: &[u32]) -> (bool, u32, u32, u32) {
    (w.first() == Some(&MAGIC), w.get(1).copied().unwrap_or(0), w.get(2).copied().unwrap_or(0), w.get(3).copied().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// G8874: numbered lines name slots (a control line too, both kept), `*` and step lines don't, and the count is
    /// the larger of `#@slots` and the highest slot + 1
    #[test]
    fn slot_lines_name_the_slots() {
        let src = "#@slots 330\n#@ 0 | ran to the end | v == 0x364 |\n#@ 1 | no exception | v == 0 |\n#@control 1 | the control | v != 0 |\n#@ * | records | True |\n#@step run | reset --halt && run-ram {img}\n#@read X | block | 4\n  e_li r3, 0\n";
        let s = parse(src);
        assert_eq!(s.name(0).as_deref(), Some("ran to the end"));
        assert_eq!(s.name(1).as_deref(), Some("no exception / the control"));
        assert_eq!(s.name(2), None);
        assert_eq!(s.count, Some(330));
        let s = parse("#@ 7 | seven | v |\n");
        assert_eq!(s.count, Some(8));
        assert_eq!(parse("no lines\n").count, None);
    }

    #[test]
    fn the_header_shows_the_magic() {
        assert_eq!(header(&[MAGIC, 0x364, 1, 0]), (true, 0x364, 1, 0));
        assert!(!header(&[0, 0x364, 1, 0]).0);
    }
}
