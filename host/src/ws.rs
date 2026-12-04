//! `dory serve --ws PORT`: the same session as `dory serve`, over a WebSocket on 127.0.0.1, for the bench page in any
//! browser (dulse-design docs/152 §152.4, step W7). The page's other transport is WebUSB with the whole dory in
//! wasm; this one is the native dory, so any browser, any probe on this computer, and files from disk too.
//!
//! One connection is one session, on the probe its `open` names, so two tabs can hold two probes. Messages are text
//! frames, one JSON object each:
//!
//! ```text
//! -> {"list": true}                                  <- {"list": [probes, as `dory list --json`]}
//! -> {"open": {"probe": SERIAL, "fake": NAME, "max_level": LEVEL}}   <- {"session": facts} or {"error": {..}}
//! -> {"file": {"name": "a.bsd", "b64": ".."}}       (no answer: the session reads it by name, as the page's wasm does)
//! -> {"remove_file": "a.bsd"}
//! -> {"id": 1, "command": "peek", "args": {..}, "lines": true}      <- events, files written, then the answer
//! -> {"cancel": 1}                                   (stops the request running, as the page's Stop does)
//! ```
//!
//! A file a command writes comes back as `{"id": 1, "file": {"name": "x.bin", "b64": ".."}}` before the answer, not
//! onto this computer's disk.
//!
//! The socket is on 127.0.0.1 only, and a browser's handshake is refused unless its Origin is a page on this
//! computer (http://localhost or http://127.0.0.1, any port) or one given with `--origin`, and its Host is this
//! computer: any page on the web could otherwise open ws://localhost and drive the probe (WebSockets aren't held
//! to the same-origin rule). A client that isn't a browser (no Origin) is let in: it's already running here.
//!
//! The protocol is RFC 6455's, the small part a JSON channel needs (text, ping, close, client masking), written
//! here rather than taken from a crate, as the rest of the host crate is.

use crate::cli::{Fail, Level};
use crate::serve::{Core, Session};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What every connection's session starts from: `dory serve`'s own `--probe`, `--fake`, `--max-level`, `--core`
#[derive(Clone)]
pub struct Defaults {
    pub probe: Option<String>,
    pub fake: Option<String>,
    pub max: Level,
    pub core: Option<Core>,
    /// Origins let in besides this computer's own pages
    pub origins: Vec<String>,
}

pub fn run(port: u16, d: Defaults) -> Result<(), Fail> {
    let l = TcpListener::bind(("127.0.0.1", port)).map_err(|e| Fail::new("unsupported", format!("127.0.0.1:{port}: {e}")))?;
    let port = l.local_addr().map(|a| a.port()).unwrap_or(port);
    crate::serve::write_line(&json!({"ws": format!("ws://127.0.0.1:{port}"), "said": format!("dory serve on ws://127.0.0.1:{port}: one session a connection, on the probe its open names; pages from http://localhost and http://127.0.0.1 only{}", if d.origins.is_empty() { String::new() } else { format!(", and {}", d.origins.join(", ")) })}));
    for c in l.incoming() {
        let Ok(c) = c else { continue };
        let d = d.clone();
        // a session is !Send (it holds Rc's): each lives in its connection's thread
        #[allow(clippy::disallowed_methods)]
        std::thread::spawn(move || {
            if let Err(e) = connection(c, port, &d) {
                eprintln!("dory serve --ws: a connection: {e}");
            }
        });
    }
    Ok(())
}

// ---- the handshake

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Whether a browser's Origin may drive the probe: a page on this computer, or one given with --origin
fn origin_ok(origin: &str, extra: &[String]) -> bool {
    let o = origin.trim_end_matches('/');
    let local = |p: &str| o == p || o.strip_prefix(p).is_some_and(|rest| rest.starts_with(':') && rest[1..].chars().all(|c| c.is_ascii_digit()));
    local("http://localhost") || local("http://127.0.0.1") || local("http://[::1]") || extra.iter().any(|e| e.trim_end_matches('/') == o)
}

/// Host must be this computer (a DNS-rebinding page would send its own name)
fn host_ok(host: &str, port: u16) -> bool {
    ["localhost", "127.0.0.1", "[::1]"].iter().any(|h| host == *h || host == format!("{h}:{port}"))
}

fn handshake(s: &mut TcpStream, port: u16, d: &Defaults) -> Result<(), String> {
    let mut r = BufReader::new(s.try_clone().map_err(|e| e.to_string())?);
    let mut head = vec![];
    let mut total = 0;
    loop {
        let mut line = String::new();
        let n = r.read_line(&mut line).map_err(|e| e.to_string())?;
        total += n;
        if n == 0 || total > 16384 {
            return Err("no request".into());
        }
        let l = line.trim_end().to_string();
        if l.is_empty() {
            break;
        }
        head.push(l);
    }
    let header = |name: &str| head.iter().skip(1).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
    let refuse = |s: &mut TcpStream, code: &str, why: &str| -> Result<(), String> {
        let body = format!("{why}\n");
        let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        Err(why.to_string())
    };
    if !head.first().is_some_and(|l| l.starts_with("GET ")) || !header("Upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket")) {
        return refuse(s, "426 Upgrade Required", "dory serve --ws: a WebSocket, from the Dory page (web/page)");
    }
    if !header("Host").is_some_and(|h| host_ok(&h, port)) {
        return refuse(s, "403 Forbidden", "dory serve --ws: Host isn't this computer");
    }
    if let Some(o) = header("Origin") {
        if !origin_ok(&o, &d.origins) {
            return refuse(s, "403 Forbidden", &format!("dory serve --ws: a page from {o} may not drive the probe (only this computer's pages, or --origin)"));
        }
    }
    let key = header("Sec-WebSocket-Key").ok_or("no Sec-WebSocket-Key")?;
    let accept = base64(&sha1(format!("{key}{GUID}").as_bytes()));
    write!(s, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").map_err(|e| e.to_string())
}

// ---- frames

/// A message from the client: text, or the end
enum Msg {
    Text(String),
    Close,
}

fn read_msg(r: &mut impl Read, w: &Mutex<TcpStream>) -> std::io::Result<Msg> {
    let mut text = vec![];
    loop {
        let mut h = [0u8; 2];
        r.read_exact(&mut h)?;
        let (fin, op, masked) = (h[0] & 0x80 != 0, h[0] & 0x0F, h[1] & 0x80 != 0);
        let mut len = (h[1] & 0x7F) as u64;
        if len == 126 {
            let mut b = [0u8; 2];
            r.read_exact(&mut b)?;
            len = u16::from_be_bytes(b) as u64;
        } else if len == 127 {
            let mut b = [0u8; 8];
            r.read_exact(&mut b)?;
            len = u64::from_be_bytes(b);
        }
        // a picked file (an image, a BSDL) comes whole, base64: 64 MB is plenty
        if len > 64 << 20 || !masked {
            return Ok(Msg::Close);
        }
        let mut mask = [0u8; 4];
        r.read_exact(&mut mask)?;
        let mut p = vec![0u8; len as usize];
        r.read_exact(&mut p)?;
        for (i, b) in p.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
        match op {
            0x0 | 0x1 => {
                text.extend(p);
                if fin {
                    return Ok(Msg::Text(String::from_utf8_lossy(&text).into_owned()));
                }
            }
            0x8 => {
                let _ = send_frame(w, 0x8, &[]);
                return Ok(Msg::Close);
            }
            0x9 => send_frame(w, 0xA, &p)?,
            _ => {}
        }
    }
}

fn send_frame(w: &Mutex<TcpStream>, op: u8, p: &[u8]) -> std::io::Result<()> {
    let mut f = vec![0x80 | op];
    match p.len() {
        n if n < 126 => f.push(n as u8),
        n if n < 65536 => {
            f.push(126);
            f.extend((n as u16).to_be_bytes());
        }
        n => {
            f.push(127);
            f.extend((n as u64).to_be_bytes());
        }
    }
    f.extend(p);
    let mut s = w.lock().unwrap_or_else(|e| e.into_inner());
    s.write_all(&f)?;
    s.flush()
}

fn send(w: &Mutex<TcpStream>, v: &Value) {
    let _ = send_frame(w, 0x1, v.to_string().as_bytes());
}

// ---- one connection: its session, in this thread; the socket read in another, so a cancel gets through

fn connection(mut s: TcpStream, port: u16, d: &Defaults) -> Result<(), String> {
    handshake(&mut s, port, d)?;
    let _ = s.set_nodelay(true);
    let w = Arc::new(Mutex::new(s.try_clone().map_err(|e| e.to_string())?));
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = channel::<Msg>();
    {
        let (w, stop) = (w.clone(), stop.clone());
        let mut r = s;
        #[allow(clippy::disallowed_methods)]
        std::thread::spawn(move || loop {
            let m = match read_msg(&mut r, &w) {
                Ok(m) => m,
                Err(_) => Msg::Close,
            };
            if let Msg::Text(t) = &m {
                // a cancel can't wait its turn: the request it stops holds the session's thread
                if serde_json::from_str::<Value>(t).is_ok_and(|v| v.get("cancel").is_some() && v.get("command").is_none()) {
                    stop.store(true, Ordering::SeqCst);
                    continue;
                }
            }
            let end = matches!(m, Msg::Close);
            if tx.send(m).is_err() || end {
                break;
            }
        });
    }
    crate::interrupt::set_cancel_flag(Some(stop.clone()));
    crate::vfs::overlay();
    let mut session: Option<Session> = None;
    loop {
        let m = match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => {
                if let Some(s) = &mut session {
                    s.idle();
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => Msg::Close,
        };
        let Msg::Text(t) = m else { break };
        let Ok(v) = serde_json::from_str::<Value>(&t) else {
            send(&w, &json!({"ok": false, "error": {"kind": "usage", "message": "not a JSON message"}}));
            continue;
        };
        if v.get("list").is_some() {
            send(&w, &json!({"list": list()}));
        } else if let Some(o) = v.get("open") {
            session = None;
            match open(o, d) {
                Ok(mut s) => {
                    let w2 = w.clone();
                    s.out = Some(std::rc::Rc::new(move |e: Value| send(&w2, &e)));
                    send(&w, &json!({"session": s.facts()}));
                    session = Some(s);
                }
                Err(e) => send(&w, &json!({"error": {"kind": e.kind, "message": e.message, "hint": e.hint}})),
            }
        } else if let Some(f) = v.get("file") {
            let (Some(name), Some(b)) = (f["name"].as_str(), f["b64"].as_str()) else { continue };
            match unbase64(b) {
                Some(bytes) => crate::vfs::put(name, bytes),
                None => send(&w, &json!({"ok": false, "error": {"kind": "usage", "message": format!("{name}: not base64")}})),
            }
        } else if let Some(n) = v.get("remove_file").and_then(Value::as_str) {
            crate::vfs::remove(n);
        } else if v.get("command").is_some() {
            let id = v.get("id").cloned().unwrap_or(Value::Null);
            let Some(s) = &mut session else {
                send(&w, &json!({"id": id, "ok": false, "error": {"kind": "no_probe", "message": "no session yet: send {\"open\": {..}} first"}}));
                continue;
            };
            stop.store(false, Ordering::SeqCst);
            let a = s.handle(&t);
            for (name, bytes) in crate::vfs::take_written() {
                send(&w, &json!({"id": id, "file": {"name": name, "b64": base64(&bytes)}}));
            }
            send(&w, &a);
        }
    }
    crate::interrupt::set_cancel_flag(None);
    Ok(())
}

fn open(o: &Value, d: &Defaults) -> Result<Session, Fail> {
    let probe = o["probe"].as_str().map(str::to_string).or(d.probe.clone());
    let fake = o["fake"].as_str().map(str::to_string).or(if probe.is_some() { None } else { d.fake.clone() });
    let max = match o["max_level"].as_str() {
        Some(l) => crate::serve::parse_level(l).ok_or_else(|| Fail::usage(format!("max_level {l}: inspect, pintest, debug or full")))?,
        None => d.max,
    }
    .min(d.max);
    Session::open(crate::commands::TABLE, probe.as_deref(), fake.as_deref(), max, d.core)
}

/// The probes on this computer, as `dory list --json` gives them
fn list() -> Value {
    let got = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let g = got.clone();
    crate::cli::with_sink(std::rc::Rc::new(move |err: bool, l: &str| {
        if !err {
            g.borrow_mut().push_str(l)
        }
    }), || crate::cli::run(crate::commands::TABLE, &["list".into(), "--json".into()]));
    let v: Value = serde_json::from_str(&got.borrow()).unwrap_or(Value::Null);
    v["result"].clone()
}

// ---- SHA-1 (the handshake's, RFC 3174) and base64

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut m = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend(bits.to_be_bytes());
    for c in m.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([c[4 * i], c[4 * i + 1], c[4 * i + 2], c[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut cc, mut dd, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & cc) | (!b & dd), 0x5A82_7999),
                20..=39 => (b ^ cc ^ dd, 0x6ED9_EBA1),
                40..=59 => ((b & cc) | (b & dd) | (cc & dd), 0x8F1B_BCDC),
                _ => (b ^ cc ^ dd, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = dd;
            dd = cc;
            cc = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, cc, dd, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                s.push(B64[(n >> (18 - 6 * k)) as usize & 63] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut n) = (0u32, 0);
    for ch in s.bytes() {
        if ch == b'=' {
            break;
        }
        if ch.is_ascii_whitespace() {
            continue;
        }
        acc = acc << 6 | B64.iter().position(|&x| x == ch)? as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_handshake_sums() {
        // RFC 6455 §1.3's example
        assert_eq!(base64(&sha1(format!("dGhlIHNhbXBsZSBub25jZQ=={GUID}").as_bytes())), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(unbase64("TWE=").unwrap(), b"Ma");
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(unbase64(&base64(&all)).unwrap(), all);
    }

    #[test]
    fn only_this_computers_pages() {
        assert!(origin_ok("http://localhost:8796", &[]));
        assert!(origin_ok("http://127.0.0.1", &[]));
        assert!(!origin_ok("http://localhost.evil.example", &[]));
        assert!(!origin_ok("http://localhost:80x", &[]));
        assert!(!origin_ok("https://example.com", &[]));
        assert!(origin_ok("https://example.com", &["https://example.com".into()]));
        assert!(host_ok("localhost:8797", 8797));
        assert!(!host_ok("rebind.example:8797", 8797));
    }
}
