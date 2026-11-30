//! `dory e200 ...`: an e200 core (MPC56xx) over JTAG and OnCE (dulse-design docs/141 P5). Each command
//! attaches without a Test-Logic-Reset (so a halted core stays halted and keeps its state), does its work,
//! and leaves the core as it found it unless the command is about changing that (halt, go, step, reset).
//! A command that needs the core halted and finds it running halts it, and resumes it after.

use dory_probe::dap::{Dap, Error, Port};
use dory_probe::e200::{self, Once};
use dory_probe::e200_debug as dbg;
use dory_probe::e200_fast::EngineJtag;
use dory_probe::tck::Khz;
use dory_probe::usb::{DoryIface, UsbProbe};
use std::process::exit;
use std::time::{Duration, Instant};

pub const USAGE: &str = "       dory e200 doctor | id | status | halt | go | step [N] | regs | set-pc ADDR | reset [--halt]
       dory e200 break ADDR | watchpoint ADDR [--read|--write] | clear [ADDR|all] | breaks | wait [--seconds S]
       dory e200 clocks [--seconds S]   (MPC5606BK: the core clock from ME/CGM and measured with the STM, and the
         crystal it implies against the 8 MHz taken (DORY_FXOSC_HZ); halts the core about S seconds, leaves it as found)
       dory e200 faults | profile [--samples N] | sample ADDR.. [--count N] [--seconds S] | capture ADDR [--count N]
         (profile, sample and capture halt the core to look: the z0h can't be read while it runs)
       dory e200 peek ADDR [WORDS] | poke ADDR VALUE.. | read ADDR BYTES [--out FILE] | load FILE --at ADDR
       dory e200 run-ram FILE --at ADDR [--entry ADDR] [--stop ADDR] [--seconds S] [--swt-off]
       dory e200 stub --image FILE NAME[:ARG..]..
       dory e200 trace FILE --at ADDR [--entry ADDR] --steps N [--fill ADDR:BYTES].. [--window ADDR:BYTES]..
         [--spr NAME,..] [--through-exceptions] --out FILE.json
         (resets into debug, SWT off, zeroes the fills, loads FILE (big-endian words) and steps it one
          instruction at a time, the GPRs, CR, SPRs and windows recorded after each; stops at a branch to
          itself or an exception (with --through-exceptions: a step that lands on a vector is recorded and
          stepping goes on); reads the fills, then resets the part running. BYTES hex with 0x, else decimal)
         (all with [--probe SERIAL] [--khz N|auto|auto-thorough] [--rescan] [--tlr] [--slow: no engine] [--json].
          TCK is auto unless --khz N says: the clock cached for this target after a quick check, or on its first
          run a search (dory tck-scan: BYPASS loopback, IDCODE, an SRAM pattern through the OnCE, saved and put
          back), half the highest clean speed and at most half the core clock. The check halts a running core
          for a moment and says so: NOTE: Core halted for check, specify connect frequency with --khz to avoid this)
       dory flash-mpc56 info | write FILE --at ADDR [--read-verify] [--reset-after] | verify FILE --at ADDR
       dory flash-mpc56 erase cflash|dflash N.. [--reset-after] | erase cflash shadow | crc BYTES --at ADDR [--file F]
         (beyond the user arrays, flags: --shadow for the shadow sector's user area (0x200000-0x203DCF);
          --shadow --i-understand-censorship for its NVPWD/NVSCC/NVPFAPR/NVUSRO words, or for any shadow erase
          while they hold a value; --i-accept-debug-lockout as well when the new words close JTAG (both states
          are printed first); --i-understand-otp for TestFlash's OTP areas and NVLML/NVHBL/NVSLL (never erased,
          programmed once). Reserved space is refused)
         (write and erase reset into debug first and leave the core halted there, SWT off, unless --reset-after
          (a reset, running: with J17 at FAB that is the BAM, not the image); [--no-reset] keeps the core where
          it is. TCK auto unless --khz N; every byte programmed is checksummed on the target first)";

fn flag(args: &[String], f: &str) -> bool {
    args.iter().any(|a| a == f)
}

fn value<'a>(args: &'a [String], f: &str) -> Option<&'a str> {
    args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn num(s: &str) -> u32 {
    let r = match s.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16),
        None => u32::from_str_radix(s, 16),
    };
    r.unwrap_or_else(|_| {
        eprintln!("dory e200: {s} is not a hex number");
        exit(2)
    })
}

fn die(e: Error) -> ! {
    eprintln!("dory e200: {e}");
    exit(1)
}

/// The positional words after the subcommand, without the options and their values
fn positional(args: &[String]) -> Vec<String> {
    let takes = ["--probe", "--khz", "--out", "--at", "--entry", "--stop", "--seconds", "--image", "--samples", "--count", "--file", "--steps", "--fill", "--window", "--spr"];
    let mut v = vec![];
    let mut i = 2;
    while i < args.len() {
        if takes.contains(&args[i].as_str()) {
            i += 2;
            continue;
        }
        if !args[i].starts_with("--") {
            v.push(args[i].clone());
        }
        i += 1;
    }
    v
}

type O = Once<EngineJtag<UsbProbe, DoryIface>>;

/// JTAG at `--khz` (auto by default: started at tck::START_KHZ, then the cached or searched clock), then the JTAGC's IDCODE and
/// the OnCE TAP
fn connect(args: &[String]) -> Result<(O, u32), Error> {
    let mut j = engine(args)?;
    let id = e200::idcode(&mut j)?;
    let mut o = Once::attach(j, false)?;
    if khz_mode(args).is_auto() {
        // the clock found before for this target, checked, or a sweep (tck_cache.rs)
        let sys = dory_probe::doctor::clk_sys(&mut o.j.runner)?;
        let mut w = dory_probe::tck_cache::Where::for_probe(&mut o.j.runner)?;
        let mut t = dbg::E200Target { o: Some(o), clk_sys: sys, idcode: id, halted_running: false };
        let tid = t.id(id)?;
        let c = dory_probe::tck_cache::choose(&mut t, &mut w, dory_probe::tck_cache::Kind::E200, &tid, flag(args, "--rescan"), khz_mode(args) == Khz::AutoThorough)?;
        crate::tck_cli::report(&c, flag(args, "--json"));
        o = t.o.take().unwrap();
    }
    Ok((o, id))
}

/// The probe, flushed, in JTAG at `--khz`, the OnCE not yet attached
fn engine(args: &[String]) -> Result<EngineJtag<UsbProbe, DoryIface>, Error> {
    let serial = value(args, "--probe");
    // a script left running by an earlier host would share the wire (as main.rs's connect)
    let mut iface = DoryIface::open(serial)?;
    iface.request(&[0x02])?;
    std::thread::sleep(Duration::from_millis(50));
    while iface.recv(Duration::from_millis(100)).is_ok() {}
    let mut dap = Dap::new(UsbProbe::open(serial)?);
    let _ = dap.disconnect();
    dap.connect(Port::Jtag)?;
    // auto: start at 1 MHz; connect() picks the clock once the OnCE is attached
    let khz: u32 = match khz_mode(args) {
        Khz::Fixed(k) => k,
        Khz::Auto | Khz::AutoThorough => dory_probe::tck::START_KHZ,
    };
    dap.swj_clock(khz * 1000)?;
    if flag(args, "--tlr") {
        dory_probe::jtag::reset_to_idle(&mut dap)?;
    }
    Ok(EngineJtag { dap, runner: iface, off: flag(args, "--slow") })
}

/// `--khz N`, `--khz auto`, or the JTAG default (dory_probe::tck::JTAG_DEFAULT)
fn khz_mode(args: &[String]) -> Khz {
    dory_probe::tck::parse_khz(value(args, "--khz"), dory_probe::tck::JTAG_DEFAULT).unwrap_or_else(|| usage())
}

fn finish(o: O) {
    let mut o = o;
    if o.redone > 0 {
        eprintln!("({} words went the slow way: the fast path saw a late or failed instruction)", o.redone);
    }
    let r = o.park().and_then(|_| o.release().map(|_| ()));
    if let Err(e) = r {
        die(e)
    }
}

/// Halt if running; true if this command did, so it resumes after
fn ensure_halted(o: &mut O) -> bool {
    if o.halted() {
        return false;
    }
    o.halt().unwrap_or_else(|e| die(e));
    true
}

fn done_with(mut o: O, was_running: bool) {
    if was_running {
        o.resume().unwrap_or_else(|e| die(e));
        println!("(the core was running: halted for this and resumed)");
    }
    finish(o)
}

fn print_cpuscr(c: &e200::Cpuscr) {
    println!(
        "pc {:#010x}  ir {:#010x}  msr {:#010x}  ctl {:#010x}{}  wbbr {:#010x} {:#010x}",
        c.pc,
        c.ir,
        c.msr,
        c.ctl,
        if c.ctl & e200::ctl::PCINV != 0 { " (PC/IR invalid)" } else { "" },
        c.wbbr_lo,
        c.wbbr_hi
    );
}

pub fn run(args: &[String]) {
    let json = flag(args, "--json");
    let sub = args.get(1).map(String::as_str).unwrap_or("");
    let pos = positional(args);
    if sub == "doctor" {
        return doctor(args, json);
    }
    let (mut o, idcode) = connect(args).unwrap_or_else(|e| die(e));
    match sub {
        "clocks" => {
            let secs: f64 = value(args, "--seconds").and_then(|x| x.parse().ok()).unwrap_or(1.0);
            let c = dbg::measure_clocks(&mut o, idcode, secs).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string(&c).unwrap());
            } else {
                let mhz = |h: u32| format!("{:.2} MHz", h as f64 / 1e6);
                println!("ME_GS {:#010x}, FMPLL_CR {:#010x}: the core runs on {}", c.me_gs, c.fmpll_cr, c.source);
                println!("measured (STM over {:.2} s): {}", c.seconds, mhz(c.measured_hz));
                if let Some(r) = c.from_registers_hz {
                    println!("from the registers, the crystal taken as {}: {}", mhz(c.fxosc_assumed_hz), mhz(r));
                }
                match c.fxosc_measured_hz {
                    Some(x) if c.disagrees => {
                        let round = (x + 500_000) / 1_000_000 * 1_000_000;
                        println!("crystal: measured {}, NOT the {} taken; set DORY_FXOSC_HZ={round} for this board", mhz(x), mhz(c.fxosc_assumed_hz));
                    }
                    Some(x) => println!("crystal: measured {}, agrees with the {} taken", mhz(x), mhz(c.fxosc_assumed_hz)),
                    None => println!("crystal: not in the clock path now (the core is on the FIRC), so not measured"),
                }
            }
            finish(o);
        }
        "break" | "watchpoint" => {
            let a = num(pos.first().unwrap_or_else(|| usage()));
            let r = if sub == "break" {
                dbg::set_break(&mut o, a).map(|k| format!("breakpoint {k} (IAC{k}) at {a:#010x}"))
            } else {
                let acc = if flag(args, "--read") { dbg::Access::Read } else if flag(args, "--write") { dbg::Access::Write } else { dbg::Access::Any };
                dbg::set_watch(&mut o, a, acc).map(|k| format!("watchpoint {k} (DAC{k}) on {acc:?} accesses at {a:#010x}"))
            };
            println!("{}", r.unwrap_or_else(|e| die(e)));
            println!("(kept by every dory e200 command until dory e200 clear, or a --tlr)");
            finish(o);
        }
        "clear" => {
            let a = pos.first().filter(|x| x.as_str() != "all").map(|x| num(x));
            let n = dbg::clear(&mut o, a).unwrap_or_else(|e| die(e));
            println!("{n} cleared");
            finish(o);
        }
        "breaks" => {
            let p = dbg::points(&mut o).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string(&p).unwrap());
            } else {
                for (k, a) in &p.breaks {
                    println!("breakpoint {k} (IAC{k}) {a}");
                }
                for (k, a, acc) in &p.watches {
                    println!("watchpoint {k} (DAC{k}) {a} on {acc:?}");
                }
                if p.breaks.is_empty() && p.watches.is_empty() {
                    println!("none");
                }
            }
            finish(o);
        }
        "wait" => {
            let secs: f64 = value(args, "--seconds").and_then(|x| x.parse().ok()).unwrap_or(10.0);
            match dbg::wait(&mut o, Duration::from_secs_f64(secs)).unwrap_or_else(|e| die(e)) {
                Some(st) => {
                    if json {
                        println!("{}", serde_json::to_string(&st).unwrap());
                    } else {
                        println!("halted at {:#010x}: {} (DBSR {:#010x})", st.pc, st.why.join(", "), st.dbsr);
                    }
                    finish(o);
                }
                None => {
                    println!("still running after {secs} s");
                    finish(o);
                    exit(1)
                }
            }
        }
        "faults" => {
            let was = ensure_halted(&mut o);
            let f = dbg::faults(&mut o).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string(&f).unwrap());
            } else {
                println!("pc {:#010x} ({}), msr {:#010x}", f.pc, dbg::region(f.pc), f.msr);
                println!("srr0 {:#010x} srr1 {:#010x}  csrr0 {:#010x} csrr1 {:#010x}", f.srr0, f.srr1, f.csrr0, f.csrr1);
                println!("esr {:#010x} [{}]  dear {:#010x}  mcsr {:#010x}  ivpr {:#010x}", f.esr, f.esr_bits.join(" "), f.dear, f.mcsr, f.ivpr);
                println!("RGM_FES {:#06x} RGM_DES {:#06x}: {}", f.rgm_fes, f.rgm_des, if f.resets.is_empty() { "no flags".to_string() } else { f.resets.join(", ") });
            }
            done_with(o, was);
        }
        "profile" => {
            let n: usize = value(args, "--samples").and_then(|x| x.parse().ok()).unwrap_or(200);
            let t = Instant::now();
            let (h, total) = dbg::profile(&mut o, n, Duration::from_millis(2)).unwrap_or_else(|e| die(e));
            let secs = t.elapsed().as_secs_f64();
            if json {
                println!("{}", serde_json::json!({"samples": total, "seconds": secs, "pcs": h.iter().map(|(p, c)| (format!("{p:#010x}"), c)).collect::<Vec<_>>()}));
            } else {
                println!("{total} PC samples in {secs:.2} s (each one halts the core for a few ms):");
                for (p, c) in h.iter().take(20) {
                    println!("  {p:#010x} {c:>6}  {:5.1}%  {}", 100.0 * *c as f64 / total as f64, dbg::region(*p));
                }
            }
            finish(o);
        }
        "capture" => {
            let a = num(pos.first().unwrap_or_else(|| usage()));
            let count: usize = value(args, "--count").and_then(|x| x.parse().ok()).unwrap_or(10);
            let secs: f64 = value(args, "--seconds").and_then(|x| x.parse().ok()).unwrap_or(5.0);
            let h = dbg::capture(&mut o, a, count, Duration::from_secs_f64(secs)).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string(&h).unwrap());
            } else {
                for x in &h {
                    println!("{:8.3} s  hit: pc={:#010x} lr={:#010x} [{a:#010x}] = {:#010x}", x.t_s, x.pc, x.lr, x.value);
                }
            }
            finish(o);
        }
        "sample" => {
            let addrs: Vec<u32> = pos.iter().map(|x| num(x)).collect();
            if addrs.is_empty() {
                usage()
            }
            let count: usize = value(args, "--count").and_then(|x| x.parse().ok()).unwrap_or(10);
            let ms: f64 = value(args, "--seconds").and_then(|x| x.parse::<f64>().ok()).map(|s| 1000.0 * s / count as f64).unwrap_or(100.0);
            let r = dbg::sample(&mut o, &addrs, Duration::from_secs_f64(ms / 1000.0), count).unwrap_or_else(|e| die(e));
            for (t, v) in r {
                println!("{t:8.3} s  {}", v.iter().map(|x| format!("{x:#010x}")).collect::<Vec<_>>().join("  "));
            }
            finish(o);
        }
        "id" => {
            let core_id = o.read32(e200::rs::JTAG_ID).unwrap_or_else(|e| die(e));
            let osr = o.status().unwrap_or_else(|e| die(e));
            let was = ensure_halted(&mut o);
            let m1 = o.read32_mem(e200::SIUL_MIDR1).unwrap_or_else(|e| die(e));
            let m2 = o.read32_mem(e200::SIUL_MIDR2).unwrap_or_else(|e| die(e));
            let pfcr0 = o.read32_mem(e200::PFLASH_PFCR0).unwrap_or_else(|e| die(e));
            let m = e200::decode_midr(m1, m2);
            if json {
                let v = serde_json::json!({"idcode": format!("{idcode:#010x}"), "part": dory_probe::jtag::known_part(idcode), "once_jtag_id": format!("{core_id:#010x}"), "osr": format!("{:#05x}", osr.0), "midr": m, "pfcr0": format!("{pfcr0:#010x}")});
                println!("{v}");
            } else {
                println!("JTAGC IDCODE {idcode:#010x} (PRN {}, design centre {:#x}, part {:#x}, manufacturer {:#x}){}", idcode >> 28, idcode >> 22 & 0x3F, idcode >> 12 & 0x3FF, idcode >> 1 & 0x7FF, dory_probe::jtag::known_part(idcode).map(|n| format!(": {n}")).unwrap_or_default());
                println!("OnCE JTAG ID {core_id:#010x}, OSR {osr}");
                println!("SIUL MIDR1 {m1:#010x} MIDR2 {m2:#010x}: {}, {}, {} KB flash{}, major mask {} minor mask {}", m.part, m.package, m.flash_kb, if m.data_flash { " + data flash" } else { "" }, m.major_mask, m.minor_mask);
                println!("PFLASH PFCR0 {pfcr0:#010x}");
            }
            done_with(o, was);
        }
        "status" => {
            let s = o.status().unwrap_or_else(|e| die(e));
            println!("IDCODE {idcode:#010x}  OSR {s}");
            if let Some(e) = o.entry {
                print_cpuscr(&e);
            }
            finish(o);
        }
        "halt" => {
            let e = o.halt().unwrap_or_else(|e| die(e));
            print_cpuscr(&e);
            finish(o);
        }
        "go" => {
            if !o.halted() {
                println!("already running");
            } else {
                o.resume().unwrap_or_else(|e| die(e));
                let s = o.status().unwrap_or_else(|e| die(e));
                println!("resumed (OSR {s})");
            }
            finish(o);
        }
        "step" => {
            let n: usize = pos.first().and_then(|x| x.parse().ok()).unwrap_or(1);
            ensure_halted(&mut o);
            for _ in 0..n {
                let c = o.step().unwrap_or_else(|e| die(e));
                print_cpuscr(&c);
            }
            finish(o);
        }
        "set-pc" => {
            let pc = num(pos.first().unwrap_or_else(|| usage()));
            ensure_halted(&mut o);
            o.set_pc(pc).unwrap_or_else(|e| die(e));
            println!("pc {pc:#010x} (a no-op at pc - 4 runs first, then fetch resumes at pc)");
            finish(o);
        }
        "regs" => {
            let was = ensure_halted(&mut o);
            let r = e200::read_core_regs(&mut o).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string(&r).unwrap());
            } else {
                print_cpuscr(&r.cpuscr);
                for row in 0..8 {
                    let line: Vec<String> = (0..4).map(|c| format!("r{:<2} {:#010x}", row * 4 + c, r.gpr[row * 4 + c])).collect();
                    println!("{}", line.join("  "));
                }
                println!("cr {:#010x}  lr {:#010x}  ctr {:#010x}  xer {:#010x}", r.cr, r.lr, r.ctr, r.xer);
                println!("srr0 {:#010x}  srr1 {:#010x}  esr {:#010x}  pvr {:#010x}  svr {:#010x}", r.srr0, r.srr1, r.esr, r.pvr, r.svr);
            }
            done_with(o, was);
        }
        "peek" => {
            let a = num(pos.first().unwrap_or_else(|| usage()));
            let n: usize = pos.get(1).and_then(|x| x.parse().ok()).unwrap_or(1);
            let was = ensure_halted(&mut o);
            let w = o.read_words(a & !3, n).unwrap_or_else(|e| die(e));
            for (i, x) in w.iter().enumerate() {
                println!("{:#010x}: {x:#010x}", (a & !3) + 4 * i as u32);
            }
            done_with(o, was);
        }
        "poke" => {
            let a = num(pos.first().unwrap_or_else(|| usage()));
            let vals: Vec<u32> = pos[1..].iter().map(|x| num(x)).collect();
            if vals.is_empty() {
                usage()
            }
            let was = ensure_halted(&mut o);
            o.write_words(a, &vals).unwrap_or_else(|e| die(e));
            let back = o.read_words(a, vals.len()).unwrap_or_else(|e| die(e));
            for (i, x) in back.iter().enumerate() {
                println!("{:#010x}: {x:#010x}{}", a + 4 * i as u32, if *x != vals[i] { format!(" (wrote {:#010x})", vals[i]) } else { String::new() });
            }
            done_with(o, was);
        }
        "read" => {
            let a = num(pos.first().unwrap_or_else(|| usage()));
            let n: usize = pos.get(1).and_then(|x| x.parse().ok()).unwrap_or_else(|| usage());
            let was = ensure_halted(&mut o);
            let t = Instant::now();
            let b = o.read_bytes(a, n).unwrap_or_else(|e| die(e));
            let secs = t.elapsed().as_secs_f64();
            match value(args, "--out") {
                Some(f) => {
                    std::fs::write(f, &b).unwrap_or_else(|e| {
                        eprintln!("dory e200: {f}: {e}");
                        exit(1)
                    });
                    println!("{n} bytes from {a:#010x} to {f} in {secs:.2} s ({:.0} B/s)", n as f64 / secs);
                }
                None => {
                    for (i, c) in b.chunks(16).enumerate() {
                        let hex: Vec<String> = c.iter().map(|x| format!("{x:02x}")).collect();
                        println!("{:#010x}: {}", a + 16 * i as u32, hex.join(" "));
                    }
                }
            }
            done_with(o, was);
        }
        "reset" => {
            if flag(args, "--halt") {
                let e = o.reset_halt(Duration::from_millis(20)).unwrap_or_else(|e| die(e));
                println!("reset into debug mode");
                print_cpuscr(&e);
            } else {
                o.reset_run(Duration::from_millis(20)).unwrap_or_else(|e| die(e));
                std::thread::sleep(Duration::from_millis(20));
                let s = o.status().unwrap_or_else(|e| die(e));
                println!("reset, running (OSR {s})");
            }
            finish(o);
        }
        "load" => {
            let path = pos.first().unwrap_or_else(|| usage());
            let at = num(value(args, "--at").unwrap_or_else(|| usage()));
            let bytes = std::fs::read(path).unwrap_or_else(|e| {
                eprintln!("dory e200: {path}: {e}");
                exit(1)
            });
            let words: Vec<u32> = bytes.chunks(4).map(|c| {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                u32::from_be_bytes(w)
            }).collect();
            let was = ensure_halted(&mut o);
            let t = Instant::now();
            o.write_words(at, &words).unwrap_or_else(|e| die(e));
            let ws = t.elapsed().as_secs_f64();
            let t = Instant::now();
            let back = o.read_words(at, words.len()).unwrap_or_else(|e| die(e));
            let rs = t.elapsed().as_secs_f64();
            if back != words {
                let k = back.iter().zip(&words).position(|(a, b)| a != b).unwrap_or(0);
                eprintln!("dory e200: {:#010x} reads {:#010x}, wrote {:#010x}", at + 4 * k as u32, back[k], words[k]);
                exit(1)
            }
            println!(
                "{} bytes at {at:#010x}: written in {ws:.2} s ({:.0} B/s), read back in {rs:.2} s ({:.0} B/s), same{}",
                bytes.len(),
                bytes.len() as f64 / ws,
                bytes.len() as f64 / rs,
                if o.redone > 0 { format!(" ({} word(s) the fast path couldn't vouch for, read again slowly)", o.redone) } else { String::new() }
            );
            done_with(o, was);
        }
        "run-ram" => {
            let path = pos.first().unwrap_or_else(|| usage());
            let at = num(value(args, "--at").unwrap_or_else(|| usage()));
            let entry = value(args, "--entry").map(num).unwrap_or(at);
            let bytes = std::fs::read(path).unwrap_or_else(|e| {
                eprintln!("dory e200: {path}: {e}");
                exit(1)
            });
            let words: Vec<u32> = bytes.chunks(4).map(|c| {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                u32::from_be_bytes(w)
            }).collect();
            ensure_halted(&mut o);
            if flag(args, "--swt-off") {
                let cr = e200::swt_off(&mut o).unwrap_or_else(|e| die(e));
                println!("SWT off (SWT_CR {cr:#010x})");
            }
            let t = Instant::now();
            o.write_words(at, &words).unwrap_or_else(|e| die(e));
            let back = o.read_words(at, words.len()).unwrap_or_else(|e| die(e));
            if back != words {
                eprintln!("dory e200: {path} didn't read back at {at:#010x}");
                exit(1)
            }
            println!("{} bytes at {at:#010x}, read back ({:.2} s)", bytes.len(), t.elapsed().as_secs_f64());
            match value(args, "--stop") {
                Some(s) => {
                    let stop = num(s);
                    let secs: f64 = value(args, "--seconds").and_then(|x| x.parse().ok()).unwrap_or(2.0);
                    let h = o.run_until(entry, stop, Duration::from_secs_f64(secs)).unwrap_or_else(|e| die(e));
                    println!("ran from {entry:#010x}, halted at the stop");
                    print_cpuscr(&h);
                }
                None => {
                    o.set_pc(entry).unwrap_or_else(|e| die(e));
                    o.resume().unwrap_or_else(|e| die(e));
                    println!("running from {entry:#010x}");
                }
            }
            finish(o);
        }
        "stub" => {
            let path = value(args, "--image").unwrap_or_else(|| usage());
            let img: dory_probe::stub::Image = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| {
                eprintln!("dory e200 stub: {path}: {e}");
                exit(1)
            }))
            .unwrap_or_else(|e| {
                eprintln!("dory e200 stub: {path}: {e}");
                exit(1)
            });
            ensure_halted(&mut o);
            let t = Instant::now();
            e200::load_stub(&mut o, &img).unwrap_or_else(|e| die(e));
            println!("{}: {} bytes at {:#010x} ({} ms)", img.part, img.bytes.len() / 2, img.load, t.elapsed().as_millis());
            for c in &pos {
                let mut it = c.split(':');
                let name = it.next().unwrap();
                let a: Vec<u32> = it.map(|x| match x.strip_prefix("0x") {
                    Some(h) => u32::from_str_radix(h, 16).unwrap_or_else(|_| usage()),
                    None => x.parse().unwrap_or_else(|_| usage()),
                }).collect();
                let t = Instant::now();
                match e200::call_stub(&mut o, &img, name, &a, Duration::from_secs(2)) {
                    Ok(r) => println!("  {c} -> {r:#010x} ({r}) in {} ms", t.elapsed().as_millis()),
                    Err(e) => {
                        println!("  {c}: {e}");
                        finish(o);
                        exit(1)
                    }
                }
            }
            finish(o);
        }
        "trace" => {
            use dory_probe::e200_trace as tr;
            let path = pos.first().unwrap_or_else(|| usage());
            let out = value(args, "--out").unwrap_or_else(|| usage());
            let opts = tr::Opts::from_args(args, path, num).unwrap_or_else(|e| {
                eprintln!("dory e200 trace: {e}");
                exit(2)
            });
            let r = tr::run(&mut o, &opts).unwrap_or_else(|e| die(e));
            let khz = o.j.dap.hz / 1000;
            let doc = tr::document(&opts, &r, path, value(args, "--probe").unwrap_or(""), khz);
            std::fs::write(out, serde_json::to_string_pretty(&doc).unwrap()).unwrap_or_else(|e| {
                eprintln!("dory e200 trace: {out}: {e}");
                exit(1)
            });
            println!("{} steps recorded to {out}: {} ({:.1} ms a step{})", r.steps.len() - 1, r.stop, r.ms_per_step, if r.slow_reads > 0 { format!(", {} state reads the slow way", r.slow_reads) } else { String::new() });
            println!("(the part was reset and left running)");
            finish(o);
        }
        _ => usage(),
    }
}

fn usage() -> ! {
    eprintln!("usage:\n{USAGE}");
    exit(2)
}

/// `dory flash-mpc56 ...` (flash_mpc56.rs)
pub fn run_flash(args: &[String]) {
    use dory_probe::flash_mpc56 as fm;
    // 1 MHz TCK unless asked (the owner, 2026-11-30: other boards may differ); --khz auto finds one
    let json = flag(args, "--json");
    let sub = args.get(1).map(String::as_str).unwrap_or("");
    let pos = positional(args);
    let (mut o, _) = connect(args).unwrap_or_else(|e| die(e));
    let fresh = |o: &mut O| {
        if flag(args, "--no-reset") {
            ensure_halted(o);
        } else {
            o.reset_halt(Duration::from_millis(20)).unwrap_or_else(|e| die(e));
        }
        let cr = e200::swt_off(o).unwrap_or_else(|e| die(e));
        if !json {
            println!("core halted at reset, SWT off (SWT_CR {cr:#010x})");
        }
    };
    let file = |p: &str| -> Vec<u8> {
        std::fs::read(p).unwrap_or_else(|e| {
            eprintln!("dory flash-mpc56: {p}: {e}");
            exit(1)
        })
    };
    match sub {
        "info" => {
            let was = ensure_halted(&mut o);
            let mut out = vec![];
            for m in [fm::cflash(), fm::dflash()] {
                let r = fm::read_regs(&mut o, &m).unwrap_or_else(|e| die(e));
                let locked: Vec<u32> = m.sectors.iter().filter(|s| m.locked(&r, s)).map(|s| s.n).collect();
                if !json {
                    println!("{} (registers {:#010x}): MCR {:#010x} LML {:#010x} HBL {:#010x} SLL {:#010x} LMS {:#010x} HBS {:#010x}", m.name, m.regs, r.mcr, r.lml, r.hbl, r.sll, r.lms, r.hbs);
                    println!("  locked sectors {locked:?} of 0..{}; shadow/test lock (TSLK) {}; DONE {} PEG {}{}", m.sectors.len() - 1, if (r.lml | r.sll) & fm::LML_TSLK != 0 { "set" } else { "CLEAR" }, r.mcr & fm::MCR_DONE != 0, r.mcr & fm::MCR_PEG != 0, if r.mcr & (fm::MCR_PGM | fm::MCR_ERS | fm::MCR_EHV) != 0 { "; an operation is selected" } else { "" });
                }
                out.push(serde_json::json!({"module": m.name, "regs": r, "locked": locked}));
            }
            let pf = o.read_words(0xC3F8_801C, 2).unwrap_or_else(|e| die(e));
            // ERR006620: BKn_APC (bits 0-4) must equal BKn_RWSC (bits 10-14); 0x18C780ED is 3 and 3
            let apc_rwsc = |v: u32| (v >> 27 & 0x1F, v >> 17 & 0x1F);
            let bad: Vec<usize> = pf.iter().enumerate().filter(|(_, v)| apc_rwsc(**v).0 != apc_rwsc(**v).1).map(|(i, _)| i).collect();
            if json {
                println!("{}", serde_json::json!({"modules": out, "pfcr0": format!("{:#010x}", pf[0]), "pfcr1": format!("{:#010x}", pf[1]), "err006620": bad}));
            } else {
                println!("PFCR0 {:#010x} PFCR1 {:#010x}: APC/RWSC {:?} {:?}{}", pf[0], pf[1], apc_rwsc(pf[0]), apc_rwsc(pf[1]), if bad.is_empty() { " (equal: ECC reporting on, ERR006620)" } else { " DIFFER: ERR006620, flash ECC reporting is off" });
            }
            done_with(o, was);
        }
        "write" => {
            let path = pos.first().unwrap_or_else(|| usage());
            let at = num(value(args, "--at").unwrap_or_else(|| usage()));
            let img = file(path);
            let allow = allow(args);
            if let Err(e) = fm::check_range_allow(at, img.len() as u32, allow) {
                eprintln!("dory flash-mpc56: {e}");
                exit(2)
            }
            fresh(&mut o);
            show_shadow(&mut o, at, &img, json);
            let t = Instant::now();
            let r = fm::flash_with(&mut o, at, &img, fm::Opts { read_verify: flag(args, "--read-verify"), allow }).unwrap_or_else(|e| die(e));
            let secs = t.elapsed().as_secs_f64();
            if json {
                println!("{}", serde_json::json!({"report": r, "seconds": secs}));
            } else {
                println!("{}: {} bytes at {at:#010x} in {secs:.1} s", r.module, img.len());
                println!("  sectors: same {:?}, erased {:?}, programmed {:?} ({} bytes not blank)", r.sectors_same, r.sectors_erased, r.sectors_programmed, r.bytes_programmed);
                println!("  read {:.2} s (partial sectors {:?}), target CRCs {:.2} s, erase {:?} s, buffer loads {:.2} s, programming {:.2} s{}", r.read_s, r.sectors_read, r.crc_s, r.erase_s.iter().map(|(n, s)| format!("{n}:{s:.3}")).collect::<Vec<_>>(), r.load_s, r.program_s, if r.verify_s > 0.0 { format!(", read-back {:.2} s", r.verify_s) } else { String::new() });
                let whole = r.shadow.is_some() || r.module.contains("TestFlash");
                println!("  verified ({}){}", if whole { "every byte read back" } else if r.verify_s > 0.0 { "target CRC-32 per sector and every byte read back" } else { "target CRC-32 per sector" }, if flag(args, "--reset-after") { "" } else { "; the core is halted (to run it: dory e200 set-pc ADDR, dory e200 go)" });
            }
            reset_after(&mut o, args, json);
            finish(o);
        }
        "verify" => {
            let path = pos.first().unwrap_or_else(|| usage());
            let at = num(value(args, "--at").unwrap_or_else(|| usage()));
            let img = file(path);
            let was = ensure_halted(&mut o);
            let t = Instant::now();
            let got = o.read_bytes(at, img.len()).unwrap_or_else(|e| die(e));
            let secs = t.elapsed().as_secs_f64();
            match got.iter().zip(&img).position(|(a, b)| a != b) {
                None => println!("{} bytes at {at:#010x} match {path} ({secs:.1} s, {:.0} B/s)", img.len(), img.len() as f64 / secs),
                Some(k) => {
                    println!("{:#010x} reads {:#04x}, {path} has {:#04x}", at + k as u32, got[k], img[k]);
                    done_with(o, was);
                    exit(1)
                }
            }
            done_with(o, was);
        }
        "crc" => {
            // the target's CRC-32 of a range (the routine in SRAM), against a file's if one is given
            let at = num(value(args, "--at").unwrap_or_else(|| usage()));
            let len: u32 = pos.first().and_then(|x| x.parse().ok()).unwrap_or_else(|| usage());
            let was = ensure_halted(&mut o);
            // the routine runs for seconds on a big range: longer than the SWT's period
            e200::swt_off(&mut o).unwrap_or_else(|e| die(e));
            let t = Instant::now();
            let c = fm::target_crc_range(&mut o, at, len).unwrap_or_else(|e| die(e));
            let secs = t.elapsed().as_secs_f64();
            print!("CRC-32 of {len} bytes at {at:#010x} on the target: {c:#010x} ({secs:.2} s)");
            if let Some(f) = value(args, "--file") {
                let b = file(f);
                let fc = fm::crc32(&b[..(len as usize).min(b.len())]);
                println!("; {f}: {fc:#010x} {}", if fc == c { "SAME" } else { "DIFFERENT" });
                if fc != c {
                    done_with(o, was);
                    exit(1)
                }
            } else {
                println!();
            }
            done_with(o, was);
        }
        "erase" if pos.first().map(String::as_str) == Some("cflash") && pos.get(1).map(String::as_str) == Some("shadow") => {
            // the whole shadow sector, its censorship words with it: written as all ones through flash_with,
            // so the same flags and checks apply (all ones is RM Table 5-4's lockout state)
            let img = vec![0xFFu8; fm::SHADOW_SIZE as usize];
            let allow = allow(args);
            if let Err(e) = fm::check_range_allow(fm::SHADOW, fm::SHADOW_SIZE, allow) {
                eprintln!("dory flash-mpc56: {e}");
                exit(2)
            }
            fresh(&mut o);
            show_shadow(&mut o, fm::SHADOW, &img, json);
            let r = fm::flash_with(&mut o, fm::SHADOW, &img, fm::Opts { read_verify: false, allow }).unwrap_or_else(|e| die(e));
            println!("shadow sector: {}", if r.sectors_erased.is_empty() { "already blank" } else { "erased, reads blank" });
            reset_after(&mut o, args, json);
            finish(o);
        }
        "erase" => {
            let m = match pos.first().map(String::as_str) {
                Some("cflash") => fm::cflash(),
                Some("dflash") => fm::dflash(),
                _ => usage(),
            };
            let ns: Vec<u32> = pos[1..].iter().map(|x| x.parse().unwrap_or_else(|_| usage())).collect();
            if ns.is_empty() {
                usage()
            }
            let sectors = fm::sectors_by_number(&m, &ns).unwrap_or_else(|e| {
                eprintln!("dory flash-mpc56: {e}");
                exit(2)
            });
            fresh(&mut o);
            let r = fm::erase(&mut o, &m, &sectors).unwrap_or_else(|e| die(e));
            for (n, s) in r {
                println!("{} sector {n} erased in {s:.3} s, reads blank", m.name);
            }
            reset_after(&mut o, args, json);
            finish(o);
        }
        _ => usage(),
    }
}

fn allow(args: &[String]) -> dory_probe::flash_mpc56::Allow {
    dory_probe::flash_mpc56::Allow {
        shadow: flag(args, "--shadow"),
        censorship: flag(args, "--i-understand-censorship"),
        otp: flag(args, "--i-understand-otp"),
        lockout: flag(args, "--i-accept-debug-lockout"),
    }
}

/// Before a write that reaches the shadow sector: the censorship state now and after it, in RM Table 5-4's
/// terms, and whether the sector is erased (flash_with refuses what the flags don't cover)
fn show_shadow(o: &mut O, at: u32, img: &[u8], json: bool) {
    use dory_probe::flash_mpc56 as fm;
    if let Some(c) = fm::shadow_change(o, at, img).unwrap_or_else(|e| die(e)) {
        if json {
            println!("{}", serde_json::json!({"shadow_change": c}));
        } else {
            println!("shadow sector, censorship words now:  {}", c.before.describe());
            println!("               after this write:      {}{}", c.after.describe(), if c.before == c.after { " (unchanged)" } else { "  <- CHANGED" });
            println!("               {}", if c.erases { "the sector is ERASED and programmed whole, its censorship words with it" } else { "new data only in erased double words: programmed in place, no erase" });
            if !c.before.debug_open() {
                // read over JTAG just now, so whatever the RM says of these words isn't in force on this part
                println!("               (the RM's reading of the words now; JTAG is open on this part all the same, as on the TRK-MPC5606B with them erased: G6773)");
            }
        }
    }
}

/// `--reset-after`: a reset with the core running (the lock enables clear, G6779); with J17 at FAB the
/// core starts in the BAM, not the image
fn reset_after(o: &mut O, args: &[String], json: bool) {
    if !flag(args, "--reset-after") {
        return;
    }
    o.reset_run(Duration::from_millis(20)).unwrap_or_else(|e| die(e));
    std::thread::sleep(Duration::from_millis(20));
    let s = o.status().unwrap_or_else(|e| die(e));
    if !json {
        println!("reset, running (OSR {s})");
    }
}

fn doctor(args: &[String], json: bool) {
    let khz: u32 = value(args, "--khz").and_then(|v| v.parse().ok()).unwrap_or(1000);
    let j = engine(args).unwrap_or_else(|e| {
        println!("probe: {e}");
        exit(1)
    });
    let (mut checks, mut o) = dbg::doctor(j, khz);
    // the speed finder (dory tck-scan), two repeats a step: what --khz auto would pick
    if let Some(mut x) = o.take() {
        let sys = dory_probe::doctor::clk_sys(&mut x.j.runner);
        let r = sys.and_then(|sys| dbg::tck_sweep(x, sys, &dory_probe::tck::STEPS_KHZ, 2, 4096, dbg::TCK_RAM));
        match r {
            Ok((s, mut back)) => {
                let _ = back.j.dap.swj_clock(khz * 1000);
                checks.push(dbg::Check { check: "tck", status: if s.chosen_khz.is_some() { "ok" } else { "fail" }, detail: format!("{} (--khz auto would use it; this run stays at {khz} kHz)", s.summary()) });
                o = Some(back);
            }
            Err(e) => checks.push(dbg::Check { check: "tck", status: "fail", detail: format!("the speed sweep: {e}") }),
        }
    }
    if json {
        println!("{}", serde_json::to_string(&checks).unwrap());
    } else {
        for (i, c) in checks.iter().enumerate() {
            println!("{}. {:<10} {:<4}  {}", i + 1, c.check, c.status, c.detail);
        }
    }
    if let Some(o) = o {
        finish(o);
    }
    if checks.iter().any(|c| c.status == "fail") {
        exit(1)
    }
}
