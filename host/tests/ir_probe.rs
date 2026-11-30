//! The IR instruction probe (src/jtag_ir.rs) on the fake chain of src/fake_bs.rs: a JTAG-DP shaped TAP (IR 4,
//! IDCODE and BYPASS only), the DORY_T8 boundary-scan part (tests/data/dory_t8.bsd), and an IR-5 TAP.

use dory_probe::bscan::bsdl::Bsdl;
use dory_probe::bscan::{BsTap, ChainPos, DrivePolicy, SwjNrst};
use dory_probe::dap::{Dap, Port};
use dory_probe::fake::FakeTap;
use dory_probe::fake_bs::{ChainDevice, FakeBsDevice, FakeBsProbe, PlainTap};
use dory_probe::jtag_ir::{self, Documented};

const T8: &str = include_str!("data/dory_t8.bsd");

fn chain() -> Dap<FakeBsProbe> {
    let a = PlainTap::new(FakeTap { ir_len: 4, ir_capture: 0b0001, idcode: Some(0x4BA0_0477), idcode_opcode: 0b1110 });
    let c = PlainTap::new(FakeTap { ir_len: 5, ir_capture: 0b00001, idcode: Some(0x1234_5679), idcode_opcode: 0b00001 });
    let dev = FakeBsDevice::new(Bsdl::parse(T8).unwrap());
    let mut dap = Dap::new(FakeBsProbe::new(vec![ChainDevice::Plain(a), ChainDevice::Bs(Box::new(dev)), ChainDevice::Plain(c)], "RSTN"));
    dap.connect(Port::Jtag).unwrap();
    dap
}

fn pos(index: usize) -> ChainPos {
    ChainPos { index, ir_lens: vec![4, 4, 5] }
}

fn len_of(rows: &[jtag_ir::Row], name: &str) -> Vec<Option<usize>> {
    rows.iter().filter(|r| r.doc.name == name).map(|r| r.measured.as_ref().and_then(|m| m.len)).collect()
}

#[test]
fn boundary_tap_every_instruction_measured() {
    let mut dap = chain();
    let b = Bsdl::parse(T8).unwrap();
    let docs = jtag_ir::from_bsdl(&b, "test BSDL");
    let mut t = BsTap::new(b, pos(1), DrivePolicy::default()).unwrap();
    let mut nrst = SwjNrst::new("RSTN");
    let rows = jtag_ir::probe(&mut dap, &pos(1), &docs, 256, Some((&mut t, &mut nrst))).unwrap();
    assert_eq!(len_of(&rows, "SAMPLE"), [Some(29)]);
    assert_eq!(len_of(&rows, "PRELOAD"), [Some(29)]);
    assert_eq!(len_of(&rows, "EXTEST"), [Some(29)]);
    assert_eq!(len_of(&rows, "IDCODE"), [Some(32)]);
    assert_eq!(len_of(&rows, "BYPASS"), [Some(1), Some(1)], "both of BYPASS's opcodes");
    assert_eq!(len_of(&rows, "HIGHZ"), [Some(1)]);
    assert!(rows.iter().all(|r| r.agrees() == Some(true)), "{rows:#?}");
    let id = rows.iter().find(|r| r.doc.name == "IDCODE").unwrap().measured.as_ref().unwrap().capture_word();
    assert_eq!(id, 0x3D0C_50FD);
    let by = rows.iter().find(|r| r.doc.name == "BYPASS").unwrap().measured.as_ref().unwrap();
    assert_eq!(by.capture, [false], "BYPASS captures 0");
    // EXTEST left the pins as it found them: one update in EXTEST, the safe image
    assert!(dap.transport.bs(0).contention.is_empty());
}

#[test]
fn extest_is_skipped_without_the_tap() {
    let mut dap = chain();
    let b = Bsdl::parse(T8).unwrap();
    let docs = jtag_ir::from_bsdl(&b, "test BSDL");
    let rows = jtag_ir::probe::<FakeBsProbe>(&mut dap, &pos(1), &docs, 256, None).unwrap();
    let ex = rows.iter().find(|r| r.doc.name == "EXTEST").unwrap();
    assert!(ex.measured.is_none() && ex.skipped.is_some());
    assert_eq!(dap.transport.bs(0).extest_updates, 0, "EXTEST never updated");
}

#[test]
fn jtag_dp_shaped_tap_dpacc_acts_as_bypass_on_a_tap_without_it() {
    // the fake's IR-4 TAP has only IDCODE and BYPASS: ADIv5's DPACC there must come out as 1 bit, which is how a
    // TAP that isn't a JTAG-DP would show
    let mut dap = chain();
    let rows = jtag_ir::probe::<FakeBsProbe>(&mut dap, &pos(0), &jtag_ir::adiv5_jtag_dp(), 256, None).unwrap();
    assert_eq!(len_of(&rows, "IDCODE"), [Some(32)]);
    assert_eq!(len_of(&rows, "BYPASS"), [Some(1)]);
    assert_eq!(len_of(&rows, "DPACC"), [Some(1)]);
    assert_eq!(rows.iter().find(|r| r.doc.name == "DPACC").unwrap().agrees(), Some(false));
    assert_eq!(rows.iter().find(|r| r.doc.name == "IDCODE").unwrap().measured.as_ref().unwrap().capture_word(), 0x4BA0_0477);
}

#[test]
fn the_ir_5_tap_nearest_tdi() {
    let mut dap = chain();
    let docs = vec![Documented { name: "IDCODE".into(), opcode: 1, register: "IDCODE", len: Some(32), source: "test", drives_pins: false }];
    let rows = jtag_ir::probe::<FakeBsProbe>(&mut dap, &pos(2), &docs, 128, None).unwrap();
    let m = rows[0].measured.as_ref().unwrap();
    assert_eq!((m.len, m.capture_word()), (Some(32), 0x1234_5679));
}

#[test]
fn a_register_longer_than_the_limit_is_none() {
    let mut dap = chain();
    let m = jtag_ir::measure(&mut dap, &pos(1), 0b0010, &[false; 29], 16).unwrap();
    assert_eq!(m.len, None);
}
