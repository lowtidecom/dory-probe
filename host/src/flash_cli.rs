//! `dory flash`, `flash plan`, `flash verify`, `flash erase`: flash from the part file (flash.rs, docs/147 §147.6)

use crate::base_cli::connect;
use crate::cli::{Ctx, Fail};
use dory_probe::dap::{Dap, Transport};
use dory_probe::flash::{self, Plan, Target};
use dory_probe::parts::{Loaded, Origin};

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
    let t = Target::new(&l.file, path, routine.as_ref().map(|(n, b)| (n.as_str(), b.clone()))).map_err(|e| Fail::new("unsupported", e))?;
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
    let f = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let image = ctx.read_file(&f)?;
    let want = ctx.get("--commit").map(str::to_string);
    let (mut dap, mut d) = connect(ctx)?;
    let (l, t) = target(ctx, &mut dap)?;
    crate::part_cli::with_reads(ctx, &mut dap, Some(Some(l)), |ctx, dap| {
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
    let f = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let image = ctx.read_file(&f)?;
    let (mut dap, mut d) = connect(ctx)?;
    let (l, t) = target(ctx, &mut dap)?;
    crate::part_cli::with_reads(ctx, &mut dap, Some(Some(l)), |ctx, dap| {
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
    let f = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let image = ctx.read_file(&f)?;
    let (mut dap, mut d) = connect(ctx)?;
    let (l, t) = target(ctx, &mut dap)?;
    crate::part_cli::with_reads(ctx, &mut dap, Some(Some(l)), |ctx, dap| {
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
    let addrs = ctx.nums("ADDR");
    let (mut dap, _d) = connect(ctx)?;
    let (l, t) = target(ctx, &mut dap)?;
    crate::part_cli::with_reads(ctx, &mut dap, Some(Some(l)), |ctx, dap| {
        let r = flash::erase_cortexm(dap, &t, &addrs)?;
        for (a, s) in &r {
            ctx.say(format!("{a:#010x} erased in {s:.2} s"));
        }
        ctx.put("erased", r.iter().map(|(a, s)| serde_json::json!({"addr": format!("{a:#010x}"), "erase_s": s})).collect::<Vec<_>>());
        Ok(())
    })
}
