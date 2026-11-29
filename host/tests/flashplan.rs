//! The read-before-write planner (src/flashplan.rs) on the STM32F4's layout and a small-page one.

use dory_probe::flashplan::{crc32, plan, sector_crcs, stm32f4_bank1, uniform, Action, Current, Outside, PlanError};

const F4: u32 = 0x0800_0000;

fn f4_now() -> Vec<u8> {
    // sectors 0-4 hold an old program, the rest is blank
    let mut b = vec![0xFFu8; 1024 * 1024];
    for (k, x) in b[..128 * 1024].iter_mut().enumerate() {
        *x = (k % 251) as u8;
    }
    b
}

#[test]
fn f4_small_change_costs_one_sector() {
    let now = f4_now();
    let mut img = now[..128 * 1024].to_vec();
    img[20 * 1024] ^= 0x01; // a byte in sector 1 (16 KB at 0x08004000)
    let p = plan(&stm32f4_bank1(), Current::Bytes(&now), F4, &img, 256, Outside::Erased).unwrap();
    let acts: Vec<_> = p.sectors.iter().map(|s| s.action.clone()).collect();
    assert_eq!(acts, vec![Action::Skip, Action::EraseProgram, Action::Skip, Action::Skip, Action::Skip]);
    assert_eq!(p.sectors[1].writes, vec![(0x0800_4000, 16 * 1024)]);
    assert_eq!(p.summary.sectors, 5);
    assert_eq!(p.summary.skipped, 4);
    assert_eq!(p.summary.erased, 1);
    assert_eq!(p.summary.bytes, 128 * 1024);
    assert_eq!(p.summary.bytes_written, 16 * 1024);
    assert_eq!(p.summary.bytes_saved, 112 * 1024);
    assert_eq!(p.summary.bytes_not_erased, 112 * 1024);

    // the same plan from per-sector CRCs only
    let crcs = sector_crcs(&stm32f4_bank1(), &now);
    let q = plan(&stm32f4_bank1(), Current::Crc(&crcs), F4, &img, 256, Outside::Erased).unwrap();
    assert_eq!(q, p);
}

#[test]
fn f4_erase_only_program_only_and_blank_pages() {
    let now = f4_now();
    // sector 0 becomes all 0xFF, sector 5 (blank now, 128 KB at 0x08020000) gets 1 KB at its
    // start and 256 bytes at its end
    let mut img = vec![0xFFu8; 256 * 1024];
    let s5 = 128 * 1024;
    for x in &mut img[s5..s5 + 1024] {
        *x = 0x11;
    }
    let last = img.len() - 256;
    img[last] = 0x22;
    // sectors 1-4 keep what they hold
    img[16 * 1024..128 * 1024].copy_from_slice(&now[16 * 1024..128 * 1024]);
    let p = plan(&stm32f4_bank1(), Current::Bytes(&now), F4, &img, 256, Outside::Erased).unwrap();
    assert_eq!(p.sectors.len(), 6);
    assert_eq!(p.sectors[0].action, Action::EraseOnly);
    assert!(p.sectors[0].writes.is_empty());
    assert_eq!(p.sectors[5].action, Action::ProgramOnly, "blank now: no erase");
    assert_eq!(p.sectors[5].writes, vec![(0x0802_0000, 1024), (0x0803_FF00, 256)]);
    assert_eq!(p.sectors[5].blank_pages, 512 - 5);
    assert_eq!(p.summary.bytes_written, 1280);
    assert_eq!(p.summary.erased, 1);
    assert_eq!(p.summary.programmed, 1);
}

#[test]
fn image_ending_mid_sector_pads_or_keeps() {
    // 1 KB sectors, 64-byte pages: a small-page part
    let l = uniform(0x1000, 1024, 4);
    let mut now = vec![0xAAu8; 4096];
    now[1024..].fill(0xFF);
    // 100 bytes at the start of sector 0, the same as now
    let img = vec![0xAAu8; 100];
    // erased outside: the rest of sector 0 becomes 0xFF, so it changes and is rewritten
    let p = plan(&l, Current::Bytes(&now), 0x1000, &img, 64, Outside::Erased).unwrap();
    assert_eq!(p.sectors.len(), 1);
    assert_eq!(p.sectors[0].action, Action::EraseProgram);
    assert_eq!(p.sectors[0].writes, vec![(0x1000, 128)], "two pages hold the 100 bytes");
    assert_eq!(p.sectors[0].blank_pages, 14);
    // kept outside: sector 0 is unchanged and skipped
    let p = plan(&l, Current::Bytes(&now), 0x1000, &img, 64, Outside::Keep).unwrap();
    assert_eq!(p.sectors[0].action, Action::Skip);
    assert_eq!(p.summary.bytes_written, 0);
    // keeping needs the bytes
    let crcs = sector_crcs(&l, &now);
    assert!(matches!(plan(&l, Current::Crc(&crcs), 0x1000, &img, 64, Outside::Keep), Err(PlanError::Current(_))));
}

#[test]
fn image_across_sectors_and_offsets() {
    let l = uniform(0, 256, 8);
    let now = vec![0xFFu8; 2048];
    // 400 bytes from 200: the end of sector 0, all of sector 1, the start of sector 2
    let img: Vec<u8> = (0..400).map(|k| k as u8).collect();
    let p = plan(&l, Current::Bytes(&now), 200, &img, 16, Outside::Erased).unwrap();
    assert_eq!(p.sectors.iter().map(|s| s.sector.addr).collect::<Vec<_>>(), vec![0, 256, 512]);
    assert!(p.sectors.iter().all(|s| s.action == Action::ProgramOnly));
    assert_eq!(p.sectors[0].writes, vec![(192, 64)]);
    assert_eq!(p.sectors[1].writes, vec![(256, 256)]);
    assert_eq!(p.sectors[2].writes, vec![(512, 96)]);
    assert_eq!(p.summary.bytes_written, 64 + 256 + 96);
    assert_eq!(p.summary.bytes_saved, 3 * 256 - 416);
}

#[test]
fn planner_errors() {
    let l = uniform(0x100, 256, 2);
    let now = vec![0xFF; 512];
    assert!(matches!(plan(&l, Current::Bytes(&now), 0x80, &[0; 4], 64, Outside::Erased), Err(PlanError::OutsideLayout { addr: 0x80 })));
    assert!(matches!(plan(&l, Current::Bytes(&now), 0x2FE, &[0; 4], 64, Outside::Erased), Err(PlanError::OutsideLayout { .. })));
    assert!(matches!(plan(&l, Current::Bytes(&now[..10]), 0x100, &[0; 4], 64, Outside::Erased), Err(PlanError::Current(_))));
    assert!(matches!(plan(&l, Current::Crc(&[0]), 0x100, &[0; 4], 64, Outside::Erased), Err(PlanError::Current(_))));
    assert!(matches!(plan(&l, Current::Bytes(&now), 0x100, &[0; 4], 100, Outside::Erased), Err(PlanError::Layout(_))));
    let gap = vec![dory_probe::flashplan::Sector { addr: 0, size: 256 }, dory_probe::flashplan::Sector { addr: 512, size: 256 }];
    assert!(matches!(plan(&gap, Current::Crc(&[0, 0]), 0, &[0; 4], 64, Outside::Erased), Err(PlanError::Layout(_))));
}

#[test]
fn crc_of_blank_sector_is_recognised() {
    let l = uniform(0, 1024, 2);
    let crcs = vec![crc32(&[0xFF; 1024]), 0x1234_5678];
    let img = vec![0u8; 2048];
    let p = plan(&l, Current::Crc(&crcs), 0, &img, 256, Outside::Erased).unwrap();
    assert_eq!(p.sectors[0].action, Action::ProgramOnly);
    assert_eq!(p.sectors[1].action, Action::EraseProgram);
}
