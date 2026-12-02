//! `dory mcp`: an MCP server over stdio (dulse-design docs/148 §148.2 item 4), a thin layer over the session of
//! serve.rs. About a dozen tools by what somebody wants done (§148.9 Q1), each one or more commands of the table
//! (`op` picks which); their arguments, levels and annotations come from the table entries.
//!
//! - A tool, or an op of one, above the session's level isn't listed at all (the lower of the probe's lock and
//!   `--max-level`).
//! - `readOnlyHint`: every op at `inspect` or below and the tool doesn't move the target; `destructiveHint`: an op
//!   at `debug` or above. Hints to the client, they enforce nothing: the probe's lock and the session do.
//! - The session's standing facts (probe, level, part, what the session keeps) are the server's `instructions`,
//!   said once and not repeated in each result.
//! - No HTTP transport (§148.2: Origin checks and a login would be needed).
//!
//! `flash` is two calls (§148.5): op `plan` says what would be erased and programmed and gives the plan's hash, op
//! `commit` writes only with that hash and only if the plan still comes out the same (flash.rs). The hash is needed:
//! a commit without one is a usage error, so a client can't write without having seen a plan. On an e200 there is
//! no plan op yet (its plan reads the target's CRCs with the routine, which halts the core): op `write` plans and
//! writes in one call, as `dory flash` does there.

use crate::cli::{Arg, Cmd, Ctx, Fail, How, Level, Ty};
use crate::serve::{Core, Session};
use serde_json::{json, Map, Value};
#[cfg(not(target_family = "wasm"))]
use std::io::{BufRead, Write};

/// One MCP tool: (op, the command on a Cortex-M, on an e200). A tool with one op has op "".
pub struct Tool {
    pub name: &'static str,
    pub summary: &'static str,
    /// It moves the target (halts it, resets it, sends it bytes) even when every op is at `inspect`
    pub moves_target: bool,
    pub ops: &'static [(&'static str, Option<&'static str>, Option<&'static str>)],
}

const fn t(name: &'static str, summary: &'static str, moves_target: bool, ops: &'static [(&'static str, Option<&'static str>, Option<&'static str>)]) -> Tool {
    Tool { name, summary, moves_target, ops }
}

pub static TOOLS: &[Tool] = &[
    t("probes", "the probes attached (CMSIS-DAP and Dory), their firmware, and any Pico in BOOTSEL", false, &[("", Some("list"), Some("list"))]),
    t("lock_status", "the probe's lock: its level, what it refuses, the last thing it refused, how to raise it", false, &[("", Some("lock status"), Some("lock status"))]),
    t("doctor", "the wiring: pins, SWD and JTAG faults (swapped or moved wires), the speed sweep", true, &[("", Some("doctor"), Some("e200 doctor"))]),
    t("scan", "the JTAG chain and the SWD DP and APs, with no model", false, &[("", Some("scan"), Some("scan"))]),
    t("check", "a board's quick status with no test: the wire, the core, the pins, the boundary TAP", true, &[("", Some("check"), Some("check"))]),
    t("read_memory", "read the target's memory: a word, or a block of bytes", false, &[("word", Some("peek"), Some("e200 peek")), ("block", Some("read"), Some("e200 read"))]),
    t("regs", "the core's registers", true, &[("", Some("regs"), Some("e200 regs"))]),
    t(
        "run_control",
        "halt, resume, step, reset, why it stopped, wait for a halt, breakpoints and watchpoints",
        true,
        &[
            ("halt", Some("halt"), Some("e200 halt")),
            ("go", Some("go"), Some("e200 go")),
            ("step", Some("step"), Some("e200 step")),
            ("reset", Some("reset"), Some("e200 reset")),
            ("why", Some("why"), Some("e200 status")),
            ("wait", Some("cont"), Some("e200 wait")),
            ("breakpoint", Some("bp"), Some("e200 break")),
            ("watchpoint", Some("wp"), Some("e200 watchpoint")),
            ("breaks", None, Some("e200 breaks")),
            ("clear", None, Some("e200 clear")),
            ("set_pc", None, Some("e200 set-pc")),
        ],
    ),
    t("watch", "words watched while the core runs, or a write watchpoint's hits (pc, lr and the word)", true, &[("changes", Some("watch"), Some("e200 sample")), ("capture", Some("capture"), Some("e200 capture"))]),
    t("profile", "where the core spends its time: PC samples into a histogram", true, &[("", Some("profile"), Some("e200 profile"))]),
    t("faults", "a fault caught: the fault registers and the stacked frame", true, &[("", Some("faults"), Some("e200 faults"))]),
    t(
        "uart",
        "the target's UART through the probe's tap, with the probe's microsecond times: read, send, the boot log after a reset, the probe's own loopback",
        true,
        &[("read", Some("uart read"), Some("uart read")), ("send", Some("uart send"), Some("uart send")), ("reset_and_capture", Some("uart reset-capture"), Some("uart reset-capture")), ("selftest", Some("uart selftest"), Some("uart selftest"))],
    ),
    t("pins", "the pull pass and the walking test through the core (shorts, opens, held pins)", true, &[("", Some("pins"), None)]),
    t(
        "bscan",
        "boundary scan: SAMPLE, the register's length, the survey, a measured cell map, EXTEST by pin",
        true,
        &[("sample", Some("bs sample"), Some("bs sample")), ("length", Some("bs length"), Some("bs length")), ("survey", Some("bs survey"), Some("bs survey")), ("measure", Some("bs measure"), Some("bs measure")), ("drive", Some("bs drive"), Some("bs drive"))],
    ),
    t("write_memory", "write a word of the target's memory", true, &[("", Some("poke"), Some("e200 poke"))]),
    t("run_ram", "load an image into RAM and run it", true, &[("", Some("run-ram"), Some("e200 run-ram"))]),
    t("stub_call", "load a stub into RAM and call its exports in order; r0 of each", true, &[("", Some("stub"), Some("e200 stub"))]),
    t(
        "flash",
        "program the flash from the part file: on a Cortex-M plan first (what is erased and programmed, and the plan's hash), then commit with that hash; on an e200 write, which plans by the target's CRCs and checks as it goes",
        true,
        &[
            ("plan", Some("flash plan"), None),
            ("commit", Some("flash"), None),
            ("write", None, Some("flash")),
            ("verify", Some("flash verify"), Some("flash verify")),
            ("erase", Some("flash erase"), Some("flash erase")),
            ("crc", None, Some("flash crc")),
        ],
    ),
];

/// Arguments an op needs although its command takes them as options: (tool, op, argument)
const NEEDED: &[(&str, &str, &str)] = &[("flash", "commit", "commit")];

/// An argument's name as an MCP property: `--every-us` -> `every_us`, `ADDR` -> `addr`
pub fn prop(name: &str) -> String {
    name.trim_start_matches("--").chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

fn schema(a: &Arg) -> Value {
    let one = match a.ty {
        Ty::Num | Ty::Addr => json!({"type": ["integer", "string"]}),
        Ty::Float => json!({"type": "number"}),
        Ty::File | Ty::Text => json!({"type": "string"}),
        Ty::Khz => json!({"type": ["integer", "string"]}),
        Ty::Choice(c) => json!({"type": "string", "enum": c}),
    };
    let note = match a.ty {
        Ty::Num => "; a number, or a string: hex with 0x, decimal without",
        Ty::Addr => "; an address: a number, or a string with 0x (hex) or 0d (decimal); bare digits in a string are refused",
        Ty::File => "; a path on the computer running dory",
        _ => "",
    };
    let mut s = match a.how {
        How::Flag => json!({"type": "boolean"}),
        How::Many | How::PosMany | How::PosAny => json!({"type": "array", "items": one}),
        _ => one,
    };
    s["description"] = json!(format!("{}{note}", a.help));
    s
}

/// The command an op runs on this core
fn command(table: &'static [Cmd], op: &(&str, Option<&str>, Option<&str>), core: Core) -> Option<&'static Cmd> {
    let name = match core {
        Core::CortexM => op.1,
        Core::E200 => op.2,
    }?;
    let words: Vec<String> = name.split(' ').map(str::to_string).collect();
    crate::cli::find(table, &words).filter(|c| c.path.len() == words.len())
}

/// The ops of a tool a session at `level` on `core` can run, each with its command
fn ops(table: &'static [Cmd], tool: &Tool, core: Core, level: Level) -> Vec<(&'static str, &'static Cmd)> {
    tool.ops.iter().filter_map(|o| command(table, o, core).filter(|c| c.level <= level).map(|c| (o.0, c))).collect()
}

/// tools/list for a session at `level`: what can run there, and nothing else
pub fn list(table: &'static [Cmd], core: Core, level: Level) -> Vec<Value> {
    let mut out = vec![];
    for tool in TOOLS {
        let ops = ops(table, tool, core, level);
        if ops.is_empty() {
            continue;
        }
        let multi = tool.ops.len() > 1;
        let mut props: Map<String, Value> = Map::new();
        let mut by: Map<String, Value> = Map::new();
        let mut required: Vec<String> = vec![];
        let mut desc = format!("{}.", tool.summary);
        for (op, c) in &ops {
            if multi {
                desc.push_str(&format!("\n- op {op}: {} (dory {}; level {})", c.summary, c.name(), c.level.name()));
            } else {
                desc.push_str(&format!(" (dory {}; level {})", c.name(), c.level.name()));
            }
            for a in c.args {
                let p = prop(a.name);
                let s = schema(a);
                match props.get(&p) {
                    Some(old) if old.get("type") != s.get("type") || old.get("enum") != s.get("enum") => {
                        // two ops take it in different forms: say so, take either
                        let d = format!("{} | {}", old["description"].as_str().unwrap_or(""), a.help);
                        props.insert(p.clone(), json!({"description": d}));
                    }
                    Some(_) => {}
                    None => {
                        props.insert(p.clone(), s);
                    }
                }
                let e = by.entry(p.clone()).or_insert(json!([]));
                e.as_array_mut().unwrap().push(json!(op));
                if !multi && matches!(a.how, How::Pos | How::Need) {
                    required.push(p);
                }
            }
        }
        if multi {
            for (p, s) in props.iter_mut() {
                let used: Vec<String> = by[p].as_array().unwrap().iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
                if used.len() < ops.len() {
                    let d = format!("{} (op {})", s["description"].as_str().unwrap_or(""), used.join(", "));
                    s["description"] = json!(d);
                }
            }
            props.insert("op".into(), json!({"type": "string", "enum": ops.iter().map(|o| o.0).collect::<Vec<_>>(), "description": "what to do"}));
            required.insert(0, "op".into());
        }
        let max = ops.iter().map(|o| o.1.level).max().unwrap();
        out.push(json!({
            "name": tool.name,
            "description": desc,
            "inputSchema": {"type": "object", "properties": props, "required": required, "additionalProperties": false},
            "annotations": {
                "readOnlyHint": max <= Level::Inspect && !tool.moves_target,
                "destructiveHint": max >= Level::Debug,
                "idempotentHint": false,
                "openWorldHint": false,
            },
        }));
    }
    out
}

/// tools/call: the tool's op run in the session; the answer is the session's result shape
pub fn call(s: &mut Session, table: &'static [Cmd], name: &str, args: &Value) -> Result<Value, (i64, String)> {
    let tool = TOOLS.iter().find(|t| t.name == name).ok_or((-32602, format!("unknown tool: {name}")))?;
    let mut args = match args {
        Value::Object(m) => m.clone(),
        Value::Null => Map::new(),
        _ => return Err((-32602, "arguments is an object".into())),
    };
    let op = if tool.ops.len() > 1 {
        match args.remove("op") {
            Some(Value::String(o)) => o,
            _ => return Ok(result(&usage(name, &format!("op is needed: one of {}", tool.ops.iter().map(|o| o.0).collect::<Vec<_>>().join(", "))))),
        }
    } else {
        String::new()
    };
    let Some(o) = tool.ops.iter().find(|o| o.0 == op) else {
        return Ok(result(&usage(name, &format!("{op} is not an op of {name}"))));
    };
    let Some(cmd) = command(table, o, s.core) else {
        return Ok(result(&json!({"ok": false, "command": Value::Null, "error": {"kind": "unsupported", "message": format!("{name} {op}: not on a {} core", s.core.name()), "hint": Value::Null}})));
    };
    for (_, _, a) in NEEDED.iter().filter(|(t, o, _)| *t == name && *o == op) {
        if !args.contains_key(*a) {
            return Ok(result(&usage(name, &format!("op {op} needs {a}: the hash op plan gave"))));
        }
    }
    // the MCP property names back to the table's
    let mut by_name = Map::new();
    for (k, v) in args {
        let a = cmd.args.iter().find(|a| prop(a.name) == k);
        match a {
            Some(a) => {
                by_name.insert(a.name.to_string(), v);
            }
            None => return Ok(result(&usage(name, &format!("{k} is not an argument of {name}{}", if op.is_empty() { String::new() } else { format!(" op {op}") })))),
        }
    }
    let v = s.run(&cmd.name(), &Value::Object(by_name));
    Ok(result(&v))
}

fn usage(tool: &str, m: &str) -> Value {
    json!({"ok": false, "command": Value::Null, "error": {"kind": "usage", "message": format!("{tool}: {m}"), "hint": "tools/list has each tool's arguments"}})
}

/// A tool result: the result shape as text and as structured content; isError when it failed
fn result(v: &Value) -> Value {
    json!({
        "content": [{"type": "text", "text": v.to_string()}],
        "structuredContent": v,
        "isError": v["ok"] != json!(true),
    })
}

const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// One JSON-RPC message in, at most one out
pub fn handle(s: &mut Session, table: &'static [Cmd], msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    // a notification (no id) gets no answer
    let id = id?;
    let r: Result<Value, (i64, String)> = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(VERSIONS[0]);
            let v = if VERSIONS.contains(&asked) { asked } else { VERSIONS[0] };
            let said: Vec<String> = s.facts()["said"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
            Ok(json!({
                "protocolVersion": v,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "dory", "version": env!("CARGO_PKG_VERSION")},
                "instructions": format!("{}.\nEvery tool answers with one result shape: ok, result, findings, warnings, and on failure error.kind (usage, no_probe, probe_busy, no_target, wire_error, target_fault, timeout, refused_by_level, refused_by_policy, unsupported). Numbers are hex with 0x, decimal without.", said.join(".\n")),
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": list(table, s.core, s.level())})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            // a client that wants progress gives a token: each event of the call is a progress notification on it
            // (MCP sends none without one)
            let token = params.get("_meta").and_then(|m| m.get("progressToken")).cloned();
            s.events = match (token, s.out.clone()) {
                (Some(tok), Some(out)) => {
                    let n = std::cell::Cell::new(0u64);
                    Some(std::rc::Rc::new(move |e: Value| {
                        n.set(n.get() + 1);
                        out(json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": tok, "progress": n.get(), "message": e.to_string()}}));
                    }) as std::rc::Rc<dyn Fn(Value)>)
                }
                _ => None,
            };
            let r = call(s, table, name, params.get("arguments").unwrap_or(&Value::Null));
            s.events = None;
            r
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    };
    Some(match r {
        Ok(v) => json!({"jsonrpc": "2.0", "id": id, "result": v}),
        Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
    })
}

/// `dory mcp`
pub fn cmd_mcp(ctx: &mut Ctx) -> Result<(), Fail> {
    let (probe, fake, max, core) = crate::serve::session_args(ctx)?;
    let table = crate::commands::TABLE;
    let mut s = Session::open(table, probe.as_deref(), fake.as_deref(), max, core)?;
    s.out = Some(std::rc::Rc::new(|v: Value| crate::serve::write_line(&v)));
    crate::serve::each_line(&mut s, |s, line| {
        let answer = match serde_json::from_str::<Value>(line) {
            Ok(m) => handle(s, table, &m),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": Value::Null, "error": {"code": -32700, "message": format!("parse error: {e}")}})),
        };
        if let Some(a) = answer {
            crate::serve::write_line(&a);
        }
    })?;
    std::process::exit(0)
}

/// A small MCP client over stdio: starts a server process and talks JSON-RPC to it, one line each way. For the
/// tests, and for trying `dory mcp` on a bench with no agent (examples/mcp_client.rs). It changes no settings or
/// client configuration anywhere: the server is a child process and goes when the client does. Native only (a
/// process and a thread).
#[cfg(not(target_family = "wasm"))]
pub struct Client {
    child: std::process::Child,
    tx: std::process::ChildStdin,
    rx: std::sync::mpsc::Receiver<String>,
    next: i64,
    /// Lines from the server that answered no request (notifications: progress), in the order they came
    pub notes: Vec<Value>,
}

#[cfg(not(target_family = "wasm"))]
impl Client {
    /// Start `program args..` and initialize; the server's `initialize` result is kept in [`Client::server`]
    pub fn start(program: &std::path::Path, args: &[&str]) -> Result<(Client, Value), String> {
        use std::process::{Command, Stdio};
        let mut child = Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().map_err(|e| format!("{}: {e}", program.display()))?;
        let tx = child.stdin.take().unwrap();
        let out = child.stdout.take().unwrap();
        let (send, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if send.send(l).is_err() {
                    break;
                }
            }
        });
        let mut c = Client { child, tx, rx, next: 1, notes: vec![] };
        let init = c.request("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "dory-probe tests", "version": env!("CARGO_PKG_VERSION")}}), std::time::Duration::from_secs(30))?;
        c.notify("notifications/initialized", Value::Null)?;
        Ok((c, init))
    }

    fn line(&mut self, v: &Value) -> Result<(), String> {
        writeln!(self.tx, "{v}").and_then(|_| self.tx.flush()).map_err(|e| format!("to the server: {e}"))
    }

    pub fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        let mut m = json!({"jsonrpc": "2.0", "method": method});
        if !params.is_null() {
            m["params"] = params;
        }
        self.line(&m)
    }

    /// A request and its answer's `result` (Err with a JSON-RPC error, a line that isn't JSON, or no answer in time)
    pub fn request(&mut self, method: &str, params: Value, timeout: std::time::Duration) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        self.line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let end = crate::clock::Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(crate::clock::Instant::now());
            let l = self.rx.recv_timeout(left).map_err(|_| format!("{method}: no answer in {timeout:?}"))?;
            let m: Value = serde_json::from_str(&l).map_err(|e| format!("not JSON on the server's stdout ({e}): {l}"))?;
            if m.get("id") != Some(&json!(id)) {
                if m.get("id").is_none() {
                    self.notes.push(m);
                }
                continue;
            }
            if let Some(e) = m.get("error") {
                return Err(format!("{method}: {e}"));
            }
            return m.get("result").cloned().ok_or_else(|| format!("{method}: no result: {l}"));
        }
    }

    pub fn tools(&mut self) -> Result<Vec<Value>, String> {
        let r = self.request("tools/list", json!({}), std::time::Duration::from_secs(30))?;
        Ok(r["tools"].as_array().cloned().unwrap_or_default())
    }

    /// tools/call; the result shape (structuredContent)
    pub fn call(&mut self, tool: &str, args: Value, timeout: std::time::Duration) -> Result<Value, String> {
        let r = self.request("tools/call", json!({"name": tool, "arguments": args}), timeout)?;
        Ok(r["structuredContent"].clone())
    }

    /// Close stdin and wait for the server to go: its exit status
    pub fn finish(mut self) -> Result<std::process::ExitStatus, String> {
        drop(self.tx);
        self.child.wait().map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_op_names_a_command_of_the_table() {
        for tool in TOOLS {
            for o in tool.ops {
                for (core, name) in [(Core::CortexM, o.1), (Core::E200, o.2)] {
                    if let Some(n) = name {
                        assert!(command(crate::commands::TABLE, o, core).is_some(), "{} {}: {n}", tool.name, o.0);
                    }
                }
            }
        }
    }
}
