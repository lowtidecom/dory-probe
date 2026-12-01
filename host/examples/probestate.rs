//! The probe's SWD engine state over its USB task (G6796), and the unstick request:
//!   cargo run --example probestate -- SERIAL [unstick]
//! Until the command table (session A) has a `dory` command for it.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let serial = a.get(1).map(String::as_str);
    let unstick = a.get(2).is_some_and(|s| s == "unstick");
    match dory_probe::usb::probe_state(serial, unstick) {
        Ok(s) => {
            println!("stalls {}, kicks {}, calls dropped with the engine off {}, wire {}", s.stalls, s.kicks, s.off_calls, if s.wire_held { "held" } else { "free" });
            println!("now:  {}", s.now.words());
            println!("last: {} ({})", s.last.words(), s.where_words());
            for (i, c) in s.trail.iter().enumerate() {
                println!("  trail[{i}] {c}");
            }
            println!("raw last: {:08x?}", s.last);
        }
        Err(e) => {
            eprintln!("probestate: {e}");
            std::process::exit(1);
        }
    }
}
