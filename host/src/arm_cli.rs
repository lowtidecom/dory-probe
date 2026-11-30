//! `dory` commands for Cortex-M run control, the ROM table, the STM32F4 option bytes, the IR instruction probe and
//! `check`. Kept apart from main.rs so the dispatch there is one line each.

use crate::{connect, connect_jtag, die, flag, hex, usage, value};
use dory_probe::cortexm::{self, read32};
use dory_probe::dap::{Dap, Error};
use dory_probe::runctl::{self, Access};
use dory_probe::usb::UsbProbe;
use std::process::exit;
use std::time::Duration;

pub const USAGE: &str = "       dory regs | step [N] | why | cont [--seconds S] | reset [--halt] [--pin]
       dory bp ADDR.. | bp --list | bp --clear [ADDR]     (FPB breakpoints)
       dory wp ADDR [--size N] [--read | --write | --rw] | wp --list | wp --clear [ADDR]   (DWT watchpoints)
       dory rom [--json]      (each MEM-AP's ROM table, walked)
       dory ob [--json]       (STM32F4 option bytes and flash size, read only)
       dory bs ir --bsdl F [--dp-bsdl F] [--index N --irs A,B] [--max N] [--json]   (each documented instruction's register length)
       dory reboot            (the probe restarts its own firmware: a watchdog reboot, no reflash)
       dory check [--list F [--walk] [--against GOOD]] [--bsdl F] [--samples N] [--syms F] [--json]   (a board's quick status with no test)";

pub const COMMANDS: &[&str] = &["regs", "step", "why", "cont", "reset", "bp", "wp", "rom", "ob", "check", "reboot"];

fn ok<T>(r: Result<T, Error>) -> T {
    r.unwrap_or_else(|e| die(e))
}

fn seconds(args: &[String], default: f64) -> Duration {
    Duration::from_secs_f64(value(args, "--seconds").map(|s| s.parse().unwrap_or_else(|_| usage())).unwrap_or(default))
}

fn print_stop(s: &runctl::Stop) {
    println!("halted at pc {:#010x}: {}", s.pc, if s.reasons.is_empty() { "no reason in DFSR".to_string() } else { s.reasons.join(", ") });
}

/// Addresses on the command line after the subcommand, up to the first flag
fn addrs(args: &[String]) -> Vec<u32> {
    args[1..].iter().take_while(|a| !a.starts_with("--")).map(|a| hex(a)).collect()
}

pub fn run(args: &[String]) {
    let json = flag(args, "--json");
    match args[0].as_str() {
        "regs" => {
            let (mut dap, _) = ok(connect(args));
            let was_running = ok(read32(&mut dap, cortexm::DHCSR)) & cortexm::S_HALT == 0;
            if was_running {
                ok(cortexm::halt(&mut dap));
            }
            let regs = ok(runctl::read_regs(&mut dap));
            if was_running {
                ok(cortexm::resume(&mut dap));
            }
            if json {
                let m: serde_json::Map<String, serde_json::Value> = regs.iter().map(|(n, v)| (n.to_string(), format!("{v:#010x}").into())).collect();
                println!("{}", serde_json::Value::Object(m));
            } else {
                for (n, v) in &regs {
                    println!("{n:>5} {v:#010x}");
                }
                if was_running {
                    println!("(the core was running: halted for the read, then resumed)");
                }
            }
        }
        "step" => {
            let n: u32 = args.get(1).filter(|a| !a.starts_with("--")).map(|a| a.parse().unwrap_or_else(|_| usage())).unwrap_or(1);
            let (mut dap, _) = ok(connect(args));
            if ok(read32(&mut dap, cortexm::DHCSR)) & cortexm::S_HALT == 0 {
                ok(cortexm::halt(&mut dap));
            }
            for _ in 0..n {
                let pc = ok(runctl::step(&mut dap, !flag(args, "--ints")));
                println!("pc {pc:#010x}");
            }
        }
        "why" => {
            let (mut dap, _) = ok(connect(args));
            let d = ok(read32(&mut dap, cortexm::DHCSR));
            let dfsr = ok(read32(&mut dap, cortexm::DFSR)) & 0x1F;
            print!("core {}", runctl::core_state(d).join(", "));
            if d & cortexm::S_HALT != 0 {
                let pc = ok(cortexm::read_reg(&mut dap, cortexm::REG_PC));
                print!(" at pc {pc:#010x}");
            }
            println!("; DFSR {dfsr:#04x} {:?}", runctl::dfsr_names(dfsr));
            let bps = ok(runctl::breakpoints(&mut dap));
            let wps = ok(runctl::watchpoints(&mut dap));
            if !bps.is_empty() {
                println!("breakpoints: {}", bps.iter().map(|(_, a)| format!("{a:#010x}")).collect::<Vec<_>>().join(" "));
            }
            for w in wps {
                println!("watchpoint: {:#010x} {} bytes {:?}{}", w.addr, w.size, w.access, if w.matched { " (matched)" } else { "" });
            }
        }
        "cont" => {
            let (mut dap, _) = ok(connect(args));
            match ok(runctl::run_until_halt(&mut dap, seconds(args, 10.0))) {
                Some(s) => print_stop(&s),
                None => {
                    println!("still running after {:.1} s (left running)", seconds(args, 10.0).as_secs_f64());
                    exit(3)
                }
            }
        }
        "reset" => {
            let (mut dap, _) = ok(connect(args));
            if flag(args, "--pin") {
                // nRESET on the probe's pin (Dory GP1), with the vector catch set first when it should stop there
                if flag(args, "--halt") {
                    ok(cortexm::write32(&mut dap, cortexm::DHCSR, cortexm::DBGKEY | cortexm::C_DEBUGEN | cortexm::C_HALT));
                    let demcr = ok(read32(&mut dap, cortexm::DEMCR));
                    ok(cortexm::write32(&mut dap, cortexm::DEMCR, demcr | cortexm::VC_CORERESET));
                }
                ok(dap.set_reset(true));
                std::thread::sleep(Duration::from_millis(20));
                ok(dap.set_reset(false));
                std::thread::sleep(Duration::from_millis(20));
                ok(dory_probe::adi::scan_swd(&mut dap).map(|_| ()));
                if flag(args, "--halt") {
                    let st = ok(runctl::wait_halt(&mut dap, Duration::from_millis(500)));
                    let demcr = ok(read32(&mut dap, cortexm::DEMCR));
                    ok(cortexm::write32(&mut dap, cortexm::DEMCR, demcr & !cortexm::VC_CORERESET));
                    match st {
                        Some(s) => print_stop(&s),
                        None => println!("reset by the pin; no halt at the vector (the debug logic may have been reset with it)"),
                    }
                } else {
                    println!("reset by the pin, running");
                }
            } else if flag(args, "--halt") {
                ok(cortexm::reset_halt(&mut dap));
                let s = ok(runctl::stop_reason(&mut dap));
                print_stop(&s);
            } else {
                ok(cortexm::write32(&mut dap, cortexm::AIRCR, 0x05FA_0004));
                println!("SYSRESETREQ: reset, running");
            }
        }
        "bp" => {
            let (mut dap, _) = ok(connect(args));
            if flag(args, "--clear") {
                let a = value(args, "--clear").filter(|v| !v.starts_with("--")).map(hex);
                println!("{} cleared", ok(runctl::clear_breakpoints(&mut dap, a)));
            } else if flag(args, "--list") || addrs(args).is_empty() {
                let f = ok(runctl::fpb(&mut dap));
                println!("FPB version {}, {} code comparators, {}", f.rev + 1, f.code, if f.enabled { "on" } else { "off" });
                for (n, a) in ok(runctl::breakpoints(&mut dap)) {
                    println!("  {n}: {a:#010x}");
                }
            } else {
                for a in addrs(args) {
                    let n = ok(runctl::set_breakpoint(&mut dap, a));
                    println!("breakpoint at {a:#010x} (comparator {n})");
                }
            }
        }
        "wp" => {
            let (mut dap, _) = ok(connect(args));
            if flag(args, "--clear") {
                let a = value(args, "--clear").filter(|v| !v.starts_with("--")).map(hex);
                println!("{} cleared", ok(runctl::clear_watchpoints(&mut dap, a)));
            } else if flag(args, "--list") || addrs(args).is_empty() {
                println!("DWT, {} comparators", ok(runctl::dwt_count(&mut dap)));
                for w in ok(runctl::watchpoints(&mut dap)) {
                    println!("  {}: {:#010x} {} bytes {:?}{}", w.comparator, w.addr, w.size, w.access, if w.matched { " (matched)" } else { "" });
                }
            } else {
                let size: u32 = value(args, "--size").map(|v| v.parse().unwrap_or_else(|_| usage())).unwrap_or(4);
                let access = if flag(args, "--read") {
                    Access::Read
                } else if flag(args, "--rw") {
                    Access::ReadWrite
                } else {
                    Access::Write
                };
                for a in addrs(args) {
                    let n = ok(runctl::set_watchpoint(&mut dap, a, size, access));
                    println!("watchpoint on {size} bytes at {a:#010x}, {access:?} (comparator {n})");
                }
            }
        }
        "rom" => {
            let (mut dap, _) = ok(connect(args));
            let scan = ok(dory_probe::adi::scan_swd(&mut dap));
            let mut all = vec![];
            for ap in scan.aps.iter().filter(|a| (a.idr >> 13) & 0xF == 0x8) {
                all.push(ok(dory_probe::romtable::walk_ap(&mut dap, ap.index)));
            }
            if json {
                println!("{}", serde_json::to_string(&all).unwrap());
            } else {
                for r in &all {
                    println!("AP{} BASE {:#010x}{}", r.ap, r.base, if r.present { "" } else { " (no debug entry)" });
                    for c in &r.components {
                        println!("  {}", dory_probe::romtable::describe(c));
                    }
                }
            }
        }
        "ob" => {
            let (mut dap, _) = ok(connect(args));
            let o = ok(dory_probe::flash_f4::option_bytes(&mut dap));
            let kb = ok(dory_probe::flash_f4::flash_size_kb(&mut dap));
            let uid = ok(cortexm::read_words(&mut dap, 0x1FFF_7A10, 3));
            if json {
                println!("{}", serde_json::json!({"option_bytes": o, "flash_kb": kb, "uid": uid.iter().map(|w| format!("{w:#010x}")).collect::<Vec<_>>()}));
            } else {
                println!("FLASH_OPTCR {:#010x}, FLASH_OPTCR1 {:#010x} (read only: nothing here writes them)", o.optcr, o.optcr1);
                println!("  RDP {:#04x}: level {}", o.rdp, o.rdp_level);
                println!(
                    "  {}: {}",
                    if o.sprmod { "PCROP (SPRMOD 1)" } else { "write protection" },
                    if o.protected.is_empty() { "none".into() } else { format!("sectors {:?}", o.protected) }
                );
                println!("  BOR_LEV {} ({}), WDG_SW {}, nRST_STOP {}, nRST_STDBY {}, BFB2 {}, DB1M {}, OPTLOCK {}",
                    o.bor_lev, ["level 3", "level 2", "level 1", "off"][o.bor_lev as usize], o.wdg_sw as u8, o.nrst_stop as u8, o.nrst_stdby as u8, o.bfb2 as u8, o.db1m as u8, o.optlock as u8);
                println!("flash {kb} KB; unique ID {:08x} {:08x} {:08x}", uid[0], uid[1], uid[2]);
            }
        }
        "check" => crate::check_cli::run(args),
        "reboot" => {
            let t = std::time::Instant::now();
            let p = ok(dory_probe::usb::reboot(value(args, "--probe"), Duration::from_secs(10)));
            println!("{} rebooted and back in {:.1} s", p.serial.unwrap_or_default(), t.elapsed().as_secs_f64());
        }
        _ => usage(),
    }
}

/// `dory bs ir`: each documented instruction of the boundary-scan TAP (from its BSDL) and of the JTAG-DP (ADIv5's,
/// plus a second BSDL's with --dp-bsdl) loaded and its register measured
pub fn bs_ir(args: &[String]) {
    use dory_probe::bscan::{bsdl::Bsdl, BsTap, ChainPos, DrivePolicy, SwjNrst};
    use dory_probe::jtag_ir;
    let read_bsdl = |p: &str| {
        Bsdl::parse(&std::fs::read_to_string(p).unwrap_or_else(|e| {
            eprintln!("dory: {p}: {e}");
            exit(1)
        }))
        .unwrap_or_else(|e| {
            eprintln!("dory: {p}: {e:?}");
            exit(1)
        })
    };
    let bsdl = read_bsdl(value(args, "--bsdl").unwrap_or_else(|| usage()));
    let index: usize = value(args, "--index").and_then(|v| v.parse().ok()).unwrap_or(1);
    let irs: Vec<u8> = value(args, "--irs").map(|v| v.split(',').map(|x| x.parse().unwrap_or_else(|_| usage())).collect()).unwrap_or(vec![4, 5]);
    let max: usize = value(args, "--max").and_then(|v| v.parse().ok()).unwrap_or(1024);
    let ir_lens: Vec<usize> = irs.iter().map(|&x| x as usize).collect();
    let mut dap: Dap<UsbProbe> = ok(connect_jtag(args, &irs));
    // what APACC's tail reads is AP register 0x4 in bank 0: SELECT 0 first
    ok(dap.transfer(&[dory_probe::dap::Access::DpWrite(dory_probe::adi::DP_SELECT, 0)]).map(|_| ()));
    let bs_pos = ChainPos { index, ir_lens: ir_lens.clone() };
    let docs = jtag_ir::from_bsdl(&bsdl, "BSDL");
    let mut t = BsTap::new(bsdl.clone(), bs_pos.clone(), DrivePolicy::default()).unwrap_or_else(|e| {
        eprintln!("dory: {e:?}");
        exit(1)
    });
    let mut nrst = SwjNrst::new("NRST");
    let t0 = std::time::Instant::now();
    let bs_rows = ok(jtag_ir::probe(&mut dap, &bs_pos, &docs, max, Some((&mut t, &mut nrst))));
    let mut dp_rows = vec![];
    // the other TAPs: the JTAG-DP's ADIv5 instructions, and a second BSDL's if given (ST's CortexMx.bsd)
    for k in (0..ir_lens.len()).filter(|&k| k != index) {
        let pos = ChainPos { index: k, ir_lens: ir_lens.clone() };
        let mut docs = if ir_lens[k] == 4 { jtag_ir::adiv5_jtag_dp() } else { vec![] };
        if let Some(p) = value(args, "--dp-bsdl") {
            let b = read_bsdl(p);
            if b.instruction_length == ir_lens[k] {
                let more: Vec<_> = jtag_ir::from_bsdl(&b, "second BSDL").into_iter().filter(|d| !docs.iter().any(|x| x.opcode == d.opcode && x.name == d.name)).collect();
                docs.extend(more);
            }
        }
        dp_rows.push((k, ok(jtag_ir::probe::<UsbProbe>(&mut dap, &pos, &docs, max, None))));
    }
    ok(dory_probe::jtag::reset_to_idle(&mut dap));
    let secs = t0.elapsed().as_secs_f64();
    if json_out(args, &bs_rows, &dp_rows, index) {
        return;
    }
    let show = |tap: usize, rows: &[jtag_ir::Row], width: usize| {
        println!("TAP {tap} (IR {}):", ir_lens[tap]);
        for r in rows {
            let op = format!("{:0w$b}", r.doc.opcode, w = width);
            match (&r.measured, &r.skipped) {
                (_, Some(why)) => println!("  {op} {:8} {:9} {why}", r.doc.name, r.doc.register),
                (Some(m), _) => {
                    let cap = match m.capture.len() {
                        0 => String::new(),
                        1..=8 => format!(", captured {:#b}", m.capture_word()),
                        // DPACC/APACC capture the last result in 34:3 and the ACK in 2:0 (0b010 OK/FAULT, 0b001 WAIT)
                        35 => format!(", captured {:#011x} (ACK {:#05b})", m.capture_word(), m.capture_word() & 7),
                        n if n <= 64 => format!(", captured {:#0w$x}", m.capture_word(), w = n.div_ceil(4) + 2),
                        _ => String::new(),
                    };
                    let verdict = match r.agrees() {
                        Some(true) => "as documented".to_string(),
                        _ => format!("documented {}", r.doc.len.map(|n| n.to_string()).unwrap_or("?".into())),
                    };
                    println!(
                        "  {op} {:8} {:9} {} bits{cap}  ({verdict}; {})",
                        r.doc.name,
                        r.doc.register,
                        m.len.map(|n| n.to_string()).unwrap_or(format!(">{max}")),
                        r.doc.source
                    );
                }
                _ => {}
            }
        }
    };
    show(index, &bs_rows, ir_lens[index]);
    for (k, rows) in &dp_rows {
        show(*k, rows, ir_lens[*k]);
    }
    let n = bs_rows.iter().chain(dp_rows.iter().flat_map(|(_, r)| r.iter())).filter(|r| r.measured.is_some()).count();
    println!("{n} instructions measured in {secs:.2} s; only documented opcodes were loaded");
    if bs_rows.iter().any(|r| r.doc.name == "EXTEST" && r.measured.is_some()) {
        println!("(EXTEST held NRST low for the compliance pattern: the part was reset, and its firmware restarted after)");
    }
}

fn json_out(args: &[String], bs: &[dory_probe::jtag_ir::Row], dp: &[(usize, Vec<dory_probe::jtag_ir::Row>)], index: usize) -> bool {
    if !flag(args, "--json") {
        return false;
    }
    let mut taps = vec![serde_json::json!({"tap": index, "rows": bs})];
    for (k, r) in dp {
        taps.push(serde_json::json!({"tap": k, "rows": r}));
    }
    println!("{}", serde_json::Value::Array(taps));
    true
}
