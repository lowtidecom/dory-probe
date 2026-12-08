//! `e200 pins follow PAD` (an MPC5777C): which pads follow one pad as Dory drives it, to find where a wire goes.
//! Boundary scan can't do it on this part (G8469: the cells have no pad capture), so it's the SIU, over Nexus with
//! the core running: the pad driven by GPIO (PCR 0x0300, GPDO toggled), the input buffer (IBE) turned on for every
//! other pad in the part file's list so its GPDI shows the pad, nothing else changed (no PA, OBE or pull), and every
//! PCR and GPDO word written back as read at the end, whatever happened in between (PW30, G8862)

use crate::dap::Error;
use crate::e200::{Jtag, Once};
use crate::e200_nexus::Size;

const SIU: u32 = 0xC3F9_0000;
/// PCR n, 16 bits
pub fn pcr_addr(n: u32) -> u32 {
    SIU + 0x40 + 2 * n
}
/// GPDO n / GPDI n, a byte each, the level in bit 0
pub fn gpdo_addr(n: u32) -> u32 {
    SIU + 0x600 + n
}
pub fn gpdi_addr(n: u32) -> u32 {
    SIU + 0xE00 + n
}
/// The PCR the driven pad gets: GPIO (PA 0), OBE and IBE, no pull
pub const DRIVE_PCR: u16 = 0x0300;
const IBE: u16 = 0x0100;

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Follow {
    pub pad: u32,
    /// the levels driven, in order
    pub levels: Vec<u8>,
    /// each listed pad's PCR as found
    pub pcr: Vec<(u32, u16)>,
    /// pads whose GPDI matched the drive at every level (the driven pad itself included)
    pub follow: Vec<u32>,
    /// pads that read the opposite at every level
    pub inverse: Vec<u32>,
    /// pads that changed but followed neither way (a clock, a floating pad), with what they read
    pub moved: Vec<(u32, Vec<u8>)>,
    /// false if a PCR or GPDO word read back other than as found after the put-back
    pub restored: bool,
}

fn rd<J: Jtag>(o: &mut Once<J>, a: u32) -> Result<u32, Error> {
    Ok(o.nexus_read_words(a & !3, 1, Size::Word)?[0])
}

fn wr<J: Jtag>(o: &mut Once<J>, a: u32, v: u32) -> Result<(), Error> {
    o.nexus_write_words(a & !3, &[v], Size::Word)
}

/// The 16-bit half of word `w` at `a`, and `w` with that half set to `v`
fn half(a: u32, w: u32) -> u16 {
    if a & 2 == 0 { (w >> 16) as u16 } else { w as u16 }
}
fn set_half(a: u32, w: u32, v: u16) -> u32 {
    if a & 2 == 0 { (w & 0xFFFF) | (v as u32) << 16 } else { (w & 0xFFFF_0000) | v as u32 }
}
fn set_byte(a: u32, w: u32, v: u8) -> u32 {
    let sh = 8 * (3 - (a & 3));
    (w & !(0xFF << sh)) | (v as u32) << sh
}

/// Drive `pad` to each of `levels` and read every pad in `pads` at each. Refuses a pad that a peripheral has (PA not
/// 0) or that already drives (OBE), since taking it would fight what the image does with it
pub fn follow<J: Jtag>(o: &mut Once<J>, pad: u32, pads: &[u32], levels: &[u8]) -> Result<Result<Follow, String>, Error> {
    let mut pads: Vec<u32> = pads.iter().copied().filter(|&n| n != pad).collect();
    pads.sort_unstable();
    pads.dedup();
    let mut all = pads.clone();
    all.push(pad);
    // every PCR word as found
    let mut words: std::collections::BTreeMap<u32, u32> = Default::default();
    for &n in &all {
        let a = pcr_addr(n) & !3;
        if let std::collections::btree_map::Entry::Vacant(e) = words.entry(a) {
            e.insert(rd(o, a)?);
        }
    }
    let pcr = |words: &std::collections::BTreeMap<u32, u32>, n: u32| half(pcr_addr(n), words[&(pcr_addr(n) & !3)]);
    let own = pcr(&words, pad);
    if (own >> 10) & 0xF != 0 || own & 0x200 != 0 {
        return Ok(Err(format!(
            "pad {pad} is in use (PCR {own:#06x}: {}); follow drives only a GPIO input pad",
            if own & 0x200 != 0 { "OBE set, the image drives it" } else { "a peripheral function" }
        )));
    }
    let gw = gpdo_addr(pad) & !3;
    let g0 = rd(o, gw)?;
    let mut new = words.clone();
    for &n in &pads {
        let a = pcr_addr(n);
        let w = new[&(a & !3)];
        new.insert(a & !3, set_half(a, w, half(a, w) | IBE));
    }
    let a = pcr_addr(pad);
    let w = new[&(a & !3)];
    new.insert(a & !3, set_half(a, w, DRIVE_PCR));
    let mut out = Follow { pad, levels: levels.to_vec(), pcr: all.iter().map(|&n| (n, pcr(&words, n))).collect(), ..Default::default() };
    let run = |o: &mut Once<J>| -> Result<Vec<Vec<u8>>, Error> {
        wr(o, gw, set_byte(gpdo_addr(pad), g0, 0))?;
        for (&a, &w) in &new {
            if w != words[&a] {
                wr(o, a, w)?;
            }
        }
        let mut seen = vec![];
        for &l in levels {
            wr(o, gw, set_byte(gpdo_addr(pad), g0, l & 1))?;
            let mut gw_cache: std::collections::BTreeMap<u32, u32> = Default::default();
            let mut row = vec![];
            for &n in &all {
                let a = gpdi_addr(n);
                let w = match gw_cache.get(&(a & !3)) {
                    Some(&w) => w,
                    None => {
                        let w = rd(o, a)?;
                        gw_cache.insert(a & !3, w);
                        w
                    }
                };
                row.push(((w >> (8 * (3 - (a & 3)))) & 1) as u8);
            }
            seen.push(row);
        }
        Ok(seen)
    };
    let seen = run(o);
    // put back whatever happened: the driven pad's PCR first, so it stops driving, then the rest, then GPDO
    let pw = pcr_addr(pad) & !3;
    let mut back = wr(o, pw, words[&pw]);
    for (&a, &w) in &words {
        if a != pw && new[&a] != w {
            back = back.and(wr(o, a, w));
        }
    }
    back = back.and(wr(o, gw, g0));
    let mut restored = true;
    for (&a, &w) in &words {
        restored &= rd(o, a)? == w;
    }
    restored &= rd(o, gw)? == g0;
    out.restored = restored;
    let seen = seen?;
    back?;
    for (i, &n) in all.iter().enumerate() {
        let col: Vec<u8> = seen.iter().map(|r| r[i]).collect();
        if col.iter().zip(levels).all(|(c, l)| *c == l & 1) {
            out.follow.push(n);
        } else if col.iter().zip(levels).all(|(c, l)| *c != l & 1) {
            out.inverse.push(n);
        } else if col.iter().any(|&c| c != col[0]) {
            out.moved.push((n, col));
        }
    }
    out.follow.sort_unstable();
    Ok(Ok(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;
    use crate::fake_e200::FakeE200;

    fn z7(wire: Option<(u32, u32)>) -> Once<Dap<FakeE200>> {
        let mut f = FakeE200::new_z7();
        if let Some(w) = wire {
            f.siu_wires.push(w);
        }
        // stock: 192-194 GPIO inputs with the pull-up (PCR 0x0003), 100 a peripheral (PA 1)
        for (n, p) in [(192u32, 0x0003u16), (193, 0x0003), (194, 0x0003), (198, 0x0003), (100, 0x0400)] {
            f.siu.insert(pcr_addr(n), (p >> 8) as u8);
            f.siu.insert(pcr_addr(n) + 1, p as u8);
        }
        let mut d = Dap::new(f);
        d.connect(crate::dap::Port::Jtag).unwrap();
        Once::attach(d, true).unwrap()
    }

    #[test]
    fn a_wired_pad_follows_and_everything_goes_back() {
        let mut o = z7(Some((193, 192)));
        let before: Vec<u32> = [192u32, 193, 194, 198].iter().map(|&n| rd(&mut o, pcr_addr(n)).unwrap()).collect();
        let r = follow(&mut o, 193, &[192, 194, 198, 100], &[1, 0, 1, 0]).unwrap().unwrap();
        assert_eq!(r.follow, vec![192, 193], "{r:?}");
        assert!(r.inverse.is_empty() && r.moved.is_empty(), "{r:?}");
        assert!(r.restored);
        let after: Vec<u32> = [192u32, 193, 194, 198].iter().map(|&n| rd(&mut o, pcr_addr(n)).unwrap()).collect();
        assert_eq!(before, after);
        // control: no wire, only the driven pad follows; 192 sits on its pull-up
        let mut o = z7(None);
        let r = follow(&mut o, 193, &[192, 194, 198], &[1, 0, 1, 0]).unwrap().unwrap();
        assert_eq!(r.follow, vec![193], "{r:?}");
    }

    #[test]
    fn a_pad_the_image_uses_is_refused_and_nothing_written() {
        let mut o = z7(None);
        let w = rd(&mut o, pcr_addr(100)).unwrap();
        let e = follow(&mut o, 100, &[192], &[1, 0]).unwrap().unwrap_err();
        assert!(e.contains("in use"), "{e}");
        assert_eq!(rd(&mut o, pcr_addr(100)).unwrap(), w);
        assert_eq!(rd(&mut o, pcr_addr(192)).unwrap() & 0x0100_0000, 0, "no IBE set on a refusal");
    }
}
