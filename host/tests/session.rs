//! `dory serve` and `dory mcp` as a client sees them: the binary on the fake benches, JSON lines on stdin and
//! stdout (dulse-design docs/148 §148.8 A2 and A3).

use dory_probe::mcp::Client;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

fn dory() -> std::path::PathBuf {
    env!("CARGO_BIN_EXE_dory").into()
}

/// `dory serve ARGS` fed `requests`, one a line: the session's first line and every answer
fn serve(args: &[&str], requests: &[Value]) -> (Value, Vec<Value>) {
    let (hello, lines) = serve_lines(args, requests, None);
    let answers: Vec<Value> = lines.into_iter().filter(|l| l.get("event").is_none()).collect();
    assert_eq!(answers.len(), requests.len(), "one answer a request");
    (hello, answers)
}

/// `dory serve ARGS` fed `requests`, with `pause` between them if given: the first line, then every line after it
/// in order, events and answers
fn serve_lines(args: &[&str], requests: &[Value], pause: Option<Duration>) -> (Value, Vec<Value>) {
    let mut c = Command::new(dory()).arg("serve").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut tx = c.stdin.take().unwrap();
    for r in requests {
        writeln!(tx, "{r}").unwrap();
        tx.flush().unwrap();
        if let Some(p) = pause {
            std::thread::sleep(p);
        }
    }
    drop(tx);
    let lines: Vec<Value> = BufReader::new(c.stdout.take().unwrap()).lines().map(|l| serde_json::from_str(&l.unwrap()).expect("every stdout line is JSON")).collect();
    assert!(c.wait().unwrap().success());
    let (hello, rest) = lines.split_first().unwrap();
    (hello.clone(), rest.to_vec())
}

#[test]
fn a_watch_in_a_session_sends_its_samples_as_events_before_its_answer() {
    let (_, lines) = serve_lines(
        &["--fake", "f4"],
        &[json!({"id": 1, "command": "capture", "args": {"addr": "0x20000010", "count": 3}}), json!({"id": 2, "command": "watch", "args": {"addr": "0x20000000", "seconds": 0.05}})],
        None,
    );
    let ids: Vec<(Value, bool)> = lines.iter().map(|l| (l["id"].clone(), l.get("event").is_some())).collect();
    for want in [1, 2] {
        let events: Vec<&Value> = lines.iter().filter(|l| l["id"] == want && l.get("event").is_some()).collect();
        let answer = lines.iter().position(|l| l["id"] == want && l.get("event").is_none()).expect("an answer");
        let last_event = lines.iter().rposition(|l| l["id"] == want && l.get("event").is_some());
        assert!(!events.is_empty(), "request {want}: no events: {ids:?}");
        assert!(last_event.unwrap() < answer, "request {want}: an event after its answer: {ids:?}");
        let a = &lines[answer];
        assert_eq!(a["ok"], true, "{a}");
        let (kind, all) = if want == 1 { ("hit", &a["result"]["hits"]) } else { ("sample", &a["result"]["changes"]) };
        assert_eq!(events.len(), all.as_array().unwrap().len(), "one event per item in the answer: {a}");
        assert!(events.iter().all(|e| e["event"]["kind"] == kind), "{events:?}");
    }
}

#[test]
fn the_sessions_uart_buffer_keeps_what_came_between_requests() {
    let (hello, lines) = serve_lines(
        &["--fake", "f4"],
        &[
            // the reset makes the fake print its banner, which lands in the session's buffer
            json!({"id": 1, "command": "uart reset-capture", "args": {"seconds": 0}}),
            json!({"id": 2, "command": "info"}),
            json!({"id": 3, "command": "uart read", "args": {"since": "session start"}}),
            json!({"id": 4, "command": "uart read", "args": {"since": "last read"}}),
            json!({"id": 5, "command": "uart read", "args": {"since": "session start"}}),
            json!({"id": 6, "command": "uart read", "args": {"since": "tuesday"}}),
            // a plain read starts now, not at the session's start
            json!({"id": 7, "command": "uart read", "args": {"seconds": 0}}),
        ],
        Some(Duration::from_millis(60)),
    );
    assert_eq!(hello["session"]["uart_tap"]["mask"], 3, "{hello}");
    let answer = |id: i64| lines.iter().find(|l| l["id"] == id && l.get("event").is_none()).unwrap().clone();
    let first = answer(1);
    assert_eq!(first["result"]["lines"][0]["text"], "fake target: boot", "already in the buffer when it looks, so 0 s is enough: {first}");
    let all = answer(3);
    assert_eq!(all["ok"], true, "{all}");
    assert_eq!(all["result"]["lines"][0]["text"], "fake target: boot", "{all}");
    assert_eq!(answer(4)["result"]["bytes"], 0, "nothing since the last read");
    assert_eq!(answer(5)["result"]["text"], all["result"]["text"], "the buffer is still all there");
    assert_eq!(answer(6)["error"]["kind"], "usage");
    assert_eq!(answer(7)["result"]["bytes"], 0, "{}", answer(7));
}

#[test]
fn uart_read_since_needs_a_session() {
    let o = Command::new(dory()).args(["uart", "read", "--since", "session start", "--fake", "f4", "--json"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stdout));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["error"]["kind"], "usage", "{v}");
}

#[test]
fn mcp_sends_progress_for_a_long_tool_when_the_client_asks() {
    let (mut c, _) = Client::start(&dory(), &["mcp", "--fake", "f4"]).unwrap();
    let t = Duration::from_secs(30);
    let r = c.request("tools/call", json!({"name": "watch", "arguments": {"op": "changes", "addr": ["0x20000000"], "seconds": 0.05}, "_meta": {"progressToken": "w1"}}), t).unwrap();
    assert_eq!(r["structuredContent"]["ok"], true, "{r}");
    let n = r["structuredContent"]["result"]["changes"].as_array().unwrap().len();
    let progress: Vec<Value> = c.notes.drain(..).filter(|m| m["method"] == "notifications/progress").collect();
    assert_eq!(progress.len(), n, "one notification per sample: {progress:?}");
    for (i, p) in progress.iter().enumerate() {
        assert_eq!(p["params"]["progressToken"], "w1");
        assert_eq!(p["params"]["progress"], i as u64 + 1, "progress goes up");
        let e: Value = serde_json::from_str(p["params"]["message"].as_str().unwrap()).unwrap();
        assert_eq!(e["kind"], "sample");
    }
    // no token, no notifications (MCP sends progress only on a token the client gave)
    c.call("watch", json!({"op": "changes", "addr": ["0x20000000"], "seconds": 0.05}), t).unwrap();
    assert!(c.notes.is_empty(), "{:?}", c.notes);
    assert!(c.finish().unwrap().success());
}

#[test]
fn serve_says_the_standing_facts_once_and_holds_a_halt() {
    let (hello, a) = serve(
        &["--fake", "f4"],
        &[
            json!({"id": 1, "command": "halt"}),
            json!({"id": 2, "command": "why"}),
            json!({"id": "x", "command": "peek", "args": {"addr": "0x20000010"}}),
            json!({"id": 4, "command": "why"}),
            json!({"id": 5, "command": "go"}),
            json!({"id": 6, "command": "why"}),
            json!({"id": 7, "command": "session"}),
        ],
    );
    assert_eq!(hello["session"]["probe"], "FAKE0001");
    assert_eq!(hello["session"]["level"], "full");
    assert!(hello["session"]["said"].as_array().unwrap().len() >= 3);
    for (i, v) in a.iter().enumerate() {
        assert_eq!(v["ok"], true, "{i}: {v}");
        // a standing fact isn't repeated in each answer
        assert!(v.get("said").is_none() && v["warnings"].as_array().is_none_or(|w| w.is_empty()), "{v}");
    }
    assert_eq!(a[0]["id"], 1);
    assert_eq!(a[2]["id"], "x");
    assert_eq!(a[1]["result"]["state"], json!(["halted"]));
    assert_eq!(a[3]["result"]["state"], json!(["halted"]), "the peek between didn't resume it");
    assert_ne!(a[5]["result"]["state"], json!(["halted"]));
    assert_eq!(a[2]["result"]["value"], "0x0000002a");
    // the clock: found by the first command, kept for the rest
    assert_eq!(a[0]["result"]["tck"]["source"], "scanned");
    assert_eq!(a[3]["result"]["tck"]["source"], "session");
    assert_eq!(a[6]["result"]["clock_checks"], 1);
    // the left-over-script flush runs once a session: the first command (it waits 50 ms), not the ones after. Counted,
    // not timed: a 45 ms limit on the others failed on a loaded runner (59 ms, CI run 47652352302)
    assert!(a[0]["elapsed_ms"].as_u64().unwrap() >= 50, "{}", a[0]);
    assert_eq!(a[6]["result"]["flushes"], 1, "{}", a[6]);
}

#[test]
fn serve_refuses_what_a_session_cant_do() {
    let (_, a) = serve(
        &["--fake", "f4", "--max-level", "inspect"],
        &[
            json!({"id": 1, "command": "peek", "args": {"addr": "0x20000010", "probe": "X"}}),
            json!({"id": 2, "command": "poke", "args": {"addr": "0x20000010", "value": 1}}),
            json!({"id": 3, "command": "serve"}),
            json!({"id": 4, "command": "no such"}),
            json!({"id": 5, "command": "peek", "args": {"addr": "20000010a"}}),
            json!({"id": 6, "command": "peek", "args": {"nope": 1}}),
            json!({"id": 7}),
            json!({"id": 8, "command": "check", "args": {"list": "pins.json"}}),
            json!({"id": 9, "command": "peek", "args": ["0x20000010"]}),
        ],
    );
    let kinds: Vec<&str> = a.iter().map(|v| v["error"]["kind"].as_str().unwrap_or("ok")).collect();
    assert_eq!(kinds, ["usage", "refused_by_level", "usage", "usage", "usage", "usage", "usage", "refused_by_level", "ok"], "{a:#?}");
    assert!(a[1]["error"]["message"].as_str().unwrap().contains("--max-level"));
}

#[test]
fn serve_on_the_e200_checks_the_clock_once_in_ten_requests() {
    let reqs: Vec<Value> = [
        json!({"command": "e200 id"}),
        json!({"command": "e200 status"}),
        json!({"command": "e200 halt"}),
        json!({"command": "e200 regs"}),
        json!({"command": "e200 step"}),
        json!({"command": "e200 peek", "args": {"addr": "0x40000000"}}),
        json!({"command": "e200 poke", "args": {"addr": "0x40000000", "value": "0x12345678"}}),
        json!({"command": "e200 peek", "args": {"addr": "0x40000000"}}),
        json!({"command": "e200 go"}),
        json!({"command": "e200 status"}),
        json!({"command": "session"}),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, mut r)| {
        r["id"] = json!(i);
        r
    })
    .collect();
    let (hello, a) = serve(&["--fake", "e200"], &reqs);
    assert_eq!(hello["session"]["core"], "e200");
    for v in &a {
        assert_eq!(v["ok"], true, "{v}");
    }
    let checked: Vec<&Value> = a[..10].iter().map(|v| &v["result"]["tck"]["source"]).collect();
    assert_eq!(checked.iter().filter(|s| **s != "session").count(), 1, "{checked:?}");
    assert_eq!(a[10]["result"]["clock_checks"], 1);
    assert_eq!(a[7]["result"]["words"], json!(["0x12345678"]));
}

fn names(tools: &[Value]) -> Vec<String> {
    tools.iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

#[test]
fn mcp_lists_the_tools_each_level_allows_and_runs_check() {
    let mut seen: Vec<Vec<String>> = vec![];
    for level in ["inspect", "pintest", "debug", "full"] {
        let (mut c, init) = Client::start(&dory(), &["mcp", "--fake", "f4", "--max-level", level]).unwrap();
        assert_eq!(init["serverInfo"]["name"], "dory");
        assert!(init["instructions"].as_str().unwrap().contains("FAKE0001"));
        let tools = c.tools().unwrap();
        let n = names(&tools);
        // every tool's ops are at the level or below, and the schema is an object
        for t in &tools {
            assert_eq!(t["inputSchema"]["type"], "object", "{t}");
            let d = t["description"].as_str().unwrap();
            for above in ["pintest", "debug", "full"].iter().skip_while(|l| **l != level).skip(1) {
                assert!(!d.contains(&format!("level {above}")), "{level}: {} lists an op at {above}", t["name"]);
            }
        }
        if level == "inspect" {
            for t in ["probes", "scan", "check", "read_memory", "run_control", "uart", "lock_status"] {
                assert!(n.contains(&t.to_string()), "{t} at inspect: {n:?}");
            }
            for t in ["pins", "write_memory", "run_ram", "stub_call"] {
                assert!(!n.contains(&t.to_string()), "{t} at inspect: {n:?}");
            }
            // bscan's SAMPLE drives nothing (inspect in the table); EXTEST and the surveys move pins (pintest)
            let bs = tools.iter().find(|t| t["name"] == "bscan").unwrap();
            assert_eq!(bs["inputSchema"]["properties"]["op"]["enum"], json!(["sample", "length"]), "{bs}");
            // one a tool hides is still refused if called: by the session, before the probe
            let r = c.call("write_memory", json!({"addr": "0x20000010", "value": 1}), Duration::from_secs(30)).unwrap();
            assert_eq!(r["error"]["kind"], "refused_by_level", "{r}");
        }
        if level == "pintest" {
            assert!(n.contains(&"pins".to_string()) && n.contains(&"bscan".to_string()) && !n.contains(&"write_memory".to_string()), "{n:?}");
        }
        if level == "debug" {
            assert!(n.contains(&"write_memory".to_string()) && n.contains(&"stub_call".to_string()), "{n:?}");
        }
        // check, at every level
        let r = c.call("check", json!({}), Duration::from_secs(60)).unwrap();
        assert_eq!(r["ok"], true, "{level}: {r}");
        assert_eq!(r["command"], "check");
        assert!(c.finish().unwrap().success());
        seen.push(n);
    }
    // each level lists at least what the one below it does, and more
    for w in seen.windows(2) {
        assert!(w[0].iter().all(|t| w[1].contains(t)), "{w:?}");
        assert!(w[1].len() > w[0].len() || w[1] == w[0], "{w:?}");
    }
    assert!(seen[0].len() < seen[3].len());
}

#[test]
fn mcp_tools_run_through_the_session() {
    let (mut c, _) = Client::start(&dory(), &["mcp", "--fake", "f4"]).unwrap();
    let t = Duration::from_secs(30);
    assert_eq!(c.call("run_control", json!({"op": "halt"}), t).unwrap()["ok"], true);
    let w = c.call("run_control", json!({"op": "why"}), t).unwrap();
    assert_eq!(w["result"]["state"], json!(["halted"]), "{w}");
    let p = c.call("read_memory", json!({"op": "word", "addr": 536870928}), t).unwrap();
    assert_eq!(p["result"]["value"], "0x0000002a", "{p}");
    let u = c.call("uart", json!({"op": "reset_and_capture", "seconds": 0.2}), t).unwrap();
    assert_eq!(u["result"]["lines"][0]["text"], "fake target: boot", "{u}");
    let s = c.call("uart", json!({"op": "selftest", "bytes": 256}), t).unwrap();
    assert_eq!(s["result"]["same"], true, "{s}");
    let l = c.call("lock_status", json!({}), t).unwrap();
    assert_eq!(l["result"]["lock"]["level"], "full", "{l}");
    // mistakes come back as results with a kind, not as protocol errors
    assert_eq!(c.call("run_control", json!({}), t).unwrap()["error"]["kind"], "usage");
    assert_eq!(c.call("run_control", json!({"op": "fly"}), t).unwrap()["error"]["kind"], "usage");
    assert_eq!(c.call("read_memory", json!({"op": "word", "address": 1}), t).unwrap()["error"]["kind"], "usage");
    assert_eq!(c.call("read_memory", json!({"op": "word", "addr": "ff"}), t).unwrap()["error"]["kind"], "usage");
    // an unknown tool is a protocol error
    assert!(c.call("no_such_tool", json!({}), t).is_err());
    assert!(c.request("no/such/method", json!({}), t).is_err());
    assert!(c.finish().unwrap().success());
}

#[test]
fn mcp_on_an_e200_names_its_own_ops() {
    let (mut c, _) = Client::start(&dory(), &["mcp", "--fake", "e200"]).unwrap();
    let tools = c.tools().unwrap();
    let rc = tools.iter().find(|t| t["name"] == "run_control").unwrap();
    let ops: Vec<&str> = rc["inputSchema"]["properties"]["op"]["enum"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(ops.contains(&"set_pc") && ops.contains(&"clear"), "{ops:?}");
    assert!(!names(&tools).contains(&"pins".to_string()), "no pin pass through an e200 core");
    let r = c.call("regs", json!({}), Duration::from_secs(30)).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["command"], "e200 regs");
    assert!(c.finish().unwrap().success());
}

#[test]
fn a_lowered_lock_lowers_the_session_and_it_asks_no_raise() {
    let (hello, a) = serve(
        &["--fake", "f4"],
        &[
            json!({"id": 1, "command": "lock set", "args": {"level": "debug"}}),
            json!({"id": 2, "command": "lock set", "args": {"level": "full"}}),
            json!({"id": 3, "command": "lock raise", "args": {"level": "full"}}),
            json!({"id": 4, "command": "lock status"}),
            json!({"id": 5, "command": "session"}),
            json!({"id": 6, "command": "lock raise", "args": {"level": "full"}}),
        ],
    );
    assert_eq!(hello["session"]["level"], "full");
    assert_eq!(a[0]["ok"], true, "{}", a[0]);
    assert_eq!(a[1]["error"]["kind"], "refused_by_level", "a set that is a raise: {}", a[1]);
    // at debug now, so the session doesn't ask to raise at all (the button's timeout: tests/golden/lock-raise-no-press)
    assert_eq!(a[2]["error"]["kind"], "refused_by_level", "{}", a[2]);
    assert_eq!(a[3]["result"]["lock"]["level"], "debug");
    // the session follows the probe down, and then won't ask to raise (lock raise needs full)
    assert_eq!(a[4]["result"]["level"], "debug", "{}", a[4]);
    assert_eq!(a[3]["level"], "debug");
    assert_eq!(a[5]["error"]["kind"], "refused_by_level", "{}", a[5]);
}

#[test]
fn bs_on_the_e200_leaves_the_core_as_found() {
    // G7066: bs length and ir only scan the JTAGC, so no reset into debug and none after
    let k = json!({"khz": 1000});
    let (_, a) = serve(
        &["--fake", "e200"],
        &[
            json!({"id": 1, "command": "e200 halt", "args": k}),
            json!({"id": 2, "command": "e200 status", "args": k}),
            json!({"id": 3, "command": "bs length", "args": k}),
            json!({"id": 4, "command": "e200 status", "args": k}),
            json!({"id": 5, "command": "bs ir", "args": {"khz": 1000, "max": 64}}),
        ],
    );
    for v in &a {
        assert_eq!(v["ok"], true, "{v}");
    }
    assert_eq!(a[2]["result"]["left_as"], "the core as found");
    assert_eq!(a[3]["result"]["halted"], true, "still halted after bs length: {}", a[3]);
    assert_eq!(a[3]["result"]["cpuscr"]["pc"], a[1]["result"]["cpuscr"]["pc"]);
    // EXTEST holds the part in reset whatever: bs ir says so rather than "as found"
    assert_eq!(a[4]["result"]["left_as"], "the part running from the reset EXTEST held it in");
}

#[test]
fn mcp_flash_is_a_plan_then_a_commit_with_its_hash() {
    let img: Vec<u8> = (0..0x3000u32).map(|k| (k.wrapping_mul(13) >> 1) as u8 | 1).collect();
    let file = std::env::temp_dir().join(format!("dory-mcp-flash-{}.bin", std::process::id()));
    std::fs::write(&file, &img).unwrap();
    let file = file.to_str().unwrap().to_string();
    let t = Duration::from_secs(60);
    // at inspect: plan and verify only, and a commit called anyway is refused before the probe sees it
    let (mut c, _) = Client::start(&dory(), &["mcp", "--fake", "f4", "--max-level", "inspect"]).unwrap();
    let tools = c.tools().unwrap();
    let f = tools.iter().find(|t| t["name"] == "flash").expect("flash at inspect");
    assert_eq!(f["inputSchema"]["properties"]["op"]["enum"], json!(["plan", "verify"]), "{f}");
    let r = c.call("flash", json!({"op": "commit", "file": file, "addr": "0x08008000", "commit": "0123456789abcdef"}), t).unwrap();
    assert_eq!(r["error"]["kind"], "refused_by_level", "{r}");
    assert!(c.finish().unwrap().success());
    // at debug: plan, then commit with the plan's hash
    let (mut c, _) = Client::start(&dory(), &["mcp", "--fake", "f4", "--max-level", "debug"]).unwrap();
    let tools = c.tools().unwrap();
    let f = tools.iter().find(|t| t["name"] == "flash").unwrap();
    assert_eq!(f["inputSchema"]["properties"]["op"]["enum"], json!(["plan", "commit", "verify", "erase"]), "{f}");
    let r = c.call("flash", json!({"op": "commit", "file": file, "addr": "0x08008000"}), t).unwrap();
    assert_eq!(r["error"]["kind"], "usage", "a commit with no hash: {r}");
    let p = c.call("flash", json!({"op": "plan", "file": file, "addr": "0x08008000"}), t).unwrap();
    assert_eq!(p["ok"], true, "{p}");
    let hash = p["result"]["plan"]["hash"].as_str().unwrap().to_string();
    let r = c.call("flash", json!({"op": "commit", "file": file, "addr": "0x08008000", "commit": "0000000000000000"}), t).unwrap();
    assert_eq!(r["error"]["kind"], "refused_by_policy", "a stale hash: {r}");
    let r = c.call("flash", json!({"op": "commit", "file": file, "addr": "0x08008000", "commit": hash}), t).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let v = c.call("flash", json!({"op": "verify", "file": file, "addr": "0x08008000"}), t).unwrap();
    assert_eq!(v["result"]["same"], true, "{v}");
    // the same commit again: the flash holds the image now, so the plan (and its hash) changed
    let r = c.call("flash", json!({"op": "commit", "file": file, "addr": "0x08008000", "commit": hash}), t).unwrap();
    assert_eq!(r["error"]["kind"], "refused_by_policy", "{r}");
    assert!(c.finish().unwrap().success());
    let _ = std::fs::remove_file(&file);
}

#[test]
fn flash_crc_on_an_e200_resets_first_and_agrees_halted_or_running() {
    // G7205: on the TRK, flash crc on a core the write before had left halted ran into the program exception. It
    // resets into debug first now; from a halted core and from a running one it gives the CRC of what was written
    let img: Vec<u8> = (0..64u32).map(|k| (k * 37 + 5) as u8).collect();
    let file = std::env::temp_dir().join(format!("dory-g7205-{}.bin", std::process::id()));
    std::fs::write(&file, &img).unwrap();
    let f = file.to_str().unwrap();
    let crc = |a: &Value| u32::from_str_radix(a["result"]["crc"].as_str().unwrap().trim_start_matches("0x"), 16).unwrap();
    let (_, a) = serve(
        &["--fake", "e200"],
        &[
            json!({"id": 1, "command": "flash", "args": {"FILE": f, "ADDR": "0x00804000", "khz": 1000}}),
            json!({"id": 2, "command": "e200 status", "args": {"khz": 1000}}),
            json!({"id": 3, "command": "flash crc", "args": {"BYTES": 64, "at": "0x00804000", "file": f, "khz": 1000}}),
            json!({"id": 4, "command": "e200 go", "args": {"khz": 1000}}),
            json!({"id": 5, "command": "e200 status", "args": {"khz": 1000}}),
            json!({"id": 6, "command": "flash crc", "args": {"BYTES": 64, "at": "0x00804000", "khz": 1000, "reset-after": true}}),
            json!({"id": 7, "command": "e200 status", "args": {"khz": 1000}}),
        ],
    );
    for v in &a {
        assert_eq!(v["ok"], true, "{v}");
    }
    assert_eq!(a[1]["result"]["halted"], true, "flash leaves the core halted: {}", a[1]);
    assert_eq!(a[4]["result"]["halted"], false, "running before the second crc: {}", a[4]);
    let want = dory_probe::flash_mpc56::crc32(&img);
    assert_eq!(crc(&a[2]), want, "from a halted core");
    assert_eq!(a[2]["result"]["same"], true);
    assert_eq!(crc(&a[5]), want, "from a running core");
    assert_eq!((a[2]["result"]["reset_first"].clone(), a[5]["result"]["reset_first"].clone()), (json!(true), json!(true)));
    assert_eq!(a[6]["result"]["halted"], false, "--reset-after leaves it running: {}", a[6]);
    let _ = std::fs::remove_file(&file);
}

#[test]
fn lines_in_a_session_are_the_command_lines_own() {
    // a fresh session per command, as `dory CMD --fake f4` is a fresh process (docs/152 §152.6's check, natively)
    for (cmd, args) in [("peek", json!(["0x20000000"])), ("bp", json!(["0x08000100"])), ("peek", json!(["20000000"])), ("nope", json!([]))] {
        let (_, lines) = serve_lines(&["--fake", "f4"], &[json!({"id": 1, "command": cmd, "args": args, "lines": true})], None);
        let answer = lines.iter().find(|l| l.get("event").is_none()).unwrap();
        let events: Vec<Value> = lines.iter().filter(|l| l["event"]["kind"] == "line").map(|l| json!([l["event"]["stderr"], l["event"]["text"]])).collect();
        assert_eq!(&Value::Array(events), &answer["lines"], "each line as an event, and all of them in the answer");
        let mut argv = vec![cmd.to_string()];
        argv.extend(args.as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()));
        argv.extend(["--fake".into(), "f4".into()]);
        let o = Command::new(dory()).args(&argv).output().unwrap();
        let mut want = vec![];
        for (err, text) in [(false, &o.stdout), (true, &o.stderr)] {
            for l in String::from_utf8_lossy(text).lines() {
                want.push((err, l.to_string()));
            }
        }
        let mut got: Vec<(bool, String)> = vec![];
        for l in answer["lines"].as_array().unwrap() {
            for t in l[1].as_str().unwrap().split('\n') {
                got.push((l[0].as_bool().unwrap(), t.to_string()));
            }
        }
        // stdout and stderr each in order (the terminal interleaves them its own way)
        for err in [false, true] {
            let a: Vec<&String> = want.iter().filter(|w| w.0 == err).map(|w| &w.1).collect();
            let b: Vec<&String> = got.iter().filter(|w| w.0 == err).map(|w| &w.1).collect();
            assert_eq!(a, b, "dory {argv:?}: {} lines", if err { "stderr" } else { "stdout" });
        }
        assert_eq!(answer["exit"], o.status.code().unwrap(), "dory {argv:?}: {answer}");
    }
}

#[test]
fn a_cancel_line_stops_the_running_watch() {
    // f4-live sends the watch's records at their own times, so the 10 s watch really runs 10 s unless stopped
    let mut c = Command::new(dory()).args(["serve", "--fake", "f4-live"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut tx = c.stdin.take().unwrap();
    let mut rx = BufReader::new(c.stdout.take().unwrap()).lines();
    rx.next().unwrap().unwrap();
    writeln!(tx, "{}", json!({"id": 1, "command": "watch", "args": {"addr": "0x20000000", "seconds": 10}})).unwrap();
    tx.flush().unwrap();
    let first: Value = serde_json::from_str(&rx.next().unwrap().unwrap()).unwrap();
    assert_eq!(first["event"]["kind"], "sample", "{first}");
    std::thread::sleep(Duration::from_millis(200));
    let t = std::time::Instant::now();
    writeln!(tx, "{}", json!({"cancel": 1})).unwrap();
    tx.flush().unwrap();
    let answer: Value = serde_json::from_str(&rx.next().unwrap().unwrap()).unwrap();
    let took = t.elapsed();
    assert_eq!(answer["id"], 1, "{answer}");
    assert_eq!(answer["ok"], true, "a stopped watch answers with what it had: {answer}");
    assert!(took < Duration::from_millis(100), "stopped {took:?} after the cancel");
    // the session goes on: the next request runs whole
    writeln!(tx, "{}", json!({"id": 2, "command": "peek", "args": {"addr": "0x20000000"}})).unwrap();
    tx.flush().unwrap();
    let next: Value = serde_json::from_str(&rx.next().unwrap().unwrap()).unwrap();
    assert_eq!(next["ok"], true, "{next}");
    drop(tx);
    assert!(c.wait().unwrap().success());
}

#[test]
fn flash_in_a_session_sends_each_sector_as_it_goes() {
    let dir = std::env::temp_dir().join(format!("dory-flash-events-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let img = dir.join("img.bin");
    std::fs::write(&img, (0..20_000u32).map(|i| (i * 7) as u8).collect::<Vec<u8>>()).unwrap();
    let f = img.to_string_lossy().to_string();
    let (_, lines) = serve_lines(&["--fake", "f4"], &[json!({"id": 1, "command": "flash plan", "args": {"file": f, "addr": "0x08008000"}})], None);
    let plan = &lines.last().unwrap()["result"]["plan"];
    assert!(plan["routine_why"].as_str().unwrap().contains("3300 mV"), "{plan}");
    let hash = plan["hash"].as_str().unwrap().to_string();
    let (_, lines) = serve_lines(
        &["--fake", "f4"],
        &[json!({"id": 2, "command": "flash", "args": {"file": f, "addr": "0x08008000", "commit": hash}})],
        None,
    );
    let _ = std::fs::remove_dir_all(&dir);
    let phases: Vec<&str> = lines.iter().filter(|l| l["event"]["kind"] == "flash").map(|l| l["event"]["phase"].as_str().unwrap()).collect();
    let answer = lines.last().unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    // two 16 KB sectors: each erased, the image in two 16 KB buffers, each sector verified
    assert_eq!(phases, ["erase", "erase", "program", "program", "verify", "verify"], "{lines:?}");
}

#[test]
fn serve_ws_lets_in_this_computers_pages_only() {
    use std::io::Read;
    use std::net::TcpStream;
    // port 0: the system picks one, and the first line says which
    let mut c = Command::new(dory()).args(["serve", "--ws", "0", "--fake", "f4"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut out = BufReader::new(c.stdout.take().unwrap());
    let mut first = String::new();
    out.read_line(&mut first).unwrap();
    let url = serde_json::from_str::<Value>(&first).unwrap()["ws"].as_str().unwrap().to_string();
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();
    let hello = |origin: &str| {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nOrigin: {origin}\r\n\r\n").unwrap();
        let mut b = vec![0u8; 512];
        let mut got = vec![];
        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = s.read(&mut b).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&b[..n]);
        }
        (s, String::from_utf8_lossy(&got).into_owned())
    };
    let (_, r) = hello("https://evil.example");
    assert!(r.starts_with("HTTP/1.1 403"), "{r}");
    let (mut s, r) = hello("http://localhost:8796");
    assert!(r.starts_with("HTTP/1.1 101"), "{r}");
    // RFC 6455 §1.3's key and answer
    assert!(r.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{r}");
    let frame = |text: &str| {
        let p = text.as_bytes();
        let mut f = vec![0x81, 0x80 | p.len() as u8, 1, 2, 3, 4];
        f.extend(p.iter().enumerate().map(|(i, b)| b ^ [1, 2, 3, 4][i % 4]));
        f
    };
    let read = |s: &mut TcpStream| -> Value {
        let mut h = [0u8; 2];
        s.read_exact(&mut h).unwrap();
        let mut n = (h[1] & 0x7F) as usize;
        if n == 126 {
            let mut l = [0u8; 2];
            s.read_exact(&mut l).unwrap();
            n = u16::from_be_bytes(l) as usize;
        }
        let mut p = vec![0u8; n];
        s.read_exact(&mut p).unwrap();
        serde_json::from_slice(&p).unwrap()
    };
    s.write_all(&frame(r#"{"open": {"fake": "f4"}}"#)).unwrap();
    assert!(read(&mut s)["session"]["said"][0].as_str().unwrap().contains("FAKE0001"));
    s.write_all(&frame(r#"{"id": 7, "command": "peek", "args": ["0x20000010"]}"#)).unwrap();
    let a = read(&mut s);
    assert_eq!(a["id"], 7, "{a}");
    assert_eq!(a["result"]["value"], "0x0000002a", "{a}");
    let _ = c.kill();
    let _ = c.wait();
}
