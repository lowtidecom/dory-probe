//! The wasm side of the WebUSB spike (dulse-design docs/148 §148.3, step W0). No wasm-bindgen: a few
//! plain exports, and the imports in `dory_probe::usb` (host/src/web.rs) that the page fills by JSPI
//! or by two workers. The same .wasm serves both; only the page's glue differs.
//!
//! What a run does: drop stale answers (DAP_Delay), read DAP_Info (vendor, product, serial, firmware,
//! capabilities) through the CMSIS-DAP interface, then ask Dory's own interface for its engine version.
//! The result is JSON in [`dory_out_ptr`], [`dory_run`] returns its length.

use dory_probe::dap::Dap;
use dory_probe::usb::{DoryIface, UsbProbe};
use serde_json::{json, Value};
use std::cell::RefCell;

#[link(wasm_import_module = "dory_page")]
extern "C" {
    /// A line for the page's log (panics end up here)
    fn log(ptr: *const u8, len: u32);
}

thread_local! {
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static IN: RefCell<[u8; 256]> = const { RefCell::new([0; 256]) };
}

fn say(s: &str) {
    unsafe { log(s.as_ptr(), s.len() as u32) }
}

/// Where the page writes the serial it opened (at most 256 bytes) before [`dory_run`]
#[no_mangle]
pub extern "C" fn dory_in_ptr() -> *mut u8 {
    IN.with(|b| b.borrow_mut().as_mut_ptr())
}

#[no_mangle]
pub extern "C" fn dory_out_ptr() -> *const u8 {
    OUT.with(|b| b.borrow().as_ptr())
}

fn run(serial: Option<String>) -> Value {
    let mut r = json!({});
    let probe = match UsbProbe::granted(serial.clone()) {
        Ok(p) => p,
        Err(e) => return json!({"error": format!("sync: {e}")}),
    };
    let mut dap = Dap::new(probe);
    match dory_probe::probe_info(&mut dap) {
        Ok(i) => r["dap_info"] = serde_json::to_value(i).unwrap_or(Value::Null),
        Err(e) => {
            r["error"] = format!("DAP_Info: {e}").into();
            return r;
        }
    }
    let mut d = DoryIface::granted(serial);
    r["engine_version"] = match dory_probe::tck_cache::engine_version(&mut d) {
        Ok(v) => v.into(),
        Err(e) => json!({"error": e.to_string()}),
    };
    r
}

/// One run; `serial_len` bytes of [`dory_in_ptr`] hold the serial (0: none). Returns the JSON's length.
#[no_mangle]
pub extern "C" fn dory_run(serial_len: u32) -> u32 {
    std::panic::set_hook(Box::new(|p| say(&format!("panic: {p}"))));
    let serial = IN.with(|b| {
        let b = b.borrow();
        let n = (serial_len as usize).min(b.len());
        (n > 0).then(|| String::from_utf8_lossy(&b[..n]).into_owned())
    });
    let v = run(serial).to_string().into_bytes();
    OUT.with(|o| {
        *o.borrow_mut() = v;
        o.borrow().len() as u32
    })
}
