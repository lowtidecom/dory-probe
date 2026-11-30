//! Bench diagnostic (G6920): raw CMSIS-DAP v2 packets to one probe, no sync, no clear_halt.
//! rawdap SERIAL [drain|clear|HEX...]...  each HEX arg is one request (e.g. 090100), sent then one IN read
use std::time::Duration;
use nusb::transfer::{Direction, EndpointType, RequestBuffer};
use dory_probe::usb::with_timeout;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let info = nusb::list_devices().unwrap().find(|d| d.serial_number() == Some(&a[1]) && d.product_string().is_some_and(|p| p.contains("CMSIS-DAP"))).expect("probe");
    let dev = info.open().unwrap();
    let cfg = dev.active_configuration().unwrap();
    let mut pick = None;
    for alt in cfg.interface_alt_settings() {
        if alt.class() != 0xFF || alt.subclass() != 0 || alt.protocol() != 0 { continue; }
        let bulk = |dir| alt.endpoints().find(|e| e.transfer_type() == EndpointType::Bulk && e.direction() == dir).map(|e| e.address());
        if let (Some(o), Some(i)) = (bulk(Direction::Out), bulk(Direction::In)) { pick = Some((alt.interface_number(), o, i)); break; }
    }
    let (n, o, i) = pick.unwrap();
    let iface = dev.claim_interface(n).unwrap();
    let t = Duration::from_millis(1000);
    for s in &a[2..] {
        match s.as_str() {
            "drain" => { let mut k = 0; while let Some(r) = with_timeout(iface.bulk_in(i, RequestBuffer::new(512)), Duration::from_millis(200)) { println!("drain: {:02x?}", r.into_result()); k += 1; if k > 70 { break; } } println!("drained {k}"); }
            "clear" => { println!("clear in {:?} out {:?}", iface.clear_halt(i), iface.clear_halt(o)); }
            "read10" => { println!("read10: {:?}", with_timeout(iface.bulk_in(i, RequestBuffer::new(512)), Duration::from_millis(10)).map(|r| r.into_result())); }
            "read" => { println!("read: {:?}", with_timeout(iface.bulk_in(i, RequestBuffer::new(512)), t).map(|r| r.into_result())); }
            h => {
                let b: Vec<u8> = (0..h.len()).step_by(2).map(|k| u8::from_str_radix(&h[k..k + 2], 16).unwrap()).collect();
                let w = with_timeout(iface.bulk_out(o, b.clone()), t).map(|r| r.into_result().map(|x| x.actual_length()));
                println!("> {b:02x?}: out {w:?}");
                if matches!(w, Some(Ok(_))) { println!("< {:?}", with_timeout(iface.bulk_in(i, RequestBuffer::new(512)), t).map(|r| r.into_result())); }
            }
        }
    }
}
