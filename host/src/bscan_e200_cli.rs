//! `dory bs e200 ...`: docs/144's board checks and boundary scan on an e200 part (the MPC5606BK on the
//! TRK-MPC560xB), through the one TAP the JTAGC and the OnCE share (src/bscan/e200.rs). Every command that touches
//! the part resets it into debug first (the pads at their reset state, no BAM code run), and at the end leaves
//! the JTAGC holding IDCODE (EXTEST off) and pulses nRESET with no debug request, so the part boots as it would.
//! Only RM Table 35-3's documented instructions are loaded. Never run the Arm `dory bs` commands on this part:
//! their DAP transfers load the JTAG-DP's DPACC, 0b01010, a factory-debug code in the JTAGC.

use dory_probe::bscan::bsdl::Bsdl;
use dory_probe::bscan::e200::{self as be, OnceBs, Port, PortRunner};
use dory_probe::bscan::{measured, safe_image, siul};
use dory_probe::dap::{Dap, Error, Port as DapPort};
use dory_probe::e200::{self, Once};
use dory_probe::pins::{self, PinList};
use dory_probe::usb::UsbProbe;
use std::process::exit;
use std::time::{Duration, Instant};

pub const USAGE: &str = "       dory bs e200 list --board TRK.csv --out LIST.json            (no probe)
       dory bs e200 ir [--bsdl B]                      the IR's documented instructions and their registers
       dory bs e200 survey --list L --bsdl B           GPDI against SAMPLE, pulled up then down
       dory bs e200 pulls-off --list L --bsdl B        how long floating pads keep a level with SAMPLE loaded
       dory bs e200 pins --list L [--no-walk] [--out R.json] [--against GOOD.json]
       dory bs e200 measure --list L [--bsdl B] [--no-extest] [--out MAP.json]
       dory bs e200 write-bsdl --map MAP.json --out F.bsd [--entity NAME]  (no probe; RM Table 35-3's opcodes)
       dory bs e200 diff --bsdl MEASURED.bsd --ref VENDOR.bsd          (no probe)
         (with --probe SERIAL [--khz N, default 1000])";

fn flag(args: &[String], f: &str) -> bool {
    args.iter().any(|a| a == f)
}

fn value<'a>(args: &'a [String], f: &str) -> Option<&'a str> {
    args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn need<'a>(args: &'a [String], f: &str) -> &'a str {
    value(args, f).unwrap_or_else(|| {
        eprintln!("dory bs e200: {f} is needed\n{USAGE}");
        exit(2)
    })
}

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| {
        eprintln!("dory bs e200: {p}: {e}");
        exit(1)
    })
}

fn write(p: &str, s: &str) {
    std::fs::write(p, s).unwrap_or_else(|e| {
        eprintln!("dory bs e200: {p}: {e}");
        exit(1)
    })
}

fn bsdl(p: &str) -> Bsdl {
    Bsdl::parse(&read(p)).unwrap_or_else(|e| {
        eprintln!("dory bs e200: {p}: {e:?}");
        exit(1)
    })
}

fn list(p: &str) -> PinList {
    let l: PinList = serde_json::from_str(&read(p)).unwrap_or_else(|e| {
        eprintln!("dory bs e200: {p}: {e}");
        exit(1)
    });
    l.check().unwrap_or_else(|e| {
        eprintln!("dory bs e200: {p}: {e}");
        exit(1)
    });
    l
}

type B = OnceBs<UsbProbe>;

/// JTAG at --khz, the JTAGC's IDCODE, the OnCE, and a reset into debug
fn connect(args: &[String]) -> Result<(B, u32), Error> {
    let serial = value(args, "--probe");
    {
        // a script left running by an earlier host would share the wire
        let mut d = dory_probe::usb::DoryIface::open(serial)?;
        d.request(&[0x02])?;
        std::thread::sleep(Duration::from_millis(50));
        while d.recv(Duration::from_millis(100)).is_ok() {}
    }
    let mut dap = Dap::new(UsbProbe::open(serial)?);
    let _ = dap.disconnect();
    dap.connect(DapPort::Jtag)?;
    let khz: u32 = value(args, "--khz").and_then(|v| v.parse().ok()).unwrap_or(1000);
    dap.swj_clock(khz * 1000)?;
    let id = e200::idcode(&mut dap)?;
    if id != 0x06A4_401D {
        return Err(Error::Transport(format!("IDCODE {id:#010x}: not the MPC5606BK this was built for (0x06A4401D)")));
    }
    let o = Once::attach(dap, false)?;
    let mut b = OnceBs::new(o);
    b.reset_halt()?;
    Ok((b, id))
}

/// The run's end, whatever happened: EXTEST off, nRESET pulsed, IDCODE loaded
fn finish(mut b: B) {
    match b.finish() {
        Ok(()) => println!("(left with the JTAGC holding IDCODE and the part reset to run)"),
        Err(e) => {
            eprintln!("dory bs e200: putting the part back: {e}");
            exit(1)
        }
    }
}

fn or_finish<T>(b: &mut Option<B>, r: Result<T, Error>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => {
            eprintln!("dory bs e200: {e}");
            if let Some(x) = b.take() {
                finish(x);
            }
            exit(1)
        }
    }
}

macro_rules! tryb {
    ($b:ident, $e:expr) => {{
        let r = $e;
        or_finish(&mut $b, r)
    }};
}

fn image_of(bs: Option<&Bsdl>, len: usize) -> Vec<bool> {
    match bs {
        Some(b) => safe_image(b),
        None => vec![false; len],
    }
}

pub fn run(args: &[String]) {
    let sub = args.get(2).map(String::as_str).unwrap_or("");
    match sub {
        "list" => {
            let board = need(args, "--board");
            let rows = siul::read_board(&read(board)).unwrap_or_else(|e| {
                eprintln!("dory bs e200: {board}: {e}");
                exit(1)
            });
            let name = std::path::Path::new(board).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let l = siul::pin_list("mpc5606bk", &rows, &format!("dory bs e200 list from {name} (SIUL PCR/PGPDO/PGPDI, MPC5606BK RM Rev. 2 ch. 20)"));
            l.check().unwrap();
            write(need(args, "--out"), &serde_json::to_string_pretty(&l).unwrap());
            let n = |f: &dyn Fn(&pins::Pin) -> bool| l.pins.iter().filter(|p| f(p)).count();
            println!("{} pads: {} driven when floating, {} pulled only, {} skipped", l.pins.len(), n(&|p| p.skip.is_none() && p.never_drive.is_none()), n(&|p| p.never_drive.is_some()), n(&|p| p.skip.is_some()));
        }
        // a BSDL from measure's map, with RM Table 35-3's opcodes (the vendor BSDL for the MPC5604B doesn't fit this part)
        "write-bsdl" => {
            let map: measured::MeasuredMap = serde_json::from_str(&read(need(args, "--map"))).unwrap_or_else(|e| {
                eprintln!("dory bs e200: {e}");
                exit(1)
            });
            let ops = measured::Opcodes {
                list: vec![
                    ("BYPASS".into(), vec![be::op::BYPASS as u64]),
                    ("EXTEST".into(), vec![be::op::EXTEST as u64]),
                    ("SAMPLE".into(), vec![be::op::SAMPLE as u64]),
                    ("PRELOAD".into(), vec![be::op::SAMPLE_PRELOAD as u64]),
                    ("IDCODE".into(), vec![be::op::IDCODE as u64]),
                ],
                source: "BYPASS, EXTEST, SAMPLE, PRELOAD (the RM's SAMPLE/PRELOAD) and IDCODE from MPC5606BK RM Rev. 2 Table 35-3; their registers' lengths were measured (dory bs e200 ir: 1, 288, 288, 288, 32)",
            };
            let entity = value(args, "--entity").unwrap_or("MPC5606BK_MEASURED");
            let name = std::path::Path::new(need(args, "--map")).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let text = measured::write_bsdl_with(&map, None, Some(&ops), entity, &format!("map {name}")).unwrap_or_else(|e| {
                eprintln!("dory bs e200 write-bsdl: {e}");
                exit(1)
            });
            let back = Bsdl::parse(&text).unwrap_or_else(|e| {
                eprintln!("dory bs e200 write-bsdl: the written file doesn't parse: {e:?}");
                exit(1)
            });
            write(need(args, "--out"), &text);
            println!("{}: {} cells, {} instructions, {} ports", need(args, "--out"), back.boundary_length, back.instructions.len(), back.scanned_ports().len());
        }
        "diff" => {
            let (m, r) = (bsdl(need(args, "--bsdl")), bsdl(need(args, "--ref")));
            let (same, d) = be::diff_bsdl(&m, &r);
            println!("{same} measured cells the same as the reference's (port, function, control cell, off value); {} differences", d.len());
            for x in &d {
                println!("  {x}");
            }
            // by port too: when the two registers differ in length the cell numbers can't line up, the ports can
            let (mut same_p, mut diff_p, mut missing) = (0, vec![], vec![]);
            for port in m.scanned_ports() {
                let (a, b) = (m.pin(&port), r.pin(&port));
                if b == Default::default() {
                    missing.push(port);
                    continue;
                }
                let f = |c: &dory_probe::bscan::bsdl::PinCells| (c.input, c.output, c.control.map(|k| (k.cell, k.disable as u8)));
                if f(&a) == f(&b) {
                    same_p += 1;
                } else {
                    diff_p.push(format!("{port}: measured {:?}, the reference {:?}", f(&a), f(&b)));
                }
            }
            println!("by port: {same_p} ports with the same cells, {} with other cell numbers, {} not in the reference{}", diff_p.len(), missing.len(), if missing.is_empty() { String::new() } else { format!(" ({})", missing.join(" ")) });
            for x in diff_p.iter().take(if flag(args, "--all") { usize::MAX } else { 12 }) {
                println!("  {x}");
            }
        }
        "ir" => {
            let bs = value(args, "--bsdl").map(bsdl);
            let (b, id) = connect(args).unwrap_or_else(|e| die(e));
            let mut b = Some(b);
            println!("IDCODE {id:#010x}");
            // the boundary register first (SAMPLE), so EXTEST's check can use a safe image of the right length
            let (_, len) = tryb!(b, be::dr_length(b.as_mut().unwrap(), be::op::SAMPLE, 1024));
            let len = len.unwrap_or_else(|| {
                eprintln!("dory bs e200: no boundary register found under SAMPLE (longer than 1024?)");
                finish(b.take().unwrap());
                exit(1)
            });
            let safe = match &bs {
                Some(x) if x.boundary_length == len => safe_image(x),
                Some(x) => {
                    println!("the BSDL's register is {} cells, SAMPLE measures {len}: EXTEST's check uses the measured image instead", x.boundary_length);
                    tryb!(b, be::noisy_cells(b.as_mut().unwrap(), &vec![false; len], 1)).1
                }
                None => tryb!(b, be::noisy_cells(b.as_mut().unwrap(), &vec![false; len], 1)).1,
            };
            let t = Instant::now();
            let p = tryb!(b, be::probe_ir(b.as_mut().unwrap(), Some(&safe), 1024));
            println!("Capture-IR {} (MSB first)", p.capture);
            for (n, o, l) in &p.lengths {
                println!("  {n:<15} {o}  {}", l.map(|v| format!("{v} bits")).unwrap_or("longer than 1024".into()));
            }
            println!("  EXTEST          00100  {} (the safe image only: 16 ones then the safe image)", match p.extest_len_ok {
                Some(true) => format!("{len} bits"),
                Some(false) => "NOT the SAMPLE length".to_string(),
                None => "not tried".into(),
            });
            println!("  ACCESS_AUX_TAP_ONCE 10001: hands the TAP to the OnCE (used for every core access here)");
            println!("  not loaded: 10010 (Reserved), 00101 00110 01010 (factory debug), the rest (decoded to BYPASS)");
            let on = p.extest_capture.iter().filter(|&&x| x).count();
            println!("EXTEST with the safe image captured {on} ones in {len} cells; {:.2} s", t.elapsed().as_secs_f64());
            if let Some(x) = &bs {
                println!("against the BSDL: register {} cells, IDCODE {}", x.boundary_length, x.idcode.map(|v| format!("{v:?}")).unwrap_or("none".into()));
            }
            if let Some(out) = value(args, "--out") {
                write(out, &serde_json::to_string_pretty(&serde_json::json!({ "probe": p, "boundary_length": len })).unwrap());
            }
            finish(b.take().unwrap());
        }
        "survey" => {
            let l = list(need(args, "--list"));
            let bs = bsdl(need(args, "--bsdl"));
            let (b, _) = connect(args).unwrap_or_else(|e| die(e));
            let mut b = Some(b);
            let img = image_of(Some(&bs), bs.boundary_length);
            let t = Instant::now();
            let s = tryb!(b, be::survey(b.as_mut().unwrap(), &l, &bs, &img, Duration::from_millis(5)));
            println!(
                "{} pad readings agree between GPDI and SAMPLE, {} differ ({} pads with no input cell in the BSDL{}); {:.1} s",
                s.agree,
                s.differ.len(),
                s.no_cell.len(),
                if s.no_cell.is_empty() { String::new() } else { format!(": {}", s.no_cell.join(" ")) },
                t.elapsed().as_secs_f64()
            );
            for d in &s.differ {
                println!("  {d}");
            }
            if let Some(out) = value(args, "--out") {
                write(out, &serde_json::to_string_pretty(&s).unwrap());
            }
            finish(b.take().unwrap());
        }
        "pins" => {
            let l = list(need(args, "--list"));
            let set = pins::Settings { walk: !flag(args, "--no-walk"), ..Default::default() };
            let (b, _) = connect(args).unwrap_or_else(|e| die(e));
            let mut b = Some(b);
            let t = Instant::now();
            let rep = tryb!(b, pins::check(&l, &mut PortRunner(b.as_mut().unwrap()), set));
            let secs = t.elapsed().as_secs_f64();
            print_report(&rep, &l, secs);
            if let Some(out) = value(args, "--out") {
                write(out, &serde_json::to_string_pretty(&rep).unwrap());
            }
            if let Some(g) = value(args, "--against") {
                against(g, &rep);
            }
            finish(b.take().unwrap());
        }
        "pulls-off" => {
            let l = list(need(args, "--list"));
            let bs = bsdl(need(args, "--bsdl"));
            let (b, _) = connect(args).unwrap_or_else(|e| die(e));
            let mut b = Some(b);
            let rep = tryb!(b, pins::check(&l, &mut PortRunner(b.as_mut().unwrap()), pins::Settings { walk: false, ..Default::default() }));
            let floating: Vec<&pins::Pin> = l.pins.iter().filter(|p| p.skip.is_none() && rep.pins.iter().any(|r| r.name == p.name && r.class == pins::Class::F)).collect();
            let img = image_of(Some(&bs), bs.boundary_length);
            let r = tryb!(b, be::pulls_off(b.as_mut().unwrap(), &l, &bs, &img, &floating, &[1, 3, 10, 30, 100, 300, 1000, 3000]));
            for x in &r {
                println!(
                    "pulled {}, then SAMPLE held loaded (pulls off): of {} floating pads, still at the pulled level after {}",
                    if x.up { "up" } else { "down" },
                    x.pads,
                    x.kept.iter().map(|(ms, k)| format!("{ms} ms: {k}")).collect::<Vec<_>>().join(", ")
                );
                if !x.lost.is_empty() {
                    println!("  lost it by the last: {}", x.lost.join(" "));
                }
            }
            if let Some(out) = value(args, "--out") {
                write(out, &serde_json::to_string_pretty(&r).unwrap());
            }
            finish(b.take().unwrap());
        }
        "measure" => {
            let l = list(need(args, "--list"));
            let bs = value(args, "--bsdl").map(bsdl);
            let (b, id) = connect(args).unwrap_or_else(|e| die(e));
            let mut b = Some(b);
            let (cap, len) = tryb!(b, be::dr_length(b.as_mut().unwrap(), be::op::SAMPLE, 1024));
            let len = len.unwrap_or_else(|| {
                eprintln!("dory bs e200: no boundary register under SAMPLE");
                finish(b.take().unwrap());
                exit(1)
            });
            let bs_fits = bs.as_ref().filter(|x| x.boundary_length == len);
            if bs.is_some() && bs_fits.is_none() {
                println!("the BSDL's register is {} cells, SAMPLE measures {len}: measuring without it", bs.as_ref().unwrap().boundary_length);
            }
            println!("measured: IDCODE {id:#010x}, IR 5 bits (capture {cap}), boundary register {len} cells");
            let img = image_of(bs_fits, len);
            let watch: Vec<(String, usize)> = match bs_fits {
                Some(x) => l.pins.iter().filter_map(|p| x.pin(&be::bsdl_name(&p.name)).input.map(|c| (p.name.clone(), c))).collect(),
                None => vec![],
            };
            let latches = bs_fits.map(safe_image);
            let m = tryb!(b, be::measure(b.as_mut().unwrap(), &l, &img, latches.as_deref(), &watch, !flag(args, "--no-extest")));
            println!(
                "{} floating drivable pads: cells learned by SAMPLE in {:.1} s; under EXTEST {} driven high and low by their own cells in {:.1} s",
                m.pins.len(),
                m.learn_s,
                m.driven,
                m.extest_s
            );
            println!("cells that moved with nothing driven: {:?}", m.noisy);
            let bidir = m.pins.iter().filter(|p| p.input.len() == 1 && p.output == p.input).count();
            println!("{bidir} pads came out as one bidirectional cell (the drive moved only the input cell) and a control cell");
            if let Some(x) = bs_fits {
                let lat = safe_image(x);
                let diff: Vec<usize> = (0..len).filter(|&i| !m.noisy.contains(&i) && lat[i] != m.measured_safe[i] && !x.cells.get(i).is_some_and(|c| c.function.observes_pin())).collect();
                println!("the BSDL's safe image and the measured one (SAMPLE, every pad an input) differ at {} cell(s), input cells aside{}", diff.len(), if diff.is_empty() { String::new() } else { format!(": {:?}", &diff[..diff.len().min(16)]) });
                let (agree, differ) = be::compare(x, &m.pins);
                println!("against the BSDL: {agree} pads have the same input, output and control cell and enable value, {} differ", differ.len());
                for d in &differ {
                    println!("  {d}");
                }
            }
            if let Some(s) = &m.stopped {
                println!("stopped: {s}");
            }
            if let Some(out) = value(args, "--out") {
                let map = measured::MeasuredMap {
                    noisy: m.noisy.clone(),
                    safe_image_differs_at: vec![],
                    pins: m.pins.clone(),
                    boundary_length: Some(len),
                    ir_length: Some(5),
                    ir_capture: Some(cap.clone()),
                    idcode: Some(format!("{id:#010x}")),
                    safe_image: Some(m.measured_safe.iter().map(|&x| if x { '1' } else { '0' }).collect()),
                };
                write(out, &serde_json::to_string_pretty(&map).unwrap());
                let side = format!("{out}.classes.json");
                write(&side, &serde_json::to_string_pretty(&m.classes).unwrap());
            }
            finish(b.take().unwrap());
        }
        _ => {
            eprintln!("usage:\n{USAGE}");
            exit(2)
        }
    }
}

fn die(e: Error) -> ! {
    eprintln!("dory bs e200: {e}");
    exit(1)
}

fn print_report(rep: &pins::Report, l: &PinList, secs: f64) {
    let mut by: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
    for r in &rep.pins {
        by.entry(r.class.letter()).or_default().push(format!("{}{}", r.name, if r.slow { "(slow)" } else { "" }));
    }
    let skipped = l.pins.iter().filter(|p| p.skip.is_some()).count();
    println!("{} pads tested ({skipped} skipped), {} driven by the walking test, {secs:.1} s", rep.pins.len(), rep.driven);
    for (c, v) in &by {
        println!("  {c} ({}): {}", v.len(), v.join(" "));
    }
    for s in &rep.shorts {
        println!("  short: {}", s.join(" - "));
    }
    for (a, b, w) in &rep.one_way {
        println!("  one way: {a} -> {b} ({w})");
    }
    for f in &rep.findings {
        println!("  finding: {}", f.text);
    }
    for r in &rep.pins {
        if let Some(p) = l.pins.iter().find(|p| p.name == r.name) {
            if !p.label.starts_with("free") {
                println!("  {:<5} {:<2} {}", r.name, r.class.letter(), p.label);
            }
        }
    }
}

fn against(g: &str, rep: &pins::Report) {
    let good: serde_json::Value = serde_json::from_str(&read(g)).unwrap_or_else(|e| {
        eprintln!("dory bs e200: {g}: {e}");
        exit(1)
    });
    let now = serde_json::to_value(rep).unwrap();
    let classes = |v: &serde_json::Value| -> std::collections::BTreeMap<String, String> {
        v["pins"].as_array().into_iter().flatten().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p["class"].as_str().unwrap_or("").to_string())).collect()
    };
    let shorts = |v: &serde_json::Value| -> Vec<Vec<String>> { serde_json::from_value(v["shorts"].clone()).unwrap_or_default() };
    let (cg, cn) = (classes(&good), classes(&now));
    let mut n = 0;
    println!("against {g}:");
    for (pin, c) in &cn {
        if let Some(o) = cg.get(pin).filter(|o| *o != c) {
            println!("  {pin}: {o} then, {c} now");
            n += 1;
        }
    }
    let (sg, sn) = (shorts(&good), shorts(&now));
    for s in sn.iter().filter(|s| !sg.contains(s)) {
        println!("  short {} now, not then", s.join(" - "));
        n += 1;
    }
    for s in sg.iter().filter(|s| !sn.contains(s)) {
        println!("  {} joined then, not now", s.join(" - "));
        n += 1;
    }
    if n == 0 {
        println!("  no differences");
    }
}
