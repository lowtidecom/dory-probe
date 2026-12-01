//! The probe's SWD engine state over its USB task (G6796), and the unstick request:
//!   cargo run --example probestate -- SERIAL [unstick | button N]
//! Until the command table (session A) has a `dory` command for it.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let serial = a.get(1).map(String::as_str);
    let r = match a.get(2).map(String::as_str) {
        Some("unstick") => dory_probe::usb::probe_state(serial, true),
        Some("button") => dory_probe::usb::probe_request(serial, dory_probe::probe_state::BUTTON_TEST, a.get(3).and_then(|n| n.parse().ok()).unwrap_or(1)),
        _ => dory_probe::usb::probe_state(serial, false),
    };
    match r {
        Ok(s) => {
            println!("stalls {}, kicks {}, calls dropped with the engine off {}, wire {}", s.stalls, s.kicks, s.off_calls, if s.wire_held { "held" } else { "free" });
            println!("now:  {}", s.now.words());
            println!("last: {} ({})", s.last.words(), s.where_words());
            for (i, c) in s.trail.iter().enumerate() {
                println!("  trail[{i}] {c}");
            }
            let b = s.button;
            println!("button: {} reads, {} pressed, {} skipped (core 1 not parked), longest interrupts-off {} us, last {:?}{}", b.reads, b.pressed, b.unparked, b.max_us, b.last, if b.busy { ", still reading" } else { "" });
        }
        Err(e) => {
            eprintln!("probestate: {e}");
            std::process::exit(1);
        }
    }
}
