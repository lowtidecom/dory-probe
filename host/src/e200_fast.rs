//! Fast e200 memory access: the scans for many words packed into DAP_JTAG_Sequence commands of up to 1 KB
//! and run by Dory's script engine on the probe (firmware src/dory_engine.c), so a block costs a few USB
//! round trips, not two per word.
//!
//! The scans are built as one stream of TCKs and cut into sequences wherever TMS changes, with no visit to
//! Run-Test/Idle between scans (Update-xR goes straight to Select-DR-Scan), because on the probe each
//! sequence cost about 7.7 us whatever its length (bench, 2026-11-29: 17 KB/s at 4 MHz with 22 sequences a
//! word). The stream can be cut into commands at any sequence: the TAP waits in Update-xR between them.
//!
//! The one exception: after each scan that starts an instruction (a Go), the TAP spends [`EXEC_TCKS`] in
//! Run-Test/Idle before the next IR scan captures the OSR. With the probe's per-sequence cost gone (firmware
//! batch, 2026-11-30) the TAP went from the Go's Update-DR straight to Select-DR-Scan, and at 3.75 MHz that
//! sometimes failed (G6788; the core was on its 8 MHz crystal, not the FIRC as first written). The sweep that
//! settled the count is at [`EXEC_TCKS`].
//!
//! Reads use one constant injected image, `e_lwzu r31,4(r30)` with r30 the address less 4, so the probe
//! repeats a single command in a loop and the host sends almost nothing. Each word is a Go scan of the
//! image (192 bits in), the OSR captured at the next IR scan (DEBUG set, ERR clear: the load ran), and a
//! 33-bit read of the CPU scan register for WBBRlow (a read OCMD's Update-DR writes nothing, so the rest
//! of the register needn't be shifted).
//!
//! Writes load up to 29 words into r3-r31 (`e_ori rN,rN,0` with FFRA: WBBRlow is the data), the address
//! into r2 the same way, then store them all with one `e_stmw`: 31 instructions for 29 words. Every
//! instruction's OSR is captured by the IR scan after it.
//!
//! A word whose OSR is wrong (late, or an exception) is redone with the one-word-at-a-time path in e200.rs,
//! which reports the address of a real bus error.
//!
//! The GPRs used are the debugger's: saved before and put back when the core runs again, as e200.rs does
//! for r31.

use crate::dap::{Dap, Error, Transport};
use crate::e200::{bits, ctl, osr, rs, vle, Jtag, Once, Scan, BULK_CMD_MAX, OCMD_GO, OCMD_LEN, OCMD_READ};

/// Below this many words the per-word path is as quick
pub const MIN_WORDS: usize = 8;

/// e_lwzu r31,4(r30), e_stwu r31,4(r30) and e_stmw r3,0(r2) (mwasmeppc -proc zen -vle, read back from the .o)
pub const E_LWZU_R31_4_R30: u32 = 0x1BFE_0204;
pub const E_STWU_R31_4_R30: u32 = 0x1BFE_0604;
pub const E_STMW_R3_0_R2: u32 = 0x1862_0900;

pub fn e_stmw_r2(rs: u32) -> u32 {
    0x1802_0900 | (rs & 31) << 21
}

/// The engine's script buffer (firmware SCRIPT_MAX 20480) less room for one more op
pub const SCRIPT_ROOM: usize = 20_000;

/// One DAP_JTAG_Sequence entry; `want` marks the TCKs whose TDO the caller asked for
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seq {
    pub tck: u8,
    pub tms: bool,
    pub tdi: u64,
    pub want: u64,
}

impl Seq {
    fn bytes(&self) -> usize {
        1 + (self.tck as usize).div_ceil(8)
    }
}

/// TCKs as (TMS, TDI, wanted)
/// Run-Test/Idle TCKs after the Update-DR of a Go, before the IR scan that captures the OSR. The OnCE needs
/// the TAP to pass through Run-Test/Idle at least once after a Go: with none (Update-DR straight to
/// Select-DR-Scan) a write-and-read of 1 KB failed 1 time in 10 on the MPC5606BK and left the core
/// checkstopped (G6788's "three TCKs" were that case); with 1 or more, none of about 90 failed, at 4-15 MHz TCK
/// and an 8 MHz or 64 MHz core (session E, 2026-11-30). Not a time: the failure came at 4 MHz, where those
/// three TCKs last longer than at 8. Two, one more than the least that was clean. (It was 2 us, EXEC_NS.)
pub const EXEC_TCKS: usize = 2;

/// [`EXEC_TCKS`], or `DORY_EXEC_TCKS` (0 included) for a measurement only
pub fn exec_tcks() -> usize {
    std::env::var("DORY_EXEC_TCKS").ok().and_then(|v| v.parse().ok()).unwrap_or(EXEC_TCKS)
}

/// The same after an `e_stmw` of 29 words (32 TCK at 8 MHz was the least that worked, 2026-11-29)
pub const STMW_NS: u64 = 4000;

/// Run-Test/Idle TCKs that last at least `ns` at `hz` (the clock asked: the probe runs at or below it, so
/// the wait is at least as long). An unknown clock is taken as 20 MHz.
pub fn dwell_tcks(hz: u32, ns: u64) -> usize {
    let hz = if hz == 0 { 20_000_000 } else { hz as u64 };
    ((ns * hz).div_ceil(1_000_000_000)).max(1) as usize
}

#[derive(Default, Clone)]
pub struct Stream {
    bits: Vec<(bool, bool, bool)>,
}

impl Stream {
    fn bit(&mut self, tms: bool, tdi: bool, want: bool) {
        self.bits.push((tms, tdi, want));
    }

    /// An IR scan (the 10-bit OCMD) from Run-Test/Idle or an Update state, ending in Update-IR; `want` keeps
    /// the OSR's low nine bits
    pub fn ir(&mut self, ocmd: u16, want: bool) {
        self.bit(true, false, false); // Select-DR
        self.bit(true, false, false); // Select-IR
        self.bit(false, false, false); // Capture-IR
        self.bit(false, false, false); // Shift-IR
        for k in 0..9 {
            self.bit(false, ocmd >> k & 1 != 0, want);
        }
        self.bit(true, ocmd >> 9 & 1 != 0, false); // the tenth bit, to Exit1-IR
        self.bit(true, false, false); // Update-IR
    }

    /// An IR scan of `len` bits of `v` (the JTAGC's own, after a hand-back), ending in Update-IR; `want` keeps
    /// every captured bit
    pub fn ir_len(&mut self, v: u32, len: usize, want: bool) {
        self.bit(true, false, false); // Select-DR
        self.bit(true, false, false); // Select-IR
        self.bit(false, false, false); // Capture-IR
        self.bit(false, false, false); // Shift-IR
        for k in 0..len {
            self.bit(k + 1 == len, v >> k & 1 != 0, want);
        }
        self.bit(true, false, false); // Update-IR
    }

    /// The OnCE's hand-back of the TAP to the JTAGC, as [`crate::e200::Jtag::pause_dr`] does it: from an Update
    /// state through Idle, a one-bit DR scan that stops in Pause-DR, then Update and Idle (TDI high throughout)
    pub fn pause_dr(&mut self) {
        for tms in [false, true, false, false, true, false, true, true, false] {
            self.bit(tms, true, false);
        }
    }

    /// A DR scan of `b` (LSB first), ending in Update-DR; the first `want` bits out are kept
    pub fn dr(&mut self, b: &[bool], want: usize) {
        self.bit(true, false, false);
        self.bit(false, false, false);
        self.bit(false, false, false);
        for (k, &x) in b.iter().enumerate() {
            self.bit(k + 1 == b.len(), x, k < want);
        }
        self.bit(true, false, false);
    }

    /// Back to Run-Test/Idle (from an Update state)
    pub fn idle(&mut self) {
        self.bit(false, false, false);
    }

    /// `n` TCKs in Run-Test/Idle
    pub fn dwell(&mut self, n: usize) {
        for _ in 0..n {
            self.idle();
        }
    }

    /// Runs of equal TMS, at most 64 TCKs each
    pub fn seqs(&self) -> Vec<Seq> {
        let mut out: Vec<Seq> = vec![];
        for &(tms, tdi, want) in &self.bits {
            match out.last_mut() {
                Some(s) if s.tms == tms && s.tck < 64 => {
                    if tdi {
                        s.tdi |= 1 << s.tck;
                    }
                    if want {
                        s.want |= 1 << s.tck;
                    }
                    s.tck += 1;
                }
                _ => out.push(Seq { tck: 1, tms, tdi: tdi as u64, want: want as u64 }),
            }
        }
        out
    }
}

/// The command bytes for `seqs` (as Dap::jtag_sequence encodes them; a sequence with a wanted bit is captured)
pub fn cmd_bytes(seqs: &[Seq]) -> Vec<u8> {
    let mut v = vec![crate::dap::ID_JTAG_SEQUENCE, seqs.len() as u8];
    for s in seqs {
        v.push((s.tck % 64) | if s.tms { 0x40 } else { 0 } | if s.want != 0 { 0x80 } else { 0 });
        v.extend_from_slice(&s.tdi.to_le_bytes()[..(s.tck as usize).div_ceil(8)]);
    }
    v
}

/// `seqs` cut into commands that fit the engine (bytes and the 255-entry count)
pub fn commands(seqs: &[Seq]) -> Vec<Vec<Seq>> {
    let mut out = vec![];
    let mut cur: Vec<Seq> = vec![];
    let mut len = 2;
    for s in seqs {
        if len + s.bytes() > BULK_CMD_MAX || cur.len() == 255 {
            out.push(std::mem::take(&mut cur));
            len = 2;
        }
        len += s.bytes();
        cur.push(*s);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The wanted TDO bits of one command's response, in stream order
pub fn wanted(seqs: &[Seq], resp: &[u8]) -> Result<Vec<bool>, Error> {
    if resp.len() < 2 || resp[0] != crate::dap::ID_JTAG_SEQUENCE || resp[1] != 0 {
        return Err(Error::Transport(format!("DAP_JTAG_Sequence in a script answered {:02x?}", &resp[..resp.len().min(8)])));
    }
    let mut at = 2;
    let mut out = vec![];
    for s in seqs.iter().filter(|s| s.want != 0) {
        let n = (s.tck as usize).div_ceil(8);
        let b = resp.get(at..at + n).ok_or_else(|| Error::Transport("a short DAP_JTAG_Sequence response".into()))?;
        for k in 0..s.tck as usize {
            if s.want >> k & 1 != 0 {
                out.push(b[k / 8] >> (k % 8) & 1 != 0);
            }
        }
        at += n;
    }
    Ok(out)
}

fn word(b: &[bool]) -> u32 {
    b.iter().enumerate().fold(0, |w, (k, &x)| if x { w | 1 << k } else { w })
}

fn osr_ok(v: u16) -> bool {
    v & osr::FIXED_MASK == osr::FIXED && v & osr::DEBUG != 0 && v & osr::ERR == 0
}

impl<J: Jtag> Once<J> {
    /// Set a GPR for the debugger's own use, keeping the program's value to put back
    pub(crate) fn scratch_gpr(&mut self, n: u32, v: u32) -> Result<(), Error> {
        self.save_gpr(n)?;
        self.exec(vle::e_ori(n, n), v, true).map(|_| ())
    }
}

/// None when the probe has no engine (the caller goes word by word)
pub fn read_words<J: Jtag>(o: &mut Once<J>, addr: u32, n: usize) -> Option<Result<Vec<u32>, Error>> {
    o.j.bulk(&[])?.ok()?;
    Some(read_fast(o, addr, n))
}

pub fn write_words<J: Jtag>(o: &mut Once<J>, addr: u32, words: &[u32]) -> Option<Result<(), Error>> {
    o.j.bulk(&[])?.ok()?;
    Some(write_fast(o, addr, words))
}

fn read_stream(img: &[bool], k: usize, dwell: usize) -> Stream {
    let mut s = Stream::default();
    for _ in 0..k {
        s.ir(OCMD_GO | rs::CPUSCR, false);
        s.dr(img, 0);
        s.dwell(dwell);
        s.ir(OCMD_READ | rs::CPUSCR, true);
        s.dr(&[false; 33], 32);
    }
    s
}

/// Words a read command carries: as many as still make one command
fn read_per_cmd(img: &[bool], dwell: usize) -> usize {
    let mut k = 1;
    while commands(&read_stream(img, k + 1, dwell).seqs()).len() == 1 {
        k += 1;
    }
    k
}

/// The words from `addr`, as many as the fast path got right before the first bad OSR, and whether it stopped
fn read_run<J: Jtag>(o: &mut Once<J>, addr: u32, n: usize) -> Result<(Vec<u32>, bool), Error> {
    let e = o.need_halt()?;
    o.save_gpr(31)?;
    o.scratch_gpr(30, addr.wrapping_sub(4))?;
    let mut img = o.base_image(&e);
    img.ir = E_LWZU_R31_4_R30;
    let ib = img.to_bits();
    let dwell = exec_tcks();
    let per = read_per_cmd(&ib, dwell);
    let (full, rem) = (n / per, n % per);
    let full_seqs = read_stream(&ib, per, dwell).seqs();
    let rem_seqs = read_stream(&ib, rem, dwell).seqs();
    let mut idle = Stream::default();
    idle.idle();
    let idle_seqs = idle.seqs();
    let mut cmds = vec![];
    if full > 0 {
        cmds.push((cmd_bytes(&full_seqs), full as u32));
    }
    if rem > 0 {
        cmds.push((cmd_bytes(&rem_seqs), 1));
    }
    cmds.push((cmd_bytes(&idle_seqs), 1));
    let resps = o.j.bulk(&cmds).ok_or_else(|| Error::Transport("the probe lost its engine".into()))??;
    let mut out = Vec::with_capacity(n);
    for (i, r) in resps.iter().enumerate() {
        let layout = if i < full { &full_seqs } else if i == full && rem > 0 { &rem_seqs } else { &idle_seqs };
        let b = wanted(layout, r)?;
        for w in b.chunks(41) {
            if w.len() < 41 {
                break;
            }
            if !osr_ok(word(&w[..9]) as u16) {
                return Ok((out, true));
            }
            out.push(word(&w[9..]));
        }
    }
    let short = out.len() < n;
    Ok((out, short))
}

fn read_fast<J: Jtag>(o: &mut Once<J>, addr: u32, n: usize) -> Result<Vec<u32>, Error> {
    if addr & 3 != 0 {
        return Err(Error::Transport(format!("{addr:#010x} isn't word aligned")));
    }
    let mut out = Vec::with_capacity(n);
    let mut redone = 0;
    while out.len() < n {
        let a = addr.wrapping_add(4 * out.len() as u32);
        let (w, stopped) = read_run(o, a, n - out.len())?;
        out.extend(w);
        if stopped && out.len() < n {
            // the word the fast path couldn't vouch for, alone (a real bus error is reported from here)
            let a = addr.wrapping_add(4 * out.len() as u32);
            out.push(o.read_words_slow(a, 1)?[0]);
            o.redone += 1;
            redone += 1;
            if redone > 64 {
                return Err(Error::Transport(format!("fast read from {addr:#010x}: more than 64 words needed redoing")));
            }
        }
    }
    Ok(out)
}

/// Words a write group holds: r3-r31
const GROUP: usize = 29;
/// TCKs in Run-Test/Idle after each e_stmw
const STMW_DWELL: usize = 32;

fn write_fast<J: Jtag>(o: &mut Once<J>, addr: u32, words: &[u32]) -> Result<(), Error> {
    if addr & 3 != 0 {
        return Err(Error::Transport(format!("{addr:#010x} isn't word aligned")));
    }
    let e = o.need_halt()?;
    let used = 32 - GROUP.min(words.len()) as u32;
    for n in [2].into_iter().chain(used..32) {
        o.save_gpr(n)?;
    }
    let base = o.base_image(&e);
    let ori = |n: u32, w: u32| {
        let mut c = base;
        c.ir = vle::e_ori(n, n);
        c.wbbr_lo = w;
        c.ctl |= ctl::FFRA;
        c.to_bits()
    };
    let mut s = Stream::default();
    let mut insns = 0;
    let dwell = exec_tcks();
    for (g, chunk) in words.chunks(GROUP).enumerate() {
        let first = 32 - chunk.len() as u32;
        for (j, &w) in chunk.iter().enumerate() {
            s.ir(OCMD_GO | rs::CPUSCR, true);
            s.dr(&ori(first + j as u32, w), 0);
            s.dwell(dwell);
        }
        s.ir(OCMD_GO | rs::CPUSCR, true);
        s.dr(&ori(2, addr.wrapping_add((4 * GROUP * g) as u32)), 0);
        s.dwell(dwell);
        let mut st = base;
        st.ir = e_stmw_r2(first);
        s.ir(OCMD_GO | rs::CPUSCR, true);
        s.dr(&st.to_bits(), 0);
        // e_stmw is 29 bus writes: at 8 MHz TCK the next OSR came before it finished (bench, 2026-11-29),
        // so the TAP waits in Run-Test/Idle a while
        s.dwell(STMW_DWELL.max(dwell_tcks(o.j.tck_hz(), STMW_NS)));
        insns += chunk.len() + 2;
    }
    s.ir(OCMD_READ | rs::NONE, true);
    s.idle();
    let parts = commands(&s.seqs());
    let cmds: Vec<(Vec<u8>, u32)> = parts.iter().map(|p| (cmd_bytes(p), 1)).collect();
    let resps = o.j.bulk(&cmds).ok_or_else(|| Error::Transport("the probe lost its engine".into()))??;
    let mut all = vec![];
    for (p, r) in parts.iter().zip(&resps) {
        all.extend(wanted(p, r)?);
    }
    // OSRs in order: before the first instruction, then after each one
    let osrs: Vec<u16> = all.chunks(9).map(|c| word(c) as u16).collect();
    if osrs.len() != insns + 1 {
        return Err(Error::Transport(format!("fast write: {} OSRs back for {insns} instructions", osrs.len())));
    }
    if let Some(k) = osrs.iter().skip(1).position(|&s| !osr_ok(s)) {
        // instruction k of the stream failed: redo its whole group word by word (a store fault is reported
        // with its address from there)
        let g = k / (GROUP + 2);
        o.redone += (words.len() - GROUP * g) as u32;
        let a = addr.wrapping_add((4 * GROUP * g) as u32);
        return o.write_words_slow(a, &words[GROUP * g..]);
    }
    Ok(())
}

/// What runs a script on the probe and returns every record's data
pub trait Runner<T: Transport> {
    fn run(&mut self, t: &mut T, script: &[u8]) -> Result<Vec<Vec<u8>>, Error>;
}

/// A probe with an engine: ordinary scans through CMSIS-DAP, bulk ones through scripts
pub struct EngineJtag<T: Transport, R: Runner<T>> {
    pub dap: Dap<T>,
    pub runner: R,
    /// Bulk work refused (callers go word by word): `--slow`, for timing the two against each other
    pub off: bool,
}

impl<T: Transport, R: Runner<T>> Jtag for EngineJtag<T, R> {
    fn scans(&mut self, s: &[Scan]) -> Result<Vec<Vec<bool>>, Error> {
        self.dap.scans(s)
    }
    fn tck_hz(&self) -> u32 {
        self.dap.hz
    }
    fn tlr(&mut self) -> Result<(), Error> {
        Jtag::tlr(&mut self.dap)
    }
    fn pause_dr(&mut self) -> Result<(), Error> {
        self.dap.pause_dr()
    }
    fn set_reset(&mut self, asserted: bool) -> Result<(), Error> {
        Jtag::set_reset(&mut self.dap, asserted)
    }
    fn bulk(&mut self, cmds: &[(Vec<u8>, u32)]) -> Option<Result<Vec<Vec<u8>>, Error>> {
        if self.off {
            return None;
        }
        Some(run_bulk(&mut self.dap.transport, &mut self.runner, cmds))
    }
    fn script(&mut self, s: &[u8]) -> Option<Result<Vec<Vec<u8>>, Error>> {
        if self.off {
            return None;
        }
        Some(self.runner.run(&mut self.dap.transport, s))
    }
}

fn run_bulk<T: Transport, R: Runner<T>>(t: &mut T, r: &mut R, cmds: &[(Vec<u8>, u32)]) -> Result<Vec<Vec<u8>>, Error> {
    let mut out = vec![];
    let mut s = crate::engine::Script::new();
    let mut want = 0usize;
    let mut flush = |s: &mut crate::engine::Script, want: &mut usize, out: &mut Vec<Vec<u8>>| -> Result<(), Error> {
        if s.0.is_empty() {
            return Ok(());
        }
        let recs = r.run(t, &s.0)?;
        if recs.len() != *want {
            return Err(Error::Transport(format!("the engine sent {} records for {} commands", recs.len(), want)));
        }
        out.extend(recs);
        s.0.clear();
        *want = 0;
        Ok(())
    };
    for (cmd, n) in cmds {
        if cmd.len() > BULK_CMD_MAX {
            return Err(Error::Transport(format!("a bulk command of {} bytes", cmd.len())));
        }
        if *n == 0 {
            continue;
        }
        let op = cmd.len() + 4 + if *n > 1 { 6 } else { 0 };
        if s.0.len() + op > SCRIPT_ROOM {
            flush(&mut s, &mut want, &mut out)?;
        }
        if *n > 1 {
            s.repeat(*n);
            s.dap(0, cmd);
            s.end();
        } else {
            s.dap(0, cmd);
        }
        want += *n as usize;
    }
    flush(&mut s, &mut want, &mut out)?;
    Ok(out)
}

/// The engine model (engine_model.rs) as the runner, for the fake probes
pub struct ModelRunner;

struct Borrowed<'a, T>(&'a mut T);

impl<T: Transport> Transport for Borrowed<'_, T> {
    fn command(&mut self, request: &[u8]) -> Result<Vec<u8>, Error> {
        self.0.command(request)
    }
}

impl<T: Transport> Runner<T> for ModelRunner {
    fn run(&mut self, t: &mut T, script: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
        let mut m = crate::engine_model::Model::new(Borrowed(t));
        let mut out = vec![];
        for e in m.run(script, None) {
            match e {
                crate::engine::Event::Record { data, .. } => out.push(data),
                crate::engine::Event::Done { reason: 0, .. } => {}
                crate::engine::Event::Done { reason, .. } => return Err(Error::Transport(format!("the script ended: {}", crate::engine::done_reason(reason)))),
            }
        }
        Ok(out)
    }
}

impl<T: Transport> Runner<T> for Box<dyn crate::link::Link> {
    fn run(&mut self, _t: &mut T, script: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
        crate::doctor::run_collect(self, script)
    }
}

/// The OCMD bits as a scan, for code that wants the plain form
pub fn ocmd_scan(ocmd: u16) -> Scan {
    Scan { ir: true, tdi: bits(ocmd as u128, OCMD_LEN) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_e200::FakeE200;

    pub fn fast_once() -> Once<EngineJtag<FakeE200, ModelRunner>> {
        let mut f = FakeE200::new();
        f.max_request = 1040;
        let mut dap = Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        Once::attach(EngineJtag { dap, runner: ModelRunner, off: false }, true).unwrap()
    }

    #[test]
    fn the_dwell_after_a_go_is_exec_tcks_in_run_test_idle() {
        assert_eq!(dwell_tcks(0, STMW_NS), 80, "an unknown clock is taken as 20 MHz");
        assert_eq!(dwell_tcks(8_000_000, STMW_NS), 32, "the e_stmw dwell the bench needed at 8 MHz");
        assert_eq!(exec_tcks(), EXEC_TCKS);
        // in the read stream: after the image's Update-DR, a Run-Test/Idle run of the dwell before Select-DR
        let ib = Once::attach(fast_once().release().unwrap(), false).unwrap().base_image(&crate::e200::Cpuscr::default()).to_bits();
        for dw in [1usize, EXEC_TCKS, 8] {
            let hz = dw;
            let seqs = read_stream(&ib, 1, dw).seqs();
            let idle: usize = seqs.iter().filter(|q| !q.tms && q.want == 0 && q.tdi == 0).map(|q| q.tck as usize).filter(|&n| n >= dw).count();
            assert!(idle >= 1, "no Run-Test/Idle run of {dw} TCKs at {hz} Hz: {seqs:?}");
        }
    }

    #[test]
    fn commands_fit_the_engine() {
        let o = fast_once();
        let e = crate::e200::Cpuscr::default();
        let ib = o.base_image(&e).to_bits();
        for hz in [1_000_000, 4_000_000, 20_000_000] {
            let dw = exec_tcks();
            let per = read_per_cmd(&ib, dw);
            let seqs = read_stream(&ib, per, dw).seqs();
            let c = cmd_bytes(&seqs);
            assert!(c.len() <= BULK_CMD_MAX && seqs.len() <= 255, "{} bytes {} seqs", c.len(), seqs.len());
            assert!(per >= 16, "{per} words a command at {hz} Hz");
            // twelve or thirteen sequences a word (where the 64-TCK cuts fall): TMS runs merged, Run-Test/Idle only
            // for the dwell after the Go
            let per_word = read_stream(&ib, 2, dw).seqs().len() - read_stream(&ib, 1, dw).seqs().len();
            assert!((12..=13).contains(&per_word), "{per_word} sequences a word at {hz} Hz");
        }
        // an IR scan from Idle: TMS 1,1 then 0 x 11 (Capture, Shift, nine bits) then 1,1
        let mut one = Stream::default();
        one.ir(0x211, true);
        let s = one.seqs();
        assert_eq!(s.iter().map(|q| (q.tck, q.tms)).collect::<Vec<_>>(), vec![(2, true), (11, false), (2, true)]);
        assert_eq!((s[1].tdi, s[1].want), (0x211 << 2 & 0x7FF, 0x1FF << 2));
    }

    #[test]
    fn a_stream_cut_anywhere_still_scans_the_same() {
        // the long write stream split into several commands: the fake TAP sees the same TCKs
        let mut o = fast_once();
        o.halt().unwrap();
        let w: Vec<u32> = (0..100u32).collect();
        o.write_words(0x4000_4000, &w).unwrap();
        assert_eq!(o.read_words_slow(0x4000_4000, 100).unwrap(), w);
    }

    #[test]
    fn fast_read_matches_slow_read() {
        let mut o = fast_once();
        o.halt().unwrap();
        let img: Vec<u8> = (0..4096u32).map(|i| (i * 7 + i / 256) as u8).collect();
        o.j.dap.transport.poke_be(0x0000_4000, &img);
        let fast = o.read_bytes(0x4000, 4096).unwrap();
        assert_eq!(fast, img);
        let slow = o.read_words_slow(0x4FF0, 4).unwrap();
        assert_eq!(slow, o.read_words(0x4FF0, 4).unwrap());
        // the long run went through the engine, a few scripts, not thousands of USB commands
        assert!(o.j.dap.transport.log.len() < 300, "{} DAP commands", o.j.dap.transport.log.len());
        // r30 and r31 come back when the core runs
        o.resume().unwrap();
        assert_eq!(o.j.dap.transport.gpr[31], 0x5A5A_5A5A);
        assert_eq!(o.j.dap.transport.gpr[30], 0);
    }

    #[test]
    fn fast_write_then_read_back() {
        let mut o = fast_once();
        o.halt().unwrap();
        let w: Vec<u32> = (0..1000u32).map(|i| i.wrapping_mul(0x9E37_79B9)).collect();
        o.write_words(0x4000_2000, &w).unwrap();
        assert_eq!(o.read_words(0x4000_2000, 1000).unwrap(), w);
    }

    #[test]
    fn a_fault_in_the_middle_is_redone_and_reported() {
        let mut o = fast_once();
        o.halt().unwrap();
        // 16 words of SRAM initialised, the 17th never written: its ECC faults
        o.write_words(0x4000_3000, &[7; 16]).unwrap();
        let r = o.read_words(0x4000_3000, 20);
        let msg = format!("{r:?}");
        assert!(msg.contains("0x40003040") && msg.contains("exception"), "{msg}");
        // a write to flash (read only to a store) fails at its first word
        let r = o.write_words(0x0000_8000, &[1; 12]);
        assert!(format!("{r:?}").contains("0x00008000"), "{r:?}");
    }
}
