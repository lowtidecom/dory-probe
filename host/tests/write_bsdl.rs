//! `dory bs write-bsdl`: a BSDL written from a measured cell map reads back through the crate's own
//! parser with the same cells. The maps here are made up (no vendor data); the reference BSDL is
//! tests/data/dory_t8.bsd, the made-up part.

use dory_probe::bscan::bsdl::{Bsdl, CellFunction, Disabled};
use dory_probe::bscan::measured::{write_bsdl, MeasuredMap, MeasuredPin};

const T8: &str = include_str!("data/dory_t8.bsd");

fn pin(name: &str, input: &[usize], output: &[usize], control: &[(usize, bool)]) -> MeasuredPin {
    MeasuredPin { pin: name.into(), input: input.to_vec(), output: output.to_vec(), control: control.to_vec(), extest: "drove high and low".into() }
}

/// 12 cells: PX0 (input 1, output 2, control 3 on at 0), PX1 (input 4, output 5, control 6 on at 1),
/// PX2 two input candidates and no output (the RC pair case), cell 9 noisy, the rest not claimed.
fn map() -> MeasuredMap {
    MeasuredMap {
        noisy: vec![9],
        safe_image_differs_at: vec![],
        pins: vec![pin("PX0", &[1], &[2], &[(3, false)]), pin("PX1", &[4], &[5], &[(6, true)]), pin("PX2", &[7, 8], &[], &[])],
        boundary_length: Some(12),
        ir_length: Some(4),
        ir_capture: Some("0101".into()),
        idcode: Some("0x3d0c50fd".into()),
        // cell 0 first; cell 3 is PX0's control, off at 1; cell 6 PX1's, off at 0
        safe_image: Some("011100100000".into()),
    }
}

#[test]
fn round_trip_with_reference() {
    let m = map();
    let reference = Bsdl::parse(T8).unwrap();
    let text = write_bsdl(&m, Some(&reference), "MADE_UP_MEASURED", "test map").unwrap();
    let b = Bsdl::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(b.entity, "MADE_UP_MEASURED");
    assert_eq!(b.boundary_length, 12);
    assert_eq!(b.cells.len(), 12);
    assert_eq!(b.instruction_length, 4);
    assert_eq!(b.idcode.unwrap().value, 0x3D0C_50FD);
    assert!(b.instruction_capture.unwrap().matches(0b0001) && !b.instruction_capture.unwrap().matches(0b0011));
    // the measured pins give back the map's cells
    for p in &m.pins[..2] {
        let c = b.pin(&p.pin);
        assert_eq!(c.input, Some(p.input[0]), "{}", p.pin);
        assert_eq!(c.output, Some(p.output[0]), "{}", p.pin);
        let r = c.control.unwrap();
        assert_eq!((r.cell, !r.disable), p.control[0], "{}", p.pin);
        assert_eq!(r.result, Disabled::Z);
    }
    // the ambiguous pin: nothing written for it
    assert_eq!(b.pin("PX2"), Default::default());
    assert!(b.port("PX2").is_none());
    assert!(text.contains("PX2: not exactly one cell of each kind"));
    // unclaimed and noisy cells: INTERNAL, marked, safe from the measured image (X when noisy)
    for n in [0, 7, 8, 9, 10, 11] {
        assert_eq!(b.cells[n].function, CellFunction::Internal, "cell {n}");
        assert!(b.cells[n].port.is_none());
    }
    assert_eq!(b.cells[0].safe, Some(false));
    assert_eq!(b.cells[9].safe, None);
    assert!(text.contains("not measured: changed with nothing driven"));
    // control cells' safe value is their off value; outputs' the image's
    assert_eq!(b.cells[3].safe, Some(true));
    assert_eq!(b.cells[6].safe, Some(false));
    // (the made-up image reads 1 at cell 6: the off value wins, and the line says so)
    assert!(text.contains("the safe image read 1 here, the off value 0 is written"));
    assert_eq!(b.cells[2].safe, Some(true));
    // opcodes: the five from the reference, nothing else of its
    assert_eq!(b.opcode("EXTEST"), reference.opcode("EXTEST"));
    assert_eq!(b.opcode("SAMPLE"), reference.opcode("SAMPLE"));
    assert_eq!(b.opcode("PRELOAD"), reference.opcode("PRELOAD"));
    assert_eq!(b.opcode("IDCODE"), reference.opcode("IDCODE"));
    assert_eq!(b.instruction("BYPASS").unwrap().opcodes, reference.instruction("BYPASS").unwrap().opcodes);
    assert!(b.instruction("HIGHZ").is_none() && b.instruction("CLAMP").is_none());
    assert!(text.contains("taken from the reference BSDL"));
    // no compliance pattern copied, and the reference's ports aren't there
    assert!(b.compliance.is_empty());
    assert!(b.port("RSTN").is_none() && b.port("P0").is_none());
}

#[test]
fn round_trip_without_reference() {
    let text = write_bsdl(&map(), None, "made-up part", "test map").unwrap();
    let b = Bsdl::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(b.entity, "made_up_part");
    assert_eq!(b.instructions.len(), 1);
    assert_eq!(b.instruction("BYPASS").unwrap().opcodes, vec![0b1111]);
    assert!(b.pin_map.is_empty());
    assert_eq!(b.pin("PX1").output, Some(5));
}

#[test]
fn the_reference_never_supplies_cells() {
    // a map whose pins have the reference's names but different cells: the written file has the map's
    let m = MeasuredMap { pins: vec![pin("P0", &[10], &[11], &[(0, false)])], safe_image: None, ..map() };
    let reference = Bsdl::parse(T8).unwrap();
    let text = write_bsdl(&m, Some(&reference), "X", "test map").unwrap();
    let b = Bsdl::parse(&text).unwrap();
    let c = b.pin("P0");
    assert_eq!((c.input, c.output, c.control.map(|r| (r.cell, r.disable))), (Some(10), Some(11), Some((0, true))));
    // P1 is in the reference, not in the map
    assert!(b.port("P1").is_none());
    // the package pin is the reference's (P0:7)
    assert_eq!(b.pin_map.get("P0"), Some(&vec!["7".to_string()]));
    // no safe image: X everywhere but control cells
    assert!(b.cells.iter().all(|c| c.safe.is_none() || c.function.is_control()));
}

#[test]
fn ambiguous_cells_are_left_out() {
    // two pins claim cell 1 as their input: neither gets it
    let m = MeasuredMap { pins: vec![pin("PX0", &[1], &[2], &[(3, false)]), pin("PX1", &[1], &[5], &[(6, true)])], ..map() };
    let text = write_bsdl(&m, None, "X", "t").unwrap();
    let b = Bsdl::parse(&text).unwrap();
    assert_eq!(b.pin("PX0").input, None);
    assert_eq!(b.pin("PX0").output, Some(2));
    assert_eq!(b.cells[1].function, CellFunction::Internal);
    assert!(text.contains("cell 1 is claimed more than once"));
}

#[test]
fn unmeasured_facts_are_refused() {
    let mut m = map();
    m.boundary_length = None;
    assert!(write_bsdl(&m, None, "X", "t").unwrap_err().contains("boundary_length"));
    let mut m = map();
    m.ir_length = Some(5);
    m.ir_capture = Some("00001".into());
    // the reference's IR is 4 bits
    assert!(write_bsdl(&m, Some(&Bsdl::parse(T8).unwrap()), "X", "t").unwrap_err().contains("IR"));
    // an old map, from before measure recorded the chain's facts, still reads
    let old = r#"{"noisy":[388],"safe_image_differs_at":[],"pins":[{"pin":"PX0","input":[1],"output":[2],"control":[[3,false]],"extest":"drove high and low"}]}"#;
    let m: MeasuredMap = serde_json::from_str(old).unwrap();
    assert!(write_bsdl(&m, None, "X", "t").is_err());
}
