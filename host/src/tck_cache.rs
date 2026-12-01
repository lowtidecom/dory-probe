//! `--khz auto` that can be left on at the bench (the owner, 2026-11-30): the first run does the full sweep
//! (tck.rs); later runs reuse the clock it picked when the target shows the same ID, after a quick check at
//! that clock. A different ID, a failed check, or `--rescan` sweeps again.
//!
//! Where the record lives: in the probe's RAM (Dory interface op 0x0A, firmware with engine version 2 or later),
//! so unplugging the probe forgets it. With older firmware, a file in the host's temp directory, one per probe
//! serial, ignored after [`FILE_MAX_AGE`] (a bench session).
//!
//! The record is opaque to the probe: magic `TCK1`, the kind of target, a 64-bit FNV-1a hash of the target's
//! ID text, the clock picked and the highest clean one (kHz), and the host time it was made.

use crate::dap::Error;
use crate::tck::{Point, Sweep};
use crate::link::Link;
use serde::Serialize;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A host-file record older than this is not used (the probe's own copy needs no limit: unplugging clears it)
pub const FILE_MAX_AGE: Duration = Duration::from_secs(8 * 3600);
/// The clock the quick check's references are read at
pub const CHECK_SLOW_KHZ: u32 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[repr(u8)]
pub enum Kind {
    ArmJtag = 1,
    E200 = 2,
    Swd = 3,
}

pub fn id_hash(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    pub kind: u8,
    pub id: u64,
    pub khz: u32,
    pub highest_khz: u32,
    pub at_s: u64,
}

impl Record {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = b"TCK1".to_vec();
        v.push(self.kind);
        v.extend(self.id.to_le_bytes());
        v.extend(self.khz.to_le_bytes());
        v.extend(self.highest_khz.to_le_bytes());
        v.extend(self.at_s.to_le_bytes());
        v
    }
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 29 || &b[..4] != b"TCK1" {
            return None;
        }
        let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let u64_at = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        Some(Record { kind: b[4], id: u64_at(5), khz: u32_at(13), highest_khz: u32_at(17), at_s: u64_at(21) })
    }
}

fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Where the record is kept. The probe's copy is reached through the Dory interface, which the prober may be
/// holding (an e200's is inside its OnCE session), so it is passed in at each use.
pub enum Where {
    /// The probe's RAM (firmware op 0x0A)
    Probe,
    File(FileStore),
    Mem(MemStore),
}

fn no_iface() -> Error {
    Error::Transport("the TCK cache is in the probe, and no Dory interface was given".into())
}

impl Where {
    /// The probe's RAM when its firmware has op 0x0A (engine version 2 or later), else the host file for it
    pub fn for_probe(d: &mut dyn Link) -> Result<Where, Error> {
        if engine_version(d)? >= 2 {
            Ok(Where::Probe)
        } else {
            Ok(Where::File(FileStore::for_probe(&d.serial().unwrap_or_else(|| "unknown".into()))))
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Where::Probe => "probe RAM",
            Where::File(_) => "host file",
            Where::Mem(_) => "memory",
        }
    }
    pub fn get(&mut self, d: Option<&mut (dyn Link + 'static)>) -> Result<Option<Vec<u8>>, Error> {
        match self {
            Where::Probe => {
                let f = d.ok_or_else(no_iface)?.request(&[0x0A, 0])?;
                let n = *f.get(1).unwrap_or(&0) as usize;
                Ok(if n == 0 || f.len() < 2 + n { None } else { Some(f[2..2 + n].to_vec()) })
            }
            Where::File(f) => f.get(),
            Where::Mem(m) => Ok(m.0.clone()),
        }
    }
    pub fn set(&mut self, d: Option<&mut (dyn Link + 'static)>, b: &[u8]) -> Result<(), Error> {
        match self {
            Where::Probe => d.ok_or_else(no_iface)?.request(&[&[0x0A, 1][..], b].concat()).map(|_| ()),
            Where::File(f) => f.set(b),
            Where::Mem(m) => {
                m.0 = Some(b.to_vec());
                Ok(())
            }
        }
    }
    pub fn clear(&mut self, d: Option<&mut (dyn Link + 'static)>) -> Result<(), Error> {
        match self {
            Where::Probe => d.ok_or_else(no_iface)?.request(&[0x0A, 2]).map(|_| ()),
            Where::File(f) => f.clear(),
            Where::Mem(m) => {
                m.0 = None;
                Ok(())
            }
        }
    }
}

/// A file in the host's temp directory, for firmware without op 0x0A
pub struct FileStore {
    pub path: PathBuf,
}

impl FileStore {
    pub fn for_probe(serial: &str) -> Self {
        let safe: String = serial.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        FileStore { path: std::env::temp_dir().join("dory-tck").join(format!("{safe}.bin")) }
    }
    pub fn get(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let Ok(b) = std::fs::read(&self.path) else { return Ok(None) };
        Ok(Record::from_bytes(&b).filter(|r| now_s().saturating_sub(r.at_s) <= FILE_MAX_AGE.as_secs()).map(|_| b))
    }
    pub fn set(&mut self, b: &[u8]) -> Result<(), Error> {
        if let Some(d) = self.path.parent() {
            std::fs::create_dir_all(d).map_err(|e| Error::Transport(format!("{}: {e}", d.display())))?;
        }
        std::fs::write(&self.path, b).map_err(|e| Error::Transport(format!("{}: {e}", self.path.display())))
    }
    pub fn clear(&mut self) -> Result<(), Error> {
        let _ = std::fs::remove_file(&self.path);
        Ok(())
    }
}

/// For tests
#[derive(Default)]
pub struct MemStore(pub Option<Vec<u8>>);

/// The Dory interface's engine version (INFO): 2 and later keep the record in the probe
pub fn engine_version(d: &mut dyn Link) -> Result<u8, Error> {
    let f = d.request(&[0x00])?;
    Ok(*f.get(1).unwrap_or(&0))
}

/// A wire-error step-down (dap.rs) noted for the next `--khz auto` on the same target: a small file in the
/// host's temp directory, keyed by the kind and the ID hash, holding the clock stepped down to (kHz). `choose`
/// lowers the cached record to it and removes the note. The record itself may be in the probe, which the
/// session that stepped down can't reach while it holds the CMSIS-DAP side; so the note waits on the host.
fn step_path(kind: u8, id: u64) -> PathBuf {
    std::env::temp_dir().join("dory-tck").join(format!("step-{kind}-{id:016x}.txt"))
}

pub fn note_step(n: &crate::dap::StepNote, khz: u32) {
    let p = step_path(n.kind, id_hash(&n.id));
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&p, format!("{khz} {}", now_s()));
}

fn take_step(kind: u8, id: u64) -> Option<u32> {
    let p = step_path(kind, id);
    let t = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    let mut it = t.split_whitespace();
    let khz: u32 = it.next()?.parse().ok()?;
    let at: u64 = it.next()?.parse().ok()?;
    (now_s().saturating_sub(at) <= FILE_MAX_AGE.as_secs()).then_some(khz)
}

/// What a target's speed finder offers: one quick check at a clock, the fast search and the full sweep, and
/// setting the clock
pub trait Prober {
    fn quick(&mut self, khz: u32) -> Result<Point, Error>;
    /// The fast search (`--khz auto`): cheap checks in a binary search, full checks at the pick (tck::search)
    fn fast(&mut self) -> Result<Sweep, Error>;
    /// The full sweep (`--khz auto-thorough`, `dory tck-scan --thorough`)
    fn full(&mut self) -> Result<Sweep, Error>;
    fn set_khz(&mut self, khz: u32) -> Result<(), Error>;
    /// The Dory interface, for a record kept in the probe
    fn dory(&mut self) -> Option<&mut (dyn Link + 'static)> {
        None
    }
    /// A ceiling on the clock chosen, in kHz, and why (an e200's core clock: tck::search finds the OnCE's limit
    /// by its checks; this keeps a clock found at a fast core clock from carrying over to a slow one)
    fn cap(&mut self) -> Result<Option<(u32, String)>, Error> {
        Ok(None)
    }
    /// Whether finding the clock halted a core that was running (an e200's SRAM check, its clock registers)
    fn halted_core(&self) -> bool {
        false
    }
}

/// The fastest step asked at or below `khz` (the slowest step if none is)
fn step_at_or_below(khz: u32) -> u32 {
    crate::tck::STEPS_KHZ.iter().copied().filter(|&k| k <= khz).last().unwrap_or(crate::tck::STEPS_KHZ[0])
}

/// What `--khz auto` used, reported every time (and in `--json`)
#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub khz: u32,
    /// "cached" or "scanned"
    pub source: &'static str,
    /// Why a scan ran: "nothing cached", "the target's ID differs", "the check failed at N kHz: ...", "--rescan"
    pub why: Option<String>,
    pub id: String,
    /// "probe RAM" or "host file"
    pub store: &'static str,
    pub check: Option<String>,
    pub check_ms: Option<f64>,
    pub scan_ms: Option<f64>,
    pub highest_clean_khz: Option<u32>,
    /// "search" (the fast one) or "sweep" (thorough), when one ran
    pub plan: Option<&'static str>,
    /// The cached clock before a step-down noted by an earlier session lowered it
    pub lowered_from: Option<u32>,
    /// The clock found, and why it was held lower (the target's own limit, [`Prober::cap`])
    pub capped: Option<(u32, String)>,
    /// Finding the clock halted a running core (and resumed it): the owner's NOTE is printed (tck::HALT_NOTE)
    pub halted_core: bool,
}

impl Choice {
    pub fn line(&self) -> String {
        let cap = self.capped.as_ref().map(|(k, why)| format!("; held from {k} kHz to {why}")).unwrap_or_default();
        let line = match self.source {
            "cached" => format!(
                "TCK {} kHz (cached in {}, ID matched{}, check ok in {:.0} ms)",
                self.khz,
                self.store,
                self.lowered_from.map(|k| format!(", lowered from {k} kHz after wire errors")).unwrap_or_default(),
                self.check_ms.unwrap_or(0.0)
            ),
            _ => format!(
                "TCK {} kHz ({} in {:.1} s: {}; highest clean {} kHz; kept in {})",
                self.khz,
                if self.plan == Some("sweep") { "swept" } else { "searched" },
                self.scan_ms.unwrap_or(0.0) / 1000.0,
                self.why.as_deref().unwrap_or(""),
                self.highest_clean_khz.unwrap_or(0),
                self.store
            ),
        };
        if cap.is_empty() {
            line
        } else {
            format!("{}{cap})", line.trim_end_matches(')'))
        }
    }
}

/// The clock for a target `id` of `kind`: the cached one if the record matches and the quick check passes
/// at it, else a full sweep (whose pick is then stored). The prober is left at the clock chosen.
///
/// `thorough`: when a scan is needed, the full sweep ([`Prober::full`]) instead of the fast search.
pub fn choose(p: &mut dyn Prober, store: &mut Where, kind: Kind, id: &str, rescan: bool, thorough: bool) -> Result<Choice, Error> {
    let mut c = choose_uncapped(p, store, kind, id, rescan, thorough)?;
    if let Some((cap, why)) = p.cap()? {
        if c.khz > cap {
            let k = step_at_or_below(cap);
            p.set_khz(k)?;
            c.capped = Some((c.khz, why));
            c.khz = k;
        }
    }
    c.halted_core = p.halted_core();
    Ok(c)
}

fn choose_uncapped(p: &mut dyn Prober, store: &mut Where, kind: Kind, id: &str, rescan: bool, thorough: bool) -> Result<Choice, Error> {
    let h = id_hash(id);
    let mut why = if rescan { "--rescan".to_string() } else { "nothing cached".to_string() };
    let mut check = None;
    let mut lowered_from = None;
    if !rescan {
        if let Some(mut r) = store.get(p.dory())?.as_deref().and_then(Record::from_bytes) {
            if r.kind != kind as u8 || r.id != h {
                why = "the target's ID differs from the cached one's".into();
            } else {
                if let Some(k) = take_step(kind as u8, h) {
                    if k < r.khz {
                        lowered_from = Some(r.khz);
                        r.khz = k;
                        r.at_s = now_s();
                        store.set(p.dory(), &r.to_bytes())?;
                    }
                }
                let t = Instant::now();
                let pt = p.quick(r.khz)?;
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                if pt.clean {
                    p.set_khz(r.khz)?;
                    let checks: Vec<&str> = pt.outcomes.iter().map(|o| o.check).collect();
                    return Ok(Choice {
                        khz: r.khz,
                        source: "cached",
                        why: None,
                        id: id.into(),
                        store: store.name(),
                        check: Some(format!("ok ({})", checks.join(", "))),
                        check_ms: Some(ms),
                        scan_ms: None,
                        highest_clean_khz: Some(r.highest_khz),
                        plan: None,
                        lowered_from,
                        capped: None,
                        halted_core: false,
                    });
                }
                let bad = pt.outcomes.iter().find(|o| !o.ok).map(|o| format!("{}: {}", o.check, o.detail)).unwrap_or_default();
                why = format!("the check failed at the cached {} kHz ({bad})", r.khz);
                check = Some(format!("failed: {bad}"));
            }
        }
    }
    let t = Instant::now();
    let s = if thorough { p.full()? } else { p.fast()? };
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let khz = s.chosen_khz.ok_or_else(|| Error::Transport(format!("--khz auto: {}", s.summary())))?;
    store.set(p.dory(), &Record { kind: kind as u8, id: h, khz, highest_khz: s.highest_clean_khz.unwrap_or(khz), at_s: now_s() }.to_bytes())?;
    p.set_khz(khz)?;
    Ok(Choice {
        khz,
        source: "scanned",
        why: Some(why),
        id: id.into(),
        store: store.name(),
        check,
        check_ms: None,
        scan_ms: Some(ms),
        highest_clean_khz: s.highest_clean_khz,
        plan: Some(if thorough { "sweep" } else { "search" }),
        lowered_from,
        capped: None,
        halted_core: false,
    })
}

/// Keep a sweep's pick for a target (what `dory tck-scan` found, for a later `--khz auto`)
pub fn store_sweep(store: &mut Where, d: Option<&mut (dyn Link + 'static)>, kind: Kind, id: &str, s: &Sweep) -> Result<(), Error> {
    match s.chosen_khz {
        Some(khz) => store.set(d, &Record { kind: kind as u8, id: id_hash(id), khz, highest_khz: s.highest_clean_khz.unwrap_or(khz), at_s: now_s() }.to_bytes()),
        None => Ok(()),
    }
}

/// The record as text, for `dory tck-cache`
pub fn describe(b: Option<&[u8]>) -> String {
    match b.and_then(Record::from_bytes) {
        None => "nothing cached".into(),
        Some(r) => {
            let kind = match r.kind {
                1 => "Arm JTAG",
                2 => "e200",
                3 => "SWD",
                _ => "unknown",
            };
            format!("{kind} target (ID hash {:016x}): {} kHz, highest clean {} kHz, {} s ago", r.id, r.khz, r.highest_khz, now_s().saturating_sub(r.at_s))
        }
    }
}

/// Arm JTAG: the chain's IDCODEs and IR total; BYPASS and IDCODE checks
pub struct JtagChain<'a, T: crate::dap::Transport> {
    pub dap: &'a mut crate::dap::Dap<T>,
    pub clk_sys: u32,
    pub dory: Option<&'a mut (dyn Link + 'static)>,
}

impl<T: crate::dap::Transport> JtagChain<'_, T> {
    pub fn id(&mut self) -> Result<String, Error> {
        self.dap.swj_clock(CHECK_SLOW_KHZ * 1000)?;
        let c = crate::jtag::scan_chain(self.dap)?;
        let ids: Vec<String> = c.taps.iter().map(|t| t.idcode.map(|i| format!("{i:08x}")).unwrap_or("bypass".into())).collect();
        Ok(format!("jtag {} ir {:?}", ids.join(","), c.ir.map(|i| i.total)))
    }
}

impl<T: crate::dap::Transport> Prober for JtagChain<'_, T> {
    fn dory(&mut self) -> Option<&mut (dyn Link + 'static)> {
        self.dory.as_deref_mut()
    }
    fn quick(&mut self, khz: u32) -> Result<Point, Error> {
        let s = crate::tck::sweep_jtag_chain_from(self.dap, self.clk_sys, CHECK_SLOW_KHZ, &[khz], 1, 1024)?;
        Ok(s.points[0].clone())
    }
    fn fast(&mut self) -> Result<Sweep, Error> {
        crate::tck::jtag_chain_plan(self.dap, self.clk_sys, crate::tck::STEPS_KHZ[0], &crate::tck::STEPS_KHZ, crate::tck::Plan::Search, 8192)
    }
    fn full(&mut self) -> Result<Sweep, Error> {
        crate::tck::sweep_jtag_chain(self.dap, self.clk_sys, &crate::tck::STEPS_KHZ, 3, 8192)
    }
    fn set_khz(&mut self, khz: u32) -> Result<(), Error> {
        self.dap.swj_clock(khz * 1000)
    }
}

/// SWD: the DPIDR and the APs' IDRs; DPIDR and TAR checks
pub struct SwdTarget<'a, T: crate::dap::Transport> {
    pub dap: &'a mut crate::dap::Dap<T>,
    pub clk_sys: u32,
    pub dory: Option<&'a mut (dyn Link + 'static)>,
}

impl<T: crate::dap::Transport> SwdTarget<'_, T> {
    pub fn id(&mut self) -> Result<String, Error> {
        self.dap.swj_clock(CHECK_SLOW_KHZ * 1000)?;
        let s = crate::adi::scan_swd(self.dap)?;
        let aps: Vec<String> = s.aps.iter().map(|a| format!("{}:{:08x}", a.index, a.idr)).collect();
        Ok(format!("swd {:08x} {}", s.dpidr.raw, aps.join(",")))
    }
}

impl<T: crate::dap::Transport> Prober for SwdTarget<'_, T> {
    fn dory(&mut self) -> Option<&mut (dyn Link + 'static)> {
        self.dory.as_deref_mut()
    }
    fn quick(&mut self, khz: u32) -> Result<Point, Error> {
        let s = crate::tck::sweep_swd_from(self.dap, self.clk_sys, CHECK_SLOW_KHZ, &[khz], 1, None)?;
        Ok(s.points[0].clone())
    }
    fn fast(&mut self) -> Result<Sweep, Error> {
        crate::tck::swd_plan(self.dap, self.clk_sys, crate::tck::STEPS_KHZ[0], &crate::tck::STEPS_KHZ, crate::tck::Plan::Search, None)
    }
    fn full(&mut self) -> Result<Sweep, Error> {
        crate::tck::sweep_swd(self.dap, self.clk_sys, &crate::tck::STEPS_KHZ, 3, None)
    }
    fn set_khz(&mut self, khz: u32) -> Result<(), Error> {
        self.dap.swj_clock(khz * 1000)?;
        crate::adi::scan_swd(self.dap).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tck::Outcome;

    struct Fake {
        clean_to: u32,
        quick_calls: Vec<u32>,
        full_calls: u32,
        at: u32,
    }

    impl Prober for Fake {
        fn quick(&mut self, khz: u32) -> Result<Point, Error> {
            self.quick_calls.push(khz);
            let ok = khz <= self.clean_to;
            Ok(Point { asked_khz: khz, actual_hz: khz * 1000, clean: ok, outcomes: vec![if ok { Outcome::ok("bypass", "") } else { Outcome::bad("bypass", "lost bits") }] })
        }
        fn fast(&mut self) -> Result<Sweep, Error> {
            self.full()
        }
        fn full(&mut self) -> Result<Sweep, Error> {
            self.full_calls += 1;
            let c = self.clean_to;
            Ok(crate::tck::sweep(&crate::tck::STEPS_KHZ, 1, |k| k * 1000, |k| vec![if k <= c { Outcome::ok("bypass", "") } else { Outcome::bad("bypass", "") }]))
        }
        fn set_khz(&mut self, khz: u32) -> Result<(), Error> {
            self.at = khz;
            Ok(())
        }
    }

    #[test]
    fn the_record_round_trips_and_rejects_junk() {
        let r = Record { kind: 2, id: 0x0123_4567_89AB_CDEF, khz: 4000, highest_khz: 8000, at_s: 1_700_000_000 };
        assert_eq!(Record::from_bytes(&r.to_bytes()), Some(r));
        assert!(r.to_bytes().len() <= 64, "fits the probe's 64-byte slot");
        assert_eq!(Record::from_bytes(b"TCK0............................."), None);
        assert_eq!(Record::from_bytes(&[]), None);
        assert_ne!(id_hash("e200 06a4401d"), id_hash("e200 06a4401e"));
    }

    #[test]
    fn scan_once_then_reuse_while_the_id_matches_and_the_check_passes() {
        let mut st = Where::Mem(MemStore::default());
        let mut p = Fake { clean_to: 8000, quick_calls: vec![], full_calls: 0, at: 0 };
        let c = choose(&mut p, &mut st, Kind::E200, "e200 06a4401d", false, true).unwrap();
        assert_eq!((c.source, c.khz, p.full_calls, p.at), ("scanned", 4000, 1, 4000));
        assert_eq!(c.why.as_deref(), Some("nothing cached"));
        // again: cached, one quick check at 4000, no sweep
        let c = choose(&mut p, &mut st, Kind::E200, "e200 06a4401d", false, true).unwrap();
        assert_eq!((c.source, c.khz, p.full_calls), ("cached", 4000, 1));
        assert_eq!(p.quick_calls, vec![4000]);
        assert!(c.line().starts_with("TCK 4000 kHz (cached in memory, ID matched, check ok"), "{}", c.line());
        // another board: a sweep
        let c = choose(&mut p, &mut st, Kind::E200, "e200 06a4401e", false, true).unwrap();
        assert_eq!((c.source, p.full_calls), ("scanned", 2));
        assert!(c.why.unwrap().contains("ID differs"));
        // the same ID text on another kind of target is another target
        let c = choose(&mut p, &mut st, Kind::Swd, "e200 06a4401e", false, true).unwrap();
        assert_eq!((c.source, p.full_calls), ("scanned", 3));
        // the wiring got worse: the check fails at the cached clock, so it sweeps and picks lower
        p.clean_to = 3000;
        let c = choose(&mut p, &mut st, Kind::Swd, "e200 06a4401e", false, true).unwrap();
        assert_eq!((c.source, c.khz, p.full_calls), ("scanned", 1000, 4));
        assert!(c.why.as_deref().unwrap().contains("check failed at the cached 4000 kHz"), "{:?}", c.why);
        // --rescan sweeps whatever is cached
        let c = choose(&mut p, &mut st, Kind::Swd, "e200 06a4401e", true, true).unwrap();
        assert_eq!((c.source, c.why.as_deref(), p.full_calls), ("scanned", Some("--rescan"), 5));
        // cleared: a sweep
        st.clear(None).unwrap();
        assert_eq!(choose(&mut p, &mut st, Kind::Swd, "e200 06a4401e", false, true).unwrap().source, "scanned");
    }

    #[test]
    fn the_host_file_expires() {
        let mut f = FileStore { path: std::env::temp_dir().join("dory-tck-test").join(format!("t{}.bin", std::process::id())) };
        let old = Record { kind: 1, id: 1, khz: 1000, highest_khz: 2000, at_s: now_s() - FILE_MAX_AGE.as_secs() - 10 };
        f.set(&old.to_bytes()).unwrap();
        assert_eq!(f.get().unwrap(), None, "older than a bench session");
        let new = Record { at_s: now_s(), ..old };
        f.set(&new.to_bytes()).unwrap();
        assert_eq!(f.get().unwrap().as_deref().and_then(Record::from_bytes), Some(new));
        f.clear().unwrap();
        assert_eq!(f.get().unwrap(), None);
    }

    #[test]
    fn a_noted_step_down_lowers_the_cached_clock_once() {
        let mut st = Where::Mem(MemStore::default());
        let mut p = Fake { clean_to: 8000, quick_calls: vec![], full_calls: 0, at: 0 };
        let id = format!("swd step-test {}", std::process::id());
        assert_eq!(choose(&mut p, &mut st, Kind::Swd, &id, false, false).unwrap().khz, 4000);
        // a session at 4000 kHz hit wire errors and stepped down to 2000
        note_step(&crate::dap::StepNote { serial: "X".into(), kind: Kind::Swd as u8, id: id.clone() }, 2000);
        let c = choose(&mut p, &mut st, Kind::Swd, &id, false, false).unwrap();
        assert_eq!((c.source, c.khz, c.lowered_from), ("cached", 2000, Some(4000)));
        assert!(c.line().contains("lowered from 4000 kHz after wire errors"), "{}", c.line());
        assert_eq!(p.quick_calls.last(), Some(&2000));
        // the note is used up; the lower clock stays cached
        let c = choose(&mut p, &mut st, Kind::Swd, &id, false, false).unwrap();
        assert_eq!((c.khz, c.lowered_from), (2000, None));
        // a note for another target leaves this one alone
        note_step(&crate::dap::StepNote { serial: "X".into(), kind: Kind::Swd as u8, id: format!("{id} other") }, 250);
        assert_eq!(choose(&mut p, &mut st, Kind::Swd, &id, false, false).unwrap().khz, 2000);
        let _ = take_step(Kind::Swd as u8, id_hash(&format!("{id} other")));
    }
}
