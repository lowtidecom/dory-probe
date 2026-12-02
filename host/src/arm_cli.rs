//! `dory` commands for a Cortex-M over SWD: memory, run control, the engine's scripts (watch, capture, profile,
//! faults), SWO, the ROM table, the STM32F4's option bytes and flash, a placed stub, the pin pass.

use crate::cli::{Ctx, Fail};
use crate::base_cli::{connect, syms};
use dory_probe::cortexm::{self, read32};
use dory_probe::runctl::{self, Access};
use serde_json::json;
use std::time::Duration;

fn hex(v: u32) -> String {
    format!("{v:#010x}")
}

fn print_stop(ctx: &mut Ctx, s: &runctl::Stop) {
    ctx.say(format!("halted at pc {:#010x}: {}", s.pc, if s.reasons.is_empty() { "no reason in DFSR".to_string() } else { s.reasons.join(", ") }));
    ctx.put("halted", json!({"pc": hex(s.pc), "reasons": s.reasons}));
}

pub fn peek(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    let (mut dap, _) = connect(ctx)?;
    let setup = crate::part_cli::read_setup(ctx, &mut dap)?;
    // a word the setup changed reads as it was before (what the target has), not as the setup left it
    let v = match setup.changed().iter().find(|(x, _)| *x == a & !3) {
        Some(&(_, was)) => Ok(was),
        None => read32(&mut dap, a),
    };
    crate::part_cli::put_back(&mut dap, setup)?;
    let v = v?;

    ctx.say(format!("{a:#010x}: {v:#010x}"));
    ctx.put("addr", hex(a));
    ctx.put("value", hex(v));
    Ok(())
}

pub fn poke(ctx: &mut Ctx) -> Result<(), Fail> {
    let (a, v) = (ctx.num("ADDR").unwrap(), ctx.num("VALUE").unwrap());
    let (mut dap, _) = connect(ctx)?;
    cortexm::write32(&mut dap, a, v)?;
    ctx.put("addr", hex(a));
    ctx.put("written", hex(v));
    Ok(())
}

pub fn halt(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut dap, _) = connect(ctx)?;
    cortexm::halt(&mut dap)?;
    let pc = cortexm::read_reg(&mut dap, cortexm::REG_PC)?;
    ctx.say(format!("halted at pc {pc:#010x}"));
    ctx.put("pc", hex(pc));
    Ok(())
}

pub fn go(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut dap, _) = connect(ctx)?;
    cortexm::resume(&mut dap)?;
    ctx.put("running", true);
    Ok(())
}

pub fn run_ram(ctx: &mut Ctx) -> Result<(), Fail> {
    let f = ctx.req("FILE").to_string();
    let at = ctx.num_or("--at", 0x2000_0000);
    let image = ctx.read_file(&f)?;
    let (mut dap, _) = connect(ctx)?;
    // from a reset: whatever ran before may have set up the MPU, interrupts or clocks
    if !ctx.flag("--no-reset") {
        cortexm::reset_halt(&mut dap)?;
    }
    cortexm::load_and_run(&mut dap, at, &image)?;
    ctx.say(format!("{} bytes at {at:#010x}, running (VTOR, SP and PC from its vector table)", image.len()));
    ctx.put("bytes", image.len());
    ctx.put("at", hex(at));
    Ok(())
}

pub fn watch(ctx: &mut Ctx) -> Result<(), Fail> {
    let addrs = ctx.nums("ADDR");
    let every = ctx.num_or("--every-us", 1000);
    let secs = ctx.float_or("--seconds", 2.0);
    let (mut dap, mut d) = connect(ctx)?;
    crate::part_cli::with_reads(ctx, &mut dap, None, |ctx, _dap| {
        let s = dory_probe::live::watch_script(&addrs, every, secs);
        let mut t0 = None;
        let mut changes = vec![];
        let json = ctx.json;
        let events = ctx.events.clone();
        let done = dory_probe::live::run(&mut *d, &s, Duration::from_secs_f64(secs + 5.0), |ev| {
            if let dory_probe::engine::Event::Record { ts_us, data, .. } = ev {
                let t = *t0.get_or_insert(*ts_us);
                let ts = ts_us.wrapping_sub(t) as f64 / 1e6;
                match dory_probe::engine::transfer_words(data) {
                    Ok(w) => {
                        if !json {
                            crate::cli::emit(false, &format!("{:>10.6} s  {}", ts, addrs.iter().zip(&w).map(|(a, v)| format!("[{a:#010x}] = {v:#010x}")).collect::<Vec<_>>().join("  ")));
                        }
                        let c = json!({"t_s": ts, "values": w.iter().map(|v| hex(*v)).collect::<Vec<_>>()});
                        if let Some(f) = &events {
                            f(json!({"kind": "sample", "t_s": ts, "values": c["values"]}));
                        }
                        changes.push(c);
                    }
                    Err(e) => {
                        if !json {
                            crate::cli::emit(false, &format!("read failed: {e}"));
                        }
                        if let Some(f) = &events {
                            f(json!({"kind": "sample", "t_s": ts, "error": e.to_string()}));
                        }
                        changes.push(json!({"t_s": ts, "error": e.to_string()}));
                    }
                }
            }
            true
        })?;
        ctx.put("addrs", addrs.iter().map(|a| hex(*a)).collect::<Vec<_>>());
        let n = changes.len();
        ctx.put("changes", changes);
        if let dory_probe::engine::Event::Done { iterations, us, .. } = done {
            ctx.note(format!("{n} change(s) in {iterations} reads over {:.3} s ({:.0} reads/s)", us as f64 / 1e6, iterations as f64 / (us as f64 / 1e6)));
            ctx.put("reads", iterations);
            ctx.put("us", us);
        }
        Ok(())
    })
}

pub fn capture(ctx: &mut Ctx) -> Result<(), Fail> {
    let a = ctx.num("ADDR").unwrap();
    let count = ctx.num_or("--count", 10);
    let (mut dap, mut d) = connect(ctx)?;
    crate::part_cli::with_reads(ctx, &mut dap, None, |ctx, dap| {
        dory_probe::live::arm_write_watch(dap, a)?;
        let mut hits = vec![];
        // --host: the same capture driven from the host over CMSIS-DAP, for comparison
        if ctx.flag("--host") {
            use cortexm::*;
            let t0 = crate::clock::Instant::now();
            let mut times = vec![];
            for _ in 0..count {
                while read32(dap, DHCSR)? & S_HALT == 0 {
                    if dory_probe::interrupt::hit() {
                        break;
                    }
                }
                if dory_probe::interrupt::hit() {
                    ctx.note("stopped by Ctrl-C");
                    break;
                }
                let mut regs = vec![];
                for (r, _) in dory_probe::live::CAPTURE_REGS {
                    regs.push(read_reg(dap, r)?);
                }
                let v = read32(dap, a)?;
                write32(dap, DFSR, 0x1F)?;
                resume(dap)?;
                times.push(t0.elapsed().as_micros() as u64);
                ctx.say(format!("hit: pc={:#010x} [{a:#010x}] = {v:#010x}", regs[0]));
                ctx.event(json!({"kind": "hit", "pc": hex(regs[0]), "value": hex(v)}));
                hits.push(json!({"pc": hex(regs[0]), "value": hex(v)}));
            }
            let _ = dory_probe::live::disarm_watch(dap);
            let mut gaps: Vec<u64> = times.windows(2).map(|w| w[1] - w[0]).collect();
            gaps.sort();
            let median = gaps.get(gaps.len() / 2).copied().unwrap_or(0);
            ctx.note(format!("host-driven: {} hit(s); median gap between hits {median} us", hits.len()));

            ctx.put("hits", hits);
            ctx.put("median_gap_us", median);
            return Ok(());
        }
        let s = dory_probe::live::capture_script(a, count, 5_000_000);
        let mut last = None;
        let mut gaps = vec![];
        let json = ctx.json;
        let events = ctx.events.clone();
        let done = dory_probe::live::run(&mut *d, &s, Duration::from_secs(10), |ev| {
            if let dory_probe::engine::Event::Record { ts_us, data, .. } = ev {
                if let Ok(w) = dory_probe::engine::transfer_words(data) {
                    if let Some(l) = last {
                        gaps.push(ts_us.wrapping_sub(l));
                    }
                    last = Some(*ts_us);
                    let regs: Vec<String> = dory_probe::live::CAPTURE_REGS.iter().zip(&w).map(|((_, n), v)| format!("{n}={v:#010x}")).collect();
                    let v = w.get(dory_probe::live::CAPTURE_REGS.len()).copied().unwrap_or(0);
                    if !json {
                        crate::cli::emit(false, &format!("hit at {ts_us} us: {}  [{a:#010x}] = {:#010x}", regs.join(" "), v));
                    }
                    let mut h = serde_json::Map::new();
                    h.insert("ts_us".into(), json!(ts_us));
                    for ((_, n), x) in dory_probe::live::CAPTURE_REGS.iter().zip(&w) {
                        h.insert(n.to_string(), json!(hex(*x)));
                    }
                    h.insert("value".into(), json!(hex(v)));
                    let h = serde_json::Value::Object(h);
                    if let Some(f) = &events {
                        let mut e = h.clone();
                        e["kind"] = json!("hit");
                        f(e);
                    }
                    hits.push(h);
                }
            }
            true
        })?;
        let _ = dory_probe::live::disarm_watch(dap);
        let _ = cortexm::resume(dap);
        ctx.put("hits", hits);
        if let dory_probe::engine::Event::Done { reason, iterations, us } = done {
            gaps.sort();
            let median = gaps.get(gaps.len() / 2).copied().unwrap_or(0);
            ctx.note(format!("{} hit(s) in {:.3} s ({}); median gap between hits {} us", iterations, us as f64 / 1e6, dory_probe::engine::done_reason(reason), median));
            ctx.put("ended", dory_probe::engine::done_reason(reason));
            ctx.put("median_gap_us", median);
        }
        Ok(())
    })
}

pub fn profile(ctx: &mut Ctx) -> Result<(), Fail> {
    let secs = ctx.float_or("--seconds", 1.0);
    let base = ctx.num_or("--base", 0x2000_0000);
    let shift = ctx.num_or("--shift", 2);
    if shift > 31 {
        return Err(Fail::usage("--shift: 0 to 31"));
    }
    let shift = shift as u8;
    let buckets: u16 = 256;
    let sy = match ctx.get("--syms").map(str::to_string) {
        Some(p) => Some(syms(ctx, &p)?),
        None => None,
    };
    let (mut dap, mut d) = connect(ctx)?;
    let demcr = read32(&mut dap, cortexm::DEMCR)?;
    cortexm::write32(&mut dap, cortexm::DEMCR, demcr | cortexm::DEMCR_TRCENA)?;
    // calibrate: how many rounds of 200 samples in `secs`
    let per = 200;
    let probe = dory_probe::live::profile_script(20, per, base, shift, buckets);
    let mut us = 1;
    if let Ok(dory_probe::engine::Event::Done { us: u, .. }) = dory_probe::live::run(&mut *d, &probe, Duration::from_secs(10), |_| true) {
        us = u.max(1);
    }
    let rounds = ((secs * 1e6) / (us as f64 / 20.0)).max(1.0) as u32;
    let s = dory_probe::live::profile_script(rounds, per, base, shift, buckets);
    let mut hist = vec![];
    let done = dory_probe::live::run(&mut *d, &s, Duration::from_secs_f64(secs * 3.0 + 10.0), |ev| {
        if let dory_probe::engine::Event::Record { data, .. } = ev {
            hist = data.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        }
        true
    })?;
    let total: u64 = hist.iter().map(|&c| c as u64).sum();
    if let dory_probe::engine::Event::Done { us, .. } = done {
        ctx.note(format!("{total} PC samples in {:.3} s ({:.0} samples/s)", us as f64 / 1e6, total as f64 / (us as f64 / 1e6)));
    }
    let name = |addr: u32| -> String { sy.as_ref().and_then(|v| v.iter().rev().find(|(_, a)| *a <= addr).map(|(n, a)| format!("{n}+{:#x}", addr - a))).unwrap_or_default() };
    let mut by_fn: std::collections::BTreeMap<String, u64> = Default::default();
    let mut outside = 0;
    for (i, &c) in hist.iter().enumerate() {
        if c == 0 {
            continue;
        }
        let addr = base + ((i as u32) << shift);
        if i == hist.len() - 1 {
            ctx.say(format!("  outside {base:#010x}..: {c}"));
            outside = c;
            continue;
        }
        let n = name(addr);
        *by_fn.entry(n.split('+').next().unwrap_or("").to_string()).or_default() += c as u64;
    }
    for (f, c) in &by_fn {
        ctx.say(format!("  {:>5.1}%  {}", 100.0 * *c as f64 / total.max(1) as f64, if f.is_empty() { "(no symbol)" } else { f }));
    }
    ctx.put("samples", total);
    ctx.put("outside", outside);
    ctx.put("by_function", by_fn.iter().map(|(f, c)| json!({"function": if f.is_empty() { None } else { Some(f) }, "samples": c})).collect::<Vec<_>>());
    Ok(())
}

pub fn faults(ctx: &mut Ctx) -> Result<(), Fail> {
    let secs = ctx.float_or("--seconds", 10.0);
    let sy = match ctx.get("--syms").map(str::to_string) {
        Some(p) => Some(syms(ctx, &p)?),
        None => None,
    };
    let (mut dap, mut d) = connect(ctx)?;
    crate::part_cli::with_reads(ctx, &mut dap, None, |ctx, dap| {
        let demcr = read32(dap, cortexm::DEMCR)?;
        cortexm::write32(dap, cortexm::DEMCR, demcr | cortexm::VC_HARDERR | cortexm::DEMCR_TRCENA)?;
        let s = dory_probe::live::fault_script((secs * 1e6) as u32);
        let mut regs = vec![];
        let mut frame = vec![];
        let done = dory_probe::live::run(&mut *d, &s, Duration::from_secs_f64(secs + 5.0), |ev| {
            if let dory_probe::engine::Event::Record { slot, data, .. } = ev {
                if let Ok(w) = dory_probe::engine::transfer_words(data) {
                    if *slot == 0 {
                        regs = w;
                    } else {
                        frame = w;
                    }
                }
            }
            true
        })?;
        match done {
            dory_probe::engine::Event::Done { reason: 3, .. } => {
                ctx.say(format!("no HardFault in {secs} s"));
                ctx.put("hardfault", false);
            }
            _ if regs.len() >= 5 && frame.len() >= 8 => {
                ctx.say("HardFault caught (the core is halted at the handler's first instruction):");
                ctx.say(format!("  CFSR  {:#010x} {}", regs[0], cortexm::cfsr_names(regs[0]).join(" ")));
                ctx.say(format!("  HFSR  {:#010x}{}{}", regs[1], if regs[1] & (1 << 30) != 0 { " FORCED" } else { "" }, if regs[1] & (1 << 1) != 0 { " VECTTBL" } else { "" }));
                let valid = |bit: u32, v: u32| if regs[0] & (1 << bit) != 0 { format!("{v:#010x}") } else { "(not valid: MMARVALID/BFARVALID clear)".into() };
                ctx.say(format!("  MMFAR {}  BFAR {}", valid(7, regs[2]), valid(15, regs[3])));
                ctx.say(format!(
                    "  stacked at sp {:#010x}: r0 {:#010x} r1 {:#010x} r2 {:#010x} r3 {:#010x} r12 {:#010x} lr {:#010x} pc {:#010x} xpsr {:#010x}",
                    regs[4], frame[0], frame[1], frame[2], frame[3], frame[4], frame[5], frame[6], frame[7]
                ));
                let mut at = None;
                if let Some(sy) = &sy {
                    if let Some((n, a)) = sy.iter().rev().find(|(_, a)| *a <= frame[6]) {
                        ctx.say(format!("  the faulting pc is {n}+{:#x}", frame[6] - a));
                        at = Some(format!("{n}+{:#x}", frame[6] - a));
                    }
                }
                let names = ["r0", "r1", "r2", "r3", "r12", "lr", "pc", "xpsr"];
                ctx.put("hardfault", true);
                ctx.put(
                    "fault",
                    json!({"cfsr": hex(regs[0]), "cfsr_bits": cortexm::cfsr_names(regs[0]), "hfsr": hex(regs[1]), "mmfar": (regs[0] & (1 << 7) != 0).then(|| hex(regs[2])), "bfar": (regs[0] & (1 << 15) != 0).then(|| hex(regs[3])), "sp": hex(regs[4]),
                        "stacked": names.iter().zip(&frame).map(|(n, v)| (n.to_string(), json!(hex(*v)))).collect::<serde_json::Map<_, _>>(), "pc_symbol": at}),
                );
                ctx.findings.push(format!("HardFault at pc {:#010x}: CFSR {}", frame[6], cortexm::cfsr_names(regs[0]).join(" ")));
            }
            other => {
                ctx.say(format!("ended without a full record: {other:?}"));
                ctx.put("hardfault", serde_json::Value::Null);
                ctx.warnings.push(format!("ended without a full record: {other:?}"));
            }
        }
        let _ = cortexm::write32(dap, cortexm::DEMCR, demcr);
        Ok(())
    })
}

pub fn flash_f4(ctx: &mut Ctx) -> Result<(), Fail> {
    let f = ctx.req("FILE").to_string();
    let at = ctx.num("ADDR").unwrap();
    let image = ctx.read_file(&f)?;
    let (mut dap, mut d) = connect(ctx)?;
    crate::part_cli::with_reads(ctx, &mut dap, None, |ctx, dap| {
        let t = crate::clock::Instant::now();
        let r = dory_probe::flash_f4::flash(dap, &mut *d, at, &image)?;
        ctx.say(format!("{} bytes at {at:#010x} in {:.2} s (read {:.2}, erase {:.2}, program {:.2}, verify {:.2})", image.len(), t.elapsed().as_secs_f64(), r.read_s, r.erase_s, r.program_s, r.verify_s));
        ctx.say(format!(
            "  sectors unchanged {:?}, erased only {:?}, erased and programmed {:?}, programmed without an erase (blank) {:?}; {} bytes written, {} blank 256-byte pages left out",
            r.sectors_same, r.sectors_erase_only, r.sectors_programmed, r.sectors_program_only, r.bytes_written, r.blank_pages_left_out
        ));
        ctx.put("report", &r);
        Ok(())
    })
}

/// SWO in UART mode on the target's trace pin (TDO's, PB3 on an STM32F4), to the Dory data port: TRCENA, the trace
/// pin on (DBGMCU_CR TRACE_IOEN, async), the TPIU in NRZ at cpu_hz / baud, the ITM unlocked and on with stimulus port
/// 0 (Armv7-M C1.10, the Cortex-M4 TRM's TPIU, RM0090 §38.16.3)
pub fn swo(ctx: &mut Ctx) -> Result<(), Fail> {
    let baud = ctx.num_or("--baud", 1_000_000);
    let cpu = ctx.num_or("--cpu-hz", 16_000_000);
    if baud == 0 {
        return Err(Fail::usage("--baud 0"));
    }
    let (mut dap, mut d) = connect(ctx)?;
    // routing SWO to its pin is the part's (the F4's DBGMCU_CR); the TPI and ITM below are ARM's
    let (part, seen) = crate::part_cli::pick_swd(ctx, &mut dap)?;
    let part = part.ok_or_else(|| crate::part_cli::none(&seen))?;
    let route = part.file.trace.as_ref().map(|t| t.swo_enable.clone()).unwrap_or_default();
    if route.is_empty() {
        return Err(Fail::new("unsupported", format!("{}: the part file has no [trace] swo_enable", part.file.part.name)));
    }
    use dory_probe::cortexm::{write32, DEMCR, DEMCR_TRCENA};
    let demcr = read32(&mut dap, DEMCR)?;
    write32(&mut dap, DEMCR, demcr | DEMCR_TRCENA)?;
    for o in &route {
        let v = read32(&mut dap, o.addr)?;
        write32(&mut dap, o.addr, (v & !o.mask) | o.value)?;
    }
    write32(&mut dap, 0xE004_0004, 1)?; // TPI_CSPSR: port size 1
    write32(&mut dap, 0xE004_00F0, 2)?; // TPI_SPPR: NRZ (UART)
    write32(&mut dap, 0xE004_0010, (cpu / baud).saturating_sub(1))?; // TPI_ACPR
    write32(&mut dap, 0xE004_0304, 0x100)?; // TPI_FFCR: formatter off
    write32(&mut dap, 0xE000_0FB0, 0xC5AC_CE55)?; // ITM_LAR
    write32(&mut dap, 0xE000_0E80, 0x0001_0005)?; // ITM_TCR: TraceBusID 1, SYNCENA, ITMENA
    write32(&mut dap, 0xE000_0E40, 0)?; // ITM_TPR
    write32(&mut dap, 0xE000_0E00, 1)?; // ITM_TER: port 0
    d.request(&[&[0x09u8][..], &baud.to_le_bytes()].concat())?;
    ctx.say(format!("SWO at {baud} baud ({} Hz core / {}): ITM port 0's text is on the Dory data port", cpu, cpu / baud));
    ctx.put("baud", baud);
    ctx.put("cpu_hz", cpu);
    Ok(())
}

pub fn swo_off(ctx: &mut Ctx) -> Result<(), Fail> {
    let (_dap, mut d) = connect(ctx)?;
    d.request(&[&[0x09u8][..], &0u32.to_le_bytes()].concat())?;
    ctx.say("the Dory data port carries RTT again");
    ctx.put("data_port", "rtt");
    Ok(())
}

/// One NAME[:ARG[:ARG..]] of `stub`: the name and its arguments (numbers by the one rule)
pub fn stub_call(c: &str) -> Result<(String, Vec<u32>), Fail> {
    let mut it = c.split(':');
    let name = it.next().unwrap_or("").to_string();
    let a = it.map(|x| crate::cli::num(x).map_err(|e| Fail::usage(format!("{c}: {e}")))).collect::<Result<Vec<_>, _>>()?;
    Ok((name, a))
}

/// Every CALL names one of the stub's exports: checked before the probe is touched
pub fn known_calls(img: &dory_probe::stub::Image, calls: &[(String, (String, Vec<u32>))]) -> Result<(), Fail> {
    for (c, (name, _)) in calls {
        if !img.functions.contains_key(name) {
            return Err(Fail::usage(format!("{c}: the stub has no {name} (it has {})", img.functions.keys().cloned().collect::<Vec<_>>().join(", "))));
        }
    }
    Ok(())
}

pub fn read_image(ctx: &Ctx, path: &str) -> Result<dory_probe::stub::Image, Fail> {
    serde_json::from_str(&ctx.read_text(path)?).map_err(|e| Fail::file(path, e))
}

/// `dory stub --image FILE [--no-reset] CALL..`: a placed stub (`dulsec debug stub`) loaded into RAM and its
/// exports called in order, r0 printed (dulse-design docs/144)
pub fn stub(ctx: &mut Ctx) -> Result<(), Fail> {
    let img = read_image(ctx, ctx.req("--image"))?;
    let calls = ctx.all("CALL").iter().map(|c| stub_call(c).map(|x| (c.to_string(), x))).collect::<Result<Vec<_>, _>>()?;
    crate::arm_cli::known_calls(&img, &calls)?;
    let (mut dap, _d) = connect(ctx)?;
    // the exports' `requires` are reset states, unless the stub says otherwise
    if !ctx.flag("--no-reset") {
        cortexm::reset_halt(&mut dap)?;
    } else {
        cortexm::halt(&mut dap)?;
    }
    let t = crate::clock::Instant::now();
    dory_probe::stub::load(&mut dap, &img)?;
    ctx.say(format!("{}: {} bytes at {:#010x} ({} ms)", img.part, img.bytes.len() / 2, img.load, t.elapsed().as_millis()));
    let mut out = vec![];
    for (c, (name, a)) in calls {
        if let Some(f) = img.functions.get(&name) {
            if !f.requires.is_empty() {
                ctx.say(format!("  {name} requires {}", f.requires));
            }
        }
        let t = crate::clock::Instant::now();
        let r = dory_probe::stub::call(&mut dap, &img, &name, &a, Duration::from_secs(5));
        match r {
            Ok(r) => {
                ctx.say(format!("{c} = {r:#010x} ({r}) in {:.1} ms", t.elapsed().as_secs_f64() * 1e3));
                out.push(json!({"call": c, "r0": hex(r)}));
            }
            Err(e) => {
                ctx.put("calls", out);
                return Err(Fail::from(e).hint(format!("in {c}")));
            }
        }
    }
    ctx.put("part", img.part.clone());
    ctx.put("calls", out);
    Ok(())
}

/// `dory pins`: the pull pass and the walking test (dulse-design docs/144) on the part file's pins (docs/147), with a
/// board file's limits (`--board`), or on a pin list from `dulsec debug pins` (`--list`)
pub fn pins(ctx: &mut Ctx) -> Result<(), Fail> {
    let mut set = dory_probe::pins::Settings { walk: !ctx.flag("--no-walk"), ..Default::default() };
    if let Some(v) = ctx.num("--settle-us") {
        set.settle_us = v;
    }
    let (mut dap, mut d) = connect(ctx)?;
    let part = if ctx.has("--list") { None } else { crate::part_cli::pick_swd(ctx, &mut dap)?.0 };
    let mut list = crate::part_cli::pin_list(ctx, part, dory_probe::parts::Wire::Swd)?;
    if let Some(sk) = ctx.get("--skip") {
        for n in sk.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            match list.pins.iter_mut().find(|p| p.name.eq_ignore_ascii_case(n)) {
                Some(p) => p.skip = Some("--skip on the command line".into()),
                None => return Err(Fail::usage(format!("--skip {n}: no such pin in the list"))),
            }
        }
    }
    cortexm::halt(&mut dap)?;
    let t = crate::clock::Instant::now();
    let rep = dory_probe::pins::check(&list, &mut dory_probe::pins::EngineRunner { d: &mut *d }, set)?;
    let secs = t.elapsed().as_secs_f64();
    if let Some(out) = ctx.get("--out") {
        ctx.write_file(out, serde_json::to_string_pretty(&rep).unwrap())?;
    }
    crate::base_cli::print_pins(ctx, &rep, &list, secs);
    ctx.findings.extend(rep.shorts.iter().map(|g| format!("short: {}", g.join(" - "))));
    ctx.findings.extend(rep.findings.iter().map(|f| f.text.clone()));
    ctx.put("report", &rep);
    // `--against GOOD.json`: what differs from a saved run (--out) of a board known to be good (docs/144 §144.3)
    if let Some(g) = ctx.get("--against").map(str::to_string) {
        crate::base_cli::pins_against(ctx, &g, &rep)?;
    }
    Ok(())
}

pub fn regs(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut dap, _) = connect(ctx)?;
    let was_running = read32(&mut dap, cortexm::DHCSR)? & cortexm::S_HALT == 0;
    if was_running {
        cortexm::halt(&mut dap)?;
    }
    let regs = runctl::read_regs(&mut dap)?;
    if was_running {
        cortexm::resume(&mut dap)?;
    }
    for (n, v) in &regs {
        ctx.say(format!("{n:>5} {v:#010x}"));
    }
    if was_running {
        ctx.say("(the core was running: halted for the read, then resumed)");
    }
    ctx.put("regs", regs.iter().map(|(n, v)| (n.to_string(), json!(hex(*v)))).collect::<serde_json::Map<_, _>>());
    ctx.put("was_running", was_running);
    Ok(())
}

pub fn step(ctx: &mut Ctx) -> Result<(), Fail> {
    let n = ctx.num_or("N", 1);
    let (mut dap, _) = connect(ctx)?;
    if read32(&mut dap, cortexm::DHCSR)? & cortexm::S_HALT == 0 {
        cortexm::halt(&mut dap)?;
    }
    let mut pcs = vec![];
    for _ in 0..n {
        let pc = runctl::step(&mut dap, !ctx.flag("--ints"))?;
        ctx.say(format!("pc {pc:#010x}"));
        pcs.push(hex(pc));
    }
    ctx.put("pcs", pcs);
    Ok(())
}

pub fn why(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut dap, _) = connect(ctx)?;
    let d = read32(&mut dap, cortexm::DHCSR)?;
    let dfsr = read32(&mut dap, cortexm::DFSR)? & 0x1F;
    let mut line = format!("core {}", runctl::core_state(d).join(", "));
    let mut pc = None;
    if d & cortexm::S_HALT != 0 {
        let p = cortexm::read_reg(&mut dap, cortexm::REG_PC)?;
        line.push_str(&format!(" at pc {p:#010x}"));
        pc = Some(hex(p));
    }
    ctx.say(format!("{line}; DFSR {dfsr:#04x} {:?}", runctl::dfsr_names(dfsr)));
    let bps = runctl::breakpoints(&mut dap)?;
    let wps = runctl::watchpoints(&mut dap)?;
    if !bps.is_empty() {
        ctx.say(format!("breakpoints: {}", bps.iter().map(|(_, a)| format!("{a:#010x}")).collect::<Vec<_>>().join(" ")));
    }
    for w in &wps {
        ctx.say(format!("watchpoint: {:#010x} {} bytes {:?}{}", w.addr, w.size, w.access, if w.matched { " (matched)" } else { "" }));
    }
    ctx.put("state", runctl::core_state(d));
    ctx.put("pc", pc);
    ctx.put("dfsr", format!("{dfsr:#04x}"));
    ctx.put("dfsr_bits", runctl::dfsr_names(dfsr));
    ctx.put("breakpoints", bps.iter().map(|(_, a)| hex(*a)).collect::<Vec<_>>());
    ctx.put("watchpoints", wps.iter().map(|w| json!({"addr": hex(w.addr), "size": w.size, "access": format!("{:?}", w.access), "matched": w.matched})).collect::<Vec<_>>());
    Ok(())
}

pub fn cont(ctx: &mut Ctx) -> Result<(), Fail> {
    let secs = ctx.float_or("--seconds", 10.0);
    let (mut dap, _) = connect(ctx)?;
    match runctl::run_until_halt(&mut dap, Duration::from_secs_f64(secs))? {
        Some(s) => {
            print_stop(ctx, &s);
            Ok(())
        }
        None => {
            ctx.say(format!("still running after {secs:.1} s (left running)"));
            ctx.put("running", true);
            Err(Fail::new("timeout", format!("still running after {secs:.1} s (left running)")))
        }
    }
}

pub fn reset(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut dap, _) = connect(ctx)?;
    if ctx.flag("--pin") {
        // nRESET on the probe's pin (Dory GP1), with the vector catch set first when it should stop there
        if ctx.flag("--halt") {
            cortexm::write32(&mut dap, cortexm::DHCSR, cortexm::DBGKEY | cortexm::C_DEBUGEN | cortexm::C_HALT)?;
            let demcr = read32(&mut dap, cortexm::DEMCR)?;
            cortexm::write32(&mut dap, cortexm::DEMCR, demcr | cortexm::VC_CORERESET)?;
        }
        dap.set_reset(true)?;
        crate::clock::sleep(Duration::from_millis(20));
        dap.set_reset(false)?;
        crate::clock::sleep(Duration::from_millis(20));
        dory_probe::adi::scan_swd(&mut dap)?;
        ctx.put("by", "pin");
        if ctx.flag("--halt") {
            let st = runctl::wait_halt(&mut dap, Duration::from_millis(500))?;
            let demcr = read32(&mut dap, cortexm::DEMCR)?;
            cortexm::write32(&mut dap, cortexm::DEMCR, demcr & !cortexm::VC_CORERESET)?;
            match st {
                Some(s) => print_stop(ctx, &s),
                None => {
                    ctx.say("reset by the pin; no halt at the vector (the debug logic may have been reset with it)");
                    ctx.warnings.push("no halt at the vector after the pin reset (the debug logic may have been reset with it)".into());
                }
            }
        } else {
            ctx.say("reset by the pin, running");
        }
    } else if ctx.flag("--halt") {
        cortexm::reset_halt(&mut dap)?;
        let s = runctl::stop_reason(&mut dap)?;
        ctx.put("by", "sysresetreq");
        print_stop(ctx, &s);
    } else {
        cortexm::write32(&mut dap, cortexm::AIRCR, 0x05FA_0004)?;
        ctx.say("SYSRESETREQ: reset, running");
        ctx.put("by", "sysresetreq");
    }
    Ok(())
}

fn conflicting(ctx: &Ctx, a: &str, b: &str) -> Result<(), Fail> {
    if ctx.flag(a) && ctx.flag(b) {
        return Err(Fail::usage(format!("{a} and {b} together")));
    }
    Ok(())
}

/// `bp ADDR..` sets, `bp --list` (or no address) lists, `bp --clear [ADDR..]` clears those or all
pub fn bp(ctx: &mut Ctx) -> Result<(), Fail> {
    conflicting(ctx, "--clear", "--list")?;
    let addrs = ctx.nums("ADDR");
    let (mut dap, _) = connect(ctx)?;
    if ctx.flag("--clear") {
        let mut n = 0;
        if addrs.is_empty() {
            n = runctl::clear_breakpoints(&mut dap, None)?;
        }
        for a in &addrs {
            n += runctl::clear_breakpoints(&mut dap, Some(*a))?;
        }
        ctx.say(format!("{n} cleared"));
        ctx.put("cleared", n);
    } else if ctx.flag("--list") || addrs.is_empty() {
        if ctx.flag("--list") && !addrs.is_empty() {
            return Err(Fail::usage("--list takes no address"));
        }
        let f = runctl::fpb(&mut dap)?;
        ctx.say(format!("FPB version {}, {} code comparators, {}", f.rev + 1, f.code, if f.enabled { "on" } else { "off" }));
        let b = runctl::breakpoints(&mut dap)?;
        for (n, a) in &b {
            ctx.say(format!("  {n}: {a:#010x}"));
        }
        ctx.put("fpb", json!({"version": f.rev + 1, "comparators": f.code, "enabled": f.enabled}));
        ctx.put("breakpoints", b.iter().map(|(n, a)| json!({"comparator": n, "addr": hex(*a)})).collect::<Vec<_>>());
    } else {
        let mut set = vec![];
        for a in addrs {
            let n = runctl::set_breakpoint(&mut dap, a)?;
            ctx.say(format!("breakpoint at {a:#010x} (comparator {n})"));
            set.push(json!({"comparator": n, "addr": hex(a)}));
        }
        ctx.put("set", set);
    }
    Ok(())
}

/// `wp ADDR.. [--size N] [--read | --write | --rw]` sets, `wp --list` lists, `wp --clear [ADDR..]` clears
pub fn wp(ctx: &mut Ctx) -> Result<(), Fail> {
    conflicting(ctx, "--clear", "--list")?;
    let n_access = ["--read", "--write", "--rw"].iter().filter(|f| ctx.flag(f)).count();
    if n_access > 1 {
        return Err(Fail::usage("one of --read, --write, --rw"));
    }
    let addrs = ctx.nums("ADDR");
    let (mut dap, _) = connect(ctx)?;
    if ctx.flag("--clear") {
        let mut n = 0;
        if addrs.is_empty() {
            n = runctl::clear_watchpoints(&mut dap, None)?;
        }
        for a in &addrs {
            n += runctl::clear_watchpoints(&mut dap, Some(*a))?;
        }
        ctx.say(format!("{n} cleared"));
        ctx.put("cleared", n);
    } else if ctx.flag("--list") || addrs.is_empty() {
        let c = runctl::dwt_count(&mut dap)?;
        ctx.say(format!("DWT, {c} comparators"));
        let ws = runctl::watchpoints(&mut dap)?;
        for w in &ws {
            ctx.say(format!("  {}: {:#010x} {} bytes {:?}{}", w.comparator, w.addr, w.size, w.access, if w.matched { " (matched)" } else { "" }));
        }
        ctx.put("comparators", c);
        ctx.put("watchpoints", ws.iter().map(|w| json!({"comparator": w.comparator, "addr": hex(w.addr), "size": w.size, "access": format!("{:?}", w.access), "matched": w.matched})).collect::<Vec<_>>());
    } else {
        let size = ctx.num_or("--size", 4);
        let access = if ctx.flag("--read") {
            Access::Read
        } else if ctx.flag("--rw") {
            Access::ReadWrite
        } else {
            Access::Write
        };
        let mut set = vec![];
        for a in addrs {
            let n = runctl::set_watchpoint(&mut dap, a, size, access)?;
            ctx.say(format!("watchpoint on {size} bytes at {a:#010x}, {access:?} (comparator {n})"));
            set.push(json!({"comparator": n, "addr": hex(a), "size": size, "access": format!("{access:?}")}));
        }
        ctx.put("set", set);
    }
    Ok(())
}

pub fn rom(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut dap, _) = connect(ctx)?;
    let scan = dory_probe::adi::scan_swd(&mut dap)?;
    let mut all = vec![];
    for ap in scan.aps.iter().filter(|a| (a.idr >> 13) & 0xF == 0x8) {
        all.push(dory_probe::romtable::walk_ap(&mut dap, ap.index)?);
    }
    for r in &all {
        ctx.say(format!("AP{} BASE {:#010x}{}", r.ap, r.base, if r.present { "" } else { " (no debug entry)" }));
        for c in &r.components {
            ctx.say(format!("  {}", dory_probe::romtable::describe(c)));
        }
    }
    ctx.put("aps", &all);
    Ok(())
}

pub fn ob(ctx: &mut Ctx) -> Result<(), Fail> {
    let (mut dap, _) = connect(ctx)?;
    let o = dory_probe::flash_f4::option_bytes(&mut dap)?;
    let kb = dory_probe::flash_f4::flash_size_kb(&mut dap)?;
    let uid = cortexm::read_words(&mut dap, 0x1FFF_7A10, 3)?;
    ctx.say(format!("FLASH_OPTCR {:#010x}, FLASH_OPTCR1 {:#010x} (read only: nothing here writes them)", o.optcr, o.optcr1));
    ctx.say(format!("  RDP {:#04x}: level {}", o.rdp, o.rdp_level));
    ctx.say(format!("  {}: {}", if o.sprmod { "PCROP (SPRMOD 1)" } else { "write protection" }, if o.protected.is_empty() { "none".into() } else { format!("sectors {:?}", o.protected) }));
    ctx.say(format!(
        "  BOR_LEV {} ({}), WDG_SW {}, nRST_STOP {}, nRST_STDBY {}, BFB2 {}, DB1M {}, OPTLOCK {}",
        o.bor_lev,
        ["level 3", "level 2", "level 1", "off"][o.bor_lev as usize],
        o.wdg_sw as u8,
        o.nrst_stop as u8,
        o.nrst_stdby as u8,
        o.bfb2 as u8,
        o.db1m as u8,
        o.optlock as u8
    ));
    ctx.say(format!("flash {kb} KB; unique ID {:08x} {:08x} {:08x}", uid[0], uid[1], uid[2]));
    ctx.put("option_bytes", &o);
    ctx.put("flash_kb", kb);
    ctx.put("uid", uid.iter().map(|w| hex(*w)).collect::<Vec<_>>());
    Ok(())
}
