//! `dory bs ...`: boundary scan and the board checks through it (dulse-design docs/144), one command set over a
//! target adapter (src/bscan/target.rs). The adapter is picked from the chain's IDCODEs (`--target` overrides):
//! `stm32f4` (src/bscan/stm32f4.rs) or `mpc5606b` (src/bscan/mpc5606b.rs). Every command that touches the part
//! ends with the adapter's `finish`, whatever happened: EXTEST off, IDCODE loaded, the core as it was found (the
//! STM32F4 resumed if it was running; the MPC5606BK reset to run).
//!
//! The cell map comes from `--bsdl FILE` (the part's BSDL) or `--map MAP.json` (a map `measure --out` wrote). On the
//! STM32F4 the BSDL is also where the opcodes come from, so `--bsdl` is needed there; the MPC5606B adapter has RM
//! Table 35-3's.

use dory_probe::bscan::bsdl::Bsdl;
use dory_probe::bscan::measured::{self, MeasuredMap};
use dory_probe::bscan::mpc5606b::OnceBs;
use dory_probe::bscan::stm32f4::Stm32f4Bs;
use dory_probe::bscan::target::{self as tg, CpuRunner, Kind, MeasureOpts, Target};
use dory_probe::bscan::{safe_image, Drive, DrivePolicy};
use dory_probe::dap::{Dap, Error, Port as DapPort};
use dory_probe::pins::{self, PinList};
use dory_probe::usb::UsbProbe;
use std::process::exit;
use std::time::{Duration, Instant};

pub const USAGE: &str = "       dory bs list --target mpc5606b --board BOARD.csv --out LIST.json      (no probe; the adapter's board file)
       dory bs length | sample [PIN..] | ir [--max N] [--dp-bsdl B] [--out F.json]
       dory bs survey --list L                      the CPU's input register against SAMPLE, pulled up then down
       dory bs pulls-off --list L                   how long floating pins keep a level with SAMPLE loaded
       dory bs pins --list L [--no-walk] [--settle-us N] [--out R.json] [--against GOOD.json]
       dory bs measure --list L [--held] [--no-extest] [--out MAP.json]
       dory bs drive PIN=0|1.. [--safe P,Q] [--allow P] | toggle PIN [--scans N] [--safe P,Q] [--allow P]
       dory bs write-bsdl --map MAP.json [--bsdl REF] [--entity NAME] --out F.bsd     (no probe)
       dory bs diff --bsdl MEASURED.bsd --ref REF.bsd [--all]                         (no probe)
         the cell map: --bsdl FILE or --map MAP.json (--bsdl needed on the stm32f4: its opcodes)
         adapter: picked from the IDCODEs, or --target stm32f4|mpc5606b; [--probe SERIAL] [--khz N|auto [--rescan]: auto by default, 1 MHz on an e200 chain]";

fn flag(args: &[String], f: &str) -> bool {
    args.iter().any(|a| a == f)
}

fn value<'a>(args: &'a [String], f: &str) -> Option<&'a str> {
    args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn fail(s: impl std::fmt::Display) -> ! {
    eprintln!("dory bs: {s}");
    exit(1)
}

fn need<'a>(args: &'a [String], f: &str) -> &'a str {
    value(args, f).unwrap_or_else(|| {
        eprintln!("dory bs: {f} is needed\nusage:\n{USAGE}");
        exit(2)
    })
}

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| fail(format!("{p}: {e}")))
}

fn write(p: &str, s: &str) {
    std::fs::write(p, s).unwrap_or_else(|e| fail(format!("{p}: {e}")))
}

fn bsdl(p: &str) -> Bsdl {
    Bsdl::parse(&read(p)).unwrap_or_else(|e| fail(format!("{p}: {e:?}")))
}

fn list(p: &str) -> PinList {
    let l: PinList = serde_json::from_str(&read(p)).unwrap_or_else(|e| fail(format!("{p}: {e}")));
    l.check().unwrap_or_else(|e| fail(format!("{p}: {e}")));
    l
}

fn file_name(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub(crate) fn forced(args: &[String]) -> Option<Kind> {
    value(args, "--target").map(|t| Kind::from_name(t).unwrap_or_else(|| fail(format!("--target {t}: one of {}", Kind::ALL.map(Kind::name).join(", ")))))
}

fn policy(args: &[String]) -> DrivePolicy {
    let p = match value(args, "--safe") {
        Some(s) => DrivePolicy::board(&s.split(',').collect::<Vec<_>>()),
        None => DrivePolicy::default(),
    };
    let allow: Vec<&str> = value(args, "--allow").map(|v| v.split(',').collect()).unwrap_or_default();
    p.allowing(&allow)
}

/// The TCK the run asks for, set on the probe: the one place the connect path picks a clock. `--khz N`, or `auto`:
/// on a Cortex-M chain the clock found before for this chain (its IDCODEs and IR total), checked, or a sweep
/// (src/tck_cache.rs). On an e200 chain `auto` needs the OnCE attached (`dory e200 ... --khz auto`), so it's refused.
fn tck(dap: &mut Dap<UsbProbe>, d: &mut dory_probe::usb::DoryIface, args: &[String], taps: &[dory_probe::jtag::ScannedTap]) -> Result<(), Error> {
    use dory_probe::tck::{parse_khz, Khz, JTAG_DEFAULT};
    match parse_khz(value(args, "--khz"), JTAG_DEFAULT).unwrap_or_else(|| fail("--khz N or --khz auto")) {
        Khz::Fixed(k) => dap.swj_clock(k * 1000),
        Khz::Auto if value(args, "--khz").is_none() && taps.iter().any(|t| t.idcode.is_some_and(dory_probe::jtag::is_e200)) => {
            // the default is auto, which needs the OnCE on an e200: the start clock instead, said once
            eprintln!(
                "TCK {} kHz (the default auto needs the OnCE on an e200 chain; `dory e200 status` finds and caches one, then pass it with --khz)",
                dory_probe::tck::START_KHZ
            );
            dap.swj_clock(dory_probe::tck::START_KHZ * 1000)
        }
        Khz::Auto | Khz::AutoThorough if taps.iter().any(|t| t.idcode.is_some_and(dory_probe::jtag::is_e200)) => {
            Err(Error::Unsupported("--khz auto on an e200 chain: the clock finder needs the OnCE attached; `dory e200 id --khz auto` finds and caches it, then pass that --khz here".into()))
        }
        k @ (Khz::Auto | Khz::AutoThorough) => {
            let sys = dory_probe::doctor::clk_sys(d)?;
            let mut w = dory_probe::tck_cache::Where::for_probe(d)?;
            let mut t = dory_probe::tck_cache::JtagChain { dap, clk_sys: sys, dory: Some(d) };
            let id = t.id()?;
            let c = dory_probe::tck_cache::choose(&mut t, &mut w, dory_probe::tck_cache::Kind::ArmJtag, &id, flag(args, "--rescan"), k == Khz::AutoThorough)?;
            crate::tck_cli::report(&c, flag(args, "--json"));
            dap.step_note = Some(dory_probe::dap::StepNote { serial: dap.transport.found.serial.clone().unwrap_or_default(), kind: dory_probe::tck_cache::Kind::ArmJtag as u8, id });
            dory_probe::jtag::reset_to_idle(dap)
        }
    }
}

/// The probe in JTAG at the default clock, the SWD-to-JTAG switch sent (TMS only: no TAP passes a Shift state), the
/// chain's IDCODEs read by a DR scan alone (so nothing but each part's reset instruction has been loaded), then the
/// clock the run asks for ([`tck`])
pub(crate) fn open(args: &[String]) -> Result<(Dap<UsbProbe>, Vec<dory_probe::jtag::ScannedTap>), Error> {
    let serial = value(args, "--probe");
    // a script left running by an earlier host would share the wire
    let mut d = dory_probe::usb::DoryIface::open(serial)?;
    d.request(&[0x02])?;
    std::thread::sleep(Duration::from_millis(50));
    while d.recv(Duration::from_millis(100)).is_ok() {}
    let mut dap = Dap::new(UsbProbe::open(serial)?);
    let _ = dap.disconnect();
    dap.connect(DapPort::Jtag)?;
    dap.swj_clock(dory_probe::tck::START_KHZ * 1000)?;
    dap.jtag_from_swd()?;
    let taps = dory_probe::jtag::idcodes(&mut dap)?;
    tck(&mut dap, &mut d, args, &taps)?;
    Ok((dap, taps))
}

/// The cell map: --map (a measured map, as a BSDL with the adapter's opcodes) or --bsdl
pub(crate) fn cells(args: &[String], kind: Kind) -> Option<Bsdl> {
    if let Some(m) = value(args, "--map") {
        let map: MeasuredMap = serde_json::from_str(&read(m)).unwrap_or_else(|e| fail(format!("{m}: {e}")));
        let reference = value(args, "--bsdl").map(bsdl);
        let ops = kind.builtin_opcodes();
        let text = measured::write_bsdl_with(&map, reference.as_ref(), ops.as_ref().map(|o| o.for_bsdl()).as_ref(), "MEASURED_MAP", &format!("map {}", file_name(m))).unwrap_or_else(|e| fail(format!("{m}: {e}")));
        return Some(Bsdl::parse(&text).unwrap_or_else(|e| fail(format!("{m}: {e:?}"))));
    }
    value(args, "--bsdl").map(bsdl)
}

/// A step's result, or the part put back and the run ended
macro_rules! tryr {
    ($r:ident, $e:expr) => {{
        let x = $e;
        $r.or_finish(x)
    }};
}

pub(crate) struct Run {
    t: Option<Box<dyn Target>>,
    pub(crate) kind: Kind,
}

impl Run {
    pub(crate) fn new(t: Box<dyn Target>, kind: Kind) -> Run {
        Run { t: Some(t), kind }
    }

    pub(crate) fn p(&mut self) -> &mut dyn Target {
        self.t.as_deref_mut().unwrap()
    }

    /// The run's end, whatever happened
    pub(crate) fn finish(&mut self) {
        if let Some(mut t) = self.t.take() {
            match t.finish() {
                Ok(()) => eprintln!("(left with IDCODE loaded and EXTEST off; {})", t.left_as()),
                Err(e) => fail(format!("putting the part back: {e}")),
            }
        }
    }

    pub(crate) fn or_finish<T>(&mut self, r: Result<T, Error>) -> T {
        r.unwrap_or_else(|e| {
            eprintln!("dory bs: {e}");
            self.finish();
            exit(1)
        })
    }
}

pub(crate) fn connect(args: &[String]) -> Run {
    let (dap, taps) = open(args).unwrap_or_else(|e| fail(e));
    // no IDCODE names an adapter but the BSDL given matches a TAP: the stm32f4 adapter is the one for a Cortex-M's
    // JTAG-DP beside a BSDL-described TAP (it checks both from the chain)
    let bsdl_fits = |taps: &[dory_probe::jtag::ScannedTap]| {
        value(args, "--bsdl").map(bsdl).is_some_and(|b| taps.iter().any(|t| t.idcode.is_some_and(|i| b.idcode.is_some_and(|p| p.matches(i as u64)))))
    };
    let kind = Kind::pick(&taps, forced(args)).or_else(|e| if bsdl_fits(&taps) { Ok(Kind::Stm32f4) } else { Err(e) }).unwrap_or_else(|e| fail(e));
    let ids: Vec<String> = taps.iter().map(|t| t.idcode.map(|v| format!("{v:#010x}")).unwrap_or("BYPASS".into())).collect();
    let t: Box<dyn Target> = match kind {
        Kind::Stm32f4 => {
            let b = value(args, "--bsdl").map(bsdl).unwrap_or_else(|| fail("stm32f4: the opcodes come from the part's BSDL: --bsdl FILE"));
            let mut s = Stm32f4Bs::connect(dap, &taps, &b).unwrap_or_else(|e| fail(e));
            s.dp_bsdl = value(args, "--dp-bsdl").map(bsdl);
            s.engine = dory_probe::usb::DoryIface::open(value(args, "--probe")).ok();
            Box::new(s)
        }
        Kind::Mpc5606b => {
            if !taps.iter().any(|t| t.idcode.is_some_and(dory_probe::jtag::is_e200)) {
                fail(format!("mpc5606b: no e200 JTAGC on the chain (IDCODEs {})", ids.join(" ")));
            }
            Box::new(OnceBs::connect(dap).unwrap_or_else(|e| fail(e)))
        }
    };
    eprintln!("{}: chain IDCODEs {}", t.name(), ids.join(" "));
    Run { t: Some(t), kind }
}

/// The boundary TAP checked against the cell map, if any: its IDCODE and the boundary register's length by shifting.
/// Returns (one line to print, findings, the facts as JSON).
pub(crate) fn chain_check(r: &mut Run, map: Option<&Bsdl>) -> (String, Vec<String>, serde_json::Value) {
    let mut findings = vec![];
    let (cap, id) = tryr!(r, tg::idcode(r.p()));
    let smp = r.p().ops().sample;
    let max = map.map(|b| b.boundary_length.max(64) * 2).unwrap_or(1024);
    let len = tryr!(r, tg::dr_length(r.p(), smp, max));
    if let Some(b) = map {
        if !b.idcode.is_some_and(|p| p.matches(id as u64)) {
            findings.push(format!("the boundary TAP's IDCODE {id:#010x} doesn't match {}'s IDCODE_REGISTER", b.entity));
        }
        if len != Some(b.boundary_length) {
            findings.push(format!("boundary register: {} measured, {} in {}", len.map(|n| format!("{n} cells")).unwrap_or(format!("no end within {max} bits")), b.boundary_length, b.entity));
        }
    } else if len.is_none() {
        findings.push(format!("boundary register: no end within {max} bits under SAMPLE"));
    }
    let line = format!(
        "IDCODE {id:#010x}, Capture-IR {cap}, boundary register {}{}",
        len.map(|n| format!("{n} cells")).unwrap_or("?".into()),
        map.map(|b| format!(" ({} says {} cells)", b.entity, b.boundary_length)).unwrap_or(" (no cell map to compare with)".into())
    );
    (line, findings, serde_json::json!({"adapter": r.kind.name(), "idcode": format!("{id:#010x}"), "ir_capture": cap, "boundary_length": len, "cell_map": map.map(|b| b.entity.clone())}))
}

/// The kind for a command with no probe: --target, else the map's IDCODE
fn offline_kind(args: &[String], idcode: Option<&str>) -> Option<Kind> {
    forced(args).or_else(|| idcode.and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()).and_then(Kind::of_idcode))
}

pub fn run(args: &[String]) {
    let sub = args.get(1).map(String::as_str).unwrap_or("");
    let names: Vec<&str> = args[2.min(args.len())..].iter().take_while(|a| !a.starts_with("--")).map(String::as_str).collect();
    match sub {
        "list" => {
            let kind = forced(args).unwrap_or_else(|| fail("list: --target names the adapter whose board file this is"));
            let board = need(args, "--board");
            let l = kind.board_list(&read(board), &file_name(board)).unwrap_or_else(|e| fail(format!("{board}: {e}")));
            write(need(args, "--out"), &serde_json::to_string_pretty(&l).unwrap());
            let n = |f: &dyn Fn(&pins::Pin) -> bool| l.pins.iter().filter(|p| f(p)).count();
            println!("{} pins: {} driven when floating, {} pulled only, {} skipped", l.pins.len(), n(&|p| p.skip.is_none() && p.never_drive.is_none()), n(&|p| p.never_drive.is_some()), n(&|p| p.skip.is_some()));
        }
        // a BSDL from measure's map, with nothing in its boundary register that wasn't measured; opcodes (and package
        // pins) from REF when given, else the adapter's own (the MPC5606B's RM table), else BYPASS only
        "write-bsdl" => {
            let map_path = need(args, "--map");
            let out = need(args, "--out");
            let map: MeasuredMap = serde_json::from_str(&read(map_path)).unwrap_or_else(|e| fail(format!("{map_path}: {e}")));
            let reference = value(args, "--bsdl").map(bsdl);
            let builtin = offline_kind(args, map.idcode.as_deref()).and_then(Kind::builtin_opcodes);
            let entity = value(args, "--entity").map(str::to_string).unwrap_or_else(|| match &reference {
                Some(r) => format!("{}_MEASURED", r.entity),
                None => "MEASURED_PART".into(),
            });
            let ops = if reference.is_some() { None } else { builtin.as_ref().map(|o| o.for_bsdl()) };
            let text = measured::write_bsdl_with(&map, reference.as_ref(), ops.as_ref(), &entity, &format!("map {}", file_name(map_path))).unwrap_or_else(|e| fail(format!("write-bsdl: {e}")));
            // the file must read back with the same cells
            let back = Bsdl::parse(&text).unwrap_or_else(|e| fail(format!("write-bsdl: the written file doesn't parse: {e:?}")));
            let pins = map.pins.iter().filter(|p| back.pin(&p.pin) != Default::default()).count();
            let cells = back.cells.iter().filter(|c| c.port.is_some() || c.function.is_control()).count();
            write(out, &text);
            println!(
                "{out}: {} cells, {pins} of {} measured pins written ({cells} measured cells, {} not measured), IR {} bits, {} instructions ({})",
                back.boundary_length,
                map.pins.len(),
                back.boundary_length - cells,
                back.instruction_length,
                back.instructions.len(),
                match (&reference, &builtin) {
                    (Some(_), _) => "opcodes from the reference BSDL".to_string(),
                    (None, Some(o)) => format!("opcodes from {}", o.source),
                    (None, None) => "BYPASS only: no reference BSDL".into(),
                }
            );
        }
        "diff" => {
            let (m, r) = (bsdl(need(args, "--bsdl")), bsdl(need(args, "--ref")));
            let (same, d) = tg::diff_bsdl(&m, &r);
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
        "length" => {
            let mut r = connect(args);
            let map = cells(args, r.kind);
            let max = map.as_ref().map(|b| b.boundary_length.max(64) * 2).unwrap_or(1024);
            let smp = r.p().ops().sample;
            let n = tryr!(r, tg::dr_length(r.p(), smp, max));
            match (&map, n) {
                (Some(b), Some(n)) => println!("boundary register: {n} cells, measured by shifting ({} says {}{})", b.entity, b.boundary_length, if n == b.boundary_length { "" } else { ": DIFFERENT" }),
                (None, Some(n)) => println!("boundary register: {n} cells, measured by shifting"),
                (_, None) => println!("boundary register: no end found within {max} bits"),
            }
            r.finish();
        }
        "sample" => {
            let mut r = connect(args);
            let b = cells(args, r.kind).unwrap_or_else(|| {
                r.finish();
                fail("sample: --bsdl or --map (the cell map) is needed")
            });
            let s = tryr!(r, tg::sample(r.p(), &safe_image(&b)));
            if names.is_empty() {
                let all: Vec<(String, bool)> = b.scanned_ports().into_iter().filter_map(|p| b.pin(&p).input.map(|c| (p, s[c]))).collect();
                println!("{} pins sampled, {} high", all.len(), all.iter().filter(|x| x.1).count());
                println!("{}", all.iter().map(|(p, v)| format!("{p}={}", *v as u8)).collect::<Vec<_>>().join(" "));
            } else {
                for n in &names {
                    let port = r.p().bsdl_port(n);
                    match b.pin(&port).input {
                        Some(c) => println!("{n} ({port}) = {}", s[c] as u8),
                        None => println!("{n} ({port}): no input cell in the cell map"),
                    }
                }
            }
            r.finish();
        }
        "ir" => {
            let max: usize = value(args, "--max").and_then(|v| v.parse().ok()).unwrap_or(1024);
            let mut r = connect(args);
            let b = cells(args, r.kind);
            let safe = b.as_ref().map(safe_image);
            let t0 = Instant::now();
            let p = tryr!(r, tg::probe_ir(r.p(), safe.as_deref(), max));
            let others = tryr!(r, r.p().other_taps_ir(max));
            let secs = t0.elapsed().as_secs_f64();
            let ops = r.p().ops().clone();
            println!("boundary TAP (IR {}, opcodes from {}): Capture-IR {} (MSB first), IDCODE {:#010x}", ops.ir_len, ops.source, p.capture, p.idcode);
            for x in &p.rows {
                println!("  {} {:<20} {:>12}  ({})", x.opcode, x.name, x.len.map(|v| format!("{v} bits")).unwrap_or("-".into()), x.how);
            }
            if let (Some(b), Some(n)) = (&b, p.boundary_length) {
                println!("  the cell map says {} cells{}", b.boundary_length, if b.boundary_length == n { "" } else { ": DIFFERENT" });
            }
            if !p.extest_capture.is_empty() {
                println!("  EXTEST with the safe image captured {} ones in {} cells", p.extest_capture.iter().filter(|&&x| x).count(), p.extest_capture.len());
            }
            for (k, len, rows) in &others {
                println!("TAP {k} (IR {len}):");
                for x in rows {
                    let op = format!("{:0len$b}", x.doc.opcode);
                    match (&x.measured, &x.skipped) {
                        (_, Some(why)) => println!("  {op} {:<10} {why}", x.doc.name),
                        (Some(m), _) => println!(
                            "  {op} {:<10} {:<9} {} ({}; {})",
                            x.doc.name,
                            x.doc.register,
                            m.len.map(|n| format!("{n} bits")).unwrap_or(format!(">{max}")),
                            match x.agrees() {
                                Some(true) => "as documented".to_string(),
                                _ => format!("documented {}", x.doc.len.map(|n| n.to_string()).unwrap_or("?".into())),
                            },
                            x.doc.source
                        ),
                        _ => {}
                    }
                }
            }
            println!("{:.2} s", secs);
            if let Some(out) = value(args, "--out") {
                let o: Vec<serde_json::Value> = others.iter().map(|(k, len, rows)| serde_json::json!({"tap": k, "ir": len, "rows": rows})).collect();
                write(out, &serde_json::to_string_pretty(&serde_json::json!({ "boundary": p, "others": o })).unwrap());
            }
            r.finish();
        }
        "survey" => {
            let l = list(need(args, "--list"));
            let mut r = connect(args);
            let b = cells(args, r.kind).unwrap_or_else(|| {
                r.finish();
                fail("survey: --bsdl or --map (the cell map) is needed")
            });
            let t = Instant::now();
            let s = tryr!(r, tg::survey(r.p(), &l, &b, Duration::from_millis(5)));
            println!(
                "{} pin readings agree between the input register and SAMPLE, {} differ ({} pins with no input cell in the cell map{}); {:.1} s",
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
            r.finish();
        }
        "pins" => {
            let l = list(need(args, "--list"));
            let mut set = pins::Settings { walk: !flag(args, "--no-walk"), ..Default::default() };
            if let Some(v) = value(args, "--settle-us").and_then(|v| v.parse().ok()) {
                set.settle_us = v;
            }
            let mut r = connect(args);
            let t = Instant::now();
            let rep = tryr!(r, pins::check(&l, &mut CpuRunner(r.p()), set));
            crate::print_pins(&rep, &l, t.elapsed().as_secs_f64());
            if let Some(out) = value(args, "--out") {
                write(out, &serde_json::to_string_pretty(&rep).unwrap());
            }
            if let Some(g) = value(args, "--against") {
                crate::pins_against(g, &rep);
            }
            r.finish();
        }
        "pulls-off" => {
            let l = list(need(args, "--list"));
            let mut r = connect(args);
            let b = cells(args, r.kind).unwrap_or_else(|| {
                r.finish();
                fail("pulls-off: --bsdl or --map (the cell map) is needed")
            });
            let rep = tryr!(r, pins::check(&l, &mut CpuRunner(r.p()), pins::Settings { walk: false, ..Default::default() }));
            let floating: Vec<&pins::Pin> = l.pins.iter().filter(|p| p.skip.is_none() && rep.pins.iter().any(|x| x.name == p.name && x.class == pins::Class::F)).collect();
            let res = tryr!(r, tg::pulls_off(r.p(), &l, &b, &floating, &[1, 3, 10, 30, 100, 300, 1000, 3000]));
            for x in &res {
                println!(
                    "pulled {}, then SAMPLE held loaded: of {} floating pins, still at the pulled level after {}",
                    if x.up { "up" } else { "down" },
                    x.pads,
                    x.kept.iter().map(|(ms, k)| format!("{ms} ms: {k}")).collect::<Vec<_>>().join(", ")
                );
                if !x.lost.is_empty() {
                    println!("  lost it by the last: {}", x.lost.join(" "));
                }
            }
            if let Some(out) = value(args, "--out") {
                write(out, &serde_json::to_string_pretty(&res).unwrap());
            }
            r.finish();
        }
        "measure" => {
            let l = list(need(args, "--list"));
            let mut r = connect(args);
            let b = cells(args, r.kind);
            let (cap, id) = tryr!(r, tg::idcode(r.p()));
            let smp = r.p().ops().sample;
            let len = tryr!(r, tg::dr_length(r.p(), smp, 4096)).unwrap_or_else(|| {
                r.finish();
                fail("measure: no boundary register under SAMPLE (longer than 4096?)")
            });
            let ir_len = r.p().ops().ir_len;
            let fits = b.as_ref().filter(|x| x.boundary_length == len);
            println!(
                "measured from the chain: IDCODE {id:#010x}, IR {ir_len} bits (capture {cap}), boundary register {len} cells{}",
                match &b {
                    Some(x) if fits.is_none() => format!(" (the cell map says {}: measuring without it)", x.boundary_length),
                    Some(x) => format!(" (the cell map says IR {}, {} cells)", x.instruction_length, x.boundary_length),
                    None => String::new(),
                }
            );
            let img = fits.map(safe_image).unwrap_or_else(|| vec![false; len]);
            let watch: Vec<(String, usize)> = match fits {
                Some(x) => l.pins.iter().filter_map(|p| x.pin(&r.p().bsdl_port(&p.name)).input.map(|c| (p.name.clone(), c))).collect(),
                None => vec![],
            };
            let latches = fits.map(safe_image);
            let opts = MeasureOpts { extest: !flag(args, "--no-extest"), held: flag(args, "--held") };
            let m = tryr!(r, tg::measure(r.p(), &l, &img, latches.as_deref(), &watch, opts));
            let kinds = |w: &str| m.pins.iter().filter(|p| p.extest.contains(w)).count();
            println!(
                "{} pins mapped ({} floating, {} held, {} pull only): cells learned by SAMPLE in {:.1} s; under EXTEST {} driven high and low by their own cells in {:.1} s",
                m.pins.len(),
                m.pins.len() - kinds("held") - kinds("pull only"),
                kinds("held"),
                kinds("pull only"),
                m.learn_s,
                m.driven,
                m.extest_s
            );
            println!("cells that moved with nothing driven: {:?}", m.noisy);
            let bidir = m.pins.iter().filter(|p| p.input.len() == 1 && p.output == p.input).count();
            if bidir > 0 {
                println!("{bidir} pins came out as one bidirectional cell (the drive moved only the input cell) and a control cell");
            }
            let mut differs_at = vec![];
            if let Some(x) = fits {
                let lat = safe_image(x);
                differs_at = (0..len).filter(|&i| !m.noisy.contains(&i) && lat[i] != m.measured_safe[i] && !x.cells.get(i).is_some_and(|c| c.function.observes_pin())).collect();
                println!("the cell map's safe image and the measured one (SAMPLE, every pin an input) differ at {} cell(s), input cells aside{}", differs_at.len(), if differs_at.is_empty() { String::new() } else { format!(": {:?}", &differs_at[..differs_at.len().min(16)]) });
                let (agree, differ) = tg::compare(x, &m.pins);
                println!("against the cell map: {agree} pins have the same input, output and control cell and enable value, {} differ", differ.len());
                for d in &differ {
                    println!("  {d}");
                }
            }
            if let Some(s) = &m.stopped {
                println!("stopped: {s}");
            }
            if let Some(out) = value(args, "--out") {
                let map = MeasuredMap {
                    noisy: m.noisy.clone(),
                    safe_image_differs_at: differs_at,
                    pins: m.pins.clone(),
                    boundary_length: Some(len),
                    ir_length: Some(ir_len),
                    ir_capture: Some(cap.clone()),
                    idcode: Some(format!("{id:#010x}")),
                    safe_image: Some(m.measured_safe.iter().map(|&x| if x { '1' } else { '0' }).collect()),
                };
                write(out, &serde_json::to_string_pretty(&map).unwrap());
                write(&format!("{out}.classes.json"), &serde_json::to_string_pretty(&m.classes).unwrap());
            }
            r.finish();
        }
        "drive" => {
            let mut want = vec![];
            for p in &names {
                let (n, v) = p.split_once('=').unwrap_or_else(|| fail(format!("drive: {p} is not PIN=0 or PIN=1")));
                want.push((n.to_string(), if v == "1" { Drive::High } else { Drive::Low }));
            }
            if want.is_empty() {
                fail("drive: PIN=0|1 ..");
            }
            let pol = policy(args);
            let mut r = connect(args);
            let b = cells(args, r.kind).unwrap_or_else(|| {
                r.finish();
                fail("drive: --bsdl or --map (the cell map) is needed")
            });
            let (back, warnings) = tryr!(r, tg::drive(r.p(), &b, &pol, &want));
            for w in &warnings {
                eprintln!("warning: {w}");
            }
            for (n, d) in &want {
                let port = r.p().bsdl_port(n);
                println!("{n}: driven {}, reads back {}", matches!(d, Drive::High) as u8, b.pin(&port).input.map(|c| (back[c] as u8).to_string()).unwrap_or("? (no input cell)".into()));
            }
            r.finish();
        }
        "toggle" => {
            let pin = *names.first().unwrap_or_else(|| fail("toggle: PIN"));
            let scans: usize = value(args, "--scans").and_then(|v| v.parse().ok()).unwrap_or(1000);
            let pol = policy(args);
            let mut r = connect(args);
            let b = cells(args, r.kind).unwrap_or_else(|| {
                r.finish();
                fail("toggle: --bsdl or --map (the cell map) is needed")
            });
            let (host, host_s, probe) = tryr!(r, tg::toggle(r.p(), &b, &pol, pin, scans));
            // scan k drives high when k is even; its capture sees scan k-1's level
            let want: Vec<bool> = (0..scans).map(|k| k > 0 && (k - 1) % 2 == 0).collect();
            let agree = |v: &[bool]| v.iter().zip(&want).skip(1).filter(|(a, b)| a == b).count();
            println!("{scans} scans toggling {pin}:");
            println!("  host-driven: {:.3} s ({:.0} scans/s), {} of {} kept bits as expected", host_s, scans as f64 / host_s, agree(&host), scans - 1);
            match &probe {
                Ok((bits, s)) => {
                    println!("  on the probe: {:.3} s ({:.0} scans/s), {} of {} kept bits as expected", s, scans as f64 / s, agree(bits), scans - 1);
                    println!("  the two runners {}", if &host == bits { "kept the same bits" } else { "differ" });
                }
                Err(why) => println!("  on the probe: not run ({why})"),
            }
            r.finish();
        }
        _ => {
            eprintln!("usage:\n{USAGE}");
            exit(2)
        }
    }
}
