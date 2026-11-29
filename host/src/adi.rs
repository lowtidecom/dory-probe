//! ADIv5 over SWD: what can be found with no chip model. The DP (DPIDR), debug power-up, and
//! which APs answer with a non-zero IDR (ADIv5.2 §C1.2, §B2.2). DAP_Transfer handles posted AP
//! reads itself, so each AP read here returns its own value.

use crate::dap::{Access, Dap, Error, Port, Transport};
use serde::Serialize;

pub const DP_DPIDR: u8 = 0x0;
pub const DP_ABORT: u8 = 0x0;
pub const DP_CTRL_STAT: u8 = 0x4;
pub const DP_SELECT: u8 = 0x8;
pub const AP_IDR: u8 = 0xC; // in bank 0xF: address 0xFC

pub const CDBGPWRUPREQ: u32 = 1 << 28;
pub const CDBGPWRUPACK: u32 = 1 << 29;
pub const CSYSPWRUPREQ: u32 = 1 << 30;
pub const CSYSPWRUPACK: u32 = 1 << 31;

/// APs probed. ADIv5 allows 256; real parts put theirs at the start.
pub const MAX_APS: u8 = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dpidr {
    #[serde(serialize_with = "crate::hex::u32")]
    pub raw: u32,
    pub version: u8,
    pub designer: u16,
    pub partno: u8,
    pub revision: u8,
}

impl Dpidr {
    pub fn decode(raw: u32) -> Self {
        Dpidr {
            raw,
            designer: ((raw >> 1) & 0x7FF) as u16,
            version: ((raw >> 12) & 0xF) as u8,
            partno: ((raw >> 20) & 0xFF) as u8,
            revision: (raw >> 28) as u8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApFound {
    pub index: u8,
    #[serde(serialize_with = "crate::hex::u32")]
    pub idr: u32,
    /// From IDR: "AHB-AP", "APB-AP", "AXI-AP", "JTAG-AP", or the raw class and type.
    pub kind: String,
}

pub fn ap_kind(idr: u32) -> String {
    let class = (idr >> 13) & 0xF;
    let ty = idr & 0xF;
    if idr == 0 {
        // nothing there: an AP index with no AP reads IDR as 0 (class 0, type 0 alone would look like a JTAG-AP)
        return "none".into();
    }
    match (class, ty) {
        (0x8, 0x1) => "AHB3-AP".into(),
        (0x8, 0x2) => "APB2/3-AP".into(),
        (0x8, 0x4) => "AXI3/4-AP".into(),
        (0x8, 0x5) => "AHB5-AP".into(),
        (0x8, 0x6) => "APB4-AP".into(),
        (0x8, 0x7) => "AXI5-AP".into(),
        (0x8, 0x8) => "AHB5-AP (HPROT)".into(),
        (0x0, 0x0) => "JTAG-AP".into(),
        _ => format!("class {class:#x} type {ty:#x}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SwdScan {
    pub dpidr: Dpidr,
    pub powered_up: bool,
    pub aps: Vec<ApFound>,
}

/// Connect SWD, switch from JTAG with a line reset, read DPIDR (which also clears the line
/// reset state), clear sticky errors, power up the debug domain, and read every AP's IDR.
pub fn scan_swd<T: Transport>(dap: &mut Dap<T>) -> Result<SwdScan, Error> {
    dap.connect(Port::Swd)?;
    dap.transfer_configure(0, 64, 0)?;
    dap.swd_line_reset_from_jtag()?;
    let raw = dap.transfer(&[Access::DpRead(DP_DPIDR)])?[0];
    // ABORT: clear STKCMPCLR, STKERRCLR, WDERRCLR, ORUNERRCLR
    dap.transfer(&[Access::DpWrite(DP_ABORT, 0x1E)])?;
    dap.transfer(&[Access::DpWrite(DP_CTRL_STAT, CDBGPWRUPREQ | CSYSPWRUPREQ)])?;
    let mut powered_up = false;
    for _ in 0..100 {
        let cs = dap.transfer(&[Access::DpRead(DP_CTRL_STAT)])?[0];
        if cs & (CDBGPWRUPACK | CSYSPWRUPACK) == (CDBGPWRUPACK | CSYSPWRUPACK) {
            powered_up = true;
            break;
        }
    }
    let mut aps = vec![];
    if powered_up {
        for index in 0..MAX_APS {
            let select = ((index as u32) << 24) | 0xF0; // APBANKSEL 0xF
            let idr = dap.transfer(&[Access::DpWrite(DP_SELECT, select), Access::ApRead(AP_IDR)])?[0];
            if idr != 0 {
                aps.push(ApFound { index, idr, kind: ap_kind(idr) });
            }
        }
        dap.transfer(&[Access::DpWrite(DP_SELECT, 0)])?;
    }
    Ok(SwdScan { dpidr: Dpidr::decode(raw), powered_up, aps })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpidr_fields() {
        // 0x2BA01477: Arm (designer 0x23B), DPv1, partno 0xBA, revision 2
        let d = Dpidr::decode(0x2BA0_1477);
        assert_eq!(d.designer, 0x23B);
        assert_eq!(d.version, 1);
        assert_eq!(d.partno, 0xBA);
        assert_eq!(d.revision, 2);
    }

    #[test]
    fn ap_kinds() {
        // Cortex-M4 AHB-AP IDR 0x24770011: class 0x8 (MEM-AP), type 0x1 (AHB3)
        assert_eq!(ap_kind(0x2477_0011), "AHB3-AP");
        // class 0, type 0
        assert_eq!(ap_kind(0x0476_0010), "JTAG-AP");
        // an index with no AP
        assert_eq!(ap_kind(0), "none");
    }
}
