//! Fast e200 memory access: the scans for many words packed into DAP_JTAG_Sequence commands of up to 1 KB
//! and run by Dory's script engine on the probe (firmware src/dory_engine.c), so a block costs a few USB
//! round trips, not two per word.
//!
//! Reads use one constant injected image, `e_lwzu r31,4(r30)` with r30 the address less 4, so the probe
//! repeats a single command in a loop and the host sends almost nothing. Each word is a Go scan of the
//! image (192 bits in), the OSR captured at the next IR scan (DEBUG set, ERR clear: the load ran), and a
//! 33-bit read of the CPU scan register for WBBRlow (a read OCMD's Update-DR writes nothing, so the rest
//! of the register needn't be shifted). Writes are `e_ori r31,r31,0` with FFRA (WBBRlow = the data) then
//! `e_stwu r31,4(r30)`, every instruction's OSR captured by the scan after it.
//!
//! A word whose OSR is wrong (late, or an exception) and everything after it in that command are redone
//! with the one-word-at-a-time path in e200.rs, which reports the address of a real bus error.
//!
//! r30 and r31 are the debugger's: saved before and put back when the core runs again, as e200.rs does
//! for r31.

use crate::dap::{Dap, Error, Transport};
use crate::e200::{bits, ctl, osr, rs, vle, Jtag, Once, Scan, BULK_CMD_MAX, OCMD_GO, OCMD_LEN, OCMD_READ};

/// Below this many words the per-word path is as quick
pub const MIN_WORDS: usize = 8;

/// e_lwzu r31,4(r30) and e_stwu r31,4(r30) (mwasmeppc -proc zen -vle, read back from the .o)
pub const E_LWZU_R31_4_R30: u32 = 0x1BFE_0204;
pub const E_STWU_R31_4_R30: u32 = 0x1BFE_0604;

/// The engine's script buffer (firmware SCRIPT_MAX 20480) less room for one more op
const SCRIPT_ROOM: usize = 20_000;

/// One DAP_JTAG_Sequence command being built: (TCKs, TMS, TDI bits LSB first, capture)
#[derive(Default, Clone)]
pub struct Cmd {
    seqs: Vec<(u8, bool, u64, bool)>,
}

impl Cmd {
    fn push(&mut self, tck: u8, tms: bool, tdi: u64, cap: bool) {
        self.seqs.push((tck, tms, tdi, cap));
    }

    pub fn len(&self) -> usize {
        2 + self.seqs.iter().map(|s| 1 + (s.0 as usize).div_ceil(8)).sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        self.seqs.is_empty()
    }

    pub fn count(&self) -> usize {
        self.seqs.len()
    }

    /// The command bytes, as Dap::jtag_sequence encodes them
    pub fn bytes(&self) -> Vec<u8> {
        let mut v = vec![crate::dap::ID_JTAG_SEQUENCE, self.seqs.len() as u8];
        for &(tck, tms, tdi, cap) in &self.seqs {
            v.push((tck % 64) | if tms { 0x40 } else { 0 } | if cap { 0x80 } else { 0 });
            v.extend_from_slice(&tdi.to_le_bytes()[..(tck as usize).div_ceil(8)]);
        }
        v
    }

    /// An IR scan from Run-Test/Idle back to it (10-bit OCMD); `cap` keeps the OSR's low nine bits
    pub fn ir(&mut self, ocmd: u16, cap: bool) {
        self.push(2, true, 0, false); // Select-DR, Select-IR
        self.push(2, false, 0, false); // Capture-IR, Shift-IR
        self.push(9, false, (ocmd & 0x1FF) as u64, cap);
        self.push(2, true, (ocmd >> 9 & 1) as u64, false); // the last bit to Exit1, then Update-IR
        self.push(1, false, 0, false); // Run-Test/Idle
    }

    /// A DR scan of `b` (at least two bits), nothing captured
    pub fn dr(&mut self, b: &[bool]) {
        self.push(1, true, 0, false);
        self.push(2, false, 0, false);
        let body = &b[..b.len() - 1];
        for c in body.chunks(64) {
            let w = c.iter().enumerate().fold(0u64, |w, (k, &x)| if x { w | 1 << k } else { w });
            self.push(c.len() as u8, false, w, false);
        }
        self.push(2, true, b[b.len() - 1] as u64, false);
        self.push(1, false, 0, false);
    }

    /// 33 bits of DR out, the first 32 captured (WBBRlow of the CPU scan register)
    pub fn dr_read32(&mut self) {
        self.push(1, true, 0, false);
        self.push(2, false, 0, false);
        self.push(32, false, 0, true);
        self.push(2, true, 0, false);
        self.push(1, false, 0, false);
    }
}

fn osr_ok(v: u16) -> bool {
    v & osr::FIXED_MASK == osr::FIXED && v & osr::DEBUG != 0 && v & osr::ERR == 0
}

fn status_ok(r: &[u8]) -> Result<&[u8], Error> {
    if r.len() < 2 || r[0] != crate::dap::ID_JTAG_SEQUENCE || r[1] != 0 {
        return Err(Error::Transport(format!("DAP_JTAG_Sequence in a script answered {:02x?}", &r[..r.len().min(8)])));
    }
    Ok(&r[2..])
}

/// How many words fit one command, given the bytes and sequences one word costs
fn per_cmd(word: &Cmd, extra: &Cmd) -> usize {
    let (b, s) = (word.len() - 2, word.count());
    ((BULK_CMD_MAX - 2 - (extra.len() - 2)) / b).min((255 - extra.count()) / s).max(1)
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

fn read_cmd(img: &[bool], k: usize) -> Cmd {
    let mut c = Cmd::default();
    for _ in 0..k {
        c.ir(OCMD_GO | rs::CPUSCR, false);
        c.dr(img);
        c.ir(OCMD_READ | rs::CPUSCR, true);
        c.dr_read32();
    }
    c
}

/// The words from `addr`, as many as the fast path got right before the first bad OSR, and whether it stopped
fn read_run<J: Jtag>(o: &mut Once<J>, addr: u32, n: usize) -> Result<(Vec<u32>, bool), Error> {
    let e = o.need_halt()?;
    o.save_gpr(31)?;
    o.scratch_gpr(30, addr.wrapping_sub(4))?;
    let mut img = o.base_image(&e);
    img.ir = E_LWZU_R31_4_R30;
    let ib = img.to_bits();
    let per = per_cmd(&read_cmd(&ib, 1), &Cmd::default());
    let (full, rem) = (n / per, n % per);
    let mut cmds = vec![];
    if full > 0 {
        cmds.push((read_cmd(&ib, per).bytes(), full as u32));
    }
    if rem > 0 {
        cmds.push((read_cmd(&ib, rem).bytes(), 1));
    }
    let resps = o.j.bulk(&cmds).ok_or_else(|| Error::Transport("the probe lost its engine".into()))??;
    let mut out = Vec::with_capacity(n);
    for r in &resps {
        let d = status_ok(r)?;
        for w in d.chunks(6) {
            if w.len() < 6 || out.len() == n {
                break;
            }
            let s = u16::from_le_bytes([w[0], w[1]]) & 0x1FF;
            if !osr_ok(s) {
                return Ok((out, true));
            }
            out.push(u32::from_le_bytes([w[2], w[3], w[4], w[5]]));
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
            redone += 1;
            if redone > 64 {
                return Err(Error::Transport(format!("fast read from {addr:#010x}: more than 64 words needed redoing")));
            }
        }
    }
    Ok(out)
}

fn write_cmd(e: &crate::e200::Cpuscr, o_img: impl Fn(u32) -> Vec<bool>, stwu: &[bool], words: &[u32], last: bool) -> Cmd {
    let _ = e;
    let mut c = Cmd::default();
    for &w in words {
        c.ir(OCMD_GO | rs::CPUSCR, true);
        c.dr(&o_img(w));
        c.ir(OCMD_GO | rs::CPUSCR, true);
        c.dr(stwu);
    }
    if last {
        c.ir(OCMD_READ | rs::NONE, true);
    }
    c
}

fn write_fast<J: Jtag>(o: &mut Once<J>, addr: u32, words: &[u32]) -> Result<(), Error> {
    if addr & 3 != 0 {
        return Err(Error::Transport(format!("{addr:#010x} isn't word aligned")));
    }
    let e = o.need_halt()?;
    o.save_gpr(31)?;
    o.scratch_gpr(30, addr.wrapping_sub(4))?;
    let base = o.base_image(&e);
    let ori = |w: u32| {
        let mut c = base;
        c.ir = vle::e_ori(31, 31);
        c.wbbr_lo = w;
        c.ctl |= ctl::FFRA;
        c.to_bits()
    };
    let mut st = base;
    st.ir = E_STWU_R31_4_R30;
    let stb = st.to_bits();
    let mut tail = Cmd::default();
    tail.ir(OCMD_READ | rs::NONE, true);
    let per = per_cmd(&write_cmd(&e, ori, &stb, &[0], false), &tail);
    let chunks: Vec<&[u32]> = words.chunks(per).collect();
    let cmds: Vec<(Vec<u8>, u32)> = chunks.iter().enumerate().map(|(i, c)| (write_cmd(&e, ori, &stb, c, i + 1 == chunks.len()).bytes(), 1)).collect();
    let resps = o.j.bulk(&cmds).ok_or_else(|| Error::Transport("the probe lost its engine".into()))??;
    // OSRs in order: before word 0's e_ori, after it, after its e_stwu (= before word 1's e_ori), ...
    let mut osrs = vec![];
    for r in &resps {
        for c in status_ok(r)?.chunks(2) {
            if c.len() == 2 {
                osrs.push(u16::from_le_bytes([c[0], c[1]]) & 0x1FF);
            }
        }
    }
    if osrs.len() != 2 * words.len() + 1 {
        return Err(Error::Transport(format!("fast write: {} OSRs back for {} words", osrs.len(), words.len())));
    }
    if let Some(k) = osrs.iter().skip(1).position(|&s| !osr_ok(s)) {
        // instruction k failed (even: an e_ori, odd: an e_stwu) in word k / 2: redo from that word
        let i = k / 2;
        let a = addr.wrapping_add(4 * i as u32);
        return o.write_words_slow(a, &words[i..]);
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

#[cfg(not(target_family = "wasm"))]
impl Runner<crate::usb::UsbProbe> for crate::usb::DoryIface {
    fn run(&mut self, _t: &mut crate::usb::UsbProbe, script: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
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
    fn commands_fit_the_engine() {
        let o = fast_once();
        let e = crate::e200::Cpuscr::default();
        let ib = o.base_image(&e).to_bits();
        let per = per_cmd(&read_cmd(&ib, 1), &Cmd::default());
        let c = read_cmd(&ib, per);
        assert!(c.len() <= BULK_CMD_MAX && c.count() <= 255, "{} bytes {} seqs", c.len(), c.count());
        assert!(per >= 10, "{per} words a command");
        // a command's bytes are what Dap::jtag_sequence would send for the same sequences
        let mut one = Cmd::default();
        one.ir(0x211, true);
        assert_eq!(one.bytes()[..4], [crate::dap::ID_JTAG_SEQUENCE, 5, 0x42, 0x00]);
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
