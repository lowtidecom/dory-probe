//! Work done on the probe while the target runs (dulse-design docs/142 §142.5), each one a script for the
//! engine (engine.rs) with a little setup through plain CMSIS-DAP (cortexm.rs):
//!
//! - `watch`: words read at a fixed rate while the core runs, only changes sent back, with timestamps.
//! - `capture`: a DWT write watchpoint halts the core; the engine reads PC, LR, r0-r3 and the watched word,
//!   clears the halt and resumes, all without the host, and sends one record per hit.
//! - `profile`: DWT_PCSR (the sampled PC) read as fast as the wire goes, counted into a histogram on the probe.
//! - `faults`: a vector catch on HardFault; on the halt the engine reads CFSR, HFSR, MMFAR, BFAR and SP, then
//!   follows SP to the stacked frame (r0-r3, r12, lr, pc, xpsr), and sends it.

use crate::adi::DP_SELECT;
use crate::cortexm::*;
use crate::dap::{Access, Dap, Error, Transport};
use crate::engine::{self, transfer, Event, Script, CSW_WORD, CSW_WORD_INC, NO_EMIT};
use crate::link::Link;
use std::time::Duration;

fn rd(addr: u32) -> [Access; 2] {
    [Access::ApWrite(0x4, addr), Access::ApRead(0xC)]
}

fn wr(addr: u32, v: u32) -> [Access; 2] {
    [Access::ApWrite(0x4, addr), Access::ApWrite(0xC, v)]
}

fn head(csw: u32) -> Vec<Access> {
    vec![Access::DpWrite(DP_SELECT, 0), Access::ApWrite(0x0, csw)]
}

/// Start a script and call `on` for each event until it ends (or `on` returns false, which stops it). `timeout` is
/// the longest wait between two frames. A Ctrl-C while [`crate::interrupt`] is armed stops the script too, so the
/// command ends the normal way (and puts back what it set).
pub fn run(d: &mut dyn Link, s: &Script, timeout: Duration, mut on: impl FnMut(&Event) -> bool) -> Result<Event, Error> {
    let f = d.request(&[&[0x01u8][..], &s.0].concat())?;
    if f.get(1) != Some(&0) {
        return Err(Error::Transport(format!("script refused: {f:02x?}")));
    }
    let mut stopping = false;
    let mut last = crate::clock::Instant::now();
    loop {
        if !stopping && crate::interrupt::hit() {
            d.send(&[0x02])?;
            stopping = true;
        }
        // armed: wake up every 20 ms to look for a Ctrl-C or a client's cancel (docs/152 asks for a stop within
        // 100 ms); otherwise one wait as before
        let wait = if crate::interrupt::armed() { timeout.saturating_sub(last.elapsed()).min(Duration::from_millis(20)) } else { timeout };
        let frame = match d.recv(wait) {
            Ok(f) => f,
            Err(Error::Timeout(_)) if crate::interrupt::armed() && last.elapsed() < timeout => continue,
            Err(e) => return Err(e),
        };
        last = crate::clock::Instant::now();
        if let Some(ev) = engine::decode(&frame) {

            if let Event::Done { .. } = ev {
                return Ok(ev);
            }
            if !on(&ev) && !stopping {
                d.send(&[0x02])?;
                stopping = true;
            }
        }
    }
}

/// `addrs` read every `every_us` for `seconds`; only changes come back
pub fn watch_script(addrs: &[u32], every_us: u32, seconds: f64) -> Script {
    let mut acc = head(CSW_WORD);
    for &a in addrs {
        acc.extend(rd(a));
    }
    let mut s = Script::new();
    s.repeat(0);
    s.until_us((seconds * 1e6) as u32);
    s.dap_changed(0, &transfer(&acc));
    if every_us > 0 {
        s.delay_us(every_us);
    }
    s.end();
    s
}

/// What a capture record holds, in order
pub const CAPTURE_REGS: [(u16, &str); 6] = [(REG_PC, "pc"), (REG_LR, "lr"), (0, "r0"), (1, "r1"), (2, "r2"), (3, "r3")];

/// Set DWT comparator 0 as a write watchpoint on `addr` (a debug event: the core halts)
pub fn arm_write_watch<T: Transport>(dap: &mut Dap<T>, addr: u32) -> Result<(), Error> {
    let demcr = read32(dap, DEMCR)?;
    write32(dap, DEMCR, demcr | DEMCR_TRCENA)?;
    write32(dap, dwt_comp(0), addr)?;
    write32(dap, dwt_comp(0) + 4, 0)?; // MASK: the one word
    write32(dap, dwt_comp(0) + 8, 0b0110)?; // FUNCTION: watchpoint on write (Armv7-M C1.8.17)
    write32(dap, DFSR, 0x1F)?;
    Ok(())
}

pub fn disarm_watch<T: Transport>(dap: &mut Dap<T>) -> Result<(), Error> {
    write32(dap, dwt_comp(0) + 8, 0)
}

/// `count` hits of the watchpoint: wait for the halt, read the registers and `addr`, resume
pub fn capture_script(addr: u32, count: u32, timeout_us: u32) -> Script {
    let mut s = Script::new();
    s.repeat(count);
    let mut poll = head(CSW_WORD);
    poll.extend(rd(DHCSR));
    s.wait(&transfer(&poll), 3, S_HALT, S_HALT, timeout_us);
    let mut acc = head(CSW_WORD);
    for (r, _) in CAPTURE_REGS {
        acc.extend(wr(DCRSR, r as u32));
        acc.extend(rd(DCRDR));
    }
    acc.extend(rd(addr));
    s.dap(0, &transfer(&acc));
    let mut go = head(CSW_WORD);
    go.extend(wr(DFSR, 0x1F));
    go.extend(wr(DHCSR, DBGKEY | C_DEBUGEN));
    s.dap(NO_EMIT, &transfer(&go));
    s.end();
    s
}

/// PC samples, `per` a transfer, `rounds` transfers, counted from `base` in buckets of 1 << `shift` bytes
pub fn profile_script(rounds: u32, per: usize, base: u32, shift: u8, buckets: u16) -> Script {
    let mut acc = head(CSW_WORD);
    acc.push(Access::ApWrite(0x4, DWT_PCSR));
    acc.extend((0..per).map(|_| Access::ApRead(0xC)));
    let mut s = Script::new();
    s.repeat(rounds);
    s.dap(NO_EMIT, &transfer(&acc));
    s.hist(3, base, shift, buckets);
    s.end();
    s.hist_out(0);
    s
}

/// The byte of the TAR value in [0x05, 0, n, SELECT w, CSW w, TAR w, ...]: 3 + 5 + 5 + 1
const TAR_AT: u16 = 14;

/// Wait for a HardFault halt (vector catch), then read the fault registers and SP, then the stacked frame
pub fn fault_script(timeout_us: u32) -> Script {
    let mut s = Script::new();
    let mut poll = head(CSW_WORD);
    poll.extend(rd(DHCSR));
    s.wait(&transfer(&poll), 3, S_HALT, S_HALT, timeout_us);
    let mut acc = head(CSW_WORD);
    for a in [CFSR, HFSR, MMFAR, BFAR] {
        acc.extend(rd(a));
    }
    acc.extend(wr(DCRSR, REG_SP as u32));
    acc.extend(rd(DCRDR));
    s.dap(0, &transfer(&acc));
    // SP is the 5th word read: at 3 + 4 * 4
    let mut frame = head(CSW_WORD_INC);
    frame.push(Access::ApWrite(0x4, 0)); // replaced by SP
    frame.extend((0..8).map(|_| Access::ApRead(0xC)));
    s.dap_ptr(1, &transfer(&frame), TAR_AT, 3 + 16, 0);
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_link::{FakeDory, Shared};
    use crate::fake_mem::FakeMem;

    fn dory() -> FakeDory<FakeMem> {
        FakeDory::new(Shared(std::rc::Rc::new(std::cell::RefCell::new(FakeMem::with(&[(0x2000_0000, 1)])))), "FAKE")
    }

    #[test]
    fn a_ctrl_c_stops_the_script() {
        let mut d = dory();
        crate::interrupt::test_hit(true);
        let r = run(&mut d, &watch_script(&[0x2000_0000], 0, 0.01), Duration::from_secs(1), |_| true);
        crate::interrupt::test_hit(false);
        assert!(matches!(r, Ok(Event::Done { .. })), "{r:?}");
        assert!(d.log.iter().any(|p| p == &[0x02]), "no stop sent");
    }

    #[test]
    fn no_ctrl_c_no_stop() {
        let mut d = dory();
        let r = run(&mut d, &watch_script(&[0x2000_0000], 0, 0.01), Duration::from_secs(1), |_| true);
        assert!(matches!(r, Ok(Event::Done { .. })), "{r:?}");
        assert!(!d.log.iter().any(|p| p == &[0x02]));
    }

    #[test]
    fn the_fault_script_patches_the_tar_value() {
        let mut frame = head(CSW_WORD_INC);
        frame.push(Access::ApWrite(0x4, 0x1234_5678));
        let c = transfer(&frame);
        assert_eq!(u32::from_le_bytes([c[TAR_AT as usize], c[TAR_AT as usize + 1], c[TAR_AT as usize + 2], c[TAR_AT as usize + 3]]), 0x1234_5678);
    }
}
