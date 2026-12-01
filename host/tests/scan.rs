//! Discovery against the fake probe (src/fake.rs), which runs the 1149.1 TAP state machine bit by
//! bit and refuses any request over 64 bytes.

use dory_probe::dap::Dap;
use dory_probe::fake::{FakeDp, FakeProbe, FakeTap};
use dory_probe::{scan, topology_from_scan, ScanOptions};

fn tap(ir_len: usize, ir_capture: u64, idcode: Option<u32>) -> FakeTap {
    FakeTap { ir_len, ir_capture, idcode, idcode_opcode: 1 }
}

fn dp() -> Option<FakeDp> {
    Some(FakeDp { dpidr: 0x2BA0_1477, aps: vec![(0, 0x2477_0011)], powers_up: true })
}

#[test]
fn stm32f4_like_chain_and_dp() {
    let mut dap = Dap::new(FakeProbe::stm32f4_like());
    let s = scan(&mut dap, ScanOptions::default()).unwrap();
    let c = s.jtag.clone().unwrap().unwrap();
    let ids: Vec<_> = c.taps.iter().map(|t| t.idcode).collect();
    assert_eq!(ids, vec![Some(0x4BA0_0477), Some(0x0641_9041)]);
    let ir = c.ir.unwrap();
    assert_eq!(ir.total, 9);
    assert_eq!(ir.guess(), Some(&[4usize, 5][..]));
    let w = s.swd.clone().unwrap().unwrap();
    assert_eq!(w.dpidr.raw, 0x2BA0_1477);
    assert!(w.powered_up);
    assert_eq!(w.aps.len(), 1);
    assert_eq!(w.aps[0].kind, "AHB3-AP");
    let t = topology_from_scan(&s);
    assert_eq!(t.chain[0].ir_len, Some(4));
    assert_eq!(t.chain[1].ir_len, Some(5));
    assert_eq!(t.chain[1].ir_len_from, Some("discovery"));
    assert!(dap.transport.log.iter().all(|r| r.len() <= 64));
}

#[test]
fn bypass_device_in_the_middle() {
    let chain = vec![
        tap(4, 0b0001, Some(0x1000_0001)),
        tap(3, 0b001, None),
        tap(6, 0b000001, Some(0x2000_0003)),
    ];
    let s = scan(&mut Dap::new(FakeProbe::new(chain, None)), ScanOptions { swd: false, ..Default::default() }).unwrap();
    let c = s.jtag.unwrap().unwrap();
    let ids: Vec<_> = c.taps.iter().map(|t| t.idcode).collect();
    assert_eq!(ids, vec![Some(0x1000_0001), None, Some(0x2000_0003)]);
    let ir = c.ir.unwrap();
    assert_eq!(ir.total, 13);
    assert_eq!(ir.guess(), Some(&[4usize, 3, 6][..]));
}

#[test]
fn ambiguous_capture_gives_no_guess() {
    // device 0 captures 0b0101: "1, 0" twice, so 4 + 2 and 2 + 4 both fit
    let chain = vec![tap(4, 0b0101, Some(0x1000_0001)), tap(2, 0b01, Some(0x2000_0003))];
    let s = scan(&mut Dap::new(FakeProbe::new(chain, None)), ScanOptions { swd: false, ..Default::default() }).unwrap();
    let ir = s.jtag.unwrap().unwrap().ir.unwrap();
    assert_eq!(ir.total, 6);
    assert_eq!(ir.guess(), None);
    assert!(ir.candidates.len() >= 2);
}

#[test]
fn capture_breaking_1149_fits_nothing() {
    // LSBs 0b11 instead of 0b01
    let chain = vec![tap(4, 0b0011, Some(0x1000_0001))];
    let s = scan(&mut Dap::new(FakeProbe::new(chain, None)), ScanOptions { swd: false, ..Default::default() }).unwrap();
    let ir = s.jtag.unwrap().unwrap().ir.unwrap();
    assert_eq!(ir.total, 4);
    assert!(ir.candidates.is_empty());
}

#[test]
fn long_chain_needs_many_packets() {
    let chain: Vec<_> = (0..10).map(|k| tap(5, 0b00001, Some(0x0100_0001 | (k << 12)))).collect();
    let mut dap = Dap::new(FakeProbe::new(chain, None));
    let s = scan(&mut dap, ScanOptions { swd: false, ..Default::default() }).unwrap();
    let c = s.jtag.unwrap().unwrap();
    assert_eq!(c.taps.len(), 10);
    assert_eq!(c.taps[9].idcode, Some(0x0100_9001));
    assert_eq!(c.ir.unwrap().guess(), Some(&[5usize; 10][..]));
    let jtag_requests = dap.transport.log.iter().filter(|r| r[0] == dory_probe::dap::ID_JTAG_SEQUENCE).count();
    // A 64-TCK sequence is 9 bytes, so 6 fit a packet: the 544-bit DR shift and the 512-bit IR
    // shift need at least 2 packets each.
    assert!(jtag_requests >= 4, "{jtag_requests}");
    assert!(dap.transport.log.iter().all(|r| r.len() <= 64));
}

#[test]
fn no_target_at_all() {
    let s = scan(&mut Dap::new(FakeProbe::new(vec![], None)), ScanOptions::default()).unwrap();
    let c = s.jtag.unwrap().unwrap();
    assert!(c.taps.is_empty());
    assert!(!c.tdo_stuck_low);
    let e = s.swd.unwrap().unwrap_err();
    assert!(e.contains("no ACK"), "{e}");
}

#[test]
fn swd_only_probe_skips_jtag() {
    let mut p = FakeProbe::new(vec![], dp());
    p.caps = 0x01;
    let s = scan(&mut Dap::new(p), ScanOptions::default()).unwrap();
    assert!(s.jtag.is_none());
    assert_eq!(s.swd.unwrap().unwrap().dpidr.raw, 0x2BA0_1477);
}

#[test]
fn dp_that_never_powers_up() {
    let p = FakeProbe::new(vec![], Some(FakeDp { dpidr: 0x0BC1_1477, aps: vec![(0, 0x2477_0011)], powers_up: false }));
    let w = scan(&mut Dap::new(p), ScanOptions { jtag: false, ..Default::default() }).unwrap().swd.unwrap().unwrap();
    assert!(!w.powered_up);
    assert!(w.aps.is_empty());
}

/// The TRK at 23:37 on 2026-11-30 (G7064): the MPC5606BK's JTAGC had handed the chain to the e200 OnCE TAP and a
/// Test-Logic-Reset doesn't give it back, so the chain reads as the OnCE alone (JTAG ID 0x07C1C01D, IR 10). The part
/// file names it, so it's still an e200 chain: no SWD is tried on it, and the topology says what it is.
#[test]
fn a_lone_e200_once_tap_is_named_and_gets_no_swd() {
    let mut dap = Dap::new(FakeProbe::new(vec![tap(10, 0b10_0000_0001, Some(0x07C1_C01D))], dp()));
    let s = scan(&mut dap, ScanOptions::default()).unwrap();
    let c = s.jtag.clone().unwrap().unwrap();
    assert_eq!(c.taps[0].idcode, Some(0x07C1_C01D));
    match &s.swd {
        Some(Err(e)) => assert!(e.contains("not tried"), "{e}"),
        other => panic!("SWD was tried on an OnCE TAP: {other:?}"),
    }
    let t = topology_from_scan(&s);
    assert!(t.chain[0].what.as_deref().is_some_and(|w| w.contains("OnCE TAP, left selected")), "{:?}", t.chain[0].what);
}
