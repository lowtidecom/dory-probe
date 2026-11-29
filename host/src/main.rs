//! `dory`: the probe on its own, with no chip model (dulse-design docs/141 §141.5).
//!
//!     dory list [--json]
//!     dory scan [--probe SERIAL | --fake] [--jtag-only | --swd-only] [--khz N] [--json]
//!     dory bootsel [--probe SERIAL] [--json]
//!     dory info [--probe SERIAL]
//!     dory pads [--probe SERIAL]
//!     dory read ADDR BYTES [--probe SERIAL] [--out FILE] [--khz N]
//!
//! `bootsel` restarts a running Dory into its boot ROM (BOOTSEL mode, with its UF2 drive), so it can
//! be reflashed without the button: scripts/reflash.ps1.
//! `--fake` runs against the simulated probe and target in src/fake.rs.

use dory::dap::Dap;
use dory::{fake, scan, topology_from_scan, Scan, ScanOptions};
use std::process::exit;

fn usage() -> ! {
    eprintln!("usage: dory list [--json]\n       dory scan [--probe SERIAL | --fake] [--jtag-only | --swd-only] [--khz N] [--json]
       dory bootsel [--probe SERIAL] [--json]\n       dory info | pads [--probe SERIAL]\n       dory read ADDR BYTES [--probe SERIAL] [--out FILE] [--khz N]");
    exit(2)
}

fn flag(args: &[String], f: &str) -> bool {
    args.iter().any(|a| a == f)
}

fn value<'a>(args: &'a [String], f: &str) -> Option<&'a str> {
    args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn print_scan(s: &Scan) {
    let p = &s.probe;
    let mut wires = vec![];
    if p.capabilities.swd {
        wires.push("swd");
    }
    if p.capabilities.jtag {
        wires.push("jtag");
    }
    println!("probe {} ({}), firmware {}, wires: {}", p.product, p.serial, p.firmware, wires.join(" "));
    match &s.jtag {
        None => println!("jtag: not scanned"),
        Some(Err(e)) => println!("jtag: {e}"),
        Some(Ok(c)) if c.tdo_stuck_low => println!("jtag: TDO reads all zeros (stuck low, or the target is unpowered)"),
        Some(Ok(c)) if c.taps.is_empty() => println!("jtag: no TAP answered"),
        Some(Ok(c)) => {
            let ids: Vec<String> = c
                .taps
                .iter()
                .map(|t| t.idcode.map(|i| format!("{i:#010x}")).unwrap_or_else(|| "BYPASS".into()))
                .collect();
            println!("jtag: {} TAP(s), nearest TDO first: {}", c.taps.len(), ids.join(", "));
            match &c.ir {
                None => println!("      IR length: not found"),
                Some(ir) => match ir.guess() {
                    Some(g) => println!(
                        "      IR {} bits in total, split {} (the only split the capture pattern allows; a model confirms it)",
                        ir.total,
                        g.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" + ")
                    ),
                    None => println!("      IR {} bits in total, {} possible splits: a model is needed", ir.total, ir.candidates.len()),
                },
            }
        }
    }
    match &s.swd {
        None => println!("swd:  not scanned"),
        Some(Err(e)) => println!("swd:  {e}"),
        Some(Ok(w)) => {
            println!("swd:  DPIDR {:#010x} (DPv{}, designer {:#05x}, rev {})", w.dpidr.raw, w.dpidr.version, w.dpidr.designer, w.dpidr.revision);
            if !w.powered_up {
                println!("      debug power-up not acknowledged: APs not read");
            }
            for ap in &w.aps {
                println!("      AP{} {} (IDR {:#010x})", ap.index, ap.kind, ap.idr);
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = flag(&args, "--json");
    match args.first().map(String::as_str) {
        Some("list") => match dory::usb::list() {
            Ok(found) => {
                if json {
                    let v: Vec<_> = found
                        .iter()
                        .map(|f| serde_json::json!({"vid": f.vendor_id, "pid": f.product_id, "product": f.product, "serial": f.serial}))
                        .collect();
                    println!("{}", serde_json::to_string(&v).unwrap());
                } else {
                    if found.is_empty() {
                        println!("no CMSIS-DAP probe attached");
                    }
                    for f in found {
                        println!("{:04x}:{:04x} {} {}", f.vendor_id, f.product_id, f.serial.as_deref().unwrap_or("(no serial)"), f.product);
                    }
                    for r in dory::usb::boot_roms().unwrap_or_default() {
                        println!("{:04x}:{:04x} {} (boot ROM: a Pico in BOOTSEL mode)", r.vendor_id, r.product_id, r.serial.as_deref().unwrap_or("(no serial)"));
                    }
                }
            }
            Err(e) => {
                eprintln!("dory: {e}");
                exit(1)
            }
        },
        Some("scan") => {
            let mut opts = ScanOptions::default();
            if flag(&args, "--jtag-only") {
                opts.swd = false;
            }
            if flag(&args, "--swd-only") {
                opts.jtag = false;
            }
            if let Some(k) = value(&args, "--khz") {
                opts.clock_hz = k.parse::<u32>().unwrap_or_else(|_| usage()) * 1000;
            }
            let result = if flag(&args, "--fake") {
                scan(&mut Dap::new(fake::FakeProbe::stm32f4_like()), opts)
            } else {
                match dory::usb::UsbProbe::open(value(&args, "--probe")) {
                    Ok(p) => {
                        let usb = p.found.clone();
                        scan(&mut Dap::new(p), opts).map(|mut s| {
                            dory::usb::fill_from_usb(&mut s.probe, &usb);
                            s
                        })
                    }
                    Err(e) => Err(e),
                }
            };
            match result {
                Ok(s) => {
                    if json {
                        let out = serde_json::json!({"scan": s, "topology": topology_from_scan(&s)});
                        println!("{}", serde_json::to_string(&out).unwrap());
                    } else {
                        print_scan(&s);
                    }
                }
                Err(e) => {
                    if json {
                        println!("{}", serde_json::json!({"error": e.to_string()}));
                    } else {
                        eprintln!("dory: {e}");
                    }
                    exit(1)
                }
            }
        }
        Some("info") => {
            let r = dory::usb::DoryIface::open(value(&args, "--probe")).and_then(|mut d| d.request(&[0x00]));
            match r {
                Ok(f) if f.len() >= 7 => {
                    println!(
                        "Dory engine v{}: script up to {} bytes, {} slots, {} byte response buffer",
                        f[1],
                        u16::from_le_bytes([f[2], f[3]]),
                        f[4],
                        u16::from_le_bytes([f[5], f[6]])
                    );
                    if f.len() >= 11 {
                        let id = u32::from_le_bytes([f[7], f[8], f[9], f[10]]);
                        println!("chip: SYSINFO CHIP_ID {id:#010x} (part {:#06x}, revision {})", (id >> 12) & 0xFFFF, id >> 28);
                    }
                }
                Ok(f) => {
                    eprintln!("dory: short INFO reply {f:02x?}");
                    exit(1)
                }
                Err(e) => {
                    eprintln!("dory: {e}");
                    exit(1)
                }
            }
        }
        // Each debug pin with Dory's pull-up, then its pull-down: a pin that follows Dory's pull has nothing
        // holding it; one that stays is held by the target (docs/142 §142.3 step 1)
        Some("pads") => {
            let r = dory::usb::DoryIface::open(value(&args, "--probe")).and_then(|mut d| {
                // GP8 and GP9: nothing of Dory's on them, the control (a pin nothing holds must follow both pulls)
                let mask: u32 = (1 << 1) | (1 << 2) | (1 << 3) | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9);
                let mut pads = |pull: u8| -> Result<u32, dory::dap::Error> {
                    let mut req = vec![0x03];
                    req.extend(mask.to_le_bytes());
                    req.push(pull);
                    req.extend(200u16.to_le_bytes());
                    let f = d.request(&req)?;
                    Ok(u32::from_le_bytes([f[1], f[2], f[3], f[4]]))
                };
                // Pull up, release and read; pull down, release and read. A pin nothing holds keeps the level
                // it was left at (its own capacitance); a pin the target holds goes back to the target's level.
                // Released, not fighting: the target's pulls (STM32 about 40 kOhm) and Dory's (about 50) are too
                // close for a tug of war to read cleanly.
                pads(1)?;
                let after_up = pads(0)?;
                pads(2)?;
                let after_down = pads(0)?;
                Ok((after_up, after_down))
            });
            match r {
                Ok((after_up, after_down)) => {
                    let mut held = 0;
                    for (pin, name) in [(1, "nRESET"), (2, "SWCLK/TCK"), (3, "SWDIO/TMS"), (6, "TDI"), (7, "TDO"), (8, "(control)"), (9, "(control)")] {
                        let (u, d) = ((after_up >> pin) & 1, (after_down >> pin) & 1);
                        let what = match (u, d) {
                            (1, 0) => "keeps what Dory left: nothing holds it (unconnected, or the target unpowered)",
                            (1, 1) => "the target holds it high",
                            (0, 0) => "the target holds it low",
                            _ => "goes opposite to what Dory left: oscillating or noisy",
                        };
                        if pin < 8 && u == d {
                            held += 1;
                        }
                        println!("GP{pin:<2} {name:10} after pull-up {u}, after pull-down {d}: {what}");
                    }
                    println!(
                        "{}",
                        if held == 0 {
                            "nothing holds any debug pin: check the target's power and GND before anything else"
                        } else {
                            "an STM32 in its reset state holds SWDIO/TMS and TDI high, SWCLK/TCK low, and NRST high"
                        }
                    );
                }
                Err(e) => {
                    eprintln!("dory: {e}");
                    exit(1)
                }
            }
        }
        // A fast read through the engine: SWD connect, then block reads of up to 254 words, split at 1 KB
        Some("read") => {
            let parse = |s: &str| u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap_or_else(|_| usage());
            let addr = parse(args.get(1).map(String::as_str).unwrap_or_else(|| usage()));
            let bytes: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or_else(|| usage());
            let khz: u32 = value(&args, "--khz").map(|k| k.parse().unwrap_or_else(|_| usage())).unwrap_or(4000);
            let serial = value(&args, "--probe");
            let t0 = std::time::Instant::now();
            let r = (|| -> Result<Vec<u8>, dory::dap::Error> {
                // connect and power up through CMSIS-DAP, as `dory scan` does
                let mut dap = Dap::new(dory::usb::UsbProbe::open(serial)?);
                dap.swj_clock(khz * 1000)?;
                dory::adi::scan_swd(&mut dap)?;
                drop(dap);
                let mut d = dory::usb::DoryIface::open(serial)?;
                let mut s = dory::engine::Script::new();
                dory::engine::read_script(&mut s, 0, addr, bytes.div_ceil(4), false);
                let f = d.request(&[&[0x01u8][..], &s.0].concat())?;
                if f.get(1) != Some(&0) {
                    return Err(dory::dap::Error::Transport(format!("script refused: {f:02x?}")));
                }
                let mut out = vec![];
                loop {
                    match dory::engine::decode(&d.recv(std::time::Duration::from_secs(10))?) {
                        Some(dory::engine::Event::Record { data, .. }) => {
                            for w in dory::engine::block_words(&data)? {
                                out.extend(w.to_le_bytes());
                            }
                        }
                        Some(dory::engine::Event::Done { reason, .. }) => {
                            if reason != 0 {
                                return Err(dory::dap::Error::Transport(format!("script ended: {}", dory::engine::done_reason(reason))));
                            }
                            break;
                        }
                        None => {}
                    }
                }
                out.truncate(bytes as usize);
                Ok(out)
            })();
            match r {
                Ok(data) => {
                    let secs = t0.elapsed().as_secs_f64();
                    eprintln!("read {} bytes at {:#010x} in {:.3} s ({:.0} KB/s, SWD {} kHz)", data.len(), addr, secs, data.len() as f64 / 1024.0 / secs, khz);
                    if let Some(f) = value(&args, "--out") {
                        std::fs::write(f, &data).unwrap_or_else(|e| {
                            eprintln!("dory: {f}: {e}");
                            exit(1)
                        });
                    } else {
                        for (i, c) in data.chunks(16).enumerate() {
                            println!("{:08x}: {}", addr as usize + i * 16, c.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
                        }
                    }
                }
                Err(e) => {
                    eprintln!("dory: {e}");
                    exit(1)
                }
            }
        }
        Some("bootsel") => match dory::usb::bootsel(value(&args, "--probe"), std::time::Duration::from_secs(10)) {
            Ok((probe, rom)) => {
                if json {
                    println!("{}", serde_json::json!({"probe": probe.serial, "boot_rom": {"vid": rom.vendor_id, "pid": rom.product_id, "serial": rom.serial}}));
                } else {
                    println!(
                        "{} is in BOOTSEL mode: boot ROM {:04x}:{:04x} {}",
                        probe.serial.as_deref().unwrap_or("(no serial)"),
                        rom.vendor_id,
                        rom.product_id,
                        rom.serial.as_deref().unwrap_or("(no serial)")
                    );
                }
            }
            Err(e) => {
                if json {
                    println!("{}", serde_json::json!({"error": e.to_string()}));
                } else {
                    eprintln!("dory: {e}");
                }
                exit(1)
            }
        },
        _ => usage(),
    }
}
