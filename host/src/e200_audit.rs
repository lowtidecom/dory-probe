//! `e200 audit` (G8473): a running image's peripheral configuration, read over Nexus with nothing halted, judged
//! against dulse's model of the part. Dory carries no model of its own (`dory check` stays model-free): the model is
//! a dulse checkout's files, named on the command line, as `safety --ncf-table` takes M's ledger.
//!
//! What's read: dulse's SVD (hw/svd/nxp/MPC5777C.svd: addresses, sizes, fields, resets) and the protocols files the
//! part's protocols file lists (hw/mpc5777c.protocols.toml: `[field_constraints]`, `[read_effects]`,
//! `[hardware_set]`, `[access]`, the w1c `access_files`, absent registers and the SIU halt gates in `[peripherals]`).
//!
//! What a snapshot can judge. Most field rules are about the order of stores (`after_write`, `after_read`,
//! `armed_by`) or the state just before one (a plain `requires`): a snapshot can't see either, so those are counted
//! and left. The ones it can judge are about the value a field holds:
//! - `never` with `when_value`: the field must not hold that value;
//! - `only`: the field holds one of these (a field still at its reset value is let off: `only` limits stores);
//! - `as_stored` with `requires` (and `when_value`, `unless`): the condition holds as the registers stand.
//!
//! A field the hardware sets, a w1c flag, a write-only field or a register with a read effect doesn't hold what
//! software stored, so a rule on one isn't judged either. A register with a read effect, or in a word with one, is
//! never read. Blocks halted through SIU_HLT0/1/2 aren't read (their accesses aren't served).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct Field {
    pub lsb: u32,
    pub width: u32,
    pub access: String,
}

#[derive(Debug, Clone)]
pub struct Reg {
    pub addr: u32,
    /// bits
    pub size: u32,
    pub reset: u32,
    pub access: String,
    pub fields: BTreeMap<String, Field>,
}

#[derive(Debug, Clone, Default)]
pub struct Rule {
    /// PERIPH.REG.FIELD
    pub key: String,
    pub when_value: Option<u64>,
    pub requires: Option<String>,
    pub unless: Option<String>,
    pub as_stored: bool,
    pub never: bool,
    pub only: Option<Vec<u64>>,
    /// after_write, after_read or armed_by: about the order of stores
    pub ordered: bool,
    pub hardware: bool,
    pub key_reg: bool,
    pub warning: bool,
    pub fix: String,
    pub cite: String,
    pub file: String,
}

#[derive(Debug, Default)]
pub struct Model {
    /// PERIPH.REG
    pub regs: HashMap<String, Reg>,
    pub rules: Vec<Rule>,
    /// PERIPH.REG with a read side effect
    pub read_effects: BTreeSet<String>,
    /// PERIPH.REG.FIELD the hardware sets, w1c, or write-only
    pub not_stored: BTreeSet<String>,
    pub absent: BTreeSet<String>,
    /// PERIPH -> the SIU field whose 1 halts it (SIU.HLT1.X)
    pub halt_gate: BTreeMap<String, String>,
    /// the blocks in `halt_gate` only because an SIU_HLTn field has the block's name, the model giving them no gate
    /// (G9218: SV43 read CSE and EBI with SIU_HLT1's CSE and EBI set; H's P403 saw such a read machine-check, G8530)
    pub name_gates: BTreeSet<String>,
    /// the blocks in `halt_gate` from [`RM_CLOCK_GATES`]: no SIU_HLTn field of their own, and no gate in the model
    pub rm_gates: BTreeSet<String>,
    /// blocks taken out of the model because Dory never touches them on this part ([`NEVER_5777C`]), with why
    pub never: BTreeMap<String, String>,
    /// PERIPH.REG Dory doesn't read on this part, with why: FlexCAN RXFIR on the MPC5777C (G9831). [`Model::words_for`]
    /// refuses them, as it does a register with a read effect
    pub no_read: BTreeMap<String, String>,
}

/// Blocks Dory never reads or writes on the MPC5777C, whatever the model lists (G4): taken out of the model at load,
/// so `intc`, `periph` and `audit` leave them out by name. The Once layer refuses the CSE slot too (G9564)
pub const NEVER_5777C: &[(&str, &str)] = &[
    ("CSE", "the crypto engine, G4: never read or written (G9564)"),
    ("TDM", "the tamper detection module, G4: never read or written (G9840)"),
];

/// Single registers Dory never reads on the MPC5777C (G4), taken out of the model at load as [`NEVER_5777C`]'s blocks
/// are, the rest of their block kept: `periph`, `audit` and the survey leave them out by name, and the Once layer
/// refuses the address too (`e200::G4_NEVER_5777C`)
pub const NEVER_REGS_5777C: &[(&str, &str)] = &[("SSCM.LCSTAT", "the life cycle, G4: never read (G9840)")];

/// Blocks with no SIU_HLTn field of their own that run on another block's clock, so that block's bit halts them too:
/// (block, gate, where the RM says so). Used only where the model gives the block no gate (G9537)
pub const RM_CLOCK_GATES: &[(&str, &str, &str)] = &[
    // a core load from REACM2 under the eTPU_C halt machine-checks (G7605); over Nexus it bus-errors (NB52b)
    ("REACM2", "SIU.HLT1.ETPUC", "MPC5777CRM Rev. 8 §38.1: REACM2 runs on the eTPU clock"),
];

fn tag<'a>(line: &'a str, t: &str) -> Option<&'a str> {
    let l = line.trim();
    let open = format!("<{t}>");
    let close = format!("</{t}>");
    l.strip_prefix(&open)?.strip_suffix(&close)
}

fn num(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(&h.replace('_', ""), 16).ok()
    } else if let Some(b) = s.strip_prefix("0b") {
        u64::from_str_radix(b, 2).ok()
    } else {
        s.parse().ok()
    }
}

/// dulse's SVD: one tag a line, as scripts/ingest/build_nxp_svd_tables.py writes it (no derivedFrom, no dim)
pub fn parse_svd(text: &str) -> HashMap<String, Reg> {
    let mut out = HashMap::new();
    let (mut periph, mut base) = (String::new(), 0u32);
    let mut reg: Option<(String, Reg)> = None;
    let mut field: Option<(String, Field)> = None;
    let mut depth = 0; // 1 peripheral, 2 register, 3 field
    for line in text.lines() {
        let l = line.trim();
        match l {
            "<peripheral>" => depth = 1,
            "<register>" => {
                depth = 2;
                reg = Some((String::new(), Reg { addr: 0, size: 32, reset: 0, access: String::new(), fields: BTreeMap::new() }));
            }
            "<field>" => {
                depth = 3;
                field = Some((String::new(), Field { lsb: 0, width: 1, access: String::new() }));
            }
            "</field>" => {
                if let (Some((n, f)), Some((_, r))) = (field.take(), reg.as_mut()) {
                    r.fields.insert(n, f);
                }
                depth = 2;
            }
            "</register>" => {
                if let Some((n, mut r)) = reg.take() {
                    r.addr = base.wrapping_add(r.addr);
                    out.insert(format!("{periph}.{n}"), r);
                }
                depth = 1;
            }
            "</peripheral>" => depth = 0,
            _ => {
                let v = |t: &str| tag(l, t);
                match depth {
                    1 => {
                        if let Some(n) = v("name") {
                            periph = n.to_string();
                        } else if let Some(b) = v("baseAddress") {
                            base = num(b).unwrap_or(0) as u32;
                        }
                    }
                    2 => {
                        if let Some((n, r)) = reg.as_mut() {
                            if let Some(x) = v("name") {
                                *n = x.to_string();
                            } else if let Some(x) = v("addressOffset") {
                                r.addr = num(x).unwrap_or(0) as u32;
                            } else if let Some(x) = v("size") {
                                r.size = num(x).unwrap_or(32) as u32;
                            } else if let Some(x) = v("resetValue") {
                                r.reset = num(x).unwrap_or(0) as u32;
                            } else if let Some(x) = v("access") {
                                r.access = x.to_string();
                            }
                        }
                    }
                    3 => {
                        if let Some((n, f)) = field.as_mut() {
                            if let Some(x) = v("name") {
                                *n = x.to_string();
                            } else if let Some(x) = v("bitOffset") {
                                f.lsb = num(x).unwrap_or(0) as u32;
                            } else if let Some(x) = v("bitWidth") {
                                f.width = num(x).unwrap_or(1) as u32;
                            } else if let Some(x) = v("access") {
                                f.access = x.to_string();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

fn s(v: &toml::Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_default()
}

fn rule_from(key: &str, t: &toml::value::Table, file: &str) -> Rule {
    let int = |k: &str| t.get(k).and_then(|v| v.as_integer()).map(|x| x as u64);
    let b = |k: &str| t.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    Rule {
        key: key.to_string(),
        when_value: int("when_value"),
        requires: t.get("requires").map(s),
        unless: t.get("unless").map(s),
        as_stored: b("as_stored"),
        never: b("never"),
        only: t.get("only").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_integer().map(|i| i as u64)).collect()),
        ordered: t.contains_key("after_write") || t.contains_key("after_read") || t.contains_key("armed_by"),
        hardware: t.get("enforcement").and_then(|v| v.as_str()) == Some("hardware"),
        key_reg: b("key"),
        warning: t.get("severity").and_then(|v| v.as_str()) == Some("warning") || b("warn_only"),
        fix: t.get("fix").map(s).unwrap_or_default(),
        cite: t.get("cite").map(s).unwrap_or_default(),
        file: file.to_string(),
    }
}

/// The model from a dulse `hw` directory: `part` names hw/PART.protocols.toml and hw/svd/*/PART-in-capitals.svd
pub fn load(hw: &Path, part: &str) -> Result<Model, String> {
    let rd = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let proto_path = hw.join(format!("{part}.protocols.toml"));
    let proto: toml::Table = rd(&proto_path)?.parse().map_err(|e| format!("{}: {e}", proto_path.display()))?;
    let device = proto.get("device").and_then(|v| v.as_str()).unwrap_or(part).to_string();
    let svd = ["nxp", "st", "microchip"].iter().map(|v| hw.join("svd").join(v).join(format!("{device}.svd"))).find(|p| p.is_file()).ok_or_else(|| format!("no hw/svd/*/{device}.svd under {}", hw.display()))?;
    let mut m = Model { regs: parse_svd(&rd(&svd)?), ..Default::default() };
    if m.regs.is_empty() {
        return Err(format!("{}: no registers read", svd.display()));
    }
    let list = |k: &str| proto.get(k).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default();
    for f in list("protocols_files").into_iter().chain(list("access_files")) {
        let p = hw.join(&f);
        let t: toml::Table = rd(&p)?.parse().map_err(|e| format!("{}: {e}", p.display()))?;
        let name = Path::new(&f).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or(f.clone());
        if let Some(fc) = t.get("field_constraints").and_then(|v| v.as_table()) {
            for (k, v) in fc {
                match v {
                    toml::Value::Table(r) => m.rules.push(rule_from(k, r, &name)),
                    toml::Value::Array(a) => m.rules.extend(a.iter().filter_map(|x| x.as_table()).map(|r| rule_from(k, r, &name))),
                    _ => {}
                }
            }
        }
        if let Some(x) = t.get("read_effects").and_then(|v| v.as_table()) {
            m.read_effects.extend(x.keys().cloned());
        }
        if let Some(x) = t.get("hardware_set").and_then(|v| v.as_table()) {
            m.not_stored.extend(x.keys().cloned());
        }
        if let Some(x) = t.get("access").and_then(|v| v.as_table()) {
            for (k, v) in x {
                let a = s(v).to_ascii_uppercase();
                if a == "W" || a == "W1C" {
                    m.not_stored.insert(k.clone());
                }
            }
        }
        if let Some(x) = t.get("registers").and_then(|v| v.as_table()) {
            for (k, v) in x {
                if v.get("absent").and_then(|a| a.as_bool()) == Some(true) {
                    m.absent.insert(k.clone());
                }
            }
        }
        if let Some(x) = t.get("peripherals").and_then(|v| v.as_table()) {
            for (p, v) in x {
                let tr = v.get("transitions").and_then(|t| t.as_array()).cloned().unwrap_or_default();
                for t in tr {
                    let to = t.get("to").map(s).unwrap_or_default();
                    let on = t.get("on").map(s).unwrap_or_default();
                    // STCU2's are LockedHalted, Key1Halted and OpenHalted, so its SKC key state lasts through the halt
                    // (M, G9142); a plain "Halted" everywhere else
                    // one field (`write SIU.HLT1.X=1`) or, since M's IGF gates, all of several in one store
                    // (`write SIU.HLT1.ETPUC=1 && SIU.HLT1.EMIOS0=1`, §39.1.4): kept as "A && B", halted when each is 1
                    if to.ends_with("Halted") {
                        if let Some(w) = on.strip_prefix("write ") {
                            let fs: Vec<&str> = w.split("&&").map(str::trim).collect();
                            let gs: Option<Vec<&str>> = fs.iter().map(|f| f.strip_suffix("=1").filter(|g| g.starts_with("SIU."))).collect();
                            if let Some(gs) = gs.filter(|g| !g.is_empty()) {
                                m.halt_gate.insert(p.clone(), gs.join(" && "));
                            }
                        }
                    }
                }
            }
        }
    }
    // the SVD's own access: a write-only field or register holds nothing to read
    for (rn, r) in &m.regs {
        for (fname, f) in &r.fields {
            if f.access == "write-only" || (f.access.is_empty() && r.access == "write-only") {
                m.not_stored.insert(format!("{rn}.{fname}"));
            }
        }
    }
    // the model's other form of a gate: a `requires = "SIU.HLTn.X==0"` on the block's fields (M: CSE, EBI)
    for r in &m.rules {
        if let Some(g) = r.requires.as_deref().and_then(|q| q.strip_suffix("==0")).filter(|g| g.starts_with("SIU.HLT1.") || g.starts_with("SIU.HLT2.")) {
            let b = block_of(&r.key).to_string();
            if b != "SIU" && !m.halt_gate.contains_key(&b) && m.regs.contains_key(&reg_of(g)) {
                m.halt_gate.insert(b, g.to_string());
            }
        }
    }
    // a safety net, not the model: an SIU_HLTn field named as a block is, where the model has no gate for it at all,
    // taken as the gate and labelled so (G9218, the coordinator: a missed halt can machine-check the core, G8530)
    let fields: Vec<String> = ["SIU.HLT1", "SIU.HLT2"].iter().filter_map(|r| m.regs.get(*r).map(|x| x.fields.keys().map(|f| format!("{r}.{f}")).collect::<Vec<_>>())).flatten().collect();
    let blocks: BTreeSet<String> = m.regs.keys().map(|k| block_of(k).to_string()).collect();
    for b in blocks {
        if m.halt_gate.contains_key(&b) {
            continue;
        }
        if let Some(f) = fields.iter().find(|f| f.rsplit('.').next().is_some_and(|n| n.eq_ignore_ascii_case(&b))) {
            // (counted where it decides a read: `name_gates` is what the audit and the survey report)
            m.halt_gate.insert(b.clone(), f.clone());
            m.name_gates.insert(b);
        }
    }
    if device.eq_ignore_ascii_case("MPC5777C") {
        for (b, why) in NEVER_5777C {
            if m.regs.keys().any(|k| block_of(k) == *b) {
                m.regs.retain(|k, _| block_of(k) != *b);
                m.rules.retain(|r| block_of(&r.key) != *b);
                m.halt_gate.remove(*b);
                m.name_gates.remove(*b);
                m.never.insert(b.to_string(), why.to_string());
            }
        }
        for (q, why) in NEVER_REGS_5777C {
            if m.regs.remove(*q).is_some() {
                // a rule on it goes; one whose condition names it can't be judged, so counts as unknown
                m.rules.retain(|r| reg_of(&r.key) != *q);
                m.never.insert(q.to_string(), why.to_string());
            }
        }
        // G9830, G9831: FlexCAN RXFIR (and anything an SVD puts in its RAM window), by address
        for (k, r) in &m.regs {
            if let Some((_, b, w, y)) = crate::e200::flexcan_no_read_5777c(r.addr, r.size.div_ceil(8).max(1) as u64) {
                m.no_read.insert(k.clone(), format!("{b} {w}: {y}"));
            }
        }
    }
    // a block with no SIU_HLTn field of its own is halted by the bit of the block whose clock it runs on (the RM's)
    for (b, g, _) in RM_CLOCK_GATES {
        if !m.halt_gate.contains_key(*b) && m.regs.contains_key(&reg_of(g)) && m.regs.keys().any(|k| block_of(k) == *b) {
            m.halt_gate.insert(b.to_string(), g.to_string());
            m.rm_gates.insert(b.to_string());
        }
    }
    Ok(m)
}

// ---- conditions: "MCR.ISEL==1", "(A || B) && C!=D", names REG.FIELD (the rule's block) or BLOCK.REG.FIELD ----

#[derive(Debug, Clone)]
enum Tok {
    Name(String),
    Num(u64),
    Op(&'static str),
    LParen,
    RParen,
}

fn lex(e: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = e.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '(' {
            out.push(Tok::LParen);
            i += 1;
        } else if ch == ')' {
            out.push(Tok::RParen);
            i += 1;
        } else if let Some(op) = ["&&", "||", "==", "!=", "<=", ">="].iter().find(|op| c[i..].starts_with(&op.chars().collect::<Vec<_>>()[..])) {
            out.push(Tok::Op(op));
            i += 2;
        } else if ch == '<' || ch == '>' {
            out.push(Tok::Op(if ch == '<' { "<" } else { ">" }));
            i += 1;
        } else if ch.is_ascii_digit() {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            out.push(Tok::Num(num(&t).ok_or_else(|| format!("bad number {t}"))?));
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_' || c[i] == '.' || c[i] == ':' || c[i] == '?') {
                i += 1;
            }
            out.push(Tok::Name(c[st..i].iter().collect()));
        } else {
            return Err(format!("unexpected '{ch}' in {e}"));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub enum Expr {
    Or(Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Cmp(&'static str, Val, Val),
}

#[derive(Debug, Clone)]
pub enum Val {
    Field(String),
    Num(u64),
}

struct P {
    t: Vec<Tok>,
    i: usize,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn or(&mut self) -> Result<Expr, String> {
        let mut l = self.and()?;
        while matches!(self.peek(), Some(Tok::Op("||"))) {
            self.i += 1;
            l = Expr::Or(Box::new(l), Box::new(self.and()?));
        }
        Ok(l)
    }
    fn and(&mut self) -> Result<Expr, String> {
        let mut l = self.atom()?;
        while matches!(self.peek(), Some(Tok::Op("&&"))) {
            self.i += 1;
            l = Expr::And(Box::new(l), Box::new(self.atom()?));
        }
        Ok(l)
    }
    fn val(&mut self) -> Result<Val, String> {
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        match t {
            Some(Tok::Name(n)) => Ok(Val::Field(n)),
            Some(Tok::Num(v)) => Ok(Val::Num(v)),
            x => Err(format!("expected a field or a number, found {x:?}")),
        }
    }
    fn atom(&mut self) -> Result<Expr, String> {
        if matches!(self.peek(), Some(Tok::LParen)) {
            self.i += 1;
            let e = self.or()?;
            if !matches!(self.peek(), Some(Tok::RParen)) {
                return Err("missing )".into());
            }
            self.i += 1;
            return Ok(e);
        }
        let l = self.val()?;
        let op = match self.t.get(self.i) {
            Some(Tok::Op(o)) if !matches!(*o, "&&" | "||") => *o,
            x => return Err(format!("expected a comparison, found {x:?}")),
        };
        self.i += 1;
        Ok(Expr::Cmp(op, l, self.val()?))
    }
}

pub fn parse(e: &str) -> Result<Expr, String> {
    let mut p = P { t: lex(e)?, i: 0 };
    let x = p.or()?;
    if p.i != p.t.len() {
        return Err(format!("trailing tokens in {e}"));
    }
    Ok(x)
}

/// A name as BLOCK.REG.FIELD: `stored:` dropped (a snapshot is what's stored), `old.` refused (it needs the value
/// before a store), two parts taken in the rule's own block
pub fn qualify(name: &str, block: &str) -> Result<String, String> {
    let n = name.strip_prefix("stored:").unwrap_or(name);
    if n.starts_with("old.") {
        return Err("needs the value before the store".into());
    }
    match n.split('.').count() {
        2 => Ok(format!("{block}.{n}")),
        3 => Ok(n.to_string()),
        _ => Err(format!("{n}: not REG.FIELD")),
    }
}

pub fn names(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Or(a, b) | Expr::And(a, b) => {
            names(a, out);
            names(b, out);
        }
        Expr::Cmp(_, a, b) => {
            for v in [a, b] {
                if let Val::Field(n) = v {
                    out.push(n.clone());
                }
            }
        }
    }
}

/// None: a value it needs isn't known
pub fn eval(e: &Expr, block: &str, get: &dyn Fn(&str) -> Option<u64>) -> Option<bool> {
    match e {
        Expr::Or(a, b) => match (eval(a, block, get), eval(b, block, get)) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        },
        Expr::And(a, b) => match (eval(a, block, get), eval(b, block, get)) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        },
        Expr::Cmp(op, a, b) => {
            let v = |x: &Val| match x {
                Val::Num(n) => Some(*n),
                Val::Field(n) => qualify(n, block).ok().and_then(|q| get(&q)),
            };
            let (x, y) = (v(a)?, v(b)?);
            Some(match *op {
                "==" => x == y,
                "!=" => x != y,
                "<" => x < y,
                ">" => x > y,
                "<=" => x <= y,
                ">=" => x >= y,
                _ => return None,
            })
        }
    }
}

// ---- triage, reads, judging ----

/// What a rule is to a snapshot
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum Kind {
    /// judged on the snapshot
    Judged,
    /// about the order of stores, or the state just before one
    StoreOrder,
    /// the field doesn't hold what software stored (hardware-set, w1c, write-only, a read effect)
    NotStored,
    /// enforced by the hardware, or a key register
    Hardware,
    /// names a register or field the SVD doesn't have, or a condition this can't read
    Unreadable,
}

pub fn block_of(key: &str) -> &str {
    key.split('.').next().unwrap_or("")
}

pub fn reg_of(q: &str) -> String {
    q.rsplit_once('.').map(|(r, _)| r.to_string()).unwrap_or_default()
}

impl Model {
    pub fn field(&self, q: &str) -> Option<(&Reg, &Field)> {
        let (r, f) = q.rsplit_once('.')?;
        let reg = self.regs.get(r)?;
        Some((reg, reg.fields.get(f)?))
    }

    /// What a snapshot does with `r`, and the BLOCK.REG.FIELD names it reads
    pub fn triage(&self, r: &Rule) -> (Kind, Vec<String>) {
        if r.hardware || r.key_reg {
            return (Kind::Hardware, vec![]);
        }
        if r.ordered || !(r.never || r.only.is_some() || (r.as_stored && r.requires.is_some())) {
            return (Kind::StoreOrder, vec![]);
        }
        if self.not_stored.contains(&r.key) || self.read_effects.contains(&reg_of(&r.key)) {
            return (Kind::NotStored, vec![]);
        }
        let block = block_of(&r.key);
        let mut need = vec![r.key.clone()];
        if r.as_stored {
            for e in [&r.requires, &r.unless].into_iter().flatten() {
                let Ok(x) = parse(e) else { return (Kind::Unreadable, vec![]) };
                let mut n = vec![];
                names(&x, &mut n);
                for name in n {
                    match qualify(&name, block) {
                        // a condition on another register (INTC_PSRn's on its source's enables) held when the
                        // store was made; that register may have changed since, so it isn't one on the snapshot
                        Ok(q) if reg_of(&q) != reg_of(&r.key) => return (Kind::StoreOrder, vec![]),
                        Ok(q) => need.push(q),
                        Err(_) => return (Kind::Unreadable, vec![]),
                    }
                }
            }
        }
        for q in &need {
            if self.field(q).is_none() || self.absent.contains(&reg_of(q)) || self.read_effects.contains(&reg_of(q)) {
                return (Kind::Unreadable, vec![]);
            }
        }
        (Kind::Judged, need)
    }

    /// The 32-bit words to read for these registers, leaving out any word that holds a register with a read effect
    pub fn words_for(&self, regs: &BTreeSet<String>) -> (BTreeSet<u32>, BTreeSet<String>) {
        let effect_words: BTreeSet<u32> = self.read_effects.iter().filter_map(|r| self.regs.get(r)).flat_map(|r| {
            let a = r.addr & !3;
            let b = (r.addr + r.size.div_ceil(8).max(1) - 1) & !3;
            (a..=b).step_by(4)
        }).collect();
        let (mut words, mut refused) = (BTreeSet::new(), BTreeSet::new());
        for name in regs {
            let Some(r) = self.regs.get(name) else { continue };
            let ws: Vec<u32> = ((r.addr & !3)..=((r.addr + r.size.div_ceil(8).max(1) - 1) & !3)).step_by(4).collect();
            if ws.iter().any(|w| effect_words.contains(w)) || self.no_read.contains_key(name) {
                refused.insert(name.clone());
            } else {
                words.extend(ws);
            }
        }
        (words, refused)
    }

    /// G9848: registers [`Model::words_for`] refuses only for sharing a word with a read-effect register (ESCI_x.CR2
    /// beside SDR), whose own bytes don't touch one: an 8- or 16-bit register, aligned, as (address, bytes), for a
    /// Nexus access of just those bytes
    pub fn sub_reads(&self, regs: &BTreeSet<String>) -> BTreeMap<String, (u32, u32)> {
        let effect_bytes: Vec<(u32, u32)> = self.read_effects.iter().filter_map(|r| self.regs.get(r)).map(|r| (r.addr, r.addr + r.size.div_ceil(8).max(1))).collect();
        let (_, refused) = self.words_for(regs);
        refused
            .into_iter()
            .filter(|q| !self.read_effects.contains(q) && !self.no_read.contains_key(q))
            .filter_map(|q| {
                let r = self.regs.get(&q)?;
                let n = r.size.div_ceil(8).max(1);
                let clear = effect_bytes.iter().all(|(lo, hi)| r.addr + n <= *lo || r.addr >= *hi);
                ((n == 1 || n == 2) && r.addr.is_multiple_of(n) && clear).then_some((q, (r.addr, n)))
            })
            .collect()
    }

    /// The registers a halt gate needs read (one, or one per field of an `A && B` gate)
    pub fn gate_regs(&self, gate: &str) -> Vec<String> {
        gate.split("&&").map(|f| reg_of(f.trim())).collect()
    }

    /// Whether a halt gate is closed (the block halted): every field of it reads 1
    pub fn gate_closed(&self, gate: &str, words: &BTreeMap<u32, u32>) -> bool {
        gate.split("&&").all(|f| self.field_value(f.trim(), words) == Some(1))
    }

    /// A register's value from big-endian words (the e200's): an 8- or 16-bit register is its bytes of the word
    pub fn reg_value(&self, name: &str, words: &BTreeMap<u32, u32>) -> Option<u64> {
        let r = self.regs.get(name)?;
        let bytes = r.size.div_ceil(8).max(1);
        let mut v = 0u64;
        for k in 0..bytes {
            let a = r.addr + k;
            let w = words.get(&(a & !3))?;
            let b = (w >> (8 * (3 - (a & 3)))) & 0xFF;
            v = v << 8 | b as u64;
        }
        Some(v)
    }

    pub fn field_value(&self, q: &str, words: &BTreeMap<u32, u32>) -> Option<u64> {
        let (r, f) = self.field(q)?;
        let _ = r;
        let v = self.reg_value(&reg_of(q), words)?;
        let mask = if f.width >= 64 { u64::MAX } else { (1u64 << f.width) - 1 };
        Some((v >> f.lsb) & mask)
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Finding {
    pub rule: String,
    pub value: u64,
    pub what: String,
    pub warning: bool,
    pub fix: String,
    pub cite: String,
    pub file: String,
    /// the value is the field's reset value in the SVD: nothing this can see stored it
    pub at_reset: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Report {
    pub rules: usize,
    pub by_kind: BTreeMap<String, usize>,
    pub judged: usize,
    pub passed: usize,
    /// judged rules a value of which couldn't be read (a halted block, a bus error)
    pub unknown: usize,
    /// `only` rules let off as the field is at its reset value
    pub at_reset: usize,
    pub findings: Vec<Finding>,
    pub words_read: usize,
    pub words_failed: usize,
    pub halted_blocks: Vec<String>,
    /// block -> words of it that bus-errored (a gate this doesn't know, a module off)
    pub failed_blocks: BTreeMap<String, usize>,
    pub refused_registers: Vec<String>,
}

impl Model {
    /// The blocks with a register in the word at `w`
    pub fn blocks_at(&self, w: u32) -> BTreeSet<String> {
        self.regs.iter().filter(|(_, r)| r.addr & !3 == w).map(|(q, _)| block_of(q).to_string()).collect()
    }
}

/// The rules of the blocks `want` (all when empty) to judge, and the registers they read
pub fn plan(m: &Model, want: &[String]) -> (Vec<(usize, Vec<String>)>, BTreeMap<String, usize>) {
    let mut kinds = BTreeMap::new();
    let mut judged = vec![];
    // fields every value of which an unconditional `never` names (an input-only pad's GPDO, 0 and 1 both): the rule is
    // against any store, so a snapshot fails it whatever it reads (AU25: GPDO440-491 on every image)
    let mut nevers: BTreeMap<&str, BTreeSet<u64>> = BTreeMap::new();
    for r in &m.rules {
        if let (true, Some(v), None, None) = (r.never, r.when_value, &r.requires, &r.unless) {
            nevers.entry(r.key.as_str()).or_default().insert(v);
        }
    }
    let any_store = |r: &Rule| {
        r.never && m.field(&r.key).is_some_and(|(_, f)| f.width <= 8 && nevers.get(r.key.as_str()).is_some_and(|s| s.len() as u64 == 1u64 << f.width))
    };
    for (i, r) in m.rules.iter().enumerate() {
        if !want.is_empty() && !want.iter().any(|w| block_of(&r.key).eq_ignore_ascii_case(w)) {
            continue;
        }
        let (k, need) = if any_store(r) { (Kind::StoreOrder, vec![]) } else { m.triage(r) };
        *kinds.entry(format!("{k:?}")).or_insert(0) += 1;
        if k == Kind::Judged {
            judged.push((i, need));
        }
    }
    (judged, kinds)
}

/// Judge the planned rules against the words read. `halted`: blocks not read
pub fn judge(m: &Model, judged: &[(usize, Vec<String>)], words: &BTreeMap<u32, u32>, halted: &BTreeSet<String>, rep: &mut Report) {
    for (i, need) in judged {
        let r = &m.rules[*i];
        if need.iter().any(|q| halted.contains(block_of(q))) {
            rep.unknown += 1;
            continue;
        }
        let get = |q: &str| m.field_value(q, words);
        let Some(v) = get(&r.key) else {
            rep.unknown += 1;
            continue;
        };
        let block = block_of(&r.key);
        let reset = m.field(&r.key).and_then(|(reg, f)| {
            let mask = if f.width >= 64 { u64::MAX } else { (1u64 << f.width) - 1 };
            (reg.size <= 32).then(|| ((reg.reset as u64) >> f.lsb) & mask)
        });
        let at_reset = reset == Some(v);
        let mut find = |what: String| {
            if at_reset {
                rep.at_reset += 1;
            }
            rep.findings.push(Finding { rule: r.key.clone(), value: v, what, warning: r.warning, fix: r.fix.clone(), cite: r.cite.clone(), file: r.file.clone(), at_reset })
        };
        if r.never {
            if v == r.when_value.unwrap_or(1) {
                find(format!("holds {v}, which the rule says never"));
            } else {
                rep.passed += 1;
            }
            continue;
        }
        if let Some(only) = &r.only {
            if only.contains(&v) {
                rep.passed += 1;
            } else {
                find(format!("holds {v}, not one of {only:?}"));
            }
            continue;
        }
        if r.when_value.is_some_and(|w| w != v) {
            rep.passed += 1;
            continue;
        }
        let parsed = |e: &Option<String>| e.as_deref().map(parse).transpose();
        let (Ok(req), Ok(unl)) = (parsed(&r.requires), parsed(&r.unless)) else {
            rep.unknown += 1;
            continue;
        };
        if let Some(u) = unl {
            match eval(&u, block, &get) {
                Some(true) => {
                    rep.passed += 1;
                    continue;
                }
                None => {
                    rep.unknown += 1;
                    continue;
                }
                Some(false) => {}
            }
        }
        match req.map(|q| eval(&q, block, &get)) {
            Some(Some(true)) | None => rep.passed += 1,
            Some(Some(false)) => find(format!("holds {v}, and as the registers stand this doesn't hold: {}", r.requires.clone().unwrap_or_default())),
            Some(None) => rep.unknown += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVD: &str = "<peripheral>\n<name>CRC</name>\n<baseAddress>0xFFF64000</baseAddress>\n<registers>\n<register>\n<name>CFG1</name>\n<addressOffset>0x0</addressOffset>\n<size>32</size>\n<access>read-write</access>\n<resetValue>0x00000000</resetValue>\n<fields>\n<field>\n<name>POLYG</name>\n<bitOffset>2</bitOffset>\n<bitWidth>2</bitWidth>\n<access>read-write</access>\n</field>\n<field>\n<name>INV</name>\n<bitOffset>5</bitOffset>\n<bitWidth>1</bitWidth>\n</field>\n</fields>\n</register>\n<register>\n<name>ST</name>\n<addressOffset>0x6</addressOffset>\n<size>16</size>\n<fields>\n<field>\n<name>K</name>\n<bitOffset>0</bitOffset>\n<bitWidth>4</bitWidth>\n</field>\n</fields>\n</register>\n</registers>\n</peripheral>\n";

    fn model() -> Model {
        let mut m = Model { regs: parse_svd(SVD), ..Default::default() };
        m.rules.push(Rule { key: "CRC.CFG1.POLYG".into(), when_value: Some(3), never: true, ..Default::default() });
        m.rules.push(Rule { key: "CRC.CFG1.INV".into(), when_value: Some(1), as_stored: true, requires: Some("CFG1.POLYG!=0".into()), ..Default::default() });
        // as stored, but on another register: held at the store, maybe not since (INTC_PSRn's kind)
        m.rules.push(Rule { key: "CRC.CFG1.INV".into(), when_value: Some(1), as_stored: true, requires: Some("ST.K==2".into()), ..Default::default() });
        m.rules.push(Rule { key: "CRC.ST.K".into(), only: Some(vec![1, 2]), ..Default::default() });
        m.rules.push(Rule { key: "CRC.CFG1.INV".into(), requires: Some("CFG1.POLYG==1".into()), ..Default::default() });
        m.rules.push(Rule { key: "CRC.CFG1.INV".into(), as_stored: true, requires: Some("old.CFG1.INV==0".into()), ..Default::default() });
        m
    }

    /// AU25: a field every value of which is `never` (an input-only pad's GPDO) is a rule against any store, not
    /// judged on a snapshot. Control: never on one of INV's two values stays judged.
    #[test]
    fn never_every_value_is_about_stores() {
        let mut m = model();
        let (_, before) = plan(&m, &[]);
        for v in [0, 1] {
            m.rules.push(Rule { key: "CRC.CFG1.INV".into(), when_value: Some(v), never: true, warning: true, ..Default::default() });
        }
        let (_, after) = plan(&m, &[]);
        assert_eq!(after.get("Judged"), before.get("Judged"), "{after:?}");
        assert_eq!(after.get("StoreOrder").copied(), before.get("StoreOrder").map(|n| n + 2));
        m.rules.pop();
        let (_, one) = plan(&m, &[]);
        assert_eq!(one.get("Judged").copied(), before.get("Judged").map(|n| n + 1));
    }

    #[test]
    fn the_svd_and_a_big_endian_halfword() {
        let m = model();
        assert_eq!(m.regs["CRC.CFG1"].addr, 0xFFF6_4000);
        assert_eq!(m.regs["CRC.ST"].size, 16);
        let w: BTreeMap<u32, u32> = [(0xFFF6_4000, 0x2C), (0xFFF6_4004, 0x0000_0005)].into();
        assert_eq!(m.field_value("CRC.CFG1.POLYG", &w), Some(3));
        assert_eq!(m.field_value("CRC.CFG1.INV", &w), Some(1));
        assert_eq!(m.field_value("CRC.ST.K", &w), Some(5), "offset 6 is the word's low half");
    }

    /// G9831: a register in `no_read` is refused as one with a read effect is
    #[test]
    fn words_for_refuses_no_read() {
        let mut m = model();
        m.no_read.insert("CRC.ST".into(), "test".into());
        let (words, refused) = m.words_for(&BTreeSet::from(["CRC.CFG1".to_string(), "CRC.ST".to_string()]));
        assert_eq!(refused, BTreeSet::from(["CRC.ST".to_string()]));
        assert_eq!(words, BTreeSet::from([0xFFF6_4000]));
    }

    #[test]
    fn triage_and_judging() {
        let m = model();
        let (j, kinds) = plan(&m, &[]);
        assert_eq!(kinds.get("Judged"), Some(&3));
        assert_eq!(kinds.get("StoreOrder"), Some(&2), "a plain requires is the state before a store, and so is an as-stored one on another register");
        assert_eq!(kinds.get("Unreadable"), Some(&1), "old. needs the value before the store");
        // a bad configuration: POLYG 3 (never), INV 1 with POLYG != 0 (fine), K 5 (not 1 or 2, not reset)
        let bad: BTreeMap<u32, u32> = [(0xFFF6_4000, 0x2C), (0xFFF6_4004, 5)].into();
        let mut rep = Report::default();
        judge(&m, &j, &bad, &BTreeSet::new(), &mut rep);
        let rules: Vec<_> = rep.findings.iter().map(|f| f.rule.as_str()).collect();
        assert_eq!(rules, ["CRC.CFG1.POLYG", "CRC.ST.K"], "{rep:?}");
        // all at reset: POLYG 0 passes, INV 0 passes (when_value 1), K 0 is its reset value
        let mut rep = Report::default();
        judge(&m, &j, &[(0xFFF6_4000, 0), (0xFFF6_4004, 0)].into(), &BTreeSet::new(), &mut rep);
        assert!(rep.findings.iter().all(|f| f.at_reset), "{rep:?}");
        assert_eq!((rep.passed, rep.at_reset, rep.findings.len()), (2, 1, 1));
        // INV 1 with POLYG 0 and K 1: the as_stored condition fails
        let mut rep = Report::default();
        judge(&m, &j, &[(0xFFF6_4000, 0x20), (0xFFF6_4004, 1)].into(), &BTreeSet::new(), &mut rep);
        assert_eq!(rep.findings.len(), 1);
        assert_eq!(rep.findings[0].rule, "CRC.CFG1.INV");
        // a halted block: unknown, not passed
        let mut rep = Report::default();
        judge(&m, &j, &bad, &["CRC".to_string()].into(), &mut rep);
        assert_eq!((rep.unknown, rep.findings.len()), (3, 0));
    }

    #[test]
    fn conditions() {
        let get = |q: &str| match q {
            "B.R.A" => Some(1),
            "B.R.C" => Some(4),
            "X.R.D" => Some(2),
            _ => None,
        };
        let t = |e: &str| eval(&parse(e).unwrap(), "B", &get);
        assert_eq!(t("R.A==1 && (R.C<5 || R.Z==0)"), Some(true));
        assert_eq!(t("X.R.D>=3 || R.A!=1"), Some(false));
        assert_eq!(t("R.Z==0 && R.A==0"), Some(false), "false whatever the unknown is");
        assert_eq!(t("R.Z==0 || R.A==0"), None);
        assert_eq!(t("stored:R.C==R.C"), Some(true));
        assert_eq!(t("R.C==0x4"), Some(true));
    }
}

/// G9564: the fake's halt map (scripts/map_5777c_from_svd.py, from dulse's model) and Dory's own gates resolve each
/// block the same way. A toy model is built from the generated table: each `transition` and `requires` gate given
/// as the model gives it, the `name` and `rm` ones not given at all, plus a CSE with a gate of its own. `load` has to
/// find every gate, from the same source, and leave the CSE out
#[cfg(test)]
mod halt_map_agrees {
    use super::*;
    use crate::fake_map_5777c::{HALTS_5777C, HALT_SOURCES_5777C};

    #[test]
    fn load_resolves_every_generated_gate_the_same_way() {
        let siu = 0xC3F9_0000u32;
        // each gate field's word and bit, from the block's own HALTS entry (same order as its gate list)
        let mut fields: BTreeMap<String, (u32, u32)> = BTreeMap::new();
        for (b, gs, _) in HALT_SOURCES_5777C {
            let (_, _, conds, _) = HALTS_5777C.iter().find(|h| h.3 == *b).unwrap_or_else(|| panic!("{b}: in the sources, not the map"));
            assert_eq!(conds.len(), gs.len(), "{b}");
            for (g, (w, m)) in gs.iter().zip(conds.iter()) {
                let old = fields.insert(g.to_string(), (*w, *m));
                assert!(old.is_none() || old == Some((*w, *m)), "{g}: two places");
            }
        }
        fields.entry("SIU.HLT1.CSE".into()).or_insert((0xC3F9_09A4, 1 << 28));
        let reg = |name: &str, off: u32, fs: &[(String, u32)]| {
            let f: String = fs.iter().map(|(n, b)| format!("<field>
<name>{n}</name>
<bitOffset>{b}</bitOffset>
<bitWidth>1</bitWidth>
</field>
")).collect();
            format!("<register>
<name>{name}</name>
<addressOffset>{off:#x}</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
<fields>
{f}</fields>
</register>
")
        };
        let mut svd = String::new();
        let mut siu_regs = String::new();
        for (w, r) in [(0xC3F9_09A4u32, "HLT1"), (0xC3F9_09BC, "HLT2")] {
            let fs: Vec<(String, u32)> = fields.iter().filter(|(_, (a, _))| *a == w).map(|(g, (_, m))| (g.rsplit('.').next().unwrap().to_string(), m.trailing_zeros())).collect();
            siu_regs += &reg(r, w - siu, &fs);
        }
        svd += &format!("<peripheral>
<name>SIU</name>
<baseAddress>{siu:#x}</baseAddress>
<registers>
{siu_regs}</registers>
</peripheral>
");
        let mut blocks: Vec<(&str, u32)> = HALT_SOURCES_5777C.iter().map(|(b, _, _)| (*b, HALTS_5777C.iter().find(|h| h.3 == *b).unwrap().0)).collect();
        blocks.push(("CSE", crate::e200::CSE_5777.0));
        blocks.push(("TDM", 0xFFF1_8000));
        for (b, base) in &blocks {
            svd += &format!("<peripheral>
<name>{b}</name>
<baseAddress>{base:#x}</baseAddress>
<registers>
{}</registers>
</peripheral>
", reg("R", 0, &[("F".into(), 0)]));
        }
        let mut proto = String::from("[field_constraints]
\"CSE.R.F\" = { requires = \"SIU.HLT1.CSE==0\" }
");
        for (b, gs, s) in HALT_SOURCES_5777C {
            match *s {
                "requires" => proto += &format!("\"{b}.R.F\" = {{ requires = \"{}==0\" }}
", gs[0]),
                "transition" | "name" | "rm" => {}
                x => panic!("{b}: source {x}"),
            }
        }
        for (b, gs, s) in HALT_SOURCES_5777C {
            if *s == "transition" {
                proto += &format!("[peripherals.{b}]
transitions = [{{ to = \"Halted\", on = \"write {}\" }}]
", gs.iter().map(|g| format!("{g}=1")).collect::<Vec<_>>().join(" && "));
            }
        }
        let d = std::env::temp_dir().join(format!("dory-g9564-{}", std::process::id()));
        std::fs::create_dir_all(d.join("svd/nxp")).unwrap();
        std::fs::write(d.join("mpc5777c.protocols.toml"), "device = \"MPC5777C\"
protocols_files = [\"m.toml\"]
").unwrap();
        std::fs::write(d.join("m.toml"), proto).unwrap();
        std::fs::write(d.join("svd/nxp/MPC5777C.svd"), svd).unwrap();
        let m = load(&d, "mpc5777c");
        let _ = std::fs::remove_dir_all(&d);
        let m = m.unwrap();
        for (b, gs, s) in HALT_SOURCES_5777C {
            assert_eq!(m.halt_gate.get(*b).map(String::as_str), Some(gs.join(" && ").as_str()), "{b} ({s})");
            assert_eq!(m.name_gates.contains(*b), *s == "name", "{b}: name gate");
            assert_eq!(m.rm_gates.contains(*b), *s == "rm", "{b}: rm gate");
        }
        assert_eq!(m.halt_gate.len(), HALT_SOURCES_5777C.len(), "Dory gates a block the map doesn't");
        // the never-touched blocks: out of Dory's model, and out of the fake's map
        for (b, _) in NEVER_5777C {
            assert!(m.never.contains_key(*b) && !m.regs.keys().any(|k| block_of(k) == *b) && !m.halt_gate.contains_key(*b), "{b}");
            assert!(!HALTS_5777C.iter().any(|h| h.3 == *b), "{b} in the fake's map");
        }
    }
}

#[cfg(test)]
mod real_model {
    /// registers a read changes: never in the read list (a FIFO pop, an interrupt acknowledge, a data register)
    fn pops(r: &str) -> bool {
        let n = r.split('.').nth(1).unwrap_or("");
        ["IACK", "EOIR", "POPR", "RFPR", "SDR", "CDR", "RDR", "RXF", "TIMER"].iter().any(|k| n.starts_with(k))
    }
    /// DULSE_HW=.../dulse/hw cargo test --lib e200_audit::real_model -- --ignored --nocapture
    #[test]
    #[ignore]
    fn esci_cr2_is_read_alone_beside_sdr() {
        let Some(hw) = std::env::var_os("DULSE_HW") else { return };
        let m = super::load(std::path::Path::new(&hw), "mpc5777c").unwrap();
        for e in ["ESCI_A", "ESCI_F"] {
            let regs: std::collections::BTreeSet<String> = m.regs.keys().filter(|q| super::block_of(q) == e).cloned().collect();
            let s = m.sub_reads(&regs);
            assert_eq!(s.keys().cloned().collect::<Vec<_>>(), vec![format!("{e}.CR2")], "{e}");
            assert_eq!(s[&format!("{e}.CR2")].1, 2);
        }
    }

    #[test]
    #[ignore]
    fn loads_dulses_mpc5777c_model() {
        let Some(hw) = std::env::var_os("DULSE_HW") else { return };
        let m = super::load(std::path::Path::new(&hw), "mpc5777c").unwrap();
        let (j, kinds) = super::plan(&m, &[]);
        let regs: std::collections::BTreeSet<String> = j.iter().flat_map(|(_, n)| n.iter().map(|q| super::reg_of(q))).collect();
        let (words, refused) = m.words_for(&regs);
        let mut blocks = std::collections::BTreeMap::new();
        for (i, _) in &j {
            *blocks.entry(super::block_of(&m.rules[*i].key).to_string()).or_insert(0) += 1;
        }
        let popping: Vec<_> = regs.iter().filter(|r| pops(r)).collect();
        assert!(popping.is_empty(), "{popping:?}");
        println!("{} registers, {} rules, {kinds:?}; judged in {} blocks: {blocks:?}; {} registers, {} words, refused {refused:?}; gates {}", m.regs.len(), m.rules.len(), blocks.len(), regs.len(), words.len(), m.halt_gate.len());
        assert!(!j.is_empty());
    }
}
