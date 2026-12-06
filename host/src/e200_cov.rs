//! `dory e200 coverage`: which code ran, from the z7's PC FIFO read over and over with the cores running (all
//! eight change-of-flow targets each time), set against an ELF's functions and, given one, dulse's walk of the
//! same image (`dulsec check IMAGE.elf --board .. --json`). Two lists come out of the comparison: functions the
//! walk reached that never showed up (code the run didn't use, or ran too briefly between reads to be seen), and
//! functions or addresses that ran that the walk says can't be reached, which is the interesting one.
//!
//! The PC FIFO holds change-of-flow targets, not every instruction: a call, a taken branch or an exception
//! entry shows its target. A function only ever entered once at start-up (before sampling begins) won't show; a
//! `--trace` file from `e200 trace` adds the stepped start-up path exactly.

use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A function symbol: [addr, addr + size)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Func {
    pub name: String,
    pub addr: u32,
    pub size: u32,
}

fn be16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

/// The function symbols of a big-endian ELF32 (STT_FUNC), sorted; a size-0 symbol runs to the next one
pub fn elf_funcs(b: &[u8]) -> Result<Vec<Func>, String> {
    if b.len() < 52 || &b[..4] != b"\x7FELF" || b[4] != 1 || b[5] != 2 {
        return Err("not a big-endian ELF32".into());
    }
    let bad = || "a truncated ELF".to_string();
    let shoff = be32(b, 32).ok_or_else(bad)? as usize;
    let shentsize = be16(b, 46).ok_or_else(bad)? as usize;
    let shnum = be16(b, 48).ok_or_else(bad)? as usize;
    let sh = |i: usize, f: usize| be32(b, shoff + i * shentsize + f);
    let mut v = vec![];
    for i in 0..shnum {
        if sh(i, 4) != Some(2) {
            continue; // SHT_SYMTAB
        }
        let (off, size, link, ent) = (sh(i, 16).ok_or_else(bad)? as usize, sh(i, 20).ok_or_else(bad)? as usize, sh(i, 24).ok_or_else(bad)? as usize, sh(i, 36).ok_or_else(bad)?.max(16) as usize);
        let stroff = sh(link, 16).ok_or_else(bad)? as usize;
        for k in 0..size / ent {
            let s = off + k * ent;
            let (name, value, sz, info) = (be32(b, s).ok_or_else(bad)? as usize, be32(b, s + 4).ok_or_else(bad)?, be32(b, s + 8).ok_or_else(bad)?, *b.get(s + 12).ok_or_else(bad)?);
            if info & 0xF != 2 {
                continue;
            }
            let n = &b[stroff + name..];
            let n = String::from_utf8_lossy(&n[..n.iter().position(|&c| c == 0).unwrap_or(n.len())]).into_owned();
            v.push(Func { name: n, addr: value, size: sz });
        }
    }
    v.sort_by_key(|f| (f.addr, f.name.clone()));
    v.dedup_by(|a, b| a.addr == b.addr && a.name == b.name);
    for i in 0..v.len() {
        if v[i].size == 0 {
            v[i].size = v.get(i + 1).map(|n| n.addr.saturating_sub(v[i].addr)).unwrap_or(4).max(2);
        }
    }
    Ok(v)
}

/// The function holding `a`
pub fn func_of(f: &[Func], a: u32) -> Option<&Func> {
    let i = f.partition_point(|x| x.addr <= a);
    f[..i].iter().rev().find(|x| a < x.addr.wrapping_add(x.size))
}

/// What the walk said: its function count, the ones it didn't reach and its roots
#[derive(Debug, Clone, Default)]
pub struct Walk {
    pub functions: u64,
    pub reached: u64,
    pub not_reached: Vec<(String, u32)>,
    pub ended_by: String,
    /// functions the walk names itself, `NAME_XXXXXXXX` (an IVOR stub, a second core's start), from its roots and
    /// entries: the ELF may have no symbol for them
    pub named: Vec<(String, u32)>,
}

/// `IVOR4_00811ab0` -> 0x00811AB0
fn named_addr(t: &str) -> Option<u32> {
    let (_, h) = t.rsplit_once('_')?;
    (h.len() == 8 && h.bytes().all(|c| c.is_ascii_hexdigit())).then(|| u32::from_str_radix(h, 16).ok()).flatten()
}

/// Every `NAME_XXXXXXXX` word in a string
fn named_in(s: &str, out: &mut Vec<(String, u32)>) {
    for t in s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        if let Some(a) = named_addr(t) {
            out.push((t.to_string(), a));
        }
    }
}

/// `funcs` with the walk's own names added where the ELF has no function at that address; an added one runs to
/// the next function (at most 4 KB)
pub fn with_walk_names(funcs: &[Func], w: &Walk) -> Vec<Func> {
    let mut v = funcs.to_vec();
    let have: BTreeSet<u32> = funcs.iter().map(|f| f.addr).collect();
    let mut add: Vec<Func> = w.named.iter().chain(&w.not_reached).filter(|(_, a)| !have.contains(a)).map(|(n, a)| Func { name: n.clone(), addr: *a, size: 0 }).collect();
    add.sort_by_key(|f| f.addr);
    add.dedup_by_key(|f| f.addr);
    v.extend(add);
    v.sort_by_key(|f| f.addr);
    for i in 0..v.len() {
        if v[i].size == 0 {
            v[i].size = v.get(i + 1).map(|n| n.addr.saturating_sub(v[i].addr)).unwrap_or(0x1000).clamp(2, 0x1000);
        } else if let Some(n) = v.get(i + 1) {
            // an ELF function that a walk-named one starts inside of ends there
            if n.addr > v[i].addr && n.addr < v[i].addr.wrapping_add(v[i].size) && !have.contains(&n.addr) {
                v[i].size = n.addr - v[i].addr;
            }
        }
    }
    v
}

pub fn walk_from_json(v: &Value) -> Result<Walk, String> {
    let c = v.get("coverage").ok_or("no `coverage` in the walk's JSON (dulsec check IMAGE.elf --board .. --json)")?;
    let nr = c["functions_not_reached"].as_array().ok_or("no coverage.functions_not_reached")?;
    Ok(Walk {
        functions: v["functions"].as_u64().unwrap_or(0),
        reached: v["functions_reached"].as_u64().unwrap_or(0),
        not_reached: nr.iter().map(|x| (x["name"].as_str().unwrap_or("?").to_string(), x["address"].as_u64().unwrap_or(0) as u32)).collect(),
        ended_by: c["walk_ended_by"].as_str().unwrap_or("").to_string(),
        named: {
            let mut n = vec![];
            named_in(c["vle_roots"].as_str().unwrap_or(""), &mut n);
            for e in c["entries"].as_array().into_iter().flatten() {
                named_in(e["entry"].as_str().unwrap_or(""), &mut n);
            }
            n
        },
    })
}

/// The comparison: `seen[cpu]` is target -> reads it was in; `stepped` the start-up PCs from a trace (Core0)
pub fn compare(funcs: &[Func], walk: Option<&Walk>, seen: &[BTreeMap<u32, usize>; 2], stepped: &BTreeSet<u32>) -> (Vec<String>, Value) {
    let mut lines = vec![];
    let mut ran: BTreeMap<String, (u32, [usize; 2], bool)> = BTreeMap::new();
    let mut outside: BTreeMap<u32, [usize; 2]> = BTreeMap::new();
    for (cpu, m) in seen.iter().enumerate() {
        for (&a, &c) in m {
            match func_of(funcs, a) {
                Some(f) => ran.entry(f.name.clone()).or_insert((f.addr, [0, 0], false)).1[cpu] += c,
                None => outside.entry(a).or_insert([0, 0])[cpu] += c,
            }
        }
    }
    for &a in stepped {
        match func_of(funcs, a) {
            Some(f) => ran.entry(f.name.clone()).or_insert((f.addr, [0, 0], false)).2 = true,
            None => {
                outside.entry(a).or_insert([0, 0]);
            }
        }
    }
    let unreach: BTreeMap<&str, u32> = walk.map(|w| w.not_reached.iter().map(|(n, a)| (n.as_str(), *a)).collect()).unwrap_or_default();
    let targets: usize = seen.iter().map(|m| m.len()).sum();
    lines.push(format!(
        "{} distinct targets ({} Core0, {} Core1){}, in {} of the ELF's {} functions; {} outside every function",
        targets,
        seen[0].len(),
        seen[1].len(),
        if stepped.is_empty() { String::new() } else { format!(" and {} stepped start-up PCs", stepped.len()) },
        ran.len(),
        funcs.len(),
        outside.len()
    ));
    let not_run: Vec<&Func> = funcs.iter().filter(|f| !ran.contains_key(&f.name) && !unreach.contains_key(f.name.as_str())).collect();
    let ran_unreach: Vec<(&String, &(u32, [usize; 2], bool))> = ran.iter().filter(|(n, _)| unreach.contains_key(n.as_str())).collect();
    if let Some(w) = walk {
        lines.push(format!(
            "walk: {} of {} functions reached (ended by {}); {} not reached{}",
            w.reached,
            w.functions,
            w.ended_by,
            w.not_reached.len(),
            if w.functions as usize != funcs.len() { format!(" (the walk counts {} functions, the ELF's symbol table {})", w.functions, funcs.len()) } else { String::new() }
        ));
        lines.push(format!("reachable by the walk, never seen to run ({}):", not_run.len()));
        for f in &not_run {
            lines.push(format!("  {:#010x} {}", f.addr, f.name));
        }
        lines.push(format!("ran, but the walk says it can't be reached ({}):", ran_unreach.len() + outside.len()));
        for (n, (a, c, s)) in &ran_unreach {
            lines.push(format!("  {a:#010x} {n}: Core0 {} reads, Core1 {}{}", c[0], c[1], if *s { ", stepped" } else { "" }));
        }
        for (a, c) in &outside {
            lines.push(format!("  {a:#010x} (in no function of the ELF): Core0 {} reads, Core1 {}", c[0], c[1]));
        }
    }
    lines.push("ran:".into());
    let mut rv: Vec<_> = ran.iter().collect();
    rv.sort_by_key(|(_, (a, _, _))| *a);
    for (n, (a, c, s)) in &rv {
        lines.push(format!("  {a:#010x} {n}: Core0 {}, Core1 {}{}", c[0], c[1], if *s { ", stepped" } else { "" }));
    }
    let v = json!({
        "targets": seen.iter().map(|m| m.iter().map(|(a, c)| json!({"target": format!("{a:#010x}"), "reads": c, "function": func_of(funcs, *a).map(|f| f.name.clone())})).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "stepped": stepped.len(),
        "functions": funcs.len(),
        "ran": rv.iter().map(|(n, (a, c, s))| json!({"name": n, "addr": format!("{a:#010x}"), "core0_reads": c[0], "core1_reads": c[1], "stepped": s})).collect::<Vec<_>>(),
        "outside": outside.iter().map(|(a, c)| json!({"target": format!("{a:#010x}"), "core0_reads": c[0], "core1_reads": c[1]})).collect::<Vec<_>>(),
        "walk": walk.map(|w| json!({"functions": w.functions, "reached": w.reached, "ended_by": w.ended_by,
            "not_reached": w.not_reached.iter().map(|(n, a)| json!({"name": n, "addr": format!("{a:#010x}")})).collect::<Vec<_>>()})),
        "reachable_not_run": walk.map(|_| not_run.iter().map(|f| json!({"name": f.name, "addr": format!("{:#010x}", f.addr)})).collect::<Vec<_>>()),
        "ran_unreachable": walk.map(|_| ran_unreach.iter().map(|(n, (a, c, _))| json!({"name": n, "addr": format!("{a:#010x}"), "core0_reads": c[0], "core1_reads": c[1]})).collect::<Vec<_>>()),
    });
    (lines, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(n: &str, a: u32, s: u32) -> Func {
        Func { name: n.into(), addr: a, size: s }
    }

    #[test]
    fn an_elf_symtab() {
        // a minimal ELF: null, .symtab (3 symbols), .strtab
        let strtab = b"\0main\0core1\0COUNT\0";
        let mut sym = vec![0u8; 16];
        for (name, value, size, info) in [(1u32, 0x4000_0300u32, 0x40u32, 0x12u8), (6, 0x4000_0340, 0, 0x12), (12, 0x4004_0000, 4, 0x11)] {
            sym.extend_from_slice(&name.to_be_bytes());
            sym.extend_from_slice(&value.to_be_bytes());
            sym.extend_from_slice(&size.to_be_bytes());
            sym.extend_from_slice(&[info, 0, 0, 1]);
        }
        let mut e = vec![0x7F, b'E', b'L', b'F', 1, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        e.resize(52, 0);
        let symoff = 52;
        let stroff = symoff + sym.len();
        let shoff = (stroff + strtab.len() + 3) & !3;
        e[32..36].copy_from_slice(&(shoff as u32).to_be_bytes());
        e[46..48].copy_from_slice(&40u16.to_be_bytes());
        e[48..50].copy_from_slice(&3u16.to_be_bytes());
        e.extend_from_slice(&sym);
        e.extend_from_slice(strtab);
        e.resize(shoff, 0);
        e.extend_from_slice(&[0; 40]);
        for (ty, off, size, link, ent) in [(2u32, symoff as u32, sym.len() as u32, 2u32, 16u32), (3, stroff as u32, strtab.len() as u32, 0, 0)] {
            for w in [0, ty, 0, 0, off, size, link, 0, 4, ent] {
                e.extend_from_slice(&w.to_be_bytes());
            }
        }
        let v = elf_funcs(&e).unwrap();
        assert_eq!(v, vec![f("main", 0x4000_0300, 0x40), f("core1", 0x4000_0340, 4)]);
        assert_eq!(func_of(&v, 0x4000_033E).unwrap().name, "main");
        assert!(func_of(&v, 0x4000_0344).is_none());
    }

    #[test]
    fn the_two_lists() {
        let funcs = vec![f("__reset", 0x100, 0x40), f("main", 0x140, 0x40), f("core1", 0x180, 0x40), f("__fault", 0x1C0, 0x20), f("init", 0x1E0, 0x10)];
        let walk = Walk { functions: 5, reached: 4, not_reached: vec![("__fault".into(), 0x1C0)], ended_by: "exhaustion".into(), named: vec![] };
        let mut seen: [BTreeMap<u32, usize>; 2] = Default::default();
        seen[0].insert(0x150, 900);
        seen[0].insert(0x1C4, 2);
        seen[0].insert(0x900, 1);
        seen[1].insert(0x190, 800);
        let stepped: BTreeSet<u32> = [0x100, 0x104].into();
        let (l, v) = compare(&funcs, Some(&walk), &seen, &stepped);
        assert_eq!(v["reachable_not_run"], json!([{"name": "init", "addr": "0x000001e0"}]));
        assert_eq!(v["ran_unreachable"][0]["name"], "__fault");
        assert_eq!(v["outside"][0]["target"], "0x00000900");
        assert!(l.iter().any(|x| x == "  0x000001c0 __fault: Core0 2 reads, Core1 0"), "{l:?}");
        assert!(l.iter().any(|x| x == "  0x00000900 (in no function of the ELF): Core0 1 reads, Core1 0"), "{l:?}");
        assert!(l.iter().any(|x| x == "  0x00000100 __reset: Core0 0, Core1 0, stepped"), "{l:?}");
    }

    #[test]
    fn the_walks_own_names() {
        let v = json!({"functions": 4, "functions_reached": 3, "coverage": {"functions_not_reached": [{"name": "__fault", "address": 0x200}],
            "walk_ended_by": "exhaustion", "vle_roots": "IVOR0 __dulse_ivpr, IVOR1 IVOR1_00001010, IVOR2 IVOR2_00001020; second core started at core1_00001140 (VLE)",
            "entries": [{"entry": "second core core1_00001140"}]}});
        let w = walk_from_json(&v).unwrap();
        let elf = vec![f("__dulse_ivpr", 0x1000, 0), f("main", 0x100, 0x40)];
        let mut elf = elf;
        elf.sort_by_key(|f| f.addr);
        elf[1].size = 0x200;
        let all = with_walk_names(&elf, &w);
        let names: Vec<_> = all.iter().map(|f| (f.name.as_str(), f.addr, f.size)).collect();
        assert_eq!(names, vec![("main", 0x100, 0x40), ("__fault", 0x200, 0xE00), ("__dulse_ivpr", 0x1000, 0x10), ("IVOR1_00001010", 0x1010, 0x10), ("IVOR2_00001020", 0x1020, 0x120), ("core1_00001140", 0x1140, 0x1000)]);
    }
}
