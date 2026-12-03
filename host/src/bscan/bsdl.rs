//! A BSDL reader for the subset boundary scan needs (IEEE 1149.1 annex B): the entity, its ports
//! and pin map, the instruction register, IDCODE, and the boundary register's cells.
//!
//! It is not a VHDL parser. It strips comments, splits the text into statements at the top-level
//! `;`, joins the `"..." & "..."` string concatenations, and reads the attributes it knows. The
//! rest (TAP_SCAN_*, REGISTER_ACCESS, DESIGN_WARNING, vendor extensions) is skipped.
//!
//! Bit strings: BSDL writes opcodes, the capture pattern and IDCODE most significant bit first,
//! and the LSB is the bit nearest TDO (shifted first). Values here are numbers, so `"00010"` is 2.
//! Cell 0 of the boundary register is the one nearest TDO.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BSDL: {}", self.0)
    }
}

impl std::error::Error for ParseError {}

fn err<T>(s: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError(s.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortDir {
    In,
    Out,
    Inout,
    Buffer,
    Linkage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub name: String,
    pub dir: PortDir,
    /// `bit_vector(a to b)` or `(a downto b)`: the two bounds as written.
    pub vector: Option<(i64, i64)>,
}

/// A boundary cell's function (1149.1 B.10.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellFunction {
    Input,
    Clock,
    Output2,
    Output3,
    Control,
    ControlR,
    Internal,
    Bidir,
    ObserveOnly,
    Other(String),
}

impl CellFunction {
    fn parse(s: &str) -> CellFunction {
        match s.to_ascii_uppercase().as_str() {
            "INPUT" => CellFunction::Input,
            "CLOCK" => CellFunction::Clock,
            "OUTPUT2" => CellFunction::Output2,
            "OUTPUT3" => CellFunction::Output3,
            "CONTROL" => CellFunction::Control,
            "CONTROLR" => CellFunction::ControlR,
            "INTERNAL" => CellFunction::Internal,
            "BIDIR" => CellFunction::Bidir,
            "OBSERVE_ONLY" => CellFunction::ObserveOnly,
            _ => CellFunction::Other(s.to_string()),
        }
    }

    /// The cell captures the pin's level.
    pub fn observes_pin(&self) -> bool {
        matches!(self, CellFunction::Input | CellFunction::Clock | CellFunction::Bidir | CellFunction::ObserveOnly)
    }

    /// The cell's update latch can drive the pin.
    pub fn drives_pin(&self) -> bool {
        matches!(self, CellFunction::Output2 | CellFunction::Output3 | CellFunction::Bidir)
    }

    pub fn is_control(&self) -> bool {
        matches!(self, CellFunction::Control | CellFunction::ControlR)
    }
}

/// What a disabled output does (the `rslt` field).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disabled {
    Z,
    Weak0,
    Weak1,
    Pull0,
    Pull1,
    Keeper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlRef {
    /// The control cell's number.
    pub cell: usize,
    /// The value that turns the output off.
    pub disable: bool,
    pub result: Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub num: usize,
    /// BC_1, BC_4, BC_7, ...
    pub kind: String,
    /// None for `*` (control and internal cells).
    pub port: Option<String>,
    pub function: CellFunction,
    /// None for X.
    pub safe: Option<bool>,
    pub control: Option<ControlRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub name: String,
    /// One or more opcodes (BSDL allows several per instruction).
    pub opcodes: Vec<u64>,
}

/// A bit pattern with don't-cares, MSB first as BSDL writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pattern {
    pub bits: usize,
    pub value: u64,
    /// 1 where the bit is not X.
    pub mask: u64,
}

impl Pattern {
    fn parse(s: &str) -> Result<Pattern, ParseError> {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        if s.is_empty() || s.len() > 64 {
            return err(format!("bit pattern {s:?}"));
        }
        let (mut value, mut mask) = (0u64, 0u64);
        for c in s.chars() {
            value <<= 1;
            mask <<= 1;
            match c {
                '0' => mask |= 1,
                '1' => {
                    value |= 1;
                    mask |= 1
                }
                'X' | 'x' => {}
                _ => return err(format!("bit pattern {s:?}")),
            }
        }
        Ok(Pattern { bits: s.len(), value, mask })
    }

    pub fn matches(&self, v: u64) -> bool {
        v & self.mask == self.value
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bsdl {
    pub entity: String,
    pub ports: Vec<Port>,
    /// Port name to package pins, from the PIN_MAP the entity selects.
    pub pin_map: BTreeMap<String, Vec<String>>,
    pub instruction_length: usize,
    pub instructions: Vec<Instruction>,
    pub instruction_capture: Option<Pattern>,
    pub idcode: Option<Pattern>,
    pub boundary_length: usize,
    /// Indexed by cell number.
    pub cells: Vec<Cell>,
    /// (port, level) pairs that must be held for the part to be 1149.1 compliant.
    pub compliance: Vec<(String, bool)>,
}

/// The cells that belong to one port.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinCells {
    /// The cell that captures the pin (input, bidir, clock, observe_only).
    pub input: Option<usize>,
    /// The cell that drives the pin (output2, output3, bidir).
    pub output: Option<usize>,
    pub control: Option<ControlRef>,
}

impl Bsdl {
    pub fn parse(text: &str) -> Result<Bsdl, ParseError> {
        parse(text)
    }

    pub fn instruction(&self, name: &str) -> Option<&Instruction> {
        self.instructions.iter().find(|i| i.name.eq_ignore_ascii_case(name))
    }

    /// The first opcode of an instruction.
    pub fn opcode(&self, name: &str) -> Option<u64> {
        self.instruction(name).and_then(|i| i.opcodes.first().copied())
    }

    pub fn port(&self, name: &str) -> Option<&Port> {
        self.ports.iter().find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// The input, output and control cells of a port. Bidir cells count as both input and output.
    pub fn pin(&self, port: &str) -> PinCells {
        let mut p = PinCells::default();
        for c in &self.cells {
            if !c.port.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(port)) {
                continue;
            }
            if c.function.observes_pin() && p.input.is_none() {
                p.input = Some(c.num);
            }
            if c.function.drives_pin() && p.output.is_none() {
                p.output = Some(c.num);
                p.control = c.control;
            }
        }
        p
    }

    /// Every port that has at least one cell, in cell order (lowest number first).
    pub fn scanned_ports(&self) -> Vec<String> {
        let mut seen = vec![];
        for c in &self.cells {
            if let Some(n) = &c.port {
                if !seen.contains(n) {
                    seen.push(n.clone());
                }
            }
        }
        seen
    }
}

// ---- lexing --------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
    Num(String),
    Sym(char),
    Assign,
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let mut in_str = false;
        let b = line.as_bytes();
        let mut end = b.len();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'"' => in_str = !in_str,
                b'-' if !in_str && i + 1 < b.len() && b[i + 1] == b'-' => {
                    end = i;
                    break;
                }
                _ => {}
            }
            i += 1;
        }
        out.push_str(&line[..end]);
        out.push('\n');
    }
    out
}

fn lex(text: &str) -> Result<Vec<Tok>, ParseError> {
    let mut toks = vec![];
    let c: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '"' {
            let start = i + 1;
            i += 1;
            while i < c.len() && c[i] != '"' {
                i += 1;
            }
            if i == c.len() {
                return err("unterminated string");
            }
            toks.push(Tok::Str(c[start..i].iter().collect()));
            i += 1;
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_' || c[i] == '.') {
                i += 1;
            }
            toks.push(Tok::Word(c[start..i].iter().collect()));
        } else if ch.is_ascii_digit() {
            let start = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '.' || c[i] == '+' || c[i] == '-') {
                // 10.0e6 and the like; '+'/'-' only right after an exponent 'e'
                if (c[i] == '+' || c[i] == '-') && !matches!(c[i - 1], 'e' | 'E') {
                    break;
                }
                i += 1;
            }
            toks.push(Tok::Num(c[start..i].iter().collect()));
        } else if ch == ':' && i + 1 < c.len() && c[i + 1] == '=' {
            toks.push(Tok::Assign);
            i += 2;
        } else {
            toks.push(Tok::Sym(ch));
            i += 1;
        }
    }
    Ok(toks)
}

/// Joins `"a" & "b"` into one string token.
fn join_strings(toks: Vec<Tok>) -> Vec<Tok> {
    let mut out: Vec<Tok> = vec![];
    let mut i = 0;
    while i < toks.len() {
        if let Tok::Str(s) = &toks[i] {
            let mut s = s.clone();
            while i + 2 < toks.len() && toks[i + 1] == Tok::Sym('&') {
                if let Tok::Str(t) = &toks[i + 2] {
                    s.push_str(t);
                    i += 2;
                } else {
                    break;
                }
            }
            out.push(Tok::Str(s));
        } else {
            out.push(toks[i].clone());
        }
        i += 1;
    }
    out
}

/// Statements: split at `;` outside parentheses.
fn statements(toks: Vec<Tok>) -> Vec<Vec<Tok>> {
    let mut out = vec![];
    let mut cur = vec![];
    let mut depth = 0i32;
    for t in toks {
        match t {
            Tok::Sym('(') => depth += 1,
            Tok::Sym(')') => depth -= 1,
            Tok::Sym(';') if depth <= 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                continue;
            }
            _ => {}
        }
        cur.push(t);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn word_is(t: Option<&Tok>, w: &str) -> bool {
    matches!(t, Some(Tok::Word(s)) if s.eq_ignore_ascii_case(w))
}

// ---- the attributes ------------------------------------------------------------------------

fn parse_ports(toks: &[Tok]) -> Result<Vec<Port>, ParseError> {
    // port ( a, b : in bit; c : linkage bit_vector(0 to 8) )
    let open = toks.iter().position(|t| *t == Tok::Sym('(')).ok_or(ParseError("port list".into()))?;
    let body = &toks[open + 1..toks.len().saturating_sub(1)];
    let mut ports = vec![];
    for decl in body.split(|t| *t == Tok::Sym(';')) {
        if decl.is_empty() {
            continue;
        }
        let colon = decl.iter().position(|t| *t == Tok::Sym(':')).ok_or(ParseError("port declaration".into()))?;
        let names: Vec<String> = decl[..colon]
            .iter()
            .filter_map(|t| if let Tok::Word(w) = t { Some(w.clone()) } else { None })
            .collect();
        let dir = match decl.get(colon + 1) {
            Some(Tok::Word(w)) => match w.to_ascii_lowercase().as_str() {
                "in" => PortDir::In,
                "out" => PortDir::Out,
                "inout" => PortDir::Inout,
                "buffer" => PortDir::Buffer,
                "linkage" => PortDir::Linkage,
                _ => return err(format!("port direction {w}")),
            },
            _ => return err("port direction"),
        };
        let nums: Vec<i64> = decl[colon..]
            .iter()
            .filter_map(|t| if let Tok::Num(n) = t { n.parse().ok() } else { None })
            .collect();
        let vector = if word_is(decl.get(colon + 2), "bit_vector") && nums.len() == 2 { Some((nums[0], nums[1])) } else { None };
        for name in names {
            ports.push(Port { name, dir, vector });
        }
    }
    Ok(ports)
}

/// `"NAME : 12, VEC : (1, 2, 3), ..."` into port -> pins.
fn parse_pin_map(s: &str) -> BTreeMap<String, Vec<String>> {
    let mut map = BTreeMap::new();
    let mut depth = 0;
    let mut entries = vec![];
    let mut cur = String::new();
    for ch in s.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                entries.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    entries.push(cur);
    for e in entries {
        let Some((name, pins)) = e.split_once(':') else { continue };
        let pins: Vec<String> = pins
            .trim()
            .trim_matches(|c| c == '(' || c == ')')
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        map.insert(name.trim().to_string(), pins);
    }
    map
}

/// The `)` that closes the `(` at byte `open`.
fn matching(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (k, ch) in s[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + k);
                }
            }
            _ => {}
        }
    }
    None
}

/// `"BYPASS (11111), EXTEST (00000, 10000), ..."`.
fn parse_opcodes(s: &str, ir_len: usize) -> Result<Vec<Instruction>, ParseError> {
    let mut out = vec![];
    let mut rest = s.trim();
    while !rest.is_empty() {
        let open = rest.find('(').ok_or(ParseError(format!("INSTRUCTION_OPCODE near {rest:?}")))?;
        let close = matching(rest, open).ok_or(ParseError("INSTRUCTION_OPCODE".into()))?;
        let name = rest[..open].trim().trim_start_matches(',').trim().to_string();
        let mut opcodes = vec![];
        for code in rest[open + 1..close].split(',') {
            let p = Pattern::parse(code)?;
            if ir_len != 0 && p.bits != ir_len {
                return err(format!("{name} opcode {code:?} is not {ir_len} bits"));
            }
            if p.mask != (1u64 << p.bits) - 1 {
                return err(format!("{name} opcode {code:?} has X bits"));
            }
            opcodes.push(p.value);
        }
        out.push(Instruction { name, opcodes });
        rest = rest[close + 1..].trim().trim_start_matches(',').trim();
    }
    Ok(out)
}

/// Splits at commas outside parentheses.
fn split_top(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let (mut depth, mut start) = (0, 0);
    for (k, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&s[start..k]);
                start = k + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// `"(A, B) (01)"`: the ports, then their levels in the same order.
fn parse_compliance(s: &str) -> Result<Vec<(String, bool)>, ParseError> {
    let groups: Vec<&str> = s.split('(').skip(1).map(|g| g.split(')').next().unwrap_or("")).collect();
    if groups.len() < 2 {
        return err(format!("COMPLIANCE_PATTERNS {s:?}"));
    }
    let ports: Vec<String> = groups[0].split(',').map(|p| p.trim().to_string()).collect();
    let levels: Vec<char> = groups[1].chars().filter(|c| !c.is_whitespace()).collect();
    if ports.len() != levels.len() {
        return err(format!("COMPLIANCE_PATTERNS {s:?}: {} ports, {} levels", ports.len(), levels.len()));
    }
    ports
        .into_iter()
        .zip(levels)
        .map(|(p, l)| match l {
            '0' => Ok((p, false)),
            '1' => Ok((p, true)),
            _ => err(format!("COMPLIANCE_PATTERNS level {l:?}")),
        })
        .collect()
}

fn parse_bit(s: &str, what: &str) -> Result<Option<bool>, ParseError> {
    match s.trim() {
        "0" => Ok(Some(false)),
        "1" => Ok(Some(true)),
        "X" | "x" => Ok(None),
        o => err(format!("{what} {o:?}")),
    }
}

/// `"12 (BC_1, PA0, OUTPUT3, X, 13, 1, Z), 13 (BC_1, *, CONTROL, 1), ..."`.
fn parse_cells(s: &str) -> Result<Vec<Cell>, ParseError> {
    let mut cells = vec![];
    let mut rest = s.trim();
    while !rest.is_empty() {
        let open = rest.find('(').ok_or(ParseError(format!("BOUNDARY_REGISTER near {rest:?}")))?;
        let close = matching(rest, open).ok_or(ParseError("BOUNDARY_REGISTER".into()))?;
        let num_s = rest[..open].trim().trim_start_matches(',').trim();
        let num: usize = num_s.parse().map_err(|_| ParseError(format!("cell number {num_s:?}")))?;
        let f = split_top(&rest[open + 1..close]);
        let f: Vec<&str> = f.iter().map(|x| x.trim()).collect();
        if f.len() != 4 && f.len() != 7 {
            return err(format!("cell {num}: {} fields", f.len()));
        }
        let port = if f[1] == "*" { None } else { Some(f[1].to_string()) };
        let function = CellFunction::parse(f[2]);
        let safe = parse_bit(f[3], &format!("cell {num} safe value"))?;
        let control = if f.len() == 7 {
            let cell = f[4].parse().map_err(|_| ParseError(format!("cell {num} control cell {:?}", f[4])))?;
            let disable =
                parse_bit(f[5], &format!("cell {num} disable value"))?.ok_or(ParseError(format!("cell {num}: disable value X")))?;
            let result = match f[6].to_ascii_uppercase().as_str() {
                "Z" => Disabled::Z,
                "WEAK0" => Disabled::Weak0,
                "WEAK1" => Disabled::Weak1,
                "PULL0" => Disabled::Pull0,
                "PULL1" => Disabled::Pull1,
                "KEEPER" => Disabled::Keeper,
                o => return err(format!("cell {num} disable result {o:?}")),
            };
            Some(ControlRef { cell, disable, result })
        } else {
            None
        };
        cells.push(Cell { num, kind: f[0].to_string(), port, function, safe, control });
        rest = rest[close + 1..].trim().trim_start_matches(',').trim();
    }
    Ok(cells)
}

fn parse(text: &str) -> Result<Bsdl, ParseError> {
    let toks = join_strings(lex(&strip_comments(text))?);
    let stmts = statements(toks);

    let mut entity = None;
    let mut ports = vec![];
    let mut generic_pin_map: Option<String> = None;
    let mut pin_map_name: Option<String> = None;
    let mut constants: BTreeMap<String, String> = BTreeMap::new();
    let mut attrs: BTreeMap<String, Vec<Tok>> = BTreeMap::new();

    for st in &stmts {
        let mut i = 0;
        // "entity X is" may share a statement with the generic and port clauses that follow it
        if word_is(st.first(), "entity") {
            if let Some(Tok::Word(n)) = st.get(1) {
                entity = Some(n.clone());
            }
            i = 3;
        }
        while i < st.len() {
            if word_is(st.get(i), "generic") {
                // generic (PHYSICAL_PIN_MAP : string := "PKG")
                let close = st[i..].iter().position(|t| *t == Tok::Sym(')')).map(|c| c + i).unwrap_or(st.len());
                if let Some(Tok::Str(s)) = st[i..close].iter().find(|t| matches!(t, Tok::Str(_))) {
                    generic_pin_map = Some(s.clone());
                }
                i = close + 1;
            } else if word_is(st.get(i), "port") {
                ports = parse_ports(&st[i..])?;
                break;
            } else {
                break;
            }
        }
        if i >= st.len() || word_is(st.get(i), "port") {
            continue;
        }
        let head = &st[i..];
        if word_is(head.first(), "attribute") && head.len() >= 6 {
            let Tok::Word(name) = &head[1] else { continue };
            let is = head.iter().position(|t| word_is(Some(t), "is"));
            let Some(is) = is else { continue };
            // only entity attributes; signal attributes (TAP_SCAN_*) are skipped
            if !word_is(head.get(is - 1), "entity") {
                continue;
            }
            attrs.insert(name.to_ascii_uppercase(), head[is + 1..].to_vec());
        } else if word_is(head.first(), "constant") {
            if let (Some(Tok::Word(n)), Some(Tok::Str(s))) = (head.get(1), head.iter().find(|t| matches!(t, Tok::Str(_)))) {
                constants.insert(n.clone(), s.clone());
            }
        }
    }

    let entity = entity.ok_or(ParseError("no entity".into()))?;
    let one_str = |name: &str| -> Option<String> {
        attrs.get(name).and_then(|v| v.iter().find_map(|t| if let Tok::Str(s) = t { Some(s.clone()) } else { None }))
    };
    let one_num = |name: &str| -> Result<Option<usize>, ParseError> {
        match attrs.get(name).and_then(|v| v.first()) {
            None => Ok(None),
            Some(Tok::Num(n)) => n.parse().map(Some).map_err(|_| ParseError(format!("{name} {n:?}"))),
            Some(t) => err(format!("{name}: {t:?}")),
        }
    };

    if let Some(v) = attrs.get("PIN_MAP") {
        pin_map_name = match v.first() {
            Some(Tok::Word(w)) => Some(w.clone()),
            Some(Tok::Str(s)) => Some(s.clone()),
            _ => None,
        };
    }
    // PIN_MAP names the generic, whose default names the constant
    let constant = match pin_map_name.as_deref() {
        Some(n) if n.eq_ignore_ascii_case("PHYSICAL_PIN_MAP") => generic_pin_map.clone(),
        Some(n) => Some(n.to_string()),
        None => generic_pin_map.clone(),
    };
    let pin_map = match constant.and_then(|c| constants.get(&c).cloned()) {
        Some(s) => parse_pin_map(&s),
        None if constants.len() == 1 => parse_pin_map(constants.values().next().unwrap()),
        None => BTreeMap::new(),
    };

    let instruction_length = one_num("INSTRUCTION_LENGTH")?.ok_or(ParseError("no INSTRUCTION_LENGTH".into()))?;
    if instruction_length == 0 || instruction_length > 64 {
        return err(format!("INSTRUCTION_LENGTH {instruction_length}"));
    }
    let instructions = parse_opcodes(&one_str("INSTRUCTION_OPCODE").unwrap_or_default(), instruction_length)?;
    let instruction_capture = one_str("INSTRUCTION_CAPTURE").map(|s| Pattern::parse(&s)).transpose()?;
    let idcode = one_str("IDCODE_REGISTER").map(|s| Pattern::parse(&s)).transpose()?;
    if let Some(p) = idcode {
        if p.bits != 32 {
            return err(format!("IDCODE_REGISTER is {} bits", p.bits));
        }
    }
    let boundary_length = one_num("BOUNDARY_LENGTH")?.unwrap_or(0);
    let mut cells = parse_cells(&one_str("BOUNDARY_REGISTER").unwrap_or_default())?;
    cells.sort_by_key(|c| c.num);
    for (k, c) in cells.iter().enumerate() {
        if c.num != k {
            return err(format!("boundary register: cell {k} is missing or repeated (found {})", c.num));
        }
    }
    if cells.len() != boundary_length {
        return err(format!("BOUNDARY_LENGTH is {boundary_length}, the register lists {} cells", cells.len()));
    }
    for c in &cells {
        if let Some(r) = c.control {
            if r.cell >= cells.len() || !cells[r.cell].function.is_control() {
                return err(format!("cell {}: control cell {} is not a control cell", c.num, r.cell));
            }
        }
    }
    let compliance = one_str("COMPLIANCE_PATTERNS").map(|s| parse_compliance(&s)).transpose()?.unwrap_or_default();

    Ok(Bsdl {
        entity,
        ports,
        pin_map,
        instruction_length,
        instructions,
        instruction_capture,
        idcode,
        boundary_length,
        cells,
        compliance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_msb_first() {
        let p = Pattern::parse("XXX01").unwrap();
        assert_eq!((p.bits, p.value, p.mask), (5, 1, 0b00011));
        assert!(p.matches(0b10101) && !p.matches(0b00011));
        assert_eq!(Pattern::parse("00010").unwrap().value, 2);
        assert!(Pattern::parse("012").is_err());
    }

    #[test]
    fn comments_inside_strings_are_kept() {
        assert_eq!(strip_comments("a \"x--y\" -- gone\nb"), "a \"x--y\" \nb\n");
    }

    #[test]
    fn compliance_pairs() {
        assert_eq!(parse_compliance("(NRST) (0)").unwrap(), vec![("NRST".into(), false)]);
        assert_eq!(parse_compliance("(A, B) (10)").unwrap(), vec![("A".into(), true), ("B".into(), false)]);
        assert!(parse_compliance("(A, B) (1)").is_err());
    }
}
