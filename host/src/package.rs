//! Packages (dulse-design docs/152 W8): a part's package as its pads, each pad's number, name and kind, and where the
//! pad sits. Nothing here draws: [`layout`] gives positions in millimetres for whatever draws them (the page's
//! `views/package.js` today, docs/150's board view later), and the pin state lives in [`crate::pinstate`].
//!
//! A package file is TOML (`parts/packages/*.toml`), written from the data sheet's pin table by
//! `scripts/package_from_ds.py`, one file per part and package. The built-in ones are in the binary; `--package FILE`
//! reads another.
//!
//! Pad numbering follows JEDEC: an LQFP or QFN's pad 1 is at the top of the left side, the count runs down the left,
//! along the bottom, up the right and back along the top (counter-clockwise seen from above). A BGA's balls are rows
//! A, B, .. (no I, O, Q, S, X, Z) down and columns 1, 2, .. across, A1 at the top left.

use crate::bscan::bsdl::Bsdl;
use serde::{Deserialize, Serialize};

pub const BUILTIN: &[(&str, &str)] = &[
    ("stm32f42x-lqfp144.toml", include_str!("../../parts/packages/stm32f42x-lqfp144.toml")),
    ("stm32f40x-lqfp100.toml", include_str!("../../parts/packages/stm32f40x-lqfp100.toml")),
    ("mpc5606b-lqfp144.toml", include_str!("../../parts/packages/mpc5606b-lqfp144.toml")),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outline {
    Lqfp,
    Qfn,
    Bga,
}

/// What a pad is, from its name: what may be done to it follows from this (a supply is never driven)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Io,
    Supply,
    Ground,
    Reset,
    Boot,
    Crystal,
    Strap,
    Nc,
    Other,
}

impl Kind {
    /// Why a pad of this kind is never set by `dory pkg set`, if it isn't an io
    pub fn never_set(self) -> Option<&'static str> {
        match self {
            Kind::Io => None,
            Kind::Supply => Some("a supply pad"),
            Kind::Ground => Some("a ground pad"),
            Kind::Reset => Some("the reset pad (dory reset --pin drives it through the probe's own line)"),
            Kind::Boot => Some("the boot pad: a strap the board sets"),
            Kind::Crystal => Some("a crystal pad"),
            Kind::Strap => Some("a strap the board ties"),
            Kind::Nc => Some("not connected inside the package"),
            Kind::Other => Some("not a GPIO pad"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pad {
    /// "17" on a QFP, "A1" on a BGA, "EP" for an exposed pad
    pub n: String,
    /// the GPIO's name as the part file has it ("PA13"), else the data sheet's ("VDD", "VCAP_1")
    pub name: String,
    /// the data sheet's words for the pad ("PA13 (JTMS-SWDIO)")
    pub label: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// "lqfp144"
    pub name: String,
    /// the part file it belongs to
    pub part: String,
    pub outline: Outline,
    /// the pad count (a BGA's balls; an exposed pad not counted)
    pub pads: usize,
    pub body_mm: f64,
    pub pitch_mm: f64,
    /// a BGA's rows and columns
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<usize>,
    pub cite: String,
    #[serde(default = "not_run")]
    pub checked: String,
    pub pad: Vec<Pad>,
}

fn not_run() -> String {
    "not run".into()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    format: u32,
    package: Package,
}

impl Package {
    pub fn parse(text: &str, source: &str) -> Result<Package, String> {
        let f: File = toml::from_str(text).map_err(|e| format!("{source}: {e}"))?;
        if f.format != 1 {
            return Err(format!("{source}: format {} (this dory reads 1)", f.format));
        }
        let p = f.package;
        p.check().map_err(|e| format!("{source}: {e}"))?;
        Ok(p)
    }

    /// Every pad once, the count right, a QFP's numbered 1..n
    pub fn check(&self) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        for p in &self.pad {
            if !seen.insert(p.n.as_str()) {
                return Err(format!("pad {} is listed twice", p.n));
            }
        }
        let counted = self.pad.iter().filter(|p| p.n != "EP").count();
        if counted != self.pads {
            return Err(format!("{} pads listed, `pads = {}`", counted, self.pads));
        }
        match self.outline {
            Outline::Lqfp | Outline::Qfn => {
                if !self.pads.is_multiple_of(4) {
                    return Err(format!("a {:?} has 4 equal sides: {} pads", self.outline, self.pads));
                }
                for k in 1..=self.pads {
                    if !seen.contains(k.to_string().as_str()) {
                        return Err(format!("no pad {k}"));
                    }
                }
            }
            Outline::Bga => {
                let (r, c) = (self.rows.ok_or("a bga needs rows")?, self.cols.ok_or("a bga needs cols")?);
                for p in &self.pad {
                    let (row, col) = bga_cell(&p.n).ok_or_else(|| format!("ball {}: not a row letter and a column", p.n))?;
                    if row >= r || col >= c {
                        return Err(format!("ball {} is outside {r} rows by {c} columns", p.n));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn by_number(&self, n: &str) -> Option<&Pad> {
        self.pad.iter().find(|p| p.n.eq_ignore_ascii_case(n))
    }

    /// The pads with this name (a supply has several)
    pub fn by_name(&self, name: &str) -> Vec<&Pad> {
        self.pad.iter().filter(|p| p.name.eq_ignore_ascii_case(name)).collect()
    }

    /// A pad by its number or its name: "17", "A1", "PA5"
    pub fn find(&self, s: &str) -> Option<&Pad> {
        self.by_number(s).or_else(|| self.by_name(s).into_iter().next())
    }
}

/// BGA rows skip these letters (JEDEC JEP95)
const BGA_ROWS: &str = "ABCDEFGHJKLMNPRTUVWY";

/// (row, column) from 0 for a ball name: "A1" (0, 0), "AA3" (20, 2)
pub fn bga_cell(n: &str) -> Option<(usize, usize)> {
    let letters: String = n.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let col: usize = n[letters.len()..].parse().ok()?;
    let idx = |c: char| BGA_ROWS.find(c.to_ascii_uppercase());
    let row = match letters.len() {
        1 => idx(letters.chars().next()?)?,
        2 => {
            let mut it = letters.chars();
            let (a, b) = (idx(it.next()?)?, idx(it.next()?)?);
            BGA_ROWS.len() * (a + 1) + b
        }
        _ => return None,
    };
    Some((row, col.checked_sub(1)?))
}

/// The side of the package a pad is on
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Bottom,
    Right,
    Top,
    /// a BGA's ball, or an exposed pad
    Under,
}

/// A pad placed: its centre and size in millimetres, the package's centre at (0, 0), x right and y down, seen from
/// above
#[derive(Debug, Clone, Serialize)]
pub struct Placed {
    pub n: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub side: Side,
}

/// Where each pad is. A QFP's leads are drawn 1 mm long beyond the body, half a pitch wide; a QFN's pads sit inside
/// the body's edge; a BGA's balls are pitch-spaced squares.
pub fn layout(p: &Package) -> Vec<Placed> {
    let pitch = p.pitch_mm;
    let half = p.body_mm / 2.0;
    match p.outline {
        Outline::Lqfp | Outline::Qfn => {
            let q = p.pads / 4;
            let (lead, inset) = if p.outline == Outline::Lqfp { (1.0, 0.0) } else { (0.6, -0.6) };
            // the centre of a lead, measured out from the body's edge (negative: inside)
            let out = half + inset;
            let span = (q as f64 - 1.0) * pitch;
            let w = pitch / 2.0;
            p.pad
                .iter()
                .map(|d| {
                    let Ok(k) = d.n.parse::<usize>() else {
                        // an exposed pad, under the middle
                        return Placed { n: d.n.clone(), x: 0.0, y: 0.0, w: p.body_mm * 0.6, h: p.body_mm * 0.6, side: Side::Under };
                    };
                    let i = (k - 1) % q;
                    let t = -span / 2.0 + i as f64 * pitch;
                    let (x, y, pw, ph, side) = match (k - 1) / q {
                        0 => (-(out + lead / 2.0), t, lead, w, Side::Left),
                        1 => (t, out + lead / 2.0, w, lead, Side::Bottom),
                        2 => (out + lead / 2.0, -t, lead, w, Side::Right),
                        _ => (-t, -(out + lead / 2.0), w, lead, Side::Top),
                    };
                    Placed { n: d.n.clone(), x, y, w: pw, h: ph, side }
                })
                .collect()
        }
        Outline::Bga => {
            let (r, c) = (p.rows.unwrap_or(1), p.cols.unwrap_or(1));
            p.pad
                .iter()
                .map(|d| {
                    let (row, col) = bga_cell(&d.n).unwrap_or((0, 0));
                    let x = (col as f64 - (c as f64 - 1.0) / 2.0) * pitch;
                    let y = (row as f64 - (r as f64 - 1.0) / 2.0) * pitch;
                    Placed { n: d.n.clone(), x, y, w: pitch * 0.6, h: pitch * 0.6, side: Side::Under }
                })
                .collect()
        }
    }
}

/// The package against a BSDL's PIN_MAP: for each port the BSDL maps, the pad at that number must be the same
/// signal. A BSDL calls a GPIO by its JTAG name where it has one ("JTCK" for PA14), writes '+' as "_PLUS" or "PLUS" and may
/// leave out an active-low N ("JTRST" for the data sheet's NJTRST), so a port also matches a word of the pad's
/// data-sheet label, with or without its leading N. Returns (ports checked, disagreements).
pub fn check_bsdl(p: &Package, b: &Bsdl) -> (usize, Vec<String>) {
    let norm = |s: &str| s.to_ascii_uppercase().replace("_PLUS", "+").replace("PLUS", "+").replace('_', "");
    let mut n = 0;
    let mut bad = vec![];
    for (port, pins) in &b.pin_map {
        for pin in pins {
            n += 1;
            match p.by_number(pin) {
                None => bad.push(format!("{port}: the BSDL puts it on pad {pin}, which {} doesn't have", p.name)),
                Some(d) => {
                    let mut words: Vec<String> = d.label.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '+')).map(norm).collect();
                    words.extend(words.clone().iter().filter_map(|w| w.strip_prefix('N').map(str::to_string)));
                    if norm(&d.name) != norm(port) && !words.contains(&norm(port)) {
                        bad.push(format!("pad {pin}: the BSDL's {port}, the data sheet's {} ({})", d.name, d.label));
                    }
                }
            }
        }
    }
    (n, bad)
}

/// The package against the part file's pins: every io pad a pin of the part, every pin of the part on a pad
pub fn check_part(p: &Package, part: &crate::parts::PartFile) -> Vec<String> {
    let mut bad = vec![];
    let Some(pins) = part.pins.as_ref() else {
        return vec![format!("{}: the part file has no [pins]", part.part.name)];
    };
    for d in p.pad.iter().filter(|d| d.kind == Kind::Io) {
        if !pins.pin.iter().any(|x| x.name.eq_ignore_ascii_case(&d.name)) {
            bad.push(format!("pad {} ({}) is an io pad with no pin in the part file", d.n, d.name));
        }
    }
    for x in &pins.pin {
        if p.by_name(&x.name).is_empty() {
            bad.push(format!("{}: a pin of the part file that {} has no pad for", x.name, p.name));
        }
    }
    bad
}

/// The built-in packages, then any read from files
#[derive(Debug, Clone, Default)]
pub struct Set {
    pub packages: Vec<(String, Package)>,
}

impl Set {
    pub fn builtin() -> Result<Set, String> {
        let mut s = Set::default();
        for (name, text) in BUILTIN {
            s.packages.push((name.to_string(), Package::parse(text, name)?));
        }
        Ok(s)
    }

    pub fn for_part(&self, part: &str) -> Vec<&Package> {
        self.packages.iter().map(|(_, p)| p).filter(|p| p.part.eq_ignore_ascii_case(part)).collect()
    }

    /// The part's package: by name, or the only one it has
    pub fn pick(&self, part: &str, name: Option<&str>) -> Result<&Package, String> {
        let all = self.for_part(part);
        let names = || all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
        match name {
            Some(n) => all.iter().copied().find(|p| p.name.eq_ignore_ascii_case(n)).ok_or_else(|| format!("{part} has no package {n} (it has: {})", if all.is_empty() { "none".into() } else { names() })),
            None if all.len() == 1 => Ok(all[0]),
            None if all.is_empty() => Err(format!("no package file for {part}")),
            None => Err(format!("{part} has {} packages: --package one of {}", all.len(), names())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_packages_load_and_match_their_part_files() {
        let s = Set::builtin().unwrap();
        let parts = crate::parts::Set::builtin().unwrap();
        for (file, p) in &s.packages {
            let part = parts.get(&p.part).unwrap_or_else(|| panic!("{file}: no part {}", p.part));
            assert_eq!(check_part(p, &part.file), Vec::<String>::new(), "{file}");
        }
        assert_eq!(s.pick("stm32f42x", None).unwrap().pads, 144);
        assert_eq!(s.pick("stm32f40x", None).unwrap().pads, 100);
        assert_eq!(s.pick("mpc5606b", Some("LQFP144")).unwrap().pads, 144);
        assert!(s.pick("stm32f40x", Some("lqfp64")).unwrap_err().contains("it has: lqfp100"));
    }

    #[test]
    fn pads_the_data_sheets_and_the_trk_schematic_agree_on() {
        // DS8626 Table 7 LQFP100: PA13 72, PA14 76, PB3 89, BOOT0 94, VCAP_1 49
        let s = Set::builtin().unwrap();
        let f407 = s.pick("stm32f40x", None).unwrap();
        for (n, name) in [("72", "PA13"), ("76", "PA14"), ("89", "PB3"), ("94", "BOOT0"), ("49", "VCAP_1"), ("14", "NRST"), ("12", "PH0"), ("88", "PD7")] {
            assert_eq!(f407.by_number(n).unwrap().name, name, "F407 pad {n}");
        }
        // MPC5606BK LQFP144: the TRK schematic's PA0 on 16, PB11/PD12's pads carry the ADC1 supply
        let mpc = s.pick("mpc5606b", None).unwrap();
        assert_eq!(mpc.by_number("16").unwrap().name, "PA0");
        assert_eq!(mpc.by_number("81").unwrap().kind, Kind::Ground);
        assert_eq!(mpc.by_number("82").unwrap().kind, Kind::Supply);
        assert_eq!(mpc.by_number("21").unwrap().kind, Kind::Reset);
    }

    #[test]
    fn a_qfp_is_numbered_counter_clockwise_from_the_top_left() {
        let s = Set::builtin().unwrap();
        let p = s.pick("stm32f40x", None).unwrap();
        let l = layout(p);
        let at = |n: &str| l.iter().find(|x| x.n == n).unwrap().clone();
        let (a, b) = (at("1"), at("25"));
        assert_eq!((a.side, b.side), (Side::Left, Side::Left));
        assert!(a.y < b.y, "pad 1 is above pad 25");
        assert_eq!(at("26").side, Side::Bottom);
        assert!(at("26").x < at("50").x);
        assert_eq!(at("51").side, Side::Right);
        assert!(at("51").y > at("75").y, "the right side counts upward");
        assert_eq!(at("76").side, Side::Top);
        assert!(at("76").x > at("100").x, "the top counts right to left");
        // pitch 0.5: neighbours 0.5 mm apart, the leads outside the 14 mm body
        assert!((at("2").y - at("1").y - 0.5).abs() < 1e-9);
        assert!(a.x < -7.0);
    }

    #[test]
    fn bga_balls_skip_the_letters_jedec_leaves_out() {
        assert_eq!(bga_cell("A1"), Some((0, 0)));
        assert_eq!(bga_cell("H3"), Some((7, 2)));
        assert_eq!(bga_cell("J3"), Some((8, 2)), "no row I");
        assert_eq!(bga_cell("I3"), None);
        assert_eq!(bga_cell("AA1"), Some((20, 0)));
        let text = "format = 1\n[package]\nname = \"bga4\"\npart = \"x\"\noutline = \"bga\"\npads = 4\nbody_mm = 2.0\npitch_mm = 0.8\nrows = 2\ncols = 2\ncite = \"test\"\npad = [{ n = \"A1\", name = \"P0\", label = \"P0\", kind = \"io\" }, { n = \"A2\", name = \"VDD\", label = \"VDD\", kind = \"supply\" }, { n = \"B1\", name = \"VSS\", label = \"VSS\", kind = \"ground\" }, { n = \"B2\", name = \"P1\", label = \"P1\", kind = \"io\" }]\n";
        let p = Package::parse(text, "t").unwrap();
        let l = layout(&p);
        assert!((l[0].x + 0.4).abs() < 1e-9 && (l[0].y + 0.4).abs() < 1e-9);
        assert!(Package::parse(&text.replace("\"B2\"", "\"C2\""), "t").unwrap_err().contains("outside"));
    }

    #[test]
    fn a_bsdl_pin_map_is_checked_against_the_pads() {
        let s = Set::builtin().unwrap();
        let p = s.pick("stm32f40x", None).unwrap();
        // a hand-made BSDL with two ports right, one on the wrong pad, one by its JTAG name
        let b = Bsdl { pin_map: [("PA0".to_string(), vec!["23".to_string()]), ("PD7".to_string(), vec!["88".to_string()]), ("PD6".to_string(), vec!["88".to_string()]), ("JTCK".to_string(), vec!["76".to_string()]), ("JTRST".to_string(), vec!["90".to_string()]), ("VREFPLUS".to_string(), vec!["21".to_string()])].into_iter().collect(), ..Default::default() };
        let (n, bad) = check_bsdl(p, &b);
        assert_eq!(n, 6);
        assert_eq!(bad, ["pad 88: the BSDL's PD6, the data sheet's PD7 (PD7)"]);
    }
}
