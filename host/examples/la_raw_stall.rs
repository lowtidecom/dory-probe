//! Bench (docs/153 Q3): a capture armed with any pin count and rate, past the host's limits, to see the RXSTALL
//! check work. `cargo run --release --example la_raw_stall SERIAL COUNT RATE`; 32 pins at 150 MHz overflows.
use dory_probe::la;
use std::time::Duration;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (serial, count, rate) = (&a[1], a[2].parse::<u8>().unwrap(), a[3].parse::<f64>().unwrap());
    let mut d = dory_probe::usb::DoryIface::open(Some(serial)).unwrap();
    let arm = la::Arm { base: 0, count, rate_hz: rate, words: la::MAX_WORDS, trig: la::Trig::Now, pre_words: 0 };
    let r = la::arm(&mut d, &arm).unwrap();
    let c = la::fetch(&mut d, Duration::from_secs(3)).unwrap();
    println!("count {count} rate {rate}: arm {r:?}, words {}, stalled {}, complete {}", c.words.len(), c.stalled, c.complete);
}
