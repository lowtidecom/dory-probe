//! `dory bs`'s target adapters (src/bscan/target.rs): which adapter a chain gets, and the STM32F4 adapter's scans on
//! the fake chain in src/fake_bs.rs (a JTAG-DP-like TAP, the DORY_T8 of tests/data/dory_t8.bsd, another TAP). The
//! MPC5606B side runs against src/bscan/fake_mpc.rs in its own tests.

use dory_probe::bscan::bsdl::Bsdl;
use dory_probe::bscan::stm32f4::{chain_of, Stm32f4Bs};
use dory_probe::bscan::target::{self as tg, Kind, Target, J};
use dory_probe::bscan::{ChainPos, Drive, DrivePolicy};
use dory_probe::dap::{Dap, Error, Port};
use dory_probe::fake::FakeTap;
use dory_probe::fake_bs::{ChainDevice, FakeBsDevice, FakeBsProbe, PlainTap};
use dory_probe::jtag::{self, ScannedTap};

const T8: &str = include_str!("data/dory_t8.bsd");

fn t8() -> Bsdl {
    Bsdl::parse(T8).unwrap()
}

fn dp() -> PlainTap {
    PlainTap::new(FakeTap { ir_len: 4, ir_capture: 0b0001, idcode: Some(0x4BA0_0477), idcode_opcode: 0b1110 })
}

/// Index 0 (nearest TDO): the DP; 1: the DORY_T8; then `more`
fn chain(more: Vec<ChainDevice>) -> Dap<FakeBsProbe> {
    let mut c = vec![ChainDevice::Plain(dp()), ChainDevice::Bs(Box::new(FakeBsDevice::new(t8())))];
    c.extend(more);
    let mut dap = Dap::new(FakeBsProbe::new(c, "RSTN"));
    dap.connect(Port::Jtag).unwrap();
    dap
}

fn tap(id: u32) -> ScannedTap {
    ScannedTap { index: 0, idcode: Some(id) }
}

#[test]
fn the_idcodes_pick_the_adapter() {
    let f429 = [tap(0x4BA0_0477), ScannedTap { index: 1, idcode: Some(0x0641_9041) }];
    assert_eq!(Kind::pick(&f429, None), Ok(Kind::Stm32f4));
    // another silicon revision: the version nibble is ignored
    assert_eq!(Kind::pick(&[tap(0x2641_9041)], None), Ok(Kind::Stm32f4));
    assert_eq!(Kind::pick(&[tap(0x06A4_401D)], None), Ok(Kind::Mpc5606b));
    assert_eq!(Kind::pick(&[tap(0x16A4_401D)], None), Ok(Kind::Mpc5606b));
    // a JTAG-DP alone names no part, and BYPASS names nothing
    let e = Kind::pick(&[tap(0x4BA0_0477), ScannedTap { index: 1, idcode: None }], None).unwrap_err();
    assert!(e.contains("--target") && e.contains("0x4ba00477") && e.contains("BYPASS"), "{e}");
    assert!(Kind::pick(&[], None).is_err());
    // --target wins
    assert_eq!(Kind::pick(&f429, Some(Kind::Mpc5606b)), Ok(Kind::Mpc5606b));
    assert_eq!(Kind::from_name("STM32F4"), Some(Kind::Stm32f4));
    assert_eq!(Kind::from_name("f4"), None);
}

#[test]
fn the_offline_adapter_parts() {
    assert!(Kind::Stm32f4.builtin_opcodes().is_none(), "the STM32F4's opcodes come from its BSDL");
    let o = Kind::Mpc5606b.builtin_opcodes().unwrap();
    assert_eq!((o.ir_len, o.idcode, o.extest, o.sample, o.preload, o.bypass), (5, 0b00001, 0b00100, 0b00011, 0b00010, 0b11111));
    // the factory codes and the reserved one are refused, and so is ACCESS_AUX_TAP_ONCE
    for v in [0b00101, 0b00110, 0b01010, 0b10010, 0b10001] {
        assert!(o.check(&[J::Ir(v)]).is_err(), "{v:#07b}");
    }
    assert_eq!(Kind::Mpc5606b.bsdl_port("PB4"), "PAD_20");
    assert_eq!(Kind::Stm32f4.bsdl_port("PB4"), "PB4");
    assert!(Kind::Stm32f4.board_list("", "x").unwrap_err().contains("dulsec debug pins"));
}

#[test]
fn the_chain_from_the_bsdl_and_the_dp() {
    let mut d = chain(vec![]);
    let taps = jtag::idcodes(&mut d).unwrap();
    let (pos, dpi) = chain_of(&taps, &t8()).unwrap();
    assert_eq!((pos, dpi), (ChainPos { index: 1, ir_lens: vec![4, 4] }, Some(0)));
    // a third TAP that neither the BSDL nor ARM's code names: its IR length isn't known, so nothing is guessed
    let c = PlainTap::new(FakeTap { ir_len: 5, ir_capture: 0b00001, idcode: Some(0x1234_5679), idcode_opcode: 0b00001 });
    let mut d = chain(vec![ChainDevice::Plain(c)]);
    let taps = jtag::idcodes(&mut d).unwrap();
    let e = chain_of(&taps, &t8()).unwrap_err().to_string();
    assert!(e.contains("TAP 2") && e.contains("0x12345679"), "{e}");
}

fn adapter() -> Stm32f4Bs<FakeBsProbe> {
    let c = PlainTap::new(FakeTap { ir_len: 5, ir_capture: 0b00001, idcode: Some(0x1234_5679), idcode_opcode: 0b00001 });
    let dap = chain(vec![ChainDevice::Plain(c)]);
    Stm32f4Bs::new(dap, ChainPos { index: 1, ir_lens: vec![4, 4, 5] }, Some(0), &t8()).unwrap()
}

#[test]
fn scans_reach_the_boundary_tap_alone() {
    let mut a = adapter();
    let (cap, id) = tg::idcode(&mut a).unwrap();
    assert!(cap.ends_with("01"), "{cap}");
    assert_eq!(id, 0x3D0C_50FD);
    let smp = a.ops().sample;
    assert_eq!(tg::dr_length(&mut a, smp, 256).unwrap(), Some(29));
    // an opcode the BSDL doesn't list is refused before anything is shifted
    let sent = a.dap.transport.log.len();
    assert!(a.tap(&[J::Ir(0b0011)]).is_err());
    assert_eq!(a.dap.transport.log.len(), sent);
    // no DP on this connection: the core can't be reached, and the error says so
    match a.cpu(&[]) {
        Err(Error::Unsupported(s)) => assert!(s.contains("stm32f4"), "{s}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn ir_probe_holds_rstn_for_the_pin_instructions() {
    let mut a = adapter();
    let p = tg::probe_ir(&mut a, None, 256).unwrap();
    let len = |n: &str| p.rows.iter().find(|r| r.name == n).unwrap_or_else(|| panic!("{n}: {:?}", p.rows)).len;
    assert_eq!(p.boundary_length, Some(29));
    assert_eq!((len("IDCODE"), len("SAMPLE"), len("PRELOAD"), len("EXTEST")), (Some(32), Some(29), Some(29), Some(29)));
    // HIGHZ and CLAMP select BYPASS (1149.1): one bit, found with the marker, the pins never driven but by the safe image
    assert_eq!((len("HIGHZ"), len("CLAMP"), len("BYPASS")), (Some(1), Some(1), Some(1)));
    let dev = a.dap.transport.bs(0);
    assert!(dev.contention.is_empty(), "{:?}", dev.contention);
    assert!(dev.extest_updates > 0);
    assert!(a.dap.transport.nrst, "RSTN released after");
}

#[test]
fn drive_and_toggle_under_extest() {
    let mut a = adapter();
    let pol = DrivePolicy::board(&["P0", "P1", "P7"]);
    let (back, warnings) = tg::drive(&mut a, &t8(), &pol, &[("P0".into(), Drive::High), ("P1".into(), Drive::Low)]).unwrap();
    assert!(warnings.is_empty());
    let b = t8();
    // the pins read back as driven: RSTN was held, so the boundary register had the pins (P1 is pulled up otherwise)
    assert_eq!((back[b.pin("P0").input.unwrap()], back[b.pin("P1").input.unwrap()]), (true, false));
    assert!(a.dap.transport.nrst);
    // a pin the board model doesn't name is refused before anything is shifted
    let sent = a.dap.transport.log.len();
    assert!(tg::drive(&mut a, &b, &DrivePolicy::board(&["P0"]), &[("P2".into(), Drive::High)]).is_err());
    assert_eq!(a.dap.transport.log.len(), sent);
    // toggling: the kept bits are the drive one scan late; no engine here, so the probe half says why
    let (host, _, probe) = tg::toggle(&mut a, &b, &pol, "P0", 40).unwrap();
    let want: Vec<bool> = (0..40).map(|k| k > 0 && (k - 1) % 2 == 0).collect();
    assert_eq!(&host[1..], &want[1..]);
    assert!(probe.unwrap_err().contains("engine"));
    assert!(a.dap.transport.bs(0).contention.is_empty());
    a.finish().unwrap();
    assert!(a.dap.transport.nrst);
}
