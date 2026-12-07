//! GDB remote serial protocol (the subset a PowerPC all-stop session uses), over any byte stream and a [`Target`].
//! Threads are cores, numbered from 1. All-stop: a stop on one core halts the others; `c` resumes every core.
//! The register set is GDB's org.gnu.gdb.power.core (r0-r31, pc, msr, cr, lr, ctr, xer), all 32 bits, big-endian,
//! sent as target.xml so gdb doesn't expect the FPU registers. Breakpoints of both kinds (Z0, Z1) are hardware:
//! the code is usually in flash, which a 'trap' word can't go into. Watchpoints (Z2 write, Z3 read, Z4 access)
//! go to the target if it has them, and a stop on one is reported as `watch:`/`rwatch:`/`awatch:` with its address.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::time::Duration;

/// r0-r31, pc, msr, cr, lr, ctr, xer
pub const NREGS: usize = 38;

/// gdb's register number (p/P packets) to the slot in the g packet: target.xml puts pc at regnum 64 (where
/// powerpc:common has it, after f0-f31), so pc, msr, cr, lr, ctr and xer are 64-69 on the wire but 32-37 in g
fn slot(n: usize) -> Option<usize> {
    match n {
        0..=31 => Some(n),
        64..=69 => Some(n - 32),
        _ => None,
    }
}
pub const REG_PC: usize = 32;
pub const REG_MSR: usize = 33;
pub const REG_CR: usize = 34;
pub const REG_LR: usize = 35;
pub const REG_CTR: usize = 36;
pub const REG_XER: usize = 37;

pub fn target_xml(arch: &str) -> String {
    let mut x = String::from("<?xml version=\"1.0\"?>\n<!DOCTYPE target SYSTEM \"gdb-target.dtd\">\n<target version=\"1.0\">\n");
    x += &format!("<architecture>{arch}</architecture>\n<feature name=\"org.gnu.gdb.power.core\">\n");
    for n in 0..32 {
        x += &format!("<reg name=\"r{n}\" bitsize=\"32\" type=\"uint32\"/>\n");
    }
    x += "<reg name=\"pc\" bitsize=\"32\" type=\"code_ptr\" regnum=\"64\"/>\n";
    x += "<reg name=\"msr\" bitsize=\"32\" type=\"uint32\"/>\n<reg name=\"cr\" bitsize=\"32\" type=\"uint32\"/>\n";
    x += "<reg name=\"lr\" bitsize=\"32\" type=\"code_ptr\"/>\n<reg name=\"ctr\" bitsize=\"32\" type=\"uint32\"/>\n";
    x += "<reg name=\"xer\" bitsize=\"32\" type=\"uint32\"/>\n</feature>\n</target>\n";
    x
}

/// What gdb needs of the cores. `t` is a core index from 0 (thread t + 1 to gdb).
pub trait Target {
    fn threads(&self) -> usize;
    /// Every core halted (what the session starts with, and an all-stop after a stop or a ^C)
    fn halt_all(&mut self) -> Result<(), String>;
    /// Every core running again
    fn resume_all(&mut self) -> Result<(), String>;
    /// The first core found halted, if any (polled while running)
    fn stopped(&mut self) -> Result<Option<usize>, String>;
    /// One instruction on core `t`, the others left halted
    fn step(&mut self, t: usize) -> Result<(), String>;
    fn read_regs(&mut self, t: usize) -> Result<[u32; NREGS], String>;
    /// As read_regs, None for a register this target can't read (sent as 'x's, which gdb shows as <unavailable>)
    fn read_regs_opt(&mut self, t: usize) -> Result<[Option<u32>; NREGS], String> {
        self.read_regs(t).map(|r| r.map(Some))
    }
    fn write_reg(&mut self, t: usize, n: usize, v: u32) -> Result<(), String>;
    fn read_mem(&mut self, t: usize, addr: u32, len: usize) -> Result<Vec<u8>, String>;
    fn write_mem(&mut self, t: usize, addr: u32, data: &[u8]) -> Result<(), String>;
    /// On every core (breakpoints are global to gdb)
    fn set_break(&mut self, addr: u32) -> Result<(), String>;
    fn clear_break(&mut self, addr: u32) -> Result<(), String>;
    /// A data watchpoint, `kind` as gdb's Z packet: 2 write, 3 read, 4 access, on `len` bytes at `addr`. None: this
    /// target has none (gdb gets the empty 'not supported' reply)
    fn set_watch(&mut self, _kind: u8, _addr: u32, _len: u32) -> Option<Result<(), String>> {
        None
    }
    fn clear_watch(&mut self, _kind: u8, _addr: u32, _len: u32) -> Option<Result<(), String>> {
        None
    }
    /// After core `t` stopped on its own: the watchpoint that stopped it, as (kind, the watched address)
    fn stop_watch(&mut self, _t: usize) -> Option<(u8, u32)> {
        None
    }
    /// `detach`: let the program run (an implementation clears its breakpoints first)
    /// Non-stop (QNonStop:1): each thread stopped and resumed on its own. Err says why not (the default)
    fn non_stop(&self) -> Result<(), String> {
        Err("non-stop isn't offered for this target".into())
    }
    /// Whether gdb can stop thread `t` at all: one that can't (a read-only core) is always running
    fn can_stop(&self, _t: usize) -> bool {
        true
    }
    /// Non-stop: `t` alone resumed, halted, and whether it's halted now
    fn resume_thread(&mut self, _t: usize) -> Result<(), String> {
        self.resume_all()
    }
    fn halt_thread(&mut self, _t: usize) -> Result<(), String> {
        self.halt_all()
    }
    fn thread_halted(&mut self, t: usize) -> Result<bool, String> {
        Ok(self.stopped()? == Some(t))
    }
    fn detach(&mut self) -> Result<(), String> {
        self.resume_all()
    }
    /// What gdb's `info threads` shows for core `t`
    fn thread_name(&self, t: usize) -> String {
        format!("Core{t}")
    }
    /// What `monitor` passes on; the reply is shown to the user
    fn monitor(&mut self, _cmd: &str) -> Result<String, String> {
        Err("no monitor commands".into())
    }
    /// gdb's memory map (qXfer:memory-map:read): with flash regions in it, gdb's `load` uses the vFlash packets
    /// there. None: no map, and no flash
    fn memory_map(&mut self) -> Option<String> {
        None
    }
    /// vFlashErase, vFlashWrite, vFlashDone: an implementation may keep them and do the work at Done
    fn flash_erase(&mut self, _addr: u32, _len: u32) -> Result<(), String> {
        Err("no flash".into())
    }
    fn flash_write(&mut self, _addr: u32, _data: &[u8]) -> Result<(), String> {
        Err("no flash".into())
    }
    fn flash_done(&mut self) -> Result<(), String> {
        Ok(())
    }
}

/// A memory map with `flash` regions (each `(start, length, blocksize)`) and `rom` ones (not to be written),
/// everything else `ram`, as gdb's memory-map DTD has it
pub fn memory_map_xml(flash: &[(u32, u32, u32)], rom: &[(u32, u32)]) -> String {
    let mut rs: Vec<(u64, u64, Option<u32>)> = flash.iter().map(|&(a, l, b)| (a as u64, l as u64, Some(b))).chain(rom.iter().map(|&(a, l)| (a as u64, l as u64, None))).collect();
    rs.sort();
    let mut x = String::from("<?xml version=\"1.0\"?>
<!DOCTYPE memory-map PUBLIC \"+//IDN gnu.org//DTD GDB Memory Map V1.0//EN\" \"http://sourceware.org/gdb/gdb-memory-map.dtd\">
<memory-map>
");
    let ram = |x: &mut String, a: u64, e: u64| {
        if e > a {
            *x += &format!("<memory type=\"ram\" start=\"{a:#x}\" length=\"{:#x}\"/>
", e - a);
        }
    };
    let mut at = 0u64;
    for (a, l, b) in rs {
        ram(&mut x, at, a);
        match b {
            Some(bs) => x += &format!("<memory type=\"flash\" start=\"{a:#x}\" length=\"{l:#x}\"><property name=\"blocksize\">{bs:#x}</property></memory>
"),
            None => x += &format!("<memory type=\"rom\" start=\"{a:#x}\" length=\"{l:#x}\"/>
"),
        }
        at = a + l;
    }
    ram(&mut x, at, 1 << 32);
    x + "</memory-map>
"
}

/// `qXfer:...:read:annex:OFF,LEN` of a document
fn xfer(doc: &str, rest: &str) -> String {
    match addr_len(rest) {
        Some((off, len)) => {
            let off = (off as usize).min(doc.len());
            let end = (off + len).min(doc.len());
            format!("{}{}", if end == doc.len() { 'l' } else { 'm' }, &doc[off..end])
        }
        None => "E01".into(),
    }
}

/// A connection: the stream, and a flag for a byte waiting (^C while running)
pub trait Conn: Read + Write {
    /// Read one byte if one is there within `d`, None if not
    fn poll_byte(&mut self, d: Duration) -> std::io::Result<Option<u8>>;
}

impl Conn for std::net::TcpStream {
    fn poll_byte(&mut self, d: Duration) -> std::io::Result<Option<u8>> {
        self.set_read_timeout(Some(d))?;
        let mut b = [0u8; 1];
        let r = match self.read(&mut b) {
            Ok(0) => Err(std::io::Error::new(ErrorKind::UnexpectedEof, "gdb closed the connection")),
            Ok(_) => Ok(Some(b[0])),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(None),
            Err(e) => Err(e),
        };
        self.set_read_timeout(None)?;
        r
    }
}

fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn reg_hex(v: &Option<u32>) -> String {
    match v {
        Some(v) => hexs(&v.to_be_bytes()),
        None => "xxxxxxxx".into(),
    }
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn num(s: &str) -> Option<u32> {
    u32::from_str_radix(s, 16).ok()
}

/// "ADDR,LEN"
fn addr_len(s: &str) -> Option<(u32, usize)> {
    let (a, l) = s.split_once(',')?;
    Some((num(a)?, num(l)? as usize))
}

/// The binary escape of X packets: 0x7d then the byte xor 0x20
fn unescape(b: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == 0x7d && i + 1 < b.len() {
            o.push(b[i + 1] ^ 0x20);
            i += 2;
        } else {
            o.push(b[i]);
            i += 1;
        }
    }
    o
}

pub struct Session<T: Target> {
    pub t: T,
    pub arch: String,
    /// Hg: registers and memory
    cur: usize,
    /// Hc: the thread `s` steps (None: -1 or 0, the Hg one)
    cont: Option<usize>,
    /// the thread the last stop is reported against
    last: usize,
    /// the watchpoint the last stop was on (kind 2-4, address)
    hit: Option<(u8, u32)>,
    no_ack: bool,
    /// what each packet and reply was, when asked (dory e200 gdbserver --log)
    pub log: Option<Box<dyn FnMut(&str)>>,
    pub poll: Duration,
    /// A session that can't serve anything (the core it was asked for isn't there): every packet that would touch
    /// the target is answered `E.<this>`, which gdb shows as the reason, instead of the server not listening at all
    pub refuse: Option<String>,
    /// QNonStop:1 taken
    non_stop: bool,
    /// non-stop: the threads gdb has running (one that can't stop is always running)
    running: Vec<bool>,
    /// non-stop: stop replies not yet taken by gdb; the first is the one in flight while `notifying`
    stops: VecDeque<String>,
    notifying: bool,
}

pub enum Next {
    Reply(String),
    /// `c`: resume and wait for a stop (or ^C)
    Run,
    /// `D` or `k`: answered, then the session ends
    End(String),
}

impl<T: Target> Session<T> {
    pub fn new(t: T, arch: &str) -> Session<T> {
        let running = (0..t.threads()).map(|n| !t.can_stop(n)).collect();
        Session { t, arch: arch.into(), cur: 0, cont: None, last: 0, hit: None, no_ack: false, log: None, poll: Duration::from_millis(20), refuse: None, non_stop: false, running, stops: VecDeque::new(), notifying: false }
    }

    fn stop_of(&self, t: usize, sig: u8, hit: Option<(u8, u32)>) -> String {
        let w = match hit {
            Some((k, a)) => format!("{}:{a:x};", match k {
                3 => "rwatch",
                4 => "awatch",
                _ => "watch",
            }),
            None => String::new(),
        };
        format!("T{sig:02x}{w}thread:{:x};", t + 1)
    }

    /// Non-stop: `?` puts every stopped thread's stop in the queue, the first as the reply (the rest by vStopped)
    fn ns_status(&mut self) -> String {
        self.stops.clear();
        for t in 0..self.t.threads() {
            if !self.running[t] {
                let r = self.stop_of(t, if t == self.last { 5 } else { 0 }, if t == self.last { self.hit } else { None });
                self.stops.push_back(r);
            }
        }
        match self.stops.front() {
            Some(r) => {
                self.notifying = true;
                r.clone()
            }
            None => {
                self.notifying = false;
                "OK".into()
            }
        }
    }

    fn vstopped(&mut self) -> String {
        if !self.notifying {
            return "OK".into();
        }
        self.stops.pop_front();
        match self.stops.front() {
            Some(r) => r.clone(),
            None => {
                self.notifying = false;
                "OK".into()
            }
        }
    }

    /// vCont;ACTION[:THREAD]...: c/C, s/S (a signal is dropped) and t (non-stop). In all-stop a step steps that
    /// thread alone (the others don't run meanwhile) and a continue runs everything as `c`; in non-stop each
    /// thread takes the leftmost action that names it, or the first with no thread
    fn vcont(&mut self, args: &str) -> Next {
        let mut acts: Vec<(u8, Option<usize>)> = vec![];
        for a in args.split(';') {
            let (k, th) = match a.split_once(':') {
                Some((k, th)) => (k, Some(th)),
                None => (a, None),
            };
            let k = match k.as_bytes().first() {
                Some(b'c') | Some(b'C') => b'c',
                Some(b's') | Some(b'S') => b's',
                Some(b't') => b't',
                _ => return Next::Reply("E01".into()),
            };
            let t = match th {
                None | Some("-1") => None,
                Some(x) => match self.thread(x) {
                    Some(t) => Some(t),
                    None => return Next::Reply("E01".into()),
                },
            };
            acts.push((k, t));
        }
        if !self.non_stop {
            if let Some(&(_, t)) = acts.iter().find(|a| a.0 == b's') {
                let t = t.unwrap_or(self.cur);
                return Next::Reply(match self.t.step(t) {
                    Ok(()) => {
                        self.hit = None;
                        self.last = t;
                        self.cur = t;
                        self.stop_reply()
                    }
                    Err(m) => format!("E.{m}"),
                });
            }
            if acts.iter().any(|a| a.0 == b'c') {
                return Next::Run;
            }
            return Next::Reply("E01".into());
        }
        let n = self.t.threads();
        let mut done = vec![false; n];
        for (k, which) in acts {
            for t in 0..n {
                if done[t] || which.is_some_and(|w| w != t) {
                    continue;
                }
                done[t] = true;
                let stoppable = self.t.can_stop(t);
                match k {
                    // a thread that can't stop (a read-only core) runs whatever gdb thinks: `t` gets it a stop
                    // reply all the same (gdb pauses every thread to step one off a watchpoint, and waits for
                    // each), `c` puts gdb's view back to running; the core is never touched
                    b'c' if !stoppable => self.running[t] = true,
                    b't' if !stoppable && self.running[t] => {
                        self.running[t] = false;
                        let r = self.stop_of(t, 0, None);
                        self.stops.push_back(r);
                    }
                    b'c' if stoppable && !self.running[t] => {
                        if let Err(m) = self.t.resume_thread(t) {
                            return Next::Reply(format!("E.{m}"));
                        }
                        self.running[t] = true;
                        if self.last == t {
                            self.hit = None;
                        }
                    }
                    b's' if !stoppable && which.is_none() => {}
                    b's' => match self.t.step(t) {
                        Ok(()) => {
                            self.last = t;
                            self.hit = None;
                            let r = self.stop_of(t, 5, None);
                            self.stops.push_back(r);
                        }
                        Err(m) => return Next::Reply(format!("E.{m}")),
                    },
                    b't' if stoppable && self.running[t] => {
                        if let Err(m) = self.t.halt_thread(t) {
                            return Next::Reply(format!("E.{m}"));
                        }
                        self.running[t] = false;
                        let r = self.stop_of(t, 0, None);
                        self.stops.push_back(r);
                    }
                    _ => {}
                }
            }
        }
        Next::Reply("OK".into())
    }

    /// Non-stop: a running thread that has halted (a breakpoint, a watchpoint) goes in the stop queue
    fn poll_stops(&mut self) {
        for t in 0..self.t.threads() {
            if !self.running[t] || !self.t.can_stop(t) {
                continue;
            }
            match self.t.thread_halted(t) {
                Ok(true) => {
                    self.running[t] = false;
                    self.last = t;
                    self.hit = self.t.stop_watch(t);
                    let r = self.stop_of(t, 5, self.hit);
                    self.stops.push_back(r);
                }
                Ok(false) => {}
                Err(m) => self.say(&format!("(polling: {m})")),
            }
        }
    }

    /// Non-stop: registers of a running thread aren't there to read (or write)
    fn ns_running(&self, t: usize) -> Option<String> {
        (self.non_stop && self.running[t] && self.t.can_stop(t)).then(|| format!("E.thread {} is running", t + 1))
    }

    fn stop_reply(&self) -> String {
        let w = match self.hit {
            Some((k, a)) => format!("{}:{a:x};", match k {
                3 => "rwatch",
                4 => "awatch",
                _ => "watch",
            }),
            None => String::new(),
        };
        format!("T05{w}thread:{:x};", self.last + 1)
    }

    fn thread(&self, s: &str) -> Option<usize> {
        // "-1" all, "0" any: the current one
        match s {
            "-1" | "0" => Some(self.cur),
            _ => {
                let n = usize::from_str_radix(s, 16).ok()?;
                (1..=self.t.threads()).contains(&n).then_some(n - 1)
            }
        }
    }

    /// One packet's body in, what to do
    pub fn handle(&mut self, p: &[u8]) -> Next {
        let s = String::from_utf8_lossy(p).into_owned();
        let e = |m: String| -> String { format!("E.{m}") };
        if let Some(why) = &self.refuse {
            // what gdb 17 does with these (bench 2026-12-06): an error reply to qSupported is printed as 'Remote failure
            // reply: <why>' and the connect goes on; W00 for '?' then ends it ('The target is not running'). An error
            // reply to '?' instead is taken as a stop and gdb goes on asking, then hangs
            let r = match s.as_bytes().first() {
                Some(b'q') if s.starts_with("qSupported") => format!("E.{why}"),
                Some(b'?') => "W00".into(),
                Some(b'D') | Some(b'k') => return Next::End("OK".into()),
                _ => String::new(),
            };
            return Next::Reply(r);
        }
        let r = match s.as_bytes().first() {
            Some(b'?') if self.non_stop => self.ns_status(),
            Some(b'?') => self.stop_reply(),
            Some(b'g' | b'p' | b'P' | b'M' | b'X') if self.ns_running(self.cur).is_some() => self.ns_running(self.cur).unwrap_or_default(),
            Some(b'g') => match self.t.read_regs_opt(self.cur) {
                Ok(r) => r.iter().map(reg_hex).collect(),
                Err(m) => e(m),
            },
            Some(b'p') => match num(&s[1..]).and_then(|n| slot(n as usize)) {
                Some(n) => match self.t.read_regs_opt(self.cur) {
                    Ok(r) => reg_hex(&r[n]),
                    Err(m) => e(m),
                },
                _ => "E01".into(),
            },
            Some(b'P') => match s[1..].split_once('=').and_then(|(n, v)| Some((slot(num(n)? as usize)?, unhex(v)?))) {
                Some((n, v)) if v.len() == 4 => match self.t.write_reg(self.cur, n, u32::from_be_bytes([v[0], v[1], v[2], v[3]])) {
                    Ok(()) => "OK".into(),
                    Err(m) => e(m),
                },
                _ => "E01".into(),
            },
            Some(b'G') => match unhex(&s[1..]) {
                Some(v) if v.len() == NREGS * 4 => {
                    let mut r = "OK".to_string();
                    for n in 0..NREGS {
                        let w = u32::from_be_bytes([v[4 * n], v[4 * n + 1], v[4 * n + 2], v[4 * n + 3]]);
                        if let Err(m) = self.t.write_reg(self.cur, n, w) {
                            r = e(m);
                            break;
                        }
                    }
                    r
                }
                _ => "E01".into(),
            },
            Some(b'm') => match addr_len(&s[1..]) {
                Some((a, l)) => match self.t.read_mem(self.cur, a, l) {
                    Ok(b) => hexs(&b),
                    Err(m) => e(m),
                },
                None => "E01".into(),
            },
            Some(b'M') => match s[1..].split_once(':').and_then(|(al, d)| Some((addr_len(al)?, unhex(d)?))) {
                Some(((a, l), d)) if d.len() == l => match self.t.write_mem(self.cur, a, &d) {
                    Ok(()) => "OK".into(),
                    Err(m) => e(m),
                },
                _ => "E01".into(),
            },
            Some(b'X') => {
                // binary: the data after the first ':' in the raw bytes
                match p.iter().position(|&b| b == b':').and_then(|i| Some((addr_len(&s[1..i])?, unescape(&p[i + 1..])))) {
                    Some(((a, l), d)) if d.len() == l => {
                        if l == 0 {
                            "OK".into()
                        } else {
                            match self.t.write_mem(self.cur, a, &d) {
                                Ok(()) => "OK".into(),
                                Err(m) => e(m),
                            }
                        }
                    }
                    _ => "E01".into(),
                }
            }
            Some(b'Z') | Some(b'z') => {
                let set = s.starts_with('Z');
                let f: Vec<&str> = s[1..].split(',').collect();
                match (f.first(), f.get(1).and_then(|a| num(a))) {
                    (Some(&"0"), Some(a)) | (Some(&"1"), Some(a)) => {
                        let r = if set { self.t.set_break(a) } else { self.t.clear_break(a) };
                        match r {
                            Ok(()) => "OK".into(),
                            Err(m) => e(m),
                        }
                    }
                    (Some(k @ (&"2" | &"3" | &"4")), Some(a)) => {
                        let kind = k.as_bytes()[0] - b'0';
                        let len = f.get(2).and_then(|l| num(l)).unwrap_or(4);
                        let r = if set { self.t.set_watch(kind, a, len) } else { self.t.clear_watch(kind, a, len) };
                        match r {
                            None => String::new(),
                            Some(Ok(())) => "OK".into(),
                            Some(Err(m)) => e(m),
                        }
                    }
                    _ => String::new(),
                }
            }
            Some(b'H') => match (s.as_bytes().get(1), self.thread(&s[2..])) {
                (Some(b'g'), Some(t)) => {
                    self.cur = t;
                    "OK".into()
                }
                (Some(b'c'), Some(t)) => {
                    self.cont = if matches!(&s[2..], "-1" | "0") { None } else { Some(t) };
                    "OK".into()
                }
                _ => "E01".into(),
            },
            Some(b'T') => match self.thread(&s[1..]) {
                Some(_) => "OK".into(),
                None => "E01".into(),
            },
            Some(b's') => {
                if s.len() > 1 {
                    // an address to step from: not supported
                    "E01".into()
                } else {
                    let t = self.cont.unwrap_or(self.cur);
                    match self.t.step(t) {
                        Ok(()) => {
                            self.hit = None;
                            self.last = t;
                            self.cur = t;
                            self.stop_reply()
                        }
                        Err(m) => e(m),
                    }
                }
            }
            Some(b'c') => {
                if s.len() > 1 {
                    "E01".into()
                } else {
                    return Next::Run;
                }
            }
            Some(b'D') => {
                return Next::End(match self.t.detach() {
                    Ok(()) => "OK".into(),
                    Err(m) => e(m),
                })
            }
            Some(b'k') => return Next::End(String::new()),
            Some(b'v') if s.starts_with("vFlashErase:") => match addr_len(&s["vFlashErase:".len()..]) {
                Some((a, l)) => match self.t.flash_erase(a, l as u32) {
                    Ok(()) => "OK".into(),
                    Err(m) => e(m),
                },
                None => "E01".into(),
            },
            Some(b'v') if s.starts_with("vFlashWrite:") => {
                // vFlashWrite:ADDR:binary, the data after the second ':' in the raw bytes
                let head = "vFlashWrite:".len();
                match p[head..].iter().position(|&b| b == b':').and_then(|i| Some((num(&s[head..head + i])?, unescape(&p[head + i + 1..])))) {
                    Some((a, d)) => match self.t.flash_write(a, &d) {
                        Ok(()) => "OK".into(),
                        Err(m) => e(m),
                    },
                    None => "E01".into(),
                }
            }
            Some(b'v') if s == "vFlashDone" => match self.t.flash_done() {
                Ok(()) => "OK".into(),
                Err(m) => e(m),
            },
            Some(b'v') if s == "vCont?" => "vCont;c;C;s;S;t".into(),
            Some(b'v') if s.starts_with("vCont;") => return self.vcont(&s["vCont;".len()..]),
            Some(b'v') if s == "vStopped" => self.vstopped(),
            // vFile, vMustReplyEmpty and the rest: not supported
            Some(b'q') | Some(b'Q') => self.query(&s),
            _ => String::new(),
        };
        Next::Reply(r)
    }

    fn query(&mut self, s: &str) -> String {
        if s.starts_with("qSupported") {
            let map = if self.t.memory_map().is_some() { ";qXfer:memory-map:read+" } else { "" };
            let ns = if self.t.non_stop().is_ok() { ";QNonStop+" } else { "" };
            return format!("PacketSize=4000;qXfer:features:read+;QStartNoAckMode+{map}{ns}");
        }
        if let Some(v) = s.strip_prefix("QNonStop:") {
            return match v {
                "0" => {
                    self.non_stop = false;
                    self.stops.clear();
                    self.notifying = false;
                    "OK".into()
                }
                "1" => match self.t.non_stop() {
                    Ok(()) => {
                        self.non_stop = true;
                        "OK".into()
                    }
                    Err(m) => format!("E.{m}"),
                },
                _ => "E01".into(),
            };
        }
        if s == "QStartNoAckMode" {
            self.no_ack = true;
            return "OK".into();
        }
        if let Some(rest) = s.strip_prefix("qXfer:features:read:target.xml:") {
            return xfer(&target_xml(&self.arch), rest);
        }
        if let Some(rest) = s.strip_prefix("qXfer:memory-map:read::") {
            return match self.t.memory_map() {
                Some(m) => xfer(&m, rest),
                None => String::new(),
            };
        }
        if s == "qfThreadInfo" {
            return format!("m{}", (1..=self.t.threads()).map(|n| format!("{n:x}")).collect::<Vec<_>>().join(","));
        }
        if s == "qsThreadInfo" {
            return "l".into();
        }
        if s == "qC" {
            return format!("QC{:x}", self.cur + 1);
        }
        if s == "qAttached" {
            return "1".into();
        }
        if let Some(t) = s.strip_prefix("qThreadExtraInfo,") {
            return match self.thread(t) {
                Some(n) => hexs(self.t.thread_name(n).as_bytes()),
                None => "E01".into(),
            };
        }
        if let Some(h) = s.strip_prefix("qRcmd,") {
            let cmd = unhex(h).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            return match self.t.monitor(&cmd) {
                Ok(out) if out.is_empty() => "OK".into(),
                Ok(out) => hexs(out.as_bytes()),
                Err(m) => hexs(format!("{m}\n").as_bytes()),
            };
        }
        String::new()
    }

    fn say(&mut self, what: &str) {
        if let Some(l) = self.log.as_mut() {
            l(what);
        }
    }

    fn send<C: Conn>(&mut self, c: &mut C, body: &str) -> std::io::Result<()> {
        let sum = body.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        let pkt = format!("${body}#{sum:02x}");
        self.say(&format!("-> {}", if body.len() > 120 { format!("{}...", &body[..120]) } else { body.to_string() }));
        loop {
            c.write_all(pkt.as_bytes())?;
            c.flush()?;
            if self.no_ack {
                return Ok(());
            }
            // '+' or '-' (resend); anything else before it is dropped
            loop {
                let mut b = [0u8; 1];
                if c.read(&mut b)? == 0 {
                    return Err(std::io::Error::new(ErrorKind::UnexpectedEof, "gdb closed the connection"));
                }
                match b[0] {
                    b'+' => return Ok(()),
                    b'-' => break,
                    _ => {}
                }
            }
        }
    }

    /// The next packet's body, or a lone ^C as Err(None)
    fn recv<C: Conn>(&mut self, c: &mut C) -> std::io::Result<Result<Vec<u8>, ()>> {
        let mut b = [0u8; 1];
        loop {
            if c.read(&mut b)? == 0 {
                return Err(std::io::Error::new(ErrorKind::UnexpectedEof, "gdb closed the connection"));
            }
            match b[0] {
                b'$' => break,
                0x03 => return Ok(Err(())),
                _ => {}
            }
        }
        self.recv_body(c)
    }

    /// A packet's body once its '$' is read
    fn recv_body<C: Conn>(&mut self, c: &mut C) -> std::io::Result<Result<Vec<u8>, ()>> {
        let mut b = [0u8; 1];
        let mut body = Vec::new();
        loop {
            if c.read(&mut b)? == 0 {
                return Err(std::io::Error::new(ErrorKind::UnexpectedEof, "gdb closed the connection"));
            }
            if b[0] == b'#' {
                break;
            }
            body.push(b[0]);
        }
        let mut cs = [0u8; 2];
        c.read_exact(&mut cs)?;
        let want = u8::from_str_radix(std::str::from_utf8(&cs).unwrap_or("zz"), 16).ok();
        let got = body.iter().fold(0u8, |a, x| a.wrapping_add(*x));
        if !self.no_ack {
            c.write_all(if want == Some(got) { b"+" } else { b"-" })?;
            c.flush()?;
        }
        if want != Some(got) {
            return self.recv(c);
        }
        Ok(Ok(body))
    }

    /// `c`: everything running until a core stops or gdb sends ^C; then all halted
    fn run<C: Conn>(&mut self, c: &mut C) -> std::io::Result<String> {
        if let Err(m) = self.t.resume_all() {
            return Ok(format!("E.{m}"));
        }
        self.hit = None;
        loop {
            match self.t.stopped() {
                Ok(Some(t)) => {
                    self.last = t;
                    self.cur = t;
                    self.hit = self.t.stop_watch(t);
                    break;
                }
                Ok(None) => {}
                Err(m) => {
                    self.say(&format!("(polling: {m})"));
                }
            }
            if let Some(b) = c.poll_byte(self.poll)? {
                if b == 0x03 {
                    self.last = self.cur;
                    break;
                }
            }
        }
        if let Err(m) = self.t.halt_all() {
            self.say(&format!("(halting: {m})"));
        }
        Ok(self.stop_reply())
    }

    /// A notification (non-stop's %Stop): no ack either way
    fn notify<C: Conn>(&mut self, c: &mut C, body: &str) -> std::io::Result<()> {
        let sum = body.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        self.say(&format!("-> %{body}"));
        c.write_all(format!("%{body}#{sum:02x}").as_bytes())?;
        c.flush()
    }

    /// Serve one gdb connection until it detaches, kills or goes away
    pub fn serve<C: Conn>(&mut self, c: &mut C) -> std::io::Result<()> {
        loop {
            if self.non_stop {
                // between packets: a thread that stopped is announced, one at a time (gdb drains with vStopped)
                if !self.notifying {
                    if self.running.iter().enumerate().any(|(t, &r)| r && self.t.can_stop(t)) {
                        self.poll_stops();
                    }
                    if let Some(r) = self.stops.front().cloned() {
                        self.notifying = true;
                        self.notify(c, &format!("Stop:{r}"))?;
                    }
                }
                match c.poll_byte(self.poll)? {
                    Some(b'$') => {}
                    // ^C in non-stop: gdb sends vCont;t instead, so it's dropped, as stray acks are
                    Some(_) | None => continue,
                }
            }
            let p = match if self.non_stop { self.recv_body(c)? } else { self.recv(c)? } {
                Ok(p) => p,
                // ^C while halted: say where it is
                Err(()) => {
                    let r = self.stop_reply();
                    self.send(c, &r)?;
                    continue;
                }
            };
            self.say(&format!("<- {}", String::from_utf8_lossy(&p)));
            match self.handle(&p) {
                Next::Reply(r) => self.send(c, &r)?,
                Next::Run => {
                    let r = self.run(c)?;
                    self.send(c, &r)?;
                }
                Next::End(r) => {
                    self.send(c, &r)?;
                    // what gdb still sends (a vStopped for a stop it hadn't taken, an ack) answered until it
                    // closes or is quiet for 200 ms: closing on unread bytes resets the connection (GC2 run c), and
                    // a vStopped left unanswered has gdb call the detach a closed connection (run d, 2026-12-07)
                    for _ in 0..50 {
                        match c.poll_byte(Duration::from_millis(200)) {
                            Ok(Some(b'$')) => match self.recv_body(c) {
                                Ok(Ok(p)) => {
                                    self.say(&format!("<- {} (after the detach)", String::from_utf8_lossy(&p)));
                                    if let Next::Reply(r) = self.handle(&p) {
                                        if self.send(c, &r).is_err() {
                                            break;
                                        }
                                    }
                                }
                                _ => break,
                            },
                            Ok(Some(_)) => {}
                            _ => break,
                        }
                    }
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Mock {
        regs: [[u32; NREGS]; 2],
        mem: BTreeMap<u32, u8>,
        breaks: Vec<u32>,
        running: bool,
        /// stopped() answers from here while running
        stops: VecDeque<Option<usize>>,
        calls: Vec<String>,
        watch: bool,
        watches: Vec<(u8, u32)>,
        /// thread 2 can't be stopped (a read-only Core1), and non-stop is offered
        ro1: bool,
    }

    impl Default for Mock {
        fn default() -> Mock {
            Mock { regs: [[0; NREGS]; 2], mem: BTreeMap::new(), breaks: vec![], running: false, stops: VecDeque::new(), calls: vec![], watch: false, watches: vec![], ro1: false }
        }
    }

    impl Target for Mock {
        fn threads(&self) -> usize {
            2
        }
        fn halt_all(&mut self) -> Result<(), String> {
            self.running = false;
            self.calls.push("halt_all".into());
            Ok(())
        }
        fn resume_all(&mut self) -> Result<(), String> {
            self.running = true;
            self.calls.push("resume_all".into());
            Ok(())
        }
        fn stopped(&mut self) -> Result<Option<usize>, String> {
            Ok(self.stops.pop_front().flatten())
        }
        fn step(&mut self, t: usize) -> Result<(), String> {
            self.regs[t][REG_PC] += 4;
            self.calls.push(format!("step {t}"));
            Ok(())
        }
        fn read_regs(&mut self, t: usize) -> Result<[u32; NREGS], String> {
            Ok(self.regs[t])
        }
        fn write_reg(&mut self, t: usize, n: usize, v: u32) -> Result<(), String> {
            if n == REG_MSR {
                return Err("msr: read-only here".into());
            }
            self.regs[t][n] = v;
            Ok(())
        }
        fn read_mem(&mut self, _t: usize, a: u32, l: usize) -> Result<Vec<u8>, String> {
            Ok((0..l as u32).map(|i| *self.mem.get(&(a + i)).unwrap_or(&0)).collect())
        }
        fn write_mem(&mut self, _t: usize, a: u32, d: &[u8]) -> Result<(), String> {
            for (i, b) in d.iter().enumerate() {
                self.mem.insert(a + i as u32, *b);
            }
            Ok(())
        }
        fn set_break(&mut self, a: u32) -> Result<(), String> {
            self.breaks.push(a);
            Ok(())
        }
        fn clear_break(&mut self, a: u32) -> Result<(), String> {
            self.breaks.retain(|&b| b != a);
            Ok(())
        }
        fn set_watch(&mut self, k: u8, a: u32, l: u32) -> Option<Result<(), String>> {
            if !self.watch {
                return None;
            }
            if l > 4 {
                return Some(Err("4 bytes at most".into()));
            }
            self.watches.push((k, a));
            Some(Ok(()))
        }
        fn clear_watch(&mut self, k: u8, a: u32, _l: u32) -> Option<Result<(), String>> {
            if !self.watch {
                return None;
            }
            self.watches.retain(|&w| w != (k, a));
            Some(Ok(()))
        }
        fn stop_watch(&mut self, _t: usize) -> Option<(u8, u32)> {
            self.watches.first().copied()
        }
        fn non_stop(&self) -> Result<(), String> {
            if self.ro1 { Ok(()) } else { Err("all-stop only".into()) }
        }
        fn can_stop(&self, t: usize) -> bool {
            !(self.ro1 && t == 1)
        }
        fn resume_thread(&mut self, t: usize) -> Result<(), String> {
            self.calls.push(format!("resume {t}"));
            Ok(())
        }
        fn halt_thread(&mut self, t: usize) -> Result<(), String> {
            self.calls.push(format!("halt {t}"));
            Ok(())
        }
        fn thread_halted(&mut self, t: usize) -> Result<bool, String> {
            Ok(self.stops.pop_front().flatten() == Some(t))
        }
    }

    fn reply(s: &mut Session<Mock>, p: &str) -> String {
        match s.handle(p.as_bytes()) {
            Next::Reply(r) | Next::End(r) => r,
            Next::Run => "<run>".into(),
        }
    }

    #[test]
    fn registers_threads_memory() {
        let mut m = Mock::default();
        m.regs[0][REG_PC] = 0x4000_0100;
        m.regs[1][REG_PC] = 0x4000_0200;
        m.regs[1][3] = 0xDEAD_BEEF;
        let mut s = Session::new(m, "powerpc:vle");
        assert_eq!(reply(&mut s, "qfThreadInfo"), "m1,2");
        assert_eq!(reply(&mut s, "qsThreadInfo"), "l");
        let g = reply(&mut s, "g");
        assert_eq!(g.len(), NREGS * 8);
        assert_eq!(&g[REG_PC * 8..REG_PC * 8 + 8], "40000100");
        assert_eq!(reply(&mut s, "Hg2"), "OK");
        assert_eq!(reply(&mut s, "p3"), "deadbeef");
        assert_eq!(reply(&mut s, "p40"), "40000200");
        // 32 is f0 in gdb's numbering, which there isn't
        assert_eq!(reply(&mut s, "p20"), "E01");
        assert_eq!(reply(&mut s, "P3=00000001"), "OK");
        assert_eq!(s.t.regs[1][3], 1);
        assert!(reply(&mut s, "P41=00000001").starts_with("E."));
        assert_eq!(reply(&mut s, "Hg3"), "E01");
        assert_eq!(reply(&mut s, "M40000000,4:01020304"), "OK");
        assert_eq!(reply(&mut s, "m40000001,2"), "0203");
        // X with an escaped '#' (0x23 -> 0x7d 0x03)
        let mut x = b"X40000010,2:".to_vec();
        x.extend_from_slice(&[0x7d, 0x03, 0x41]);
        assert!(matches!(s.handle(&x), Next::Reply(ref r) if r == "OK"));
        assert_eq!(reply(&mut s, "m40000010,2"), "2341");
    }

    #[test]
    fn breaks_step_run_and_xml() {
        let mut s = Session::new(Mock::default(), "powerpc:vle");
        assert_eq!(reply(&mut s, "Z0,4000a000,2"), "OK");
        assert_eq!(reply(&mut s, "Z1,4000a010,4"), "OK");
        assert_eq!(reply(&mut s, "z0,4000a000,2"), "OK");
        assert_eq!(s.t.breaks, vec![0x4000_a010]);
        assert_eq!(reply(&mut s, "Hg2"), "OK");
        assert_eq!(reply(&mut s, "s"), "T05thread:2;");
        // gdb picks the stepping thread with Hc
        assert_eq!(reply(&mut s, "Hc1"), "OK");
        assert_eq!(reply(&mut s, "s"), "T05thread:1;");
        assert_eq!(reply(&mut s, "Hc-1"), "OK");
        assert_eq!(reply(&mut s, "Hg2"), "OK");
        assert_eq!(reply(&mut s, "s"), "T05thread:2;");
        assert_eq!(s.t.calls, vec!["step 1", "step 0", "step 1"]);
        assert_eq!(reply(&mut s, "c"), "<run>");
        let x = reply(&mut s, "qXfer:features:read:target.xml:0,4000");
        assert!(x.starts_with("l<?xml") && x.contains("powerpc:vle") && x.contains("name=\"xer\""));
        let part = reply(&mut s, "qXfer:features:read:target.xml:0,10");
        assert!(part.starts_with('m') && part.len() == 17);
    }

    #[test]
    fn watchpoints() {
        // a target without them: the empty reply, as before
        let mut s = Session::new(Mock::default(), "powerpc:vle");
        assert_eq!(reply(&mut s, "Z3,40000000,4"), "");
        let mut m = Mock { watch: true, ..Mock::default() };
        m.stops.push_back(Some(0));
        let mut s = Session::new(m, "powerpc:vle");
        assert_eq!(reply(&mut s, "Z2,40001000,4"), "OK");
        assert!(reply(&mut s, "Z3,40002000,8").starts_with("E."));
        let mut p = Pipe { inp: VecDeque::new(), out: vec![], ns: false };
        assert_eq!(s.run(&mut p).unwrap(), "T05watch:40001000;thread:1;");
        assert_eq!(reply(&mut s, "?"), "T05watch:40001000;thread:1;");
        // a step's stop isn't the watchpoint's
        assert_eq!(reply(&mut s, "s"), "T05thread:1;");
        assert_eq!(reply(&mut s, "z2,40001000,4"), "OK");
        assert!(s.t.watches.is_empty());
        assert_eq!(reply(&mut s, "Z4,40003000,4"), "OK");
        s.t.stops.push_back(Some(0));
        assert_eq!(s.run(&mut p).unwrap(), "T05awatch:40003000;thread:1;");
        s.t.watches = vec![(3, 0x4000_3004)];
        s.t.stops.push_back(Some(0));
        assert_eq!(s.run(&mut p).unwrap(), "T05rwatch:40003004;thread:1;");
    }

    #[test]
    fn a_refusing_session_says_why() {
        let mut s = Session::new(Mock::default(), "powerpc:vle");
        s.refuse = Some("Core1 is held in reset".into());
        assert_eq!(reply(&mut s, "qSupported:multiprocess+"), "E.Core1 is held in reset");
        assert_eq!(reply(&mut s, "?"), "W00");
        assert_eq!(reply(&mut s, "g"), "");
        assert_eq!(reply(&mut s, "qfThreadInfo"), "");
        assert_eq!(reply(&mut s, "D"), "OK");
        assert!(s.t.calls.is_empty());
    }

    /// A byte pipe: what gdb sends queued up front, what the server writes kept. `ns`: the non-stop loop polls for
    /// every byte, so the pipe hands over whatever is next (and EOF when empty)
    struct Pipe {
        inp: VecDeque<u8>,
        out: Vec<u8>,
        ns: bool,
    }
    impl Read for Pipe {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            match self.inp.pop_front() {
                Some(x) => {
                    b[0] = x;
                    Ok(1)
                }
                None => Ok(0),
            }
        }
    }
    impl Write for Pipe {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.out.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Conn for Pipe {
        fn poll_byte(&mut self, _d: Duration) -> std::io::Result<Option<u8>> {
            if self.ns {
                return match self.inp.pop_front() {
                    Some(b) => Ok(Some(b)),
                    None => Err(std::io::Error::new(ErrorKind::UnexpectedEof, "gdb went")),
                };
            }
            // a '$' starts gdb's next packet: not a ^C, and not ours to take
            match self.inp.front() {
                Some(0x03) => Ok(self.inp.pop_front()),
                _ => Ok(None),
            }
        }
    }

    fn pkt(body: &str) -> String {
        format!("${body}#{:02x}", body.bytes().fold(0u8, |a, b| a.wrapping_add(b)))
    }

    #[test]
    fn framing_continue_until_core1_stops() {
        let m = Mock { stops: [None, None, Some(1)].into_iter().collect(), ..Default::default() };
        let mut s = Session::new(m, "powerpc:vle");
        // gdb: c, its ack for the stop reply, D, ack
        let mut inp = pkt("c");
        inp += "+";
        inp += &pkt("D");
        inp += "+";
        let mut p = Pipe { inp: inp.bytes().collect(), out: vec![], ns: false };
        s.serve(&mut p).unwrap();
        let out = String::from_utf8(p.out).unwrap();
        assert_eq!(out, format!("+{}+{}", pkt("T05thread:2;"), pkt("OK")));
        assert_eq!(s.t.calls, vec!["resume_all", "halt_all", "resume_all"]);
    }

    #[test]
    fn framing_ctrl_c_and_bad_checksum() {
        let mut s = Session::new(Mock::default(), "powerpc:vle");
        let mut inp = String::from("$qC#00");
        inp += &pkt("qC");
        inp += "+";
        inp += &pkt("c");
        inp += "\x03+";
        inp += &pkt("k");
        inp += "+";
        let mut p = Pipe { inp: inp.bytes().collect(), out: vec![], ns: false };
        s.serve(&mut p).unwrap();
        let out = String::from_utf8(p.out).unwrap();
        assert_eq!(out, format!("-+{}+{}+{}", pkt("QC1"), pkt("T05thread:1;"), pkt("")));
    }

    #[test]
    fn vcont_in_all_stop() {
        let mut s = Session::new(Mock::default(), "powerpc:vle");
        assert_eq!(reply(&mut s, "vCont?"), "vCont;c;C;s;S;t");
        assert_eq!(reply(&mut s, "vCont;s:2;c"), "T05thread:2;");
        assert_eq!(reply(&mut s, "vCont;S05:1"), "T05thread:1;");
        assert_eq!(s.t.calls, vec!["step 1", "step 0"]);
        assert_eq!(reply(&mut s, "vCont;c"), "<run>");
        assert_eq!(reply(&mut s, "vCont;C05:-1"), "<run>");
        // t is non-stop's; an unknown action or thread is an error
        assert_eq!(reply(&mut s, "vCont;t:1"), "E01");
        assert_eq!(reply(&mut s, "vCont;x"), "E01");
        assert_eq!(reply(&mut s, "vCont;s:9"), "E01");
        // QNonStop refused where the target doesn't offer it
        assert!(!reply(&mut s, "qSupported:multiprocess+").contains("QNonStop"));
        assert_eq!(reply(&mut s, "QNonStop:1"), "E.all-stop only");
    }

    #[test]
    fn non_stop_core1_always_running() {
        let mut s = Session::new(Mock { ro1: true, ..Mock::default() }, "powerpc:vle");
        assert!(reply(&mut s, "qSupported:multiprocess+").contains(";QNonStop+"));
        assert_eq!(reply(&mut s, "QNonStop:1"), "OK");
        // Core0 stopped (its stop the reply, nothing more by vStopped); Core1 running, so no stop for it
        assert_eq!(reply(&mut s, "?"), "T05thread:1;");
        assert_eq!(reply(&mut s, "vStopped"), "OK");
        assert_eq!(reply(&mut s, "vCont;c:1"), "OK");
        assert_eq!(s.t.calls, vec!["resume 0"]);
        // a running thread's registers aren't there; Core1's (read-only) are
        assert_eq!(reply(&mut s, "g"), "E.thread 1 is running");
        assert_eq!(reply(&mut s, "M40000000,1:00"), "E.thread 1 is running");
        assert_eq!(reply(&mut s, "Hg2"), "OK");
        assert_eq!(reply(&mut s, "g").len(), NREGS * 8);
        // stop everything: Core0 halts (T00, asked for); Core1 can't, so it gets the stop reply gdb waits for and
        // isn't touched
        assert_eq!(reply(&mut s, "Hg1"), "OK");
        assert_eq!(reply(&mut s, "vCont;t"), "OK");
        assert_eq!(s.t.calls, vec!["resume 0", "halt 0"]);
        assert_eq!(s.stops, ["T00thread:1;", "T00thread:2;"]);
        // already stopped: no second stop
        assert_eq!(reply(&mut s, "vCont;t:1"), "OK");
        assert_eq!(s.stops.len(), 2);
        // gdb resumes Core1's view: nothing called
        assert_eq!(reply(&mut s, "vCont;c:2"), "OK");
        assert_eq!(s.t.calls, vec!["resume 0", "halt 0"]);
        // a step on Core1 is the target's refusal; on Core0 it's a T05
        s.stops.clear();
        assert_eq!(reply(&mut s, "vCont;s:1"), "OK");
        assert_eq!(s.stops, ["T05thread:1;"]);
        assert_eq!(reply(&mut s, "QNonStop:0"), "OK");
        assert!(s.stops.is_empty());
    }

    #[test]
    fn framing_non_stop_stop_notification() {
        let m = Mock { ro1: true, stops: [Some(0)].into_iter().collect(), ..Mock::default() };
        let mut s = Session::new(m, "powerpc:vle");
        let mut inp = pkt("QNonStop:1");
        inp += "+";
        inp += &pkt("vCont;c:1");
        inp += "+";
        inp += &pkt("vStopped");
        inp += "+";
        inp += &pkt("D");
        inp += "+";
        let mut p = Pipe { inp: inp.bytes().collect(), out: vec![], ns: true };
        s.serve(&mut p).unwrap();
        let out = String::from_utf8(p.out).unwrap();
        let note = "Stop:T05thread:1;";
        let sum = note.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        assert_eq!(out, format!("+{}+{}%{note}#{sum:02x}+{}+{}", pkt("OK"), pkt("OK"), pkt("OK"), pkt("OK")));
        // D: detach resumes everything
        assert_eq!(s.t.calls, vec!["resume 0", "resume_all"]);
    }
}
