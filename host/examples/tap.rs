//! The UART tap from the bench (docs/148 U1), until `dory uart` exists:
//!   cargo run --example tap -- SERIAL loop N            the UART's own loopback: N bytes out, all back in the tap?
//!   cargo run --example tap -- SERIAL loopread N READS  the same while the engine reads 256 KB of flash READS times
//!   cargo run --example tap -- SERIAL rstcap MS SECS     nRESET low MS ms with the tap armed; what came in SECS s
//!   cargo run --example tap -- SERIAL off
use dory_probe::dap::{Dap, Port};
use dory_probe::engine::{self, Event, Script};
use dory_probe::link::Link;
use dory_probe::uart_tap::*;
use dory_probe::usb::{DoryIface, UsbProbe};
use std::time::{Duration, Instant};

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let serial = a[1].as_str();
    let mut d = DoryIface::open(Some(serial)).expect("open Dory's interface");
    let arg = |i: usize, def: usize| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(def);
    match a[2].as_str() {
        "off" => {
            d.request(&tap_request(0, 0, 0)).unwrap();
            d.request(&loopback_request(0, false)).unwrap();
            println!("tap off, loopback off");
        }
        "rstcap" => {
            let (ms, secs) = (arg(3, 20) as u16, arg(4, 1));
            d.request(&tap_request(0, 115200, 0)).unwrap();
            let f = d.request(&reset_capture_request(1, ms)).unwrap();
            let t0 = reset_capture_ts(&f).unwrap();
            let end = Instant::now() + Duration::from_secs(secs as u64);
            let mut got = 0;
            while Instant::now() < end {
                if let Ok(f) = d.recv(Duration::from_millis(100)) {
                    if let Some(r) = TapRecord::decode(&f) {
                        got += r.data.len();
                        println!("+{} us: {:?}", r.ts_us.wrapping_sub(t0), String::from_utf8_lossy(&r.data));
                    }
                }
            }
            println!("reset released at probe {t0} us; {got} bytes in {secs} s");
            d.request(&tap_request(0, 0, 0)).unwrap();
        }
        mode @ ("loop" | "loopread") => {
            let n = arg(3, 4096);
            let reads = if mode == "loopread" { arg(4, 10) } else { 0 };
            d.request(&tap_request(1, 115200, 0)).unwrap();
            d.request(&loopback_request(0, true)).unwrap();
            // drain anything already in flight
            while d.recv(Duration::from_millis(50)).is_ok() {}
            let mut words_per_read = 0;
            if reads > 0 {
                let mut dap = Dap::new(UsbProbe::open(Some(serial)).unwrap());
                dap.connect(Port::Swd).unwrap();
                dory_probe::doctor::insync(&mut d, 3, true).unwrap();
                dap.swj_clock(40_000_000).unwrap();
                dory_probe::adi::scan_swd(&mut dap).unwrap();
                let mut s = Script::new();
                s.repeat(reads as u32);
                words_per_read = 65536;
                engine::read_script(&mut s, 0, 0x0800_0000, words_per_read, false);
                s.end();
                let f = d.request(&[&[0x01u8][..], &s.0].concat()).unwrap();
                assert_eq!(f.get(1), Some(&0), "script refused");
                std::mem::forget(dap); // keep the connection for the script
            }
            let want = pattern(n);
            let mut sent = 0;
            let mut asked = 0; // bytes in the UARTTX in flight
            let mut got: Vec<u8> = vec![];
            let mut drops = 0;
            let mut records = 0;
            let mut engine_words: Vec<u32> = vec![];
            let mut done = reads == 0;
            let t0 = Instant::now();
            let mut first_ts = None;
            let mut last_ts = 0;
            while (got.len() < n || !done) && t0.elapsed() < Duration::from_secs(60) {
                if sent < n && asked == 0 {
                    // up to 32 bytes at a time; the probe answers how many its FIFO took
                    asked = (n - sent).min(32);
                    d.send(&send_request(0, &want[sent..sent + asked])).unwrap();
                }
                while let Ok(f) = d.recv(Duration::from_millis(if sent < n { 1 } else { 200 })) {
                    if let Some(k) = send_taken(&f) {
                        sent += k;
                        asked = 0;
                    } else if let Some(r) = TapRecord::decode(&f) {
                        first_ts.get_or_insert(r.ts_us);
                        last_ts = r.ts_us;
                        drops = r.drops;
                        records += 1;
                        got.extend_from_slice(&r.data);
                    } else if let Some(e) = engine::decode(&f) {
                        match e {
                            Event::Record { data, .. } => engine_words.extend(engine::block_words(&data).unwrap_or_default()),
                            Event::Done { .. } => done = true,
                        }
                    }
                    if sent < n && asked == 0 {
                        break;
                    }
                }
            }
            let ok = got == want;
            let first_bad = got.iter().zip(&want).position(|(x, y)| x != y);
            println!(
                "{mode}: sent {sent}, tap got {} in {records} records, drops {drops}, {}; {:.2} s (first to last record {} us)",
                got.len(),
                if ok { "every byte, in order".to_string() } else { format!("DIFFERENT (first at {first_bad:?})") },
                t0.elapsed().as_secs_f64(),
                last_ts.wrapping_sub(first_ts.unwrap_or(0))
            );
            if reads > 0 {
                let per = words_per_read as usize;
                let first = &engine_words[..per.min(engine_words.len())];
                let same = engine_words.chunks(per).filter(|c| *c == first).count();
                println!("engine: {} words, {} reads of 256 KB, {} the same as the first", engine_words.len(), engine_words.len() / per, same);
                dory_probe::doctor::insync(&mut d, 3, false).unwrap();
            }
            d.request(&loopback_request(0, false)).unwrap();
            d.request(&tap_request(0, 0, 0)).unwrap();
            if !ok {
                std::process::exit(1);
            }
        }
        x => {
            eprintln!("unknown: {x}");
            std::process::exit(2);
        }
    }
}
