//! Scripts for Dory's on-probe engine (firmware src/dory_engine.c, dulse-design docs/142 §142.2). A script is a
//! list of ops whose basic step is a CMSIS-DAP command run on the probe; the host builds it, sends it once, and
//! gets back records. This file builds scripts and DAP command bytes, and decodes what comes back. The op
//! numbers and layouts are the firmware's (its header comment is the reference).

use crate::dap::{Access, Error};

pub const OP_DAP: u8 = 0x01;
pub const OP_DAPCHG: u8 = 0x02;
pub const OP_LOOP: u8 = 0x03;
pub const OP_END: u8 = 0x04;
pub const OP_DELAY: u8 = 0x05;
pub const OP_WAITDAP: u8 = 0x06;
pub const OP_HIST: u8 = 0x07;
pub const OP_HISTOUT: u8 = 0x08;
pub const OP_BREAKIF: u8 = 0x09;
pub const OP_EMIT: u8 = 0x0A;
pub const OP_SKIPIF: u8 = 0x0B;
pub const OP_DAPIDX: u8 = 0x0C;
pub const OP_DAPR: u8 = 0x0D;
pub const OP_UNTIL: u8 = 0x0E;
pub const OP_BSPROG: u8 = 0x0F;
/// docs/153's logic analyser: a capture armed for it starts sampling; a mark (tag u8) in its side log
pub const OP_LASTART: u8 = 0x10;
pub const OP_LAMARK: u8 = 0x11;
/// The FI trigger's script ops. 0x10-0x11 went to the logic analyser first, so these sit above it.
pub const OP_TRIGARM: u8 = 0x12;
pub const OP_TRIGWAIT: u8 = 0x13;
pub const OP_TRIGPIN: u8 = 0x14;

/// The slot value that means "don't emit"
pub const NO_EMIT: u8 = 0xFF;
/// The engine's response buffer: a DAP_TransferBlock of at most this many words fits
pub const MAX_BLOCK_WORDS: usize = 256;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Script(pub Vec<u8>);

impl Script {
    pub fn new() -> Self {
        Script(vec![])
    }
    fn dap_op(&mut self, op: u8, slot: u8, cmd: &[u8]) -> &mut Self {
        self.0.extend([op, slot]);
        self.0.extend((cmd.len() as u16).to_le_bytes());
        self.0.extend_from_slice(cmd);
        self
    }
    /// Run a DAP command; emit its response as `slot` (or NO_EMIT)
    pub fn dap(&mut self, slot: u8, cmd: &[u8]) -> &mut Self {
        self.dap_op(OP_DAP, slot, cmd)
    }
    /// Run a DAP command; emit its response only when it differs from the slot's last one
    pub fn dap_changed(&mut self, slot: u8, cmd: &[u8]) -> &mut Self {
        self.dap_op(OP_DAPCHG, slot, cmd)
    }
    /// As `dap`, with `inc` times the innermost loop's pass (from 0) added to the u32 at byte `at` of the
    /// command: a TAR that steps round a loop, and starts again when an outer loop comes back round
    pub fn dap_idx(&mut self, slot: u8, cmd: &[u8], at: u16, inc: u32) -> &mut Self {
        self.0.extend([OP_DAPIDX, slot]);
        self.0.extend((cmd.len() as u16).to_le_bytes());
        self.0.extend(at.to_le_bytes());
        self.0.extend(inc.to_le_bytes());
        self.0.extend_from_slice(cmd);
        self
    }
    /// As `dap`, with the u32 at byte `at` of the command replaced by (the last response's word at `roff`) +
    /// `add`: follow a pointer just read
    pub fn dap_ptr(&mut self, slot: u8, cmd: &[u8], at: u16, roff: u16, add: u32) -> &mut Self {
        self.0.extend([OP_DAPR, slot]);
        self.0.extend((cmd.len() as u16).to_le_bytes());
        self.0.extend(at.to_le_bytes());
        self.0.extend(roff.to_le_bytes());
        self.0.extend(add.to_le_bytes());
        self.0.extend_from_slice(cmd);
        self
    }
    /// Leave the innermost loop once `us` have passed since the script started
    pub fn until_us(&mut self, us: u32) -> &mut Self {
        self.0.push(OP_UNTIL);
        self.0.extend(us.to_le_bytes());
        self
    }
    /// A boundary-scan vector program (bscan::spi::Program::encode), run on the probe; the kept TDO bits are
    /// emitted as `slot` ([count u16, bits packed LSB first])
    pub fn bs_program(&mut self, slot: u8, encoded: &[u8]) -> &mut Self {
        self.0.extend([OP_BSPROG, slot]);
        self.0.extend((encoded.len() as u16).to_le_bytes());
        self.0.extend_from_slice(encoded);
        self
    }
    /// `count` 0: until STOP or a BREAKIF
    pub fn repeat(&mut self, count: u32) -> &mut Self {
        self.0.push(OP_LOOP);
        self.0.extend(count.to_le_bytes());
        self
    }
    pub fn end(&mut self) -> &mut Self {
        self.0.push(OP_END);
        self
    }
    pub fn delay_us(&mut self, us: u32) -> &mut Self {
        self.0.push(OP_DELAY);
        self.0.extend(us.to_le_bytes());
        self
    }
    /// Run `cmd` until the response word at `off` masked is `val`; the script ends if `timeout_us` passes
    pub fn wait(&mut self, cmd: &[u8], off: u16, mask: u32, val: u32, timeout_us: u32) -> &mut Self {
        self.0.push(OP_WAITDAP);
        self.0.extend((cmd.len() as u16).to_le_bytes());
        self.0.extend_from_slice(cmd);
        self.0.extend(off.to_le_bytes());
        self.0.extend(mask.to_le_bytes());
        self.0.extend(val.to_le_bytes());
        self.0.extend(timeout_us.to_le_bytes());
        self
    }
    pub fn hist(&mut self, off: u16, base: u32, shift: u8, buckets: u16) -> &mut Self {
        self.0.push(OP_HIST);
        self.0.extend(off.to_le_bytes());
        self.0.extend(base.to_le_bytes());
        self.0.push(shift);
        self.0.extend(buckets.to_le_bytes());
        self
    }
    pub fn hist_out(&mut self, slot: u8) -> &mut Self {
        self.0.extend([OP_HISTOUT, slot]);
        self
    }
    pub fn break_if(&mut self, off: u16, mask: u32, val: u32) -> &mut Self {
        self.0.push(OP_BREAKIF);
        self.0.extend(off.to_le_bytes());
        self.0.extend(mask.to_le_bytes());
        self.0.extend(val.to_le_bytes());
        self
    }
    pub fn emit(&mut self, slot: u8) -> &mut Self {
        self.0.extend([OP_EMIT, slot]);
        self
    }
    /// Arm the FI trigger on the rising edges of SWCLK (or TCK): the pin asserted on edge `at` after the arm,
    /// released on edge `until`, or after `until` clk_sys cycles with `width_mode`. The firmware drains the wire
    /// first, so edge 1 is the first bit of the next DAP op's transaction (DORY-NEXT.md Q4-Q6).
    pub fn trig_arm(&mut self, at: u32, until: u32, width_mode: bool, active_low: bool) -> &mut Self {
        self.0.push(OP_TRIGARM);
        self.0.extend(at.to_le_bytes());
        self.0.extend(until.to_le_bytes());
        self.0.push(active_low as u8 | ((width_mode as u8) << 1));
        self
    }
    /// Arm the FI trigger on an edge of the trigger-in pin (GP15): the pin asserted `delay_cyc` clk_sys cycles
    /// after the watched edge, for `width_cyc` of them. `falling` arms on the line going low instead of high,
    /// and `measure` has the probe count its wait for the edge (TRIGWAIT reads it back). T2 in DORY-NEXT.md.
    pub fn trig_pin(&mut self, delay_cyc: u32, width_cyc: u32, falling: bool, active_low: bool, measure: bool) -> &mut Self {
        self.0.push(OP_TRIGPIN);
        self.0.extend(delay_cyc.to_le_bytes());
        self.0.extend(width_cyc.to_le_bytes());
        self.0.push(active_low as u8 | ((falling as u8) << 1) | ((measure as u8) << 2));
        self
    }
    /// Wait for the armed shot, emit [state u8, waited_us u32, measured_cyc u32] as `slot`, and disarm
    pub fn trig_wait(&mut self, slot: u8, timeout_us: u32) -> &mut Self {
        self.0.extend([OP_TRIGWAIT, slot]);
        self.0.extend(timeout_us.to_le_bytes());
        self
    }
    /// Skip the next `n` ops at this level when the response word at `off` masked is `val`
    pub fn skip_if(&mut self, off: u16, mask: u32, val: u32, n: u16) -> &mut Self {
        self.0.push(OP_SKIPIF);
        self.0.extend(off.to_le_bytes());
        self.0.extend(mask.to_le_bytes());
        self.0.extend(val.to_le_bytes());
        self.0.extend(n.to_le_bytes());
        self
    }
}

/// DAP_Transfer (0x05) on DAP index 0: the request bytes
pub fn transfer(accesses: &[Access]) -> Vec<u8> {
    let mut req = vec![0x05, 0, accesses.len() as u8];
    for a in accesses {
        req.push(a.request_byte());
        if let Access::DpWrite(_, v) | Access::ApWrite(_, v) = a {
            req.extend_from_slice(&v.to_le_bytes());
        }
    }
    req
}

/// DAP_TransferBlock (0x06) reading `count` words from AP register `reg`
pub fn block_read(reg: u8, count: u16) -> Vec<u8> {
    let r = Access::ApRead(reg).request_byte();
    let mut v = vec![0x06, 0];
    v.extend(count.to_le_bytes());
    v.push(r);
    v
}

/// The data words of a DAP_Transfer response ([0x05, count, status, data..]), or the failed status
pub fn transfer_words(resp: &[u8]) -> Result<Vec<u32>, Error> {
    if resp.len() < 3 || resp[0] != 0x05 {
        return Err(Error::Transport(format!("not a DAP_Transfer response: {resp:02x?}")));
    }
    if resp[2] != 1 {
        return Err(Error::Transport(format!("transfer stopped after {} request(s): ack {:#04x}", resp[1], resp[2])));
    }
    Ok(resp[3..].chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

/// The data words of a DAP_TransferBlock response ([0x06, count u16, status, data..])
pub fn block_words(resp: &[u8]) -> Result<Vec<u32>, Error> {
    if resp.len() < 4 || resp[0] != 0x06 {
        return Err(Error::Transport(format!("not a DAP_TransferBlock response: {resp:02x?}")));
    }
    if resp[3] & 0x07 != 1 {
        return Err(Error::Transport(format!("block stopped after {} word(s): ack {:#04x}", u16::from_le_bytes([resp[1], resp[2]]), resp[3])));
    }
    Ok(resp[4..].chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

/// MEM-AP CSW for 32-bit accesses with single auto-increment, privileged data (HPROT)
pub const CSW_WORD_INC: u32 = 0x2300_0012;
pub const CSW_WORD: u32 = 0x2300_0002;

/// A script that reads `words` words from `addr` through AP 0 (bank 0 selected), each piece emitted as slot
/// `slot`: the part before the first 1 KB boundary, then whole kilobytes in a loop (TAR stepped by the engine,
/// so the script stays small whatever the length), then the rest. 1 KB is the MEM-AP's auto-increment span and
/// the engine's block size.
pub fn read_script(script: &mut Script, slot: u8, addr: u32, words: u32, changed_only: bool) {
    script.dap(NO_EMIT, &transfer(&[Access::DpWrite(crate::adi::DP_SELECT, 0), Access::ApWrite(0x0, CSW_WORD_INC)]));
    let block = |script: &mut Script, n: u32| {
        let cmd = block_read(0xC, n as u16);
        if changed_only {
            script.dap_changed(slot, &cmd);
        } else {
            script.dap(slot, &cmd);
        }
    };
    let end = addr + words * 4;
    let mut a = addr;
    // up to the first 1 KB boundary
    let head = ((0x400 - (a & 0x3FF)) & 0x3FF).min(end - a) / 4;
    if head > 0 {
        script.dap(NO_EMIT, &transfer(&[Access::ApWrite(0x4, a)]));
        block(script, head);
        a += head * 4;
    }
    let kbs = (end - a) / 0x400;
    if kbs > 0 {
        script.repeat(kbs);
        // the TAR value is at byte 4 of [0x05, 0, 1, request, value]
        script.dap_idx(NO_EMIT, &transfer(&[Access::ApWrite(0x4, a)]), 4, 0x400);
        block(script, 256);
        script.end();
        a += kbs * 0x400;
    }
    if a < end {
        script.dap(NO_EMIT, &transfer(&[Access::ApWrite(0x4, a)]));
        block(script, (end - a) / 4);
    }
}

/// What the probe sends while a script runs
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Record { ts_us: u32, slot: u8, data: Vec<u8> },
    Done { reason: u8, iterations: u32, us: u32 },
}

pub fn decode(frame: &[u8]) -> Option<Event> {
    match frame.first()? {
        0x10 if frame.len() >= 8 => {
            let n = u16::from_le_bytes([frame[6], frame[7]]) as usize;
            Some(Event::Record { ts_us: u32::from_le_bytes([frame[1], frame[2], frame[3], frame[4]]), slot: frame[5], data: frame[8..(8 + n).min(frame.len())].to_vec() })
        }
        0x11 if frame.len() >= 10 => Some(Event::Done {
            reason: frame[1],
            iterations: u32::from_le_bytes([frame[2], frame[3], frame[4], frame[5]]),
            us: u32::from_le_bytes([frame[6], frame[7], frame[8], frame[9]]),
        }),
        _ => None,
    }
}

/// Where a script's time went on the probe (G8472), from the tail firmware since 2026-12-07 adds to its DONE
/// frame: microseconds inside DAP commands and in framing records for USB (which waits when USB is behind), and
/// how many of each. Firmware before that sends a ten-byte DONE: None.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Split {
    pub us: u32,
    pub dap_us: u32,
    pub emit_us: u32,
    pub daps: u32,
    pub emits: u32,
}

pub fn done_split(frame: &[u8]) -> Option<Split> {
    if frame.first() != Some(&0x11) || frame.len() < 26 {
        return None;
    }
    let w = |at: usize| u32::from_le_bytes([frame[at], frame[at + 1], frame[at + 2], frame[at + 3]]);
    Some(Split { us: w(6), dap_us: w(10), emit_us: w(14), daps: w(18), emits: w(22) })
}

thread_local! {
    static LAST_SPLIT: std::cell::Cell<Option<Split>> = const { std::cell::Cell::new(None) };
}

/// The last script's [`Split`] that [`crate::doctor::run_collect_timed`] saw, taken (None after)
pub fn take_split() -> Option<Split> {
    LAST_SPLIT.with(|c| c.take())
}

pub(crate) fn set_split(s: Option<Split>) {
    LAST_SPLIT.with(|c| c.set(s));
}

/// A TRIGWAIT record: the shot's state, how long the probe waited for it, and TRIGPIN --measure's count of
/// clk_sys cycles from the arm to the watched edge (0 when nothing measured one)
pub fn trig_record(d: &[u8]) -> Option<(u8, u32, u32)> {
    if d.len() < 5 {
        return None;
    }
    let w = |at: usize| u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]);
    Some((d[0], w(1), if d.len() >= 9 { w(5) } else { 0 }))
}

pub fn trig_state_words(s: u8) -> &'static str {
    match s {
        0 => "fired",
        1 => "asserted and not released (the release edge never came)",
        2 => "never asserted: the transaction had fewer edges than the count",
        3 => "not armed",
        _ => "an unknown state",
    }
}

/// The same states, said for a shot waiting on the trigger-in pin rather than on a transaction's edges
pub fn trig_pin_state_words(s: u8) -> &'static str {
    match s {
        0 => "fired",
        1 => "asserted and not released",
        2 => "never asserted: no edge came on GP15",
        3 => "not armed",
        _ => "an unknown state",
    }
}

pub fn done_reason(r: u8) -> &'static str {
    match r {
        0 => "end",
        1 => "stopped",
        2 => "bad op",
        3 => "wait timed out",
        _ => "?",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TRIGWAIT's record grew a measured interval for T2, and old firmware's five bytes still decode
    #[test]
    fn a_trigwait_record_reads_either_length() {
        assert_eq!(trig_record(&[0, 5, 0, 0, 0, 0x90, 1, 0, 0]), Some((0, 5, 400)));
        assert_eq!(trig_record(&[2, 0, 0, 0, 0]), Some((2, 0, 0)));
        assert_eq!(trig_record(&[0, 1, 2]), None);
    }

    /// The DAP commands a script runs, loops unrolled, DAPIDX applied with the innermost loop's pass
    fn dap_cmds(s: &Script) -> Vec<Vec<u8>> {
        fn run(b: &[u8], mut pc: usize, end: usize, pass: u32, out: &mut Vec<Vec<u8>>) -> usize {
            while pc < end {
                match b[pc] {
                    OP_DAP | OP_DAPCHG => {
                        let n = u16::from_le_bytes([b[pc + 2], b[pc + 3]]) as usize;
                        out.push(b[pc + 4..pc + 4 + n].to_vec());
                        pc += 4 + n;
                    }
                    OP_DAPIDX => {
                        let n = u16::from_le_bytes([b[pc + 2], b[pc + 3]]) as usize;
                        let at = u16::from_le_bytes([b[pc + 4], b[pc + 5]]) as usize;
                        let inc = u32::from_le_bytes([b[pc + 6], b[pc + 7], b[pc + 8], b[pc + 9]]);
                        let mut c = b[pc + 10..pc + 10 + n].to_vec();
                        let v = u32::from_le_bytes([c[at], c[at + 1], c[at + 2], c[at + 3]]) + inc * pass;
                        c[at..at + 4].copy_from_slice(&v.to_le_bytes());
                        out.push(c);
                        pc += 10 + n;
                    }
                    OP_LOOP => {
                        let count = u32::from_le_bytes([b[pc + 1], b[pc + 2], b[pc + 3], b[pc + 4]]);
                        let body = pc + 5;
                        let mut after = body;
                        for i in 0..count {
                            after = run(b, body, end, i, out);
                        }
                        pc = after;
                    }
                    OP_END => return pc + 1,
                    op => panic!("op {op:#x} in a read script"),
                }
            }
            pc
        }
        let mut out = vec![];
        run(&s.0, 0, s.0.len(), 0, &mut out);
        out
    }

    fn tar(c: &[u8]) -> u32 {
        u32::from_le_bytes([c[4], c[5], c[6], c[7]])
    }
    fn count(c: &[u8]) -> u32 {
        u16::from_le_bytes([c[2], c[3]]) as u32
    }

    /// Every word from addr to addr + 4*words read once, in order, no block past a 1 KB boundary
    fn check_read(addr: u32, words: u32) {
        let mut s = Script::new();
        read_script(&mut s, 0, addr, words, false);
        let cmds = dap_cmds(&s);
        let mut next = addr;
        let mut tar_now = None;
        for c in &cmds[1..] {
            if c[0] == 0x05 {
                tar_now = Some(tar(c));
            } else {
                let t = tar_now.take().expect("a TAR write before each block");
                assert_eq!(t, next, "the block starts where the last ended");
                assert!(count(c) as usize <= MAX_BLOCK_WORDS);
                assert!((t & 0x3FF) + count(c) * 4 <= 0x400, "block at {t:#x} crosses 1 KB");
                next = t + count(c) * 4;
            }
        }
        assert_eq!(next, addr + words * 4);
    }

    #[test]
    fn reads_cover_every_word_and_stay_inside_1k_blocks() {
        check_read(0x2000_03F8, 8);
        check_read(0x0800_0000, 65536);
        check_read(0x0800_0004, 300);
        check_read(0x2000_0000, 1);
        check_read(0x2000_0100, 64);
    }

    #[test]
    fn a_repeated_read_reads_the_same_addresses_each_pass() {
        let mut once = Script::new();
        read_script(&mut once, 0, 0x0800_0000, 1024, false);
        let mut twice = Script::new();
        twice.repeat(2);
        read_script(&mut twice, 0, 0x0800_0000, 1024, false);
        twice.end();
        let a = dap_cmds(&once);
        let b = dap_cmds(&twice);
        assert_eq!(b.len(), 2 * a.len());
        assert_eq!(&b[..a.len()], &a[..]);
        assert_eq!(&b[a.len()..], &a[..]);
    }

    #[test]
    fn a_long_read_is_a_small_script() {
        let mut s = Script::new();
        read_script(&mut s, 0, 0x0800_0000, 262144 / 4, false);
        assert!(s.0.len() < 100, "{} bytes", s.0.len());
    }

    #[test]
    fn events_decode() {
        let f = [0x10, 1, 0, 0, 0, 3, 2, 0, 0xAA, 0xBB];
        assert_eq!(decode(&f), Some(Event::Record { ts_us: 1, slot: 3, data: vec![0xAA, 0xBB] }));
        let d = [0x11, 1, 5, 0, 0, 0, 9, 0, 0, 0];
        assert_eq!(decode(&d), Some(Event::Done { reason: 1, iterations: 5, us: 9 }));
        assert_eq!(done_split(&d), None, "a ten-byte DONE has no split");
        let mut e = d.to_vec();
        for v in [100u32, 40, 3, 2] {
            e.extend(v.to_le_bytes());
        }
        assert_eq!(decode(&e), Some(Event::Done { reason: 1, iterations: 5, us: 9 }), "older hosts read the first ten bytes the same");
        assert_eq!(done_split(&e), Some(Split { us: 9, dap_us: 100, emit_us: 40, daps: 3, emits: 2 }));
    }
}
