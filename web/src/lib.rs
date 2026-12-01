//! The wasm side of the WebUSB spike (dulse-design docs/148 §148.3, step W0). No wasm-bindgen: a few
//! plain exports, and the imports in `dory_probe::usb` (host/src/web.rs) that the page fills by JSPI
//! or by two workers. The same .wasm serves both; only the page's glue differs.
//!
//! What a run does: drop stale answers (DAP_Delay), read DAP_Info (vendor, product, serial, firmware,
//! capabilities) through the CMSIS-DAP interface, fill the strings the probe left empty from the USB
//! descriptor the page passed in (as native `scan` does; debugprobe leaves them all empty), then ask
//! Dory's own interface for its engine version.
//! The result is JSON in [`dory_out_ptr`], [`dory_run`] returns its length.

use dory_probe::dap::Dap;
use dory_probe::usb::{fill_from_usb, DoryIface, Found, UsbProbe};
use serde_json::{json, Value};
use std::cell::RefCell;

#[link(wasm_import_module = "dory_page")]
extern "C" {
    /// A line for the page's log (panics end up here)
    fn log(ptr: *const u8, len: u32);
}

const IN_BYTES: usize = 1024;

thread_local! {
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static IN: RefCell<[u8; IN_BYTES]> = const { RefCell::new([0; IN_BYTES]) };
}

fn say(s: &str) {
    unsafe { log(s.as_ptr(), s.len() as u32) }
}

/// Where the page writes the device it opened before [`dory_run`]: JSON (at most 1024 bytes) with
/// `vendor_id`, `product_id`, `product`, `serial`, `device_version` (bcdDevice) from its `USBDevice`
#[no_mangle]
pub extern "C" fn dory_in_ptr() -> *mut u8 {
    IN.with(|b| b.borrow_mut().as_mut_ptr())
}

#[no_mangle]
pub extern "C" fn dory_out_ptr() -> *const u8 {
    OUT.with(|b| b.borrow().as_ptr())
}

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

fn run(found: Found) -> Value {
    let mut r = json!({});
    let probe = match UsbProbe::granted(found.clone()) {
        Ok(p) => p,
        Err(e) => return json!({"error": format!("sync: {e}")}),
    };
    let mut dap = Dap::new(probe);
    match dory_probe::probe_info(&mut dap) {
        Ok(mut i) => {
            // which strings the probe left empty, before they're filled
            let empty: Vec<&str> = [("product", &i.product), ("serial", &i.serial), ("firmware", &i.firmware)]
                .iter()
                .filter(|(_, s)| s.is_empty())
                .map(|(k, _)| *k)
                .collect();
            r["from_usb_descriptor"] = json!(empty);
            fill_from_usb(&mut i, &found);
            r["dap_info"] = serde_json::to_value(i).unwrap_or(Value::Null);
        }
        Err(e) => {
            r["error"] = format!("DAP_Info: {e}").into();
            return r;
        }
    }
    let mut d = DoryIface::granted(found);
    r["engine_version"] = match dory_probe::tck_cache::engine_version(&mut d) {
        Ok(v) => v.into(),
        Err(e) => json!({"error": e.to_string()}),
    };
    r
}

/// One run; `in_len` bytes of [`dory_in_ptr`] hold the device's JSON. Returns the result JSON's length.
#[no_mangle]
pub extern "C" fn dory_run(in_len: u32) -> u32 {
    std::panic::set_hook(Box::new(|p| say(&format!("panic: {p}"))));
    let dev = IN.with(|b| {
        let b = b.borrow();
        let n = (in_len as usize).min(b.len());
        serde_json::from_slice::<Value>(&b[..n])
    });
    let v = match dev {
        Ok(d) => run(found(&d)),
        Err(e) => json!({"error": format!("the page's device JSON: {e}")}),
    }
    .to_string()
    .into_bytes();
    OUT.with(|o| {
        *o.borrow_mut() = v;
        o.borrow().len() as u32
    })
}
