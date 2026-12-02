//! A Thumb-1 interpreter (Armv6-M's instruction set, plus BL) for the fake bench, so a flash routine the host loads
//! runs as its bytes say, not as a Rust copy of what it was meant to do. That copy is how G7207 got by: the fake did
//! what we'd written the routine to do, so it couldn't notice what the routine left out (see host/flash/README.md).
//!
//! Covers what armv6-m code uses: shifts, add/sub, the ALU group, hi-register MOV/ADD/CMP, BX/BLX, loads and
//! stores of every size, PUSH/POP, LDM/STM, ADR, SP adjust, extends, REV, conditional and plain branches, BL, CBZ,
//! hints, BKPT. Anything else (a 32-bit instruction other than BL, IT, SVC, UDF) stops with [`Stop::Undefined`].
//! Our routines are built for armv6-m (host/flash/build.sh) and ST's F4 FLMs are Thumb-1 too.

/// The routine's view of memory and peripherals, by access size (1, 2, 4 bytes)
pub trait Bus {
    fn read(&mut self, addr: u32, size: u32) -> u32;
    fn write(&mut self, addr: u32, value: u32, size: u32);
    /// One instruction's time has passed; false when the chip reset (a watchdog)
    fn tick(&mut self) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// a BKPT at this address
    Bkpt(u32),
    /// ran out of instructions: still running
    Budget,
    /// the bus said the chip reset
    Reset,
    /// an instruction this doesn't run: (address, first halfword)
    Undefined(u32, u16),
}

const N: u32 = 1 << 31;
const Z: u32 = 1 << 30;
const C: u32 = 1 << 29;
const V: u32 = 1 << 28;

/// regs: r0-r15, then xPSR at 16 (fake_core's layout)
pub fn run(regs: &mut [u32; 21], bus: &mut impl Bus, budget: u64) -> Stop {
    for _ in 0..budget {
        if !bus.tick() {
            return Stop::Reset;
        }
        if let Err(s) = step(regs, bus) {
            return s;
        }
    }
    Stop::Budget
}

fn add_c(x: u32, y: u32, carry: bool) -> (u32, bool, bool) {
    let s = x as u64 + y as u64 + carry as u64;
    let r = s as u32;
    let v = ((x ^ r) & (y ^ r)) >> 31 != 0;
    (r, s >> 32 != 0, v)
}

fn sext(v: u32, bits: u32) -> u32 {
    let s = 32 - bits;
    (((v << s) as i32) >> s) as u32
}

struct Cpu<'a> {
    r: &'a mut [u32; 21],
}

impl Cpu<'_> {
    fn psr(&self) -> u32 {
        self.r[16]
    }
    fn flag(&self, f: u32) -> bool {
        self.psr() & f != 0
    }
    fn set(&mut self, f: u32, on: bool) {
        if on {
            self.r[16] |= f
        } else {
            self.r[16] &= !f
        }
    }
    fn nz(&mut self, v: u32) {
        self.set(N, v >> 31 != 0);
        self.set(Z, v == 0);
    }
    fn nzcv(&mut self, (v, c, o): (u32, bool, bool)) -> u32 {
        self.nz(v);
        self.set(C, c);
        self.set(V, o);
        v
    }
    /// a register as an operand: the PC reads as this instruction + 4
    fn get(&self, n: usize, pc: u32) -> u32 {
        if n == 15 {
            pc.wrapping_add(4)
        } else {
            self.r[n]
        }
    }
    fn cond(&self, c: u16) -> bool {
        let (n, z, cf, v) = (self.flag(N), self.flag(Z), self.flag(C), self.flag(V));
        match c {
            0 => z,
            1 => !z,
            2 => cf,
            3 => !cf,
            4 => n,
            5 => !n,
            6 => v,
            7 => !v,
            8 => cf && !z,
            9 => !cf || z,
            10 => n == v,
            11 => n != v,
            12 => !z && n == v,
            13 => z || n != v,
            _ => true,
        }
    }
    /// shift by a register's bottom byte, with the carry out (kind: 0 LSL, 1 LSR, 2 ASR, 3 ROR)
    fn shift_reg(&mut self, kind: u16, x: u32, n: u32) -> u32 {
        let n = n & 0xFF;
        if n == 0 {
            return x;
        }
        let (r, c) = match kind {
            0 => match n {
                1..=31 => (x << n, (x >> (32 - n)) & 1 != 0),
                32 => (0, x & 1 != 0),
                _ => (0, false),
            },
            1 => match n {
                1..=31 => (x >> n, (x >> (n - 1)) & 1 != 0),
                32 => (0, x >> 31 != 0),
                _ => (0, false),
            },
            2 => match n {
                1..=31 => (((x as i32) >> n) as u32, (x >> (n - 1)) & 1 != 0),
                _ => (((x as i32) >> 31) as u32, x >> 31 != 0),
            },
            _ => {
                let m = n & 31;
                let r = if m == 0 { x } else { x.rotate_right(m) };
                (r, r >> 31 != 0)
            }
        };
        self.set(C, c);
        r
    }
}

fn step(regs: &mut [u32; 21], bus: &mut impl Bus) -> Result<(), Stop> {
    let pc = regs[15];
    let op = bus.read(pc, 2) as u16;
    let mut next = pc.wrapping_add(2);
    let mut c = Cpu { r: regs };
    let lo = |s: u16| (op >> s & 7) as usize;
    let undef = Err(Stop::Undefined(pc, op));
    match op >> 11 {
        0b00000..=0b00010 => {
            // LSL, LSR, ASR by an immediate
            let (imm, m, d) = ((op >> 6 & 31) as u32, c.r[lo(3)], lo(0));
            let kind = op >> 11;
            let r = if imm == 0 && kind == 0 {
                m
            } else {
                c.shift_reg(kind, m, if imm == 0 { 32 } else { imm })
            };
            c.nz(r);
            c.r[d] = r;
        }
        0b00011 => {
            let n = c.r[lo(3)];
            let x = if op & (1 << 10) != 0 { (op >> 6 & 7) as u32 } else { c.r[lo(6)] };
            let r = if op & (1 << 9) != 0 { add_c(n, !x, true) } else { add_c(n, x, false) };
            c.r[lo(0)] = c.nzcv(r);
        }
        0b00100..=0b00111 => {
            let (d, imm) = (lo(8), (op & 0xFF) as u32);
            match op >> 11 & 3 {
                0 => {
                    c.r[d] = imm;
                    c.nz(imm);
                }
                1 => {
                    c.nzcv(add_c(c.r[d], !imm, true));
                }
                2 => c.r[d] = c.nzcv(add_c(c.r[d], imm, false)),
                _ => c.r[d] = c.nzcv(add_c(c.r[d], !imm, true)),
            }
        }
        0b01000 if op & (1 << 10) == 0 => {
            // the ALU group
            let (d, m) = (lo(0), c.r[lo(3)]);
            let x = c.r[d];
            let r = match op >> 6 & 15 {
                0 => Some(x & m),
                1 => Some(x ^ m),
                2 => Some(c.shift_reg(0, x, m)),
                3 => Some(c.shift_reg(1, x, m)),
                4 => Some(c.shift_reg(2, x, m)),
                5 => Some(c.nzcv(add_c(x, m, c.flag(C)))),
                6 => Some(c.nzcv(add_c(x, !m, c.flag(C)))),
                7 => Some(c.shift_reg(3, x, m)),
                8 => {
                    c.nz(x & m);
                    None
                }
                9 => Some(c.nzcv(add_c(0, !m, true))),
                10 => {
                    c.nzcv(add_c(x, !m, true));
                    None
                }
                11 => {
                    c.nzcv(add_c(x, m, false));
                    None
                }
                12 => Some(x | m),
                13 => Some(x.wrapping_mul(m)),
                14 => Some(x & !m),
                _ => Some(!m),
            };
            if let Some(r) = r {
                c.nz(r);
                c.r[d] = r;
            }
        }
        0b01000 => {
            // hi registers, BX, BLX
            let m = (op >> 3 & 15) as usize;
            let d = (op & 7) as usize | ((op >> 4 & 8) as usize);
            match op >> 8 & 3 {
                0 => {
                    let r = c.get(d, pc).wrapping_add(c.get(m, pc));
                    if d == 15 {
                        next = r & !1;
                    } else {
                        c.r[d] = r;
                    }
                }
                1 => {
                    c.nzcv(add_c(c.get(d, pc), !c.get(m, pc), true));
                }
                2 => {
                    let r = c.get(m, pc);
                    if d == 15 {
                        next = r & !1;
                    } else {
                        c.r[d] = r;
                    }
                }
                _ => {
                    let t = c.get(m, pc);
                    if op & (1 << 7) != 0 {
                        c.r[14] = next | 1;
                    }
                    next = t & !1;
                }
            }
        }
        0b01001 => {
            let a = (pc.wrapping_add(4) & !3).wrapping_add((op & 0xFF) as u32 * 4);
            c.r[lo(8)] = bus.read(a, 4);
        }
        0b01010 | 0b01011 => {
            let a = c.r[lo(3)].wrapping_add(c.r[lo(6)]);
            let t = lo(0);
            match op >> 9 & 7 {
                0 => bus.write(a, c.r[t], 4),
                1 => bus.write(a, c.r[t] & 0xFFFF, 2),
                2 => bus.write(a, c.r[t] & 0xFF, 1),
                3 => c.r[t] = sext(bus.read(a, 1), 8),
                4 => c.r[t] = bus.read(a, 4),
                5 => c.r[t] = bus.read(a, 2),
                6 => c.r[t] = bus.read(a, 1),
                _ => c.r[t] = sext(bus.read(a, 2), 16),
            }
        }
        0b01100..=0b10001 => {
            let imm = (op >> 6 & 31) as u32;
            let (size, load) = match op >> 11 {
                0b01100 => (4, false),
                0b01101 => (4, true),
                0b01110 => (1, false),
                0b01111 => (1, true),
                0b10000 => (2, false),
                _ => (2, true),
            };
            let a = c.r[lo(3)].wrapping_add(imm * size);
            if load {
                c.r[lo(0)] = bus.read(a, size);
            } else {
                bus.write(a, c.r[lo(0)], size);
            }
        }
        0b10010 | 0b10011 => {
            let a = c.r[13].wrapping_add((op & 0xFF) as u32 * 4);
            if op >> 11 & 1 != 0 {
                c.r[lo(8)] = bus.read(a, 4);
            } else {
                bus.write(a, c.r[lo(8)], 4);
            }
        }
        0b10100 => c.r[lo(8)] = (pc.wrapping_add(4) & !3).wrapping_add((op & 0xFF) as u32 * 4),
        0b10101 => c.r[lo(8)] = c.r[13].wrapping_add((op & 0xFF) as u32 * 4),
        0b10110 | 0b10111 => {
            if op & 0xFF00 == 0xB000 {
                let imm = (op & 0x7F) as u32 * 4;
                c.r[13] = if op & 0x80 != 0 { c.r[13].wrapping_sub(imm) } else { c.r[13].wrapping_add(imm) };
            } else if op & 0xF500 == 0xB100 {
                // CBZ, CBNZ
                let off = ((op >> 3 & 31) as u32) << 1 | ((op >> 9 & 1) as u32) << 6;
                if (c.r[lo(0)] == 0) != (op & (1 << 11) != 0) {
                    next = pc.wrapping_add(4).wrapping_add(off);
                }
            } else if op & 0xFF00 == 0xB200 {
                let m = c.r[lo(3)];
                c.r[lo(0)] = match op >> 6 & 3 {
                    0 => sext(m & 0xFFFF, 16),
                    1 => sext(m & 0xFF, 8),
                    2 => m & 0xFFFF,
                    _ => m & 0xFF,
                };
            } else if op & 0xFE00 == 0xB400 {
                let list = (op & 0xFF) as u32 | if op & 0x100 != 0 { 1 << 14 } else { 0 };
                let mut a = c.r[13].wrapping_sub(4 * list.count_ones());
                c.r[13] = a;
                for k in 0..15 {
                    if list & (1 << k) != 0 {
                        bus.write(a, c.r[k], 4);
                        a = a.wrapping_add(4);
                    }
                }
            } else if op & 0xFE00 == 0xBC00 {
                let mut a = c.r[13];
                for k in 0..8 {
                    if op & (1 << k) != 0 {
                        c.r[k] = bus.read(a, 4);
                        a = a.wrapping_add(4);
                    }
                }
                if op & 0x100 != 0 {
                    next = bus.read(a, 4) & !1;
                    a = a.wrapping_add(4);
                }
                c.r[13] = a;
            } else if op & 0xFF00 == 0xBA00 && op >> 6 & 3 != 2 {
                let m = c.r[lo(3)];
                c.r[lo(0)] = match op >> 6 & 3 {
                    0 => m.swap_bytes(),
                    1 => (m & 0x00FF_00FF) << 8 | (m >> 8 & 0x00FF_00FF),
                    _ => sext(((m & 0xFF) << 8) | (m >> 8 & 0xFF), 16),
                };
            } else if op & 0xFF00 == 0xBE00 {
                return Err(Stop::Bkpt(pc));
            } else if op & 0xFF0F == 0xBF00 || op & 0xFFE8 == 0xB660 {
                // NOP, YIELD, WFE, WFI, SEV; CPSIE/CPSID: nothing to do here
            } else {
                return undef;
            }
        }
        0b11000 | 0b11001 => {
            let n = lo(8);
            let mut a = c.r[n];
            let load = op >> 11 & 1 != 0;
            for k in 0..8 {
                if op & (1 << k) != 0 {
                    if load {
                        c.r[k] = bus.read(a, 4);
                    } else {
                        bus.write(a, c.r[k], 4);
                    }
                    a = a.wrapping_add(4);
                }
            }
            if !(load && op & (1 << n) != 0) {
                c.r[n] = a;
            }
        }
        0b11010 | 0b11011 => {
            let cond = op >> 8 & 15;
            if cond >= 14 {
                return undef;
            }
            if c.cond(cond) {
                next = pc.wrapping_add(4).wrapping_add(sext((op & 0xFF) as u32, 8) << 1);
            }
        }
        0b11100 => next = pc.wrapping_add(4).wrapping_add(sext((op & 0x7FF) as u32, 11) << 1),
        0b11110 => {
            let op2 = bus.read(pc.wrapping_add(2), 2) as u16;
            if op2 & 0xD000 != 0xD000 {
                return undef;
            }
            let s = (op >> 10 & 1) as u32;
            let i1 = !((op2 >> 13 & 1) as u32 ^ s) & 1;
            let i2 = !((op2 >> 11 & 1) as u32 ^ s) & 1;
            let imm = s << 24 | i1 << 23 | i2 << 22 | ((op & 0x3FF) as u32) << 12 | ((op2 & 0x7FF) as u32) << 1;
            c.r[14] = pc.wrapping_add(4) | 1;
            next = pc.wrapping_add(4).wrapping_add(sext(imm, 25));
        }
        _ => return undef,
    }
    regs[15] = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// RAM only, byte addressed
    #[derive(Default)]
    struct Ram(BTreeMap<u32, u8>);

    impl Bus for Ram {
        fn read(&mut self, a: u32, size: u32) -> u32 {
            (0..size).map(|k| (*self.0.get(&(a + k)).unwrap_or(&0) as u32) << (8 * k)).sum()
        }
        fn write(&mut self, a: u32, v: u32, size: u32) {
            for k in 0..size {
                self.0.insert(a + k, (v >> (8 * k)) as u8);
            }
        }
        fn tick(&mut self) -> bool {
            true
        }
    }

    fn load(code: &[u16]) -> Ram {
        let mut m = Ram::default();
        for (k, h) in code.iter().enumerate() {
            m.write(0x2000_0000 + 2 * k as u32, *h as u32, 2);
        }
        m
    }

    fn go(code: &[u16], r: &mut [u32; 21]) -> Stop {
        let mut m = load(code);
        r[15] = 0x2000_0000;
        r[13] = 0x2000_1000;
        run(r, &mut m, 1000)
    }

    #[test]
    fn arithmetic_and_flags() {
        let mut r = [0u32; 21];
        // movs r0,#5; subs r0,#6 (-1: N, no carry); adds r1,r0,#1 (0: Z and carry); bkpt
        assert_eq!(go(&[0x2005, 0x3806, 0x1c41, 0xbe00], &mut r), Stop::Bkpt(0x2000_0006));
        assert_eq!((r[0], r[1]), (0xFFFF_FFFF, 0));
        assert_eq!(r[16] & (Z | C), Z | C);
    }

    #[test]
    fn a_loop_with_a_conditional_branch() {
        let mut r = [0u32; 21];
        // movs r0,#0; movs r1,#10; loop: adds r0,#3; subs r1,#1; bne loop; bkpt
        assert_eq!(go(&[0x2000, 0x210a, 0x3003, 0x3901, 0xd1fc, 0xbe00], &mut r), Stop::Bkpt(0x2000_000a));
        assert_eq!(r[0], 30);
    }

    #[test]
    fn bl_push_pop_and_return() {
        let mut r = [0u32; 21];
        // 0: bl +4 (to 8); 4: bkpt; 6: nop; 8: push {r4,lr}; movs r4,#7; mov r0,r4; pop {r4,pc}
        let code = [0xf000, 0xf802, 0xbe00, 0xbf00, 0xb510, 0x2407, 0x0020, 0xbd10];
        r[4] = 99;
        assert_eq!(go(&code, &mut r), Stop::Bkpt(0x2000_0004));
        assert_eq!((r[0], r[4]), (7, 99));
    }

    #[test]
    fn loads_stores_and_shifts() {
        let mut r = [0u32; 21];
        // ldr r0,[pc,#4] (0x12345678, at 12); strb r0,[r1,#1]; ldr r2,[r1,#0]; lsrs r3,r0,#28; bkpt; .word
        r[1] = 0x2000_0100;
        let code = [0x4802, 0x7048, 0x680a, 0x0f03, 0xbe00, 0xbf00, 0x5678, 0x1234];
        assert_eq!(go(&code, &mut r), Stop::Bkpt(0x2000_0008));
        assert_eq!((r[0], r[2], r[3]), (0x1234_5678, 0x7800, 1));
    }

    #[test]
    fn thumb2_is_undefined() {
        let mut r = [0u32; 21];
        // ldr.w r0, [r1]
        assert_eq!(go(&[0xf8d1, 0x0000], &mut r), Stop::Undefined(0x2000_0000, 0xf8d1));
    }
}
