//! `dory`: the probe on its own, with no chip model (dulse-design docs/141 §141.5).
//!
//!     dory list [--json]
//!     dory scan [--probe SERIAL | --fake] [--jtag-only | --swd-only] [--khz N] [--json]
//!     dory bootsel [--probe SERIAL] [--json]
//!     dory info [--probe SERIAL]
//!     dory doctor [--probe SERIAL] [--addr ADDR] [--reads N] [--map SWCLK,SWDIO,TDI,TDO]
//!     dory peek ADDR | poke ADDR VALUE | halt | go | run-ram FILE [--at ADDR]
//!     dory watch ADDR... [--every-us N] [--seconds S]
//!     dory capture ADDR [--count N]
//!     dory profile [--seconds S] [--syms FILE] [--base ADDR] [--shift N]
//!     dory faults [--seconds S]
//!     dory swo [--baud B] [--cpu-hz H] | swo off   (SWO, UART mode, to the Dory data port)
//!     dory flash-f4 FILE ADDR   (STM32F4 bank 1: reads first, skips what is there, verifies)
//!     dory bs length | sample [PIN..] | learn PIN.. | drive PIN=0|1.. --bsdl FILE [--index N --irs A,B] [--safe P,Q] [--allow P]
//!     dory bs measure --list FILE --bsdl FILE [--out MAP.json] | write-bsdl --map MAP.json [--bsdl REF] [--entity NAME] --out F.bsd
//!     dory e200 id | status | halt | go | step | regs | peek | poke | read | reset | run-ram | stub   (an e200 over JTAG + OnCE)
//! (all with [--probe SERIAL] [--khz N]; addresses in hex)
//!     dory pads [--probe SERIAL]
//!     dory read ADDR BYTES [--probe SERIAL] [--out FILE] [--khz N]
//!
//! `bootsel` restarts a running Dory into its boot ROM (BOOTSEL mode, with its UF2 drive), so it can
//! be reflashed without the button: scripts/reflash.ps1.
//! `--fake` runs against the simulated probe and target in src/fake.rs.

mod bscan_e200_cli;
mod arm_cli;
mod check_cli;
mod e200_cli;
mod tck_cli;

use dory_probe::dap::Dap;
use dory_probe::{fake, scan, topology_from_scan, Scan, ScanOptions};
use std::process::exit;

fn usage() -> ! {
    eprintln!("usage: dory list [--json]\n       dory scan [--probe SERIAL | --fake] [--jtag-only | --swd-only] [--khz N] [--json]
       dory bootsel [--probe SERIAL] [--json]\n       dory info | pads | doctor [--probe SERIAL]\n       dory peek ADDR | poke ADDR VALUE | halt | go | run-ram FILE [--at ADDR]\n       dory watch ADDR... [--every-us N] [--seconds S] | capture ADDR [--count N]\n       dory profile [--seconds S] [--syms FILE] [--base ADDR] [--shift N] | faults [--seconds S]\n       dory read ADDR BYTES [--probe SERIAL] [--out FILE] [--khz N]
       dory stub --image FILE [--no-reset] NAME[:ARG..]..
       dory pins --list FILE [--skip PIN,..] [--no-walk] [--settle-us N] [--out FILE] [--against GOOD.json] [--json]
       dory bs write-bsdl --map MAP.json [--bsdl REF] [--entity NAME] --out F.bsd
{}
{}
{}
{}", arm_cli::USAGE, e200_cli::USAGE, bscan_e200_cli::USAGE, tck_cli::USAGE);
    exit(2)
}

fn flag(args: &[String], f: &str) -> bool {
    args.iter().any(|a| a == f)
}

fn value<'a>(args: &'a [String], f: &str) -> Option<&'a str> {
    args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn print_pins(r: &dory_probe::pins::Report, list: &dory_probe::pins::PinList, secs: f64) {
    use dory_probe::pins::Class;
    let skipped: Vec<String> = list.pins.iter().filter_map(|p| p.skip.as_ref().map(|w| format!("{} ({w})", p.name))).collect();
    println!("{}: {} pins tested, {} skipped, {} driven by the walking test; the core left halted, registers put back ({secs:.2} s)", r.part, r.pins.len(), skipped.len(), r.driven);
    for c in [Class::F, Class::H, Class::L, Class::A, Class::Odd] {
        let names: Vec<String> = r.pins.iter().filter(|p| p.class == c).map(|p| format!("{}{}", p.name, if p.slow { format!("(slow, {} ms)", p.settle_us / 1000) } else { String::new() })).collect();
        if !names.is_empty() {
            let what = match c {
                Class::F => "floating",
                Class::H => "held high",
                Class::L => "held low",
                Class::A => "active",
                Class::Odd => "odd",
            };
            println!("  {} {what:9} {:3}: {}", c.letter(), names.len(), names.join(" "));
        }
    }
    if !skipped.is_empty() {
        println!("  skipped: {}", skipped.join(", "));
    }
    if r.driven > 0 {
        if r.shorts.is_empty() {
            println!("shorts: none among the floating pins");
        }
        for g in &r.shorts {
            println!("short: {}", g.join(" - "));
        }
        for (d, q, why) in &r.one_way {
            println!("one way: {q} with {d} driven: {why}");
        }
    }
    for f in &r.findings {
        println!("finding: {}", f.text);
    }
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
                .map(|t| match t.idcode {
                    Some(i) => match dory_probe::jtag::known_part(i) {
                        Some(n) => format!("{i:#010x} {n}"),
                        None => format!("{i:#010x}"),
                    },
                    None => "BYPASS".into(),
                })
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

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap_or_else(|_| usage())
}

/// CMSIS-DAP connected over SWD (powered up) and Dory's interface open, at `--khz` (default 18750)
fn connect(args: &[String]) -> Result<(Dap<dory_probe::usb::UsbProbe>, dory_probe::usb::DoryIface), dory_probe::dap::Error> {
    let serial = value(args, "--probe");
    let auto = value(args, "--khz") == Some("auto");
    let khz: u32 = if auto { 1000 } else { value(args, "--khz").map(|k| k.parse().unwrap_or_else(|_| usage())).unwrap_or(18750) };
    let mut d = dory_probe::usb::DoryIface::open(serial)?;
    // a script left running by an earlier host (killed, say) would share the wire with this one
    d.request(&[0x02])?;
    std::thread::sleep(std::time::Duration::from_millis(50));
    while d.recv(std::time::Duration::from_millis(100)).is_ok() {}
    let sys = dory_probe::doctor::clk_sys(&mut d)?;
    dory_probe::doctor::insync(&mut d, dory_probe::doctor::DEFAULT_MAP.1, dory_probe::doctor::actual_swclk(sys, khz * 1000) > 20_000_000)?;
    let mut dap = Dap::new(dory_probe::usb::UsbProbe::open(serial)?);
    dap.swj_clock(khz * 1000)?;
    dory_probe::adi::scan_swd(&mut dap)?;
    if auto {
        // the clock found before for this target (DPIDR, AP IDRs), checked, or a sweep (tck_cache.rs)
        let mut w = dory_probe::tck_cache::Where::for_probe(&mut d)?;
        let mut t = dory_probe::tck_cache::SwdTarget { dap: &mut dap, clk_sys: sys, dory: Some(&mut d) };
        let id = t.id()?;
        let c = dory_probe::tck_cache::choose(&mut t, &mut w, dory_probe::tck_cache::Kind::Swd, &id, flag(args, "--rescan"))?;
        tck_cli::report(&c, flag(args, "--json"));
    }
    Ok((dap, d))
}

/// name -> address, from a file of "name 0xaddr" lines (bench/f429/build.sh writes one)
fn syms(path: &str) -> Vec<(String, u32)> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
        eprintln!("dory: {path}: {e}");
        exit(1)
    });
    let mut v: Vec<(String, u32)> = text.lines().filter_map(|l| {
        let mut it = l.split_whitespace();
        Some((it.next()?.to_string(), u32::from_str_radix(it.next()?.trim_start_matches("0x"), 16).ok()?))
    }).collect();
    v.sort_by_key(|x| x.1);
    v
}

fn die(e: dory_probe::dap::Error) -> ! {
    eprintln!("dory: {e}");
    exit(1)
}

/// JTAG at 1 MHz with the chain's IR lengths configured (CMSIS-DAP device 0 = the DP) and the debug domain
/// powered, so DAP_Transfer reaches the MEM-AP through the JTAG-DP while the boundary-scan TAP sits beside it.
/// Refuses an e200 TAP (an MPC56xx) before any transfer: see [`dory_probe::jtag::refuse_e200`].
fn connect_jtag(args: &[String], irs: &[u8]) -> Result<Dap<dory_probe::usb::UsbProbe>, dory_probe::dap::Error> {
    let serial = value(args, "--probe");
    let mut d = dory_probe::usb::DoryIface::open(serial)?;
    d.request(&[0x02])?;
    std::thread::sleep(std::time::Duration::from_millis(50));
    while d.recv(std::time::Duration::from_millis(100)).is_ok() {}
    let mut dap = Dap::new(dory_probe::usb::UsbProbe::open(serial)?);
    let khz = match dory_probe::tck::parse_khz(value(args, "--khz"), dory_probe::tck::JTAG_DEFAULT).unwrap_or_else(|| usage()) {
        dory_probe::tck::Khz::Fixed(k) => k,
        dory_probe::tck::Khz::Auto => {
            // the clock found before for this chain (IDCODEs, IR total), checked, or a sweep (tck_cache.rs)
            let sys = dory_probe::doctor::clk_sys(&mut d)?;
            dap.connect(dory_probe::dap::Port::Jtag)?;
            dap.jtag_from_swd()?;
            let mut w = dory_probe::tck_cache::Where::for_probe(&mut d)?;
            let mut t = dory_probe::tck_cache::JtagChain { dap: &mut dap, clk_sys: sys, dory: Some(&mut d) };
            let id = t.id()?;
            let c = dory_probe::tck_cache::choose(&mut t, &mut w, dory_probe::tck_cache::Kind::ArmJtag, &id, flag(args, "--rescan"))?;
            tck_cli::report(&c, flag(args, "--json"));
            c.khz
        }
    };
    dory_probe::jtag::connect_arm(&mut dap, khz, irs)?;
    Ok(dap)
}

/// GPIOx base for "PB7" style names on an STM32F4 (RM0090 §2.3: GPIOA 0x40020000, 0x400 apart)
fn stm32f4_port(pin: &str) -> Option<(u32, u32, u32)> {
    let b = pin.as_bytes();
    if b.len() < 3 || b[0] != b'P' || !(b'A'..=b'K').contains(&b[1]) {
        return None;
    }
    let n: u32 = pin[2..].parse().ok()?;
    let port = (b[1] - b'A') as u32;
    Some((0x4002_0000 + 0x400 * port, port, n))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = flag(&args, "--json");
    match args.first().map(String::as_str) {
        Some("list") => match dory_probe::usb::list() {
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
                    for r in dory_probe::usb::boot_roms().unwrap_or_default() {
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
                match dory_probe::usb::UsbProbe::open(value(&args, "--probe")) {
                    Ok(p) => {
                        let usb = p.found.clone();
                        scan(&mut Dap::new(p), opts).map(|mut s| {
                            dory_probe::usb::fill_from_usb(&mut s.probe, &usb);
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
            use dory_probe::doctor::*;
            let serial = value(&args, "--probe");
            let addr = value(&args, "--addr").map(|a| u32::from_str_radix(a.trim_start_matches("0x"), 16).unwrap_or_else(|_| usage())).unwrap_or(0x0800_0000);
            let reads: u32 = value(&args, "--reads").and_then(|r| r.parse().ok()).unwrap_or(50);
            let r = (|| -> Result<(), dory_probe::dap::Error> {
                let mut d = dory_probe::usb::DoryIface::open(serial)?;
                let mut dap = Dap::new(dory_probe::usb::UsbProbe::open(serial)?);
                let _ = dap.disconnect();
                // --map SWCLK,SWDIO,TDI,TDO: the pins the board is said to be wired to (default Dory's 2,3,6,7); a
                // wrong map is how the swap and pin searches are checked on a correctly wired bench
                let (c, io, i, o) = match value(&args, "--map") {
                    Some(m) => {
                        let v: Vec<u8> = m.split(',').map(|x| x.parse().unwrap_or_else(|_| usage())).collect();
                        if v.len() != 4 {
                            usage();
                        }
                        (v[0], v[1], v[2], v[3])
                    }
                    None => DEFAULT_MAP,
                };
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
            // whatever happened, the probe ends on its own pins (a --map run, or a search, moved them)
            if let Ok(mut d) = dory_probe::usb::DoryIface::open(serial) {
                let (c, io, i, o) = DEFAULT_MAP;
                let _ = pinmap(&mut d, c, io, i, o);
            }
            if let Err(e) = r {
                eprintln!("dory: {e}");
                exit(1)
            }
        }
        Some("peek") => {
            let a = hex(args.get(1).map(String::as_str).unwrap_or_else(|| usage()));
            let (mut dap, _) = connect(&args).unwrap_or_else(|e| die(e));
            println!("{a:#010x}: {:#010x}", dory_probe::cortexm::read32(&mut dap, a).unwrap_or_else(|e| die(e)));
        }
        Some("poke") => {
            let a = hex(args.get(1).map(String::as_str).unwrap_or_else(|| usage()));
            let v = hex(args.get(2).map(String::as_str).unwrap_or_else(|| usage()));
            let (mut dap, _) = connect(&args).unwrap_or_else(|e| die(e));
            dory_probe::cortexm::write32(&mut dap, a, v).unwrap_or_else(|e| die(e));
        }
        Some("halt") | Some("go") => {
            let (mut dap, _) = connect(&args).unwrap_or_else(|e| die(e));
            let r = if args[0] == "halt" { dory_probe::cortexm::halt(&mut dap) } else { dory_probe::cortexm::resume(&mut dap) };
            r.unwrap_or_else(|e| die(e));
            if args[0] == "halt" {
                println!("halted at pc {:#010x}", dory_probe::cortexm::read_reg(&mut dap, dory_probe::cortexm::REG_PC).unwrap_or_else(|e| die(e)));
            }
        }
        Some("run-ram") => {
            let f = args.get(1).unwrap_or_else(|| usage());
            let at = value(&args, "--at").map(hex).unwrap_or(0x2000_0000);
            let image = std::fs::read(f).unwrap_or_else(|e| {
                eprintln!("dory: {f}: {e}");
                exit(1)
            });
            let (mut dap, _) = connect(&args).unwrap_or_else(|e| die(e));
            // from a reset: whatever ran before may have set up the MPU, interrupts or clocks
            if !flag(&args, "--no-reset") {
                dory_probe::cortexm::reset_halt(&mut dap).unwrap_or_else(|e| die(e));
            }
            dory_probe::cortexm::load_and_run(&mut dap, at, &image).unwrap_or_else(|e| die(e));
            println!("{} bytes at {at:#010x}, running (VTOR, SP and PC from its vector table)", image.len());
        }
        Some("watch") => {
            let addrs: Vec<u32> = args[1..].iter().take_while(|a| !a.starts_with("--")).map(|a| hex(a)).collect();
            if addrs.is_empty() {
                usage();
            }
            let every: u32 = value(&args, "--every-us").and_then(|v| v.parse().ok()).unwrap_or(1000);
            let secs: f64 = value(&args, "--seconds").and_then(|v| v.parse().ok()).unwrap_or(2.0);
            let (_dap, mut d) = connect(&args).unwrap_or_else(|e| die(e));
            let s = dory_probe::live::watch_script(&addrs, every, secs);
            let mut t0 = None;
            let mut changes = 0;
            let done = dory_probe::live::run(&mut d, &s, std::time::Duration::from_secs_f64(secs + 5.0), |ev| {
                if let dory_probe::engine::Event::Record { ts_us, data, .. } = ev {
                    let t = *t0.get_or_insert(*ts_us);
                    match dory_probe::engine::transfer_words(data) {
                        Ok(w) => {
                            changes += 1;
                            println!("{:>10.6} s  {}", ts_us.wrapping_sub(t) as f64 / 1e6, addrs.iter().zip(&w).map(|(a, v)| format!("[{a:#010x}] = {v:#010x}")).collect::<Vec<_>>().join("  "));
                        }
                        Err(e) => println!("read failed: {e}"),
                    }
                }
                true
            }).unwrap_or_else(|e| die(e));
            if let dory_probe::engine::Event::Done { iterations, us, .. } = done {
                eprintln!("{changes} change(s) in {iterations} reads over {:.3} s ({:.0} reads/s)", us as f64 / 1e6, iterations as f64 / (us as f64 / 1e6));
            }
        }
        Some("capture") => {
            let a = hex(args.get(1).map(String::as_str).unwrap_or_else(|| usage()));
            let count: u32 = value(&args, "--count").and_then(|v| v.parse().ok()).unwrap_or(10);
            let (mut dap, mut d) = connect(&args).unwrap_or_else(|e| die(e));
            dory_probe::live::arm_write_watch(&mut dap, a).unwrap_or_else(|e| die(e));
            // --host: the same capture driven from the host over CMSIS-DAP, for comparison
            if flag(&args, "--host") {
                use dory_probe::cortexm::*;
                let t0 = std::time::Instant::now();
                let mut times = vec![];
                for _ in 0..count {
                    while read32(&mut dap, DHCSR).unwrap_or_else(|e| die(e)) & S_HALT == 0 {}
                    let mut regs = vec![];
                    for (r, _) in dory_probe::live::CAPTURE_REGS {
                        regs.push(read_reg(&mut dap, r).unwrap_or_else(|e| die(e)));
                    }
                    let v = read32(&mut dap, a).unwrap_or_else(|e| die(e));
                    write32(&mut dap, DFSR, 0x1F).unwrap_or_else(|e| die(e));
                    resume(&mut dap).unwrap_or_else(|e| die(e));
                    times.push(t0.elapsed().as_micros() as u64);
                    println!("hit: pc={:#010x} [{a:#010x}] = {v:#010x}", regs[0]);
                }
                let _ = dory_probe::live::disarm_watch(&mut dap);
                let mut gaps: Vec<u64> = times.windows(2).map(|w| w[1] - w[0]).collect();
                gaps.sort();
                eprintln!("host-driven: {count} hit(s); median gap between hits {} us", gaps.get(gaps.len() / 2).copied().unwrap_or(0));
                return;
            }
            let s = dory_probe::live::capture_script(a, count, 5_000_000);
            let mut last = None;
            let mut gaps = vec![];
            let done = dory_probe::live::run(&mut d, &s, std::time::Duration::from_secs(10), |ev| {
                if let dory_probe::engine::Event::Record { ts_us, data, .. } = ev {
                    if let Ok(w) = dory_probe::engine::transfer_words(data) {
                        if let Some(l) = last {
                            gaps.push(ts_us.wrapping_sub(l));
                        }
                        last = Some(*ts_us);
                        let regs: Vec<String> = dory_probe::live::CAPTURE_REGS.iter().zip(&w).map(|((_, n), v)| format!("{n}={v:#010x}")).collect();
                        println!("hit at {ts_us} us: {}  [{a:#010x}] = {:#010x}", regs.join(" "), w.get(dory_probe::live::CAPTURE_REGS.len()).copied().unwrap_or(0));
                    }
                }
                true
            }).unwrap_or_else(|e| die(e));
            let _ = dory_probe::live::disarm_watch(&mut dap);
            let _ = dory_probe::cortexm::resume(&mut dap);
            if let dory_probe::engine::Event::Done { reason, iterations, us } = done {
                eprintln!("{} hit(s) in {:.3} s ({}); median gap between hits {} us", iterations, us as f64 / 1e6, dory_probe::engine::done_reason(reason), {
                    gaps.sort();
                    gaps.get(gaps.len() / 2).copied().unwrap_or(0)
                });
            }
        }
        Some("profile") => {
            let secs: f64 = value(&args, "--seconds").and_then(|v| v.parse().ok()).unwrap_or(1.0);
            let base = value(&args, "--base").map(hex).unwrap_or(0x2000_0000);
            let shift: u8 = value(&args, "--shift").and_then(|v| v.parse().ok()).unwrap_or(2);
            let buckets: u16 = 256;
            let (mut dap, mut d) = connect(&args).unwrap_or_else(|e| die(e));
            let demcr = dory_probe::cortexm::read32(&mut dap, dory_probe::cortexm::DEMCR).unwrap_or_else(|e| die(e));
            dory_probe::cortexm::write32(&mut dap, dory_probe::cortexm::DEMCR, demcr | dory_probe::cortexm::DEMCR_TRCENA).unwrap_or_else(|e| die(e));
            // calibrate: how many rounds of 200 samples in `secs`
            let per = 200;
            let probe = dory_probe::live::profile_script(20, per, base, shift, buckets);
            let mut us = 1;
            if let Ok(dory_probe::engine::Event::Done { us: u, .. }) = dory_probe::live::run(&mut d, &probe, std::time::Duration::from_secs(10), |_| true) {
                us = u.max(1);
            }
            let rounds = ((secs * 1e6) / (us as f64 / 20.0)).max(1.0) as u32;
            let s = dory_probe::live::profile_script(rounds, per, base, shift, buckets);
            let mut hist = vec![];
            let done = dory_probe::live::run(&mut d, &s, std::time::Duration::from_secs_f64(secs * 3.0 + 10.0), |ev| {
                if let dory_probe::engine::Event::Record { data, .. } = ev {
                    hist = data.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                }
                true
            }).unwrap_or_else(|e| die(e));
            let total: u64 = hist.iter().map(|&c| c as u64).sum();
            if let dory_probe::engine::Event::Done { us, .. } = done {
                eprintln!("{total} PC samples in {:.3} s ({:.0} samples/s)", us as f64 / 1e6, total as f64 / (us as f64 / 1e6));
            }
            let sy = value(&args, "--syms").map(syms);
            let name = |addr: u32| -> String {
                sy.as_ref().and_then(|v| v.iter().rev().find(|(_, a)| *a <= addr).map(|(n, a)| format!("{n}+{:#x}", addr - a))).unwrap_or_default()
            };
            let mut by_fn: std::collections::BTreeMap<String, u64> = Default::default();
            for (i, &c) in hist.iter().enumerate() {
                if c == 0 {
                    continue;
                }
                let addr = base + ((i as u32) << shift);
                if i == hist.len() - 1 {
                    println!("  outside {base:#010x}..: {c}");
                    continue;
                }
                let n = name(addr);
                *by_fn.entry(n.split('+').next().unwrap_or("").to_string()).or_default() += c as u64;
            }
            for (f, c) in &by_fn {
                println!("  {:>5.1}%  {}", 100.0 * *c as f64 / total.max(1) as f64, if f.is_empty() { "(no symbol)" } else { f });
            }
        }
        // `dory stub --image FILE [--no-reset] CALL..`: a placed stub (`dulsec debug stub`) loaded into RAM and its
        // exports called in order, each CALL `NAME[:ARG[:ARG..]]` (hex or decimal), r0 printed (dulse-design docs/144)
        Some("stub") => {
            let path = value(&args, "--image").unwrap_or_else(|| usage());
            let img: dory_probe::stub::Image = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| {
                eprintln!("dory stub: {path}: {e}");
                exit(1)
            }))
            .unwrap_or_else(|e| {
                eprintln!("dory stub: {path}: {e}");
                exit(1)
            });
            let calls: Vec<&String> = args[1..].iter().filter(|a| !a.starts_with("--")).filter(|a| {
                let i = args.iter().position(|x| x == *a).unwrap();
                !matches!(args[i - 1].as_str(), "--image" | "--probe" | "--khz")
            }).collect();
            let (mut dap, _d) = connect(&args).unwrap_or_else(|e| die(e));
            // the exports' `requires` are reset states, unless the stub says otherwise
            if !flag(&args, "--no-reset") {
                dory_probe::cortexm::reset_halt(&mut dap).unwrap_or_else(|e| die(e));
            } else {
                dory_probe::cortexm::halt(&mut dap).unwrap_or_else(|e| die(e));
            }
            let t = std::time::Instant::now();
            dory_probe::stub::load(&mut dap, &img).unwrap_or_else(|e| die(e));
            println!("{}: {} bytes at {:#010x} ({} ms)", img.part, img.bytes.len() / 2, img.load, t.elapsed().as_millis());
            for c in calls {
                let mut it = c.split(':');
                let name = it.next().unwrap();
                let a: Vec<u32> = it.map(|x| {
                    let r = match x.strip_prefix("0x") {
                        Some(h) => u32::from_str_radix(h, 16),
                        None => x.parse(),
                    };
                    r.unwrap_or_else(|_| {
                        eprintln!("dory stub: {c}: {x} is not a number");
                        exit(2)
                    })
                }).collect();
                if let Some(f) = img.functions.get(name) {
                    if !f.requires.is_empty() {
                        println!("  {name} requires {}", f.requires);
                    }
                }
                let t = std::time::Instant::now();
                match dory_probe::stub::call(&mut dap, &img, name, &a, std::time::Duration::from_secs(5)) {
                    Ok(r) => println!("{c} = {r:#010x} ({r}) in {:.1} ms", t.elapsed().as_secs_f64() * 1e3),
                    Err(e) => {
                        eprintln!("{c}: {e}");
                        exit(1)
                    }
                }
            }
        }
        // `dory pins --list FILE`: the pull pass and the walking test (dulse-design docs/144); the list from
        // `dulsec board pins`, or by hand
        Some("pins") => {
            let path = value(&args, "--list").unwrap_or_else(|| usage());
            let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
                eprintln!("dory pins: {path}: {e}");
                exit(1)
            });
            let mut list: dory_probe::pins::PinList = serde_json::from_str(&text).unwrap_or_else(|e| {
                eprintln!("dory pins: {path}: {e}");
                exit(1)
            });
            if let Some(sk) = value(&args, "--skip") {
                for n in sk.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                    match list.pins.iter_mut().find(|p| p.name.eq_ignore_ascii_case(n)) {
                        Some(p) => p.skip = Some("--skip on the command line".into()),
                        None => {
                            eprintln!("dory pins: --skip {n}: no such pin in {path}");
                            exit(1)
                        }
                    }
                }
            }
            let mut set = dory_probe::pins::Settings { walk: !flag(&args, "--no-walk"), ..Default::default() };
            if let Some(v) = value(&args, "--settle-us").and_then(|v| v.parse().ok()) {
                set.settle_us = v;
            }
            let (mut dap, mut d) = connect(&args).unwrap_or_else(|e| die(e));
            dory_probe::cortexm::halt(&mut dap).unwrap_or_else(|e| die(e));
            let t = std::time::Instant::now();
            let rep = dory_probe::pins::check(&list, &mut dory_probe::pins::EngineRunner { d: &mut d }, set).unwrap_or_else(|e| die(e));
            let secs = t.elapsed().as_secs_f64();
            if let Some(out) = value(&args, "--out") {
                std::fs::write(out, serde_json::to_string_pretty(&rep).unwrap()).unwrap_or_else(|e| {
                    eprintln!("dory pins: {out}: {e}");
                    exit(1)
                });
            }
            if flag(&args, "--json") {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                print_pins(&rep, &list, secs);
            }
            // `--against GOOD.json`: what differs from a saved run (--out) of a board known to be good (docs/144 §144.3)
            if let Some(g) = value(&args, "--against") {
                let good: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(g).unwrap_or_else(|e| {
                    eprintln!("dory pins: {g}: {e}");
                    exit(1)
                }))
                .unwrap_or_else(|e| {
                    eprintln!("dory pins: {g}: {e}");
                    exit(1)
                });
                let now = serde_json::to_value(&rep).unwrap();
                let classes = |v: &serde_json::Value| -> std::collections::BTreeMap<String, String> {
                    v["pins"].as_array().into_iter().flatten().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p["class"].as_str().unwrap_or("").to_string())).collect()
                };
                let shorts = |v: &serde_json::Value| -> Vec<Vec<String>> { serde_json::from_value(v["shorts"].clone()).unwrap_or_default() };
                let (cg, cn) = (classes(&good), classes(&now));
                let mut n = 0;
                println!("against {g}:");
                for (pin, c) in &cn {
                    match cg.get(pin) {
                        Some(o) if o != c => {
                            println!("  {pin}: {o} on the good board, {c} here");
                            n += 1;
                        }
                        None => println!("  {pin}: not in the good board's run"),
                        _ => {}
                    }
                }
                let (sg, sn) = (shorts(&good), shorts(&now));
                for s in sn.iter().filter(|s| !sg.contains(s)) {
                    println!("  short {} here, not on the good board", s.join(" - "));
                    n += 1;
                }
                for s in sg.iter().filter(|s| !sn.contains(s)) {
                    println!("  {} joined on the good board, not here: open?", s.join(" - "));
                    n += 1;
                }
                if n == 0 {
                    println!("  no differences");
                }
            }
        }
        Some("faults") => {
            let secs: f64 = value(&args, "--seconds").and_then(|v| v.parse().ok()).unwrap_or(10.0);
            let (mut dap, mut d) = connect(&args).unwrap_or_else(|e| die(e));
            let demcr = dory_probe::cortexm::read32(&mut dap, dory_probe::cortexm::DEMCR).unwrap_or_else(|e| die(e));
            dory_probe::cortexm::write32(&mut dap, dory_probe::cortexm::DEMCR, demcr | dory_probe::cortexm::VC_HARDERR | dory_probe::cortexm::DEMCR_TRCENA).unwrap_or_else(|e| die(e));
            let s = dory_probe::live::fault_script((secs * 1e6) as u32);
            let mut regs = vec![];
            let mut frame = vec![];
            let done = dory_probe::live::run(&mut d, &s, std::time::Duration::from_secs_f64(secs + 5.0), |ev| {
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
            }).unwrap_or_else(|e| die(e));
            match done {
                dory_probe::engine::Event::Done { reason: 3, .. } => println!("no HardFault in {secs} s"),
                _ if regs.len() >= 5 && frame.len() >= 8 => {
                    println!("HardFault caught (the core is halted at the handler's first instruction):");
                    println!("  CFSR  {:#010x} {}", regs[0], dory_probe::cortexm::cfsr_names(regs[0]).join(" "));
                    println!("  HFSR  {:#010x}{}{}", regs[1], if regs[1] & (1 << 30) != 0 { " FORCED" } else { "" }, if regs[1] & (1 << 1) != 0 { " VECTTBL" } else { "" });
                    let valid = |bit: u32, v: u32| if regs[0] & (1 << bit) != 0 { format!("{v:#010x}") } else { "(not valid: MMARVALID/BFARVALID clear)".into() };
                    println!("  MMFAR {}  BFAR {}", valid(7, regs[2]), valid(15, regs[3]));
                    println!("  stacked at sp {:#010x}: r0 {:#010x} r1 {:#010x} r2 {:#010x} r3 {:#010x} r12 {:#010x} lr {:#010x} pc {:#010x} xpsr {:#010x}", regs[4], frame[0], frame[1], frame[2], frame[3], frame[4], frame[5], frame[6], frame[7]);
                    if let Some(sy) = value(&args, "--syms").map(syms) {
                        if let Some((n, a)) = sy.iter().rev().find(|(_, a)| *a <= frame[6]) {
                            println!("  the faulting pc is {n}+{:#x}", frame[6] - a);
                        }
                    }
                }
                other => println!("ended without a full record: {other:?}"),
            }
            let _ = dory_probe::cortexm::write32(&mut dap, dory_probe::cortexm::DEMCR, demcr);
        }
        Some("flash-f4") => {
            let f = args.get(1).unwrap_or_else(|| usage());
            let at = hex(args.get(2).map(String::as_str).unwrap_or_else(|| usage()));
            let image = std::fs::read(f).unwrap_or_else(|e| {
                eprintln!("dory: {f}: {e}");
                exit(1)
            });
            let (mut dap, mut d) = connect(&args).unwrap_or_else(|e| die(e));
            let t = std::time::Instant::now();
            let r = dory_probe::flash_f4::flash(&mut dap, &mut d, at, &image).unwrap_or_else(|e| die(e));
            println!("{} bytes at {at:#010x} in {:.2} s (read {:.2}, erase {:.2}, program {:.2}, verify {:.2})", image.len(), t.elapsed().as_secs_f64(), r.read_s, r.erase_s, r.program_s, r.verify_s);
            println!(
                "  sectors unchanged {:?}, erased only {:?}, erased and programmed {:?}, programmed without an erase (blank) {:?}; {} bytes written, {} blank 256-byte pages left out",
                r.sectors_same, r.sectors_erase_only, r.sectors_programmed, r.sectors_program_only, r.bytes_written, r.blank_pages_left_out
            );
        }
        // `dory bs write-bsdl --map M.json [--bsdl REF] [--entity NAME] --out F.bsd`: a BSDL written from `dory bs
        // measure --out`'s map, with nothing in its boundary register that wasn't measured; opcodes (and package
        // pins) from REF when given (src/bscan/measured.rs). No probe.
        // `dory bs e200 ...`: the boundary scan and pin checks on an e200 part (src/bscan_e200_cli.rs)
        Some("bs") if args.get(1).map(String::as_str) == Some("e200") => bscan_e200_cli::run(&args),
        Some("bs") if args.get(1).map(String::as_str) == Some("ir") => arm_cli::bs_ir(&args),
        Some("bs") if args.get(1).map(String::as_str) == Some("write-bsdl") => {
            use dory_probe::bscan::{bsdl::Bsdl, measured};
            let read = |p: &str| {
                std::fs::read_to_string(p).unwrap_or_else(|e| {
                    eprintln!("dory: {p}: {e}");
                    exit(1)
                })
            };
            let map_path = value(&args, "--map").unwrap_or_else(|| usage());
            let out = value(&args, "--out").unwrap_or_else(|| usage());
            let map: measured::MeasuredMap = serde_json::from_str(&read(map_path)).unwrap_or_else(|e| {
                eprintln!("dory: {map_path}: {e}");
                exit(1)
            });
            let reference = value(&args, "--bsdl").map(|p| {
                Bsdl::parse(&read(p)).unwrap_or_else(|e| {
                    eprintln!("dory: {p}: {e}");
                    exit(1)
                })
            });
            let entity = value(&args, "--entity").map(str::to_string).unwrap_or_else(|| match &reference {
                Some(r) => format!("{}_MEASURED", r.entity),
                None => "MEASURED_PART".into(),
            });
            let name = std::path::Path::new(map_path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let text = measured::write_bsdl(&map, reference.as_ref(), &entity, &format!("map {name}")).unwrap_or_else(|e| {
                eprintln!("dory bs write-bsdl: {e}");
                exit(1)
            });
            // the file must read back with the same cells
            let back = Bsdl::parse(&text).unwrap_or_else(|e| {
                eprintln!("dory bs write-bsdl: the written file doesn't parse: {e}");
                exit(1)
            });
            let pins = map.pins.iter().filter(|p| back.pin(&p.pin) != Default::default()).count();
            let cells = back.cells.iter().filter(|c| c.port.is_some() || c.function.is_control()).count();
            std::fs::write(out, &text).unwrap_or_else(|e| {
                eprintln!("dory: {out}: {e}");
                exit(1)
            });
            println!(
                "{out}: {} cells, {pins} of {} measured pins written ({cells} measured cells, {} not measured), IR {} bits, {} instructions{}",
                back.boundary_length,
                map.pins.len(),
                back.boundary_length - cells,
                back.instruction_length,
                back.instructions.len(),
                if reference.is_some() { " (opcodes from the reference BSDL)" } else { " (BYPASS only: no reference BSDL)" }
            );
        }
        Some("bs") => {
            use dory_probe::bscan::{bsdl::Bsdl, BsTap, ChainPos, Drive, DrivePolicy, SwjNrst};
            let sub = args.get(1).map(String::as_str).unwrap_or_else(|| usage());
            let bsdl_path = value(&args, "--bsdl").unwrap_or_else(|| {
                eprintln!("dory bs: --bsdl FILE (the part's BSDL)");
                exit(2)
            });
            let bsdl = Bsdl::parse(&std::fs::read_to_string(bsdl_path).unwrap_or_else(|e| {
                eprintln!("dory: {bsdl_path}: {e}");
                exit(1)
            }))
            .unwrap_or_else(|e| {
                eprintln!("dory: {bsdl_path}: {e:?}");
                exit(1)
            });
            let index: usize = value(&args, "--index").and_then(|v| v.parse().ok()).unwrap_or(1);
            let irs: Vec<u8> = value(&args, "--irs").map(|v| v.split(',').map(|x| x.parse().unwrap_or_else(|_| usage())).collect()).unwrap_or(vec![4, 5]);
            let policy = match value(&args, "--safe") {
                Some(p) => DrivePolicy::board(&p.split(',').collect::<Vec<_>>()),
                None => DrivePolicy::default(),
            };
            let allow: Vec<String> = value(&args, "--allow").map(|v| v.split(',').map(str::to_string).collect()).unwrap_or_default();
            let policy = policy.allowing(&allow.iter().map(String::as_str).collect::<Vec<_>>());
            let mut dap = connect_jtag(&args, &irs).unwrap_or_else(|e| die(e));
            let mut t = BsTap::new(bsdl, ChainPos { index, ir_lens: irs.iter().map(|&x| x as usize).collect() }, policy).unwrap_or_else(|e| {
                eprintln!("dory: {e:?}");
                exit(1)
            });
            let pins: Vec<&str> = args[2..].iter().take_while(|a| !a.starts_with("--")).map(String::as_str).collect();
            let bs_die = |e: dory_probe::bscan::BsError| -> ! {
                eprintln!("dory: {e:?}");
                exit(1)
            };
            match sub {
                "length" => {
                    let n = t.check_length(&mut dap).unwrap_or_else(|e| bs_die(e));
                    println!("boundary register: {n} cells, measured by shifting (the BSDL says {})", t.bsdl.boundary_length);
                }
                "sample" => {
                    let smp = t.sample(&mut dap).unwrap_or_else(|e| bs_die(e));
                    let all = smp.pins(&t.bsdl);
                    if pins.is_empty() {
                        let high = all.values().filter(|v| **v).count();
                        println!("{} pins sampled, {high} high", all.len());
                        for (p, v) in &all {
                            print!("{p}={} ", *v as u8);
                        }
                        println!();
                    } else {
                        for p in pins {
                            println!("{p} = {}", smp.pin(&t.bsdl, p).map(|v| v as u8).unwrap_or_else(|e| bs_die(e)));
                        }
                    }
                }
                // `dory bs pins --list FILE`: the pin list's input bits (IDR) against boundary-scan SAMPLE, with every
                // pin pulled up and then down (dulse-design docs/144 §144.9 step 1): the two must agree
                "pins" => {
                    use dory_probe::pins::{hold_pulls, inputs, restore, save, DapRunner, PinList};
                    let path = value(&args, "--list").unwrap_or_else(|| usage());
                    let list: PinList = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| {
                        eprintln!("dory: {path}: {e}");
                        exit(1)
                    }))
                    .unwrap_or_else(|e| {
                        eprintln!("dory: {path}: {e}");
                        exit(1)
                    });
                    dory_probe::cortexm::halt(&mut dap).unwrap_or_else(|e| die(e));
                    // over JTAG, the JTAG pins themselves must be in the list's skips (dulsec debug pins --skip)
                    let saved = save(&list, &mut DapRunner { dap: &mut dap }).unwrap_or_else(|e| die(e));
                    let mut agree = 0;
                    let mut differ = vec![];
                    let mut no_cell = vec![];
                    for up in [true, false] {
                        let step = (|| -> Result<_, String> {
                            hold_pulls(&list, &mut DapRunner { dap: &mut dap }, &saved, up).map_err(|e| e.to_string())?;
                            std::thread::sleep(std::time::Duration::from_millis(5));
                            let idr = inputs(&list, &mut DapRunner { dap: &mut dap }).map_err(|e| e.to_string())?;
                            // the transfers to the core's TAP left this one in BYPASS: select SAMPLE again
                            t.forget();
                            Ok((idr, t.sample(&mut dap).map_err(|e| format!("{e:?}"))?))
                        })();
                        let (idr, smp) = step.unwrap_or_else(|e| {
                            let _ = restore(&list, &mut DapRunner { dap: &mut dap }, &saved);
                            eprintln!("dory bs pins: {e} (registers put back as far as the wire allowed)");
                            exit(1)
                        });
                        if flag(&args, "--cells") {
                            let ones: Vec<String> = t.bsdl.cells.iter().filter(|c| smp.cells[c.num]).map(|c| format!("{}:{}:{:?}", c.num, c.port.clone().unwrap_or("*".into()), c.function)).collect();
                            let idr1: Vec<&String> = idr.iter().filter(|(_, v)| *v).map(|(n, _)| n).collect();
                            println!("pulled {}: SAMPLE cells at 1 ({}): {}", if up { "up" } else { "down" }, ones.len(), if up { "(not listed)".to_string() } else { ones.join(" ") });
                            if !up {
                                println!("  IDR at 1: {idr1:?}");
                            }
                        }
                        for (name, v) in idr {
                            match smp.pin(&t.bsdl, &name) {
                                Ok(b) if b == v => agree += 1,
                                Ok(b) => differ.push(format!("{name} pulled {}: IDR {} SAMPLE {}", if up { "up" } else { "down" }, v as u8, b as u8)),
                                Err(_) => {
                                    if up {
                                        no_cell.push(name)
                                    }
                                }
                            }
                        }
                    }
                    restore(&list, &mut DapRunner { dap: &mut dap }, &saved).unwrap_or_else(|e| die(e));
                    println!("{agree} pin readings agree between IDR and SAMPLE, {} differ ({} pins with no input cell in the BSDL{})", differ.len(), no_cell.len(), if no_cell.is_empty() { String::new() } else { format!(": {}", no_cell.join(" ")) });
                    for d in &differ {
                        println!("  {d}");
                    }
                }
                // `dory bs measure --list FILE`: the measured cell map (dulse-design docs/144 §144.8, Q10). For each
                // pin the pull pass finds floating, by SAMPLE while the core drives it: the input cell (the pull up and
                // down), the control cell (the pin switched between input and output at the level its pull already
                // gives it, so nothing on the wire moves) and the output cell (the pin driven high and low: what follows
                // that isn't the input cell; in SAMPLE an output cell only follows while the pin is an output). Then under EXTEST each pin is driven by those cells alone, high then low, each for one scan of
                // a program on the probe, and its input cell must follow; the first pin that doesn't, or any held
                // pin's input cell changing, stops it. The map is compared with the BSDL last.
                "measure" => {
                    use dory_probe::bscan::learn::learn_pin;
                    use dory_probe::pins::{check, hold_pulls, restore, save, Class, DapRunner, Hold, PinList, Settings};
                    let path = value(&args, "--list").unwrap_or_else(|| usage());
                    let list: PinList = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| {
                        eprintln!("dory: {path}: {e}");
                        exit(1)
                    }))
                    .unwrap_or_else(|e| {
                        eprintln!("dory: {path}: {e}");
                        exit(1)
                    });
                    // what a BSDL needs that the chain itself gives, measured before anything else: this TAP's IDCODE and
                    // IR length (and its IR capture) from the chain scan, the boundary register's length by shifting
                    let chain = dory_probe::jtag::scan_chain(&mut dap).unwrap_or_else(|e| die(e));
                    t.forget();
                    let tap_idcode = chain.taps.get(index).and_then(|x| x.idcode);
                    let (ir_length, ir_capture) = match &chain.ir {
                        // the split: the one that fits the capture rule, or the --irs split if it is one of several that fit
                        Some(ir) if chain.taps.len() == t.pos.ir_lens.len() => match ir.guess().map(|g| g.to_vec()).or_else(|| ir.candidates.iter().find(|c| **c == t.pos.ir_lens).cloned()) {
                            Some(split) => {
                                let off: usize = split[..index].iter().sum();
                                let cap: String = ir.capture[off..off + split[index]].iter().rev().map(|&b| if b { '1' } else { '0' }).collect();
                                (Some(split[index]), Some(cap))
                            }
                            None => (None, None),
                        },
                        _ => (None, None),
                    };
                    let measured_len = t.measure_length(&mut dap, 4096).unwrap_or_else(|e| bs_die(e));
                    t.forget();
                    println!(
                        "measured from the chain: {} TAPs, this one's IDCODE {}, IR {} bits (capture {}), boundary register {} cells (the BSDL says IR {}, {} cells)",
                        chain.taps.len(),
                        tap_idcode.map(|v| format!("{v:#010x}")).unwrap_or("none".into()),
                        ir_length.map(|v| v.to_string()).unwrap_or("?".into()),
                        ir_capture.as_deref().unwrap_or("?"),
                        measured_len.map(|v| v.to_string()).unwrap_or("?".into()),
                        t.bsdl.instruction_length,
                        t.bsdl.boundary_length
                    );
                    dory_probe::cortexm::halt(&mut dap).unwrap_or_else(|e| die(e));
                    let t0 = std::time::Instant::now();
                    let classes = check(&list, &mut DapRunner { dap: &mut dap }, Settings { walk: false, ..Default::default() }).unwrap_or_else(|e| die(e));
                    let class_of = |n: &str| classes.pins.iter().find(|r| r.name == n).map(|r| r.class);
                    let floating: Vec<&dory_probe::pins::Pin> = list.pins.iter().filter(|p| p.skip.is_none() && p.never_drive.is_none() && class_of(&p.name) == Some(Class::F)).collect();
                    let watched: Vec<&dory_probe::pins::Pin> = list.pins.iter().filter(|p| p.skip.is_none() && matches!(class_of(&p.name), Some(Class::H) | Some(Class::L))).collect();
                    let saved = save(&list, &mut DapRunner { dap: &mut dap }).unwrap_or_else(|e| die(e));
                    hold_pulls(&list, &mut DapRunner { dap: &mut dap }, &saved, false).unwrap_or_else(|e| die(e));
                    let mut hold = Hold::new(&list, &saved, false);
                    let mut base = vec![];
                    for _ in 0..16 {
                        t.forget();
                        base.push(t.sample(&mut dap).unwrap_or_else(|e| bs_die(e)).cells);
                    }
                    let noisy: Vec<usize> = (0..base[0].len()).filter(|&c| base.iter().any(|s| s[c] != base[0][c])).collect();
                    // the measured safe image: every pin an input, so each control cell captures its disabled value
                    let measured_safe = base[0].clone();
                    use dory_probe::bscan::measured::{MeasuredMap, MeasuredPin as Cells};
                    let mut map: Vec<Cells> = vec![];
                    let clean = |v: Vec<usize>| -> Vec<usize> { v.into_iter().filter(|c| !noisy.contains(c)).collect() };
                    let mut fail = None;
                    for p in &floating {
                        // a slow net (PA3/PA6's RC, PA9) gets the settle its class needed before each sample
                        let settle = classes.pins.iter().find(|r| r.name == p.name).filter(|r| r.slow).map(|r| std::time::Duration::from_micros(r.settle_us as u64));
                        let r = (|| -> Result<Cells, dory_probe::bscan::BsError> {
                            let inp = learn_pin(&mut t, &mut dap, &p.name, |dap, l| {
                                hold.set(&mut DapRunner { dap }, if l { &p.ops.pull_up } else { &p.ops.pull_down })?;
                                if let Some(d) = settle {
                                    std::thread::sleep(d);
                                }
                                Ok(())
                            })?;
                            hold.set(&mut DapRunner { dap: &mut dap }, &p.ops.pull_down)?;
                            let out = learn_pin(&mut t, &mut dap, &p.name, |dap, l| hold.set(&mut DapRunner { dap }, if l { &p.ops.drive_high } else { &p.ops.drive_low }).map_err(Into::into))?;
                            hold.set(&mut DapRunner { dap: &mut dap }, &p.ops.pull_down)?;
                            // an input with its pull-down, or driven low: the wire stays at 0
                            let ctl = learn_pin(&mut t, &mut dap, &p.name, |dap, l| hold.set(&mut DapRunner { dap }, if l { &p.ops.drive_low } else { &p.ops.pull_down }).map_err(Into::into))?;
                            hold.set(&mut DapRunner { dap: &mut dap }, &p.ops.pull_down)?;
                            let input = clean(inp.followed);
                            // (cell, the value it holds with the output on)
                            let control: Vec<(usize, bool)> = clean(ctl.followed)
                                .into_iter()
                                .map(|c| (c, true))
                                .chain(clean(ctl.inverted).into_iter().map(|c| (c, false)))
                                .filter(|(c, _)| !input.contains(c))
                                .collect();
                            let output: Vec<usize> = clean(out.followed).into_iter().filter(|c| !input.contains(c) && !control.iter().any(|k| k.0 == *c)).collect();
                            Ok(Cells { pin: p.name.clone(), input, output, control, extest: "not run".into() })
                        })();
                        match r {
                            Ok(c) => map.push(c),
                            Err(e) => {
                                fail = Some(format!("{}: {e:?}", p.name));
                                break;
                            }
                        }
                    }
                    let _ = restore(&list, &mut DapRunner { dap: &mut dap }, &saved);
                    if let Some(e) = fail {
                        eprintln!("dory bs measure: {e} (registers put back)");
                        exit(1)
                    }
                    let learn_s = t0.elapsed().as_secs_f64();
                    // EXTEST: each pin with exactly one cell of each kind, driven by them alone
                    let mut nrst = SwjNrst::new("NRST");
                    t.extest_begin(&mut dap, &mut nrst).unwrap_or_else(|e| bs_die(e));
                    let latches = t.image().to_vec();
                    // input cells are don't-cares in a safe image (they capture whatever the pin is)
                    let diff: Vec<usize> = (0..latches.len()).filter(|&i| !noisy.contains(&i) && latches[i] != measured_safe[i] && !t.bsdl.cells.get(i).is_some_and(|c| c.function.observes_pin())).collect();
                    let before = t.read(&mut dap).unwrap_or_else(|e| bs_die(e)).cells;
                    let mut d = dory_probe::usb::DoryIface::open(value(&args, "--probe")).unwrap_or_else(|e| die(e));
                    let off = t.pos.dr_offset();
                    let mut stopped = None;
                    let t1 = std::time::Instant::now();
                    for c in map.iter_mut() {
                        if c.input.len() != 1 || c.output.len() != 1 || c.control.len() != 1 {
                            c.extest = "skipped: not exactly one cell of each kind".into();
                            continue;
                        }
                        let (i, o, (k, on)) = (c.input[0], c.output[0], c.control[0]);
                        let mut hi = latches.clone();
                        hi[k] = on;
                        hi[o] = true;
                        let mut lo = hi.clone();
                        lo[o] = false;
                        // each drive lasts one scan: the next scan's update puts the safe image back, and its capture
                        // (before that update) sees the pin as the drive left it
                        let scans = vec![
                            (t.pos.dr_bits(&latches), Some(i + off)),
                            (t.pos.dr_bits(&hi), None),
                            (t.pos.dr_bits(&latches), Some(i + off)),
                            (t.pos.dr_bits(&lo), None),
                            (t.pos.dr_bits(&latches), Some(i + off)),
                        ];
                        let prog = dory_probe::bscan::spi::Program::from_images(t.chain_image(), &scans).unwrap_or_else(|e| bs_die(e));
                        use dory_probe::bscan::spi::Runner;
                        // the program only scans DR, so the TAP still holds EXTEST
                        let kept = dory_probe::bscan::engine_runner::EngineRunner { d: &mut d, runs: 0 }.run(&prog).unwrap_or_else(|e| bs_die(e));
                        let now = t.read(&mut dap).unwrap_or_else(|e| bs_die(e)).cells;
                        let moved: Vec<String> = watched
                            .iter()
                            .filter_map(|w| {
                                let ic = t.bsdl.pin(&w.name).input?;
                                (now[ic] != before[ic]).then(|| w.name.clone())
                            })
                            .collect();
                        if kept.len() < 3 || !kept[1] || kept[2] {
                            c.extest = format!("FAILED: input cell read {kept:?} (want before, 1, 0)");
                            stopped = Some(format!("{} didn't follow its cells under EXTEST", c.pin));
                            break;
                        }
                        if !moved.is_empty() {
                            c.extest = "drove, but held pins moved".into();
                            stopped = Some(format!("after {}, held pins changed: {}", c.pin, moved.join(" ")));
                            break;
                        }
                        c.extest = "drove high and low".into();
                    }
                    let extest_s = t1.elapsed().as_secs_f64();
                    t.extest_end(&mut dap, &mut nrst).unwrap_or_else(|e| bs_die(e));
                    // against the BSDL
                    let mut agree = 0;
                    let mut differ = vec![];
                    for c in &map {
                        let b = t.bsdl.pin(&c.pin);
                        let want_ctl = b.control.map(|r| (r.cell, !r.disable));
                        let ok = b.input.is_some_and(|x| c.input == vec![x]) && b.output.is_some_and(|x| c.output == vec![x]) && want_ctl.is_some_and(|x| c.control == vec![x]);
                        if ok {
                            agree += 1;
                        } else {
                            differ.push(format!("{}: measured input {:?} output {:?} control {:?}; the BSDL {:?} {:?} {:?}", c.pin, c.input, c.output, c.control, b.input, b.output, want_ctl));
                        }
                    }
                    let driven = map.iter().filter(|c| c.extest == "drove high and low").count();
                    println!("{} floating pins: cells learned by SAMPLE in {learn_s:.1} s; under EXTEST {driven} driven high and low by their own cells in {extest_s:.1} s", map.len());
                    println!("cells that moved with nothing driven: {noisy:?}");
                    println!("the BSDL's safe image and the measured one (SAMPLE, every pin an input) differ at {} cell(s), input cells aside{}", diff.len(), if diff.is_empty() { String::new() } else { format!(": {:?}", &diff[..diff.len().min(16)]) });
                    println!("against the BSDL: {agree} pins have the same input, output and control cell and enable value, {} differ", differ.len());
                    for x in &differ {
                        println!("  {x}");
                    }
                    if let Some(s) = &stopped {
                        println!("stopped: {s}");
                    }
                    if let Some(out) = value(&args, "--out") {
                        std::fs::write(out, serde_json::to_string_pretty(&MeasuredMap {
                            noisy: noisy.clone(),
                            safe_image_differs_at: diff.clone(),
                            pins: map.clone(),
                            boundary_length: measured_len,
                            ir_length,
                            ir_capture: ir_capture.clone(),
                            idcode: tap_idcode.map(|v| format!("{v:#010x}")),
                            safe_image: Some(measured_safe.iter().map(|&b| if b { '1' } else { '0' }).collect()),
                        })
                        .unwrap()).unwrap_or_else(|e| {
                            eprintln!("dory: {out}: {e}");
                            exit(1)
                        });
                    }
                }
                // `dory bs learn --list FILE`: every pin the pull pass finds floating (and the list lets be driven) driven
                // by the core through the list's own ops while SAMPLE watches; the learned cells against the BSDL
                // (dulse-design docs/144 §144.8: the input-cell half of a measured BSDL). `--out F` saves the map.
                "learn" if value(&args, "--list").is_some() => {
                    use dory_probe::pins::{check, hold_pulls, restore, save, Class, DapRunner, Hold, PinList, Settings};
                    let path = value(&args, "--list").unwrap();
                    let list: PinList = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| {
                        eprintln!("dory: {path}: {e}");
                        exit(1)
                    }))
                    .unwrap_or_else(|e| {
                        eprintln!("dory: {path}: {e}");
                        exit(1)
                    });
                    dory_probe::cortexm::halt(&mut dap).unwrap_or_else(|e| die(e));
                    let t0 = std::time::Instant::now();
                    let classes = check(&list, &mut DapRunner { dap: &mut dap }, Settings { walk: false, ..Default::default() }).unwrap_or_else(|e| die(e));
                    let floating: Vec<&dory_probe::pins::Pin> = list.pins.iter().filter(|p| p.skip.is_none() && p.never_drive.is_none() && classes.pins.iter().any(|r| r.name == p.name && r.class == Class::F)).collect();
                    let saved = save(&list, &mut DapRunner { dap: &mut dap }).unwrap_or_else(|e| die(e));
                    hold_pulls(&list, &mut DapRunner { dap: &mut dap }, &saved, false).unwrap_or_else(|e| die(e));
                    let mut hold = Hold::new(&list, &saved, false);
                    // cells that change with nothing driven (a clock on the pin: PA1, PH0 on the Nucleo) are left out
                    // of every pin's learned cells; found by sampling, not from the BSDL
                    let mut base = vec![];
                    for _ in 0..16 {
                        t.forget();
                        base.push(t.sample(&mut dap).unwrap_or_else(|e| bs_die(e)).cells);
                    }
                    let noisy: Vec<usize> = (0..base[0].len()).filter(|&c| base.iter().any(|s| s[c] != base[0][c])).collect();
                    let mut learned = vec![];
                    let mut err = None;
                    for p in &floating {
                        let r = dory_probe::bscan::learn::learn_pin(&mut t, &mut dap, &p.name, |dap, level| {
                            hold.set(&mut DapRunner { dap }, if level { &p.ops.drive_high } else { &p.ops.drive_low }).map_err(Into::into)
                        });
                        let back = hold.set(&mut DapRunner { dap: &mut dap }, &p.ops.pull_down);
                        match (r, back) {
                            (Ok(mut l), Ok(())) => {
                                l.followed.retain(|c| !noisy.contains(c));
                                l.inverted.retain(|c| !noisy.contains(c));
                                learned.push(l)
                            }
                            (Err(e), _) => {
                                err = Some(format!("{e:?}"));
                                break;
                            }
                            (_, Err(e)) => {
                                err = Some(e.to_string());
                                break;
                            }
                        }
                    }
                    let _ = restore(&list, &mut DapRunner { dap: &mut dap }, &saved);
                    if let Some(e) = err {
                        eprintln!("dory bs learn: {e} (registers put back)");
                        exit(1)
                    }
                    let checks = dory_probe::bscan::learn::compare(&t.bsdl, &learned);
                    let count = |v: dory_probe::bscan::learn::Verdict| checks.iter().filter(|c| c.verdict == v).count();
                    use dory_probe::bscan::learn::Verdict;
                    println!(
                        "{} floating pins driven by the core while SAMPLE watched ({:.1} s): {} agree with the BSDL, {} disagree, {} not seen, {} with no input cell in the BSDL",
                        learned.len(),
                        t0.elapsed().as_secs_f64(),
                        count(Verdict::Agrees),
                        count(Verdict::Disagrees),
                        count(Verdict::NotSeen),
                        count(Verdict::NotInBsdl)
                    );
                    println!("  cells left out as changing with nothing driven: {noisy:?}");
                    for c in checks.iter().filter(|c| c.verdict != Verdict::Agrees) {
                        println!("  {c:?}");
                    }
                    if let Some(out) = value(&args, "--out") {
                        std::fs::write(out, serde_json::to_string_pretty(&serde_json::json!({ "noisy": noisy, "learned": learned, "checks": checks })).unwrap()).unwrap_or_else(|e| {
                            eprintln!("dory: {out}: {e}");
                            exit(1)
                        });
                    }
                }
                "learn" => {
                    // the core halted, so only these writes move the pins
                    dory_probe::cortexm::halt(&mut dap).unwrap_or_else(|e| die(e));
                    let mut learned = vec![];
                    for p in &pins {
                        let (base, port, n) = stm32f4_port(p).unwrap_or_else(|| {
                            eprintln!("dory bs learn: {p} is not an STM32F4 GPIO name");
                            exit(2)
                        });
                        let en = dory_probe::cortexm::read32(&mut dap, 0x4002_3830).unwrap_or_else(|e| die(e));
                        dory_probe::cortexm::write32(&mut dap, 0x4002_3830, en | (1 << port)).unwrap_or_else(|e| die(e));
                        let moder = dory_probe::cortexm::read32(&mut dap, base).unwrap_or_else(|e| die(e));
                        dory_probe::cortexm::write32(&mut dap, base, (moder & !(3 << (2 * n))) | (1 << (2 * n))).unwrap_or_else(|e| die(e));
                        let l = dory_probe::bscan::learn::learn_pin(&mut t, &mut dap, p, |dap, level| {
                            // BSRR: set in bits 15:0, reset in 31:16
                            dory_probe::cortexm::write32(dap, base + 0x18, if level { 1 << n } else { 1 << (n + 16) }).map_err(Into::into)
                        })
                        .unwrap_or_else(|e| bs_die(e));
                        dory_probe::cortexm::write32(&mut dap, base, moder).unwrap_or_else(|e| die(e));
                        learned.push(l);
                    }
                    for c in dory_probe::bscan::learn::compare(&t.bsdl, &learned) {
                        println!("{c:?}");
                    }
                }
                "drive" => {
                    let mut want = vec![];
                    for p in &pins {
                        let (name, v) = p.split_once('=').unwrap_or_else(|| usage());
                        want.push((name.to_string(), if v == "1" { Drive::High } else { Drive::Low }));
                    }
                    let mut nrst = SwjNrst::new("NRST");
                    t.extest_begin(&mut dap, &mut nrst).unwrap_or_else(|e| bs_die(e));
                    let refs: Vec<(&str, Drive)> = want.iter().map(|(n, d)| (n.as_str(), *d)).collect();
                    let r = t.drive(&mut dap, &refs);
                    let back = t.read(&mut dap);
                    t.extest_end(&mut dap, &mut nrst).unwrap_or_else(|e| bs_die(e));
                    let _ = r.unwrap_or_else(|e| bs_die(e));
                    let back = back.unwrap_or_else(|e| bs_die(e));
                    for w in &t.warnings {
                        eprintln!("warning: {w}");
                    }
                    for (n, d) in &want {
                        println!("{n}: driven {}, reads back {}", matches!(d, Drive::High) as u8, back.pin(&t.bsdl, n).map(|v| v as u8).unwrap_or_else(|e| bs_die(e)));
                    }
                }
                // a program that toggles PIN every scan and keeps its input cell, run from the host and on the
                // probe: the kept bits must be the drive pattern one scan late (a scan's capture sees the pins as
                // the scan before it left them), the same both ways
                "toggle" => {
                    let pin = *pins.first().unwrap_or_else(|| usage());
                    let scans: usize = value(&args, "--scans").and_then(|v| v.parse().ok()).unwrap_or(1000);
                    let mut nrst = SwjNrst::new("NRST");
                    t.extest_begin(&mut dap, &mut nrst).unwrap_or_else(|e| bs_die(e));
                    let input = t.cells_of(pin).unwrap_or_else(|e| bs_die(e)).input.unwrap_or_else(|| {
                        eprintln!("dory bs toggle: {pin} has no input cell");
                        exit(2)
                    }) + t.pos.dr_offset();
                    let mut lo = t.image().to_vec();
                    dory_probe::bscan::set_pin(&t.bsdl, &mut lo, pin, Drive::Low).unwrap_or_else(|e| bs_die(e));
                    let mut hi = lo.clone();
                    dory_probe::bscan::set_pin(&t.bsdl, &mut hi, pin, Drive::High).unwrap_or_else(|e| bs_die(e));
                    for w in t.warnings.iter() {
                        eprintln!("warning: {w}");
                    }
                    let start = t.chain_image();
                    let imgs: Vec<(Vec<bool>, Option<usize>)> = (0..scans).map(|k| (t.pos.dr_bits(if k % 2 == 0 { &hi } else { &lo }), Some(input))).collect();
                    let prog = dory_probe::bscan::spi::Program::from_images(start, &imgs).unwrap_or_else(|e| bs_die(e));
                    use dory_probe::bscan::spi::Runner;
                    let t0 = std::time::Instant::now();
                    let host = dory_probe::bscan::spi::HostRunner::new(&mut dap).run(&prog).unwrap_or_else(|e| bs_die(e));
                    let host_s = t0.elapsed().as_secs_f64();
                    let mut d = dory_probe::usb::DoryIface::open(value(&args, "--probe")).unwrap_or_else(|e| die(e));
                    let t1 = std::time::Instant::now();
                    let probe = dory_probe::bscan::engine_runner::EngineRunner { d: &mut d, runs: 0 }.run(&prog).unwrap_or_else(|e| bs_die(e));
                    let probe_s = t1.elapsed().as_secs_f64();
                    t.forget();
                    t.extest_end(&mut dap, &mut nrst).unwrap_or_else(|e| bs_die(e));
                    // scan k drives hi when k is even; its capture sees scan k-1's level
                    let want: Vec<bool> = (0..scans).map(|k| k > 0 && (k - 1) % 2 == 0).collect();
                    let agree = |v: &[bool]| v.iter().zip(&want).skip(1).filter(|(a, b)| a == b).count();
                    println!("{scans} scans of {} bits toggling {pin}:", prog.length);
                    println!("  host-driven: {:.3} s ({:.0} scans/s), {} of {} kept bits as expected", host_s, scans as f64 / host_s, agree(&host), scans - 1);
                    println!("  on the probe: {:.3} s ({:.0} scans/s), {} of {} kept bits as expected", probe_s, scans as f64 / probe_s, agree(&probe), scans - 1);
                    println!("  the two runners {}", if host == probe { "kept the same bits" } else { "differ" });
                }
                _ => usage(),
            }
        }
        // SWO in UART mode on the target's trace pin (TDO's, PB3 on an STM32F4), to the Dory data port:
        // TRCENA, the trace pin on (DBGMCU_CR TRACE_IOEN, async), the TPIU in NRZ at cpu_hz / baud, the ITM
        // unlocked and on with stimulus port 0 (Armv7-M C1.10, the Cortex-M4 TRM's TPIU, RM0090 §38.16.3)
        Some("swo") => {
            let off = args.get(1).map(String::as_str) == Some("off");
            let baud: u32 = value(&args, "--baud").and_then(|v| v.parse().ok()).unwrap_or(1_000_000);
            let cpu: u32 = value(&args, "--cpu-hz").and_then(|v| v.parse().ok()).unwrap_or(16_000_000);
            let (mut dap, mut d) = connect(&args).unwrap_or_else(|e| die(e));
            if off {
                d.request(&[&[0x09u8][..], &0u32.to_le_bytes()].concat()).unwrap_or_else(|e| die(e));
                println!("the Dory data port carries RTT again");
                return;
            }
            use dory_probe::cortexm::{read32, write32, DEMCR, DEMCR_TRCENA};
            let w = |dap: &mut Dap<dory_probe::usb::UsbProbe>, a: u32, v: u32| write32(dap, a, v).unwrap_or_else(|e| die(e));
            let demcr = read32(&mut dap, DEMCR).unwrap_or_else(|e| die(e));
            w(&mut dap, DEMCR, demcr | DEMCR_TRCENA);
            let dbg = read32(&mut dap, 0xE004_2004).unwrap_or_else(|e| die(e));
            w(&mut dap, 0xE004_2004, (dbg & !(3 << 6)) | (1 << 5)); // TRACE_IOEN, TRACE_MODE async
            w(&mut dap, 0xE004_0004, 1); // TPI_CSPSR: port size 1
            w(&mut dap, 0xE004_00F0, 2); // TPI_SPPR: NRZ (UART)
            w(&mut dap, 0xE004_0010, (cpu / baud).saturating_sub(1)); // TPI_ACPR
            w(&mut dap, 0xE004_0304, 0x100); // TPI_FFCR: formatter off
            w(&mut dap, 0xE000_0FB0, 0xC5AC_CE55); // ITM_LAR
            w(&mut dap, 0xE000_0E80, 0x0001_0005); // ITM_TCR: TraceBusID 1, SYNCENA, ITMENA
            w(&mut dap, 0xE000_0E40, 0); // ITM_TPR
            w(&mut dap, 0xE000_0E00, 1); // ITM_TER: port 0
            d.request(&[&[0x09u8][..], &baud.to_le_bytes()].concat()).unwrap_or_else(|e| die(e));
            println!("SWO at {baud} baud ({} Hz core / {}): ITM port 0's text is on the Dory data port", cpu, cpu / baud);
        }
        Some("info") => {
            let r = dory_probe::usb::DoryIface::open(value(&args, "--probe")).and_then(|mut d| d.request(&[0x00]));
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
            let r = dory_probe::usb::DoryIface::open(value(&args, "--probe")).and_then(|mut d| {
                // GP8 and GP9: nothing of Dory's on them, the control (a pin nothing holds must follow both pulls)
                let mask: u32 = (1 << 1) | (1 << 2) | (1 << 3) | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9);
                let mut pads = |pull: u8| -> Result<u32, dory_probe::dap::Error> {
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
            let r = (|| -> Result<Vec<u8>, dory_probe::dap::Error> {
                // above 20 MHz the sample point needs the input synchroniser out of the way (dory doctor step 6)
                {
                    let mut d = dory_probe::usb::DoryIface::open(serial)?;
                    let sys = dory_probe::doctor::clk_sys(&mut d)?;
                    dory_probe::doctor::insync(&mut d, dory_probe::doctor::DEFAULT_MAP.1, dory_probe::doctor::actual_swclk(sys, khz * 1000) > 20_000_000)?;
                }
                // connect and power up through CMSIS-DAP, as `dory scan` does
                let mut dap = Dap::new(dory_probe::usb::UsbProbe::open(serial)?);
                dap.swj_clock(khz * 1000)?;
                dory_probe::adi::scan_swd(&mut dap)?;
                drop(dap);
                let mut d = dory_probe::usb::DoryIface::open(serial)?;
                if let Ok(sys) = dory_probe::doctor::clk_sys(&mut d) {
                    actual_hz.set(dory_probe::doctor::actual_swclk(sys, khz * 1000));
                }
                let mut s = dory_probe::engine::Script::new();
                dory_probe::engine::read_script(&mut s, 0, addr, bytes.div_ceil(4), false);
                let f = d.request(&[&[0x01u8][..], &s.0].concat())?;
                if f.get(1) != Some(&0) {
                    return Err(dory_probe::dap::Error::Transport(format!("script refused: {f:02x?}")));
                }
                let mut out = vec![];
                loop {
                    match dory_probe::engine::decode(&d.recv(std::time::Duration::from_secs(10))?) {
                        Some(dory_probe::engine::Event::Record { data, .. }) => {
                            for w in dory_probe::engine::block_words(&data)? {
                                out.extend(w.to_le_bytes());
                            }
                        }
                        Some(dory_probe::engine::Event::Done { reason, .. }) => {
                            if reason != 0 {
                                return Err(dory_probe::dap::Error::Transport(format!("script ended: {}", dory_probe::engine::done_reason(reason))));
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
        Some("e200") => e200_cli::run(&args),
        Some("flash-mpc56") => e200_cli::run_flash(&args),
        Some("tck-scan") => tck_cli::run(&args),
        Some("tck-cache") => tck_cli::run_cache(&args),
        Some(c) if arm_cli::COMMANDS.contains(&c) => arm_cli::run(&args),
        Some("bootsel") => match dory_probe::usb::bootsel(value(&args, "--probe"), std::time::Duration::from_secs(10)) {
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
