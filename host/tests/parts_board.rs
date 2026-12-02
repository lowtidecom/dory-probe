//! The part files' pins against simulated boards (dulse-design docs/147 §147.10 step 2). The fakes here model the
//! silicon from the reference manuals on their own, so a part file that writes the wrong register fails here even
//! when it loads: the STM32F42x's GPIO ports (RM0090 §8.4: MODER +0x00, PUPDR +0x0C, IDR +0x10, ODR +0x14, a port's
//! clock in RCC_AHB1ENR), and for the MPC5606B the SIUL in src/bscan/fake_mpc.rs.
//!
//! Also: the list a part file and a board file make is the list the bench runs used (the F429's from `dulsec debug
//! pins`, the TRK's from siul.rs and trk-pins.csv), pin for pin, so the classes those runs saved still apply.

use dory_probe::engine_model::Model;
use dory_probe::fake_mem::FakeMem;
use dory_probe::parts::{Board, PartFile, Set, Wire};
use dory_probe::pins::{check, Class, ModelRunner, PinList, Report, Settings};
use std::collections::BTreeMap;

const F429: &str = include_str!("../../parts/stm32f42x.toml");
const MPC: &str = include_str!("../../parts/mpc5606b.toml");

const RCC_AHB1ENR: u32 = 0x4002_3830;
const GPIO: u32 = 0x4002_0000;
const PORTS: u32 = 8; // A-H

fn port_of(a: u32) -> Option<(u32, u32)> {
    (GPIO..GPIO + PORTS * 0x400).contains(&a).then(|| ((a - GPIO) / 0x400, (a - GPIO) % 0x400))
}

/// Something on a pin's net besides the MCU
#[derive(Clone, Copy)]
enum Ext {
    Pull(bool),
    Drive(bool),
}

/// The NUCLEO-like board: (port, pin) nets, joined pins, and what else is on them
fn stm32_board(nets: Vec<(Vec<(u32, u8)>, Option<Ext>)>) -> FakeMem {
    let mut m = FakeMem::with(&[]);
    m.on_read = Some(Box::new(move |a, mem: &mut BTreeMap<u32, u32>| {
        let Some((port, 0x10)) = port_of(a) else { return };
        let reg = |p: u32, off: u32| *mem.get(&(GPIO + p * 0x400 + off)).unwrap_or(&0);
        let mut v = 0u32;
        for n in 0..16u8 {
            let (members, ext) = nets.iter().find(|(p, _)| p.contains(&(port, n))).map(|(p, e)| (p.clone(), *e)).unwrap_or((vec![(port, n)], None));
            let mode = |(p, k): (u32, u8)| (reg(p, 0x00) >> (2 * k)) & 3;
            let pupd = |(p, k): (u32, u8)| (reg(p, 0x0C) >> (2 * k)) & 3;
            let outs: Vec<bool> = members.iter().filter(|&&m| mode(m) == 1).map(|&(p, k)| (reg(p, 0x14) >> k) & 1 != 0).collect();
            let ups = members.iter().filter(|&&m| mode(m) == 0 && pupd(m) == 1).count();
            let downs = members.iter().filter(|&&m| mode(m) == 0 && pupd(m) == 2).count();
            let level = match ext {
                Some(Ext::Drive(x)) => x,
                _ if !outs.is_empty() => outs[0],
                Some(Ext::Pull(x)) => x,
                None => ups > downs,
            };
            v |= (level as u32) << n;
        }
        mem.insert(a, v);
    }));
    // a port with its clock off reads 0 and ignores writes (RM0090 §6.3.10), as the F429's GPIOA did on the bench
    let clocked = |a: u32, mem: &BTreeMap<u32, u32>| port_of(a).is_none_or(|(p, _)| mem.get(&RCC_AHB1ENR).copied().unwrap_or(0) & (1 << p) != 0);
    m.read_as = Some(Box::new(move |a, mem: &BTreeMap<u32, u32>| if clocked(a, mem) { None } else { Some(0) }));
    m.write_ok = Some(Box::new(move |a, _v, mem: &BTreeMap<u32, u32>| clocked(a, mem)));
    m
}

fn run(list: &PinList, mem: FakeMem) -> (Report, BTreeMap<u32, u32>) {
    let mut r = ModelRunner { model: Model::new(mem) };
    let rep = check(list, &mut r, Settings { walk: true, ..Default::default() }).unwrap();
    (rep, r.model.t.mem.clone())
}

/// The F429 file's pins on a board with a planted short (PE9-PE11, as on the bench 2026-11-29), PF10 to ground, an LED
/// pull-down on PB0 and the user button's pull-down on PC13. Errs with what came out wrong.
fn f429_verdict(text: &str) -> Result<(), String> {
    let f = PartFile::parse(text)?;
    let board = Board::parse("pin,test,net,expect,why\nPC13,pull,B1,,user button\n", "test")?;
    let list = f.pin_list(Some(&board), Some(Wire::Swd))?;
    let (e, f_, b, c) = (4, 5, 1, 2);
    let nets = vec![(vec![(e, 9), (e, 11)], None), (vec![(f_, 10)], Some(Ext::Drive(false))), (vec![(b, 0)], Some(Ext::Pull(false))), (vec![(c, 13)], Some(Ext::Pull(false)))];
    let (rep, mem) = run(&list, stm32_board(nets));
    let class = |n: &str| rep.pins.iter().find(|p| p.name == n).map(|p| p.class);
    let want = [("PA0", Class::F), ("PA9", Class::F), ("PE9", Class::F), ("PF10", Class::L), ("PB0", Class::L), ("PC13", Class::L), ("PH1", Class::F)];
    for (n, c) in want {
        if class(n) != Some(c) {
            return Err(format!("{n}: {:?}, expected {c:?}", class(n)));
        }
    }
    if rep.shorts != vec![vec!["PE9".to_string(), "PE11".to_string()]] {
        return Err(format!("shorts {:?}, expected PE9 - PE11 only", rep.shorts));
    }
    if rep.pins.iter().any(|p| p.name == "PA13" || p.name == "PA14") {
        return Err("the SWD pins were tested".into());
    }
    // every GPIO register written back as found (0 here), the clocks last
    if let Some((a, v)) = mem.iter().find(|(a, v)| port_of(**a).is_some_and(|(_, o)| o != 0x10) && **v != 0) {
        return Err(format!("{a:#x} left at {v:#x}"));
    }
    Ok(())
}

#[test]
fn the_f429_part_file_on_a_fake_board() {
    f429_verdict(F429).unwrap();
}

/// GPIOA's PUPDR at +0x08 (OSPEEDR) instead of +0x0C, in the write order and every op: the file still loads, and
/// the fake board catches it
#[test]
fn a_wrong_pupdr_offset_fails_the_fake_board_test() {
    let planted = F429.replace("0x4002000C", "0x40020008");
    assert_ne!(planted, F429);
    PartFile::parse(&planted).expect("a wrong but aligned address loads: only the board can tell");
    let e = f429_verdict(&planted).unwrap_err();
    assert!(e.starts_with("PA"), "{e}");
}

/// The list the F429's part file and board file make is `dulsec debug pins`'s (the bench runs of 2026-11-29),
/// pin for pin: the same registers, ops, input bits, and the same pins skipped and never driven
#[test]
fn the_f429_files_make_dulsecs_list() {
    let s = Set::builtin().unwrap();
    let f = &s.get("stm32f42x").unwrap().file;
    let board = Board::parse(include_str!("../../bench/f429/nucleo-f429zi-pins.csv"), "nucleo-f429zi-pins.csv").unwrap();
    let ours = f.pin_list(Some(&board), Some(Wire::Swd)).unwrap();
    let theirs: PinList = serde_json::from_str(include_str!("data/nucleo-f429zi-dulsec-list.json")).unwrap();
    same_list(&ours, &theirs, &[]);
}

/// The TRK's: the list siul.rs made from trk-pins.csv for the 2026-11-29 runs (results-2026-11-29/trk-list.json),
/// less PB11 and PD12 (skipped there; not GPIOs on this package, so not in the part file)
#[test]
fn the_mpc_files_make_the_trk_runs_list() {
    let s = Set::builtin().unwrap();
    let f = &s.get("mpc5606b").unwrap().file;
    let board = Board::parse(include_str!("../../bench/mpc5606bk/trk-pins.csv"), "trk-pins.csv").unwrap();
    let ours = f.pin_list(Some(&board), Some(Wire::Jtag)).unwrap();
    let theirs: PinList = serde_json::from_str(include_str!("../../bench/mpc5606bk/results-2026-11-29/trk-list.json")).unwrap();
    same_list(&ours, &theirs, &["PB11", "PD12"]);
    assert_eq!(f.bsdl_port("PB4"), "PAD_20");
    assert_eq!(f.bsdl_port("PAD_20"), "PAD_20");
    assert_eq!(f.pin("PAD_20").unwrap().name, "PB4");
}

fn same_list(ours: &PinList, theirs: &PinList, gone: &[&str]) {
    assert_eq!(ours.registers, theirs.registers);
    assert_eq!(ours.setup, theirs.setup);
    let theirs: Vec<_> = theirs.pins.iter().filter(|p| !gone.contains(&p.name.as_str())).collect();
    assert_eq!(ours.pins.len(), theirs.len());
    for (a, b) in ours.pins.iter().zip(theirs) {
        assert_eq!(a.name, b.name);
        assert_eq!((a.read, a.bit), (b.read, b.bit), "{}", a.name);
        assert_eq!(a.ops.pull_up, b.ops.pull_up, "{}", a.name);
        assert_eq!(a.ops.pull_down, b.ops.pull_down, "{}", a.name);
        assert_eq!(a.ops.drive_high, b.ops.drive_high, "{}", a.name);
        assert_eq!(a.ops.drive_low, b.ops.drive_low, "{}", a.name);
        assert_eq!(a.skip.is_some(), b.skip.is_some(), "{} skip: {:?} / {:?}", a.name, a.skip, b.skip);
        assert_eq!(a.never_drive.is_some(), b.never_drive.is_some(), "{} never_drive: {:?} / {:?}", a.name, a.never_drive, b.never_drive);
        assert_eq!(a.expect, b.expect, "{}", a.name);
        assert_eq!(a.net, b.net, "{}", a.name);
    }
}

#[test]
fn the_mpc_part_file_has_no_wrong_pad() {
    // every pad's PCR is SIUL + 0x40 + 2n, as RM §20.5.3.8 has it, and its port PAD_n
    let f = PartFile::parse(MPC).unwrap();
    for d in &f.pins.as_ref().unwrap().pin {
        let n: u32 = d.port.as_deref().unwrap().trim_start_matches("PAD_").parse().unwrap();
        let word = 0xC3F9_0040 + 4 * (n / 2);
        assert!(d.pull_up.iter().any(|o| o.addr == word), "{}: pull-up not on PCR word {word:#x}", d.name);
    }
}
