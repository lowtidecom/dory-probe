//! `dory e200 trace`: a program in SRAM stepped one instruction at a time through the OnCE, the core's
//! state recorded after every step, as an oracle for a VLE simulator (dulse `src/vlesim.rs`).
//!
//! One attach for the whole run: reset into debug (the core stopped before the BAM), the SWT off, the
//! fill regions zeroed (which also gives the SRAM valid ECC), the image loaded and read back, the PC set,
//! then step, read, step, read. The board is reset and left running afterwards, as it was found.
//!
//! The state after a step is read with one stream of injected instructions run by Dory's script engine
//! (e200_fast.rs's machinery), so a step costs a few USB round trips, not one per register:
//! `e_ori rN,rN,0` for each GPR (the result, rN itself, comes back in WBBRlow and nothing changes),
//! `mfcr r31`, `mfspr r31,SPR` for each SPR, then `e_lwz r31,0(WBBR)` for each window word. The program's
//! r31 is read first and put back by the next step's restore, as e200.rs does for its own scratch use.
//! A probe without the engine (`--slow`), or an instruction whose OSR is wrong, falls back to the
//! one-at-a-time reads in e200.rs.

use crate::dap::Error;
use crate::e200::{ctl, spr, vle, Cpuscr, Jtag, Once, OCMD_GO, OCMD_READ};
use crate::e200_fast::{cmd_bytes, commands, dwell_tcks, wanted, Stream, EXEC_NS};
use serde::Serialize;
use std::time::{Duration, Instant};

/// The SPRs recorded unless `--spr` says otherwise
pub const DEFAULT_SPRS: &[&str] = &["lr", "ctr", "xer", "srr0", "srr1", "csrr0", "csrr1", "esr", "dear", "sprg0", "sprg1", "ivpr"];

/// SPR numbers by name (e200z0 core RM Table 2-13; e200.rs's `spr` module); a decimal number is taken as is.
/// On the MPC5606BK (bench, 2026-11-30) mfspr of SPRG2, SPRG3 and USPRG0 is refused (OSR ERR), and the refusal
/// sets SRR0 to the injected instruction's PC, which outlasts a reset: those are out of the default.
pub fn spr_number(name: &str) -> Option<u32> {
    Some(match name {
        "xer" => spr::XER,
        "lr" => spr::LR,
        "ctr" => spr::CTR,
        "srr0" => spr::SRR0,
        "srr1" => spr::SRR1,
        "csrr0" => spr::CSRR0,
        "csrr1" => spr::CSRR1,
        "dear" => spr::DEAR,
        "esr" => spr::ESR,
        "ivpr" => spr::IVPR,
        "usprg0" => 256,
        "sprg0" => 272,
        "sprg1" => 273,
        "sprg2" => 274,
        "sprg3" => 275,
        "pir" => spr::PIR,
        "pvr" => spr::PVR,
        "dbsr" => spr::DBSR,
        "dbcr0" => spr::DBCR0,
        "mcsr" => spr::MCSR,
        "dsrr0" => 574,
        "dsrr1" => 575,
        "hid0" => spr::HID0,
        "svr" => spr::SVR,
        n => return n.parse().ok().filter(|&x: &u32| x < 1024),
    })
}

pub struct Opts {
    pub image: Vec<u8>,
    pub at: u32,
    pub entry: u32,
    pub steps: usize,
    pub fills: Vec<(u32, u32)>,
    pub windows: Vec<(u32, u32)>,
    pub sprs: Vec<(String, u32)>,
    /// A step the core took an exception on (OSR ERR, still halted) is recorded with `exception` and the
    /// run goes on, instead of stopping
    pub through_exceptions: bool,
}

impl Opts {
    /// From `dory e200 trace FILE ...`'s arguments; `addr` parses an address as the other e200 commands do
    pub fn from_args(args: &[String], path: &str, addr: fn(&str) -> u32) -> Result<Opts, String> {
        let value = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(String::as_str);
        let values = |f: &str| -> Vec<&str> { args.windows(2).filter(|w| w[0] == f).map(|w| w[1].as_str()).collect() };
        let size = |s: &str| match s.strip_prefix("0x") {
            Some(h) => u32::from_str_radix(h, 16).ok(),
            None => s.parse().ok(),
        };
        let region = |s: &str| -> Result<(u32, u32), String> {
            let (a, n) = s.split_once(':').ok_or_else(|| format!("{s}: want ADDR:BYTES"))?;
            let n = size(n).ok_or_else(|| format!("{s}: BYTES isn't a number"))?;
            Ok((addr(a), n))
        };
        let image = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let at = addr(value("--at").ok_or("--at ADDR is needed")?);
        let entry = value("--entry").map(addr).unwrap_or(at);
        let steps = value("--steps").ok_or("--steps N is needed")?.parse().map_err(|_| "--steps wants a decimal count")?;
        let fills = values("--fill").into_iter().map(region).collect::<Result<Vec<_>, _>>()?;
        let windows = values("--window").into_iter().map(region).collect::<Result<Vec<_>, _>>()?;
        let names: Vec<String> = match value("--spr") {
            Some(l) => l.split(',').filter(|x| !x.is_empty()).map(|x| x.to_ascii_lowercase()).collect(),
            None => DEFAULT_SPRS.iter().map(|x| x.to_string()).collect(),
        };
        let sprs = names.into_iter().map(|n| spr_number(&n).map(|k| (n.clone(), k)).ok_or(format!("{n}: not an SPR this knows (a name, or its decimal number)"))).collect::<Result<Vec<_>, _>>()?;
        Ok(Opts { image, at, entry, steps, fills, windows, sprs, through_exceptions: args.iter().any(|a| a == "--through-exceptions") })
    }
}

/// The trace file (format dory-e200-trace/1)
pub fn document(o: &Opts, r: &Recorded, file: &str, probe: &str, khz: u32) -> serde_json::Value {
    serde_json::json!({
        "format": "dory-e200-trace/1",
        "image": {"file": file, "sha256": sha256(&o.image), "at": o.at, "entry": o.entry, "bytes": o.image.len()},
        "fills": o.fills,
        "windows": o.windows,
        "sprs": o.sprs.iter().map(|s| &s.0).collect::<Vec<_>>(),
        "probe": probe,
        "khz": khz,
        "dory": git_rev(),
        "date": now_iso(),
        "steps": r.steps,
        "final_mem": r.final_mem,
        "stop": r.stop,
        "ms_per_step": r.ms_per_step,
    })
}

/// The source tree's git revision (`DORY_GIT_REV` at build time, else the tree this was built from, read
/// now), with "-dirty" when it has changes; "" when neither is there
pub fn git_rev() -> String {
    if let Some(r) = option_env!("DORY_GIT_REV") {
        return r.to_string();
    }
    let dir = env!("CARGO_MANIFEST_DIR");
    let git = |a: &[&str]| std::process::Command::new("git").arg("-C").arg(dir).args(a).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    match git(&["rev-parse", "HEAD"]) {
        Some(h) => {
            let dirty = git(&["status", "--porcelain", "--untracked-files=no", "--", "."]).is_some_and(|s| !s.is_empty());
            format!("{h}{}", if dirty { "-dirty" } else { "" })
        }
        None => String::new(),
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Step {
    /// The address of the next instruction to execute
    pub pc: u32,
    pub msr: u32,
    pub gpr: Vec<u32>,
    pub cr: u32,
    pub spr: serde_json::Map<String, serde_json::Value>,
    pub mem: Vec<String>,
    /// The CPU scan register's own PC, IR and CTL at this debug entry, as read
    pub cpuscr: [u32; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// With --through-exceptions: the OSR after a step the core took an exception on (now at its vector)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exception: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Region {
    pub addr: u32,
    pub hex: String,
}

#[derive(Debug, Clone)]
pub struct Recorded {
    pub steps: Vec<Step>,
    pub final_mem: Vec<Region>,
    pub stop: String,
    pub ms_per_step: f64,
    /// Steps that needed the one-at-a-time reads
    pub slow_reads: usize,
}

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Big-endian words, the last partial one zero-padded, then two zero words more (G6767: the core can
/// prefetch past the last word, into SRAM whose ECC was never written)
pub fn image_words(b: &[u8]) -> Vec<u32> {
    let mut w: Vec<u32> = b
        .chunks(4)
        .map(|c| {
            let mut x = [0u8; 4];
            x[..c.len()].copy_from_slice(c);
            u32::from_be_bytes(x)
        })
        .collect();
    w.extend([0, 0]);
    w
}

/// The program's next instruction, from a debug entry image: the scan register's PC after a step (bench,
/// 2026-11-30: a 2-byte se_li then a 4-byte e_li gave 0x..00, 0x..02, 0x..06, CTL PCOFST 0, IR the next
/// instruction's word). With a PC offset the PC is ahead of the program by a pipeline amount this hasn't
/// seen, so the step is refused rather than guessed.
pub fn program_pc(c: &Cpuscr) -> Result<u32, String> {
    if c.ctl & ctl::PCINV != 0 {
        return Err(format!("PC and IR invalid at debug entry (CTL {:#010x})", c.ctl));
    }
    let ofst = (c.ctl & ctl::PCOFST) >> ctl::PCOFST_SHIFT;
    if ofst != 0 {
        return Err(format!("PCOFST {ofst} at debug entry (CPUSCR pc {:#010x}, CTL {:#010x}): the next instruction's address isn't known", c.pc, c.ctl));
    }
    Ok(c.pc)
}

/// The aligned words that cover each window: (first word address, count)
fn window_words(windows: &[(u32, u32)]) -> Vec<(u32, usize)> {
    windows
        .iter()
        .map(|&(a, n)| {
            let s = a & !3;
            let e = (a as u64 + n as u64 + 3) & !3;
            (s, ((e - s as u64) / 4) as usize)
        })
        .collect()
}

fn window_bytes(windows: &[(u32, u32)], words: &[u32]) -> Vec<String> {
    let mut out = vec![];
    let mut at = 0;
    for (&(a, n), (s, k)) in windows.iter().zip(window_words(windows)) {
        let b: Vec<u8> = words[at..at + k].iter().flat_map(|w| w.to_be_bytes()).collect();
        let off = (a - s) as usize;
        out.push(hex(&b[off..off + n as usize]));
        at += k;
    }
    out
}

/// The instructions that read the state: (instruction, WBBRlow, FFRA)
fn state_insns(o: &Opts) -> Vec<(u32, u32, bool)> {
    let mut v: Vec<(u32, u32, bool)> = (0..32).map(|n| (vle::e_ori(n, n), 0, false)).collect();
    v.push((vle::MFCR_R31, 0, false));
    for (_, n) in &o.sprs {
        v.push((vle::mfspr(31, *n), 0, false));
    }
    for (s, k) in window_words(&o.windows) {
        for j in 0..k {
            v.push((vle::E_LWZ_R31_R30, s.wrapping_add(4 * j as u32), true));
        }
    }
    v
}

fn insn_name(o: &Opts, i: usize) -> String {
    match i {
        0..=31 => format!("r{i}"),
        32 => "cr".into(),
        i if i - 33 < o.sprs.len() => o.sprs[i - 33].0.clone(),
        _ => "a window word".into(),
    }
}

fn osr_ok(v: u16) -> bool {
    use crate::e200::osr;
    v & osr::FIXED_MASK == osr::FIXED && v & osr::DEBUG != 0 && v & osr::ERR == 0
}

fn bits_word(b: &[bool]) -> u32 {
    b.iter().enumerate().fold(0, |w, (k, &x)| if x { w | 1 << k } else { w })
}

/// The results of the state instructions through the engine: Ok(None) when the probe has none, or Err
/// naming the first instruction whose OSR was wrong (with the results before it)
fn read_state_fast<J: Jtag>(o: &mut Once<J>, insns: &[(u32, u32, bool)]) -> Result<Option<Result<Vec<u32>, (usize, u16, Vec<u32>)>>, Error> {
    match o.j.bulk(&[]) {
        None => return Ok(None),
        Some(Err(_)) => return Ok(None),
        Some(Ok(_)) => {}
    }
    let e = o.need_halt()?;
    let base = o.base_image(&e);
    let dwell = dwell_tcks(o.j.tck_hz(), EXEC_NS);
    let mut s = Stream::default();
    for &(insn, wbbr, ffra) in insns {
        let mut c = base;
        c.ir = insn;
        c.wbbr_lo = wbbr;
        if ffra {
            c.ctl |= ctl::FFRA;
        }
        s.ir(OCMD_GO | crate::e200::rs::CPUSCR, false);
        s.dr(&c.to_bits(), 0);
        s.dwell(dwell);
        s.ir(OCMD_READ | crate::e200::rs::CPUSCR, true);
        s.dr(&[false; 33], 32);
    }
    s.idle();
    let parts = commands(&s.seqs());
    let cmds: Vec<(Vec<u8>, u32)> = parts.iter().map(|p| (cmd_bytes(p), 1)).collect();
    let resps = o.j.bulk(&cmds).ok_or_else(|| err("the probe lost its engine"))??;
    let mut all = vec![];
    for (p, r) in parts.iter().zip(&resps) {
        all.extend(wanted(p, r)?);
    }
    if all.len() != 41 * insns.len() {
        return Err(err(format!("state read: {} bits back for {} instructions", all.len(), insns.len())));
    }
    let mut out = Vec::with_capacity(insns.len());
    for (i, w) in all.chunks(41).enumerate() {
        let osr = bits_word(&w[..9]) as u16;
        if !osr_ok(osr) {
            return Ok(Some(Err((i, osr, out))));
        }
        out.push(bits_word(&w[9..]));
    }
    Ok(Some(Ok(out)))
}

/// The state as the program sees it, with the core halted after a step (nothing of the debugger's saved)
fn read_state<J: Jtag>(o: &mut Once<J>, opts: &Opts, slow: &mut usize) -> Result<Step, Error> {
    let e = o.need_halt()?;
    let insns = state_insns(opts);
    let pc = program_pc(&e).map_err(err)?;
    let mut st = Step { pc, msr: e.msr, cpuscr: [e.pc, e.ir, e.ctl], ..Default::default() };
    let vals = match read_state_fast(o, &insns)? {
        Some(Ok(v)) => Some(v),
        Some(Err((i, osr, got))) => {
            // r31 may be the debugger's now: the program's value goes back with the next step's restore
            if i > 31 {
                o.saved.retain(|s| s.0 != 31);
                o.saved.push((31, got[31]));
            }
            *slow += 1;
            if i >= 32 && osr & crate::e200::osr::ERR != 0 && i < 33 + opts.sprs.len() {
                return Err(err(format!("reading {} raised an exception (OSR {osr:#05x}): not readable on this core (SRR0 now holds the PC)", insn_name(opts, i))));
            }
            None
        }
        None => {
            *slow += 1;
            None
        }
    };
    let vals = match vals {
        Some(v) => v,
        None => {
            let mut v = vec![];
            for n in 0..32 {
                v.push(o.read_gpr(n)?);
            }
            v.push(o.read_cr()?);
            for (name, n) in &opts.sprs {
                v.push(o.read_spr(*n).map_err(|e| err(format!("reading {name}: {e}")))?);
            }
            for (s, k) in window_words(&opts.windows) {
                v.extend(o.read_words_slow(s, k)?);
            }
            v
        }
    };
    if o.saved.iter().all(|s| s.0 != 31) {
        // the program's r31 (read first, before anything clobbered it), put back by the next restore
        o.saved.push((31, vals[31]));
    }
    st.gpr = vals[..32].to_vec();
    st.cr = vals[32];
    for (k, (name, _)) in opts.sprs.iter().enumerate() {
        st.spr.insert(name.clone(), vals[33 + k].into());
    }
    st.mem = window_bytes(&opts.windows, &vals[33 + opts.sprs.len()..]);
    Ok(st)
}

/// Zero the fills, load and check the image, set the PC, and step. The core must be halted (after a
/// reset into debug, SWT off). Leaves the core halted.
pub fn record<J: Jtag>(o: &mut Once<J>, opts: &Opts) -> Result<Recorded, Error> {
    for &(a, n) in &opts.fills {
        if a & 3 != 0 || n & 3 != 0 {
            return Err(err(format!("fill {a:#010x}:{n:#x} isn't whole words")));
        }
        o.write_words(a, &vec![0; (n / 4) as usize])?;
    }
    if opts.at & 3 != 0 {
        return Err(err(format!("--at {:#010x} isn't word aligned", opts.at)));
    }
    let words = image_words(&opts.image);
    o.write_words(opts.at, &words)?;
    let back = o.read_words(opts.at, words.len())?;
    if let Some(k) = back.iter().zip(&words).position(|(a, b)| a != b) {
        return Err(err(format!("the image didn't read back: {:#010x} reads {:#010x}, wrote {:#010x}", opts.at + 4 * k as u32, back[k], words[k])));
    }
    o.set_pc(opts.entry)?;
    // the jump image's no-op (at entry - 4) runs first: one step, and the program's first instruction is next
    let first = o.step()?;
    if program_pc(&first) != Ok(opts.entry) {
        return Err(err(format!("after the jump the core isn't at the entry {:#010x} (CPUSCR pc {:#010x} ctl {:#010x})", opts.entry, first.pc, first.ctl)));
    }
    let mut slow = 0;
    let mut steps = vec![read_state(o, opts, &mut slow)?];
    let t = Instant::now();
    let mut stop = format!("{} steps", opts.steps);
    for i in 1..=opts.steps {
        let before = steps.last().map(|s| s.pc).unwrap_or(0);
        match o.step() {
            Ok(_) => {
                let st = read_state(o, opts, &mut slow)?;
                let pc = st.pc;
                steps.push(st);
                if pc == before {
                    stop = format!("self-loop at {pc:#010x} after {i} steps");
                    break;
                }
            }
            Err(e) if opts.through_exceptions && o.entry.is_some() && o.last_osr.debug() && o.last_osr.err() => {
                // the exception was taken and the core halted at its vector: a step like any other (the next
                // Go clears ERR, bench 2026-11-30)
                let osr = o.last_osr;
                let mut st = read_state(o, opts, &mut slow).map_err(|x| err(format!("step {i} took an exception ({e}), then the state read failed: {x}")))?;
                st.exception = Some(osr.to_string());
                let pc = st.pc;
                steps.push(st);
                if pc == before {
                    stop = format!("self-loop at {pc:#010x} after {i} steps");
                    break;
                }
            }
            Err(e) => {
                let mut st = match o.entry {
                    Some(_) => read_state(o, opts, &mut slow).unwrap_or_else(|_| {
                        let c = o.entry.unwrap();
                        Step { pc: c.pc, msr: c.msr, cpuscr: [c.pc, c.ir, c.ctl], ..Default::default() }
                    }),
                    None => Step::default(),
                };
                st.error = Some(e.to_string());
                steps.push(st);
                stop = format!("exception: {e}");
                break;
            }
        }
    }
    let n = (steps.len() - 1).max(1);
    let ms_per_step = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
    let mut final_mem = vec![];
    for &(a, n) in &opts.fills {
        let w = o.read_words(a, (n / 4) as usize)?;
        let b: Vec<u8> = w.iter().flat_map(|x| x.to_be_bytes()).collect();
        final_mem.push(Region { addr: a, hex: hex(&b) });
    }
    Ok(Recorded { steps, final_mem, stop, ms_per_step, slow_reads: slow })
}

/// The whole command on an attached session: reset into debug, SWT off, record, reset running
pub fn run<J: Jtag>(o: &mut Once<J>, opts: &Opts) -> Result<Recorded, Error> {
    o.reset_halt(Duration::from_millis(20))?;
    crate::e200::swt_off(o)?;
    // OCR[FDB] (set by every Dory session) makes se_illegal a debug event: stepped, it ran as a no-op and the
    // program exception never came (bench 2026-11-30, exc_all step 48). Off for the trace, so the program sees
    // the core's own behaviour.
    o.write32(crate::e200::rs::OCR, crate::e200::ocr::WKUP)?;
    let r = record(o, opts);
    // leave the board as found: reset, running (the BAM with J17 at FAB)
    o.reset_run(Duration::from_millis(20))?;
    r
}

/// SHA-256 (FIPS 180-4), for the image's identity in the trace
pub fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend((data.len() as u64 * 8).to_be_bytes());
    for blk in m.chunks(64) {
        let mut w = [0u32; 64];
        for t in 0..16 {
            w[t] = u32::from_be_bytes([blk[4 * t], blk[4 * t + 1], blk[4 * t + 2], blk[4 * t + 3]]);
        }
        for t in 16..64 {
            let s0 = w[t - 15].rotate_right(7) ^ w[t - 15].rotate_right(18) ^ (w[t - 15] >> 3);
            let s1 = w[t - 2].rotate_right(17) ^ w[t - 2].rotate_right(19) ^ (w[t - 2] >> 10);
            w[t] = w[t - 16].wrapping_add(s0).wrapping_add(w[t - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for t in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[t]).wrapping_add(w[t]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for k in 0..8 {
            h[k] = h[k].wrapping_add(v[k]);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// Now as ISO-8601 UTC (no date crate in the tree)
pub fn now_iso() -> String {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (s.div_euclid(86400), s.rem_euclid(86400));
    // civil from days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem / 60 % 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;
    use crate::e200_fast::{EngineJtag, ModelRunner};
    use crate::fake_e200::FakeE200;

    fn opts(image: Vec<u8>) -> Opts {
        Opts {
            image,
            at: 0x4000_4000,
            entry: 0x4000_4000,
            steps: 20,
            fills: vec![(0x4000_6000, 0x40)],
            windows: vec![(0x4000_6000, 8)],
            sprs: ["lr", "ctr"].iter().map(|n| (n.to_string(), spr_number(n).unwrap())).collect(),
            through_exceptions: false,
        }
    }

    // e_li r3,0x1234; e_li r4,0x40006000 won't fit LI20, so: e_lis r4,0x4000; e_or2i r4,0x6000;
    // e_stw r3,4(r4); e_b . (0x78000000)
    fn program() -> Vec<u8> {
        let li_r3 = 0x7060_0000u32 | (0x1234 >> 11 & 0x1F) << 16 | (0x1234 & 0x7FF);
        let lis_r4 = 0x7080_E000u32 | (0x4000 >> 11 & 0x1F) << 16 | (0x4000 & 0x7FF);
        let or2i_r4 = 0x7080_C000u32 | (0x6000 >> 11 & 0x1F) << 16 | (0x6000 & 0x7FF);
        let stw = 0x5464_0004u32;
        [li_r3, lis_r4, or2i_r4, stw, 0x7800_0000].iter().flat_map(|w| w.to_be_bytes()).collect()
    }

    fn check(o: &mut Once<impl Jtag>) {
        o.halt().unwrap();
        let r = record(o, &opts(program())).unwrap();
        assert!(r.stop.starts_with("self-loop at 0x40004010 after 5 steps"), "{}", r.stop);
        let s = &r.steps;
        assert_eq!(s.len(), 6);
        assert_eq!(s.iter().map(|x| x.pc).collect::<Vec<_>>(), vec![0x4000_4000, 0x4000_4004, 0x4000_4008, 0x4000_400C, 0x4000_4010, 0x4000_4010]);
        assert_eq!(s[1].gpr[3], 0x1234);
        assert_eq!(s[3].gpr[4], 0x4000_6000);
        // the store shows in the window the step after it, not before
        assert_eq!(s[3].mem[0], "0000000000000000");
        assert_eq!(s[4].mem[0], "0000000000001234");
        // r31 is the program's in every step, not the debugger's scratch
        assert!(s.iter().all(|x| x.gpr[31] == s[0].gpr[31]));
        assert_eq!(&r.final_mem[0].hex[..16], "0000000000001234");
    }

    #[test]
    fn trace_through_the_engine() {
        let mut f = FakeE200::new();
        f.max_request = 1040;
        let mut dap = Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(EngineJtag { dap, runner: ModelRunner, off: false }, true).unwrap();
        check(&mut o);
    }

    #[test]
    fn trace_one_at_a_time() {
        let mut d = Dap::new(FakeE200::new());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        check(&mut o);
    }

    #[test]
    fn helpers() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(image_words(&[1, 2, 3, 4, 5]), vec![0x0102_0304, 0x0500_0000, 0, 0]);
        assert_eq!(window_bytes(&[(0x1002, 3)], &[0x0011_2233, 0x4455_6677]), vec!["223344".to_string()]);
        assert_eq!(spr_number("sprg2"), Some(274));
        assert_eq!(spr_number("1013"), Some(1013));
        assert_eq!(spr_number("nope"), None);
        assert_eq!(now_iso().len(), 20);
    }
}
