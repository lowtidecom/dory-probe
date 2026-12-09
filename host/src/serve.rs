//! `dory serve`: a session over JSON lines (dulse-design docs/148 §148.2 item 3). It holds the probe open, so the
//! clock `--khz auto` picks is checked once, a halt stays a halt, and the breakpoints are the session's. `dory mcp`
//! (mcp.rs) is a thin layer over the same [`Session`], and dulsec can hold one too.
//!
//! One request a line on stdin, one answer a line on stdout:
//!
//! ```text
//! {"id": 1, "command": "peek", "args": {"addr": "0x20000010"}}
//! {"id": 1, "ok": true, "command": "peek", "probe": "D63A..", "part": null, "level": "debug", "result": {..}, ..}
//! ```
//!
//! `args` is an object (an argument by its name in `dory COMMAND --help`, any case, with or without `--`; a flag is
//! `true`; a number can be a JSON number or a string with the one rule, hex with 0x) or a list of the command
//! line's words. `{"command": "session"}` answers with the session's standing facts. The first line the session
//! writes, before any request, has them too: they are said once there, not repeated in each answer.
//!
//! A long command (watch, capture, sample, uart read) also sends what it sees as it sees it, as event lines with the
//! request's id, before its answer (which still has all of it):
//!
//! ```text
//! {"id": 4, "event": {"kind": "sample", "t_s": 0.001, "values": ["0x00000001"]}}
//! ```
//!
//! `"lines": true` in a request runs the command as a person would see it: the lines the command line prints come as
//! events as they are printed (`{"id": 4, "event": {"kind": "line", "stderr": false, "text": ".."}}`), and the
//! answer adds them all as `lines` with the command line's exit code as `exit`. The page's console (dulse-design
//! docs/152) runs this way, and its check compares these lines with the native `dory`'s.
//!
//! `{"cancel": true}` (or `{"cancel": ID}`) stops the request that is running, as Ctrl-C does at a terminal: a
//! watch, capture, profile or uart read ends early and answers with what it had. Nothing running: nothing to do,
//! and no answer.
//!
//! The UART tap is on from the session's start to its end (on firmware with it), and every byte it hears, during a
//! request or between them, is kept on the host: `uart read --since "session start"` gives all of it.

use crate::cli::{self, Bench, Cmd, Ctx, Fail, Level};
use serde_json::{json, Map, Value};
use std::io::Write;
use crate::clock::Instant;

/// The level a session runs at: the lower of the probe's lock and `--max-level`
pub fn lock_to_cli(l: crate::lock::Level) -> Level {
    match l {
        crate::lock::Level::Inspect => Level::Inspect,
        crate::lock::Level::Pintest => Level::Pintest,
        crate::lock::Level::Debug => Level::Debug,
        crate::lock::Level::Full => Level::Full,
    }
}

pub fn parse_level(s: &str) -> Option<Level> {
    crate::lock::Level::parse(s).map(lock_to_cli)
}

/// Which core the session's tools talk to (the MCP tools have one name for both)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Core {
    CortexM,
    E200,
}

impl Core {
    pub fn name(self) -> &'static str {
        match self {
            Core::CortexM => "cortex-m",
            Core::E200 => "e200",
        }
    }
}

pub struct Session {
    bench: Option<Bench>,
    table: &'static [Cmd],
    /// The level the probe's lock reported when the session started; None: firmware without the lock (all of it
    /// allowed, as full)
    pub probe_level: Option<Level>,
    /// `--max-level`: the session never goes above it, whatever the probe allows
    pub max_level: Level,
    pub core: Core,
    /// Requests answered
    pub requests: u32,
    /// The probe's refusal counter, read before each command when the probe is below full
    refusals: Option<u32>,
    /// Why the probe's lock couldn't be read, if it couldn't
    lock_note: Option<String>,
    /// The session's UART tap, in words (on, or why not)
    tap_note: String,
    /// Where the session's own lines go as they happen (event lines, MCP notifications): serve and mcp write them
    /// to stdout; none, and events go nowhere
    pub out: Option<std::rc::Rc<dyn Fn(Value)>>,
    /// Where the request being run sends its events (set per request by [`Session::handle`] or the MCP layer)
    pub events: Option<std::rc::Rc<dyn Fn(Value)>>,
}

/// The UART tap a session keeps on: both ports, at 115200 until a `uart` command says another baud
pub const SESSION_TAP: (u8, [u32; 2]) = (0b11, [115_200, 115_200]);

/// Commands a session doesn't run: they'd start a session of their own
const NOT_IN_A_SESSION: &[&str] = &["serve", "mcp", "batch"];

/// Commands after which the clock the session kept is forgotten: the target's own clock may have changed
fn changes_clock(name: &str) -> bool {
    ["reset", "run-ram", "flash", "stub", "bootsel", "reboot", "e200 reset", "e200 run-ram", "e200 stub", "e200 load"].iter().any(|w| name == *w || name.starts_with(&format!("{w} ")) || name.starts_with("flash"))
}

impl Session {
    /// Open a session on a probe (or a fake bench) and read its lock. Nothing on the target is touched.
    pub fn open(table: &'static [Cmd], probe: Option<&str>, fake: Option<&str>, max_level: Level, core: Option<Core>) -> Result<Session, Fail> {
        let mut bench = Bench::session(probe, fake);
        let core = core.unwrap_or(if matches!(fake, Some("e200" | "e200z7" | "e200z7-c1reset" | "e200z7-sick" | "e200z7-ncf42" | "e200z7-ncf9" | "e200z7-vector" | "e200z7-intreset" | "e200z7-etpuoff" | "e200z7-sdmecc" | "e200z7-mpu" | "e200z7-mpu-all")) { Core::E200 } else { Core::CortexM });
        let mut link = bench.link_unchecked()?;
        let (probe_level, lock_note) = match crate::lock::usb::status(&mut *link) {
            Ok(s) => (s.level.map(lock_to_cli), Some(s.words())),
            Err(e) => (None, Some(format!("no lock on this probe's firmware ({e}): nothing refused by the probe"))),
        };
        drop(link);
        let tap_note = match bench.hold_tap(SESSION_TAP.0, SESSION_TAP.1) {
            Ok(()) => "the UART tap is on for the whole session (ports 0 and 1, 115200 until a uart command sets another baud), every byte kept on the host: uart read --since \"session start\" gives it all".to_string(),
            Err(e) => format!("no UART tap in this session ({e})"),
        };
        if let Some(serial) = bench.opened.clone() {
            holder::claim(&serial);
        }
        Ok(Session { bench: Some(bench), table, probe_level, max_level, core, requests: 0, refusals: None, lock_note, tap_note, out: None, events: None })
    }

    /// The level requests are checked against
    pub fn level(&self) -> Level {
        self.probe_level.unwrap_or(Level::Full).min(self.max_level)
    }

    pub fn probe(&self) -> Option<String> {
        self.bench.as_ref().and_then(|b| b.opened.clone())
    }

    /// The standing facts, in words once (docs/148 §148.2): the session's first line, `session`, MCP's instructions
    pub fn facts(&self) -> Value {
        let b = self.bench.as_ref().unwrap();
        let mut said = vec![];
        said.push(format!(
            "dory session on probe {}{}, core {}",
            b.opened.as_deref().unwrap_or("?"),
            b.fake_name().map(|f| format!(" (the simulated bench {f})")).unwrap_or_default(),
            self.core.name()
        ));
        if let Some(n) = &self.lock_note {
            said.push(format!("probe lock: {n}"));
        }
        if self.max_level < self.probe_level.unwrap_or(Level::Full) {
            said.push(format!("this session goes no higher than {} (--max-level): commands that need more are refused here, before the probe", self.max_level.name()));
        }
        said.push("the probe is held open for the session: the debug clock is checked once and kept, a halted core stays halted between requests, and breakpoints and watchpoints set in it stay set until cleared".into());
        said.push(self.tap_note.clone());
        said.push("long commands (watch, capture, sample, uart read) send events as they run, before their answer".into());
        said.push("no part file picked (part is null): parts come with docs/147".into());
        let left = if b.is_fake() { None } else { b.opened.as_deref().and_then(crate::pkg_cli::hold_file::read) };
        if let Some(l) = &left {
            if b.held.is_none() {
                said.push(format!("a pin hold (pkg take) that {} left is on file: the core may be halted with the ports' clocks on; pkg release puts it back", l["pid"].as_u64().map(|p| format!("process {p}")).unwrap_or("an earlier session".into())));
            }
        }
        json!({
            "probe": b.opened,
            "fake": b.fake_name(),
            "core": self.core.name(),
            "level": self.level().name(),
            "probe_level": self.probe_level.map(Level::name),
            "max_level": self.max_level.name(),
            "part": Value::Null,
            "clocks": b.clocks,
            "clock_checks": b.clock_checks,
            "flushes": b.flushes,
            "requests": self.requests,
            "uart_tap": b.tap.as_ref().map(|t| json!({"mask": t.mask, "baud": t.baud})),
            "pins_held": b.held.as_ref().map(|h| json!({"part": h.part_name()})),
            "left_hold": if b.held.is_none() { left } else { None },
            "said": said,
        })
    }

    /// The command line's words from a request's `args`
    pub fn argv(cmd: &'static Cmd, args: &Value) -> Result<Vec<String>, Fail> {
        // a JSON integer is a number whatever the argument: for an address it is said in decimal with 0d (a string
        // follows the command line's rule, so a bare-digit address string is refused as it is there)
        let typed = |v: &Value, is_addr: bool| -> Result<String, Fail> {
            match v {
                Value::String(s) => Ok(s.clone()),
                Value::Number(n) if n.is_u64() && is_addr => Ok(format!("0d{n}")),
                Value::Number(n) if n.is_u64() => Ok(n.to_string()),
                Value::Number(n) if n.is_f64() => Ok(n.to_string()),
                _ => Err(Fail::usage(format!("{v}: a value is a string or a number"))),
            }
        };
        let word = |v: &Value| typed(v, false);
        match args {
            Value::Null => Ok(vec![]),
            Value::Array(a) => a.iter().map(word).collect(),
            Value::Object(o) => {
                let mut pos: Vec<(usize, Vec<String>)> = vec![];
                let mut opts = vec![];
                let all: Vec<&cli::Arg> = cmd.all_args().collect();
                for (k, v) in o {
                    let key = crate::mcp::prop(k);
                    let (i, a) = all
                        .iter()
                        .enumerate()
                        .find(|(_, a)| crate::mcp::prop(a.name) == key)
                        .ok_or_else(|| Fail::usage(format!("dory {}: {k} is not an argument of this command", cmd.name())))?;
                    let vals: Vec<String> = match v {
                        Value::Bool(false) | Value::Null => continue,
                        Value::Bool(true) if a.how == cli::How::Flag => vec![],
                        Value::Bool(true) => return Err(Fail::usage(format!("dory {}: {k} takes a value", cmd.name()))),
                        Value::Array(xs) => xs.iter().map(|x| typed(x, a.ty == cli::Ty::Addr)).collect::<Result<_, _>>()?,
                        x => vec![typed(x, a.ty == cli::Ty::Addr)?],
                    };
                    if a.name.starts_with("--") {
                        if a.how == cli::How::Flag {
                            if !vals.is_empty() {
                                return Err(Fail::usage(format!("dory {}: {k} is a flag (true or false)", cmd.name())));
                            }
                            opts.push(a.name.to_string());
                        } else {
                            for x in vals {
                                opts.push(a.name.to_string());
                                opts.push(x);
                            }
                        }
                    } else {
                        pos.push((i, vals));
                    }
                }
                pos.sort_by_key(|p| p.0);
                // a positional left out before one given would shift the words
                let positional: Vec<usize> = all.iter().enumerate().filter(|(_, a)| !a.name.starts_with("--")).map(|(i, _)| i).collect();
                if let Some(last) = pos.last().map(|p| p.0) {
                    if let Some(gap) = positional.iter().find(|i| **i < last && !pos.iter().any(|p| p.0 == **i)) {
                        return Err(Fail::usage(format!("dory {}: {} is needed before {}", cmd.name(), all[*gap].name, all[last].name)));
                    }
                }
                let mut w: Vec<String> = pos.into_iter().flat_map(|p| p.1).collect();
                w.extend(opts);
                Ok(w)
            }
            _ => Err(Fail::usage("args is an object (by name) or a list of words")),
        }
    }

    /// Run one command of the table in the session; the answer is the result shape of docs/148 §148.2
    pub fn run(&mut self, command: &str, args: &Value) -> Value {
        self.run_with(command, args, false)
    }

    /// [`Session::run`], and with `lines` the command line's lines too: each as an event when printed, all of them
    /// in the answer's `lines`, and the command line's exit code as `exit`
    pub fn run_with(&mut self, command: &str, args: &Value, lines: bool) -> Value {
        if !lines {
            return self.run_inner(command, args, false);
        }
        let kept = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let events = self.events.clone();
        let k = kept.clone();
        let sink = std::rc::Rc::new(move |err: bool, line: &str| {
            k.borrow_mut().push(json!([err, line]));
            if let Some(f) = &events {
                f(json!({"kind": "line", "stderr": err, "text": line}));
            }
        });
        let mut v = cli::with_sink(sink, || self.run_inner(command, args, true));
        v["lines"] = Value::Array(kept.take());
        v
    }

    fn run_inner(&mut self, command: &str, args: &Value, lines: bool) -> Value {
        self.requests += 1;
        let t0 = Instant::now();
        let words: Vec<String> = command.split_whitespace().map(str::to_string).collect();
        let Some(cmd) = cli::find(self.table, &words).filter(|c| c.path.len() == words.len()) else {
            if lines {
                cli::emit(true, &format!("dory: {command} is not a command

{}", cli::usage_text(self.table)));
            }
            return json!({"ok": false, "command": command, "error": {"kind": "usage", "message": format!("{command} is not a command"), "hint": "dory commands"}, "exit": 2});
        };
        let parsed = self.check(cmd, args);
        // a line the parser refused: said as the command line says it, `usage:` and all
        let bad_line = matches!(&parsed, Err(e) if e.kind == "usage");
        if lines && bad_line {
            if let Err(e) = &parsed {
                cli::emit(true, &format!("{}
usage: {}", e.message, cmd.usage_line()));
            }
        }
        // a Ctrl-C, or the client's cancel, stops this request (interrupt.rs)
        let _armed = crate::interrupt::arm();
        let mut bench = self.bench.take().expect("one request at a time");
        bench.command_starts();
        let mut ctx = Ctx::new(cmd, !lines, parsed.as_ref().cloned().unwrap_or_default(), bench);
        ctx.level = self.probe_level.map(Level::name);
        ctx.events = self.events.clone();
        let r = match parsed {
            Err(e) => Err(e),
            Ok(_) => {
                // the probe's refusal counter before, when its lock refuses anything
                self.refusals = None;
                if self.probe_level.is_some_and(|l| l < Level::Full) {
                    if let Ok(mut l) = ctx.bench.link() {
                        self.refusals = crate::lock::usb::status(&mut *l).ok().map(|s| s.refusals);
                    }
                }
                let r = (cmd.run)(&mut ctx).map_err(|e| self.why_refused(&mut ctx, e));
                if r.is_ok() {
                    self.refused_meanwhile(&mut ctx);
                }
                r
            }
        };
        if r.is_err() {
            // a command that failed may have left an engine script running: the next one stops it first
            ctx.bench.settled = false;
        }
        let ms = t0.elapsed().as_millis() as u64;
        if changes_clock(&cmd.name()) || matches!(&r, Err(e) if e.kind == "wire_error" || e.kind == "timeout") {
            ctx.bench.forget_clocks();
        }
        // the level may have moved: the session follows the probe
        if cmd.path[0] == "lock" {
            if let Ok(mut l) = ctx.bench.link() {
                if let Ok(st) = crate::lock::usb::status(&mut *l) {
                    self.probe_level = st.level.map(lock_to_cli);
                    self.lock_note = Some(st.words());
                }
            }
        }
        let mut v = cli::envelope(&ctx, ms, r.as_ref().err());
        if lines {
            if let Err(e) = &r {
                if !bad_line {
                    cli::emit(true, &format!("dory {}: {}", cmd.name(), e.message));
                    if let Some(h) = &e.hint {
                        cli::emit(true, &format!("  ({h})"));
                    }
                }
            }
            v["exit"] = json!(r.as_ref().err().map_or(0, Fail::exit_code));
        }
        self.bench = Some(ctx.bench);
        v
    }

    /// The request's arguments parsed against the table, and its level against the session's
    fn check(&self, cmd: &'static Cmd, args: &Value) -> Result<std::collections::BTreeMap<&'static str, Vec<String>>, Fail> {
        if NOT_IN_A_SESSION.contains(&cmd.name().as_str()) {
            return Err(Fail::usage(format!("dory {} starts a session of its own: not in one", cmd.name())));
        }
        let argv = Self::argv(cmd, args)?;
        if let Some(w) = argv.iter().find(|w| ["--probe", "--fake"].contains(&w.as_str())) {
            return Err(Fail::usage(format!("{w}: the session's probe is set when it starts (dory serve {w} ..)")));
        }
        if argv.iter().any(|w| w == "--parts") {
            return Err(Fail::usage("--parts: the session's part files are set when it starts (dory serve --parts DIR)"));
        }
        let argv: Vec<String> = argv.into_iter().filter(|w| w != "--json").collect();
        if self.bench.as_ref().is_some_and(|b| b.held.is_some()) {
            if let Some(why) = crate::pkg_cli::breaks_hold(&cmd.name(), &argv) {
                return Err(Fail::new("refused_by_policy", format!("dory {}: the session holds the pins (pkg take), and {why}", cmd.name())).hint("pkg release first (the page's Release)"));
            }
        }
        let vals = cli::parse(cmd, &argv)?;
        let need = cmd.level_for(&vals);
        if need > self.level() {
            let by_session = self.max_level < self.probe_level.unwrap_or(Level::Full);
            let by = if by_session { "this session (--max-level)" } else { "the probe's lock" };
            return Err(Fail::new("refused_by_level", format!("dory {} needs level {}; {by} is at {}", cmd.name(), need.name(), self.level().name())).hint(if by_session {
                "start the session with a higher --max-level"
            } else {
                "dory lock status; raising the probe's level needs somebody at its button"
            }));
        }
        Ok(vals)
    }

    /// A command that failed while the probe's lock refused something: the lock's reason, as refused_by_level
    fn why_refused(&mut self, ctx: &mut Ctx, e: Fail) -> Fail {
        let Some(before) = self.refusals.take() else { return e };
        if e.kind == "usage" || e.kind == "refused_by_level" {
            return e;
        }
        let Ok(mut l) = ctx.bench.link() else { return e };
        match crate::lock::usb::status(&mut *l) {
            Ok(s) if s.refusals > before => Fail::new(
                "refused_by_level",
                format!("the probe's lock (level {}) refused it: {} (request {:#04x}, address {:#010x}); the command said: {}", s.level.map(|l| l.name()).unwrap_or("?"), crate::lock::reason_words(s.last_reason), s.last_request, s.last_addr, e.message),
            )
            .hint("dory lock status; raising the probe's level needs somebody at its button"),
            _ => e,
        }
    }

    /// A command that worked though the probe's lock refused part of it (check's JTAG stage at debug): one warning,
    /// since it bears on this result
    fn refused_meanwhile(&mut self, ctx: &mut Ctx) {
        let Some(before) = self.refusals.take() else { return };
        let Ok(mut l) = ctx.bench.link() else { return };
        if let Ok(s) = crate::lock::usb::status(&mut *l) {
            if s.refusals > before {
                ctx.warnings.push(format!(
                    "the probe's lock (level {}) refused {} request(s) during this; the last: {} (request {:#04x})",
                    s.level.map(|l| l.name()).unwrap_or("?"),
                    s.refusals - before,
                    crate::lock::reason_words(s.last_reason),
                    s.last_request
                ));
            }
        }
    }

    /// Between requests: what the probe sent meanwhile is taken (the tap's bytes into the session's buffer)
    pub fn idle(&mut self) {
        if let Some(b) = &mut self.bench {
            b.drain_tap();
        }
    }

    /// One request line: `{"id": .., "command": .., "args": ..}`; its events go to [`Session::out`] as event
    /// lines with its id
    pub fn handle(&mut self, line: &str) -> Value {
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "command": Value::Null, "error": {"kind": "usage", "message": format!("not a JSON request: {e}"), "hint": "{\"id\": 1, \"command\": \"scan\", \"args\": {}}"}}),
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        self.events = self.out.clone().map(|out| {
            let id = id.clone();
            std::rc::Rc::new(move |e: Value| out(json!({"id": id, "event": e}))) as std::rc::Rc<dyn Fn(Value)>
        });
        let mut v = match req.get("command").and_then(Value::as_str) {
            Some("session") => {
                self.requests += 1;
                json!({"ok": true, "command": "session", "result": self.facts()})
            }
            Some(c) => self.run_with(c, req.get("args").unwrap_or(&Value::Null), req.get("lines").and_then(Value::as_bool).unwrap_or(false)),
            None => json!({"ok": false, "command": Value::Null, "error": {"kind": "usage", "message": "a request needs \"command\"", "hint": "dory commands"}}),
        };
        self.events = None;
        if let Value::Object(m) = &mut v {
            let mut out = Map::new();
            out.insert("id".into(), id);
            out.extend(std::mem::take(m));
            *m = out;
        }
        v
    }
}

impl Session {
    /// The session ending (stdin closed, the socket gone, the page's disconnect): a hold it has (`pkg take`) is put
    /// back first. The answer, or None with no hold.
    pub fn end(&mut self) -> Option<Value> {
        if self.bench.as_ref().is_none_or(|b| b.held.is_none()) {
            return None;
        }
        self.events = None;
        let v = self.run("pkg release", &Value::Null);
        if v["ok"] != true {
            eprintln!("dory: the session's pin hold couldn't be put back as it ended: {}", v["error"]["message"]);
        }
        Some(v)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // not on the page: its dory_close isn't an export that can wait on WebUSB, so the page sends pkg release
        // itself before it closes (web/page/session.js)
        #[cfg(not(target_family = "wasm"))]
        self.end();
        if let Some(s) = self.probe() {
            holder::release(&s);
        }
    }
}

/// Which process holds a probe: a file per serial in the temp folder, so a second client's `probe_busy` can name it
#[cfg(not(target_family = "wasm"))]
pub mod holder {
    use std::path::PathBuf;

    fn path(serial: &str) -> PathBuf {
        crate::vfs::temp_dir().join(format!("dory-session-{}.pid", serial.chars().filter(char::is_ascii_alphanumeric).collect::<String>()))
    }

    pub fn claim(serial: &str) {
        let _ = std::fs::write(path(serial), std::process::id().to_string());
    }

    pub fn release(serial: &str) {
        if who(serial) == Some(std::process::id()) {
            let _ = std::fs::remove_file(path(serial));
        }
    }

    /// The process that said it holds this probe (it may have gone without saying so)
    pub fn who(serial: &str) -> Option<u32> {
        std::fs::read_to_string(path(serial)).ok()?.trim().parse().ok()
    }

    /// Any session's holder, when the serial isn't known
    pub fn any() -> Vec<(String, u32)> {
        let Ok(rd) = std::fs::read_dir(crate::vfs::temp_dir()) else { return vec![] };
        rd.flatten()
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                let s = n.strip_prefix("dory-session-")?.strip_suffix(".pid")?.to_string();
                let pid = who(&s)?;
                Some((s, pid))
            })
            .collect()
    }
}

/// The page has no temp folder and no process ids (std's panic on wasm32), and one page holds one probe anyway
#[cfg(target_family = "wasm")]
pub mod holder {
    pub fn claim(_serial: &str) {}
    pub fn release(_serial: &str) {}
    pub fn who(_serial: &str) -> Option<u32> {
        None
    }
    pub fn any() -> Vec<(String, u32)> {
        vec![]
    }
}

/// `dory serve`
pub fn cmd_serve(ctx: &mut Ctx) -> Result<(), Fail> {
    let (probe, fake, max, core) = session_args(ctx)?;
    if let Some(port) = ctx.num("--ws") {
        #[cfg(not(target_family = "wasm"))]
        return crate::ws::run(port as u16, crate::ws::Defaults { probe, fake, max, core, origins: ctx.all("--origin").iter().map(|s| s.to_string()).collect() });
        #[cfg(target_family = "wasm")]
        return Err(Fail::new("unsupported", format!("--ws {port}: the page is the other end of it")));
    }
    let mut s = Session::open(crate::commands::TABLE, probe.as_deref(), fake.as_deref(), max, core)?;
    s.out = Some(std::rc::Rc::new(|v: Value| write_line(&v)));
    write_line(&json!({"session": s.facts()}));
    each_line(&mut s, |s, line| {
        let v = s.handle(line);
        write_line(&v);
    })?;
    // stdin closed: the session ends (a pin hold put back), and the probe is let go. Nothing more on stdout.
    s.end();
    std::process::exit(0)
}

/// `dory batch`: command lines run one after another in one session (G9572), so the probe is opened, the clock
/// found and an MPC5777C's JCOMP raised once for all of them, not once a command (NCF 9, about 1 rise in 32, G9569)
#[cfg(not(target_family = "wasm"))]
pub fn cmd_batch(ctx: &mut Ctx) -> Result<(), Fail> {
    let (probe, fake, max, core) = session_args(ctx)?;
    let path = ctx.req("FILE").to_string();
    let text = if path == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(io)?;
        s
    } else {
        String::from_utf8(ctx.read_file(&path)?).map_err(|e| Fail::file(&path, e))?
    };
    let each: Vec<String> = ctx.get("--each").map(|e| e.split_whitespace().map(str::to_string).collect()).unwrap_or_default();
    let (keep_going, echo) = (ctx.flag("--keep-going"), ctx.flag("--echo"));
    let mut s = Session::open(crate::commands::TABLE, probe.as_deref(), fake.as_deref(), max, core)?;
    // straight out, not through cli::emit: inside a request that goes to the sink, which sends it here again
    s.events = Some(std::rc::Rc::new(|e: Value| {
        if e["kind"] == "line" {
            let l = e["text"].as_str().unwrap_or("");
            if e["stderr"] == true {
                eprintln!("{l}");
            } else {
                write_line_text(l);
            }
        }
    }));
    let mut failed: Option<(usize, String, Value)> = None;
    let mut ran = 0;
    // --json: each command's answer in the result's `answers`, nothing printed as it goes
    let mut answers = vec![];
    for (n, line) in text.lines().enumerate().map(|(i, l)| (i + 1, l.trim())) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        let words = if words[0] == "dory" { words[1..].to_vec() } else { words };
        if echo && !ctx.json {
            write_line_text(&format!("$ {}", words.join(" ")));
        }
        if words.first().is_some_and(|w| w == "sleep") {
            let secs: f64 = words.get(1).and_then(|w| w.parse().ok()).filter(|s: &f64| (0.0..=3600.0).contains(s)).ok_or_else(|| Fail::usage(format!("{path}:{n}: sleep SECONDS (0 to 3600)")))?;
            std::thread::sleep(std::time::Duration::from_secs_f64(secs));
            continue;
        }
        let Some(k) = (1..=words.len()).rev().find(|k| cli::find(s.table, &words[..*k]).is_some_and(|c| c.path.len() == *k)) else {
            return Err(Fail::usage(format!("{path}:{n}: {}: not a command", words[0])));
        };
        let mut args: Vec<String> = words[k..].to_vec();
        // --each's options, unless the line gives its own
        let mut i = 0;
        while i < each.len() {
            let has_value = each.get(i + 1).is_some_and(|v| !v.starts_with("--"));
            if !args.contains(&each[i]) {
                args.push(each[i].clone());
                if has_value {
                    args.push(each[i + 1].clone());
                }
            }
            i += if has_value { 2 } else { 1 };
        }
        let v = s.run_with(&words[..k].join(" "), &json!(args), !ctx.json);
        ran += 1;
        let bad = if ctx.json { v["ok"] != true } else { v["exit"] != 0 };
        if ctx.json {
            answers.push(json!({"line": n, "answer": v.clone()}));
        }
        if bad && failed.is_none() {
            failed = Some((n, words[..k].join(" "), v["error"].clone()));
            if !keep_going {
                break;
            }
        }
    }
    s.end();
    // the bench let go here: with --tap-release on any line, the pin too (unless the last command left a core halted)
    drop(s);
    ctx.put("commands", ran);
    if ctx.json {
        ctx.put("answers", answers);
    }
    match failed {
        None => Ok(()),
        Some((n, c, e)) => {
            let kind = e["kind"].as_str().and_then(|k| cli::KINDS.iter().find(|x| **x == k)).copied().unwrap_or("target_fault");
            Err(Fail::new(kind, format!("{path}:{n}: {c} failed{}", if keep_going { " (the rest ran: --keep-going)" } else { "; the rest not run" })))
        }
    }
}

#[cfg(target_family = "wasm")]
pub fn cmd_batch(_ctx: &mut Ctx) -> Result<(), Fail> {
    Err(Fail::new("unsupported", "batch: a command line's, not the page's"))
}

#[cfg(not(target_family = "wasm"))]
fn write_line_text(l: &str) {
    let out = std::io::stdout();
    let mut out = out.lock();
    let _ = writeln!(out, "{l}");
    let _ = out.flush();
}

/// One line on stdout, flushed (an answer, an event, a notification)
pub fn write_line(v: &Value) {
    let out = std::io::stdout();
    let mut out = out.lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

/// Each non-empty line of stdin to `f`; between lines (every 20 ms while none comes) the session's idle work, so
/// the UART tap's bytes are taken off the probe while the client is quiet
#[cfg(not(target_family = "wasm"))]
pub fn each_line(s: &mut Session, mut f: impl FnMut(&mut Session, &str)) -> Result<(), Fail> {
    use std::io::BufRead;
    use std::sync::mpsc::{channel, RecvTimeoutError};
    let (tx, rx) = channel::<std::io::Result<String>>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            // a cancel can't wait its turn: the request it stops is the one holding the main thread
            if line.as_deref().is_ok_and(is_cancel) {
                crate::interrupt::cancel();
                continue;
            }
            let end = line.is_err();
            if tx.send(line).is_err() || end {
                break;
            }
        }
    });
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(20)) {
            Ok(line) => {
                let line = line.map_err(io)?;
                if !line.trim().is_empty() {
                    f(s, &line);
                }
            }
            Err(RecvTimeoutError::Timeout) => s.idle(),
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

/// A client stopping the running request: serve's `{"cancel": ..}` with no command, or MCP's
/// `notifications/cancelled`
pub fn is_cancel(line: &str) -> bool {
    serde_json::from_str::<Value>(line).is_ok_and(|v| {
        (v.get("cancel").is_some_and(|c| c != &Value::Bool(false)) && v.get("command").is_none()) || v.get("method").and_then(Value::as_str) == Some("notifications/cancelled")
    })
}

/// No stdin on the page
#[cfg(target_family = "wasm")]
pub fn each_line(_s: &mut Session, _f: impl FnMut(&mut Session, &str)) -> Result<(), Fail> {
    Err(Fail::new("unsupported", "a session reads stdin: use the native dory"))
}

#[cfg(not(target_family = "wasm"))]
fn io(e: std::io::Error) -> Fail {
    Fail::new("unsupported", format!("stdin/stdout: {e}"))
}

/// `--probe`, `--fake`, `--max-level`, `--core` for serve and mcp
pub fn session_args(ctx: &Ctx) -> Result<(Option<String>, Option<String>, Level, Option<Core>), Fail> {
    let max = ctx.get("--max-level").map(|l| parse_level(l).expect("checked by the parser")).unwrap_or(Level::Full);
    let core = ctx.get("--core").map(|c| if c == "e200" { Core::E200 } else { Core::CortexM });
    Ok((ctx.get("--probe").map(str::to_string), ctx.get("--fake").map(str::to_string), max, core))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_by_name_become_the_command_line() {
        let t = crate::commands::TABLE;
        let peek = cli::find(t, &["peek".into()]).unwrap();
        assert_eq!(Session::argv(peek, &json!({"addr": "0x20000010", "khz": 4000})).unwrap(), vec!["0x20000010", "--khz", "4000"]);
        assert_eq!(Session::argv(peek, &json!({"ADDR": 536870928})).unwrap(), vec!["0d536870928"]);
        assert_eq!(Session::argv(peek, &json!({"ADDR": "40000000"})).unwrap(), vec!["40000000"], "a string: the parser refuses it");
        let reset = cli::find(t, &["reset".into()]).unwrap();
        assert_eq!(Session::argv(reset, &json!({"halt": true, "pin": false})).unwrap(), vec!["--halt"]);
        assert!(Session::argv(reset, &json!({"halt": "yes"})).is_err());
        assert!(Session::argv(reset, &json!({"nope": true})).is_err());
        let poke = cli::find(t, &["poke".into()]).unwrap();
        assert!(Session::argv(poke, &json!({"value": 1})).is_err(), "ADDR left out before VALUE");
        let watch = cli::find(t, &["watch".into()]).unwrap();
        assert_eq!(Session::argv(watch, &json!({"addr": ["0x1", "0x2"], "every_us": 500})).unwrap(), vec!["0x1", "0x2", "--every-us", "500"]);
    }

    /// G9572: whether the pin stays up at the end is the last command's call: a halt then a go leaves nothing kept,
    /// so a batch's --tap-release lets it go
    #[test]
    fn a_go_after_a_halt_drops_the_keep() {
        let mut s = Session::open(crate::commands::TABLE, None, Some("e200z7"), Level::Full, None).unwrap();
        let tap = json!(["--tap-enable", "GP8", "--khz", "1000"]);
        assert_eq!(s.run("e200 halt", &tap)["ok"], true);
        assert!(s.bench.as_ref().unwrap().tap_enable_keep, "a core left halted keeps the pin up");
        assert_eq!(s.run("e200 go", &json!(["--tap-enable", "GP8", "--khz", "1000", "--tap-release"]))["ok"], true);
        let b = s.bench.as_ref().unwrap();
        assert!(!b.tap_enable_keep && b.tap_release && b.tap_enable_on, "released when the session's bench goes");
    }

    #[test]
    fn a_halt_lasts_across_requests() {
        let mut s = Session::open(crate::commands::TABLE, None, Some("f4"), Level::Full, None).unwrap();
        let h = s.run("halt", &Value::Null);
        assert_eq!(h["ok"], true, "{h}");
        for _ in 0..3 {
            let w = s.run("why", &Value::Null);
            assert_eq!(w["ok"], true, "{w}");
            assert_eq!(w["result"]["state"], json!(["halted"]), "{w}");
        }
        assert_eq!(s.run("go", &Value::Null)["ok"], true);
        let w = s.run("why", &Value::Null);
        assert_ne!(w["result"]["state"], json!(["halted"]), "{w}");
    }

    #[test]
    fn bytes_that_come_between_requests_land_in_the_buffer() {
        let mut s = Session::open(crate::commands::TABLE, None, Some("f4"), Level::Full, None).unwrap();
        let buffered = |s: &Session| s.bench.as_ref().unwrap().tap.as_ref().expect("the fake has the tap").buf.borrow().since(0, 0);
        {
            // the UART's own loopback, and bytes sent with no one reading: the answer and the record wait on the
            // interface, as bytes from a target would while the client is quiet
            let mut d = s.bench.as_mut().unwrap().link().unwrap();
            d.request(&crate::uart_tap::loopback_request(0, true)).unwrap();
            d.send(&crate::uart_tap::send_request(0, b"between
")).unwrap();
        }
        assert!(buffered(&s).is_empty(), "nothing read off the interface yet");
        s.idle();
        let got = buffered(&s);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].data, b"between
");
        let v = s.run("uart read", &json!({"since": "session start"}));
        assert_eq!(v["result"]["text"], "between
", "{v}");
    }

    #[test]
    fn take_control_holds_across_requests_and_puts_back() {
        let mut s = Session::open(crate::commands::TABLE, None, Some("f4"), Level::Full, None).unwrap();
        let running = |s: &mut Session| s.run("why", &Value::Null)["result"]["state"] != json!(["halted"]);
        assert!(running(&mut s), "the fake f4 starts running");
        let t = s.run("pkg take", &Value::Null);
        assert_eq!(t["ok"], true, "{t}");
        assert_eq!(t["result"]["was_running"], true);
        assert!(!running(&mut s), "halted while held");
        assert_eq!(s.facts()["pins_held"]["part"], "stm32f42x", "{}", s.facts());
        // every pad read with the clocks on: none unknown
        let g = s.run("pkg get", &Value::Null);
        assert_eq!(g["result"]["in_hold"], true, "{g}");
        assert!(g["result"]["pads"].as_array().unwrap().iter().all(|p| p["mode"] != "unknown"), "{g}");
        // two sets, one hold: the first pin stays set through the second
        let a = s.run("pkg set", &json!(["PA9=high", "--allow", "PA9"]));
        assert_eq!(a["ok"], true, "{a}");
        assert_eq!(a["result"]["put_back"], false, "{a}");
        let b = s.run("pkg set", &json!(["PA10=low", "--allow", "PA10"]));
        assert_eq!(b["ok"], true, "{b}");
        let g = s.run("pkg get", &json!(["PA9", "PA10"]));
        let pad = |g: &Value, n: &str| g["result"]["pads"].as_array().unwrap().iter().find(|p| p["pin"] == n).cloned().unwrap();
        assert_eq!(pad(&g, "PA9")["mode"], "output", "{g}");
        assert_eq!(pad(&g, "PA9")["level"], 1, "{g}");
        assert_eq!(pad(&g, "PA10")["level"], 0, "{g}");
        // what would break the hold is refused, before the probe
        for (c, a) in [("go", Value::Null), ("pkg cross", json!(["PA9"])), ("pkg get", json!(["--via", "bs"])), ("bus spi", json!(["--jedec"]))] {
            let r = s.run(c, &a);
            assert_eq!(r["error"]["kind"], "refused_by_policy", "{c}: {r}");
        }
        assert!(!running(&mut s));
        let r = s.run("pkg release", &Value::Null);
        assert_eq!(r["result"]["released"], "session", "{r}");
        assert!(running(&mut s), "resumed");
        let g = s.run("pkg get", &json!(["PA9"]));
        assert_ne!(pad(&g, "PA9")["mode"], "output", "put back: {g}");
        assert_eq!(s.run("pkg release", &Value::Null)["result"]["released"], Value::Null, "nothing held");
        // a hold the session still has when it ends is put back
        assert_eq!(s.run("pkg take", &Value::Null)["ok"], true);
        let e = s.end().expect("a hold to put back");
        assert_eq!(e["result"]["released"], "session", "{e}");
        assert!(running(&mut s));
        assert!(s.end().is_none());
    }

    #[test]
    fn a_hold_left_by_a_dead_process_is_put_back_from_its_record() {
        let mut s = Session::open(crate::commands::TABLE, None, Some("f4"), Level::Full, None).unwrap();
        let t = s.run("pkg take", &Value::Null);
        assert_eq!(t["ok"], true, "{t}");
        assert_eq!(s.run("pkg set", &json!(["PA9=high", "--allow", "PA9"]))["ok"], true);
        // the process dies: its hold is gone, the part still halted with PA9 driven
        s.bench.as_mut().unwrap().held = None;
        let dir = crate::vfs::temp_dir().join(format!("dory-hold-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("left.json");
        std::fs::write(&f, t["result"]["record"].to_string()).unwrap();
        let r = s.run("pkg release", &json!(["--left", f.to_str().unwrap()]));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r["result"]["released"], "left", "{r}");
        assert_eq!(r["result"]["resumed"], true, "{r}");
        let g = s.run("pkg get", &json!(["PA9"]));
        assert_ne!(g["result"]["pads"][0]["mode"], "output", "{g}");
        assert_ne!(s.run("why", &Value::Null)["result"]["state"], json!(["halted"]));
    }

    #[test]
    fn the_e200_clock_check_runs_once_in_ten_requests() {
        let mut s = Session::open(crate::commands::TABLE, None, Some("e200"), Level::Full, None).unwrap();
        let reqs: [(&str, Value); 10] = [
            ("e200 id", Value::Null),
            ("e200 status", Value::Null),
            ("e200 halt", Value::Null),
            ("e200 regs", Value::Null),
            ("e200 step", Value::Null),
            ("e200 peek", json!({"addr": "0x40000000"})),
            ("e200 poke", json!({"addr": "0x40000000", "value": "0x12345678"})),
            ("e200 peek", json!({"addr": "0x40000000"})),
            ("e200 go", Value::Null),
            ("e200 status", Value::Null),
        ];
        for (c, a) in &reqs {
            let v = s.run(c, a);
            assert_eq!(v["ok"], true, "{c}: {v}");
        }
        let f = s.facts();
        assert_eq!(f["clock_checks"], 1, "{f}");
        assert_eq!(f["requests"], 10);
        // and the poke is there for the second peek: the session's target is one target
        let p = s.run("e200 peek", &json!({"addr": "0x40000000"}));
        assert_eq!(p["result"]["words"], json!(["0x12345678"]), "{p}");
    }
}
