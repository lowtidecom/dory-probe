//! A BSDL file written from a measured cell map (`dory bs measure --out`, dulse-design docs/144
//! §144.8): the boundary register's cells for the pins that were measured, and nothing invented
//! for the rest.
//!
//! Where each fact in the file comes from:
//!
//! - BOUNDARY_LENGTH, INSTRUCTION_LENGTH, IDCODE and the IR capture's two fixed bits: measured from
//!   the chain by `dory bs measure`.
//! - Each measured pin's input, output and control cell, and the value that turns the output on: learned
//!   by SAMPLE while the core drove the pin.
//! - Safe values: the measured safe image (SAMPLE with every pin an input). A control cell's safe
//!   value is its measured off value.
//! - Instruction opcodes: not measurable safely (trying unknown opcodes can start a private test
//!   mode), so taken from a reference BSDL when one is given, and only SAMPLE, PRELOAD, EXTEST,
//!   IDCODE and BYPASS. With none, only BYPASS (all ones, by the standard).
//! - Package pins in the PIN_MAP: from the reference BSDL, when it has the port.
//!
//! Cells that weren't measured (no pin claimed them unambiguously) are written as `INTERNAL` with
//! a "not measured" comment on the line, since the parser (and the standard) want every cell of
//! the register listed. Their safe value is still the measured safe image's. Nothing in the
//! boundary register comes from the reference file.
//!
//! The text is this module's own template. It never copies the reference's text: only the
//! opcode values, the entity name and package pin numbers are read from it.

use super::bsdl::Bsdl;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// One pin's cells, as `dory bs measure --out` writes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeasuredPin {
    pub pin: String,
    pub input: Vec<usize>,
    pub output: Vec<usize>,
    /// (cell, the value it holds with the output on).
    pub control: Vec<(usize, bool)>,
    #[serde(default)]
    pub extest: String,
}

/// What `dory bs measure --out` writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeasuredMap {
    /// Cells that changed with nothing driven.
    #[serde(default)]
    pub noisy: Vec<usize>,
    #[serde(default)]
    pub safe_image_differs_at: Vec<usize>,
    pub pins: Vec<MeasuredPin>,
    /// The boundary register's length, by shifting.
    #[serde(default)]
    pub boundary_length: Option<usize>,
    /// This TAP's IR length, from the chain's IR scan.
    #[serde(default)]
    pub ir_length: Option<usize>,
    /// This TAP's Capture-IR value as shifted out, MSB first ("00001").
    #[serde(default)]
    pub ir_capture: Option<String>,
    /// This TAP's IDCODE at Test-Logic-Reset, "0x06419041" (None: it came up in BYPASS).
    #[serde(default)]
    pub idcode: Option<String>,
    /// SAMPLE with every pin an input, cell 0 first, as '0'/'1'.
    #[serde(default)]
    pub safe_image: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Input,
    Output { control: usize, on: bool },
    /// one cell that captures the pin and drives it (the MPC560xB's pads)
    Bidir { control: usize, on: bool },
    Control { on: bool },
}

/// One cell's line in the register.
struct Line {
    port: Option<String>,
    role: Role,
}

/// Parses "0x..." or plain hex.
fn parse_hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok()
}

/// A VHDL identifier from `s` (letters, digits, underscores, starting with a letter).
fn ident(s: &str) -> String {
    let mut out: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    if !out.starts_with(|c: char| c.is_ascii_alphabetic()) {
        out.insert_str(0, "P_");
    }
    out
}

fn bits_msb_first(v: u64, n: usize) -> String {
    (0..n).rev().map(|k| if v >> k & 1 != 0 { '1' } else { '0' }).collect()
}

/// Writes the BSDL. `entity` names it (a VHDL identifier); `reference`, when given, supplies the
/// instruction opcodes and package pins only. `source` is a short note on where the map came from,
/// put in the header (the map's file name, say).
pub fn write_bsdl(map: &MeasuredMap, reference: Option<&Bsdl>, entity: &str, source: &str) -> Result<String, String> {
    write_bsdl_with(map, reference, None, entity, source)
}

/// Opcodes from a document instead of a reference BSDL (an e200 part, whose vendor BSDL doesn't fit it): `(name,
/// opcodes)` and where they come from, for the header
pub struct Opcodes<'a> {
    pub list: Vec<(String, Vec<u64>)>,
    pub source: &'a str,
}

/// [`write_bsdl`], with the opcodes from `opcodes` when given (a reference BSDL then gives package pins only)
pub fn write_bsdl_with(map: &MeasuredMap, reference: Option<&Bsdl>, opcodes: Option<&Opcodes>, entity: &str, source: &str) -> Result<String, String> {
    let len = map.boundary_length.ok_or("the map has no boundary_length: re-run `dory bs measure --out` (it measures it now)")?;
    let ir_len = map.ir_length.ok_or("the map has no ir_length: re-run `dory bs measure --out` (it measures it now)")?;
    if len == 0 || ir_len == 0 || ir_len > 64 {
        return Err(format!("boundary_length {len}, ir_length {ir_len}"));
    }
    let safe: Option<Vec<bool>> = match &map.safe_image {
        Some(s) => {
            let v: Vec<bool> = s
                .chars()
                .map(|c| match c {
                    '0' => Ok(false),
                    '1' => Ok(true),
                    _ => Err(format!("safe_image: {c:?}")),
                })
                .collect::<Result<_, _>>()?;
            if v.len() != len {
                return Err(format!("safe_image has {} cells, boundary_length is {len}", v.len()));
            }
            Some(v)
        }
        None => None,
    };
    if let Some(r) = reference {
        if r.instruction_length != ir_len {
            return Err(format!("the reference BSDL has an IR of {} bits, the chain measured {ir_len}", r.instruction_length));
        }
    }
    let entity = ident(entity);

    // every claim a pin makes on a cell; a cell claimed twice (or in two roles) is ambiguous
    let mut claims: BTreeMap<usize, Vec<(String, Role)>> = BTreeMap::new();
    let mut notes: Vec<String> = vec![];
    let mut written_pins: Vec<String> = vec![];
    for p in &map.pins {
        let mut any = false;
        let mut why = vec![];
        if p.input.len() == 1 && p.output == p.input && p.control.len() == 1 {
            // the drive moved only the input cell: a bidirectional cell
            let (k, on) = p.control[0];
            claims.entry(p.input[0]).or_default().push((p.pin.clone(), Role::Bidir { control: k, on }));
            claims.entry(k).or_default().push((p.pin.clone(), Role::Control { on }));
            written_pins.push(p.pin.clone());
            continue;
        }
        if p.input.len() == 1 {
            claims.entry(p.input[0]).or_default().push((p.pin.clone(), Role::Input));
            any = true;
        } else {
            why.push(format!("input cells {:?}", p.input));
        }
        if p.output.len() == 1 && p.control.len() == 1 {
            let (k, on) = p.control[0];
            claims.entry(p.output[0]).or_default().push((p.pin.clone(), Role::Output { control: k, on }));
            claims.entry(k).or_default().push((p.pin.clone(), Role::Control { on }));
            any = true;
        } else {
            why.push(format!("output cells {:?}, control cells {:?}", p.output, p.control));
        }
        if !why.is_empty() {
            notes.push(format!("{}: not exactly one cell of each kind ({}), so those are left out", p.pin, why.join("; ")));
        }
        if any {
            written_pins.push(p.pin.clone());
        }
    }
    let mut lines: BTreeMap<usize, Line> = BTreeMap::new();
    for (&cell, c) in &claims {
        if cell >= len {
            notes.push(format!("cell {cell} (claimed by {}) is past the register's {len} cells", c[0].0));
            continue;
        }
        if map.noisy.contains(&cell) {
            notes.push(format!("cell {cell} changed with nothing driven, left out (claimed by {})", c[0].0));
            continue;
        }
        // a control cell several pins share, with the same on value, is fine
        let shared_control = c.iter().all(|(_, r)| matches!(r, Role::Control { .. })) && c.windows(2).all(|w| w[0].1 == w[1].1);
        if c.len() == 1 || shared_control {
            let port = match c[0].1 {
                Role::Control { .. } => None,
                _ => Some(c[0].0.clone()),
            };
            lines.insert(cell, Line { port, role: c[0].1 });
        } else {
            let who: Vec<String> = c.iter().map(|(p, r)| format!("{p} {r:?}")).collect();
            notes.push(format!("cell {cell} is claimed more than once ({}), left out", who.join(", ")));
        }
    }
    // an output whose control cell was dropped can't be written as OUTPUT3
    let dropped: Vec<usize> = lines
        .iter()
        .filter_map(|(&n, l)| match l.role {
            Role::Output { control, .. } | Role::Bidir { control, .. } if !matches!(lines.get(&control).map(|x| x.role), Some(Role::Control { .. })) => Some(n),
            _ => None,
        })
        .collect();
    for n in dropped {
        let l = lines.remove(&n).unwrap();
        notes.push(format!("cell {n} ({} output or bidir) left out: its control cell was", l.port.unwrap_or_default()));
    }
    written_pins.retain(|p| lines.values().any(|l| l.port.as_deref() == Some(p)));
    let unwritten: Vec<&str> = map.pins.iter().map(|p| p.pin.as_str()).filter(|p| !written_pins.iter().any(|w| w == p)).collect();

    let safe_bit = |n: usize| -> char {
        match &safe {
            Some(v) if !map.noisy.contains(&n) => {
                if v[n] {
                    '1'
                } else {
                    '0'
                }
            }
            _ => 'X',
        }
    };

    let mut o = String::new();
    let w = &mut o;
    let _ = writeln!(w, "-- {entity}: a BSDL written by dory-probe (`dory bs write-bsdl`) from a measured cell map");
    let _ = writeln!(w, "-- ({source}). This is not a vendor BSDL, and none of its text is a vendor's.");
    let _ = writeln!(w, "--");
    let _ = writeln!(w, "-- Where each fact comes from:");
    let _ = writeln!(w, "--   BOUNDARY_LENGTH, INSTRUCTION_LENGTH, IDCODE_REGISTER: measured from the JTAG chain.");
    let _ = writeln!(w, "--   INSTRUCTION_CAPTURE: the two low bits measured (the standard fixes them at 01), the rest X.");
    let _ = writeln!(w, "--   Cells of the pins below: learned by SAMPLE while the part's own core drove each pin");
    let _ = writeln!(w, "--   (dory bs measure), input, output and control, with the value that turns the output on.");
    let _ = writeln!(w, "--   The cell type (BC_1, BC_7 for a bidir cell) is not measured, only each cell's function. A pin");
    let _ = writeln!(w, "--   whose drive moved only its input cell is written as one BIDIR cell.");
    let _ = writeln!(w, "--   Disabled result Z: with the output off, each pin followed its internal pull (floating).");
    if safe.is_some() {
        let _ = writeln!(w, "--   Safe values: the measured safe image (SAMPLE with every pin an input); control cells");
        let _ = writeln!(w, "--   their measured off value. X for cells that changed with nothing driven.");
    } else {
        let _ = writeln!(w, "--   Safe values: X (the map has no measured safe image); control cells their measured off value.");
    }
    match (opcodes, reference) {
        (Some(o), _) => {
            let _ = writeln!(w, "--   INSTRUCTION_OPCODE: NOT measured (unknown opcodes can't be tried safely): {}.", o.source);
        }
        (None, Some(_)) => {
            let _ = writeln!(w, "--   INSTRUCTION_OPCODE: NOT measured (unknown opcodes can't be tried safely). The values");
            let _ = writeln!(w, "--   for BYPASS, EXTEST, SAMPLE, PRELOAD and IDCODE are taken from the reference BSDL given");
            let _ = writeln!(w, "--   with --bsdl; no other instructions are listed.");
            let _ = writeln!(w, "--   PIN_MAP package pins: from the reference BSDL, not measured.");
        }
        (None, None) => {
            let _ = writeln!(w, "--   INSTRUCTION_OPCODE: only BYPASS (all ones, by IEEE 1149.1). No reference BSDL was given,");
            let _ = writeln!(w, "--   and the other opcodes can't be measured safely, so EXTEST, SAMPLE and IDCODE are missing.");
        }
    }
    let _ = writeln!(w, "--   Cells marked \"not measured\" weren't claimed by any measured pin: written as INTERNAL");
    let _ = writeln!(w, "--   only because a BSDL must list every cell. Their real function is unknown.");
    let _ = writeln!(w, "--   TAP port names (TCK, TMS, TDI, TDO) are chosen here, not measured.");
    if !unwritten.is_empty() {
        let _ = writeln!(w, "--");
        let _ = writeln!(w, "-- Measured pins with no cell written: {}", unwritten.join(" "));
    }
    if !notes.is_empty() {
        let _ = writeln!(w, "--");
        for n in &notes {
            let _ = writeln!(w, "-- {n}");
        }
    }
    let _ = writeln!(w);

    // ports and pin map
    let pkg: Vec<(String, String)> = written_pins
        .iter()
        .filter_map(|p| {
            let pins = reference?.pin_map.iter().find(|(k, _)| k.eq_ignore_ascii_case(p)).map(|(_, v)| v.clone())?;
            if pins.len() == 1 {
                Some((ident(p), pins[0].clone()))
            } else {
                None
            }
        })
        .collect();
    let _ = writeln!(w, "entity {entity} is");
    let _ = writeln!(w);
    if !pkg.is_empty() {
        let _ = writeln!(w, "  generic (PHYSICAL_PIN_MAP : string := \"MEASURED_PINS\");");
        let _ = writeln!(w);
    }
    let _ = writeln!(w, "  port (");
    let _ = writeln!(w, "    TCK, TMS, TDI : in    bit;");
    let _ = writeln!(w, "    TDO           : out   bit{}", if written_pins.is_empty() { "" } else { ";" });
    for (k, p) in written_pins.iter().enumerate() {
        let _ = writeln!(w, "    {:<13} : inout bit{}", ident(p), if k + 1 == written_pins.len() { "" } else { ";" });
    }
    let _ = writeln!(w, "  );");
    let _ = writeln!(w);
    let _ = writeln!(w, "  use STD_1149_1_2001.all;");
    let _ = writeln!(w);
    let _ = writeln!(w, "  attribute COMPONENT_CONFORMANCE of {entity} : entity is \"STD_1149_1_2001\";");
    if !pkg.is_empty() {
        let _ = writeln!(w, "  attribute PIN_MAP of {entity} : entity is PHYSICAL_PIN_MAP;");
        let _ = writeln!(w);
        let missing = written_pins.len() - pkg.len();
        let _ = writeln!(
            w,
            "  -- package pins from the reference BSDL. Not in it, so not mapped here: the TAP ports{}",
            if missing > 0 { format!(", and {missing} of the measured pins") } else { String::new() }
        );
        let _ = writeln!(w, "  constant MEASURED_PINS : PIN_MAP_STRING :=");
        for (k, (p, n)) in pkg.iter().enumerate() {
            let _ = writeln!(w, "    \"{p}:{n}{}\"{}", if k + 1 == pkg.len() { "" } else { ", " }, if k + 1 == pkg.len() { ";" } else { " &" });
        }
    } else {
        let _ = writeln!(w, "  -- no PIN_MAP: package pins aren't measured, and no reference BSDL mapped them");
    }
    let _ = writeln!(w);
    let _ = writeln!(w, "  attribute TAP_SCAN_IN    of TDI : signal is true;");
    let _ = writeln!(w, "  attribute TAP_SCAN_MODE  of TMS : signal is true;");
    let _ = writeln!(w, "  attribute TAP_SCAN_OUT   of TDO : signal is true;");
    let _ = writeln!(w, "  -- no TAP_SCAN_CLOCK: the TAP's top clock isn't measured");
    let _ = writeln!(w);

    // instructions
    let mut ins: Vec<(String, Vec<u64>)> = vec![];
    match reference.filter(|_| opcodes.is_none()) {
        _ if opcodes.is_some() => ins = opcodes.unwrap().list.clone(),
        Some(r) => {
            for name in ["BYPASS", "EXTEST", "SAMPLE", "PRELOAD", "IDCODE"] {
                if let Some(i) = r.instruction(name) {
                    ins.push((name.to_string(), i.opcodes.clone()));
                }
            }
        }
        None => ins.push(("BYPASS".into(), vec![(1u64 << ir_len) - 1])),
    }
    if !ins.iter().any(|(n, _)| n == "BYPASS") {
        ins.insert(0, ("BYPASS".into(), vec![(1u64 << ir_len) - 1]));
    }
    let _ = writeln!(w, "  attribute INSTRUCTION_LENGTH of {entity} : entity is {ir_len};");
    let _ = writeln!(w, "  attribute INSTRUCTION_OPCODE of {entity} : entity is");
    for (k, (n, ops)) in ins.iter().enumerate() {
        let codes: Vec<String> = ops.iter().map(|&v| bits_msb_first(v, ir_len)).collect();
        let last = k + 1 == ins.len();
        let _ = writeln!(w, "    \"{n} ({}){}\"{}", codes.join(", "), if last { "" } else { ", " }, if last { ";" } else { " &" });
    }
    let cap_low = match map.ir_capture.as_deref() {
        Some(c) if c.len() == ir_len && c.ends_with("01") => "01",
        Some(c) => return Err(format!("ir_capture {c:?}: not {ir_len} bits ending in 01")),
        None => return Err("the map has no ir_capture: re-run `dory bs measure --out`".into()),
    };
    let _ = writeln!(w, "  attribute INSTRUCTION_CAPTURE of {entity} : entity is \"{}{cap_low}\";", "X".repeat(ir_len - 2));
    match map.idcode.as_deref() {
        Some(s) => {
            let v = parse_hex(s).ok_or(format!("idcode {s:?}"))?;
            if v & 1 == 0 {
                return Err(format!("idcode {s}: bit 0 is 0, not an IDCODE"));
            }
            let b = bits_msb_first(v as u64, 32);
            let _ = writeln!(w, "  -- measured on one part: the version field (the top 4 bits) may differ on other revisions");
            let _ = writeln!(w, "  attribute IDCODE_REGISTER of {entity} : entity is");
            let _ = writeln!(w, "    \"{}\" &   -- version", &b[0..4]);
            let _ = writeln!(w, "    \"{}\" &   -- part number", &b[4..20]);
            let _ = writeln!(w, "    \"{}\" &   -- manufacturer", &b[20..31]);
            let _ = writeln!(w, "    \"{}\";", &b[31..32]);
        }
        None => {
            let _ = writeln!(w, "  -- no IDCODE_REGISTER: the TAP came up in BYPASS, or the map doesn't record it");
        }
    }
    let _ = writeln!(w);

    // the register
    let _ = writeln!(w, "  attribute BOUNDARY_LENGTH of {entity} : entity is {len};");
    let _ = writeln!(w, "  attribute BOUNDARY_REGISTER of {entity} : entity is");
    let _ = writeln!(w, "  -- cell (type, port, function, safe [, control cell, off value, off result])");
    for n in 0..len {
        let (body, note) = match lines.get(&n) {
            Some(Line { port: Some(p), role: Role::Input }) => (format!("BC_1, {}, INPUT, X", ident(p)), "measured".to_string()),
            Some(Line { port: Some(p), role: Role::Output { control, on } }) => {
                (format!("BC_1, {}, OUTPUT3, {}, {control}, {}, Z", ident(p), safe_bit(n), (!on) as u8), "measured".to_string())
            }
            Some(Line { port: Some(p), role: Role::Bidir { control, on } }) => {
                (format!("BC_7, {}, BIDIR, {}, {control}, {}, Z", ident(p), safe_bit(n), (!on) as u8), "measured".to_string())
            }
            Some(Line { role: Role::Control { on }, .. }) => {
                let off = !on;
                let note = match &safe {
                    Some(v) if v[n] != off => format!("measured; the safe image read {} here, the off value {} is written", v[n] as u8, off as u8),
                    _ => "measured".to_string(),
                };
                (format!("BC_1, *, CONTROL, {}", off as u8), note)
            }
            _ => {
                let why = if map.noisy.contains(&n) { "not measured: changed with nothing driven" } else { "not measured" };
                (format!("BC_1, *, INTERNAL, {}", safe_bit(n)), why.to_string())
            }
        };
        let last = n + 1 == len;
        let _ = writeln!(w, "    \"{n:>4} ({body}){}\"{} -- {note}", if last { "" } else { ", " }, if last { ";" } else { " &" });
    }
    let _ = writeln!(w);
    let _ = writeln!(w, "end {entity};");
    Ok(o)
}
