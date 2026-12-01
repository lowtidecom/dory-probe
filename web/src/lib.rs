//! The wasm side of the Dory page (dulse-design docs/148 §148.3, step W1). No wasm-bindgen: a few plain
//! exports, and the imports in `dory_probe::usb` (host/src/web.rs) and `dory_probe::clock` that the page
//! gives as JSPI suspending functions (page/dory.js).
//!
//! A command is the native `dory`'s own: [`dory_cmd`] hands the words to `dory_probe::cli::run` with the
//! same table, so the page prints the lines `dory` prints. The page says which device it was granted with
//! [`dory_set_device`] first; `--fake NAME` runs the lib's fake bench with no device at all.
//!
//! A panic on wasm32 is a trap (no unwinding): the hook logs it, and the page starts a fresh instance.

use dory_probe::usb::Found;
use serde_json::{json, Value};
use std::cell::RefCell;

#[link(wasm_import_module = "dory_page")]
extern "C" {
    /// A line for the browser's console (panics end up here too)
    fn log(ptr: *const u8, len: u32);
}

const IN_BYTES: usize = 4096;

thread_local! {
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static IN: RefCell<[u8; IN_BYTES]> = const { RefCell::new([0; IN_BYTES]) };
}

fn say(s: &str) {
    unsafe { log(s.as_ptr(), s.len() as u32) }
}

/// Where the page writes its JSON (at most 4096 bytes) before [`dory_set_device`] or [`dory_cmd`]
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

/// The device the page opened (its JSON, `len` bytes at [`dory_in_ptr`]), or `null` for none. The
/// result: `{}` or `{"error": ..}`.
#[no_mangle]
pub extern "C" fn dory_set_device(len: u32) -> u32 {
    output(match input(len) {
        Ok(Value::Null) => {
            dory_probe::usb::set_granted(None);
            json!({})
        }
        Ok(d) => {
            dory_probe::usb::set_granted(Some(found(&d)));
            json!({})
        }
        Err(e) => json!({"error": format!("the page's device JSON: {e}")}),
    })
}

/// One command: its words as a JSON array of strings (`len` bytes at [`dory_in_ptr`]), as `dory` takes
/// them. The result: `{"code": exit code, "out": [[stderr?, line], ..]}`, in the order printed.
#[no_mangle]
pub extern "C" fn dory_cmd(len: u32) -> u32 {
    std::panic::set_hook(Box::new(|p| say(&format!("panic: {p}"))));
    let args: Vec<String> = match input(len).and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string())) {
        Ok(a) => a,
        Err(e) => return output(json!({"code": 2, "out": [[true, format!("the page's command: {e}")]]})),
    };
    let code = dory_probe::cli::run(dory_probe::commands::TABLE, &args);
    let out: Vec<Value> = dory_probe::cli::take_output().into_iter().map(|(e, l)| json!([e, l])).collect();
    output(json!({"code": code, "out": out}))
}
