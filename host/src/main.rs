//! `dory`: the probe on its own, with no chip model (dulse-design docs/141 §141.5).
//!
//!     dory list [--json]
//!     dory scan [--probe SERIAL | --fake] [--jtag-only | --swd-only] [--khz N] [--json]
//!     dory bootsel [--probe SERIAL] [--json]
//!     dory info [--probe SERIAL]
//!     dory doctor [--probe SERIAL] [--addr ADDR] [--reads N]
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
       dory bootsel [--probe SERIAL] [--json]\n       dory info | pads | doctor [--probe SERIAL]\n       dory read ADDR BYTES [--probe SERIAL] [--out FILE] [--khz N]");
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
        Some("doctor") => {
            use dory::doctor::*;
            let serial = value(&args, "--probe");
            let addr = value(&args, "--addr").map(|a| u32::from_str_radix(a.trim_start_matches("0x"), 16).unwrap_or_else(|_| usage())).unwrap_or(0x0800_0000);
            let reads: u32 = value(&args, "--reads").and_then(|r| r.parse().ok()).unwrap_or(50);
            let r = (|| -> Result<(), dory::dap::Error> {
                let mut d = dory::usb::DoryIface::open(serial)?;
                let mut dap = Dap::new(dory::usb::UsbProbe::open(serial)?);
                let _ = dap.disconnect();
                let (c, io, i, o) = DEFAULT_MAP;
                pinmap(&mut d, c, io, i, o)?;
                // 1. the pins
                println!("1. pins, each pulled up then down by Dory and released:");
                let all: Vec<u8> = PINS.iter().map(|p| p.0).chain(CONTROLS).collect();
                let states = pin_states(&mut d, &all)?;
                for (p, st) in &states {
                    let name = PINS.iter().find(|x| x.0 == *p).map(|x| x.1).unwrap_or("(control, nothing of Dory's)");
                    println!("   GP{p:<2} {name:28} {}", st.words());
                }
                let held = states.iter().filter(|(p, s)| PINS.iter().any(|x| x.0 == *p) && *s != PinState::Floating).count();
                if held == 0 {
                    println!("   nothing holds any debug pin: the target is unpowered or not connected; check its power and GND first");
                }
                if states.iter().any(|(p, s)| CONTROLS.contains(p) && *s != PinState::Floating) {
                    println!("   a control pin is held: the readback can't be trusted on this Pico");
                }
                // 2. SWD, then swapped
                println!("2. SWD at 100 kHz:");
                let swd = match try_swd(&mut dap, 100_000) {
                    Ok(id) => {
                        println!("   DPIDR {id:#010x} on SWCLK GP{c}, SWDIO GP{io}");
                        true
                    }
                    Err(e) => {
                        println!("   no answer on SWCLK GP{c}, SWDIO GP{io} ({e}); trying them swapped");
                        pinmap(&mut d, io, c, 0xFF, 0xFF)?;
                        let swapped = try_swd(&mut dap, 100_000);
                        pinmap(&mut d, c, io, 0xFF, 0xFF)?;
                        match swapped {
                            Ok(id) => println!("   SWCLK and SWDIO are swapped: DPIDR {id:#010x} with SWCLK on GP{io} and SWDIO on GP{c}; swap the two wires"),
                            Err(_) => println!("   no answer swapped either: check power, GND, and that no other debugger drives the lines"),
                        }
                        false
                    }
                };
                // 3. JTAG, then every assignment of the four pins
                println!("3. JTAG at 100 kHz:");
                let taps = try_jtag(&mut dap, 100_000)?;
                if !taps.is_empty() {
                    println!("   {} TAP(s): {}", taps.len(), taps.iter().map(|t| t.map(|i| format!("{i:#010x}")).unwrap_or("BYPASS".into())).collect::<Vec<_>>().join(", "));
                } else {
                    println!("   no TAP on TCK GP{c}, TMS GP{io}, TDI GP{i}, TDO GP{o}; trying the other 23 assignments of those pins");
                    let pins = [c, io, i, o];
                    let mut found = None;
                    for a in 0..4 {
                        for b in 0..4 {
                            for x in 0..4 {
                                for y in 0..4 {
                                    let m = [pins[a], pins[b], pins[x], pins[y]];
                                    if [a, b, x, y].iter().collect::<std::collections::BTreeSet<_>>().len() < 4 || m == pins {
                                        continue;
                                    }
                                    pinmap(&mut d, m[0], m[1], m[2], m[3])?;
                                    if let Ok(t) = try_jtag(&mut dap, 100_000) {
                                        if !t.is_empty() && found.is_none() {
                                            found = Some((m, t));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    pinmap(&mut d, c, io, i, o)?;
                    match found {
                        Some((m, t)) => println!("   a chain answers with TCK on GP{}, TMS on GP{}, TDI on GP{}, TDO on GP{} ({} TAP(s)): rewire to the expected pins", m[0], m[1], m[2], m[3], t.len()),
                        None => println!("   no assignment answers: JTAG may not be wired, or the target is SWD only"),
                    }
                }
                if !swd {
                    return Ok(());
                }
                // 4. speed sweep
                println!("4. reads of 1 KB at {addr:#010x}, {reads} times at each clock (errors: failed transfers / wrong words):");
                let words = 256;
                let refw = reference(&mut dap, &mut d, addr, words)?;
                let sys = clk_sys(&mut d)?;
                println!("   (the probe's SWCLK is {:.1} MHz / 4n for a whole n: those are the steps)", sys as f64 / 1e6);
                let (mut best, mut first_bad) = (0u32, None);
                for n in [38u32, 16, 8, 6, 5, 4, 3, 2, 1] {
                    let hz = sys / (4 * n);
                    let p = sweep_point(&mut dap, &mut d, hz, addr, words, reads, &refw)?;
                    let ok = p.failed == 0 && p.wrong_words == 0;
                    println!("   {:>8.3} MHz: {:>3} failed, {:>5} wrong words{}", hz as f64 / 1e6, p.failed, p.wrong_words, p.first_error.as_ref().map(|e| format!("  ({e})")).unwrap_or_default());
                    if ok {
                        best = hz;
                    } else {
                        first_bad = Some(hz);
                        break;
                    }
                }
                println!("   fastest clean clock: {:.3} MHz{}", best as f64 / 1e6, if first_bad.is_none() { " (the probe's top step)" } else { "" });
                // 5. pad settings at the first clock that failed (or the fastest one)
                let hz = first_bad.unwrap_or(best);
                println!("5. pad settings on SWCLK and SWDIO at {:.3} MHz:", hz as f64 / 1e6);
                for (drive, ma) in [(0u8, 2), (1, 4), (2, 8), (3, 12)] {
                    for fast in [false, true] {
                        padcfg(&mut d, &[c, io], drive, fast, true)?;
                        let p = sweep_point(&mut dap, &mut d, hz, addr, words, reads.min(20), &refw)?;
                        println!("   {:>2} mA, {} slew: {:>3} failed, {:>5} wrong words", ma, if fast { "fast" } else { "slow" }, p.failed, p.wrong_words);
                    }
                }
                padcfg(&mut d, &[c, io], 1, false, true)?; // back to the reset default (4 mA, slow)
                // 6. the sample point: with the input synchroniser bypassed, SWDIO is sampled 2 clk_sys cycles
                // later (13 ns at 150 MHz), which is margin a slow target's output needs at a fast clock
                println!("6. sample point at {:.3} MHz: SWDIO sampled 2 clk_sys cycles later (input synchroniser bypassed):", hz as f64 / 1e6);
                insync(&mut d, io, true)?;
                let p = sweep_point(&mut dap, &mut d, hz, addr, words, reads, &refw)?;
                println!("   {:>3} failed, {:>5} wrong words{}", p.failed, p.wrong_words, p.first_error.as_ref().map(|e| format!("  ({e})")).unwrap_or_default());
                if p.failed == 0 && p.wrong_words == 0 && first_bad.is_some() {
                    println!("   clean: the limit was the sample point, not the wire; `dory read` bypasses the synchroniser above 20 MHz");
                }
                insync(&mut d, io, false)?;
                Ok(())
            })();
            if let Err(e) = r {
                eprintln!("dory: {e}");
                exit(1)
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
            let actual_hz = std::cell::Cell::new(0u32);
            let r = (|| -> Result<Vec<u8>, dory::dap::Error> {
                // above 20 MHz the sample point needs the input synchroniser out of the way (dory doctor step 6)
                {
                    let mut d = dory::usb::DoryIface::open(serial)?;
                    let sys = dory::doctor::clk_sys(&mut d)?;
                    dory::doctor::insync(&mut d, dory::doctor::DEFAULT_MAP.1, dory::doctor::actual_swclk(sys, khz * 1000) > 20_000_000)?;
                }
                // connect and power up through CMSIS-DAP, as `dory scan` does
                let mut dap = Dap::new(dory::usb::UsbProbe::open(serial)?);
                dap.swj_clock(khz * 1000)?;
                dory::adi::scan_swd(&mut dap)?;
                drop(dap);
                let mut d = dory::usb::DoryIface::open(serial)?;
                if let Ok(sys) = dory::doctor::clk_sys(&mut d) {
                    actual_hz.set(dory::doctor::actual_swclk(sys, khz * 1000));
                }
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
                    eprintln!("read {} bytes at {:#010x} in {:.3} s ({:.0} KB/s, SWD {:.3} MHz asked {} kHz)", data.len(), addr, secs, data.len() as f64 / 1024.0 / secs, actual_hz.get() as f64 / 1e6, khz);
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
