//! `dory` commands for Cortex-M run control, the ROM table, the STM32F4 option bytes, the IR instruction probe and
//! `check`. Kept apart from main.rs so the dispatch there is one line each.

use crate::{connect, die, flag, hex, usage, value};
use dory_probe::cortexm::{self, read32};
use dory_probe::dap::Error;
use dory_probe::runctl::{self, Access};
use std::process::exit;
use std::time::Duration;

pub const USAGE: &str = "       dory regs | step [N] | why | cont [--seconds S] | reset [--halt] [--pin]
       dory bp ADDR.. | bp --list | bp --clear [ADDR]     (FPB breakpoints)
       dory wp ADDR [--size N] [--read | --write | --rw] | wp --list | wp --clear [ADDR]   (DWT watchpoints)
       dory rom [--json]      (each MEM-AP's ROM table, walked)
       dory ob [--json]       (STM32F4 option bytes and flash size, read only)
       dory reboot            (the probe restarts its own firmware: a watchdog reboot, no reflash)
       dory check [--list F [--walk] [--against GOOD]] [--bsdl F | --map M] [--target K] [--samples N] [--syms F] [--json]   (a board's quick status with no test; Cortex-M or e200)";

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

