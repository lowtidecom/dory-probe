//! The wasm side of the Dory page (dulse-design docs/148 §148.3, docs/152). No wasm-bindgen: a few plain exports,
//! and the imports in `dory_probe::usb` (host/src/web.rs), `dory_probe::clock` and `dory_probe::interrupt` that the
//! page gives (page/transport-usb.js): the USB and sleep ones as JSPI suspending functions.
//!
//! The page drives a `dory_probe::serve::Session`, the one `dory serve` and `dory mcp` hold, with the same JSON
//! requests (docs/152 Q2): [`dory_open`] starts one on the device the page was granted ([`dory_set_device`]) or on a
//! fake bench, and [`dory_request`] runs one request line. Its events (a watch's samples, the command line's lines
//! with `"lines": true`) reach the page through the `event` import as they happen, before the answer.
//!
//! Files: [`dory_file_put`] hands the wasm a file the user picked, under its name, so `--bsdl NAME` works as it
//! does natively; [`dory_written`] gives back the files a command wrote (`--out`), for the page to download.
//!
//! A panic on wasm32 is a trap (no unwinding): the hook logs it, and the page starts a fresh instance.

use dory_probe::serve::Session;
use dory_probe::usb::Found;
use serde_json::{json, Value};
use std::cell::RefCell;

#[link(wasm_import_module = "dory_page")]
extern "C" {
    /// A line for the browser's console (panics end up here too)
    fn log(ptr: *const u8, len: u32);
    /// One event line of the request running (JSON), sent as it happens; doesn't suspend
    fn event(ptr: *const u8, len: u32);
}

/// The most JSON the page can hand in at once (a request, a device, a file's name)
const IN_BYTES: usize = 65536;

thread_local! {
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static IN: RefCell<Vec<u8>> = RefCell::new(vec![0; IN_BYTES]);
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    /// A file's bytes on their way in ([`dory_alloc`], then [`dory_file_put`])
    static STAGE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// The files [`dory_written`] last gave out, kept until the next call so the page can copy them
    static WRITTEN: RefCell<Vec<(String, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
}

fn say(s: &str) {
    unsafe { log(s.as_ptr(), s.len() as u32) }
}

fn send_event(v: &Value) {
    let s = v.to_string();
    unsafe { event(s.as_ptr(), s.len() as u32) }
}

fn hook() {
    std::panic::set_hook(Box::new(|p| say(&format!("panic: {p}"))));
}

/// Where the page writes its JSON (at most 64 KB) before a call that takes `len`
#[no_mangle]
pub extern "C" fn dory_in_ptr() -> *mut u8 {
    IN.with(|b| b.borrow_mut().as_mut_ptr())
}

#[no_mangle]
pub extern "C" fn dory_out_ptr() -> *const u8 {
    OUT.with(|b| b.borrow().as_ptr())
}

fn input(len: u32) -> Result<Value, String> {
    IN.with(|b| {
        let b = b.borrow();
        serde_json::from_slice::<Value>(&b[..(len as usize).min(IN_BYTES)]).map_err(|e| e.to_string())
    })
}

fn output(v: Value) -> u32 {
    OUT.with(|o| {
        *o.borrow_mut() = v.to_string().into_bytes();
        o.borrow().len() as u32
    })
}

/// The device as the wasm's `Found`: `vendor_id`, `product_id`, `product`, `serial`, `device_version`
/// (bcdDevice), from the page's `USBDevice`
fn found(v: &Value) -> Found {
    let n = |k: &str| v[k].as_u64().unwrap_or(0) as u16;
    Found {
        vendor_id: n("vendor_id"),
        product_id: n("product_id"),
        product: v["product"].as_str().unwrap_or_default().to_string(),
        serial: v["serial"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
        device_version: n("device_version"),
    }
}

/// The device the page opened (its JSON, `len` bytes at [`dory_in_ptr`]), or `null` for none. The result: `{}`
/// or `{"error": ..}`. A session open on another device is ended.
#[no_mangle]
pub extern "C" fn dory_set_device(len: u32) -> u32 {
    hook();
    output(match input(len) {
        Ok(Value::Null) => {
            SESSION.with(|s| s.borrow_mut().take());
            dory_probe::usb::set_granted(None);
            json!({})
        }
        Ok(d) => {
            SESSION.with(|s| s.borrow_mut().take());
            dory_probe::usb::set_granted(Some(found(&d)));
            json!({})
        }
        Err(e) => json!({"error": format!("the page's device JSON: {e}")}),
    })
}

/// Start a session (ending any before it): `{"fake": NAME or null, "max_level": LEVEL or null}` (`len` bytes at
/// [`dory_in_ptr`]); with no fake, on the device the page was granted. The result: `{"session": facts}`, as the
/// first line `dory serve` writes, or `{"error": {kind, message, hint}}`. Suspends (it talks to the probe).
#[no_mangle]
pub extern "C" fn dory_open(len: u32) -> u32 {
    hook();
    SESSION.with(|s| s.borrow_mut().take());
    let o = match input(len) {
        Ok(v) => v,
        Err(e) => return output(json!({"error": {"kind": "usage", "message": format!("the page's open JSON: {e}")}})),
    };
    let fake = o["fake"].as_str();
    let max = match o["max_level"].as_str() {
        None => dory_probe::cli::Level::Full,
        Some(l) => match dory_probe::serve::parse_level(l) {
            Some(l) => l,
            None => return output(json!({"error": {"kind": "usage", "message": format!("max_level {l}: inspect, pintest, debug or full")}})),
        },
    };
    // the built-in part files, as `dory` has them before a command (there is no --parts DIR on the page)
    if let Err(e) = dory_probe::part_cli::load(None) {
        return output(json!({"error": {"kind": e.kind, "message": e.message}}));
    }
    match Session::open(dory_probe::commands::TABLE, None, fake, max, None) {
        Ok(mut s) => {
            s.out = Some(std::rc::Rc::new(|v: Value| send_event(&v)));
            let facts = s.facts();
            SESSION.with(|k| *k.borrow_mut() = Some(s));
            output(json!({"session": facts}))
        }
        Err(e) => output(json!({"error": {"kind": e.kind, "message": e.message, "hint": e.hint}})),
    }
}

/// One request line, as `dory serve` takes it (`len` bytes at [`dory_in_ptr`]): its events through the `event`
/// import while it runs, and the answer as the result. Suspends.
#[no_mangle]
pub extern "C" fn dory_request(len: u32) -> u32 {
    hook();
    let line = IN.with(|b| String::from_utf8_lossy(&b.borrow()[..(len as usize).min(IN_BYTES)]).into_owned());
    // taken out while it runs, so nothing else can reach it meanwhile
    let Some(mut s) = SESSION.with(|k| k.borrow_mut().take()) else {
        return output(json!({"ok": false, "command": Value::Null, "error": {"kind": "no_probe", "message": "no session: connect, or pick a fake bench", "hint": null}}));
    };
    let v = s.handle(&line);
    SESSION.with(|k| *k.borrow_mut() = Some(s));
    output(v)
}

/// End the session (the page closes the device after)
#[no_mangle]
pub extern "C" fn dory_close() {
    SESSION.with(|s| s.borrow_mut().take());
}

/// Room for a file of `n` bytes on its way in: the page copies the bytes there, then calls [`dory_file_put`]
#[no_mangle]
pub extern "C" fn dory_alloc(n: u32) -> *mut u8 {
    STAGE.with(|b| {
        let mut b = b.borrow_mut();
        *b = vec![0; n as usize];
        b.as_mut_ptr()
    })
}

/// The file in [`dory_alloc`]'s room, under the name at [`dory_in_ptr`] (`len` bytes, a JSON string)
#[no_mangle]
pub extern "C" fn dory_file_put(len: u32) -> u32 {
    let bytes = STAGE.with(|b| std::mem::take(&mut *b.borrow_mut()));
    match input(len) {
        Ok(Value::String(name)) => {
            dory_probe::vfs::put(&name, bytes);
            output(json!({}))
        }
        _ => output(json!({"error": "a file's name is a JSON string"})),
    }
}

/// Forget a file (its name as a JSON string at [`dory_in_ptr`])
#[no_mangle]
pub extern "C" fn dory_file_remove(len: u32) -> u32 {
    if let Ok(Value::String(name)) = input(len) {
        dory_probe::vfs::remove(&name);
    }
    output(json!({}))
}

/// The files the wasm has: `[[name, bytes], ..]`
#[no_mangle]
pub extern "C" fn dory_files() -> u32 {
    output(json!(dory_probe::vfs::names()))
}

/// The files commands wrote since the last call: `[{"name", "ptr", "len"}, ..]`, the bytes good until the next call
#[no_mangle]
pub extern "C" fn dory_written() -> u32 {
    WRITTEN.with(|w| {
        let mut w = w.borrow_mut();
        *w = dory_probe::vfs::take_written();
        output(json!(w.iter().map(|(n, b)| json!({"name": n, "ptr": b.as_ptr() as usize, "len": b.len()})).collect::<Vec<_>>()))
    })
}
