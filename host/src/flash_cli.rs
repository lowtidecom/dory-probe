//! `dory flash`, `flash plan`, `flash verify`, `flash erase`, `flash crc`: flash from the part file (docs/147 §147.6).
//! A Cortex-M over SWD through its routine's FLM entry points (flash.rs); an e200 over JTAG and its OnCE through the
//! routine of flash_mpc56.rs, the modules, areas and censorship words from the part file's `[flash]` (step 5); an
//! e200 with a C55 flash (the MPC5777C's `[flash_c55]`) from the host over Nexus (flash_c55.rs). Which one:
//! `--part`, else the JTAG chain when an e200 part file names it, else SWD as before.

use crate::base_cli::connect;
use crate::cli::{Ctx, Fail};
use crate::e200_cli as e2;
use dory_probe::dap::{Dap, Transport};
use dory_probe::flash::{self, Plan, Target};
use dory_probe::flash_c55::C55;
use dory_probe::flash_mpc56::C90;
use dory_probe::parts::{Arch, Loaded, Origin};

/// The flags only an e200's flash takes
const E200_ONLY: &[&str] = &["--read-verify", "--reset-after", "--no-reset", "--shadow", "--i-understand-censorship", "--i-accept-debug-lockout", "--i-understand-otp", "--tlr", "--slow"];

/// An e200's flash: an MPC56xx's C90LC through the routine, or a C55 from the host
enum E200 {
    C90(C90),
    C55(C55),
}

/// The flags a C55 write refuses: there is no shadow sector, censorship word or OTP area it writes, and every byte
/// it touches is read back anyway
const NOT_C55: &[&str] = &["--shadow", "--i-understand-censorship", "--i-accept-debug-lockout", "--i-understand-otp", "--read-verify"];

fn c55_only(ctx: &Ctx, c: &C55) -> Result<(), Fail> {
    match NOT_C55.iter().find(|f| ctx.has(f)) {
        Some(f) => Err(Fail::usage(format!("{f} is an MPC56xx's (the C90LC's shadow sector, OTP and CRC check); {}'s C55 writes user blocks only and reads every byte back", c.part))),
        None => Ok(()),
    }
}

/// The e200 part to flash, when the target is one: `--part` naming an e200 part, or a JTAG chain that an e200 part
/// file names. None for anything else, which goes on over SWD. Refused when only the OnCE TAP answers.
fn e200(ctx: &mut Ctx) -> Result<Option<E200>, Fail> {
    let set = dory_probe::parts::active();
    if let Some(n) = ctx.get("--part").map(str::to_string) {
        return match set.get(&n) {
            Some(l) if l.file.part.arch == Arch::E200 => {
                let l = crate::part_cli::pick_jtag(ctx, &[])?.unwrap_or(l);
                flash_of(l).map(Some)
            }
            _ => Ok(None),
        };
    }
    // the chain's IDCODEs, JTAG only: SWD is tried on what isn't an e200 (G7065's order)
    let ids: Vec<u32> = {
        let (mut dap, _) = ctx.bench.dap_usb()?;
        match dory_probe::scan(&mut dap, dory_probe::ScanOptions { jtag: true, swd: false, ..Default::default() }) {
            Ok(dory_probe::Scan { jtag: Some(Ok(c)), .. }) => c.taps.iter().filter_map(|t| t.idcode).collect(),
            _ => vec![],
        }
    };
    if !ids.iter().any(|&i| set.is_e200(i)) {
        return Ok(None);
    }
    if !ids.iter().any(|&i| set.by_idcode(i).is_some()) {
        let ids: Vec<String> = ids.iter().map(|i| format!("{i:#010x}")).collect();
        return Err(Fail::new("target_fault", format!("only the e200's OnCE TAP answers ({}): the JTAGC is handed over and nothing gives it back but a power cycle (G7032); nothing written", ids.join(", "))).hint("power-cycle the board, then dory scan --jtag-only"));
    }
    let l = crate::part_cli::pick_jtag(ctx, &ids)?.ok_or_else(|| crate::part_cli::none("the JTAG chain"))?;
    flash_of(l).map(Some)
}

fn flash_of(l: &Loaded) -> Result<E200, Fail> {
    let r = if l.file.flash_c55.is_some() { C55::from_part(&l.file).map(E200::C55) } else { C90::from_loaded(l).map(E200::C90) };
    r.map_err(|e| Fail::new("unsupported", format!("{}: {e}", l.path)))
}

/// A Cortex-M's run: the e200's flags are refused, not ignored
fn cortexm_only(ctx: &Ctx) -> Result<(), Fail> {
    match E200_ONLY.iter().find(|f| ctx.has(f)) {
        Some(f) => Err(Fail::usage(format!("{f} is an e200's (the MPC56xx flash); this target is a Cortex-M"))),
        None => Ok(()),
    }
}

/// An e200's run: the Cortex-M's options are refused
fn e200_only(ctx: &Ctx) -> Result<(), Fail> {
    match ["--commit", "--routine", "--vdd"].iter().find(|f| ctx.has(f)) {
        Some(f) => Err(Fail::usage(format!("{f} is a Cortex-M's (an FLM routine, a plan's hash, the supply that picks the routine); on an e200 dory flash plans and checks as it writes"))),
        None => Ok(()),
    }
}

/// The part over SWD, and its flash target (with `--routine FILE`, that routine instead of the part file's)
fn target<T: Transport>(ctx: &mut Ctx, dap: &mut Dap<T>) -> Result<(&'static Loaded, Target<'static>), Fail> {
    let (l, seen) = crate::part_cli::pick_swd(ctx, dap)?;
    let l = l.ok_or_else(|| crate::part_cli::none(&seen))?;
    let routine = match ctx.get("--routine").map(str::to_string) {
        Some(p) => {
            let b = ctx.read_file(&p)?;
            let name = std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(p.clone());
            Some((name, b))
        }
        None => None,
    };
    let path = (l.origin == Origin::External).then_some(l.path.as_str());
    let t = Target::new(&l.file, path, routine.as_ref().map(|(n, b)| (n.as_str(), b.clone())), ctx.num("--vdd")).map_err(|e| Fail::new("unsupported", e))?;
    Ok((l, t))
}

fn say_plan(ctx: &mut Ctx, p: &Plan) {
    ctx.say(format!(
        "{} bytes at {:#010x}, {} with {}{}: plan {}",
        p.bytes,
        p.addr,
        p.part,
        p.routine,
        p.size_kb.map(|k| format!(" ({k} KB of flash)")).unwrap_or_default(),
        p.hash
    ));
    ctx.say(format!("  routine {}", p.routine_why));
    for s in &p.sectors {
        ctx.say(format!(
            "  {:#010x} {:>6} KB  {}{}",
            s.addr,
            s.size / 1024,
            s.action,
            if s.blank_pages > 0 && s.action != "skip" { format!(" ({} blank pages left out)", s.blank_pages) } else { String::new() }
        ));
    }
    ctx.say(format!("  {} sectors erased, {} bytes programmed", p.erase, p.program_bytes));
    ctx.put("plan", p);
}

/// `dory flash FILE ADDR [--commit HASH]`
pub fn write(ctx: &mut Ctx) -> Result<(), Fail> {
    if let Some(c) = e200(ctx)? {
        e200_only(ctx)?;
        return match c {
            E200::C90(c) => e2::flash_write(ctx, &c),
            E200::C55(c) => c55_only(ctx, &c).and_then(|_| e2::c55_flash_write(ctx, &c)),
        };
    }
    cortexm_only(ctx)?;
    let f = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let image = ctx.read_file(&f)?;
    let want = ctx.get("--commit").map(str::to_string);
    let (mut dap, mut d) = connect(ctx)?;
    let (l, mut t) = target(ctx, &mut dap)?;
    t.progress = ctx.events.clone();
    crate::part_cli::with_flash(ctx, &mut dap, l, |ctx, dap| {
        let t0 = dory_probe::clock::Instant::now();
        let (p, r) = flash::flash_cortexm(dap, &mut *d, &t, at, &image, want.as_deref())?;
        say_plan(ctx, &p);
        ctx.say(format!("done in {:.2} s (read {:.2}, erase {:.2}, program {:.2}, verify {:.2}); {} bytes written", t0.elapsed().as_secs_f64(), r.read_s, r.erase_s, r.program_s, r.verify_s, r.bytes_written));
        ctx.put("report", &r);
        Ok(())
    })
}

/// `dory flash plan FILE ADDR`: what a write would do, and its hash, with nothing written and the core left running
pub fn plan(ctx: &mut Ctx) -> Result<(), Fail> {
    match e200(ctx)? {
        Some(E200::C55(c)) => return e2::c55_flash_plan(ctx, &c),
        Some(E200::C90(_)) => return Err(Fail::new("unsupported", "dory flash plan on an MPC56xx: its plan reads each sector's CRC-32 with the routine, which halts the core").hint("dory flash FILE ADDR plans the same way as it writes, and skips what is already there")),
        None => {}
    }
    cortexm_only(ctx)?;
    let f = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let image = ctx.read_file(&f)?;
    let (mut dap, mut d) = connect(ctx)?;
    let (l, t) = target(ctx, &mut dap)?;
    crate::part_cli::with_flash(ctx, &mut dap, l, |ctx, dap| {
        let kb = flash::size_kb(dap, t.part)?;
        let tt = flash::touched(&t.part.flash_sectors(kb), at, image.len() as u32).map_err(|e| Fail::new("refused_by_policy", e))?;
        let span: u32 = tt.iter().map(|s| s.1).sum();
        let old = flash::read_bytes(&mut *d, tt[0].0, span)?;
        let p = flash::plan(&t, kb, at, &image, &old).map_err(|e| Fail::new("refused_by_policy", e))?;
        say_plan(ctx, &p);
        ctx.say(format!("nothing written; to write it: dory flash {f} {at:#010x} --commit {}", p.hash));
        Ok(())
    })
}

/// `dory flash verify FILE ADDR`: the flash against a file, read with the core left running
pub fn verify(ctx: &mut Ctx) -> Result<(), Fail> {
    if let Some(c) = e200(ctx)? {
        e200_only(ctx)?;
        return match c {
            E200::C90(c) => e2::flash_verify(ctx, &c),
            E200::C55(c) => e2::c55_flash_verify(ctx, &c),
        };
    }
    cortexm_only(ctx)?;
    let f = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let image = ctx.read_file(&f)?;
    let (mut dap, mut d) = connect(ctx)?;
    let (l, t) = target(ctx, &mut dap)?;
    crate::part_cli::with_flash(ctx, &mut dap, l, |ctx, dap| {
        let kb = flash::size_kb(dap, t.part)?;
        flash::touched(&t.part.flash_sectors(kb), at, image.len() as u32).map_err(|e| Fail::new("refused_by_policy", e))?;
        let start = at & !3;
        let end = (at + image.len() as u32 + 3) & !3;
        let got = flash::read_bytes(&mut *d, start, end - start)?;
        let got = &got[(at - start) as usize..(at - start) as usize + image.len()];
        let diffs: Vec<usize> = got.iter().zip(&image).enumerate().filter(|(_, (a, b))| a != b).map(|(k, _)| k).collect();
        ctx.put("same", diffs.is_empty());
        ctx.put("bytes_differ", diffs.len());
        if let Some(&k) = diffs.first() {
            ctx.say(format!("{} of {} bytes differ, the first at {:#010x} ({:#04x}, the file {:#04x})", diffs.len(), image.len(), at + k as u32, got[k], image[k]));
            ctx.findings.push(format!("the flash at {at:#010x} isn't {f}"));
        } else {
            ctx.say(format!("{} bytes at {at:#010x} are the file's", image.len()));
        }
        Ok(())
    })
}

/// `dory flash erase ADDR..`: whole sectors, by their start addresses
pub fn erase(ctx: &mut Ctx) -> Result<(), Fail> {
    if let Some(c) = e200(ctx)? {
        e200_only(ctx)?;
        return match c {
            E200::C90(c) => e2::flash_erase(ctx, &c),
            E200::C55(c) => c55_only(ctx, &c).and_then(|_| e2::c55_flash_erase(ctx, &c)),
        };
    }
    cortexm_only(ctx)?;
    let addrs = ctx.nums("ADDR");
    let (mut dap, _d) = connect(ctx)?;
    let (l, t) = target(ctx, &mut dap)?;
    crate::part_cli::with_flash(ctx, &mut dap, l, |ctx, dap| {
        let r = flash::erase_cortexm(dap, &t, &addrs)?;
        for (a, s) in &r {
            ctx.say(format!("{a:#010x} erased in {s:.2} s"));
        }
        ctx.put("erased", r.iter().map(|(a, s)| serde_json::json!({"addr": format!("{a:#010x}"), "erase_s": s})).collect::<Vec<_>>());
        Ok(())
    })
}

/// `dory flash crc BYTES --at ADDR`: the target's CRC-32 of a range, by the e200 routine
pub fn crc(ctx: &mut Ctx) -> Result<(), Fail> {
    match e200(ctx)? {
        Some(E200::C90(c)) => e2::flash_crc(ctx, &c),
        Some(E200::C55(c)) => Err(Fail::new("unsupported", format!("dory flash crc runs the MPC56xx routine's CRC-32; {}'s C55 has no routine", c.part)).hint("dory flash verify FILE ADDR reads it over Nexus, the core left running")),
        None => Err(Fail::new("unsupported", "dory flash crc runs an e200 routine's CRC-32, and no e200 part file names this target").hint("dory flash verify FILE ADDR on a Cortex-M")),
    }
}
