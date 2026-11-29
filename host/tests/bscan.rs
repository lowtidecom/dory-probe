//! Boundary scan against the fake chain in src/fake_bs.rs: a DORY_T8 (tests/data/dory_t8.bsd, a
//! made-up part) between two plain TAPs, so every scan goes through BYPASS on both sides.

use dory_probe::bscan::bsdl::{Bsdl, CellFunction, Disabled};
use dory_probe::bscan::learn::{compare, learn_pin, Verdict};
use dory_probe::bscan::spi::{BsSpi, HostRunner, Program, SpiNor, SpiPins};
use dory_probe::bscan::{BsError, BsTap, ChainPos, DrivePolicy, Drive, HeldElsewhere, SwjNrst};
use dory_probe::dap::{Dap, Port};
use dory_probe::fake::FakeTap;
use dory_probe::fake_bs::{ChainDevice, FakeBsDevice, FakeBsProbe, FakeSpiNor, FlashWiring, PlainTap};

const T8: &str = include_str!("data/dory_t8.bsd");
const ST_LQFP144: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../bsdl/st/STM32F42x_43x_LQFP144.bsd");

fn t8() -> Bsdl {
    Bsdl::parse(T8).unwrap()
}

/// Index 0 (nearest TDO): an IR-4 TAP; 1: the DORY_T8; 2: an IR-5 TAP.
fn chain_with(dev: FakeBsDevice) -> Dap<FakeBsProbe> {
    let a = PlainTap::new(FakeTap { ir_len: 4, ir_capture: 0b0001, idcode: Some(0x4BA0_0477), idcode_opcode: 0b1110 });
    let c = PlainTap::new(FakeTap { ir_len: 5, ir_capture: 0b00001, idcode: Some(0x1234_5679), idcode_opcode: 0b00001 });
    let probe = FakeBsProbe::new(vec![ChainDevice::Plain(a), ChainDevice::Bs(Box::new(dev)), ChainDevice::Plain(c)], "RSTN");
    let mut dap = Dap::new(probe);
    dap.connect(Port::Jtag).unwrap();
    dap
}

fn chain() -> Dap<FakeBsProbe> {
    chain_with(FakeBsDevice::new(t8()))
}

fn pos() -> ChainPos {
    ChainPos { index: 1, ir_lens: vec![4, 4, 5] }
}

fn tap(policy: DrivePolicy) -> BsTap {
    BsTap::new(t8(), pos(), policy).unwrap()
}

// ---- BSDL ------------------------------------------------------------------------------------

#[test]
fn bsdl_hand_written() {
    let b = t8();
    assert_eq!(b.entity, "DORY_T8");
    assert_eq!(b.instruction_length, 4);
    assert_eq!(b.opcode("EXTEST"), Some(0b0000));
    assert_eq!(b.opcode("SAMPLE"), Some(0b0010));
    assert_eq!(b.opcode("PRELOAD"), Some(0b0010));
    assert_eq!(b.opcode("IDCODE"), Some(0b0001));
    assert_eq!(b.opcode("HIGHZ"), Some(0b0101));
    assert_eq!(b.instruction("BYPASS").unwrap().opcodes, vec![0b1111, 0b1110]);
    assert!(b.instruction_capture.unwrap().matches(0b0101));
    assert_eq!(b.idcode.unwrap().value, 0x3D0C_50FD);
    assert_eq!(b.boundary_length, 29);
    assert_eq!(b.cells.len(), 29);
    assert_eq!(b.compliance, vec![("RSTN".to_string(), false)]);
    // ports: grouped names, a vector, linkage
    assert_eq!(b.ports.len(), 17);
    assert_eq!(b.port("D").unwrap().vector, Some((0, 1)));
    assert_eq!(b.pin_map["P3"], vec!["10"]);
    assert_eq!(b.pin_map["VDD"], vec!["17", "24"]);
    // cells
    let p0 = b.pin("P0");
    assert_eq!((p0.input, p0.output), (Some(3), Some(4)));
    assert_eq!(p0.control.map(|r| (r.cell, r.disable, r.result)), Some((5, true, Disabled::Z)));
    let p5 = b.pin("P5");
    assert_eq!(p5.control.map(|r| (r.cell, r.disable, r.result)), Some((20, false, Disabled::Weak1)));
    assert_eq!(b.cells[20].function, CellFunction::ControlR);
    let p6 = b.pin("P6");
    assert_eq!((p6.input, p6.output), (Some(21), Some(21)), "a BC_7 bidir cell is both");
    let p7 = b.pin("P7");
    assert_eq!((p7.input, p7.output, p7.control), (None, Some(2), None));
    assert_eq!(b.pin("D(1)").input, Some(26));
    assert_eq!(b.cells[0].function, CellFunction::Internal);
    assert_eq!(b.cells[0].safe, Some(false));
    assert_eq!(b.cells[3].safe, None);
}

#[test]
fn bsdl_errors() {
    // the register lists fewer cells than BOUNDARY_LENGTH
    let short = T8.replace("BOUNDARY_LENGTH of DORY_T8 : entity is 29", "BOUNDARY_LENGTH of DORY_T8 : entity is 30");
    assert!(Bsdl::parse(&short).unwrap_err().0.contains("BOUNDARY_LENGTH"));
    // an output pointing at a cell that isn't a control cell
    let bad = T8.replace("(BC_1, P0,   output3,  X, 5, 1, Z)", "(BC_1, P0,   output3,  X, 6, 1, Z)");
    assert!(Bsdl::parse(&bad).unwrap_err().0.contains("control"));
    // an opcode of the wrong length
    let bad = T8.replace("EXTEST (0000)", "EXTEST (00000)");
    assert!(Bsdl::parse(&bad).is_err());
}

#[test]
fn bsdl_st_stm32f42x_lqfp144() {
    let Ok(text) = std::fs::read_to_string(ST_LQFP144) else {
        eprintln!("skipped: {ST_LQFP144} is not here (ST's file, kept out of git)");
        return;
    };
    let b = Bsdl::parse(&text).unwrap();
    assert_eq!(b.entity, "STM32F42x_43x_LQFP144");
    assert_eq!(b.instruction_length, 5);
    assert_eq!(b.opcode("EXTEST"), Some(0b00000));
    assert_eq!(b.opcode("SAMPLE"), Some(0b00010));
    assert_eq!(b.opcode("PRELOAD"), Some(0b00010));
    assert_eq!(b.opcode("IDCODE"), Some(0b00001));
    assert_eq!(b.opcode("BYPASS"), Some(0b11111));
    assert_eq!(b.boundary_length, 490);
    assert_eq!(b.cells.len(), 490);
    assert_eq!(b.compliance, vec![("NRST".to_string(), false)]);
    let pc13 = b.pin("PC13");
    assert_eq!((pc13.input, pc13.output), (Some(469), Some(470)));
    let r = pc13.control.unwrap();
    assert_eq!((r.cell, r.disable, r.result), (471, true, Disabled::Z));
    let pb14 = b.pin("PB14");
    assert_eq!((pb14.input, pb14.output, pb14.control.map(|r| r.cell)), (Some(238), Some(239), Some(240)));
    assert_eq!(b.pin_map["PC13"], vec!["7"]);
    assert!(b.idcode.unwrap().matches(0x2641_9041) && !b.idcode.unwrap().matches(0x2641_9043));
    assert!(b.pin("NRST") == Default::default(), "NRST has no cells");
    // the IDCODE the bench chain reports for the boundary-scan TAP
    assert!(b.idcode.unwrap().matches(0x0641_9041));
}

// ---- chain operations -------------------------------------------------------------------------

#[test]
fn length_by_shifting_through_bypass() {
    let mut dap = chain();
    let mut t = tap(DrivePolicy::default());
    assert_eq!(t.measure_length(&mut dap, 256).unwrap(), Some(29));
    assert_eq!(t.check_length(&mut dap).unwrap(), 29);
    // a BSDL that says 30 cells for this part
    let mut wrong = t8();
    wrong.boundary_length = 30;
    let mut t = BsTap::new(wrong, pos(), DrivePolicy::default()).unwrap();
    assert_eq!(t.check_length(&mut dap).unwrap_err(), BsError::Length { bsdl: 30, measured: Some(29) });
}

#[test]
fn wrong_chain_position_is_caught() {
    let mut dap = chain();
    // IR lengths in the wrong order: the T8's IR capture lands somewhere else
    let mut t = BsTap::new(t8(), ChainPos { index: 1, ir_lens: vec![5, 4, 4] }, DrivePolicy::default()).unwrap();
    assert!(matches!(t.select(&mut dap, "SAMPLE"), Err(BsError::IrCapture { .. })));
    assert!(BsTap::new(t8(), ChainPos { index: 0, ir_lens: vec![5] }, DrivePolicy::default()).is_err());
}

#[test]
fn sample_reads_pins_by_name() {
    let mut dap = chain();
    {
        let d = dap.transport.bs(0);
        d.core_set("P2", Some(false));
        d.core_set("IN0", Some(false));
        d.core_set("P6", Some(false));
    }
    let mut t = tap(DrivePolicy::default());
    let s = t.sample(&mut dap).unwrap();
    let pins = s.pins(&t.bsdl);
    assert!(!pins["P2"] && !pins["IN0"] && !pins["P6"]);
    assert!(pins["P0"] && pins["P1"], "undriven pins float high");
    assert!(!pins.contains_key("P7"), "P7 has no input cell");
    dap.transport.bs(0).core_set("P2", Some(true));
    assert!(t.sample(&mut dap).unwrap().pin(&t.bsdl, "P2").unwrap());
    assert!(matches!(s.pin(&t.bsdl, "PX"), Err(BsError::UnknownPin(_))));
}

#[test]
fn wrong_cell_number_reads_the_wrong_pin() {
    let mut dap = chain();
    dap.transport.bs(0).core_set("P2", Some(false));
    // the map says P2's input is cell 12 (really P3's)
    let wrong = Bsdl::parse(&T8.replace("\" 9 (BC_4, P2,", "\" 9 (BC_4, P9,").replace("\"12 (BC_4, P3,", "\"12 (BC_4, P2,")).unwrap();
    let mut good = tap(DrivePolicy::default());
    let mut bad = BsTap::new(wrong, pos(), DrivePolicy::default()).unwrap();
    assert!(!good.sample(&mut dap).unwrap().pin(&good.bsdl, "P2").unwrap());
    assert!(bad.sample(&mut dap).unwrap().pin(&bad.bsdl, "P2").unwrap(), "reads P3, which floats high");
}

#[test]
fn preload_then_extest_drives_and_reads_back() {
    let mut dap = chain();
    let mut t = tap(DrivePolicy::default());
    let mut nrst = SwjNrst::new("RSTN");
    t.extest_begin(&mut dap, &mut nrst).unwrap();
    assert!(!dap.transport.nrst, "the compliance pattern holds RSTN low");
    t.drive(&mut dap, &[("P4", Drive::Low), ("D(1)", Drive::Low), ("P5", Drive::Low)]).unwrap();
    {
        let d = dap.transport.bs(0);
        assert!(!d.level("P4") && !d.level("D(1)") && !d.level("P5"));
        assert!(d.level("P0"), "P0's output is still off");
    }
    let s = t.read(&mut dap).unwrap();
    assert!(!s.pin(&t.bsdl, "P4").unwrap() && !s.pin(&t.bsdl, "P5").unwrap());
    assert!(s.pin(&t.bsdl, "P0").unwrap());
    // P6 is one bidir cell: drive it low, read it back through the same cell
    t.drive(&mut dap, &[("P6", Drive::Low)]).unwrap();
    assert!(!t.read(&mut dap).unwrap().pin(&t.bsdl, "P6").unwrap());
    // turning P4 off: it floats back high
    t.drive(&mut dap, &[("P4", Drive::Off)]).unwrap();
    assert!(dap.transport.bs(0).level("P4"));
    // HIGHZ through the control cells: P5 off goes to its weak 1, P6 floats high
    t.highz(&mut dap).unwrap();
    let s = t.read(&mut dap).unwrap();
    assert!(s.pin(&t.bsdl, "P5").unwrap() && s.pin(&t.bsdl, "P6").unwrap() && s.pin(&t.bsdl, "D(1)").unwrap());
    t.extest_end(&mut dap, &mut nrst).unwrap();
    assert!(dap.transport.nrst);
    assert!(matches!(t.drive(&mut dap, &[("P4", Drive::Low)]), Err(BsError::Chain(_))), "EXTEST is over");
}

#[test]
fn extest_needs_the_compliance_pattern() {
    let mut dap = chain();
    let mut t = tap(DrivePolicy::default());
    // nothing holds RSTN low: the fake part leaves its pins to the core
    t.extest_begin(&mut dap, &mut HeldElsewhere).unwrap();
    t.drive(&mut dap, &[("P4", Drive::Low)]).unwrap();
    assert!(dap.transport.bs(0).level("P4"), "the pin didn't follow without RSTN low");
    // a hook that can't hold the port the pattern names
    let mut t = tap(DrivePolicy::default());
    let e = t.extest_begin(&mut dap, &mut SwjNrst::new("NRST")).unwrap_err();
    assert!(matches!(e, BsError::Compliance(ref s) if s.contains("RSTN")), "{e}");
}

#[test]
fn output2_pin_drives_in_extest() {
    let mut dap = chain();
    let mut t = tap(DrivePolicy::default());
    t.extest_begin(&mut dap, &mut SwjNrst::new("RSTN")).unwrap();
    t.drive(&mut dap, &[("P7", Drive::High)]).unwrap();
    assert!(dap.transport.bs(0).level("P7"));
    t.drive(&mut dap, &[("P7", Drive::Low)]).unwrap();
    assert!(!dap.transport.bs(0).level("P7"));
    assert!(matches!(t.drive(&mut dap, &[("P7", Drive::Off)]), Err(BsError::NotDrivable { .. })));
    assert!(matches!(t.drive(&mut dap, &[("IN0", Drive::High)]), Err(BsError::NotDrivable { .. })));
}

// ---- EXTEST safety (Q7) ---------------------------------------------------------------------

#[test]
fn board_model_refuses_unsafe_pins() {
    let mut dap = chain();
    // the safe image drives P7 (output2), so the model lists it
    let mut policy = DrivePolicy::board(&["P4", "P7"]);
    policy.board.as_mut().unwrap().nets.insert("P5".into(), "BUTTON".into());
    let mut t = tap(policy);
    t.extest_begin(&mut dap, &mut SwjNrst::new("RSTN")).unwrap();
    t.drive(&mut dap, &[("P4", Drive::Low)]).unwrap();
    let before = dap.transport.bs(0).extest_updates;
    let e = t.drive(&mut dap, &[("P5", Drive::High)]).unwrap_err();
    assert_eq!(e, BsError::Unsafe { pin: "P5".into(), net: Some("BUTTON".into()) });
    assert!(e.to_string().contains("P5") && e.to_string().contains("BUTTON"));
    assert_eq!(dap.transport.bs(0).extest_updates, before, "nothing was shifted");
    // turning an unsafe pin off is always fine
    t.drive(&mut dap, &[("P5", Drive::Off)]).unwrap();
    assert!(t.warnings.is_empty());

    // the same pin, named for this run
    let mut t = tap(DrivePolicy::board(&["P4", "P7"]).allowing(&["P5"]));
    t.extest_begin(&mut dap, &mut SwjNrst::new("RSTN")).unwrap();
    t.drive(&mut dap, &[("P5", Drive::High)]).unwrap();

    // a model that doesn't list P7: EXTEST itself would drive it, so it is refused up front
    let mut t = tap(DrivePolicy::board(&["P4"]));
    assert!(matches!(t.extest_begin(&mut dap, &mut SwjNrst::new("RSTN")), Err(BsError::Unsafe { pin, .. }) if pin == "P7"));
}

#[test]
fn no_board_model_warns_and_allows() {
    let mut dap = chain();
    let mut t = tap(DrivePolicy::default());
    t.extest_begin(&mut dap, &mut SwjNrst::new("RSTN")).unwrap();
    t.drive(&mut dap, &[("P5", Drive::High), ("P3", Drive::Low)]).unwrap();
    t.drive(&mut dap, &[("P3", Drive::High)]).unwrap();
    assert!(t.warnings.iter().any(|w| w.contains("P5")));
    assert_eq!(t.warnings.iter().filter(|w| w.contains("P3")).count(), 1, "each warning once");
}

// ---- learning the cell map --------------------------------------------------------------------

#[test]
fn learned_map_agrees_with_the_bsdl() {
    let mut dap = chain();
    let mut t = tap(DrivePolicy::default());
    let mut learned = vec![];
    for pin in ["P0", "P2", "P6", "IN0", "D(0)"] {
        let l = learn_pin(&mut t, &mut dap, pin, |dap, level| {
            dap.transport.bs(0).core_set(pin, Some(level));
            Ok(())
        })
        .unwrap();
        dap.transport.bs(0).core_set(pin, None);
        learned.push(l);
    }
    assert!(learned[1].followed.contains(&9) && learned[1].followed.contains(&10), "{:?}", learned[1]);
    let checks = compare(&t.bsdl, &learned);
    for c in &checks {
        assert_eq!(c.verdict, Verdict::Agrees, "{c:?}");
    }
    // a pin the core can't drive: nothing follows
    let l = learn_pin(&mut t, &mut dap, "P3", |_, _| Ok(())).unwrap();
    assert_eq!(compare(&t.bsdl, &[l])[0].verdict, Verdict::NotSeen);
}

/// On the bench the core drives the pin through the JTAG-DP on the same chain, and each DAP transfer loads BYPASS
/// into the other TAPs' IRs; learning must load SAMPLE again for every sample, not trust the one it loaded first
#[test]
fn learning_survives_other_jtag_traffic_between_samples() {
    let mut dap = chain();
    let mut t = tap(DrivePolicy::default());
    let ir_total: usize = t.pos.ir_lens.iter().sum();
    let l = learn_pin(&mut t, &mut dap, "P2", |dap, level| {
        dap.transport.bs(0).core_set("P2", Some(level));
        // what a DAP_Transfer through another TAP leaves behind: every IR in BYPASS
        dory_probe::jtag::shift(dap, true, &vec![true; ir_total])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(compare(&t.bsdl, &[l])[0].verdict, Verdict::Agrees);
}

#[test]
fn learned_map_catches_a_wrong_bsdl() {
    let mut dap = chain();
    let mut t = tap(DrivePolicy::default());
    let l = learn_pin(&mut t, &mut dap, "P2", |dap, level| {
        dap.transport.bs(0).core_set("P2", Some(level));
        Ok(())
    })
    .unwrap();
    // a BSDL with P2 and P3's input cells swapped
    let wrong = Bsdl::parse(&T8.replace("\" 9 (BC_4, P2,", "\" 9 (BC_4, P3,").replace("\"12 (BC_4, P3,", "\"12 (BC_4, P2,")).unwrap();
    let c = &compare(&wrong, &[l])[0];
    assert_eq!(c.verdict, Verdict::Disagrees);
    assert_eq!(c.bsdl_input, Some(12));
    assert!(c.foreign.contains(&(9, Some("P3".into()))), "{c:?}");
}

// ---- SPI over the boundary register -----------------------------------------------------------

const JEDEC: [u8; 3] = [0xEF, 0x40, 0x11];

fn with_flash(miso_wire: &str, mosi_wire: &str) -> Dap<FakeBsProbe> {
    let flash = FakeSpiNor::new(JEDEC, 64 * 1024);
    let w = FlashWiring { cs: "P0".into(), sck: "P1".into(), mosi: mosi_wire.into(), miso: miso_wire.into() };
    chain_with(FakeBsDevice::new(t8()).with_flash(flash, w))
}

fn spi_policy() -> DrivePolicy {
    DrivePolicy::board(&["P0", "P1", "P2", "P7"])
}

#[test]
fn spi_nor_jedec_program_read_back() {
    let mut dap = with_flash("P3", "P2");
    let mut t = tap(spi_policy());
    let mut nrst = SwjNrst::new("RSTN");
    t.extest_begin(&mut dap, &mut nrst).unwrap();
    {
        let bus = BsSpi::new(&mut t, SpiPins::new("P0", "P1", "P2", "P3"), HostRunner::new(&mut dap)).unwrap();
        let mut f = SpiNor::new(bus);
        f.read_chunk = 64;
        assert_eq!(f.probe().unwrap(), JEDEC);
        let page: Vec<u8> = (0..256u32).map(|k| (k * 7 + 3) as u8).collect();
        f.sector_erase(0x1000).unwrap();
        f.page_program(0x1100, &page).unwrap();
        // a program across a page boundary is split
        f.program(0x12F0, &[0xA5; 32]).unwrap();
        assert_eq!(f.read(0x1100, 256).unwrap(), page);
        assert_eq!(f.read(0x12F0, 32).unwrap(), vec![0xA5; 32]);
        assert_eq!(f.read(0x1000, 4).unwrap(), vec![0xFF; 4]);
        // each transfer is one program: a 1-byte command and 3-byte reply is 2*32+1 scans plus
        // the idle scan before the first one
        let id = &f.bus.programs[0];
        assert_eq!(id.steps.len(), 2 * 32 + 1 + 1);
        assert_eq!(id.captures(), 24);
        assert!(id.steps.iter().skip(1).all(|s| s.flip.len() <= 3), "only changed bits per edge");
        assert!(f.page_program(0x10F0, &[0; 32]).is_err(), "crosses a page");
    }
    let d = dap.transport.bs(0);
    let (flash, _) = d.flash.as_ref().unwrap();
    assert_eq!(flash.mem[0x1100], 3);
    assert_eq!(flash.mem[0x1101], 10);
    assert!(flash.commands.contains(&0x20) && flash.commands.contains(&0x02));
    assert!(d.contention.is_empty(), "{:?}", d.contention);
    t.extest_end(&mut dap, &mut nrst).unwrap();
}

#[test]
fn spi_with_mosi_and_miso_swapped_finds_no_flash() {
    // the flash's MISO is on P2 and its MOSI on P3, the host thinks the other way round
    let mut dap = with_flash("P2", "P3");
    let mut t = tap(spi_policy());
    t.extest_begin(&mut dap, &mut SwjNrst::new("RSTN")).unwrap();
    let bus = BsSpi::new(&mut t, SpiPins::new("P0", "P1", "P2", "P3"), HostRunner::new(&mut dap)).unwrap();
    let mut f = SpiNor::new(bus);
    let e = f.probe().unwrap_err();
    assert!(matches!(e, BsError::Flash(ref s) if s.contains("no flash")), "{e}");
}

#[test]
fn spi_refuses_miso_driven_or_unsafe_pins() {
    let mut dap = with_flash("P3", "P2");
    // a model that doesn't mark MOSI safe
    let mut t = tap(DrivePolicy::board(&["P0", "P1", "P7"]));
    t.extest_begin(&mut dap, &mut SwjNrst::new("RSTN")).unwrap();
    let e = BsSpi::new(&mut t, SpiPins::new("P0", "P1", "P2", "P3"), HostRunner::new(&mut dap)).err().unwrap();
    assert_eq!(e, BsError::Unsafe { pin: "P2".into(), net: None });
}

#[test]
fn spi_needs_extest() {
    let mut dap = with_flash("P3", "P2");
    let mut t = tap(spi_policy());
    let bus = BsSpi::new(&mut t, SpiPins::new("P0", "P1", "P2", "P3"), HostRunner::new(&mut dap)).unwrap();
    assert!(matches!(SpiNor::new(bus).jedec_id(), Err(BsError::Chain(_))));
}

#[test]
fn program_bytes_round_trip() {
    let mut dap = with_flash("P3", "P2");
    let mut t = tap(spi_policy());
    t.extest_begin(&mut dap, &mut SwjNrst::new("RSTN")).unwrap();
    let bus = BsSpi::new(&mut t, SpiPins::new("P0", "P1", "P2", "P3"), HostRunner::new(&mut dap)).unwrap();
    let p = bus.program(&[0x03, 0, 0x10, 0], 2).unwrap();
    assert_eq!(p.length, 29 + 2);
    let bytes = p.encode();
    assert_eq!(Program::decode(&bytes).unwrap(), p);
    // a step flipping more than 126 bits is split and comes back whole
    let start = vec![false; 300];
    let big = Program::from_images(start.clone(), &[(vec![true; 300], Some(299)), (vec![true; 300], None)]).unwrap();
    assert_eq!(Program::decode(&big.encode()).unwrap(), big);
    assert!(Program::decode(&bytes[..bytes.len() - 1]).is_err());
}

/// The probe's vector runner (the firmware's BSPROG, as engine_model.rs runs it) gives what the host runner gives:
/// the JEDEC ID, and a page programmed and read back
#[test]
fn the_engine_runner_matches_the_host_runner_on_spi_nor() {
    use dory_probe::bscan::engine_runner::ModelRunner;
    let mut dap = with_flash("P3", "P2");
    let mut t = tap(spi_policy());
    let mut nrst = SwjNrst::new("RSTN");
    t.extest_begin(&mut dap, &mut nrst).unwrap();
    let page: Vec<u8> = (0..256u32).map(|k| (k * 11 + 5) as u8).collect();
    {
        let bus = BsSpi::new(&mut t, SpiPins::new("P0", "P1", "P2", "P3"), ModelRunner { dap: &mut dap }).unwrap();
        let mut f = SpiNor::new(bus);
        f.read_chunk = 64;
        assert_eq!(f.probe().unwrap(), JEDEC);
        f.sector_erase(0x2000).unwrap();
        f.page_program(0x2000, &page).unwrap();
        assert_eq!(f.read(0x2000, 256).unwrap(), page);
    }
    // the host runner reads the same page the engine runner wrote
    let bus = BsSpi::new(&mut t, SpiPins::new("P0", "P1", "P2", "P3"), HostRunner::new(&mut dap)).unwrap();
    let mut f = SpiNor::new(bus);
    f.read_chunk = 64;
    assert_eq!(f.read(0x2000, 256).unwrap(), page);
}
