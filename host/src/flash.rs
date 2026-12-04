//! `dory flash`: flash programming from a part file (dulse-design docs/147 §147.6). The part file gives the sectors
//! (`[memory] flash`) and a routine with FLM's entry points (`[flash] routine`, read by flm.rs); nothing here knows a
//! part. The steps, for every part:
//!
//! 1. Read what the touched sectors hold now (the engine's fast read on a Cortex-M).
//! 2. Plan with flashplan.rs: skip a sector that already holds its new contents, only erase one whose new contents
//!    are blank, program a blank one without erasing, leave out the pages that are all 0xFF. A partly covered
//!    sector keeps the rest of what it holds. The plan has a hash over what it was made from, so `--commit HASH`
//!    refuses when the flash or the file changed in between (docs/148 §148.5).
//! 3. Load the routine into `[flash] ram`, then `Init(fnc 1)`, `EraseSector` per planned sector, `UnInit(1)`,
//!    `Init(fnc 2)`, `ProgramPage` from two buffers (the engine fills one while the core programs the other),
//!    `UnInit(2)`.
//! 4. Read the sectors back and compare.
//!
//! A call is the way pyOCD and probe-rs call a vendor's FLM: r0-r2 the arguments, r9 the static base (PrgData),
//! SP above the routine, LR at a BKPT the host put at the start of the RAM, the result in r0 when the core halts
//! there. So ST's own FLM from a CMSIS pack loads the same way ours does (`--routine FILE`).

use crate::adi::DP_SELECT;
use crate::clock::Instant;
use crate::cortexm::*;
use crate::dap::{Access, Dap, Error, Transport};
use crate::engine::{self, transfer, Script, CSW_WORD_INC, NO_EMIT};
use crate::flashplan::{self, Action, Current, Outside, Sector};
use crate::flm::Flm;
use crate::link::Link;
use crate::parts::{PartFile, RamUse};
use serde::Serialize;
use std::time::Duration;

/// `bkpt #0; b .`: LR points here, so a routine's return halts the core
pub const BKPT_WORD: u32 = 0xE7FE_BE00;
/// The routine's stack
const STACK: u32 = 0x400;
/// The most one buffer holds (the old flash-f4 used two of 16 KB)
const BUF_MAX: u32 = 16 * 1024;

/// Where things go in `[flash] ram`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RamLayout {
    #[serde(serialize_with = "crate::hex::u32")]
    pub bkpt: u32,
    /// PrgCode is loaded here
    #[serde(serialize_with = "crate::hex::u32")]
    pub load: u32,
    /// r9: where PrgData is
    #[serde(serialize_with = "crate::hex::u32")]
    pub sb: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub stack_top: u32,
    pub bufs: [u32; 2],
    /// bytes in each buffer: a whole number of the routine's pages
    pub buf_size: u32,
    /// the routine's page (FlashDevice szPage): one ProgramPage call each
    pub page: u32,
}

impl RamLayout {
    pub fn new(ram: RamUse, flm: &Flm) -> Result<RamLayout, String> {
        let page = flm.device.sz_page.max(4);
        let load = ram.base + 0x20;
        let img = (flm.image.len() as u32 + 7) & !7;
        let stack_top = (load + img + STACK + 7) & !7;
        // the buffers on 1 KB boundaries: the engine's block writes are 1 KB each, and the MEM-AP's TAR wraps
        // inside its 1 KB block (ADIv5), so a block that crossed one would land at the wrong address
        let buf0 = (stack_top + 0x3FF) & !0x3FF;
        let end = ram.base as u64 + ram.size as u64;
        let room = end.saturating_sub(buf0 as u64);
        // a whole number of pages, and of 1 KB so the second buffer starts on a boundary too
        let gcd = |mut a: u32, mut b: u32| {
            while b != 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        let unit = page / gcd(page, 0x400) * 0x400;
        let mut buf_size = if unit >= BUF_MAX { unit } else { BUF_MAX / unit * unit };
        while buf_size > unit && 2 * buf_size as u64 > room {
            buf_size -= unit;
        }
        if 2 * buf_size as u64 > room {
            return Err(format!("{:#x} bytes at {:#010x}: too small for the routine ({:#x} bytes), its stack and two {:#x}-byte pages", ram.size, ram.base, flm.image.len(), page));
        }
        Ok(RamLayout { bkpt: ram.base, load, sb: load + flm.data_off, stack_top, bufs: [buf0, buf0 + buf_size], buf_size, page })
    }
}

/// A part ready to flash: its file, its routine, where the routine goes
pub struct Target<'a> {
    pub part: &'a PartFile,
    /// the routine's file name, for the plan and the report
    pub routine: String,
    pub routine_sha256: String,
    pub flm: Flm,
    pub ram: RamLayout,
    /// Why this routine, in words: the supply against each routine's VDD range (docs/147 `[flash]`), or the file given
    pub routine_why: String,
    /// Each sector's erase, each buffer's program and each sector's verify as they happen (a session's events: the
    /// page's progress bar, docs/152 §152.3 item 1); none outside a session
    pub progress: Option<std::rc::Rc<dyn Fn(serde_json::Value)>>,
}

impl<'a> Target<'a> {
    /// The part's `[flash]`, its routine for a supply of `vdd` mV (else the part file's; [`PartFile::pick_routine`]),
    /// or `routine`, a file the user gave (a vendor's FLM)
    pub fn new(part: &'a PartFile, part_path: Option<&str>, routine: Option<(&str, Vec<u8>)>, vdd: Option<u32>) -> Result<Target<'a>, String> {
        let f = part.flash.as_ref().ok_or_else(|| format!("{}: the part file has no [flash] section: dory can't flash it yet", part.part.name))?;
        let (name, bytes, why) = match routine {
            Some((n, b)) => (n.to_string(), b, format!("{n}: the routine given (--routine), not the part file's")),
            None => {
                let n = part.pick_routine(vdd)?;
                let b = crate::parts::routine_named(&n, part_path)?;
                let why = match f.vdd_mv {
                    None => format!("{n}: the part file's only routine"),
                    Some(r) => {
                        let (v, said) = match vdd {
                            Some(v) => (v, "--vdd"),
                            None => (f.supply_mv.unwrap_or(0), "the part file's supply_mv"),
                        };
                        let all: Vec<String> = std::iter::once((&f.routine, r)).chain(f.alt.iter().map(|a| (&a.routine, a.vdd_mv))).map(|(a, r)| format!("{a} {}-{} mV", r[0], r[1])).collect();
                        format!("{n}: a {v} mV supply ({said}) is in its range, the first that fits of {}", all.join(", "))
                    }
                };
                (n, b, why)
            }
        };
        let flm = Flm::parse(&bytes).map_err(|e| format!("routine {name}: {e}"))?;
        part.check_routine(&flm).map_err(|e| format!("{}: {e}", part.part.name))?;
        let ram = RamLayout::new(f.ram, &flm)?;
        Ok(Target { part, routine: name, routine_sha256: crate::e200_trace::sha256(&bytes), flm, ram, routine_why: why, progress: None })
    }

    fn progress(&self, v: serde_json::Value) {
        if let Some(f) = &self.progress {
            f(v)
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SectorOut {
    #[serde(serialize_with = "crate::hex::u32")]
    pub addr: u32,
    pub size: u32,
    /// "skip", "erase", "program" (blank: no erase), "erase+program"
    pub action: &'static str,
    pub blank_pages: u32,
    #[serde(serialize_with = "crate::hex::u32")]
    pub crc_now: u32,
}

/// What a write will do, before anything is written
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub part: String,
    pub routine: String,
    /// why that routine (not in the hash: the routine's own bytes are)
    pub routine_why: String,
    #[serde(serialize_with = "crate::hex::u32")]
    pub addr: u32,
    pub bytes: u32,
    pub image_sha256: String,
    /// FLASH_SIZE or the like, when the part file names one
    pub size_kb: Option<u32>,
    pub sectors: Vec<SectorOut>,
    pub erase: u32,
    pub program_bytes: u64,
    /// over the part, the routine, the address, the image, the sectors' contents now and the actions
    pub hash: String,
    #[serde(skip)]
    writes: Vec<(u32, u32)>,
    #[serde(skip)]
    first: u32,
    #[serde(skip)]
    new: Vec<u8>,
}

fn action_name(a: &Action) -> &'static str {
    match a {
        Action::Skip => "skip",
        Action::EraseOnly => "erase",
        Action::ProgramOnly => "program",
        Action::EraseProgram => "erase+program",
    }
}

/// The sectors `addr..addr+len` touches, which must cover it with no gap
pub fn touched(sectors: &[(u32, u32)], addr: u32, len: u32) -> Result<Vec<(u32, u32)>, String> {
    let end = addr as u64 + len as u64;
    if len == 0 {
        return Err("nothing to write".into());
    }
    let t: Vec<(u32, u32)> = sectors.iter().copied().filter(|&(a, n)| (a as u64) < end && a as u64 + n as u64 > addr as u64).collect();
    let mut at = addr as u64;
    for &(a, n) in &t {
        if a as u64 > at {
            break;
        }
        at = at.max(a as u64 + n as u64);
    }
    if t.is_empty() || at < end {
        let (lo, hi) = (sectors.first().map(|s| s.0).unwrap_or(0), sectors.last().map(|s| s.0 as u64 + s.1 as u64).unwrap_or(0));
        return Err(format!("{addr:#010x}..{end:#010x} is not inside the part's flash ({lo:#010x}-{:#010x})", hi.saturating_sub(1)));
    }
    Ok(t)
}

/// Plan a write from what the touched sectors hold now (`old`, from the first touched sector)
pub fn plan(t: &Target, size_kb: Option<u32>, addr: u32, image: &[u8], old: &[u8]) -> Result<Plan, String> {
    let f = t.part.flash.as_ref().unwrap();
    let sectors = t.part.flash_sectors(size_kb);
    let tt = touched(&sectors, addr, image.len() as u32)?;
    let first = tt[0].0;
    let span: u32 = tt.iter().map(|s| s.1).sum();
    if old.len() != span as usize {
        return Err(format!("read {} bytes of the sectors, wanted {span}", old.len()));
    }
    let layout: Vec<Sector> = tt.iter().map(|&(a, n)| Sector { addr: a, size: n }).collect();
    let p = flashplan::plan(&layout, Current::Bytes(old), addr, image, f.page, Outside::Keep).map_err(|e| format!("flash plan: {e:?}"))?;
    let mut new = old.to_vec();
    new[(addr - first) as usize..(addr - first) as usize + image.len()].copy_from_slice(image);
    let mut out = vec![];
    let mut writes = vec![];
    let mut key = format!("{}|{}|{:x}|{}|", t.part.part.name, t.routine_sha256, addr, crate::e200_trace::sha256(image));
    for (sp, &(a, n)) in p.sectors.iter().zip(&tt) {
        let off = (a - first) as usize;
        let crc_now = flashplan::crc32(&old[off..off + n as usize]);
        out.push(SectorOut { addr: a, size: n, action: action_name(&sp.action), blank_pages: sp.blank_pages, crc_now });
        key += &format!("{a:x}+{n:x}:{crc_now:08x}:{};", action_name(&sp.action));
        writes.extend(sp.writes.iter().copied());
    }
    let erase = out.iter().filter(|s| s.action.starts_with("erase")).count() as u32;
    let program_bytes = writes.iter().map(|w| w.1 as u64).sum();
    let hash = crate::e200_trace::sha256(key.as_bytes())[..16].to_string();
    Ok(Plan { part: t.part.part.name.clone(), routine: t.routine.clone(), routine_why: t.routine_why.clone(), addr, bytes: image.len() as u32, image_sha256: crate::e200_trace::sha256(image), size_kb, sectors: out, erase, program_bytes, hash, writes, first, new })
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Report {
    pub hash: String,
    pub sectors_same: Vec<String>,
    pub sectors_erase_only: Vec<String>,
    pub sectors_programmed: Vec<String>,
    /// programmed without an erase: they were blank
    pub sectors_program_only: Vec<String>,
    pub bytes_written: u64,
    pub blank_pages_left_out: u32,
    pub read_s: f64,
    pub erase_s: f64,
    pub program_s: f64,
    pub verify_s: f64,
}

// ------------------------------------------------------------------ Cortex-M

/// The flash size the part file's `size_kb` read gives, if it names one
pub fn size_kb<T: Transport>(dap: &mut Dap<T>, part: &PartFile) -> Result<Option<u32>, Error> {
    match part.flash.as_ref().and_then(|f| f.size_kb.as_ref()) {
        Some(s) => Ok(Some(s.decode(read32(dap, s.addr)?))),
        None => Ok(None),
    }
}

/// `n` bytes from `addr` (both word aligned) through the engine's fast read
pub fn read_bytes(d: &mut dyn Link, addr: u32, n: u32) -> Result<Vec<u8>, Error> {
    let mut s = Script::new();
    engine::read_script(&mut s, 0, addr, n / 4, false);
    let mut out = vec![];
    for r in crate::doctor::run_collect(d, &s.0)? {
        for w in engine::block_words(&r)? {
            out.extend(w.to_le_bytes());
        }
    }
    Ok(out)
}

/// Fill target RAM through the engine: 1 KB block writes in one script
fn fill(d: &mut dyn Link, at: u32, words: &[u32]) -> Result<(), Error> {
    let mut s = Script::new();
    s.dap(NO_EMIT, &transfer(&[Access::DpWrite(DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD_INC)]));
    for (k, chunk) in words.chunks(256).enumerate() {
        s.dap(NO_EMIT, &transfer(&[Access::ApWrite(0x4, at + 1024 * k as u32)]));
        let mut cmd = vec![0x06, 0];
        cmd.extend((chunk.len() as u16).to_le_bytes());
        cmd.push(Access::ApWrite(0xC, 0).request_byte());
        for w in chunk {
            cmd.extend(w.to_le_bytes());
        }
        // emit the block write's response, to see its status
        s.dap(0, &cmd);
    }
    for r in crate::doctor::run_collect(d, &s.0)? {
        if r.len() < 4 || r[3] & 0x07 != 1 {
            return Err(Error::Transport(format!("buffer write at {at:#010x} failed: {r:02x?}")));
        }
    }
    Ok(())
}

fn words_of(b: &[u8]) -> Vec<u32> {
    b.chunks(4)
        .map(|c| {
            let mut w = [0xFFu8; 4];
            w[..c.len()].copy_from_slice(c);
            u32::from_le_bytes(w)
        })
        .collect()
}

/// Put the BKPT and the routine in RAM and read the routine back
pub fn load<T: Transport>(dap: &mut Dap<T>, t: &Target) -> Result<(), Error> {
    write32(dap, t.ram.bkpt, BKPT_WORD)?;
    let w = words_of(&t.flm.image);
    write_words(dap, t.ram.load, &w)?;
    if read_words(dap, t.ram.load, w.len())? != w || read32(dap, t.ram.bkpt)? != BKPT_WORD {
        return Err(Error::Transport(format!("the routine didn't read back at {:#010x}", t.ram.load)));
    }
    Ok(())
}

/// Start an entry point (`entry`, an offset in PrgCode) with up to four arguments
pub fn start<T: Transport>(dap: &mut Dap<T>, t: &Target, entry: u32, args: &[u32]) -> Result<(), Error> {
    for (i, a) in args.iter().enumerate() {
        write_reg(dap, i as u16, *a)?;
    }
    write_reg(dap, 9, t.ram.sb)?;
    write_reg(dap, REG_SP, t.ram.stack_top)?;
    write_reg(dap, REG_LR, t.ram.bkpt | 1)?;
    write_reg(dap, REG_PC, t.ram.load + entry)?;
    write_reg(dap, REG_XPSR, 1 << 24)?;
    write32(dap, DFSR, 0x1F)?;
    resume(dap)
}

/// Wait for the routine to come back to the BKPT; its r0. A routine still running at `timeout` is halted.
pub fn wait<T: Transport>(dap: &mut Dap<T>, t: &Target, what: &str, timeout: Duration) -> Result<u32, Error> {
    let t0 = Instant::now();
    while read32(dap, DHCSR)? & S_HALT == 0 {
        if t0.elapsed() > timeout {
            halt(dap)?;
            let pc = read_reg(dap, REG_PC)?;
            return Err(Error::Transport(format!("{what}: the routine didn't come back in {timeout:?} (halted at pc {pc:#010x})")));
        }
    }
    let pc = read_reg(dap, REG_PC)?;
    if pc & !1 != t.ram.bkpt {
        return Err(Error::Transport(format!("{what}: the core stopped at pc {pc:#010x}, not the BKPT at {:#010x} (a fault in the routine?)", t.ram.bkpt)));
    }
    read_reg(dap, 0)
}

fn call<T: Transport>(dap: &mut Dap<T>, t: &Target, what: &str, entry: u32, args: &[u32], timeout: Duration) -> Result<u32, Error> {
    start(dap, t, entry, args)?;
    wait(dap, t, what, timeout)
}

fn ms(n: u32) -> Duration {
    Duration::from_millis(n.max(100) as u64 + 1000)
}

fn check_rc(what: &str, rc: u32) -> Result<(), Error> {
    if rc != 0 {
        return Err(Error::Transport(format!("{what} returned {rc:#x}")));
    }
    Ok(())
}

/// Init(addr, clk, fnc) if the routine has one
fn init<T: Transport>(dap: &mut Dap<T>, t: &Target, fnc: u32) -> Result<(), Error> {
    if let Some(e) = t.flm.entries.init {
        let clk = t.part.flash.as_ref().map(|f| f.clock_hz).unwrap_or(0);
        let rc = call(dap, t, "Init", e, &[t.flm.device.dev_adr, clk, fnc], Duration::from_secs(2))?;
        check_rc(&format!("Init(fnc {fnc})"), rc)?;
    }
    Ok(())
}

fn uninit<T: Transport>(dap: &mut Dap<T>, t: &Target, fnc: u32) -> Result<(), Error> {
    if let Some(e) = t.flm.entries.uninit {
        let rc = call(dap, t, "UnInit", e, &[fnc], Duration::from_secs(2))?;
        check_rc(&format!("UnInit(fnc {fnc})"), rc)?;
    }
    Ok(())
}

/// The part's size, the sectors `image` touches read, and the plan. The core is reset and halted first.
pub fn plan_cortexm<T: Transport>(dap: &mut Dap<T>, d: &mut dyn Link, t: &Target, addr: u32, image: &[u8]) -> Result<(Plan, f64), Error> {
    let kb = size_kb(dap, t.part)?;
    let sectors = t.part.flash_sectors(kb);
    let tt = touched(&sectors, addr, image.len() as u32).map_err(Error::Refused)?;
    let first = tt[0].0;
    let span: u32 = tt.iter().map(|s| s.1).sum();
    reset_halt(dap)?;
    let t0 = Instant::now();
    let old = read_bytes(d, first, span)?;
    let read_s = t0.elapsed().as_secs_f64();
    let p = plan(t, kb, addr, image, &old).map_err(Error::Refused)?;
    Ok((p, read_s))
}

/// Carry out a plan made by [`plan_cortexm`] in this connection (the core still halted)
pub fn commit_cortexm<T: Transport>(dap: &mut Dap<T>, d: &mut dyn Link, t: &Target, p: &Plan) -> Result<Report, Error> {
    let mut rep = Report { hash: p.hash.clone(), ..Default::default() };
    let to_erase = ms(t.flm.device.to_erase);
    let to_prog = ms(t.flm.device.to_prog);
    let name = |s: &SectorOut| format!("{:#010x}", s.addr);
    for s in &p.sectors {
        rep.blank_pages_left_out += s.blank_pages;
        match s.action {
            "skip" => rep.sectors_same.push(name(s)),
            "erase" => rep.sectors_erase_only.push(name(s)),
            "program" => rep.sectors_program_only.push(name(s)),
            _ => rep.sectors_programmed.push(name(s)),
        }
    }
    if p.erase == 0 && p.writes.is_empty() {
        return Ok(rep);
    }
    load(dap, t)?;
    // erase
    let t0 = Instant::now();
    if p.erase > 0 {
        init(dap, t, 1)?;
        let n = p.sectors.iter().filter(|s| s.action.starts_with("erase")).count();
        for (k, s) in p.sectors.iter().filter(|s| s.action.starts_with("erase")).enumerate() {
            t.progress(serde_json::json!({"kind": "flash", "phase": "erase", "addr": format!("{:#010x}", s.addr), "size": s.size, "done": k, "of": n}));
            let rc = call(dap, t, &format!("EraseSector({:#010x})", s.addr), t.flm.entries.erase_sector, &[s.addr], to_erase)?;
            check_rc(&format!("EraseSector({:#010x})", s.addr), rc)?;
        }
        uninit(dap, t, 1)?;
    }
    rep.erase_s = t0.elapsed().as_secs_f64();
    // program the plan's writes, a buffer at a time, one ProgramPage call per page
    let t0 = Instant::now();
    let mut chunks: Vec<(u32, Vec<u32>)> = vec![];
    for &(a, n) in &p.writes {
        let mut off = a;
        while off < a + n {
            let len = (a + n - off).min(t.ram.buf_size);
            let bytes = &p.new[(off - p.first) as usize..(off - p.first + len) as usize];
            chunks.push((off, words_of(bytes)));
            rep.bytes_written += len as u64;
            off += len;
        }
    }
    if !chunks.is_empty() {
        init(dap, t, 2)?;
        fill(d, t.ram.bufs[0], &chunks[0].1)?;
        for i in 0..chunks.len() {
            let (dst, c) = &chunks[i];
            t.progress(serde_json::json!({"kind": "flash", "phase": "program", "addr": format!("{dst:#010x}"), "size": c.len() * 4, "done": i, "of": chunks.len()}));
            let buf = t.ram.bufs[i % 2];
            let len = c.len() as u32 * 4;
            let mut done = 0;
            while done < len {
                let n = (len - done).min(t.ram.page);
                let what = format!("ProgramPage({:#010x}, {n:#x})", dst + done);
                start(dap, t, t.flm.entries.program_page, &[dst + done, n, buf + done])?;
                if done == 0 {
                    if let Some((_, next)) = chunks.get(i + 1) {
                        fill(d, t.ram.bufs[(i + 1) % 2], next)?;
                    }
                }
                let rc = wait(dap, t, &what, to_prog)?;
                check_rc(&what, rc)?;
                done += n;
            }
        }
        uninit(dap, t, 2)?;
    }
    rep.program_s = t0.elapsed().as_secs_f64();
    // verify the sectors erased or programmed (a skipped one was just read and matched)
    let t0 = Instant::now();
    for s in p.sectors.iter().filter(|s| s.action != "skip") {
        t.progress(serde_json::json!({"kind": "flash", "phase": "verify", "addr": format!("{:#010x}", s.addr), "size": s.size}));
        let off = (s.addr - p.first) as usize;
        let want = &p.new[off..off + s.size as usize];
        let got = read_bytes(d, s.addr, s.size)?;
        if got != want {
            let k = got.iter().zip(want).position(|(x, y)| x != y).unwrap_or(0);
            return Err(Error::Transport(format!("verify: {:#010x} reads {:#04x}, should be {:#04x}", s.addr + k as u32, got[k], want[k])));
        }
    }
    rep.verify_s = t0.elapsed().as_secs_f64();
    Ok(rep)
}

/// Plan and write, in one go; with `want` (a hash from an earlier plan), only if the plan comes out the same
pub fn flash_cortexm<T: Transport>(dap: &mut Dap<T>, d: &mut dyn Link, t: &Target, addr: u32, image: &[u8], want: Option<&str>) -> Result<(Plan, Report), Error> {
    let (p, read_s) = plan_cortexm(dap, d, t, addr, image)?;
    if let Some(h) = want {
        if !h.eq_ignore_ascii_case(&p.hash) {
            return Err(Error::Refused(format!("the plan is {} now, not {h}: the flash, the file or the routine changed since that plan. Nothing written", p.hash)));
        }
    }
    let mut r = commit_cortexm(dap, d, t, &p)?;
    r.read_s = read_s;
    Ok((p, r))
}

/// Erase whole sectors, given by their start addresses
pub fn erase_cortexm<T: Transport>(dap: &mut Dap<T>, t: &Target, addrs: &[u32]) -> Result<Vec<(u32, f64)>, Error> {
    let kb = size_kb(dap, t.part)?;
    let sectors = t.part.flash_sectors(kb);
    for a in addrs {
        if !sectors.iter().any(|s| s.0 == *a) {
            return Err(Error::Refused(format!("{a:#010x} is not the start of a sector of {}'s flash", t.part.part.name)));
        }
    }
    reset_halt(dap)?;
    load(dap, t)?;
    init(dap, t, 1)?;
    let mut out = vec![];
    for a in addrs {
        let t0 = Instant::now();
        let rc = call(dap, t, &format!("EraseSector({a:#010x})"), t.flm.entries.erase_sector, &[*a], ms(t.flm.device.to_erase))?;
        check_rc(&format!("EraseSector({a:#010x})"), rc)?;
        out.push((*a, t0.elapsed().as_secs_f64()));
    }
    uninit(dap, t, 1)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f42x() -> &'static PartFile {
        Box::leak(Box::new(crate::parts::Set::builtin().unwrap().get("stm32f42x").unwrap().file.clone()))
    }

    #[test]
    fn ram_layout_fits_the_f4s() {
        let p = f42x();
        let t = Target::new(p, None, None, None).unwrap();
        assert_eq!(t.ram.bkpt, 0x2000_0000);
        assert_eq!(t.ram.load, 0x2000_0020);
        assert_eq!(t.ram.buf_size, 0x4000);
        assert!(t.ram.bufs[1] + t.ram.buf_size <= 0x2001_0000);
        assert!(t.ram.stack_top > t.ram.load + t.flm.image.len() as u32);
    }

    #[test]
    fn touched_needs_the_whole_range_inside() {
        let s = f42x().flash_sectors(None);
        assert_eq!(touched(&s, 0x0800_8000, 0x8000).unwrap(), vec![(0x0800_8000, 0x4000), (0x0800_C000, 0x4000)]);
        assert!(touched(&s, 0x0820_0000, 4).is_err());
        assert!(touched(&s, 0x081F_FFFC, 8).is_err());
        assert!(touched(&s, 0x07FF_FFFC, 8).is_err());
        // across the banks: one range, no gap
        assert_eq!(touched(&s, 0x080F_FFFC, 8).unwrap().len(), 2);
    }

    #[test]
    fn the_size_cuts_the_sectors() {
        let p = f42x();
        assert_eq!(p.flash_sectors(None).len(), 24);
        assert_eq!(p.flash_sectors(Some(2048)).len(), 24);
        assert_eq!(p.flash_sectors(Some(1024)).len(), 12);
        assert_eq!(p.flash_sectors(Some(512)).len(), 8);
    }

    #[test]
    fn a_plan_hash_follows_what_it_was_made_from() {
        let p = f42x();
        let t = Target::new(p, None, None, None).unwrap();
        let old = vec![0xFFu8; 0x4000];
        let img = vec![0x55u8; 0x100];
        let a = plan(&t, Some(2048), 0x0800_8000, &img, &old).unwrap();
        let b = plan(&t, Some(2048), 0x0800_8000, &img, &old).unwrap();
        assert_eq!(a.hash, b.hash);
        assert_eq!(a.sectors[0].action, "program");
        let mut old2 = old.clone();
        old2[0x2000] = 0;
        assert_ne!(plan(&t, Some(2048), 0x0800_8000, &img, &old2).unwrap().hash, a.hash);
        let mut img2 = img.clone();
        img2[0] = 0x54;
        assert_ne!(plan(&t, Some(2048), 0x0800_8000, &img2, &old).unwrap().hash, a.hash);
        assert_ne!(plan(&t, Some(2048), 0x0800_8100, &img, &old).unwrap().hash, a.hash);
    }
    // ---- on the fake f4 bench: its flash interface is RM0090's (fake_f4flash.rs), not read from the part file

    use crate::fake_bench::FakeF4;
    use crate::fake_f4flash::{Event, F4Flash};
    use crate::fake_link::{FakeDory, Shared};
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Bench {
        dap: Dap<Shared<FakeF4>>,
        d: FakeDory<FakeF4>,
        flash: Rc<RefCell<F4Flash>>,
    }

    fn bench(f407: bool) -> Bench {
        bench_with(f407, |_| {})
    }

    /// The bench with something changed on the fake first (a watchdog, the supply)
    fn bench_with(f407: bool, set: impl FnOnce(&mut FakeF4)) -> Bench {
        let mut f = if f407 { FakeF4::f40x() } else { FakeF4::new() };
        set(&mut f);
        let flash = f.flash.clone();
        let t = Shared(Rc::new(RefCell::new(f)));
        let mut dap = Dap::new(t.clone());
        dap.wire_retry = false;
        crate::adi::scan_swd(&mut dap).unwrap();
        Bench { dap, d: FakeDory::new(t, "FAKE"), flash }
    }

    fn part(name: &str) -> &'static PartFile {
        Box::leak(Box::new(crate::parts::Set::builtin().unwrap().get(name).unwrap().file.clone()))
    }

    fn pattern(n: usize, seed: u8) -> Vec<u8> {
        (0..n).map(|k| (k as u8).wrapping_mul(7).wrapping_add(seed) | 1).collect()
    }

    fn erases(f: &F4Flash) -> Vec<u32> {
        f.log.iter().filter_map(|e| if let Event::Erase(n, _, _) = e { Some(*n) } else { None }).collect()
    }

    fn flash_bytes(f: &F4Flash, a: u32, n: usize) -> Vec<u8> {
        f.data[(a - 0x0800_0000) as usize..(a - 0x0800_0000) as usize + n].to_vec()
    }

    /// stm32f42x.toml with its supply changed, and its x8 routine left in or taken out
    fn planted(supply_mv: u32, alt: bool) -> &'static PartFile {
        let text = crate::parts::BUILTIN.iter().find(|(n, _)| *n == "stm32f42x.toml").unwrap().1;
        let mut t = text.replace("supply_mv = 3300", &format!("supply_mv = {supply_mv}"));
        assert_ne!(t, text);
        if !alt {
            let a = t.find("alt = [").unwrap();
            let b = a + t[a..].find('\n').unwrap() + 1;
            t.replace_range(a..b, "");
        }
        Box::leak(Box::new(PartFile::parse(&t).unwrap()))
    }

    fn resets(f: &F4Flash) -> usize {
        f.log.iter().filter(|e| **e == Event::WatchdogReset).count()
    }

    /// G7207: an IWDG the application started (KR 0xCCCC; WDG_SW 1, so Init leaves its timeout alone) keeps
    /// counting while the routine runs. A 128 KB erase outlasts its reset timeout, so the routine has to feed it.
    #[test]
    fn a_software_watchdog_is_fed_through_a_long_erase() {
        let mut b = bench(false);
        b.flash.borrow_mut().write(crate::fake_f4flash::IWDG_KR, 0xCCCC);
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        let img = pattern(0x20000, 8);
        flash_cortexm(&mut b.dap, &mut b.d, &t, 0x080E_0000, &img, None).unwrap();
        let f = b.flash.borrow();
        assert_eq!(resets(&f), 0);
        assert_eq!(erases(&f), vec![11]);
        assert_eq!(f.iwdg.pr, 0, "a software watchdog's timeout is the application's");
        assert_eq!(flash_bytes(&f, 0x080E_0000, img.len()), img);
    }

    /// G7207: an IWDG on from reset (WDG_SW 0) gets its longest timeout from Init, as ST's routine gives it
    #[test]
    fn a_hardware_watchdog_gets_the_longest_timeout() {
        let mut b = bench_with(true, |f| f.hardware_watchdog());
        let t = Target::new(part("stm32f40x"), None, None, None).unwrap();
        let img = pattern(0x20000, 9);
        flash_cortexm(&mut b.dap, &mut b.d, &t, 0x080E_0000, &img, None).unwrap();
        let f = b.flash.borrow();
        assert_eq!(resets(&f), 0);
        assert_eq!((f.iwdg.pr, f.iwdg.rlr), (6, 0xFFF));
    }

    /// G7208: a board at 1.8 V gets the x8 routine; the x32 one there is what the fake counts as out of spec
    #[test]
    fn a_low_supply_gets_the_x8_routine() {
        let p = planted(1800, true);
        let t = Target::new(p, None, None, None).unwrap();
        assert_eq!(t.routine, "stm32f4-x8.flm");
        let mut b = bench_with(false, |f| f.flash.borrow_mut().vdd_mv = 1800);
        let img = pattern(0x8000, 4);
        flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_8000, &img, None).unwrap();
        assert_eq!(b.flash.borrow().out_of_spec, 0);
        assert_eq!(flash_bytes(&b.flash.borrow(), 0x0800_8000, img.len()), img);
        // --vdd says otherwise: the x32 routine, which at 1.8 V is out of spec
        let t32 = Target::new(p, None, None, Some(3300)).unwrap();
        assert_eq!(t32.routine, "stm32f4.flm");
        flash_cortexm(&mut b.dap, &mut b.d, &t32, 0x0800_8000, &pattern(0x8000, 5), None).unwrap();
        assert!(b.flash.borrow().out_of_spec > 0);
    }

    /// G7208: a supply no routine is for is refused before anything is read or written
    #[test]
    fn a_supply_with_no_routine_is_refused() {
        let p = planted(1800, false);
        let e = Target::new(p, None, None, None).err().unwrap();
        assert!(e.contains("no [flash] routine for a 1800 mV supply"), "{e}");
        assert_eq!(Target::new(p, None, None, Some(3300)).unwrap().routine, "stm32f4.flm");
        let e = Target::new(part("stm32f42x"), None, None, Some(1500)).err().unwrap();
        assert!(e.contains("1500 mV"), "{e}");
    }

    /// The fake runs any routine's code, so the x8 one is checked the same way: byte writes at PSIZE 0
    #[test]
    fn the_x8_routine_writes_bytes() {
        let mut b = bench(true);
        let t = Target::new(part("stm32f40x"), None, None, Some(2000)).unwrap();
        assert_eq!(t.routine, "stm32f4-x8.flm");
        let mut img = pattern(0x4000, 11);
        img[5] = 0xFF;
        flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0801_0000, &img, None).unwrap();
        let f = b.flash.borrow();
        assert_eq!(flash_bytes(&f, 0x0801_0000, img.len()), img);
        assert_eq!(erases(&f), vec![4]);
    }

    #[test]
    fn a_new_image_then_the_same_again() {
        let mut b = bench(false);
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        let img = pattern(0x8000, 3);
        let (p, r) = flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_8000, &img, None).unwrap();
        assert_eq!(p.size_kb, Some(2048));
        assert_eq!(r.sectors_programmed, vec!["0x08008000", "0x0800c000"]);
        assert_eq!(erases(&b.flash.borrow()), vec![2, 3]);
        assert_eq!(flash_bytes(&b.flash.borrow(), 0x0800_8000, img.len()), img);
        // locked again at the end
        assert_eq!(b.flash.borrow().log.last(), Some(&Event::Lock));
        let n = b.flash.borrow().log.len();
        let (_, r) = flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_8000, &img, None).unwrap();
        assert_eq!(r.sectors_same.len(), 2);
        assert_eq!(b.flash.borrow().log.len(), n, "the same image again touched the flash");
    }

    #[test]
    fn a_partly_covered_sector_keeps_the_rest() {
        let mut b = bench(false);
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        let old = pattern(0x4000, 9);
        b.flash.borrow_mut().data[0x8000..0xC000].copy_from_slice(&old);
        let img = pattern(0x100, 50);
        flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_8100, &img, None).unwrap();
        let got = flash_bytes(&b.flash.borrow(), 0x0800_8000, 0x4000);
        assert_eq!(&got[..0x100], &old[..0x100]);
        assert_eq!(&got[0x100..0x200], &img[..]);
        assert_eq!(&got[0x200..], &old[0x200..]);
        assert_eq!(erases(&b.flash.borrow()), vec![2]);
    }

    #[test]
    fn bank_2_is_snb_16_on() {
        let mut b = bench(false);
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        let img = pattern(0x1000, 1);
        flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0810_0000, &img, None).unwrap();
        flash_cortexm(&mut b.dap, &mut b.d, &t, 0x081E_0000, &img, None).unwrap();
        assert_eq!(erases(&b.flash.borrow()), vec![16, 27]);
        assert_eq!(flash_bytes(&b.flash.borrow(), 0x081E_0000, img.len()), img);
    }

    #[test]
    fn the_f407_from_its_own_part_file() {
        // docs/147 step 7: the second part, the same routine, nothing in Rust about it
        let mut b = bench(true);
        let set = crate::parts::Set::builtin().unwrap();
        let rom = crate::parts::Rom { designer: 0x020, part: 0x411 };
        let dap = &mut b.dap;
        let picked = set.pick_swd(0x2BA0_1477, Some(rom), None, &mut |a| crate::cortexm::read32(dap, a).map_err(|e| e.to_string())).unwrap().unwrap();
        assert_eq!(picked.0.file.part.name, "stm32f40x");
        let t = Target::new(part("stm32f40x"), None, None, None).unwrap();
        let img = pattern(0x2000, 4);
        let (p, _) = flash_cortexm(&mut b.dap, &mut b.d, &t, 0x080E_0000, &img, None).unwrap();
        assert_eq!(p.size_kb, Some(1024));
        assert_eq!(erases(&b.flash.borrow()), vec![11]);
        assert_eq!(flash_bytes(&b.flash.borrow(), 0x080E_0000, img.len()), img);
        // past 1 MB is refused before anything is touched
        let e = flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0810_0000, &img, None).unwrap_err();
        assert!(e.to_string().contains("not inside the part's flash"), "{e}");
        assert_eq!(erases(&b.flash.borrow()), vec![11]);
    }

    #[test]
    fn a_routine_error_stops_the_write() {
        let mut b = bench(false);
        b.flash.borrow_mut().protected = vec![2];
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        let e = flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_8000, &pattern(0x100, 2), None).unwrap_err();
        assert!(e.to_string().contains("EraseSector(0x08008000) returned 0x10"), "{e}");
        assert!(!b.flash.borrow().log.iter().any(|e| matches!(e, Event::Program(..))));
    }

    #[test]
    fn a_routine_that_never_comes_back_is_halted() {
        let mut b = bench(false);
        b.flash.borrow_mut().hang = Some("EraseSector");
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        reset_halt(&mut b.dap).unwrap();
        load(&mut b.dap, &t).unwrap();
        start(&mut b.dap, &t, t.flm.entries.erase_sector, &[0x0800_8000]).unwrap();
        let e = wait(&mut b.dap, &t, "EraseSector", Duration::from_millis(50)).unwrap_err();
        assert!(e.to_string().contains("didn't come back"), "{e}");
        assert_ne!(read32(&mut b.dap, DHCSR).unwrap() & S_HALT, 0, "left running");
    }

    #[test]
    fn a_return_that_misses_the_bkpt_never_comes_back() {
        // the fake runs the routine's own code to wherever LR points: here an undefined instruction, not the BKPT
        let mut b = bench(false);
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        reset_halt(&mut b.dap).unwrap();
        load(&mut b.dap, &t).unwrap();
        write32(&mut b.dap, t.ram.bkpt, 0xDE00_DE00).unwrap();
        start(&mut b.dap, &t, t.flm.entries.init.unwrap(), &[0, 0, 1]).unwrap();
        assert!(wait(&mut b.dap, &t, "Init", Duration::from_millis(50)).is_err());
        assert!(b.flash.borrow().log.iter().any(|e| matches!(e, Event::Undefined(a, 0xDE00) if *a == t.ram.bkpt)), "{:?}", b.flash.borrow().log);
    }

    #[test]
    fn a_commit_refuses_a_changed_flash() {
        let mut b = bench(false);
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        let img = pattern(0x400, 5);
        let (p, _) = plan_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_0000, &img).unwrap();
        let (q, _) = plan_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_0000, &img).unwrap();
        assert_eq!(p.hash, q.hash);
        // something changed the sector in between
        b.flash.borrow_mut().data[0x3000] = 0x12;
        let e = flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_0000, &img, Some(&p.hash)).unwrap_err();
        assert!(e.to_string().contains("Nothing written"), "{e}");
        assert!(b.flash.borrow().log.is_empty());
        let (_, r) = flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_0000, &img, None).unwrap();
        assert_eq!(r.sectors_programmed, vec!["0x08000000"]);
    }

    #[test]
    fn the_read_back_finds_a_word_the_flash_dropped() {
        let mut b = bench(false);
        b.flash.borrow_mut().weak = Some(0x0800_C010);
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        let e = flash_cortexm(&mut b.dap, &mut b.d, &t, 0x0800_8000, &pattern(0x8000, 6), None).unwrap_err();
        assert!(e.to_string().contains("verify: 0x0800c010"), "{e}");
    }

    #[test]
    fn erase_takes_sector_starts_only() {
        let mut b = bench(false);
        let t = Target::new(part("stm32f42x"), None, None, None).unwrap();
        assert!(erase_cortexm(&mut b.dap, &t, &[0x0800_4004]).is_err());
        erase_cortexm(&mut b.dap, &t, &[0x0800_4000, 0x0810_0000]).unwrap();
        assert_eq!(erases(&b.flash.borrow()), vec![1, 16]);
    }
}
