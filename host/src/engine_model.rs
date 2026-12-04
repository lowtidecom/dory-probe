//! A model of the probe's script engine (firmware `src/dory_engine.c`), op for op, so the scripts the host builds
//! (engine.rs, live.rs, doctor.rs, flash.rs) can be checked in CI against a fake probe. Firmware and model are
//! two copies of one definition: the firmware's header comment. A change to one is a change to the other; the
//! bench (DORY-NEXT.md) is where the firmware's copy is checked.
//!
//! Time is simulated: each DAP command takes `us_per_dap` microseconds plus one per transfer in it (a read or write
//! on the wire), and DELAY adds its own, so UNTIL and the timestamps are repeatable. Counting the transfers keeps a
//! script's rate near a real probe's: at 1 us a command whatever its size, `profile`'s 200-read rounds ran at 200M
//! samples/s, a second of it took a minute natively, and the fake's access log outgrew wasm32's memory ("capacity
//! overflow" on the page, docs/152 §152.1).

use crate::dap::Transport;
use crate::engine::*;

const RBUF: usize = 1040;
const SLOTS: usize = 8;
const HIST_MAX: usize = 1024;
const DEPTH: usize = 4;

fn rd16(p: &[u8]) -> u16 {
    u16::from_le_bytes([p[0], p[1]])
}
fn rd32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

/// The length of the op at `p`, as the firmware's op_len (0: malformed)
pub fn op_len(p: &[u8]) -> usize {
    if p.is_empty() {
        return 0;
    }
    let n = match p[0] {
        OP_DAP | OP_DAPCHG => {
            if p.len() < 4 {
                return 0;
            }
            4 + rd16(&p[2..]) as usize
        }
        OP_LOOP | OP_DELAY | OP_UNTIL => 5,
        OP_END | OP_LASTART => 1,
        OP_LAMARK => 2,
        OP_WAITDAP => {
            if p.len() < 3 {
                return 0;
            }
            3 + rd16(&p[1..]) as usize + 14
        }
        OP_HIST => 10,
        OP_TRIGARM => 10,
        OP_TRIGWAIT => 6,
        OP_TRIGPIN => 10,
        OP_HISTOUT | OP_EMIT => 2,
        OP_BREAKIF => 11,
        OP_SKIPIF => 13,
        OP_DAPIDX => {
            if p.len() < 10 {
                return 0;
            }
            10 + rd16(&p[2..]) as usize
        }
        OP_DAPR => {
            if p.len() < 12 {
                return 0;
            }
            12 + rd16(&p[2..]) as usize
        }
        OP_BSPROG => {
            if p.len() < 4 {
                return 0;
            }
            4 + rd16(&p[2..]) as usize
        }
        _ => return 0,
    };
    if n <= p.len() {
        n
    } else {
        0
    }
}

/// The firmware's script_ok: every op well formed, slots in range, loops balanced and at most 4 deep
pub fn script_ok(s: &[u8]) -> bool {
    let (mut pc, mut depth) = (0usize, 0i32);
    while pc < s.len() {
        let n = op_len(&s[pc..]);
        if n == 0 {
            return false;
        }
        let op = s[pc];
        let slot_ok = |x: u8| x == NO_EMIT || (x as usize) < SLOTS;
        match op {
            OP_DAP | OP_DAPCHG if !slot_ok(s[pc + 1]) || rd16(&s[pc + 2..]) as usize > RBUF => return false,
            OP_DAPCHG if s[pc + 1] == NO_EMIT => return false,
            OP_WAITDAP if rd16(&s[pc + 1..]) as usize > RBUF => return false,
            OP_DAPIDX | OP_DAPR if !slot_ok(s[pc + 1]) || rd16(&s[pc + 2..]) as usize > RBUF || rd16(&s[pc + 4..]) as usize + 4 > rd16(&s[pc + 2..]) as usize => return false,
            OP_HISTOUT | OP_EMIT | OP_BSPROG | OP_TRIGWAIT if !slot_ok(s[pc + 1]) => return false,
            OP_TRIGARM if rd32(&s[pc + 1..]) == 0 => return false,
            OP_HIST if rd16(&s[pc + 8..]) == 0 || rd16(&s[pc + 8..]) as usize > HIST_MAX => return false,
            OP_LOOP => {
                depth += 1;
                if depth > DEPTH as i32 {
                    return false;
                }
            }
            OP_END => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
        pc += n;
    }
    depth == 0
}

/// The transfers on the wire a DAP command asks for: DAP_Transfer's count, DAP_TransferBlock's
fn transfers(cmd: &[u8]) -> u32 {
    match cmd {
        [0x05, _, n, ..] => *n as u32,
        [0x06, _, lo, hi, ..] => u16::from_le_bytes([*lo, *hi]) as u32,
        _ => 0,
    }
}

pub struct Model<T: Transport> {
    pub t: T,
    pub us_per_dap: u32,
    now: u32,
}

impl<T: Transport> Model<T> {
    pub fn new(t: T) -> Self {
        Model { t, us_per_dap: 1, now: 0 }
    }

    fn dap(&mut self, cmd: &[u8]) -> Vec<u8> {
        self.now += self.us_per_dap + transfers(cmd);
        let mut r = self.t.command(cmd).unwrap_or_default();
        r.truncate(RBUF);
        r
    }

    /// Run a script as the firmware would; the events it would send, the last being Done. `stop_after` stands in
    /// for a STOP from the host: the script ends (reason 1) once that many records went out.
    pub fn run(&mut self, s: &[u8], stop_after: Option<usize>) -> Vec<Event> {
        let mut ev = vec![];
        if !script_ok(s) {
            return vec![Event::Done { reason: 2, iterations: 0, us: 0 }];
        }
        let t0 = self.now;
        let mut r: Vec<u8> = vec![];
        let mut slots: Vec<Option<Vec<u8>>> = vec![None; SLOTS];
        let mut hist = vec![0u32; HIST_MAX];
        let mut hist_n = 0usize;
        let (mut loop_pc, mut loop_left, mut loop_i) = ([0usize; DEPTH], [0u32; DEPTH], [0u32; DEPTH]);
        let (mut sp, mut pc, mut iterations, mut reason) = (0usize, 0usize, 0u32, 0u8);
        let mut armed: Option<u32> = None;
        let word = |r: &[u8], off: usize| if off + 4 <= r.len() { rd32(&r[off..]) } else { 0 };
        let skip_to_end = |from: usize| {
            let (mut depth, mut pc) = (0, from);
            while pc < s.len() {
                let op = s[pc];
                pc += op_len(&s[pc..]);
                if op == OP_LOOP {
                    depth += 1;
                }
                if op == OP_END {
                    if depth == 0 {
                        return pc;
                    }
                    depth -= 1;
                }
            }
            s.len()
        };
        while pc < s.len() {
            if stop_after.is_some_and(|n| ev.len() >= n) {
                reason = 1;
                break;
            }
            let p = &s[pc..];
            let mut next = pc + op_len(p);
            let mut emit = |slot: u8, data: &[u8], now: u32| ev.push(Event::Record { ts_us: now, slot, data: data.to_vec() });
            match p[0] {
                OP_DAP | OP_DAPCHG => {
                    let slot = p[1];
                    r = self.dap(&p[4..4 + rd16(&p[2..]) as usize]);
                    if p[0] == OP_DAP {
                        if slot != NO_EMIT {
                            emit(slot, &r, self.now);
                        }
                    } else if slots[slot as usize].as_deref() != Some(&r[..]) {
                        slots[slot as usize] = Some(r.clone());
                        emit(slot, &r, self.now);
                    }
                }
                OP_LOOP => {
                    loop_pc[sp] = next;
                    loop_left[sp] = rd32(&p[1..]);
                    loop_i[sp] = 0;
                    sp += 1;
                }
                OP_END => {
                    iterations += 1;
                    if loop_left[sp - 1] == 0 || {
                        loop_left[sp - 1] -= 1;
                        loop_left[sp - 1] > 0
                    } {
                        next = loop_pc[sp - 1];
                        loop_i[sp - 1] += 1;
                    } else {
                        sp -= 1;
                    }
                }
                OP_DELAY => self.now += rd32(&p[1..]),
                OP_WAITDAP => {
                    let cl = rd16(&p[1..]) as usize;
                    let q = &p[3 + cl..];
                    let (off, mask, val, tmo) = (rd16(q) as usize, rd32(&q[2..]), rd32(&q[6..]), rd32(&q[10..]));
                    let w0 = self.now;
                    loop {
                        r = self.dap(&p[3..3 + cl]);
                        if word(&r, off) & mask == val {
                            break;
                        }
                        if self.now - w0 > tmo {
                            reason = 3;
                            next = s.len();
                            break;
                        }
                    }
                }
                OP_HIST => {
                    let (base, shift, buckets) = (rd32(&p[3..]), p[7], rd16(&p[8..]) as usize);
                    hist_n = buckets;
                    let mut off = rd16(&p[1..]) as usize;
                    while off + 4 <= r.len() {
                        let b = ((rd32(&r[off..]).wrapping_sub(base)) >> shift).min(buckets as u32 - 1);
                        hist[b as usize] += 1;
                        off += 4;
                    }
                }
                OP_HISTOUT => {
                    let bytes: Vec<u8> = hist[..hist_n].iter().flat_map(|c| c.to_le_bytes()).collect();
                    emit(p[1], &bytes, self.now);
                    hist.iter_mut().for_each(|c| *c = 0);
                }
                OP_BREAKIF => {
                    if word(&r, rd16(&p[1..]) as usize) & rd32(&p[3..]) == rd32(&p[7..]) && sp > 0 {
                        next = skip_to_end(loop_pc[sp - 1]);
                        sp -= 1;
                    }
                }
                OP_UNTIL => {
                    if self.now - t0 > rd32(&p[1..]) && sp > 0 {
                        next = skip_to_end(loop_pc[sp - 1]);
                        sp -= 1;
                    }
                }
                OP_EMIT => emit(p[1], &r, self.now),
                // the logic analyser's (docs/153): the model has no capture, so nothing to start or mark
                OP_LASTART | OP_LAMARK => {}
                OP_SKIPIF => {
                    if word(&r, rd16(&p[1..]) as usize) & rd32(&p[3..]) == rd32(&p[7..]) {
                        let mut k = rd16(&p[11..]);
                        while k > 0 && next < s.len() && s[next] != OP_END {
                            let op = s[next];
                            next += op_len(&s[next..]);
                            if op == OP_LOOP {
                                next = skip_to_end(next);
                            }
                            k -= 1;
                        }
                    }
                }
                OP_DAPIDX | OP_DAPR => {
                    let (cl, at) = (rd16(&p[2..]) as usize, rd16(&p[4..]) as usize);
                    let hdr = if p[0] == OP_DAPIDX { 10 } else { 12 };
                    let mut cmd = p[hdr..hdr + cl].to_vec();
                    let v = if p[0] == OP_DAPIDX {
                        rd32(&cmd[at..]).wrapping_add(rd32(&p[6..]).wrapping_mul(if sp > 0 { loop_i[sp - 1] } else { 0 }))
                    } else {
                        word(&r, rd16(&p[6..]) as usize).wrapping_add(rd32(&p[8..]))
                    };
                    cmd[at..at + 4].copy_from_slice(&v.to_le_bytes());
                    r = self.dap(&cmd);
                    if p[1] != NO_EMIT {
                        emit(p[1], &r, self.now);
                    }
                }
                OP_BSPROG => match bs_program(&mut |c: &[u8]| self.dap(c), &p[4..4 + rd16(&p[2..]) as usize]) {
                    Some(out) => {
                        r = out;
                        if p[1] != NO_EMIT {
                            emit(p[1], &r, self.now);
                        }
                    }
                    None => {
                        reason = 2;
                        next = s.len();
                    }
                },
                // The FI trigger. The model has no pins and no wire, so it cannot time anything: it keeps the
                // count and answers as a probe whose shot fired, except where the count is past the end of a
                // single SWD transfer (46 edges with the turnaround the lock pins at 1), which is the one
                // failure the host reports and so the one worth modelling.
                OP_TRIGARM => armed = Some(rd32(&p[1..])),
                // T2 watches a pin the model has no more than it has a wire, so it answers as a probe whose
                // edge came. A shot that never saw its edge is the real failure here and the model cannot
                // produce it; only hardware can.
                OP_TRIGPIN => armed = Some(1),
                OP_TRIGWAIT => {
                    let state = match armed {
                        None => 3,
                        Some(at) if at > 46 => 2,
                        Some(_) => 0,
                    };
                    let mut rec = vec![state];
                    rec.extend(0u32.to_le_bytes()); // waited_us
                    rec.extend(0u32.to_le_bytes()); // measured_cyc: nothing here counts cycles
                    if p[1] != NO_EMIT {
                        emit(p[1], &rec, self.now);
                    }
                    armed = None;
                }
                _ => {
                    reason = 2;
                    next = s.len();
                }
            }
            pc = next;
        }
        ev.push(Event::Done { reason, iterations, us: self.now - t0 });
        ev
    }
}

/// The DAP_JTAG_Sequence for one DR scan of `img` from Run-Test/Idle back to it, as the firmware's bs_scan builds it:
/// Select-DR, Capture and Shift, the bits in chunks of up to 64 with TDO kept and the last bit alone with TMS 1,
/// then Update and Idle
pub fn bs_scan_cmd(img: &[bool]) -> Vec<u8> {
    let mut q = vec![0x14, 0, 0x41, 0x00, 0x02, 0x00];
    let (len, mut i) = (img.len(), 0);
    while i < len {
        let mut k = (len - i).min(64);
        let mut last = false;
        if i + k == len {
            if k == 1 {
                last = true;
            } else {
                k -= 1;
            }
        }
        q.push(0x80 | if last { 0x40 } else { 0 } | (k & 63) as u8);
        for b in 0..k.div_ceil(8) {
            let mut v = 0u8;
            for j in 0..8 {
                if b * 8 + j < k && img[i + b * 8 + j] {
                    v |= 1 << j;
                }
            }
            q.push(v);
        }
        i += k;
    }
    q.extend([0x41, 0x00, 0x01, 0x00]);
    let nseq = 4 + {
        let mut c = 0;
        let mut i = 0;
        while i < len {
            let mut k = (len - i).min(64);
            if i + k == len && k > 1 {
                k -= 1;
            }
            c += 1;
            i += k;
        }
        c
    };
    q[1] = nseq as u8;
    q
}

/// The TDO bits of a bs_scan_cmd response
pub fn bs_scan_tdo(resp: &[u8], len: usize) -> Option<Vec<bool>> {
    if resp.len() < 2 || resp[0] != 0x14 || resp[1] != 0 {
        return None;
    }
    let (mut t, mut i, mut out) = (2usize, 0usize, vec![false; len]);
    while i < len {
        let mut k = (len - i).min(64);
        if i + k == len && k > 1 {
            k -= 1;
        }
        for (j, o) in out[i..i + k].iter_mut().enumerate() {
            *o = (*resp.get(t + j / 8)? >> (j % 8)) & 1 != 0;
        }
        t += k.div_ceil(8);
        i += k;
    }
    Some(out)
}

/// A format-1 program run as the firmware's bs_program runs it; [count u16, kept bits packed]
pub fn bs_program(dap: &mut dyn FnMut(&[u8]) -> Vec<u8>, p: &[u8]) -> Option<Vec<u8>> {
    if p.len() < 7 || p[0] != 1 {
        return None;
    }
    let (len, steps) = (rd16(&p[1..]) as usize, rd32(&p[3..]));
    if len == 0 || len > 2048 {
        return None;
    }
    let mut pos = 7;
    let nb = len.div_ceil(8);
    let mut img: Vec<bool> = (0..len).map(|i| p.get(pos + i / 8).is_some_and(|b| (b >> (i % 8)) & 1 != 0)).collect();
    pos += nb;
    let mut kept: Vec<bool> = vec![];
    for _ in 0..steps {
        let h = *p.get(pos)?;
        pos += 1;
        let flips = if h == 0x7F { 126 } else { (h & 0x7F) as usize };
        for _ in 0..flips {
            let b = rd16(p.get(pos..pos + 2)?) as usize;
            pos += 2;
            *img.get_mut(b)? ^= true;
        }
        if h == 0x7F {
            continue;
        }
        let tdo = bs_scan_tdo(&dap(&bs_scan_cmd(&img)), len)?;
        if h & 0x80 != 0 {
            let c = rd16(p.get(pos..pos + 2)?) as usize;
            pos += 2;
            kept.push(*tdo.get(c)?);
        }
    }
    let mut out = (kept.len() as u16).to_le_bytes().to_vec();
    let mut packed = vec![0u8; kept.len().div_ceil(8)];
    for (i, &b) in kept.iter().enumerate() {
        if b {
            packed[i / 8] |= 1 << (i % 8);
        }
    }
    out.extend(packed);
    Some(out)
}
