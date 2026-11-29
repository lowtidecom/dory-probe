//! A JTAG-DP read through a Dory: the chain configured with the IR lengths given, then DPIDR, debug power-up, the
//! AP IDRs, and two words read through AP 0 (a MEM-AP). Bench check for the JTAG transfer path, ahead of `dory scan`
//! doing it.
//!
//!     cargo run --release --example jtagdp -- SERIAL IR0,IR1,.. [ADDR ..]
//!
//! IR lengths are in CMSIS-DAP order (0 nearest TDO); the DP is device 0.

use dory_probe::adi::*;
use dory_probe::dap::{Access, Dap, Port};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let serial = a.first().ok_or("usage: jtagdp SERIAL IR0,IR1,.. [ADDR ..]")?;
    let irs: Vec<u8> = a.get(1).ok_or("IR lengths")?.split(',').map(|s| s.parse()).collect::<Result<_, _>>()?;
    let addrs: Vec<u32> = a[2..].iter().map(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16)).collect::<Result<_, _>>()?;
    let mut dap = Dap::new(dory_probe::usb::UsbProbe::open(Some(serial))?);
    dap.connect(Port::Jtag)?;
    dap.swj_clock(1_000_000)?;
    dory_probe::jtag::reset_to_idle(&mut dap)?;
    dap.jtag_configure(&irs)?;
    dap.transfer_configure(0, 64, 0)?;
    let dpidr = dap.transfer(&[Access::DpRead(DP_DPIDR)])?[0];
    println!("DPIDR {dpidr:#010x}");
    dap.transfer(&[Access::DpWrite(DP_CTRL_STAT, CDBGPWRUPREQ | CSYSPWRUPREQ | 0x32)])?; // and clear the sticky errors
    let cs = dap.transfer(&[Access::DpRead(DP_CTRL_STAT)])?[0];
    println!("CTRL/STAT {cs:#010x}");
    for ap in 0..2u32 {
        let idr = dap.transfer(&[Access::DpWrite(DP_SELECT, (ap << 24) | 0xF0), Access::ApRead(AP_IDR)])?[0];
        println!("AP{ap} IDR {idr:#010x} {}", ap_kind(idr));
    }
    // AP 0, bank 0: CSW (0x00) 32-bit, no increment; TAR (0x04); DRW (0x0C)
    dap.transfer(&[Access::DpWrite(DP_SELECT, 0), Access::ApWrite(0x0, 0x2300_0002)])?;
    for addr in addrs {
        let v = dap.transfer(&[Access::ApWrite(0x4, addr), Access::ApRead(0xC)])?[0];
        println!("{addr:#010x}: {v:#010x}");
    }
    dap.disconnect()?;
    Ok(())
}
