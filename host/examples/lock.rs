//! Dory's lock from the bench, until the command table (session A) has `dory lock`:
//!   cargo run --example lock -- SERIAL status | show | set LEVEL [LIST] | raise LEVEL [LIST]
//! LIST: stm32f42x (the F429's hand-written list) or none. Raising needs the probe's button within 10 s.
use dory_probe::lock::{self, Level, List};
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: lock SERIAL status | show | set LEVEL [LIST] | raise LEVEL [LIST]");
        std::process::exit(2);
    }
    let mut d = dory_probe::usb::DoryIface::open(Some(&a[1])).unwrap_or_else(|e| {
        eprintln!("lock: {e}");
        std::process::exit(1)
    });
    let r = (|| -> Result<(), String> {
        match a[2].as_str() {
            "status" => {
                let s = lock::usb::status(&mut d).map_err(|e| e.to_string())?;
                println!("{}", s.words());
                if let Some(l) = s.last_refusal() {
                    println!("{l}");
                }
                if s.raise_state != 0 {
                    println!("last raise ({}): {}", s.raise_level.map(Level::name).unwrap_or("?"), ["none", "waiting for the button", "granted", "timed out (no press)", "the flash write failed"][s.raise_state.min(4) as usize]);
                }
            }
            "show" => {
                let s = lock::usb::show(&mut d).map_err(|e| e.to_string())?;
                println!("level {}, list {} (DPIDR {:#010x}), MEM-APs {:#04x}, TAR wrap {} B, raw JTAG {}, chain {:?}", s.level.map(Level::name).unwrap_or("?"), if s.has_list { s.name.as_str() } else { "none" }, s.dpidr, s.mem_ap_mask, 1u32 << if s.wrap_log2 == 0 { 10 } else { s.wrap_log2 }, if s.jtag_raw_ok { "allowed" } else { "refused" }, s.jtag_ir);
                for (b, n) in s.ranges {
                    println!("  {b:#010x} +{n:#x}");
                }
            }
            op @ ("set" | "raise") => {
                let level = a.get(3).and_then(|s| Level::parse(s)).ok_or("LEVEL: inspect, pintest, debug or full")?;
                let blob = match a.get(4).map(String::as_str) {
                    None | Some("none") => if level == Level::Full { vec![] } else { lock::no_list() },
                    Some(n) => List::by_name(n).ok_or(format!("no list called {n}"))?.encode(),
                };
                let st = lock::usb::change(&mut d, op == "raise", level, &blob).map_err(|e| e.to_string())?;
                if op == "set" {
                    println!("set {}: {}", level.name(), lock::set_words(st));
                    if st != 0 {
                        return Err("not set".into());
                    }
                    std::thread::sleep(Duration::from_millis(300));
                    let s = lock::usb::status(&mut d).map_err(|e| e.to_string())?;
                    println!("{}", s.words());
                } else {
                    if st != 0 {
                        return Err(format!("raise refused: {}", lock::set_words(st)));
                    }
                    println!("press the button on probe {} within 10 s (the LED blinks three times a second)", a[1]);
                    let t = Instant::now();
                    loop {
                        std::thread::sleep(Duration::from_millis(250));
                        let s = lock::usb::status(&mut d).map_err(|e| e.to_string())?;
                        if s.raise_state != 1 || t.elapsed() > Duration::from_secs(13) {
                            println!("raise: {}", ["none", "still waiting", "granted", "timed out: nobody pressed the button", "the flash write failed"][s.raise_state.min(4) as usize]);
                            println!("{}", s.words());
                            break;
                        }
                    }
                }
            }
            x => return Err(format!("unknown: {x}")),
        }
        Ok(())
    })();
    if let Err(e) = r {
        eprintln!("lock: {e}");
        std::process::exit(1);
    }
}
