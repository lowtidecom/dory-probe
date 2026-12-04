//! The host's engine scripts (engine.rs, live.rs) run on the engine model (engine_model.rs, the firmware's
//! semantics op for op) against fake memory (fake_mem.rs). Each test checks a result that a broken script or a
//! broken op would change.

use dory_probe::engine::{self, block_words, transfer_words, Event, Script, NO_EMIT};
use dory_probe::engine_model::{script_ok, Model};
use dory_probe::fake_mem::FakeMem;

fn records(ev: &[Event]) -> Vec<(u8, Vec<u8>)> {
    ev.iter().filter_map(|e| if let Event::Record { slot, data, .. } = e { Some((*slot, data.clone())) } else { None }).collect()
}

fn done(ev: &[Event]) -> (u8, u32) {
    match ev.last() {
        Some(Event::Done { reason, iterations, .. }) => (*reason, *iterations),
        e => panic!("no Done: {e:?}"),
    }
}

/// memory where each word holds its own address, xor a constant
fn mem_pattern(from: u32, words: u32) -> FakeMem {
    let mut m = FakeMem::default();
    for i in 0..words {
        let a = from + 4 * i;
        m.mem.insert(a, a ^ 0x5A5A_0000);
    }
    m
}

#[test]
fn a_read_script_returns_exactly_the_memory() {
    for (addr, words) in [(0x2000_0000u32, 1u32), (0x2000_03F8, 8), (0x0800_0004, 3000), (0x0800_0000, 65536)] {
        let mut m = Model::new(mem_pattern(addr, words));
        let mut s = Script::new();
        engine::read_script(&mut s, 0, addr, words, false);
        let ev = m.run(&s.0, None);
        assert_eq!(done(&ev).0, 0);
        let got: Vec<u32> = records(&ev).iter().flat_map(|(_, d)| block_words(d).unwrap()).collect();
        let want: Vec<u32> = (0..words).map(|i| (addr + 4 * i) ^ 0x5A5A_0000).collect();
        assert_eq!(got, want, "read of {words} words at {addr:#x}");
    }
}

/// The control: the same read with the TAR not stepped (DAPIDX's step 0) reads the first kilobyte again
#[test]
fn a_read_with_a_broken_step_is_caught() {
    let (addr, words) = (0x0800_0000u32, 1024u32);
    let mut s = Script::new();
    engine::read_script(&mut s, 0, addr, words, false);
    // DAPIDX's inc field: op, slot, len u16, at u16, then inc u32
    let i = s.0.iter().position(|&b| b == engine::OP_DAPIDX).unwrap();
    s.0[i + 6..i + 10].copy_from_slice(&0u32.to_le_bytes());
    let mut m = Model::new(mem_pattern(addr, words));
    let got: Vec<u32> = records(&m.run(&s.0, None)).iter().flat_map(|(_, d)| block_words(d).unwrap()).collect();
    let want: Vec<u32> = (0..words).map(|i| (addr + 4 * i) ^ 0x5A5A_0000).collect();
    assert_ne!(got, want);
}

#[test]
fn watch_sends_only_changes() {
    // the counter goes up every 3rd read of it
    let mut mem = FakeMem::with(&[(0x2000_0010, 0), (0x2000_0014, 7)]);
    let mut reads = 0u32;
    mem.on_read = Some(Box::new(move |a, m| {
        if a == 0x2000_0010 {
            reads += 1;
            if reads.is_multiple_of(3) {
                *m.get_mut(&a).unwrap() += 1;
            }
        }
    }));
    let mut m = Model::new(mem);
    let s = dory_probe::live::watch_script(&[0x2000_0010, 0x2000_0014], 10, 0.0003); // 300 us at 10 us each
    let ev = m.run(&s.0, None);
    let vals: Vec<Vec<u32>> = records(&ev).iter().map(|(_, d)| transfer_words(d).unwrap()).collect();
    assert!(vals.len() >= 5, "{vals:?}");
    // each record differs from the one before, and the second word never changed
    for w in vals.windows(2) {
        assert_ne!(w[0], w[1]);
    }
    assert!(vals.iter().all(|v| v[1] == 7));
    // UNTIL ended it, not the loop count (0 = forever)
    assert_eq!(done(&ev).0, 0);
}

#[test]
fn dapr_follows_a_pointer_just_read() {
    // the stacked frame of a fault: SP read from DCRDR (here a word in memory), then 8 words at SP
    let sp = 0x2000_FFD8u32;
    let mut mem = FakeMem::with(&[(0x2000_0100, sp)]);
    for k in 0..8 {
        mem.mem.insert(sp + 4 * k, 0x1111_0000 + k);
    }
    let mut s = Script::new();
    s.dap(NO_EMIT, &engine::transfer(&[
        dory_probe::dap::Access::DpWrite(dory_probe::adi::DP_SELECT, 0),
        dory_probe::dap::Access::ApWrite(0x0, engine::CSW_WORD),
        dory_probe::dap::Access::ApWrite(0x4, 0x2000_0100),
        dory_probe::dap::Access::ApRead(0xC),
    ]));
    let mut frame = vec![
        dory_probe::dap::Access::DpWrite(dory_probe::adi::DP_SELECT, 0),
        dory_probe::dap::Access::ApWrite(0x0, engine::CSW_WORD_INC),
        dory_probe::dap::Access::ApWrite(0x4, 0),
    ];
    frame.extend((0..8).map(|_| dory_probe::dap::Access::ApRead(0xC)));
    s.dap_ptr(1, &engine::transfer(&frame), 14, 3, 0);
    let mut m = Model::new(mem);
    let recs = records(&m.run(&s.0, None));
    assert_eq!(transfer_words(&recs[0].1).unwrap(), (0..8).map(|k| 0x1111_0000 + k).collect::<Vec<_>>());
}

#[test]
fn the_profile_histogram_counts_every_sample() {
    // PCSR returns 0x100 three times for every once 0x200
    let mut mem = FakeMem::with(&[(0xE000_101C, 0x100)]);
    let mut n = 0u32;
    mem.on_read = Some(Box::new(move |a, m| {
        if a == 0xE000_101C {
            n += 1;
            m.insert(a, if n.is_multiple_of(4) { 0x200 } else { 0x100 });
        }
    }));
    let mut m = Model::new(mem);
    let s = dory_probe::live::profile_script(10, 40, 0, 4, 64);
    let recs = records(&m.run(&s.0, None));
    let hist: Vec<u32> = recs.last().unwrap().1.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    assert_eq!(hist.iter().sum::<u32>(), 400);
    assert_eq!((hist[0x10], hist[0x20]), (300, 100));
}

#[test]
fn breakif_leaves_the_loop_and_skipif_skips() {
    let mut mem = FakeMem::with(&[(0x2000_0000, 0)]);
    let mut n = 0u32;
    mem.on_read = Some(Box::new(move |a, m| {
        n += 1;
        m.insert(a, n);
    }));
    let read = engine::transfer(&[
        dory_probe::dap::Access::DpWrite(dory_probe::adi::DP_SELECT, 0),
        dory_probe::dap::Access::ApWrite(0x0, engine::CSW_WORD),
        dory_probe::dap::Access::ApWrite(0x4, 0x2000_0000),
        dory_probe::dap::Access::ApRead(0xC),
    ]);
    // loop forever: read; emit only odd values (skip the EMIT when bit 0 is 0); stop at 9
    let mut s = Script::new();
    s.repeat(0);
    s.dap(NO_EMIT, &read);
    s.skip_if(3, 1, 0, 1);
    s.emit(0);
    s.break_if(3, 0xFFFF_FFFF, 9);
    s.end();
    let mut m = Model::new(mem);
    let ev = m.run(&s.0, None);
    let vals: Vec<u32> = records(&ev).iter().map(|(_, d)| transfer_words(d).unwrap()[0]).collect();
    assert_eq!(vals, [1, 3, 5, 7, 9]);
}

#[test]
fn malformed_scripts_are_refused_as_the_firmware_refuses_them() {
    let mut ok = Script::new();
    ok.repeat(2).delay_us(1).end();
    assert!(script_ok(&ok.0));
    let mut open = Script::new();
    open.repeat(2).delay_us(1);
    assert!(!script_ok(&open.0), "a LOOP with no END");
    let mut deep = Script::new();
    for _ in 0..5 {
        deep.repeat(1);
    }
    for _ in 0..5 {
        deep.end();
    }
    assert!(!script_ok(&deep.0), "5 deep");
    let mut bad_slot = Script::new();
    bad_slot.dap(8, &[0x00, 0x01]);
    assert!(!script_ok(&bad_slot.0), "slot 8 of 8");
    let mut chg_none = Script::new();
    chg_none.dap_changed(NO_EMIT, &[0x00, 0x01]);
    assert!(!script_ok(&chg_none.0), "DAPCHG needs a slot to compare against");
    assert!(!script_ok(&[0x7F]), "an unknown op");
}

/// The command trigger's two ops (DORY-NEXT.md Q4-Q6): the arm carries the edge counts the firmware reads, and
/// the wait emits a state. The model has no wire, so what this pins down is the script shape and the one answer
/// that matters - a count past the end of a transfer never asserts, and the host must not call that a shot.
#[test]
fn the_trigger_arms_waits_and_says_which_shots_landed() {
    let mut s = Script::new();
    s.trig_arm(10, 46, false, false);
    s.dap(0, &engine::transfer(&[dory_probe::dap::Access::DpRead(0)]));
    s.trig_wait(1, 1_000_000);
    assert!(script_ok(&s.0));
    // TRIGARM, at u32, until u32, flags: the layout the firmware's op_len and its case read
    assert_eq!(&s.0[..10], &[engine::OP_TRIGARM, 10, 0, 0, 0, 46, 0, 0, 0, 0]);
    assert_eq!(s.0[s.0.len() - 6..], [engine::OP_TRIGWAIT, 1, 0x40, 0x42, 0x0F, 0x00]);

    let mut m = Model::new(FakeMem::default());
    let ev = m.run(&s.0, None);
    let (state, _, _) = engine::trig_record(&records(&ev).iter().find(|(slot, _)| *slot == 1).unwrap().1).unwrap();
    assert_eq!(state, 0, "edge 10 is the ACK of a transfer that has 46 of them");
    assert_eq!(done(&ev).0, 0);

    // the same script with the assert past the end of the transaction
    let mut s = Script::new();
    s.trig_arm(200, 0, true, false);
    s.dap(NO_EMIT, &engine::transfer(&[dory_probe::dap::Access::DpRead(0)]));
    s.trig_wait(1, 1_000);
    let mut m = Model::new(FakeMem::default());
    let ev = m.run(&s.0, None);
    let (state, _, _) = engine::trig_record(&records(&ev)[0].1).unwrap();
    assert_eq!(state, 2, "never asserted");

    // edge 0 is not a shot, and the firmware refuses the script rather than arming a machine that cannot fire
    let mut s = Script::new();
    s.trig_arm(0, 1, false, false);
    assert!(!script_ok(&s.0));
}

/// T2's op (DORY-NEXT.md, the trigger on a watched line): the arm carries the two cycle counts and the three
/// polarity bits, and a wrong bit here is a shot on the wrong edge of the wrong line, which nothing downstream
/// would notice. The wait is the same op the command trigger uses, now with the measured interval on the end.
#[test]
fn the_pin_trigger_arms_on_an_edge_the_target_raises() {
    let mut s = Script::new();
    s.trig_pin(225, 150, false, false, false);
    s.trig_wait(1, 2_000_000);
    assert!(script_ok(&s.0));
    // TRIGPIN, delay u32, width u32, flags: the layout the firmware's op_len and its case read
    assert_eq!(&s.0[..10], &[engine::OP_TRIGPIN, 225, 0, 0, 0, 150, 0, 0, 0, 0]);

    // bit 0 active low, bit 1 the falling edge, bit 2 measure
    let f = |falling, low, measure| {
        let mut s = Script::new();
        s.trig_pin(1, 1, falling, low, measure);
        s.0[9]
    };
    assert_eq!(f(false, true, false), 1);
    assert_eq!(f(true, false, false), 2);
    assert_eq!(f(false, false, true), 4);
    assert_eq!(f(true, true, true), 7);

    let mut m = Model::new(FakeMem::default());
    let ev = m.run(&s.0, None);
    let (state, _, measured) = engine::trig_record(&records(&ev)[0].1).unwrap();
    assert_eq!(state, 0, "the model has no pins, so it answers as a probe whose edge came");
    assert_eq!(measured, 0, "and it counts no cycles: only hardware fills this in");
    assert_eq!(done(&ev).0, 0);

    // a wait with no arm in front of it: not armed, which the host must not read as a shot
    let mut s = Script::new();
    s.trig_wait(1, 1_000);
    let mut m = Model::new(FakeMem::default());
    let ev = m.run(&s.0, None);
    assert_eq!(engine::trig_record(&records(&ev)[0].1).unwrap().0, 3);
}
