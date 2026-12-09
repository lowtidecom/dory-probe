//! `dory e200 safety`: the MPC5777C's safety state in one read, over Core0's Nexus, nothing halted. Lockstep,
//! the FCCU (OP10 for the NCF status, OP3 for the state), the ERM, PMC and CMU status and SIU_RSR, decoded with the
//! part file's [safety] names. OP3 and OP10 are writes to FCCU_CTRL, but they change nothing: they latch status
//! into registers for reading (RM §62.10.13).

use crate::dap::Error;
use crate::e200::{Jtag, Once};
use crate::e200_nexus::Size;
use crate::parts::Safety;
use serde_json::{json, Value};

/// FCCU offsets (RM ch. 62, the SVD)
pub mod fccu {
    pub const CTRL: u32 = 0x00;
    pub const NCFS_CFG0: u32 = 0x4C;
    pub const NCF_S0: u32 = 0x80;
    pub const NCF_E0: u32 = 0x94;
    pub const NCF_TOE0: u32 = 0xA4;
    pub const NCF_TO: u32 = 0xB4;
    pub const STAT: u32 = 0xC0;
    pub const N2AF: u32 = 0xC4;
    pub const IRQ_STAT: u32 = 0xE0;
    pub const IRQ_ALARM_EN0: u32 = 0xFC;
    pub const NMI_EN0: u32 = 0x10C;
}

/// Every word `read` takes; None where the read failed (the error kept beside)
#[derive(Debug, Clone, Default)]
pub struct Raw {
    pub lockstep: Option<u32>,
    pub rsr: Option<u32>,
    /// FCCU_CTRL after OP10 and after OP3 (OPS in bits 7:6, 3 = successful)
    pub ctrl_op10: Option<u32>,
    pub ctrl_op3: Option<u32>,
    pub ncf_s: [Option<u32>; 2],
    pub stat: Option<u32>,
    pub irq_stat: Option<u32>,
    pub n2af: Option<u32>,
    pub ncf_e: [Option<u32>; 2],
    pub ncf_toe: [Option<u32>; 2],
    pub ncfs_cfg: [Option<u32>; 3],
    pub irq_alarm_en: [Option<u32>; 2],
    pub nmi_en: [Option<u32>; 2],
    pub ncf_to: Option<u32>,
    pub erm_cr: [Option<u32>; 3],
    pub erm_sr: [Option<u32>; 3],
    /// (channel, EAR, SYN) for each channel whose SR flags are set
    pub erm_ear: Vec<(u32, Option<u32>, Option<u32>)>,
    pub pmc_esr_td: Option<u32>,
    pub cmu_csr: Vec<Option<u32>>,
    pub cmu_isr: Vec<Option<u32>>,
    /// The part file's [[safety.status]] words, in its order (G8779)
    pub status: Vec<Option<u32>>,
    /// Each [[safety.status_gates]] word, in its order
    pub gates: Vec<Option<u32>>,
    pub errors: Vec<String>,
}

fn rd<J: Jtag>(o: &mut Once<J>, a: u32, errs: &mut Vec<String>) -> Option<u32> {
    match o.nexus_read_words(a, 1, Size::Word) {
        Ok(w) => Some(w[0]),
        Err(e) => {
            errs.push(format!("{a:#010x}: {e}"));
            None
        }
    }
}

/// FCCU_CTRL = op, then CTRL read until OPS says done (or 20 reads)
fn fccu_op<J: Jtag>(o: &mut Once<J>, base: u32, op: u32, errs: &mut Vec<String>) -> Option<u32> {
    if let Err(e) = o.nexus_write_words(base + fccu::CTRL, &[op], Size::Word) {
        errs.push(format!("FCCU_CTRL OP{op}: {e}"));
        return None;
    }
    let mut c = None;
    for _ in 0..20 {
        c = rd(o, base + fccu::CTRL, errs);
        match c {
            Some(v) if v >> 6 & 3 == 1 => continue,
            _ => break,
        }
    }
    c
}

/// Read everything, over this core's Nexus (no halt)
pub fn read<J: Jtag>(o: &mut Once<J>, s: &Safety) -> Result<Raw, Error> {
    let mut r = Raw::default();
    let mut e = vec![];
    let f = s.fccu;
    r.lockstep = rd(o, s.siu_lockstep, &mut e);
    r.rsr = rd(o, s.siu_rsr, &mut e);
    r.ctrl_op10 = fccu_op(o, f, 10, &mut e);
    for i in 0..2 {
        r.ncf_s[i] = rd(o, f + fccu::NCF_S0 + 4 * i as u32, &mut e);
    }
    r.ctrl_op3 = fccu_op(o, f, 3, &mut e);
    r.stat = rd(o, f + fccu::STAT, &mut e);
    r.irq_stat = rd(o, f + fccu::IRQ_STAT, &mut e);
    r.n2af = rd(o, f + fccu::N2AF, &mut e);
    for i in 0..2 {
        let k = 4 * i as u32;
        r.ncf_e[i] = rd(o, f + fccu::NCF_E0 + k, &mut e);
        r.ncf_toe[i] = rd(o, f + fccu::NCF_TOE0 + k, &mut e);
        r.irq_alarm_en[i] = rd(o, f + fccu::IRQ_ALARM_EN0 + k, &mut e);
        r.nmi_en[i] = rd(o, f + fccu::NMI_EN0 + k, &mut e);
    }
    for i in 0..3 {
        r.ncfs_cfg[i] = rd(o, f + fccu::NCFS_CFG0 + 4 * i as u32, &mut e);
    }
    r.ncf_to = rd(o, f + fccu::NCF_TO, &mut e);
    for i in 0..3 {
        r.erm_cr[i] = rd(o, s.erm + 4 * i as u32, &mut e);
        r.erm_sr[i] = rd(o, s.erm + 0x10 + 4 * i as u32, &mut e);
    }
    for ch in 0..s.erm_channels {
        if erm_flags(&r.erm_sr, ch) != (false, false) {
            let a = s.erm + 0x100 + 0x10 * ch;
            r.erm_ear.push((ch, rd(o, a, &mut e), rd(o, a + 4, &mut e)));
        }
    }
    r.pmc_esr_td = rd(o, s.pmc + 0x8C, &mut e);
    for n in 0..s.cmus {
        let b = s.cmu + n * s.cmu_step;
        r.cmu_csr.push(rd(o, b, &mut e));
        r.cmu_isr.push(rd(o, b + 0x10, &mut e));
    }
    for g in &s.status_gates {
        r.gates.push(rd(o, g.addr, &mut e));
    }
    for w in &s.status {
        let skip = gated(&r, s, &w.block).is_some();
        r.status.push(if skip { None } else { rd(o, w.addr, &mut e) });
    }
    r.errors = e;
    Ok(r)
}

/// What an enabled NCF `n` does, from the enable words: the state it takes the FCCU to, and the interrupt, NMI and
/// reset it raises there
fn reactions(r: &Raw, n: u32) -> Vec<String> {
    let mut re = vec![if bit(&r.ncf_toe, n) == Some(true) { "ALARM, then FAULT after NCF_TO" } else { "FAULT at once" }.to_string()];
    if bit(&r.ncf_toe, n) == Some(true) && bit(&r.irq_alarm_en, n) == Some(true) {
        re.push("the alarm interrupt".into());
    }
    if bit(&r.nmi_en, n) == Some(true) {
        re.push("an NMI in FAULT".into());
    }
    if let Some(Some(c)) = r.ncfs_cfg.get((n / 16) as usize) {
        let f = c >> (2 * (n % 16)) & 3;
        if f != 0 {
            re.push(format!("a reset in FAULT (NCFS_CFG{} field {f})", n / 16));
        }
    }
    re
}

/// G9571: a warning when NCF 9 (SPURIOUS_DEBUG_SSCM_ACTIVATION) is enabled, naming what it would do. Dory's own
/// JCOMP rises from low set it about 1 time in 32 (NB55, G9569), so on such a part a Dory command can trip it
pub fn ncf9_warning(r: &Raw) -> Option<String> {
    (bit(&r.ncf_e, 9) == Some(true)).then(|| {
        format!(
            "NCF 9 (SPURIOUS_DEBUG_SSCM_ACTIVATION) is enabled ({}): each rise of JCOMP from low sets it about 1 time in 32 (G9569), so a Dory command can trip it; `dory batch` or `dory serve` raise the pin once for many commands",
            reactions(r, 9).join(", ")
        )
    })
}

/// G9571: just the words [`ncf9_warning`] needs, NCF 9's enable and reaction (5 Nexus reads, all in word 0)
pub fn read_ncf9<J: Jtag>(o: &mut Once<J>, f: u32) -> Raw {
    let mut r = Raw::default();
    let mut e = vec![];
    r.ncf_e[0] = rd(o, f + fccu::NCF_E0, &mut e);
    if r.ncf_e[0].is_some_and(|v| v & 1 << 9 != 0) {
        r.ncf_toe[0] = rd(o, f + fccu::NCF_TOE0, &mut e);
        r.irq_alarm_en[0] = rd(o, f + fccu::IRQ_ALARM_EN0, &mut e);
        r.nmi_en[0] = rd(o, f + fccu::NMI_EN0, &mut e);
        r.ncfs_cfg[0] = rd(o, f + fccu::NCFS_CFG0, &mut e);
    }
    r.errors = e;
    r
}

/// G9575: NCF 9's status now, for the rise log: OP10, then NCF_S0, as `read` does. None if either failed
pub fn read_ncf9_status<J: Jtag>(o: &mut Once<J>, f: u32) -> Option<bool> {
    let mut e = vec![];
    fccu_op(o, f, 10, &mut e)?;
    rd(o, f + fccu::NCF_S0, &mut e).map(|v| v & 1 << 9 != 0)
}

/// FCCU words only `safety --armed` reads (MPC5777CRM Rev. 8 §62.10, offsets from the pinned SVD)
pub mod fccu_cfg {
    pub const CFG: u32 = 0x08;
    pub const NCF_CFG0: u32 = 0x1C;
    pub const CFG_TO: u32 = 0xB8;
    pub const IRQ_EN: u32 = 0xE4;
    pub const TRANS_LOCK: u32 = 0xF0;
    pub const PERMNT_LOCK: u32 = 0xF4;
    pub const EOUT_SIG_EN0: u32 = 0x11C;
}

/// G9563: what's armed. `r` holds the enable words `read` takes too (no status: no OP10 or OP3 to get them)
#[derive(Debug, Clone, Default)]
pub struct Armed {
    pub r: Raw,
    pub cfg: Option<u32>,
    pub ncf_cfg: [Option<u32>; 2],
    pub cfg_to: Option<u32>,
    pub irq_en: Option<u32>,
    pub trans_lock: Option<u32>,
    pub permnt_lock: Option<u32>,
    pub eout_sig_en: [Option<u32>; 2],
    /// each CMU's HFREFR and LFREFR, and CMU_0's MDR
    pub cmu_hf: Vec<Option<u32>>,
    pub cmu_lf: Vec<Option<u32>>,
    pub cmu0_mdr: Option<u32>,
    pub ecceir: Option<u32>,
}

/// G9563: the safety configuration as it stands, by plain reads over this core's Nexus. Nothing is written: no FCCU
/// operation (CTRL untouched: none of these words needs one, RM §62.10.1's list), no key, no clear, and no SSCM word
pub fn read_armed<J: Jtag>(o: &mut Once<J>, s: &Safety) -> Result<Armed, Error> {
    let mut a = Armed::default();
    let mut e = vec![];
    let f = s.fccu;
    a.r.lockstep = rd(o, s.siu_lockstep, &mut e);
    a.r.rsr = rd(o, s.siu_rsr, &mut e);
    a.cfg = rd(o, f + fccu_cfg::CFG, &mut e);
    for i in 0..2 {
        let k = 4 * i as u32;
        a.ncf_cfg[i] = rd(o, f + fccu_cfg::NCF_CFG0 + k, &mut e);
        a.r.ncf_e[i] = rd(o, f + fccu::NCF_E0 + k, &mut e);
        a.r.ncf_toe[i] = rd(o, f + fccu::NCF_TOE0 + k, &mut e);
        a.r.irq_alarm_en[i] = rd(o, f + fccu::IRQ_ALARM_EN0 + k, &mut e);
        a.r.nmi_en[i] = rd(o, f + fccu::NMI_EN0 + k, &mut e);
        a.eout_sig_en[i] = rd(o, f + fccu_cfg::EOUT_SIG_EN0 + k, &mut e);
    }
    for i in 0..3 {
        a.r.ncfs_cfg[i] = rd(o, f + fccu::NCFS_CFG0 + 4 * i as u32, &mut e);
    }
    a.r.ncf_to = rd(o, f + fccu::NCF_TO, &mut e);
    a.cfg_to = rd(o, f + fccu_cfg::CFG_TO, &mut e);
    a.irq_en = rd(o, f + fccu_cfg::IRQ_EN, &mut e);
    a.trans_lock = rd(o, f + fccu_cfg::TRANS_LOCK, &mut e);
    a.permnt_lock = rd(o, f + fccu_cfg::PERMNT_LOCK, &mut e);
    for i in 0..3 {
        a.r.erm_cr[i] = rd(o, s.erm + 4 * i as u32, &mut e);
    }
    for n in 0..s.cmus {
        let b = s.cmu + n * s.cmu_step;
        a.r.cmu_csr.push(rd(o, b, &mut e));
        a.cmu_hf.push(rd(o, b + 0x8, &mut e));
        a.cmu_lf.push(rd(o, b + 0xC, &mut e));
    }
    a.cmu0_mdr = rd(o, s.cmu + 0x18, &mut e);
    a.ecceir = s.siu_ecceir.and_then(|w| rd(o, w, &mut e));
    a.r.errors = e;
    Ok(a)
}

/// `safety --armed`'s lines and JSON
pub fn armed_report(a: &Armed, s: &Safety) -> (Vec<String>, Value) {
    let h = |v: Option<u32>| v.map(|v| format!("{v:#010x}")).unwrap_or_else(|| "not read".into());
    let name = |n: u32| s.ncf.get(n as usize).cloned().unwrap_or_else(|| format!("NCF {n}"));
    let mut l = vec![];
    l.push(format!("lockstep: {}", match a.r.lockstep { Some(v) if v & 1 != 0 => "on (SIU_LOCKSTEP LSE 1)", Some(_) => "off (SIU_LOCKSTEP LSE 0)", None => "not read" }));
    // FCCU_CFG (RM §62.10.3; SVD bit numbers from the LSB)
    let fom = a.cfg.map(|c| c >> 6 & 7);
    let cfg = a.cfg.map(|c| {
        let mode = ["Dual-Rail", "Time-Switching", "Bistable", "reserved 3", "reserved 4", "Test 0", "Test 1", "Test 2"][(c >> 6 & 7) as usize];
        let eout = if c >> 24 & 1 == 0 {
            "EOUT inactive (high-Z)".to_string()
        } else {
            format!("EOUT active, {}", ["driven by the FSM", "always low", "driven by the FSM", "high until a fault, then the FSM"][(c >> 22 & 3) as usize])
        };
        format!("{eout}; mode {mode}, PS {}, SM {}, prescaler {}", c >> 9 & 1, if c >> 10 & 1 == 0 { "slow" } else { "fast" }, (c >> 15 & 1) << 6 | (c & 0x3F))
    });
    l.push(format!("FCCU_CFG {}: {}", h(a.cfg), cfg.clone().unwrap_or_default()));
    l.push(format!(
        "FCCU config lock: TRANS_LOCK {} PERMNT_LOCK {} (the RM gives only what writes do: BCh unlocks, FFh locks for good; shown as read)",
        h(a.trans_lock),
        h(a.permnt_lock)
    ));
    l.push(format!("FCCU: NCF_TO {}, CFG_TO {}, CFG_TO_IEN {}", a.r.ncf_to.map(|v| v.to_string()).unwrap_or("not read".into()), a.cfg_to.map(|v| (v & 7).to_string()).unwrap_or("not read".into()), a.irq_en.map(|v| (v & 1).to_string()).unwrap_or("not read".into())));
    let mut armed = vec![];
    let mut off = 0;
    for n in 0..s.ncf.len() as u32 {
        match bit(&a.r.ncf_e, n) {
            Some(true) => {}
            Some(false) => {
                off += 1;
                continue;
            }
            None => continue,
        }
        let rec = match bit(&a.ncf_cfg, n) {
            Some(true) => "software-recovered",
            Some(false) => "hardware-recovered",
            None => "recovery not read",
        };
        let eout = match (fom, bit(&a.eout_sig_en, n)) {
            (Some(2), Some(true)) => ", EOUT signalled",
            (Some(2), Some(false)) => ", EOUT not signalled (Bistable, EOUT_SIG_EN 0)",
            _ => "",
        };
        let re = reactions(&a.r, n);
        l.push(format!("  NCF {n:>2} {:<32} {}; {rec}{eout}", name(n), re.join(", ")));
        armed.push(json!({"ncf": n, "name": name(n), "reaction": re, "recovery": rec, "eout_sig_en": bit(&a.eout_sig_en, n)}));
    }
    l.insert(l.len() - armed.len(), format!("NCFs enabled: {} ({off} not)", armed.len()));
    let ncf9 = ncf9_warning(&a.r);
    if let Some(w) = &ncf9 {
        l.push(format!("  warning: {w}"));
    }
    let irc = 16.0e6;
    let mut cmus = vec![];
    for n in 0..a.r.cmu_csr.len() {
        let c = a.r.cmu_csr[n];
        let on = c.map(|v| v & 1 != 0);
        let what = s.cmu_names.get(n).map(|m| format!(" ({m})")).unwrap_or_default();
        let hz = |v: Option<u32>| v.map(|v| (v & 0xFFF) as f64 / 16.0 * irc / 4.0 / 1e6);
        let (hf, lf) = (hz(a.cmu_hf[n]), hz(a.cmu_lf[n]));
        let mut x = format!("CMU_{n}{what}: CLKMN1 monitor {}", match on { Some(true) => "on", Some(false) => "off", None => "not read" });
        if on == Some(true) {
            if let (Some(hf), Some(lf)) = (hf, lf) {
                x += &format!(", window {lf:.1}-{hf:.1} MHz (HFREF {:#x}, LFREF {:#x}; IRC 16 MHz)", a.cmu_hf[n].unwrap_or(0) & 0xFFF, a.cmu_lf[n].unwrap_or(0) & 0xFFF);
            }
        }
        if n == 0 {
            // RM §19.13.2.1: CMU_0 watches XOSC by itself once SIU_RSR[XOSC] says it's stable; not software's to set
            x += &format!("; XOSC monitor {}", match a.r.rsr { Some(r) if r >> 7 & 1 != 0 => "on (SIU_RSR XOSC 1: automatic, RM §19.13.2.1)", Some(_) => "off (SIU_RSR XOSC 0)", None => "not known (SIU_RSR not read)" });
        }
        l.push(x);
        cmus.push(json!({"cmu": n, "monitors": s.cmu_names.get(n), "csr": c.map(|v| format!("{v:#010x}")), "monitor_on": on, "high_mhz": hf, "low_mhz": lf}));
    }
    l.push(format!("ERM CR0-2: {} {} {}", h(a.r.erm_cr[0]), h(a.r.erm_cr[1]), h(a.r.erm_cr[2])));
    if s.siu_ecceir.is_some() {
        l.push(match a.ecceir {
            Some(0) => "SIU_ECCEIR 0x00000000: no ECC error injection set up".into(),
            Some(v) => format!("SIU_ECCEIR {v:#010x}: ECC error injection set up (CHKINVM {:#x}, INVC {})", v & 0x7F, v >> 7 & 1),
            None => "SIU_ECCEIR not read".into(),
        });
    }
    for e in &a.r.errors {
        l.push(format!("not read: {e}"));
    }
    let v = json!({
        "lockstep": a.r.lockstep.map(|v| v & 1 != 0), "fccu_cfg": h(a.cfg), "fccu_cfg_text": cfg, "trans_lock": h(a.trans_lock), "permnt_lock": h(a.permnt_lock),
        "ncf_to": a.r.ncf_to, "cfg_to": a.cfg_to, "cfg_to_ien": a.irq_en.map(|v| v & 1), "ncfs_enabled": armed, "ncfs_not_enabled": off,
        "cmu": cmus, "erm_cr": a.r.erm_cr.iter().map(|w| h(*w)).collect::<Vec<_>>(), "ecceir": a.ecceir.map(|v| format!("{v:#010x}")), "errors": a.r.errors, "ncf9_warning": ncf9,
    });
    (l, v)
}

fn bit(w: &[Option<u32>], n: u32) -> Option<bool> {
    w.get((n / 32) as usize).copied().flatten().map(|v| v >> (n % 32) & 1 != 0)
}

/// An ERM channel's (SBC, NCE): four bits a channel, channel 0 in the top nibble of SR0
fn erm_flags(sr: &[Option<u32>; 3], ch: u32) -> (bool, bool) {
    let Some(Some(w)) = sr.get((ch / 8) as usize) else { return (false, false) };
    let sh = 28 - 4 * (ch % 8);
    (w >> (sh + 3) & 1 != 0, w >> (sh + 2) & 1 != 0)
}

pub fn fccu_state(stat: u32) -> &'static str {
    match stat & 7 {
        0 => "NORMAL",
        1 => "CONFIG",
        2 => "ALARM",
        3 => "FAULT",
        _ => "reserved",
    }
}

// SIU_RSR's status flags (the pinned SVD, RM §8.2.2). CPURS is both cores reset at once (it read "software" until
// G9407); RGF, the reset glitch flag, sits with them as bit 0
const RSR_BITS: &[(u32, &str)] = &[(31, "PORS (power-on)"), (30, "ERS (external pin)"), (22, "CPURS (both cores at once)"), (20, "FOSURS (FOSU)"), (19, "FCCURS (FCCU)"), (18, "STCURS (self-test)"), (17, "SSRS (software system)"), (16, "SERF (soft external)"), (0, "RGF (reset glitch)")];

/// G9407: SIU_RSR's configuration fields, loaded from the Miscellaneous DCF record (or pins in legacy mode) at reset,
/// and XOSC's set-once stable flag: (name, value) in the order the line gives them
pub fn rsr_config(v: u32) -> Vec<(&'static str, u32)> {
    vec![("XOSC", v >> 7 & 1), ("WKPCFG", v >> 15 & 1), ("XOSCHIGH", v >> 4 & 1), ("ABR", v >> 3 & 1), ("BOOTCFG", v >> 1 & 3)]
}

/// G9407: the checker core's mismatch faults, NCF 10 and 11 (RCCU_0/1, "Safety cores out of sync during lockstep",
/// RM §62.1.3)
pub const LOCKSTEP_NCFS: [u32; 2] = [10, 11];

/// SIU_RSR's reset sources that are set, named
pub fn rsr_sources(v: u32) -> Vec<&'static str> {
    RSR_BITS.iter().filter(|(b, _)| v >> b & 1 != 0).map(|(_, n)| *n).collect()
}

/// One NCF as M's ledger has it (dulse hw/docs/mpc5777c/ledger/fccu_ncf.toml, G8009): what was seen on the
/// board, with the run that saw it
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct NcfFact {
    pub n: u32,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub latches: Option<String>,
    #[serde(default)]
    pub clears: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub cite: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// The ledger's `[[ncf]]` entries by number
pub fn ncf_facts(text: &str) -> Result<std::collections::BTreeMap<u32, NcfFact>, String> {
    #[derive(serde::Deserialize)]
    struct File {
        #[serde(default)]
        ncf: Vec<NcfFact>,
    }
    let f: File = toml::from_str(text).map_err(|e| e.to_string())?;
    Ok(f.ncf.into_iter().map(|x| (x.n, x)).collect())
}

/// The report: lines for a person and the JSON result
pub fn report(r: &Raw, s: &Safety) -> (Vec<String>, Value) {
    report_with(r, s, None)
}

/// [`report`], with each set NCF's observed behaviour from M's ledger under its line when `facts` has it
pub fn report_with(r: &Raw, s: &Safety, facts: Option<&std::collections::BTreeMap<u32, NcfFact>>) -> (Vec<String>, Value) {
    let mut l = vec![];
    let h = |v: Option<u32>| v.map(|v| format!("{v:#010x}")).unwrap_or_else(|| "not read".into());
    let name = |n: u32| s.ncf.get(n as usize).cloned().unwrap_or_else(|| format!("NCF {n}"));
    // lockstep
    let ls = r.lockstep.map(|v| v & 1 != 0);
    // the checker's mismatch NCFs, named from the part's table; only meaningful with lockstep on
    let checker: Vec<(u32, Option<bool>)> = LOCKSTEP_NCFS.iter().map(|n| (*n, ncf_set(r, *n))).collect();
    let said = |(n, x): &(u32, Option<bool>)| format!("{n} {} {}", name(*n), match x { Some(true) => "SET", Some(false) => "clear", None => "not read" });
    l.push(match ls {
        Some(true) => format!("lockstep: on (SIU_LOCKSTEP LSE 1); checker mismatch NCF {}", checker.iter().map(said).collect::<Vec<_>>().join(", ")),
        Some(false) => "lockstep: off (SIU_LOCKSTEP LSE 0): no checker core, so NCF 10/11 say nothing".to_string(),
        None => "lockstep: not read".to_string(),
    });
    // SIU_RSR: the last reset's sources (the only record the chip keeps) and the configuration it came up with
    let rsr_why: Vec<&str> = r.rsr.map(|v| RSR_BITS.iter().filter(|(b, _)| v >> b & 1 != 0).map(|(_, n)| *n).collect()).unwrap_or_default();
    let cfg = r.rsr.map(rsr_config).unwrap_or_default();
    l.push(format!(
        "SIU_RSR {}: last reset {}{}",
        h(r.rsr),
        if rsr_why.is_empty() { "-".to_string() } else { rsr_why.join(", ") },
        if cfg.is_empty() { String::new() } else { format!("; {}", cfg.iter().map(|(n, v)| format!("{n} {v}")).collect::<Vec<_>>().join(" ")) }
    ));
    // FCCU
    let st = r.stat.map(fccu_state);
    let ops_ok = |c: Option<u32>| c.is_some_and(|c| c >> 6 & 3 == 3);
    l.push(format!(
        "FCCU: {}{}, IRQ_STAT {}{}",
        st.unwrap_or("state not read"),
        if r.stat.is_some() && !ops_ok(r.ctrl_op3) { " (OP3 didn't report done: may be stale)" } else { "" },
        h(r.irq_stat),
        r.ncf_to.map(|t| format!(", NCF_TO {t}")).unwrap_or_default()
    ));
    let mut set = vec![];
    for n in 0..s.ncf.len() as u32 {
        if bit(&r.ncf_s, n) != Some(true) {
            continue;
        }
        let en = bit(&r.ncf_e, n) == Some(true);
        let reaction = if en { reactions(r, n).join(", ") } else { "none (not enabled)".into() };
        l.push(format!("  NCF {n:>2} {:<32} set; reaction: {reaction}", name(n)));
        let fact = facts.and_then(|f| f.get(&n));
        if let Some(f) = fact {
            if let Some(m) = f.name.as_deref().filter(|m| !m.eq_ignore_ascii_case(&name(n))) {
                l.push(format!("         the ledger calls it {m}"));
            }
            let mut seen = vec![];
            if let Some(x) = &f.latches {
                seen.push(x.clone());
            }
            if let Some(x) = &f.clears {
                seen.push(format!("clears: {x}"));
            }
            if !seen.is_empty() {
                l.push(format!("         seen: {}{}", seen.join("; "), f.run.as_deref().map(|r| format!(" ({r})")).unwrap_or_default()));
            }
            if let Some(x) = &f.note {
                l.push(format!("         note: {x}"));
            }
        }
        let dory = s.probe_sets.iter().find(|p| p.ncf == n).map(|p| p.by.clone());
        if let Some(by) = &dory {
            l.push(format!("         Dory sets this: {by}"));
        }
        set.push(json!({"ncf": n, "name": name(n), "enabled": en, "reaction": reaction, "ledger": fact, "dory_sets": dory}));
    }
    if set.is_empty() && r.ncf_s.iter().all(Option::is_some) {
        l.push("  no NCF set".into());
    }
    if !ops_ok(r.ctrl_op10) && r.ncf_s.iter().any(Option::is_some) {
        l.push("  (OP10 didn't report done: NCF_S may be stale)".into());
    }
    let enabled: Vec<Value> = (0..s.ncf.len() as u32).filter(|n| bit(&r.ncf_e, *n) == Some(true)).map(|n| json!({"ncf": n, "name": name(n)})).collect();
    if !enabled.is_empty() {
        l.push(format!("  enabled: {}", enabled.iter().map(|e| format!("{} {}", e["ncf"], e["name"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ")));
    }
    let ncf9 = ncf9_warning(r);
    if let Some(w) = &ncf9 {
        l.push(format!("  warning: {w}"));
    }
    // ERM
    let mut erm = vec![];
    for (ch, ear, syn) in &r.erm_ear {
        let (sbc, nce) = erm_flags(&r.erm_sr, *ch);
        let n = s.erm_names.get(*ch as usize).cloned().unwrap_or_default();
        let what = [(sbc, "single-bit corrected"), (nce, "non-correctable")].iter().filter(|x| x.0).map(|x| x.1).collect::<Vec<_>>().join(" + ");
        l.push(format!("ERM channel {ch} ({n}): {what}, EAR {}, SYN {}", h(*ear), h(*syn)));
        erm.push(json!({"channel": ch, "name": n, "sbc": sbc, "nce": nce, "ear": ear.map(|v| format!("{v:#010x}")), "syn": syn.map(|v| format!("{v:#010x}"))}));
    }
    if erm.is_empty() && r.erm_sr.iter().all(Option::is_some) {
        l.push(format!("ERM: no channel flagged (CR {} {} {})", h(r.erm_cr[0]), h(r.erm_cr[1]), h(r.erm_cr[2])));
    }
    // PMC and CMUs
    let td: Vec<&str> = r.pmc_esr_td.map(|v| [(0, "TEMP0_0"), (1, "TEMP0_2"), (3, "TEMP1_0"), (4, "TEMP1_2")].iter().filter(|(b, _)| v >> b & 1 != 0).map(|(_, n)| *n).collect()).unwrap_or_default();
    l.push(format!("PMC ESR_TD {}: {}", h(r.pmc_esr_td), if td.is_empty() { "no temperature event".to_string() } else { td.join(", ") }));
    let mut cmus = vec![];
    // G9538: RM §22.5.5 says a CMU_ISR read before a CMU event may fetch an incorrect value, so the flags count as
    // events only once an event is known: a CMU NCF (CMU_0_OSC, CMU_0_PLL, CMU_COMP, CMU_OTHER) set in the FCCU
    let known = cmu_event_known(r, s);
    let mut caveat = false;
    for (n, (c, i)) in r.cmu_csr.iter().zip(&r.cmu_isr).enumerate() {
        let flags: Vec<&str> = i.map(|v| CMU_ISR_BITS.iter().filter(|(b, _)| v >> b & 1 != 0).map(|(_, n)| *n).collect()).unwrap_or_default();
        let on = c.map(|v| v & 1 != 0);
        if !flags.is_empty() || on == Some(true) {
            let f = match (flags.is_empty(), known) {
                (true, _) => String::new(),
                (false, Some(true)) => format!(", {}", flags.join(", ")),
                (false, _) => {
                    caveat = true;
                    format!(", ISR flags {} (not counted as events: §22.5.5)", flags.join(", "))
                }
            };
            l.push(format!("CMU_{n}: {}{f}", if on == Some(true) { "monitoring" } else { "off" }));
        }
        let ev: Vec<&str> = if known == Some(true) { flags.clone() } else { vec![] };
        cmus.push(json!({"cmu": n, "csr": c.map(|v| format!("{v:#010x}")), "isr": i.map(|v| format!("{v:#010x}")), "monitoring": on, "isr_flags": flags, "events": ev}));
    }
    if caveat {
        l.push("  (RM §22.5.5: CMU_ISR read before a CMU event may fetch an incorrect value, and no CMU NCF is set, so these flags may not be real)".to_string());
    }
    if r.cmu_csr.iter().all(|c| c.is_some_and(|v| v & 1 == 0)) && r.cmu_isr.iter().all(|i| *i == Some(0)) {
        l.push(format!("CMU_0-{}: all off, no events", r.cmu_csr.len().saturating_sub(1)));
    }
    l.extend(status_lines(r, s));
    for e in &r.errors {
        l.push(format!("not read: {e}"));
    }
    let hx = |v: Option<u32>| v.map(|v| format!("{v:#010x}"));
    let v = json!({
        "ncf9_warning": ncf9,
        "lockstep": ls,
        "lockstep_checker": checker.iter().map(|(n, x)| (name(*n), json!(x))).collect::<serde_json::Map<_, _>>(),
        "siu_rsr": hx(r.rsr), "reset_sources": rsr_why,
        "reset_config": cfg.iter().map(|(n, v)| (n.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
        "fccu": {"state": st, "stat": hx(r.stat), "irq_stat": hx(r.irq_stat), "n2af": hx(r.n2af), "ncf_s": r.ncf_s.map(hx), "ncf_e": r.ncf_e.map(hx),
                 "ncf_toe": r.ncf_toe.map(hx), "irq_alarm_en": r.irq_alarm_en.map(hx), "nmi_en": r.nmi_en.map(hx), "ncfs_cfg": r.ncfs_cfg.map(hx), "ncf_to": r.ncf_to,
                 "ctrl_op10": hx(r.ctrl_op10), "ctrl_op3": hx(r.ctrl_op3), "set": set, "enabled": enabled},
        "erm": {"cr": r.erm_cr.map(hx), "sr": r.erm_sr.map(hx), "flagged": erm},
        "pmc": {"esr_td": hx(r.pmc_esr_td), "temp_events": td},
        "cmu": cmus,
        "status": s.status.iter().zip(r.status.iter().chain(std::iter::repeat(&None))).map(|(w, v)| json!({"block": w.block, "name": w.name, "addr": format!("{:#010x}", w.addr), "value": hx(*v)})).collect::<Vec<_>>(),
        "status_gates": s.status_gates.iter().zip(r.gates.iter().chain(std::iter::repeat(&None))).map(|(g, v)| json!({"block": g.block, "name": g.name, "addr": format!("{:#010x}", g.addr), "mask": format!("{:#010x}", g.mask), "value": hx(*v), "gated": gated(r, s, &g.block).is_some()})).collect::<Vec<_>>(),
        "errors": r.errors,
    });
    (l, v)
}

/// The software watchdogs (dulse's SVD, RM ch. 34): name, base
pub const SWT: [(&str, u32); 2] = [("SWT_A", 0xFFF3_8000), ("SWT_B", 0xFFF3_4000)];

/// One watchdog's CR, TO and CO. CO shows the down counter only while the watchdog is off (CR.WEN 0, RM §34.4.6),
/// when it doesn't count; on, it reads 0. So the panel never sees a running count
#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct Swt {
    pub cr: Option<u32>,
    pub to: Option<u32>,
    pub co: Option<u32>,
}

pub fn read_swt<J: Jtag>(o: &mut Once<J>) -> (Vec<Swt>, Vec<String>) {
    let mut e = vec![];
    let v = SWT.iter().map(|(_, b)| Swt { cr: rd(o, *b, &mut e), to: rd(o, b + 8, &mut e), co: rd(o, b + 0x14, &mut e) }).collect();
    (v, e)
}

/// `safety --panel` (G8474): the live state in a few lines, read again each poll. `prev` and `dt`: the poll before
/// and the seconds since, for a counting SWT's rate
pub fn panel(r: &Raw, swt: &[Swt], prev: Option<&[Swt]>, dt: f64, s: &Safety) -> Vec<String> {
    let h = |v: Option<u32>| v.map(|v| format!("{v:#010x}")).unwrap_or_else(|| "not read".into());
    let name = |n: u32| s.ncf.get(n as usize).cloned().unwrap_or_else(|| format!("NCF {n}"));
    let mut l = vec![];
    let state = r.stat.map(fccu_state).unwrap_or("not read");
    let eout = r.stat.map(|v| format!("{:02b}", (v & STAT_EOUT) >> 4)).unwrap_or_else(|| "--".into());
    l.push(format!("FCCU     {state:<8} STAT {}  EOUT pins {eout}  IRQ_STAT {}", h(r.stat), h(r.irq_stat)));
    let set: Vec<String> = (0..64).filter(|n| bit(&r.ncf_s, *n) == Some(true)).map(|n| format!("{n} {}", name(n))).collect();
    l.push(format!("NCF_S    {} {}  {}", h(r.ncf_s[0]), h(r.ncf_s[1]), if set.is_empty() { "none set".to_string() } else { set.join(", ") }));
    let mut erm = vec![];
    for ch in 0..s.erm_channels {
        let (sbc, nce) = erm_flags(&r.erm_sr, ch);
        if sbc || nce {
            let n = s.erm_names.get(ch as usize).cloned().unwrap_or_default();
            erm.push(format!("{ch} {n}{}{}", if sbc { " corrected" } else { "" }, if nce { " NON-CORRECTABLE" } else { "" }));
        }
    }
    l.push(format!("ERM      SR {} {} {}  {}", h(r.erm_sr[0]), h(r.erm_sr[1]), h(r.erm_sr[2]), if erm.is_empty() { "no channel flagged".to_string() } else { erm.join(", ") }));
    for (k, ((n, _), w)) in SWT.iter().zip(swt).enumerate() {
        let on = w.cr.map(|c| c & 1 != 0);
        let count = match (on, w.co) {
            (Some(false), Some(co)) => {
                let rate = prev.and_then(|p| p.get(k)).and_then(|p| p.co).filter(|_| dt > 0.0).map(|p| (p as f64 - co as f64) / dt);
                // off, the counter holds where it stopped (AU2: still the same over 5 s)
                format!("CO {co:#010x}{}", match rate {
                    Some(r) if r != 0.0 => format!(" ({r:.0} a second)"),
                    Some(_) => " (held)".to_string(),
                    None => String::new(),
                })
            }
            (Some(true), _) => "CO reads 0 while it's on (RM 34.4.6)".to_string(),
            _ => format!("CO {}", h(w.co)),
        };
        l.push(format!("{n:<8} {:<4} CR {}  TO {}  {count}", match on { Some(true) => "on", Some(false) => "off", None => "?" }, h(w.cr), h(w.to)));
    }
    let rsr: Vec<&str> = r.rsr.map(|y| RSR_BITS.iter().filter(|(n, _)| y >> n & 1 != 0).map(|(_, w)| *w).collect()).unwrap_or_default();
    l.push(format!("lockstep {}  SIU_RSR {} ({})", match r.lockstep.map(|v| v & 1) { Some(1) => "on", Some(_) => "off", None => "?" }, h(r.rsr), if rsr.is_empty() { "-".to_string() } else { rsr.join(", ") }));
    l.extend(status_lines(r, s));
    l
}

/// The gate that keeps `block` unread, with its word, if one is set (an unread gate keeps the block unread too)
fn gated<'a>(r: &Raw, s: &'a Safety, block: &str) -> Option<(&'a crate::parts::StatusGate, Option<u32>)> {
    s.status_gates.iter().enumerate().filter(|(_, g)| g.block == block).find_map(|(i, g)| {
        let v = r.gates.get(i).copied().flatten();
        (v.is_none_or(|v| v & g.mask != 0)).then_some((g, v))
    })
}

/// STCU2_ERR_STAT's flags (RM §63.9.8, the pinned SVD): bit, name, meaning (G9211)
const STCU_ERR_BITS: &[(u32, &str)] = &[
    (0, "INVP (off-line invalid pointer)"),
    (1, "ENGE (off-line engine error)"),
    (3, "WDTO (off-line watchdog time-out: LBIST/MBIST not done in time)"),
    (4, "LOCKE (off-line PLL unlock)"),
    (8, "RFSF (a recoverable fault)"),
    (9, "UFSF (an unrecoverable fault)"),
    (16, "INVPSW (on-line invalid pointer)"),
    (17, "ENGESW (on-line engine error)"),
    (19, "WDTOSW (on-line watchdog time-out)"),
    (20, "LOCKESW (on-line PLL unlock)"),
];

const SSCM_STATUS_BITS: &[(u32, &str)] = &[(14, "CER (configuration error)"), (13, "MER (memory configuration error)"), (12, "NXEN1 (Core1 Nexus on)"), (11, "NXEN (Core0 Nexus on)")];

/// The names of a status word's set flags, where Dory knows them (STCU2 ERR_STAT, SSCM STATUS)
pub fn status_flags(block: &str, name: &str, v: u32) -> Vec<&'static str> {
    match (block, name) {
        ("STCU2", "ERR_STAT") => STCU_ERR_BITS.iter().filter(|(b, _)| v >> b & 1 != 0).map(|(_, n)| *n).collect(),
        // G9407: SSCM_STATUS is the word's high half (RM §52.4.1, the SVD's bit offsets + 16); the low half is
        // reserved (no MEMCONFIG on this part, G9570)
        ("SSCM", "STATUS") => SSCM_STATUS_BITS.iter().filter(|(b, _)| v >> (16 + b) & 1 != 0).map(|(_, n)| *n).collect(),
        _ => vec![],
    }
}

/// G9215: the STCU2 words `e200 stcu` reads, by offset from its base (RM §63.9, the pinned SVD): run state,
/// configuration, flags, then the off-line and on-line (SW) LBIST and MBIST status and end words
pub const STCU_WORDS: &[(&str, u32)] = &[
    ("RUN", 0x00),
    ("RUNSW", 0x04),
    ("CFG", 0x0C),
    ("WDG", 0x14),
    ("INT_FLG", 0x18),
    ("ERR_STAT", 0x24),
    ("ERR_FM", 0x28),
    ("LBS", 0x2C),
    ("LBE", 0x30),
    ("LBSSW", 0x34),
    ("LBESW", 0x38),
    ("MBSL", 0x44),
    ("MBSM", 0x48),
    ("MBSH", 0x4C),
    ("MBEL", 0x50),
    ("MBEM", 0x54),
    ("MBEH", 0x58),
    ("MBSLSW", 0x5C),
    ("MBSMSW", 0x60),
    ("MBSHSW", 0x64),
    ("MBELSW", 0x68),
    ("MBEMSW", 0x6C),
    ("MBEHSW", 0x70),
];

/// What the STCU2's words say ran since its last reset (G9215): (off-line, on-line), each "nothing recorded" or the
/// words that aren't 0 and ERR_STAT's flags for that side. ERR_STAT's low half is the off-line test's, its high half
/// (the *SW flags) the on-line's (RM §63.9.8)
pub fn stcu_verdict(w: &[(&str, u32)]) -> (String, String) {
    let get = |n: &str| w.iter().find(|(k, _)| *k == n).map(|(_, v)| *v).unwrap_or(0);
    let side = |names: &[&str], err: u32| {
        let set: Vec<String> = names.iter().filter(|n| get(n) != 0).map(|n| format!("{n} {:#010x}", get(n))).collect();
        let flags: Vec<&str> = STCU_ERR_BITS.iter().filter(|(b, _)| err >> b & 1 != 0).map(|(_, n)| *n).collect();
        if set.is_empty() && flags.is_empty() {
            "nothing recorded".to_string()
        } else {
            [set.join(", "), flags.join(", ")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("; ")
        }
    };
    let e = get("ERR_STAT");
    (side(&["LBS", "LBE", "MBSL", "MBSM", "MBSH", "MBEL", "MBEM", "MBEH"], e & 0xFFFF), side(&["RUNSW", "LBSSW", "LBESW", "MBSLSW", "MBSMSW", "MBSHSW", "MBELSW", "MBEMSW", "MBEHSW"], e & 0xFFFF_0000))
}

/// The STCU2's base: the part file's STCU2 status words start at its RUN (offset 0)
pub fn stcu_base(s: &Safety) -> Option<u32> {
    s.status.iter().find(|w| w.block == "STCU2" && w.name == "RUN").map(|w| w.addr)
}

/// G9211: SIU_HLTACK2 is the word after SIU_HLT2 (RM §8.2.44-45, 0x9BC and 0x9C0)
pub const HLTACK_AFTER_HLT: u32 = 4;
/// HLTACK reads before giving up on a halt bit's ack
pub const HLTACK_READS: usize = 50;

/// What `safety --unhalt-stcu` did to SIU_HLT2's STCU bit
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Unhalt {
    /// SIU_HLT2 as found; None: not read
    pub hlt: Option<u32>,
    /// the bit was set, so it was lifted
    pub lifted: bool,
    /// HLTACK2 reads until the ack bit cleared, and until it came back after the bit was put back
    pub acked_after: Option<usize>,
    pub reacked_after: Option<usize>,
    /// SIU_HLT2 read after it was put back
    pub hlt_after: Option<u32>,
}

/// G9211: `f` with the STCU2 running: SIU_HLT2's STCU bit (the part file's STCU2 gate) cleared and HLTACK2 waited on,
/// then the bit put back and the ack waited on again, whatever `f` returned. H's P251 sequence over Nexus. A bit
/// already clear is left alone
pub fn with_stcu_unhalted<J: Jtag, T>(o: &mut Once<J>, s: &Safety, f: impl FnOnce(&mut Once<J>) -> Result<T, Error>) -> Result<(T, Unhalt), Error> {
    let g = s.status_gates.iter().find(|g| g.block == "STCU2" && g.name == "SIU_HLT2").ok_or_else(|| Error::Transport("no STCU2 SIU_HLT2 gate in the part file".into()))?;
    let (hlt, ack, m) = (g.addr, g.addr + HLTACK_AFTER_HLT, g.mask);
    let rd = |o: &mut Once<J>, a: u32| o.nexus_read_words(a, 1, Size::Word).map(|w| w[0]);
    let wait_ack = |o: &mut Once<J>, set: bool| -> Result<Option<usize>, Error> {
        for i in 1..=HLTACK_READS {
            if (rd(o, ack)? & m != 0) == set {
                return Ok(Some(i));
            }
        }
        Ok(None)
    };
    let h = rd(o, hlt)?;
    let mut u = Unhalt { hlt: Some(h), ..Default::default() };
    if h & m == 0 {
        return Ok((f(o)?, u));
    }
    u.lifted = true;
    o.nexus_write_words(hlt, &[h & !m], Size::Word)?;
    u.acked_after = wait_ack(o, false)?;
    let t = if u.acked_after.is_some() { Some(f(o)) } else { None };
    o.nexus_write_words(hlt, &[h], Size::Word)?;
    u.reacked_after = wait_ack(o, true)?;
    u.hlt_after = rd(o, hlt).ok();
    match t {
        None => Err(Error::Transport(format!("--unhalt-stcu: SIU_HLTACK2 still showed the STCU2 halted after {HLTACK_READS} reads; SIU_HLT2 put back to {h:#010x}"))),
        Some(t) => Ok((t?, u)),
    }
}

/// `periph --hold` (G9401): one SIU_HLTn field set for the length of a read, as found before and after
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Held {
    /// SIU_HLTn as found
    pub hlt: u32,
    /// the field was already 1, so nothing was written
    pub already: bool,
    /// HLTACKn reads until its bit showed the halt, and until it cleared again after the release
    pub acked_after: Option<usize>,
    pub released_after: Option<usize>,
    /// SIU_HLTn and SIU_HLTACKn read after the release
    pub hlt_after: Option<u32>,
    pub ack_after: Option<u32>,
}

/// Set one SIU_HLTn field (`mask`) at `hlt` and wait on SIU_HLTACKn (the word after) for it, at most
/// [`HLTACK_READS`] reads. Nothing is written when it's already set
pub fn halt_set<J: Jtag>(o: &mut Once<J>, hlt: u32, mask: u32) -> Result<Held, Error> {
    let rd = |o: &mut Once<J>, a: u32| o.nexus_read_words(a, 1, Size::Word).map(|w| w[0]);
    let h = rd(o, hlt)?;
    let mut x = Held { hlt: h, already: h & mask != 0, ..Default::default() };
    if x.already {
        return Ok(x);
    }
    o.nexus_write_words(hlt, &[h | mask], Size::Word)?;
    for i in 1..=HLTACK_READS {
        if rd(o, hlt + HLTACK_AFTER_HLT)? & mask != 0 {
            x.acked_after = Some(i);
            break;
        }
    }
    Ok(x)
}

/// Undo [`halt_set`]: SIU_HLTn back to the value found, wait on the ack to clear, read both back
pub fn halt_release<J: Jtag>(o: &mut Once<J>, hlt: u32, mask: u32, x: &mut Held) -> Result<(), Error> {
    let rd = |o: &mut Once<J>, a: u32| o.nexus_read_words(a, 1, Size::Word).map(|w| w[0]);
    if x.already {
        return Ok(());
    }
    o.nexus_write_words(hlt, &[x.hlt], Size::Word)?;
    for i in 1..=HLTACK_READS {
        if rd(o, hlt + HLTACK_AFTER_HLT)? & mask == 0 {
            x.released_after = Some(i);
            break;
        }
    }
    x.hlt_after = rd(o, hlt).ok();
    x.ack_after = rd(o, hlt + HLTACK_AFTER_HLT).ok();
    Ok(())
}

/// The [[safety.status]] words, a line a block in the part file's order: `STCU2    ERR_STAT 0x... LBS 0x...`.
/// A gated block gets one line saying why it wasn't read
pub fn status_lines(r: &Raw, s: &Safety) -> Vec<String> {
    let mut l: Vec<(String, Vec<String>)> = vec![];
    for (w, v) in s.status.iter().zip(r.status.iter().chain(std::iter::repeat(&None))) {
        if let Some((g, gv)) = gated(r, s, &w.block) {
            if !l.iter().any(|(b, _)| *b == w.block) {
                let gv = gv.map(|v| format!("{v:#010x}")).unwrap_or_else(|| "not read".into());
                l.push((w.block.clone(), vec![format!("not read: {} {gv}, {}", g.name, g.why)]));
            }
            continue;
        }
        let flags = v.map(|v| status_flags(&w.block, &w.name, v)).unwrap_or_default();
        let x = format!("{} {}{}", w.name, v.map(|v| format!("{v:#010x}")).unwrap_or_else(|| "not read".into()), if flags.is_empty() { String::new() } else { format!(" ({})", flags.join(", ")) });
        match l.iter_mut().find(|(b, _)| *b == w.block) {
            Some((_, xs)) => xs.push(x),
            None => l.push((w.block.clone(), vec![x])),
        }
    }
    l.into_iter().map(|(b, xs)| format!("{b:<8} {}", xs.join("  "))).collect()
}

/// FCCU_STAT's PhysicErrorPin (bits 5:4), the EOUT pins as they are: in dual-rail mode (FCCU_CFG 0, the stock
/// image) they toggle in opposite phase while the FCCU is NORMAL, so a watch leaves them out (safety-watch.md W1)
pub const STAT_EOUT: u32 = 0x30;

/// `safety --watch`: each poll's words by name. FCCU_CTRL (the OP status) is left out, as every read moves it, and so
/// are FCCU_STAT's EOUT pin bits ([`STAT_EOUT`])
pub fn watched(r: &Raw) -> Vec<(String, Option<u32>)> {
    let mut v = vec![("SIU_LOCKSTEP".to_string(), r.lockstep), ("SIU_RSR".into(), r.rsr)];
    for i in 0..2 {
        v.push((format!("FCCU_NCF_S{i}"), r.ncf_s[i]));
    }
    v.push(("FCCU_STAT".into(), r.stat.map(|v| v & !STAT_EOUT)));
    v.push(("FCCU_IRQ_STAT".into(), r.irq_stat));
    v.push(("FCCU_N2AF".into(), r.n2af));
    for i in 0..2 {
        v.push((format!("FCCU_NCF_E{i}"), r.ncf_e[i]));
        v.push((format!("FCCU_NCF_TOE{i}"), r.ncf_toe[i]));
        v.push((format!("FCCU_IRQ_ALARM_EN{i}"), r.irq_alarm_en[i]));
        v.push((format!("FCCU_NMI_EN{i}"), r.nmi_en[i]));
    }
    for i in 0..3 {
        v.push((format!("FCCU_NCFS_CFG{i}"), r.ncfs_cfg[i]));
    }
    v.push(("FCCU_NCF_TO".into(), r.ncf_to));
    for i in 0..3 {
        v.push((format!("ERM_CR{i}"), r.erm_cr[i]));
        v.push((format!("ERM_SR{i}"), r.erm_sr[i]));
    }
    v.push(("PMC_ESR_TD".into(), r.pmc_esr_td));
    for (n, (c, i)) in r.cmu_csr.iter().zip(&r.cmu_isr).enumerate() {
        v.push((format!("CMU_{n}_CSR"), *c));
        v.push((format!("CMU_{n}_ISR"), *i));
    }
    v
}

/// What changed between two polls, a line each: the word, old --> new, and what that means where it's an NCF, the
/// FCCU state, a reset source or an ERM channel
pub fn changes(a: &Raw, b: &Raw, s: &Safety) -> Vec<String> {
    let h = |v: Option<u32>| v.map(|v| format!("{v:#010x}")).unwrap_or_else(|| "not read".into());
    let name = |n: u32| s.ncf.get(n as usize).cloned().unwrap_or_else(|| format!("NCF {n}"));
    let mut out = vec![];
    for ((k, x), (_, y)) in watched(a).into_iter().zip(watched(b)) {
        if x == y {
            continue;
        }
        let mut why = vec![];
        if let (Some(x), Some(y)) = (x, y) {
            let (up, down) = (y & !x, x & !y);
            if let Some(i) = k.strip_prefix("FCCU_NCF_S").and_then(|i| i.parse::<u32>().ok()) {
                for n in 0..32 {
                    if up >> n & 1 != 0 {
                        why.push(format!("NCF {} {} set", 32 * i + n, name(32 * i + n)));
                    }
                    if down >> n & 1 != 0 {
                        why.push(format!("NCF {} cleared", 32 * i + n));
                    }
                }
            } else if k == "FCCU_STAT" {
                why.push(format!("{} --> {}", fccu_state(x), fccu_state(y)));
            } else if k == "SIU_RSR" {
                let r: Vec<&str> = RSR_BITS.iter().filter(|(n, _)| y >> n & 1 != 0).map(|(_, w)| *w).collect();
                why.push(format!("last reset {}", if r.is_empty() { "-".to_string() } else { r.join(", ") }));
            } else if let Some(i) = k.strip_prefix("ERM_SR").and_then(|i| i.parse::<u32>().ok()) {
                for ch in 8 * i..8 * i + 8 {
                    let sh = 28 - 4 * (ch % 8);
                    for (bit, what) in [(3, "single-bit corrected"), (2, "non-correctable")] {
                        if up >> (sh + bit) & 1 != 0 {
                            let n = s.erm_names.get(ch as usize).cloned().unwrap_or_default();
                            why.push(format!("ERM channel {ch} ({n}) {what}"));
                        }
                    }
                }
            }
        }
        out.push(format!("{k} {} --> {}{}", h(x), h(y), if why.is_empty() { String::new() } else { format!(": {}", why.join(", ")) }));
    }
    for (i, w) in s.status.iter().enumerate() {
        let (x, y) = (a.status.get(i).copied().flatten(), b.status.get(i).copied().flatten());
        if x != y {
            let why = y.map(|y| status_why(&w.block, &w.name, x.unwrap_or(0), y)).unwrap_or_default();
            out.push(format!("{}_{} {} --> {}{}", w.block, w.name, h(x), h(y), if why.is_empty() { String::new() } else { format!(": {}", why.join(", ")) }));
        }
    }
    out
}

/// CMU_ISR's flags (RM §22.5.5)
const CMU_ISR_BITS: [(u32, &str); 4] = [(0, "OLRI (osc lost)"), (1, "FLLI (below low)"), (2, "FHHI (above high)"), (3, "FLCI (below ref)")];

/// G9538: whether a CMU event is known to have happened, by the FCCU: Some(true) with any CMU NCF (by the part file's
/// names) set, Some(false) with all read and clear, None when one wasn't read
pub fn cmu_event_known(r: &Raw, s: &Safety) -> Option<bool> {
    let ns: Vec<Option<bool>> = s.ncf.iter().enumerate().filter(|(_, n)| n.starts_with("CMU")).map(|(k, _)| ncf_set(r, k as u32)).collect();
    if ns.contains(&Some(true)) {
        Some(true)
    } else if ns.iter().all(|x| *x == Some(false)) {
        Some(false)
    } else {
        None
    }
}

/// NCF `n` in a poll's NCF_S words: None when that word wasn't read
pub fn ncf_set(r: &Raw, n: u32) -> Option<bool> {
    r.ncf_s.get((n / 32) as usize).copied().flatten().map(|v| v >> (n % 32) & 1 != 0)
}

/// `--until-ncf` (G8870): NCF `n` set in `b` and not in `a` (clear, or not read there)
pub fn ncf_rose(a: &Raw, b: &Raw, n: u32) -> bool {
    ncf_set(a, n) != Some(true) && ncf_set(b, n) == Some(true)
}

/// One `safety --timeline` sample (G8873): the FCCU's fault words between two reads of STM_CNT, so the sample sits
/// in [stm0, stm1] on the same count a probe stamps its own records with. STAT and XTMR only with `ops` (OP3, OP17
/// to FCCU_CTRL, which a probe driving the FCCU itself would collide with); NCF_S with OP10 first only then too
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tick {
    pub stm0: u32,
    pub stm1: u32,
    pub ncf_s: [u32; 2],
    pub einout: u32,
    pub irq_stat: u32,
    pub stat: Option<u32>,
    pub xtmr: Option<u32>,
    /// CMU_n ISR, with `cmu`
    pub cmu_isr: Vec<u32>,
}

impl Tick {
    /// The words a change is judged on (not the STM counts, nor XTMR, which counts by itself in ALARM)
    pub fn key(&self) -> (u32, u32, u32, u32, Option<u32>, &[u32]) {
        (self.ncf_s[0], self.ncf_s[1], self.einout, self.irq_stat, self.stat.map(|v| v & 0x3F), &self.cmu_isr)
    }
}

pub const EINOUT: u32 = 0xBC;
pub const XTMR: u32 = 0xE8;

/// Read one [`Tick`]; `stm_cnt` is STM_CNT's address. Without `ops` every word is one batch of scans (one round
/// trip); with them the OPs go between, each waited for
pub fn tick<J: Jtag>(o: &mut Once<J>, s: &Safety, stm_cnt: u32, ops: bool, cmu: bool) -> Result<Tick, Error> {
    let f = s.fccu;
    let cmus: Vec<u32> = if cmu { (0..s.cmus).map(|k| s.cmu + k * s.cmu_step + 0x10).collect() } else { vec![] };
    let mut t = Tick::default();
    if !ops {
        let mut a = vec![stm_cnt, f + fccu::NCF_S0, f + fccu::NCF_S0 + 4, f + EINOUT, f + fccu::IRQ_STAT];
        a.extend(&cmus);
        a.push(stm_cnt);
        let w = o.nexus_read_each(&a)?;
        let n = w.len();
        (t.stm0, t.ncf_s, t.einout, t.irq_stat, t.stm1) = (w[0], [w[1], w[2]], w[3], w[4], w[n - 1]);
        t.cmu_isr = w[5..n - 1].to_vec();
        return Ok(t);
    }
    let mut e = vec![];
    t.stm0 = o.nexus_read_each(&[stm_cnt])?[0];
    fccu_op(o, f, 10, &mut e);
    let w = o.nexus_read_each(&[f + fccu::NCF_S0, f + fccu::NCF_S0 + 4])?;
    t.ncf_s = [w[0], w[1]];
    fccu_op(o, f, 3, &mut e);
    t.stat = Some(o.nexus_read_each(&[f + fccu::STAT])?[0]);
    fccu_op(o, f, 17, &mut e);
    let mut a = vec![f + XTMR, f + EINOUT, f + fccu::IRQ_STAT];
    a.extend(&cmus);
    a.push(stm_cnt);
    let w = o.nexus_read_each(&a)?;
    if let Some(x) = e.first() {
        return Err(Error::Fault(x.clone()));
    }
    let n = w.len();
    (t.xtmr, t.einout, t.irq_stat, t.stm1) = (Some(w[0]), w[1], w[2], w[n - 1]);
    t.cmu_isr = w[3..n - 1].to_vec();
    Ok(t)
}

/// What moved from `a` to `b`, for a timeline line: NCFs that rose or fell by name, then the other words as hex
pub fn tick_changes(a: &Tick, b: &Tick, s: &Safety) -> Vec<String> {
    let name = |n: u32| s.ncf.get(n as usize).cloned().unwrap_or_else(|| format!("NCF {n}"));
    let mut l = vec![];
    for k in 0..2 {
        let (x, y) = (a.ncf_s[k], b.ncf_s[k]);
        for bit in 0..32 {
            let n = 32 * k as u32 + bit;
            match (x >> bit & 1, y >> bit & 1) {
                (0, 1) => l.push(format!("NCF {n} {} set", name(n))),
                (1, 0) => l.push(format!("NCF {n} {} clear", name(n))),
                _ => {}
            }
        }
    }
    if a.einout != b.einout {
        l.push(format!("EINOUT {:#x} -> {:#x}", a.einout, b.einout));
    }
    if a.irq_stat != b.irq_stat {
        l.push(format!("IRQ_STAT {:#x} -> {:#x}", a.irq_stat, b.irq_stat));
    }
    if let (Some(x), Some(y)) = (a.stat, b.stat) {
        if x & 0x3F != y & 0x3F {
            // STAT[5:4] is PhysicErrorPin (the EOUT pins as read): on the DEVB's stock image it flipped between 1 and 2
            // at 454 of 500 samples in NORMAL (TL35), so a STAT line isn't always a state change
            l.push(format!("STAT {} -> {} ({x:#x} -> {y:#x}, PhysicErrorPin {} -> {}), XTMR {}", fccu_state(x), fccu_state(y), x >> 4 & 3, y >> 4 & 3, b.xtmr.map(|v| v.to_string()).unwrap_or_default()));
        }
    }
    // with no CMU NCF set the ISR read may be wrong (RM §22.5.5, G9538): a change is shown, not taken as an event
    let known = (0..s.ncf.len()).filter(|k| s.ncf[*k].starts_with("CMU")).any(|k| b.ncf_s.get(k / 32).is_some_and(|w| w >> (k % 32) & 1 != 0));
    for (k, (x, y)) in a.cmu_isr.iter().zip(&b.cmu_isr).enumerate() {
        if x != y {
            l.push(format!("CMU_{k} ISR {x:#x} -> {y:#x}{}", if known { "" } else { " (no CMU NCF set: may not be real, RM §22.5.5)" }));
        }
    }
    l
}

/// FlexCAN ERRSR and the eTPU's MESR: the flags (bit, name, meaning), from the pinned SVD (G8870)
const ERRSR_BITS: &[(u32, &str)] = &[
    (19, "HANCEIF (host access, non-correctable)"),
    (18, "FANCEIF (FlexCAN access, non-correctable)"),
    (16, "CEIF (correctable)"),
    (3, "HANCEIOF (overrun)"),
    (2, "FANCEIOF (overrun)"),
    (0, "CEIOF (overrun)"),
];
const MESR_BITS: &[(u32, &str)] = &[
    (31, "DCERR (data, corrected)"),
    (24, "DCOVR (data corrected, overrun)"),
    (23, "CCERR (code, corrected)"),
    (16, "CCOVR (code corrected, overrun)"),
    (15, "DNCERR (data, non-correctable)"),
    (8, "DNCOVR (data non-correctable, overrun)"),
    (7, "CNCERR (code, non-correctable)"),
    (0, "CNCOVR (code non-correctable, overrun)"),
];

/// What a change in one of the ECC report words means: the flags that came up or went (named both ways, as NCF lines
/// are: P286's w1c of MESR was bare hex, G9402), or where a FlexCAN error report points
pub fn status_why(block: &str, name: &str, x: u32, y: u32) -> Vec<String> {
    let up = |bits: &[(u32, &str)]| {
        let set = bits.iter().filter(|(n, _)| (y & !x) >> n & 1 != 0).map(|(_, w)| format!("{w} set"));
        let gone = bits.iter().filter(|(n, _)| (x & !y) >> n & 1 != 0).map(|(_, w)| format!("{} cleared", w.split(' ').next().unwrap_or(w)));
        set.chain(gone).collect::<Vec<_>>()
    };
    if block == "STCU2" && name == "ERR_STAT" {
        return up(STCU_ERR_BITS);
    }
    match (block.starts_with("FLEXCAN_"), block.starts_with("ETPU_"), name) {
        (true, _, "ERRSR") => up(ERRSR_BITS),
        (true, _, "RERRAR") => vec![format!(
            "a {} error at RAM offset {:#06x}, read by {}",
            if y >> 24 & 1 != 0 { "non-correctable" } else { "correctable" },
            y & 0x3FFF,
            // SAID[2] (bit 18): 1 the host (CPU), 0 FlexCAN itself; the SVD's text for SAID[1:0] is cut short
            format!("{} (SAID {})", if y >> 18 & 1 != 0 { "the host" } else { "FlexCAN itself" }, y >> 16 & 7)
        )],
        (_, true, "MESR") => up(MESR_BITS),
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// G8873: a timeline line names the NCFs that rose and fell and the other words that moved; the STM counts and
    /// XTMR alone don't make a change
    #[test]
    fn a_timeline_change_names_what_moved() {
        let s = safety();
        let a = Tick { stm0: 10, stm1: 20, ncf_s: [0, 0xC00], stat: Some(0), xtmr: Some(0), cmu_isr: vec![0, 0], ..Default::default() };
        let b = Tick { stm0: 30, stm1: 40, xtmr: Some(7), ..a.clone() };
        assert_eq!(a.key(), b.key());
        assert!(tick_changes(&a, &b, &s).is_empty());
        let c = Tick { ncf_s: [1 << 5, 0x800], einout: 2, stat: Some(2), cmu_isr: vec![0, 4], ..b.clone() };
        let l = tick_changes(&b, &c, &s);
        assert!(l[0].starts_with("NCF 5 ") && l[0].ends_with(" set"), "{l:?}");
        assert!(l[1].starts_with("NCF 42 LOCKSTEP_MODE clear"), "{l:?}");
        assert!(l.contains(&"EINOUT 0x0 -> 0x2".to_string()), "{l:?}");
        assert!(l.iter().any(|x| x.starts_with("STAT NORMAL -> ALARM")), "{l:?}");
        assert!(l.contains(&"CMU_1 ISR 0x0 -> 0x4 (no CMU NCF set: may not be real, RM §22.5.5)".to_string()), "{l:?}");
        // with CMU_0_OSC (NCF 25) set the change stands as it is
        let d = Tick { ncf_s: [1 << 5 | 1 << 25, 0x800], cmu_isr: vec![0, 6], ..c.clone() };
        assert!(tick_changes(&c, &d, &s).contains(&"CMU_1 ISR 0x4 -> 0x6".to_string()));
    }

    /// G9563: `--armed` reads the FCCU without a single write (its words before and after the same, CTRL never
    /// written), and finds the fake's armed NCFs
    #[test]
    fn armed_reads_write_nothing() {
        use crate::dap::Dap;
        use crate::fake_e200::FakeE200;
        let mut f = FakeE200::new_z7();
        f.fccu.insert(0xC3F8_0098, 0x400);
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        let before = o.j.transport.fccu.clone();
        let a = read_armed(&mut o, &safety()).unwrap();
        assert_eq!(o.j.transport.fccu, before, "no FCCU word written");
        assert!(!o.j.transport.fccu.contains_key(&0xC3F8_0000), "CTRL never written");
        assert!(a.r.errors.is_empty(), "{:?}", a.r.errors);
        let (l, _) = armed_report(&a, &safety());
        assert!(l.iter().any(|x| x.starts_with("  NCF 42 LOCKSTEP_MODE")), "{l:?}");
    }

    /// G9563: the decoded fields: Bistable with EOUT on and an NCF not signalled, software recovery from NCF_CFG,
    /// CMU_0's window from HFREF/LFREF (IRC 16 MHz: (REF / 16) x 4 MHz) and the XOSC monitor from RSR, injection
    #[test]
    fn armed_report_decodes_the_config() {
        let s = safety();
        let n = s.cmus as usize;
        let mut a = Armed { cfg: Some(1 << 24 | 2 << 6), ncf_cfg: [Some(1 << 6), Some(0)], eout_sig_en: [Some(1 << 12), Some(0)], cmu_hf: vec![Some(0xFFF); n], cmu_lf: vec![Some(0); n], ecceir: Some(0x81), ..Default::default() };
        a.r = Raw { ncf_e: [Some(1 << 6 | 1 << 12), Some(0)], ncf_toe: [Some(0), Some(0)], rsr: Some(0x80), lockstep: Some(1), cmu_csr: vec![Some(0); n], ..Default::default() };
        a.r.cmu_csr[0] = Some(1);
        a.cmu_hf[0] = Some(0x500);
        a.cmu_lf[0] = Some(0x100);
        let (l, j) = armed_report(&a, &s);
        assert!(l[1].contains("EOUT active, driven by the FSM; mode Bistable"), "{l:?}");
        assert!(l.iter().any(|x| x.starts_with("  NCF  6 STCU_UF") && x.ends_with("software-recovered, EOUT not signalled (Bistable, EOUT_SIG_EN 0)")), "{l:?}");
        assert!(l.iter().any(|x| x.starts_with("  NCF 12 WDRS_DBRC0") && x.ends_with("hardware-recovered, EOUT signalled")), "{l:?}");
        assert!(l.iter().any(|x| x.starts_with("CMU_0 (PLL0, XOSC, IRC): CLKMN1 monitor on, window 64.0-320.0 MHz") && x.ends_with("XOSC monitor on (SIU_RSR XOSC 1: automatic, RM §19.13.2.1)")), "{l:?}");
        assert!(l.iter().any(|x| x == "SIU_ECCEIR 0x00000081: ECC error injection set up (CHKINVM 0x1, INVC 1)"), "{l:?}");
        assert_eq!(j["ncfs_enabled"].as_array().unwrap().len(), 2);
        assert_eq!(j["cmu"][0]["high_mhz"], 320.0);
    }

    /// G9538: CMU_ISR flags with no CMU NCF set are shown with RM §22.5.5's caveat and not as events; with one set
    /// (NCF 25, CMU_0_OSC) they are events
    #[test]
    fn cmu_isr_flags_are_events_only_with_a_cmu_ncf() {
        let s = safety();
        let n = s.cmus as usize;
        let mut isr = vec![Some(0); n];
        isr[3] = Some(0x4);
        let r = Raw { cmu_csr: vec![Some(0); n], cmu_isr: isr, ..stock() };
        assert_eq!(cmu_event_known(&r, &s), Some(false));
        let (l, j) = report_with(&r, &s, None);
        assert!(l.iter().any(|x| x == "CMU_3: off, ISR flags FHHI (above high) (not counted as events: §22.5.5)"), "{l:?}");
        assert!(l.iter().any(|x| x.contains("§22.5.5: CMU_ISR read before a CMU event")), "{l:?}");
        let c3 = &j["cmu"][3];
        assert_eq!(c3["isr_flags"][0], "FHHI (above high)");
        assert!(c3["events"].as_array().unwrap().is_empty(), "{c3}");
        let r = Raw { ncf_s: [Some(0x200 | 1 << 25), Some(0xC00)], ..r };
        assert_eq!(cmu_event_known(&r, &s), Some(true));
        let (l, j) = report_with(&r, &s, None);
        assert!(l.iter().any(|x| x == "CMU_3: off, FHHI (above high)"), "{l:?}");
        assert_eq!(j["cmu"][3]["events"][0], "FHHI (above high)");
    }

    /// --until-ncf's edge: clear (or unread) to set, in either NCF_S word; set to set and set to clear don't count
    #[test]
    fn an_ncf_rises_only_from_clear() {
        let r = |s0: Option<u32>, s1: Option<u32>| Raw { ncf_s: [s0, s1], ..stock() };
        assert!(ncf_rose(&r(Some(0), Some(0)), &r(Some(1 << 5), Some(0)), 5));
        assert!(ncf_rose(&r(Some(0), None), &r(Some(0), Some(0x400)), 42));
        assert!(!ncf_rose(&r(Some(0), Some(0x400)), &r(Some(0), Some(0x400)), 42));
        assert!(!ncf_rose(&r(Some(0), Some(0x400)), &r(Some(0), Some(0)), 42));
        assert!(!ncf_rose(&r(Some(0), Some(0)), &r(Some(1 << 6), Some(0)), 5));
    }

    /// G8870: the ECC report words say what came up, and a FlexCAN report where it points and who read it
    #[test]
    fn ecc_report_changes_are_named() {
        assert_eq!(status_why("FLEXCAN_A", "ERRSR", 0, 0x0001_0000), vec!["CEIF (correctable) set"]);
        assert_eq!(status_why("FLEXCAN_B", "ERRSR", 0x0001_0000, 0x0009_0000), vec!["HANCEIF (host access, non-correctable) set"]);
        assert_eq!(status_why("FLEXCAN_C", "RERRAR", 0, 0x0104_0123), vec!["a non-correctable error at RAM offset 0x0123, read by the host (SAID 4)"]);
        assert_eq!(status_why("FLEXCAN_C", "RERRAR", 0, 0x0000_0080), vec!["a correctable error at RAM offset 0x0080, read by FlexCAN itself (SAID 0)"]);
        assert_eq!(status_why("ETPU_C", "MESR", 0, 0x8000_8000), vec!["DCERR (data, corrected) set", "DNCERR (data, non-correctable) set"]);
        // P286's w1c lines: a flag going is named too, and one coming up as another goes says both
        assert_eq!(status_why("ETPU_AB", "MESR", 0x8000_0000, 0), vec!["DCERR cleared"]);
        assert_eq!(status_why("ETPU_AB", "MESR", 0x8000_0000, 0x0000_8000), vec!["DNCERR (data, non-correctable) set", "DCERR cleared"]);
        assert!(status_why("FLEXCAN_A", "MECR", 0, 1).is_empty());
        // STCU2 ERR_STAT's flags are named since G9211
        assert_eq!(status_why("STCU2", "ERR_STAT", 0, 0x108), vec!["WDTO (off-line watchdog time-out: LBIST/MBIST not done in time) set", "RFSF (a recoverable fault) set"]);
        assert!(status_why("STCU2", "LBS", 0, 1).is_empty());
    }

    /// G9407: stock's SIU_RSR (0x40008080) and SSCM word (0x0E700020), as SC43/SV45 read them
    #[test]
    fn reset_config_and_sscm_status() {
        assert_eq!(rsr_sources(0x4000_8080), vec!["ERS (external pin)"]);
        assert_eq!(rsr_config(0x4000_8080), vec![("XOSC", 1), ("WKPCFG", 1), ("XOSCHIGH", 0), ("ABR", 0), ("BOOTCFG", 0)]);
        assert_eq!(rsr_config(0x0000_001E), vec![("XOSC", 0), ("WKPCFG", 0), ("XOSCHIGH", 1), ("ABR", 1), ("BOOTCFG", 3)]);
        assert_eq!(rsr_sources(0x0040_0001), vec!["CPURS (both cores at once)", "RGF (reset glitch)"]);
        assert_eq!(status_flags("SSCM", "STATUS", 0x0E70_0020), vec!["NXEN (Core0 Nexus on)"]);
        assert_eq!(status_flags("SSCM", "STATUS", 0x7800_0000), vec!["CER (configuration error)", "MER (memory configuration error)", "NXEN1 (Core1 Nexus on)", "NXEN (Core0 Nexus on)"]);
    }

    /// The part file's new blocks: each word has a gate, and a set gate keeps its block unread (stock halts all six)
    #[test]
    fn the_ecc_blocks_are_gated() {
        let s = &safety();
        for b in ["FLEXCAN_A", "FLEXCAN_B", "FLEXCAN_C", "FLEXCAN_D", "ETPU_AB", "ETPU_C"] {
            assert!(s.status_gates.iter().any(|g| g.block == b && g.name == "SIU_HLT1"), "{b}");
            assert!(s.status.iter().any(|w| w.block == b), "{b}");
        }
        let r = Raw {
            gates: s.status_gates.iter().map(|g| Some(if g.name == "SIU_HLT1" { 0x0C00_F000 } else { 0 })).collect(),
            status: vec![Some(0); s.status.len()],
            ..stock()
        };
        let t = status_lines(&r, s).join("
");
        assert!(t.contains("FLEXCAN_A not read: SIU_HLT1 0x0c00f000"), "{t}");
        assert!(t.contains("ETPU_C   not read: SIU_HLT1 0x0c00f000"), "{t}");
    }

    /// `inject` on the fake z7: the alarm run writes only what the owner's lift allows (TRANS_LOCK 0xBC alone, never
    /// PERMNT_LOCK, NMI_EN or EOUT_SIG_EN), never a reset reaction, and leaves the configuration as found
    #[test]
    fn inject_touches_only_what_it_may() {
        use crate::dap::Dap;
        use crate::fake_e200::FakeE200;
        const F: u32 = 0xC3F8_0000;
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        let mut o = Once::attach(d, true).unwrap();
        let before = o.j.transport.fccu.clone();
        let r = inject::run(&mut o, F, 17, inject::Reaction::Alarm).unwrap().unwrap();
        assert_eq!(r.stat.map(|v| v & 7), Some(2), "{r:?}");
        assert_eq!(r.during.unwrap().ncfs_cfg & (3 << 2), 0, "NCF 17's field (CFG1 bits 3:2) 00, no reset reaction");
        assert_eq!(r.after, r.before);
        let after = &o.j.transport.fccu;
        assert_eq!(after.get(&(F + 0xF0)), Some(&0xBC));
        for k in [0xF4, 0x10C, 0x110, 0x11C, 0x120] {
            assert_eq!(after.get(&(F + k)), before.get(&(F + k)), "{k:#x} written");
        }
        // NCF 6 has a reset reaction at reset: with no reaction it's disabled for the run, not given one
        let r = inject::run(&mut o, F, 6, inject::Reaction::None).unwrap().unwrap();
        assert_eq!(r.during.unwrap().ncf_e & (1 << 6), 0);
        assert_eq!((r.after, r.polls_to_normal), (r.before, Some(1)));
        // refusals write nothing
        let snap = o.j.transport.fccu.clone();
        assert!(inject::run(&mut o, F, 42, inject::Reaction::None).unwrap().is_err(), "42 is set on the fake");
        assert!(inject::run(&mut o, F, 29, inject::Reaction::Alarm).unwrap().is_err());
        let changed: Vec<_> = o.j.transport.fccu.iter().filter(|(k, v)| snap.get(k) != Some(v) && ![F, F + 0xC0].contains(k)).collect();
        assert!(changed.is_empty(), "{changed:x?}");
    }

    #[test]
    fn watch_says_what_moved() {
        let s = safety();
        let mut a = Raw { ncf_s: [Some(0), Some(0x800)], stat: Some(0), rsr: Some(0x8000_0000), erm_sr: [Some(0), Some(0), Some(0)], ..Default::default() };
        assert!(changes(&a, &a.clone(), &s).is_empty());
        // the EOUT pins toggling in NORMAL (dual-rail) aren't a change
        let (mut x, mut y) = (a.clone(), a.clone());
        x.stat = Some(0x10);
        y.stat = Some(0x20);
        assert!(changes(&x, &y, &s).is_empty(), "{:?}", changes(&x, &y, &s));
        let mut b = a.clone();
        b.ncf_s = [Some(1 << 12), Some(0xC00)];
        b.stat = Some(3);
        b.rsr = Some(0x0008_8080);
        let c = changes(&a, &b, &s);
        assert_eq!(c.len(), 4, "{c:?}");
        assert!(c[0].starts_with("SIU_RSR 0x80000000 --> 0x00088080: last reset FCCURS"), "{}", c[0]);
        assert!(c[1].starts_with("FCCU_NCF_S0 0x00000000 --> 0x00001000: NCF 12 "), "{}", c[1]);
        assert!(c[2].starts_with("FCCU_NCF_S1 0x00000800 --> 0x00000c00: NCF 42 "), "{}", c[2]);
        assert_eq!(c[3], "FCCU_STAT 0x00000000 --> 0x00000003: NORMAL --> FAULT");
        // a cleared NCF, an ERM flag and a word that stopped reading
        a = b.clone();
        b.ncf_s[0] = Some(0);
        b.erm_sr[0] = Some(1 << 31);
        b.stat = None;
        let c = changes(&a, &b, &s);
        assert_eq!(c[0], "FCCU_NCF_S0 0x00001000 --> 0x00000000: NCF 12 cleared");
        assert_eq!(c[1], "FCCU_STAT 0x00000003 --> not read");
        assert!(c[2].starts_with("ERM_SR0 0x00000000 --> 0x80000000: ERM channel 0 ("), "{}", c[2]);
        assert!(c[2].ends_with("single-bit corrected"), "{}", c[2]);
    }

    fn safety() -> Safety {
        let p = crate::parts::active();
        p.get("mpc5777c").unwrap().file.safety.clone().unwrap()
    }

    fn stock() -> Raw {
        Raw {
            lockstep: Some(1),
            rsr: Some(0x4000_8080),
            ctrl_op10: Some(0xCA),
            ctrl_op3: Some(0xC3),
            ncf_s: [Some(0x200), Some(0xC00)],
            stat: Some(0x10),
            irq_stat: Some(0),
            ncf_e: [Some(0), Some(0)],
            ncf_toe: [Some(0), Some(0)],
            ncfs_cfg: [Some(0), Some(0), Some(0)],
            irq_alarm_en: [Some(0), Some(0)],
            nmi_en: [Some(0), Some(0)],
            erm_cr: [Some(0), Some(0), Some(0)],
            erm_sr: [Some(0), Some(0), Some(0)],
            pmc_esr_td: Some(0),
            cmu_csr: vec![Some(0); 9],
            cmu_isr: vec![Some(0); 9],
            ..Default::default()
        }
    }

    #[test]
    fn the_panel() {
        let s = safety();
        let mut r = stock();
        r.stat = Some(0x31);
        r.ncf_s = [Some(1 << 9), Some(0)];
        // SWT_A off and counting down, SWT_B on
        let a0 = Swt { cr: Some(0xFF00_010A), to: Some(0x3_0D40), co: Some(10_000) };
        let a1 = Swt { co: Some(9_000), ..a0 };
        let b = Swt { cr: Some(0xFF00_010B), to: Some(0x3_0D40), co: Some(0) };
        let l = panel(&r, &[a1, b], Some(&[a0, b]), 0.5, &s);
        assert!(l[0].contains("EOUT pins 11"), "{}", l[0]);
        assert!(l[1].contains("9 SPURIOUS_DEBUG_SSCM_ACTIVATION"), "{}", l[1]);
        assert!(l[2].contains("no channel flagged"), "{}", l[2]);
        assert!(l[3].starts_with("SWT_A    off") && l[3].contains("CO 0x00002328 (2000 a second)"), "{}", l[3]);
        assert!(l[4].starts_with("SWT_B    on") && l[4].contains("reads 0 while it's on"), "{}", l[4]);
        // a word not read says so rather than 0
        let l = panel(&Raw::default(), &[Swt::default(), Swt::default()], None, 0.0, &s);
        assert!(l[0].contains("not read") && l[3].contains("?"), "{l:?}");
    }

    #[test]
    fn the_stock_state() {
        let s = safety();
        assert_eq!(s.ncf.len(), 47);
        assert_eq!(s.ncf[9], "SPURIOUS_DEBUG_SSCM_ACTIVATION");
        assert_eq!(s.ncf[42], "LOCKSTEP_MODE");
        assert_eq!(s.erm_names[1], "PRAMC_1");
        let (l, v) = report(&stock(), &s);
        let t = l.join("\n");
        assert!(t.contains("lockstep: on"), "{t}");
        assert!(t.contains("ERS (external pin)"), "{t}");
        assert!(t.contains("FCCU: NORMAL"), "{t}");
        assert!(t.contains("NCF  9 SPURIOUS_DEBUG_SSCM_ACTIVATION"), "{t}");
        assert!(t.contains("NCF 42 LOCKSTEP_MODE") && t.contains("NCF 43 ERROR_IN"), "{t}");
        assert!(t.contains("none (not enabled)"), "{t}");
        assert!(t.contains("ERM: no channel flagged"), "{t}");
        assert_eq!(v["fccu"]["set"].as_array().unwrap().len(), 3);
        // G8777: the NCFs Dory itself sets say so; 43 (the board's EIN) doesn't
        assert!(t.contains("Dory sets this: a rise of JCOMP"), "{t}");
        assert!(v["fccu"]["set"][0]["dory_sets"].as_str().is_some_and(|x| x.contains("G7399")), "{v}");
        assert!(v["fccu"]["set"][2]["dory_sets"].is_null(), "{v}");
        let mut r = stock();
        r.ncf_s = [Some(0), Some(0x800)];
        let t = report(&r, &s).0.join("
");
        assert!(!t.contains("Dory sets this"), "{t}");
    }

    #[test]
    fn a_halted_block_is_skipped_with_its_gate_and_an_unhalted_one_is_read() {
        let s = safety();
        let g = s.status_gates.iter().position(|g| g.block == "STCU2").unwrap();
        let n = s.status.iter().filter(|w| w.block == "STCU2").count();
        assert!(n > 0);
        let mut r = stock();
        r.gates = vec![None; s.status_gates.len()];
        r.status = s.status.iter().map(|w| (w.block == "STCU2").then_some(0x108)).collect();
        // halted: one line, the gate's word, no STCU2 values (even if some were read)
        r.gates[g] = Some(0x8000_E333);
        let t = status_lines(&r, &s).join("
");
        assert!(t.contains("STCU2    not read: SIU_HLT2 0x8000e333"), "{t}");
        assert!(!t.contains("ERR_STAT"), "{t}");
        // the gate unread counts as halted
        r.gates[g] = None;
        assert!(status_lines(&r, &s).join("
").contains("STCU2    not read: SIU_HLT2 not read"));
        // control: the bit clear, the words show
        r.gates[g] = Some(0x8000_C333);
        let t = status_lines(&r, &s).join("
");
        assert!(t.contains("ERR_STAT 0x00000108") && !t.contains("STCU2    not read"), "{t}");
        let v = report(&r, &s).1;
        assert_eq!(v["status_gates"][g]["gated"], false);
    }

    #[test]
    fn s6_armed_and_an_erm_hit() {
        let s = safety();
        let mut r = stock();
        // C's S6: NCF 42 enabled with its time-out and the alarm interrupt, NCF_TO 4000; FCCU in ALARM
        r.ncf_e[1] = Some(0x400);
        r.ncf_toe[1] = Some(0x400);
        r.irq_alarm_en[1] = Some(0x400);
        r.stat = Some(0x12);
        r.irq_stat = Some(2);
        r.ncf_to = Some(4000);
        // P77: PRAMC_1 single-bit, channel 1: SBC1 is bit 27
        r.erm_sr[0] = Some(1 << 27);
        r.erm_ear = vec![(1, Some(0x4007_F008), Some(0))];
        let (l, v) = report(&r, &s);
        let t = l.join("\n");
        assert!(t.contains("FCCU: ALARM"), "{t}");
        assert!(t.contains("NCF 42 LOCKSTEP_MODE") && t.contains("ALARM, then FAULT after NCF_TO, the alarm interrupt"), "{t}");
        assert!(t.contains("ERM channel 1 (PRAMC_1): single-bit corrected, EAR 0x4007f008"), "{t}");
        assert_eq!(v["fccu"]["enabled"][0]["ncf"], 42);
        assert_eq!(erm_flags(&r.erm_sr, 1), (true, false));
        assert_eq!(erm_flags(&r.erm_sr, 0), (false, false));
    }
}

/// `e200 safety inject`: one NCF faked through FCCU_NCFF (RM §62.10.18), its reaction for the run set in CONFIG
/// and put back after. Under the owner's lift of 2026-12-06 ("no lock bits"): CONFIG in and out, NCF_E, NCF_TOE,
/// IRQ_ALARM_EN, the channel's NCFS_CFG field and NCF_TO only, for that one NCF. TRANS_LOCK is only ever written
/// with 0xBC (the unlock key CONFIG needs; it resets locked, so it's left unlocked until the next reset), never a
/// lock value; PERMNT_LOCK, NMI_EN and EOUT_SIG_EN are never written, and no reset reaction is ever set.
pub mod inject {
    use super::fccu;
    use crate::dap::Error;
    use crate::e200::{Jtag, Once};
    use crate::e200_nexus::Acc;

    pub const CTRLK: u32 = 0x04;
    pub const NCFK: u32 = 0x90;
    pub const NCFF: u32 = 0xDC;
    pub const TRANS_LOCK: u32 = 0xF0;
    pub const EOUT_SIG_EN0: u32 = 0x11C;
    pub const CFG: u32 = 0x08;
    /// the freeze registers: the source of the last Normal-to-Alarm, Alarm-to-Fault and Normal-to-Fault move
    pub const N2AF: u32 = 0xC4;
    pub const A2FF: u32 = 0xC8;
    pub const N2FF: u32 = 0xCC;
    pub const XTMR: u32 = 0xE8;
    pub const KEY_OP1: u32 = 0x9137_56AF;
    pub const KEY_OP2: u32 = 0x825A_132B;
    pub const KEY_NCF: u32 = 0xAB34_98FE;
    pub const UNLOCK: u32 = 0xBC;
    /// below FOSU_COUNT (8000 IRC cycles on this chip, RM §62.1.2), as §62.10.10 asks: about 0.49 ms
    pub const ALARM_TO: u32 = 7900;
    /// the channels that exist (RM §62.1: 46 NCFs, 0-46 less 44)
    pub fn exists(n: u32) -> bool {
        n <= 46 && n != 44
    }
    /// channels a single w1c doesn't clear (P47/P274: 9 Dory's own JTAG sets again, 29 never latches and needs a flash
    /// read between two clears, 42/43 come straight back on the DEVB): an alarm on them would time out into FAULT
    pub const NO_CLEAR: [u32; 4] = [9, 29, 42, 43];

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Reaction {
        /// NCF_E, NCF_TOE and IRQ_ALARM_EN: the ALARM state with its interrupt (the FOSU needs the interrupt, or it
        /// resets the part after FOSU_COUNT), NCFS_CFG 00, NCF_TO below FOSU_COUNT
        Alarm,
        /// NCF_E off for the run: the fault only sets its status bit
        None,
    }

    /// The registers the run touches, as found and as put back
    #[derive(Clone, Copy, Debug, PartialEq, Default)]
    pub struct Cfg {
        pub ncf_e: u32,
        pub ncf_toe: u32,
        pub irq_alarm_en: u32,
        pub ncfs_cfg: u32,
        pub ncf_to: u32,
    }

    #[derive(Debug, Default)]
    pub struct Report {
        pub before: Cfg,
        pub during: Option<Cfg>,
        pub after: Cfg,
        /// STAT, IRQ_STAT and the NCF's NCF_S bank right after the fake (None: not valid in the batch)
        pub stat: Option<u32>,
        pub irq_stat: Option<u32>,
        pub ncf_s: Option<u32>,
        /// The same NCF_S bank read with no OP10 before it: right after the fake, and right after the clear (G8875,
        /// H's question whether the raw read lags)
        pub ncf_s_raw: Option<u32>,
        pub ncf_s_raw_cleared: Option<u32>,
        /// NCF_S bank and STAT after the clear, and how many STAT reads it took to be Normal (None: it wasn't)
        pub ncf_s_after: u32,
        pub stat_after: u32,
        pub polls_to_normal: Option<u32>,
        /// CTRL after the CONFIG round trips (OPS 3, successful: bits 7:6)
        pub ctrl_in: Option<u32>,
        pub ctrl_out: Option<u32>,
        pub irq_stat_after: u32,
        /// CTRL right after OP1 and after OP2 in each CONFIG batch, and STAT (OP3) after it: CONFIG in and out
        pub cfg_in: Option<Trip>,
        pub cfg_out: Option<Trip>,
        /// in the fake's batch: CTRL after OP3 (is STAT fresh), then N2AF, A2FF, N2FF and XTMR
        pub fake_ctrl: Option<u32>,
        pub n2af: Option<u32>,
        pub a2ff: Option<u32>,
        pub n2ff: Option<u32>,
        pub xtmr: Option<u32>,
        /// FCCU_CFG and IRQ_STAT before anything and at the end (a CONFIG timeout sets CFG 0x8 and CFG_TO_STAT)
        pub fccu_cfg_before: u32,
        pub fccu_cfg_after: u32,
        pub irq_stat_before: u32,
        pub irq_stat_end: u32,
        /// the fake's batch, start to end
        pub fake_us: u32,
        /// CFG_TO_STAT came up in this run (a CONFIG window ran out) and was written 1 to clear it
        pub cfg_to_cleared: bool,
    }

    /// CFG_TO_STAT set by this run (not before it): cleared (w1c), as the run found it
    fn clear_cfg_to<J: Jtag>(o: &mut Once<J>, f: u32, rep: &Report) -> Result<bool, Error> {
        if rep.irq_stat_end & 1 != 0 && rep.irq_stat_before & 1 == 0 {
            o.nexus_seq(&[Acc::W(f + fccu::IRQ_STAT, 1)])?;
            return Ok(true);
        }
        Ok(false)
    }

    /// One CONFIG round trip
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Trip {
        /// CTRL after OP2 (OPS 7:6: 1 in progress, 2 aborted, 3 successful)
        pub ctrl: Option<u32>,
        /// STAT (OP3) after: Normal is 0 (0xffffffff: not read)
        pub stat: u32,
        /// IRQ_STAT after: CFG_TO_STAT (bit 0) set means the CONFIG window ran out first
        pub irq_stat: u32,
        /// the words written, TRANS_LOCK to OP2, and how long they took
        pub writes: u32,
        pub us: u32,
    }

    fn rd<J: Jtag>(o: &mut Once<J>, a: u32) -> Result<u32, Error> {
        Ok(o.nexus_read_words(a, 1, crate::e200_nexus::Size::Word)?[0])
    }

    /// What `n`'s registers are, by address and bit
    struct Ch {
        bank: u32,
        bit: u32,
        cfg_reg: u32,
        field: u32,
    }

    fn ch(n: u32) -> Ch {
        Ch { bank: 4 * (n / 32), bit: 1 << (n % 32), cfg_reg: fccu::NCFS_CFG0 + 4 * (n / 16), field: 3 << (2 * (n % 16)) }
    }

    fn read_cfg<J: Jtag>(o: &mut Once<J>, f: u32, c: &Ch) -> Result<Cfg, Error> {
        Ok(Cfg { ncf_e: rd(o, f + fccu::NCF_E0 + c.bank)?, ncf_toe: rd(o, f + fccu::NCF_TOE0 + c.bank)?, irq_alarm_en: rd(o, f + fccu::IRQ_ALARM_EN0 + c.bank)?, ncfs_cfg: rd(o, f + c.cfg_reg)?, ncf_to: rd(o, f + fccu::NCF_TO)? })
    }

    /// CONFIG, the registers that change written, Normal again. CFG_TO is 4 ms at its reset 6 and a Nexus access
    /// costs Dory ~0.4-0.6 ms (2026-12-07 on the DEVB: a 13-access batch 7.8 ms), so OP1 to OP2 is written as
    /// unchecked words, the changed registers only (six scans a word); a CONFIG left open times out and puts every
    /// register to its reset value, so the caller reads back. Then STAT (OP3) and IRQ_STAT (CFG_TO_STAT) are read
    fn config<J: Jtag>(o: &mut Once<J>, f: u32, c: &Ch, ctrl: u32, from: &Cfg, v: &Cfg) -> Result<Trip, Error> {
        let keep = ctrl & 0xE000_0200;
        let mut w = vec![(f + TRANS_LOCK, UNLOCK), (f + CTRLK, KEY_OP1), (f + fccu::CTRL, keep | 1)];
        for (reg, a, b) in [(fccu::NCF_E0 + c.bank, from.ncf_e, v.ncf_e), (fccu::NCF_TOE0 + c.bank, from.ncf_toe, v.ncf_toe), (fccu::IRQ_ALARM_EN0 + c.bank, from.irq_alarm_en, v.irq_alarm_en), (c.cfg_reg, from.ncfs_cfg, v.ncfs_cfg), (fccu::NCF_TO, from.ncf_to, v.ncf_to)] {
            if a != b {
                w.push((f + reg, b));
            }
        }
        w.push((f + CTRLK, KEY_OP2));
        w.push((f + fccu::CTRL, keep | 2));
        let t0 = crate::clock::Instant::now();
        o.nexus_writes_unchecked(&w)?;
        let us = t0.elapsed().as_micros() as u32;
        let r = o.nexus_seq(&[Acc::R(f + fccu::CTRL), Acc::W(f + fccu::CTRL, keep | 3), Acc::R(f + fccu::STAT), Acc::R(f + fccu::IRQ_STAT)])?;
        Ok(Trip { ctrl: r[0], stat: r[2].unwrap_or(0xFFFF_FFFF), irq_stat: r[3].unwrap_or(0), writes: w.len() as u32, us })
    }

    /// STAT through OP3
    fn stat<J: Jtag>(o: &mut Once<J>, f: u32, keep: u32) -> Result<u32, Error> {
        let r = o.nexus_seq(&[Acc::W(f + fccu::CTRL, keep | 3), Acc::R(f + fccu::STAT)])?;
        match r[1] {
            Some(v) => Ok(v),
            None => rd(o, f + fccu::STAT),
        }
    }

    /// The checks before anything is written: a refusal says why. `found` is (STAT, NCF_S bank, NMI_EN bank,
    /// EOUT_SIG_EN bank)
    pub fn refuse(n: u32, r: Reaction, stat: u32, ncf_s: u32, nmi: u32, eout: u32) -> Option<String> {
        let b = 1 << (n % 32);
        if !exists(n) {
            return Some(format!("NCF {n}: no such channel (0-46, not 44)"));
        }
        if stat & 7 != 0 {
            return Some(format!("the FCCU isn't in Normal (STAT {stat:#x}): nothing written"));
        }
        if ncf_s & b != 0 {
            return Some(format!("NCF {n} is set already: clear it first (`e200 safety --clear-ncf {n}`)"));
        }
        if nmi & b != 0 || eout & b != 0 {
            return Some(format!("NCF {n} has an NMI or EOUT reaction set by the software (NMI_EN/EOUT_SIG_EN), which this doesn't touch: refused"));
        }
        if r == Reaction::Alarm && NO_CLEAR.contains(&n) {
            return Some(format!("NCF {n} doesn't clear with one write (P47/P274), so an alarm on it would time out into FAULT: --reaction none only"));
        }
        None
    }

    /// The whole run. A refusal comes back as Ok(Err(why)): before anything is written, or (the configuration didn't
    /// take) after putting back what did.
    pub fn run<J: Jtag>(o: &mut Once<J>, f: u32, n: u32, r: Reaction) -> Result<Result<Report, String>, Error> {
        let c = ch(n);
        let ctrl = rd(o, f + fccu::CTRL)?;
        let keep = ctrl & 0xE000_0200;
        let st = stat(o, f, keep)?;
        let ncf_s = o.nexus_seq(&[Acc::W(f + fccu::CTRL, keep | 10), Acc::R(f + fccu::NCF_S0 + c.bank)])?[1];
        let ncf_s = match ncf_s {
            Some(v) => v,
            None => rd(o, f + fccu::NCF_S0 + c.bank)?,
        };
        let nmi = rd(o, f + fccu::NMI_EN0 + c.bank)?;
        let eout = rd(o, f + EOUT_SIG_EN0 + c.bank)?;
        if let Some(why) = refuse(n, r, st, ncf_s, nmi, eout) {
            return Ok(Err(why));
        }
        let before = read_cfg(o, f, &c)?;
        let mut rep = Report { before, fccu_cfg_before: rd(o, f + CFG)?, irq_stat_before: rd(o, f + fccu::IRQ_STAT)?, ..Default::default() };
        let want = match r {
            Reaction::Alarm => Cfg { ncf_e: before.ncf_e | c.bit, ncf_toe: before.ncf_toe | c.bit, irq_alarm_en: before.irq_alarm_en | c.bit, ncfs_cfg: before.ncfs_cfg & !c.field, ncf_to: ALARM_TO },
            Reaction::None => Cfg { ncf_e: before.ncf_e & !c.bit, ..before },
        };
        // a reset reaction never goes in: the channel's field is 00 whenever it's enabled
        debug_assert!(want.ncf_e & c.bit == 0 || want.ncfs_cfg & c.field == 0);
        if want != before {
            let t = config(o, f, &c, ctrl, &before, &want)?;
            rep.ctrl_in = t.ctrl;
            rep.cfg_in = Some(t);
            let got = read_cfg(o, f, &c)?;
            rep.during = Some(got);
            if got != want {
                // nothing to fake against; put back whatever took
                if got != before {
                    let t = config(o, f, &c, ctrl, &got, &before)?;
                    rep.ctrl_out = t.ctrl;
                    rep.cfg_out = Some(t);
                }
                rep.after = read_cfg(o, f, &c)?;
                rep.fccu_cfg_after = rd(o, f + CFG)?;
                rep.irq_stat_end = rd(o, f + fccu::IRQ_STAT)?;
                rep.cfg_to_cleared = clear_cfg_to(o, f, &rep)?;
                return Ok(Err(format!(
                    "the FCCU didn't take the configuration ({:x?}; wanted NCF_E {:#010x} TOE {:#010x} IRQ_ALARM_EN {:#010x} NCFS_CFG {:#010x} NCF_TO {}, read {:#010x} {:#010x} {:#010x} {:#010x} {}); put back as found: {}",
                    rep.cfg_in, want.ncf_e, want.ncf_toe, want.irq_alarm_en, want.ncfs_cfg, want.ncf_to, got.ncf_e, got.ncf_toe, got.irq_alarm_en, got.ncfs_cfg, got.ncf_to, rep.after == before
                )));
            }
        }
        // the fake, the status, and the clear in one batch, as quick as Dory gets it: an alarm still running when NCF_TO
        // (below FOSU_COUNT, ~0.5 ms) ends goes to FAULT, which A2FF then names; the freeze registers cleared first (OP13)
        o.nexus_seq(&[Acc::W(f + fccu::CTRL, keep | 13)])?;
        let t0 = crate::clock::Instant::now();
        let s = o.nexus_seq(&[
            Acc::W(f + NCFF, n),
            Acc::W(f + fccu::CTRL, keep | 3),
            Acc::R(f + fccu::STAT),
            Acc::R(f + fccu::IRQ_STAT),
            Acc::R(f + fccu::NCF_S0 + c.bank),
            Acc::W(f + fccu::CTRL, keep | 10),
            Acc::R(f + fccu::NCF_S0 + c.bank),
            Acc::W(f + NCFK, KEY_NCF),
            Acc::W(f + fccu::NCF_S0 + c.bank, c.bit),
            Acc::R(f + fccu::NCF_S0 + c.bank),
            Acc::R(f + fccu::CTRL),
            Acc::R(f + N2AF),
            Acc::R(f + A2FF),
            Acc::R(f + N2FF),
            Acc::R(f + XTMR),
        ]);
        let s = match s {
            Ok(s) => s,
            Err(e) => {
                // try to leave it as found all the same
                if want != before {
                    if let Ok(cur) = read_cfg(o, f, &c) {
                        let _ = config(o, f, &c, ctrl, &cur, &before);
                    }
                }
                return Err(e);
            }
        };
        rep.fake_us = t0.elapsed().as_micros() as u32;
        rep.stat = s[2];
        rep.irq_stat = s[3];
        rep.ncf_s_raw = s[4];
        rep.ncf_s = s[6];
        rep.ncf_s_raw_cleared = s[9];
        rep.fake_ctrl = s[10];
        rep.n2af = s[11];
        rep.a2ff = s[12];
        rep.n2ff = s[13];
        rep.xtmr = s[14];
        for i in 0..2000 {
            let v = stat(o, f, keep)?;
            rep.stat_after = v;
            if v & 7 == 0 {
                rep.polls_to_normal = Some(i + 1);
                break;
            }
        }
        rep.ncf_s_after = o.nexus_seq(&[Acc::W(f + fccu::CTRL, keep | 10), Acc::R(f + fccu::NCF_S0 + c.bank)])?[1].map_or_else(|| rd(o, f + fccu::NCF_S0 + c.bank), Ok)?;
        // ALRM_STAT follows the FCCU state (RM §62.10.19), so Normal again clears it: read for the record
        rep.irq_stat_after = rd(o, f + fccu::IRQ_STAT)?;
        if want != before {
            let cur = read_cfg(o, f, &c)?;
            let t = config(o, f, &c, ctrl, &cur, &before)?;
            rep.ctrl_out = t.ctrl;
            rep.cfg_out = Some(t);
        }
        rep.after = read_cfg(o, f, &c)?;
        rep.fccu_cfg_after = rd(o, f + CFG)?;
        rep.irq_stat_end = rd(o, f + fccu::IRQ_STAT)?;
        rep.cfg_to_cleared = clear_cfg_to(o, f, &rep)?;
        Ok(Ok(rep))
    }
}
