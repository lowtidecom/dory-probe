//! pins.rs's check against a simulated board: the engine scripts run on the engine model, over fake memory whose
//! input register is worked out from the mode, pull and output registers and a list of nets (what the board does).

use dory_probe::engine_model::Model;
use dory_probe::fake_mem::FakeMem;
use dory_probe::pins::{check, scripts, Class, FieldOp, ModelRunner, Pin, PinList, PinOps, Settings, Step};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

const RCC_EN: u32 = 0x4002_3830;
const MODER: u32 = 0x4002_0000;
const PUPDR: u32 = 0x4002_000C;
const IDR: u32 = 0x4002_0010;
const ODR: u32 = 0x4002_0014;

#[derive(Clone, Copy)]
enum Ext {
    /// another chip drives the net
    Drive(bool),
    /// a resistor stronger than the internal pulls
    Pull(bool),
    /// a clock
    Toggle,
}

fn field2(pin: u8, v: u32) -> (u32, u32) {
    (3 << (2 * pin), v << (2 * pin))
}

fn op(addr: u32, (mask, value): (u32, u32)) -> FieldOp {
    FieldOp { addr, mask, value }
}

/// STM32-style ops for pin `n` of the fake port
fn pin(n: u8) -> Pin {
    let b = |v: u32| (1 << n, v << n);
    Pin {
        name: format!("P{n}"),
        read: IDR,
        bit: n,
        ops: PinOps {
            pull_up: vec![op(MODER, field2(n, 0)), op(PUPDR, field2(n, 1))],
            pull_down: vec![op(MODER, field2(n, 0)), op(PUPDR, field2(n, 2))],
            drive_high: vec![op(ODR, b(1)), op(PUPDR, field2(n, 0)), op(MODER, field2(n, 1))],
            drive_low: vec![op(ODR, b(0)), op(PUPDR, field2(n, 0)), op(MODER, field2(n, 1))],
            float: vec![op(MODER, field2(n, 0)), op(PUPDR, field2(n, 0))],
        },
        skip: None,
        never_drive: None,
        expect: None,
        expect_why: None,
        net: None,
        label: String::new(),
    }
}

fn list(pins: Vec<Pin>) -> PinList {
    PinList { part: "fake".into(), source: "tests/pins.rs".into(), setup: vec![op(RCC_EN, (1, 1))], registers: vec![ODR, PUPDR, MODER], pins }
}

/// The board: nets of pins (pins in no net are on their own), with what else is on each net
fn board(nets: Vec<(Vec<u8>, Option<Ext>)>, start: &[(u32, u32)]) -> (FakeMem, Rc<Cell<u32>>) {
    let mut m = FakeMem::with(start);
    let idr_reads = Rc::new(Cell::new(0u32));
    let count = idr_reads.clone();
    let mut toggle = false;
    m.on_read = Some(Box::new(move |a, mem: &mut BTreeMap<u32, u32>| {
        if a != IDR {
            return;
        }
        count.set(count.get() + 1);
        toggle = !toggle;
        let (moder, pupdr, odr) = (*mem.get(&MODER).unwrap_or(&0), *mem.get(&PUPDR).unwrap_or(&0), *mem.get(&ODR).unwrap_or(&0));
        let mut v = 0u32;
        for n in 0..16u8 {
            let (members, ext) = nets.iter().find(|(p, _)| p.contains(&n)).map(|(p, e)| (p.clone(), *e)).unwrap_or((vec![n], None));
            let outs: Vec<bool> = members.iter().filter(|&&p| (moder >> (2 * p)) & 3 == 1).map(|&p| (odr >> p) & 1 != 0).collect();
            let ups = members.iter().filter(|&&p| (moder >> (2 * p)) & 3 == 0 && (pupdr >> (2 * p)) & 3 == 1).count();
            let downs = members.iter().filter(|&&p| (moder >> (2 * p)) & 3 == 0 && (pupdr >> (2 * p)) & 3 == 2).count();
            let level = match ext {
                Some(Ext::Drive(x)) => x,
                _ if !outs.is_empty() => outs[0],
                Some(Ext::Pull(x)) => x,
                Some(Ext::Toggle) => toggle,
                None => ups > downs,
            };
            v |= (level as u32) << n;
        }
        mem.insert(IDR, v);
    }));
    // the port unclocked (RCC_EN bit 0 clear): its registers read 0 and ignore writes, as the F429's GPIOA did
    let gpio = |a: u32| (MODER..=ODR).contains(&a);
    m.read_as = Some(Box::new(move |a, mem: &BTreeMap<u32, u32>| if gpio(a) && mem.get(&RCC_EN).copied().unwrap_or(0) & 1 == 0 { Some(0) } else { None }));
    m.write_ok = Some(Box::new(move |a, _v, mem: &BTreeMap<u32, u32>| !gpio(a) || mem.get(&RCC_EN).copied().unwrap_or(0) & 1 != 0));
    (m, idr_reads)
}

#[test]
fn classes_shorts_opens_and_registers_put_back() {
    let mut pins: Vec<Pin> = (0..12).map(pin).collect();
    pins[6].skip = Some("a debug pin".into());
    pins[7].never_drive = Some("another chip's input with a weak pull-down".into());
    pins[8].expect = Some("H".into());
    pins[8].expect_why = Some("a 10 k pull-up on the board".into());
    pins[9].net = Some("SENSE".into());
    pins[10].net = Some("SENSE".into());
    let l = list(pins);
    let start = [(RCC_EN, 0x0010_0000), (MODER, 0xA800_0000), (PUPDR, 0x6400_0000), (ODR, 0x0000_8000)];
    // P1 pulled up hard, P2 driven low, P3 a clock, P4-P5 bridged, P7 joined to P0 (but P7 is never driven), P9 and
    // P10 should be joined but aren't (an open)
    let nets = vec![(vec![1], Some(Ext::Pull(true))), (vec![2], Some(Ext::Drive(false))), (vec![3], Some(Ext::Toggle)), (vec![4, 5], None), (vec![0, 7], None)];
    let (m, _) = board(nets, &start);
    let mut r = ModelRunner { model: Model::new(m) };
    let rep = check(&l, &mut r, Settings::default()).unwrap();
    let class = |n: &str| rep.pins.iter().find(|p| p.name == n).unwrap().class;
    assert_eq!(class("P0"), Class::F);
    assert_eq!(class("P1"), Class::H);
    assert_eq!(class("P2"), Class::L);
    assert_eq!(class("P3"), Class::A);
    assert_eq!(class("P4"), Class::F);
    assert!(rep.pins.iter().all(|p| p.name != "P6"), "a skipped pin is not tested");
    // P7 is never driven, but it's watched: P0's drive finds it
    assert_eq!(rep.shorts, vec![vec!["P0".to_string(), "P7".to_string()], vec!["P4".to_string(), "P5".to_string()]], "{:?}", rep);
    let texts: Vec<&str> = rep.findings.iter().map(|f| f.text.as_str()).collect();
    assert!(texts.iter().any(|t| t.starts_with("P8 is F, the board expects H")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("P9 and P10 are both on net SENSE but aren't joined")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("P4, P5 are joined, and the board doesn't put them on one net")), "{texts:?}");
    assert_eq!(rep.driven, 7, "the floating pins less P7: P0 P4 P5 P8 P9 P10 P11");
    // everything as it was
    for (a, v) in start {
        assert_eq!(r.model.t.mem.get(&a).copied(), Some(v), "{a:#x} put back");
    }
}

#[test]
fn a_clean_board_has_no_shorts_and_no_findings() {
    let l = list((0..16).map(pin).collect());
    let (m, reads) = board(vec![], &[]);
    let mut r = ModelRunner { model: Model::new(m) };
    let rep = check(&l, &mut r, Settings::default()).unwrap();
    assert!(rep.pins.iter().all(|p| p.class == Class::F));
    assert!(rep.shorts.is_empty() && rep.findings.is_empty() && rep.one_way.is_empty(), "{rep:?}");
    assert_eq!(rep.driven, 16);
    // the pull pass: (1 + 8) x 2 samples; the walk: 2 per driven pin, both ways
    assert_eq!(reads.get(), 18 + 4 * 16);
}

#[test]
fn the_pull_pass_alone_drives_nothing() {
    let l = list((0..4).map(pin).collect());
    let (m, _) = board(vec![(vec![0, 1], None)], &[]);
    let mut r = ModelRunner { model: Model::new(m) };
    let rep = check(&l, &mut r, Settings { walk: false, ..Settings::default() }).unwrap();
    assert!(rep.shorts.is_empty() && rep.driven == 0);
    let moder_writes: Vec<u32> = r.model.t.log.iter().filter(|(a, w)| *a == MODER && w.is_some()).map(|(_, w)| w.unwrap()).collect();
    for w in moder_writes {
        for n in 0..4 {
            assert_ne!((w >> (2 * n)) & 3, 1, "MODER {w:#x} makes P{n} an output");
        }
    }
}

#[test]
fn big_walks_split_into_scripts_that_fit() {
    let steps: Vec<Step> = (0..2000).flat_map(|i| [Step::Write(MODER, i), Step::Sample(vec![IDR, IDR + 0x400], 3), Step::Delay(10)]).collect();
    let s = scripts(&steps);
    assert!(s.len() > 1);
    let records: usize = s.iter().map(|(_, o)| o.len()).sum();
    assert_eq!(records, 2000);
    for (b, _) in &s {
        assert!(b.len() <= 20480 && dory_probe::engine_model::script_ok(b), "{} bytes", b.len());
    }
}

#[test]
fn the_list_is_checked() {
    let mut l = list(vec![pin(0), pin(0)]);
    assert!(l.check().unwrap_err().contains("twice"));
    l.pins.pop();
    l.pins[0].ops.pull_up.push(op(0x1234, (1, 1)));
    assert!(l.check().unwrap_err().contains("not in `registers`"));
    let j = r#"{"part":"x","registers":["0x10", 20],"pins":[]}"#;
    let p: PinList = serde_json::from_str(j).unwrap();
    assert_eq!(p.registers, vec![0x10, 20]);
}

/// Registers in a map, every write kept in order
struct Rec {
    regs: BTreeMap<u32, u32>,
    writes: Vec<(u32, u32)>,
}

impl dory_probe::pins::Runner for Rec {
    fn run(&mut self, steps: &[Step]) -> Result<Vec<Vec<u32>>, dory_probe::dap::Error> {
        let mut out = vec![];
        for s in steps {
            match s {
                Step::Write(a, v) => {
                    self.regs.insert(*a, *v);
                    self.writes.push((*a, *v));
                }
                Step::Delay(_) => {}
                Step::Sample(addrs, n) => out.push((0..*n).flat_map(|_| addrs.iter().map(|a| self.regs.get(a).copied().unwrap_or(0))).collect()),
            }
        }
        Ok(out)
    }
}

/// Pin n as the pad sees it after each write: Some(level) while an output, None while an input
fn pad(regs: &BTreeMap<u32, u32>, n: u8) -> Option<bool> {
    (regs[&MODER] >> (2 * n) & 3 == 1).then(|| regs[&ODR] >> n & 1 == 1)
}

#[test]
fn the_put_back_lets_a_driven_pin_go_before_its_output_level_goes_back() {
    // P0 an input with a pull-up as found (PD5 on the F407), P1 an output driving high (the firmware's), P2 an input
    let l = list(vec![pin(0), pin(1), pin(2)]);
    let found = BTreeMap::from([(RCC_EN, 1), (ODR, 0b010), (PUPDR, 1), (MODER, 1 << 2)]);
    let mut r = Rec { regs: found.clone(), writes: vec![] };
    let saved = dory_probe::pins::save(&l, &mut r).unwrap();
    // P0 driven high (core-direct's UART idle), the others left alone
    let mut now: BTreeMap<u32, u32> = [ODR, PUPDR, MODER].iter().map(|&a| (a, found[&a])).collect();
    for o in &l.pins[0].ops.drive_high {
        let v = now.get_mut(&o.addr).unwrap();
        *v = (*v & !o.mask) | o.value;
    }
    for (&a, &v) in &now {
        r.regs.insert(a, v);
    }
    r.writes.clear();
    assert_eq!(pad(&r.regs, 0), Some(true));
    dory_probe::pins::restore(&l, &mut r, &saved, Some(&now)).unwrap();
    // replay the writes: P0 never drives low, P1 drives high all through
    let mut regs: BTreeMap<u32, u32> = now.clone();
    regs.insert(RCC_EN, 1);
    for &(a, v) in &r.writes {
        regs.insert(a, v);
        assert_ne!(pad(&regs, 0), Some(false), "P0 driven low after {a:#x} <- {v:#x}: {:x?}", r.writes);
        assert_eq!(pad(&regs, 1), Some(true), "P1 let go after {a:#x} <- {v:#x}: {:x?}", r.writes);
    }
    // first the let-go (P0 back to its pull-up input), then everything as found, the output level first
    assert_eq!(r.writes, vec![(PUPDR, 1), (MODER, 1 << 2), (ODR, 0b010), (PUPDR, 1), (MODER, 1 << 2), (RCC_EN, 1)]);
    assert_eq!(r.regs, found);

    // the same put-back as a hold's record has it before anything changed: nothing to let go
    let rec = dory_probe::pins::put_back_writes(&l, &saved, Some(&[ODR, PUPDR, MODER].iter().map(|&a| (a, found[&a])).collect()));
    assert_eq!(rec, vec![(ODR, 0b010), (PUPDR, 1), (MODER, 1 << 2), (RCC_EN, 1)]);
}

#[test]
fn a_pin_found_as_something_else_goes_to_float_first() {
    // P0 found in an AF mode (MODER 10) with ODR 0, now driven high: let go to a floating input, then the AF back
    let l = list(vec![pin(0)]);
    let found = BTreeMap::from([(RCC_EN, 1), (ODR, 0), (PUPDR, 0), (MODER, 2)]);
    let mut r = Rec { regs: found.clone(), writes: vec![] };
    let saved = dory_probe::pins::save(&l, &mut r).unwrap();
    let now = BTreeMap::from([(ODR, 1), (PUPDR, 0), (MODER, 1)]);
    let w = dory_probe::pins::put_back_writes(&l, &saved, Some(&now));
    assert_eq!(w, vec![(MODER, 0), (ODR, 0), (PUPDR, 0), (MODER, 2), (RCC_EN, 1)]);
    // with no `now` (the check, which touched every pin) every tested pin is let go first
    let w = dory_probe::pins::put_back_writes(&l, &saved, None);
    assert_eq!(w, vec![(PUPDR, 0), (MODER, 0), (ODR, 0), (PUPDR, 0), (MODER, 2), (RCC_EN, 1)]);
}
