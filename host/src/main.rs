//! `dory`: the probe on its own, with no chip model (dulse-design docs/141 §141.5).
//!
//!     dory list [--json]
//!     dory scan [--probe SERIAL | --fake] [--jtag-only | --swd-only] [--khz N] [--json]
//!     dory bootsel [--probe SERIAL] [--json]
//!
//! `bootsel` restarts a running Dory into its boot ROM (BOOTSEL mode, with its UF2 drive), so it can
//! be reflashed without the button: scripts/reflash.ps1.
//! `--fake` runs against the simulated probe and target in src/fake.rs.

use dory::dap::Dap;
use dory::{fake, scan, topology_from_scan, Scan, ScanOptions};
use std::process::exit;

fn usage() -> ! {
    eprintln!("usage: dory list [--json]\n       dory scan [--probe SERIAL | --fake] [--jtag-only | --swd-only] [--khz N] [--json]
       dory bootsel [--probe SERIAL] [--json]");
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
                        // CMSIS-DAP lets a probe answer DAP_Info strings empty and leave them to USB (debugprobe
                        // does): fill those from the USB descriptor
                        let usb = p.found.clone();
                        scan(&mut Dap::new(p), opts).map(|mut s| {
                            let i = &mut s.probe;
                            if i.product.is_empty() {
                                i.product = usb.product.clone();
                            }
                            if i.serial.is_empty() {
                                i.serial = usb.serial.clone().unwrap_or_default();
                            }
                            if i.firmware.is_empty() {
                                let v = usb.device_version;
                                i.firmware = format!("{:x}.{:02x} (USB bcdDevice)", v >> 8, v & 0xff);
                            }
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
