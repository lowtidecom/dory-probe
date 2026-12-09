//! Host side of Dory, the Dulse bring-up probe (dulse-design docs/141).
//!
//! What is here needs no chip model: CMSIS-DAP ([`dap`]), JTAG chain discovery ([`jtag`]), ADIv5
//! over SWD ([`adi`]), and the types `dulsec` fills from a model ([`topology`]). A fake probe
//! ([`fake`]) stands in for hardware in tests.

// the CLI's modules say `dory_probe::` as they did in the binary
extern crate self as dory_probe;

pub mod adi;
pub mod etpu_map;
pub mod bscan;
pub mod bus;
pub mod busrun;
pub mod check;
pub mod clock;
pub mod cortexm;
pub mod dap;
pub mod doctor;
pub mod e200;
pub mod e200_audit;
pub mod e200_client;
pub mod e200_etpu;
pub mod e200_etpu_params;
pub mod e200_results;
pub mod gdb_rsp;
pub mod e200_debug;
pub mod e200_fast;
pub mod e200_follow;
pub mod e200_intc;
pub mod e200_nexus;
pub mod e200_trace;
pub mod e200_multi;
pub mod e200_pmc;
pub mod e200_watch;
pub mod engine;
pub mod engine_model;
pub mod fake;
pub mod fake_bench;
pub mod fake_bs;
pub mod fake_c90;
pub mod fake_core;
pub mod fake_e200;
pub mod fake_map_5777c;
pub mod regs_5777c;
pub mod fake_f4flash;
pub mod fake_f4periph;
pub mod fake_gpio;
pub mod fake_link;
pub mod fake_mem;
pub mod fake_thumb;
pub mod flash;
pub mod flm;
pub mod flash_mpc56;
pub mod flash_c55;
pub mod flashplan;
pub mod interrupt;

pub mod jtag;
pub mod jtag_ir;
pub mod la;
pub mod link;
pub mod live;
pub mod lock;
pub mod package;
pub mod parts;
pub mod pinstate;
pub mod pins;
pub mod pins_find;
pub mod probe_state;
pub mod romtable;
pub mod runctl;
pub mod stub;
pub mod tck;
pub mod tck_cache;
pub mod uart_tap;
pub mod vfs;
pub mod topology;
#[cfg(not(target_family = "wasm"))]
pub mod usb;

// `dory`'s commands: the table, its parser and result shape (cli.rs), and the commands. In the library so `dory
// serve` (serve.rs) and `dory mcp` (mcp.rs) run the same table, and so dulsec can hold a session too.
pub mod arm_cli;
pub mod base_cli;
pub mod bscan_cli;
pub mod check_cli;
pub mod cli;
pub mod commands;
pub mod e200_cli;
pub mod vle_dis;
pub mod e200_safety;
pub mod e200_edma;
pub mod e200_cov;
pub mod flash_cli;
pub mod find_cli;
pub mod la_cli;
pub mod lock_cli;
pub mod mcp;
pub mod part_cli;
pub mod pkg_cli;
pub mod serve;
pub mod tck_cli;
pub mod trig_cli;
#[cfg(not(target_family = "wasm"))]
pub mod ws;
/// On wasm the page does the USB, through WebUSB (step W0 of dulse-design docs/148)
#[cfg(target_family = "wasm")]
#[path = "web.rs"]
pub mod usb;

use dap::{Capabilities, Dap, Error, Port, Transport};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProbeInfo {
    pub vendor: String,
    pub product: String,
    pub serial: String,
    pub firmware: String,
    pub capabilities: Capabilities,
}

impl ProbeInfo {
    /// CMSIS-DAP lets a probe answer the DAP_Info strings empty and leave them to USB, and debugprobe does:
    /// fill those from the USB descriptor (the firmware version from bcdDevice). Native and WebUSB both use this.
    pub fn fill_from_descriptor(&mut self, product: &str, serial: Option<&str>, device_version: u16) {
        if self.product.is_empty() {
            self.product = product.to_string();
        }
        if self.serial.is_empty() {
            self.serial = serial.unwrap_or_default().to_string();
        }
        if self.firmware.is_empty() {
            let v = device_version;
            self.firmware = format!("{:x}.{:02x} (USB bcdDevice)", v >> 8, v & 0xff);
        }
    }
}

pub fn probe_info<T: Transport>(dap: &mut Dap<T>) -> Result<ProbeInfo, Error> {
    Ok(ProbeInfo {
        vendor: dap.info_string(dap::info::VENDOR)?,
        product: dap.info_string(dap::info::PRODUCT)?,
        serial: dap.info_string(dap::info::SERIAL)?,
        firmware: dap.info_string(dap::info::FIRMWARE_VERSION)?,
        capabilities: dap.capabilities()?,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Scan {
    pub probe: ProbeInfo,
    /// None when the probe has no JTAG, or JTAG was skipped.
    #[serde(serialize_with = "hex::outcome")]
    pub jtag: Option<Result<jtag::ChainScan, String>>,
    #[serde(serialize_with = "hex::outcome")]
    pub swd: Option<Result<adi::SwdScan, String>>,
}

/// JSON for agents (docs/141 Q9): IDs as "0x4ba00477" strings, results as {"ok": ..} or
/// {"error": ".."}.
pub mod hex {
    use serde::{Serialize, Serializer};

    pub fn u32<S: Serializer>(v: &u32, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{v:#010x}"))
    }

    pub fn opt_u32<S: Serializer>(v: &Option<u32>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(v) => u32(v, s),
            None => s.serialize_none(),
        }
    }

    pub fn outcome<T: Serialize, S: Serializer>(v: &Option<Result<T, String>>, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(rename_all = "lowercase")]
        enum Outcome<'a, T> {
            Ok(&'a T),
            Error(&'a str),
        }
        match v {
            None => s.serialize_none(),
            Some(Ok(t)) => Outcome::Ok(t).serialize(s),
            Some(Err(e)) => Outcome::<T>::Error(e).serialize(s),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ScanOptions {
    pub jtag: bool,
    pub swd: bool,
    pub clock_hz: u32,
}

impl Default for ScanOptions {
    fn default() -> Self {
        ScanOptions { jtag: true, swd: true, clock_hz: 1_000_000 }
    }
}

/// What a scan says when it skips SWD on a chain with no Arm TAP
pub const NOT_ARM: &str = "not tried: the chain's TAPs aren't Arm's";

/// Discovery with no model: the probe, the JTAG chain, then the DP and APs over SWD. JTAG goes
/// first because SWD is reached from JTAG by the switch sequence. Each half's failure is kept as
/// that half's result, so a target that only does SWD still gets its SWD scan.
pub fn scan<T: Transport>(dap: &mut Dap<T>, opts: ScanOptions) -> Result<Scan, Error> {
    let probe = probe_info(dap)?;
    let jtag = if opts.jtag && probe.capabilities.jtag {
        Some(
            (|| {
                dap.connect(Port::Jtag)?;
                dap.swj_clock(opts.clock_hz)?;
                // a part left in SWD by an earlier session answers JTAG only after the switch
                dap.jtag_from_swd()?;
                jtag::scan_chain(dap)
            })()
            .map_err(|e| e.to_string()),
        )
    } else {
        None
    };
    // an e200 has no SWD, and SWD's TMS traffic would walk its JTAGC's TAP through IR scans: not tried on such a chain
    let e200 = matches!(&jtag, Some(Ok(c)) if c.taps.iter().any(|t| t.idcode.is_some_and(jtag::is_e200)));
    // a chain whose every TAP has an IDCODE and none is Arm's (JEP106 0x23B in bits 11:1) has no SW-DP either
    // (G7065): SWD's sequences would only walk those TAPs about. `--swd-only` skips the chain, so it still tries.
    let not_arm = matches!(&jtag, Some(Ok(c)) if !c.taps.is_empty() && c.taps.iter().all(|t| t.idcode.is_some_and(|i| (i >> 1) & 0x7FF != 0x23B)));
    let swd = if e200 {
        Some(Err("not tried: the JTAG chain has an e200 JTAGC (no SWD; `dory e200` or `dory bs`)".to_string()))
    } else if not_arm && opts.swd {
        Some(Err(NOT_ARM.to_string()))
    } else if opts.swd && probe.capabilities.swd {
        Some(
            (|| {
                dap.swj_clock(opts.clock_hz)?;
                adi::scan_swd(dap)
            })()
            .map_err(|e| e.to_string()),
        )
    } else {
        None
    };
    let _ = dap.disconnect();
    Ok(Scan { probe, jtag, swd })
}

/// What discovery alone puts in a [`topology::Topology`]: IR lengths only where exactly one split
/// fits the capture pattern.
pub fn topology_from_scan(s: &Scan) -> topology::Topology {
    let mut t = topology::Topology::default();
    if let Some(Ok(c)) = &s.jtag {
        let guess = c.ir.as_ref().and_then(|ir| ir.guess().map(|g| g.to_vec()));
        for tap in &c.taps {
            let ir_len = guess.as_ref().map(|g| g[tap.index]);
            t.chain.push(topology::Tap {
                idcode: tap.idcode,
                ir_len,
                ir_len_from: ir_len.map(|_| "discovery"),
                what: tap.idcode.and_then(jtag::known_part),
            });
        }
    }
    if let Some(Ok(w)) = &s.swd {
        t.dpidr = Some(w.dpidr.raw);
        for ap in &w.aps {
            t.aps.push(topology::Ap { index: ap.index, kind: ap.kind.clone(), idr: Some(ap.idr), core: None, secure: None });
        }
    }
    t
}

#[cfg(test)]
mod scan_tests {
    use super::*;
    use fake::{FakeProbe, FakeTap};

    /// A chain of two non-Arm TAPs (JEP106 0x049 and 0x021), with a DP that would answer SWD if asked
    fn not_arm() -> FakeProbe {
        FakeProbe::new(
            vec![
                FakeTap { ir_len: 6, ir_capture: 0b000001, idcode: Some(0x1363_1093), idcode_opcode: 0b001001 },
                FakeTap { ir_len: 8, ir_capture: 0b00000001, idcode: Some(0x0128_1043), idcode_opcode: 0b11100000 },
            ],
            Some(fake::FakeDp { dpidr: 0x2BA0_1477, aps: vec![(0, 0x2477_0011)], powers_up: true }),
        )
    }

    #[test]
    fn swd_is_skipped_on_a_chain_with_no_arm_tap() {
        let mut dap = Dap::new(not_arm());
        let s = scan(&mut dap, ScanOptions::default()).unwrap();
        assert!(matches!(&s.jtag, Some(Ok(c)) if c.taps.len() == 2));
        assert_eq!(s.swd.as_ref().unwrap().as_ref().unwrap_err(), NOT_ARM);
        // --swd-only: no chain read, so SWD is tried, and the DP answers
        let mut dap = Dap::new(not_arm());
        let s = scan(&mut dap, ScanOptions { jtag: false, ..ScanOptions::default() }).unwrap();
        assert!(matches!(&s.swd, Some(Ok(_))), "{:?}", s.swd);
        // one Arm TAP on the chain (the F4's JTAG-DP): tried
        let mut dap = Dap::new(FakeProbe::stm32f4_like());
        let s = scan(&mut dap, ScanOptions::default()).unwrap();
        assert!(matches!(&s.swd, Some(Ok(_))), "{:?}", s.swd);
    }
}
