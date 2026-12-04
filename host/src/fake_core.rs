//! A fake Cortex-M core behind [`FakeMem`]'s MEM-AP, enough for run control tests: DHCSR halt, resume and step,
//! DCRSR/DCRDR register transfers, DFSR, an FPB (version 1, 6 code comparators) and a DWT (4 comparators) that halt
//! the core. The program is a list of instruction addresses run in a loop (`path`), with the stores some of them do.
//! Modelled on the Armv7-M rules the bench follows: resuming at an address with a breakpoint on it halts again at
//! once without executing it (so a debugger steps over it with the comparator off), a DWT write watchpoint halts
//! after the store, and nothing halts while C_DEBUGEN is 0.

use crate::cortexm::*;
use crate::dap::{Error, Transport};
use crate::fake_mem::FakeMem;
use crate::runctl::{fp_comp, fp_comp_addr, FP_CTRL};

pub struct FakeCore {
    pub mem: FakeMem,
    pub regs: [u32; 21],
    pub halted: bool,
    pub dfsr: u32,
    /// instruction addresses in program order, run in a loop
    pub path: Vec<u32>,
    /// the index into `path` of the next instruction
    pub pos: usize,
    /// (index into `path`, address it stores to)
    pub stores: Vec<(usize, u32)>,
    /// instructions executed
    pub executed: usize,
    seen: usize,
    /// A routine the host loads into RAM and calls (flash.rs): run when the core is resumed at a PC outside `path`.
    /// `NotRoutine` leaves the core as it was before this existed (it runs `path`).
    pub routine: Option<Box<dyn FnMut(u32, &mut [u32; 21], &mut std::collections::BTreeMap<u32, u32>) -> crate::fake_f4flash::Ran>>,
    /// the last PC written that isn't in `path`
    pending_pc: Option<u32>,
    /// the PC while the routine has it (running, or back at its BKPT)
    ext_pc: Option<u32>,
}

const FP_CTRL_RESET: u32 = 0x260; // NUM_CODE 6, NUM_LIT 2, REV 0
const DWT_CTRL_RESET: u32 = 4 << 28;

impl FakeCore {
    pub fn new(path: Vec<u32>, stores: Vec<(usize, u32)>) -> Self {
        let mut mem = FakeMem::default();
        mem.base = 0xE00F_F003;
        mem.mem.insert(FP_CTRL, FP_CTRL_RESET);
        mem.mem.insert(DWT_CTRL, DWT_CTRL_RESET);
        let mut c = FakeCore { mem, regs: [0; 21], halted: false, dfsr: 0, path, pos: 0, stores, executed: 0, seen: 0, routine: None, pending_pc: None, ext_pc: None };
        c.publish();
        c
    }

    pub fn pc(&self) -> u32 {
        self.ext_pc.unwrap_or(self.path[self.pos])
    }

    fn get(&self, a: u32) -> u32 {
        *self.mem.mem.get(&a).unwrap_or(&0)
    }

    fn debugen(&self) -> bool {
        self.get(DHCSR) & C_DEBUGEN != 0
    }

    fn breakpoint_at(&self, pc: u32) -> bool {
        if self.get(FP_CTRL) & 1 == 0 || !self.debugen() {
            return false;
        }
        (0..6).any(|n| fp_comp_addr(0, self.get(fp_comp(n))) == Some(pc))
    }

    fn watch_hit(&self, addr: u32) -> bool {
        if self.get(DEMCR) & DEMCR_TRCENA == 0 || !self.debugen() {
            return false;
        }
        (0..4).any(|k| {
            let b = dwt_comp(k);
            let f = self.get(b + 8) & 0xF;
            let mask = !((1u32 << (self.get(b + 4) & 0x1F)) - 1);
            (f == 6 || f == 7) && (addr & mask) == (self.get(b) & mask)
        })
    }

    /// Execute one instruction; Some(DFSR bit) when it halts the core
    fn exec_one(&mut self) -> Option<u32> {
        let here = self.pos;
        self.pos = (self.pos + 1) % self.path.len();
        self.executed += 1;
        let hit = self.stores.iter().any(|&(i, a)| i == here && self.watch_hit(a));
        hit.then_some(1 << 2)
    }

    fn run(&mut self) {
        // the routine taken only when there's a PC for it, so a plain resume keeps it for the next call
        let call = match self.pending_pc {
            Some(pc) => self.routine.take().map(|h| (pc, h)),
            None => None,
        };
        if let Some((pc, mut h)) = call {
            let r = h(pc, &mut self.regs, &mut self.mem.mem);
            self.routine = Some(h);
            match r {
                crate::fake_f4flash::Ran::Returned => {
                    self.ext_pc = Some(self.regs[15]);
                    self.pending_pc = None;
                    self.halt_with(1 << 1);
                    return;
                }
                crate::fake_f4flash::Ran::Running => {
                    self.ext_pc = Some(pc);
                    return;
                }
                crate::fake_f4flash::Ran::NotRoutine => {}
            }
        }
        self.ext_pc = None;
        // a bounded run: two trips round the loop, then it's still running
        for _ in 0..2 * self.path.len() {
            if self.breakpoint_at(self.pc()) {
                self.halt_with(1 << 1);
                return;
            }
            if let Some(b) = self.exec_one() {
                self.halt_with(b);
                return;
            }
        }
    }

    /// One instruction of a running core, with its breakpoint and watchpoint: what time passing looks like to a
    /// debugger polling it (fake_bench.rs calls it once per probe command)
    pub fn tick(&mut self) {
        if self.halted || self.ext_pc.is_some() {
            return;
        }
        if self.breakpoint_at(self.pc()) {
            self.halt_with(1 << 1);
        } else if let Some(b) = self.exec_one() {
            self.halt_with(b);
        }
        self.publish();
    }

    fn halt_with(&mut self, dfsr_bit: u32) {
        self.halted = true;
        self.dfsr |= dfsr_bit;
    }

    fn publish(&mut self) {
        let en = self.get(DHCSR) & (C_DEBUGEN | C_MASKINTS);
        let s = if self.halted { S_HALT } else { 0 } | S_REGRDY | en;
        self.mem.mem.insert(DHCSR, s);
        self.mem.mem.insert(DFSR, self.dfsr);
        self.regs[REG_PC as usize] = self.pc();
    }

    fn on_write(&mut self, a: u32, v: u32) {
        match a {
            DHCSR if v >> 16 == DBGKEY >> 16 => {
                self.mem.mem.insert(DHCSR, v & 0xF);
                if v & C_DEBUGEN == 0 {
                    return;
                }
                if v & C_HALT != 0 {
                    if !self.halted {
                        self.halt_with(1);
                    }
                } else if self.halted {
                    self.halted = false;
                    if v & 4 != 0 {
                        // C_STEP: one instruction, unless a breakpoint sits on it
                        if self.breakpoint_at(self.pc()) {
                            self.halt_with(1 << 1);
                        } else {
                            let b = self.exec_one();
                            self.halt_with(b.unwrap_or(1));
                        }
                    } else {
                        self.run();
                    }
                }
            }
            DHCSR => {} // without the key a write is ignored
            DCRSR => {
                let sel = (v & 0x7F) as usize;
                if sel < self.regs.len() {
                    if v & (1 << 16) != 0 {
                        let val = self.get(DCRDR);
                        if sel == REG_PC as usize {
                            self.ext_pc = None;
                            self.pending_pc = Some(val);
                            if let Some(i) = self.path.iter().position(|&p| p == val) {
                                self.pos = i;
                                self.pending_pc = None;
                            }
                        }
                        self.regs[sel] = val;
                    } else {
                        let val = if sel == REG_PC as usize { self.pc() } else { self.regs[sel] };
                        self.mem.mem.insert(DCRDR, val);
                    }
                }
            }
            DFSR => self.dfsr &= !v,
            FP_CTRL => {
                if v & 2 != 0 {
                    self.mem.mem.insert(FP_CTRL, FP_CTRL_RESET | (v & 1));
                } else {
                    self.mem.mem.insert(FP_CTRL, FP_CTRL_RESET | (self.get(FP_CTRL) & 1));
                }
            }
            DWT_CTRL => {
                self.mem.mem.insert(DWT_CTRL, DWT_CTRL_RESET | (v & 0x0FFF_FFFF));
            }
            _ => {}
        }
    }
}

impl Transport for FakeCore {
    fn command(&mut self, r: &[u8]) -> Result<Vec<u8>, Error> {
        let out = self.mem.command(r)?;
        let log: Vec<(u32, Option<u32>)> = self.mem.log[self.seen..].to_vec();
        self.seen = self.mem.log.len();
        for (a, w) in log {
            if let Some(v) = w {
                self.on_write(a, v);
            }
        }
        self.publish();
        Ok(out)
    }
}
