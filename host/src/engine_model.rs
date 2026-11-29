//! A model of the probe's script engine (firmware `src/dory_engine.c`), op for op, so the scripts the host builds
//! (engine.rs, live.rs, doctor.rs, flash_f4.rs) can be checked in CI against a fake probe. Firmware and model are
//! two copies of one definition: the firmware's header comment. A change to one is a change to the other; the
//! bench (DORY-NEXT.md) is where the firmware's copy is checked.
//!
//! Time is simulated: each DAP command takes `us_per_dap` microseconds and DELAY adds its own, so UNTIL and the
//! timestamps are repeatable.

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
        OP_END => 1,
        OP_WAITDAP => {
            if p.len() < 3 {
                return 0;
            }
            3 + rd16(&p[1..]) as usize + 14
        }
        OP_HIST => 10,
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
            OP_HISTOUT | OP_EMIT if !slot_ok(s[pc + 1]) => return false,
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
        self.now += self.us_per_dap;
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
