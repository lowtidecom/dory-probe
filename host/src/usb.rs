//! CMSIS-DAP v2 over USB bulk endpoints (nusb, no libusb). Finds probes by the "CMSIS-DAP" in
//! their product string, as pyocd and OpenOCD do, then the vendor-class interface with two bulk
//! endpoints.
//!
//! Not yet run against a probe: the bulk calls have no timeout (nusb 0.1 has none), so a probe that
//! stops answering hangs the call.

use crate::dap::{Error, Transport};
use futures_lite::future::block_on;
use nusb::transfer::{Direction, EndpointType, RequestBuffer};

#[derive(Debug, Clone)]
pub struct Found {
    pub vendor_id: u16,
    pub product_id: u16,
    pub product: String,
    pub serial: Option<String>,
}

fn usb_err(e: impl std::fmt::Display) -> Error {
    Error::Transport(e.to_string())
}

/// Every attached device whose product string says CMSIS-DAP.
pub fn list() -> Result<Vec<Found>, Error> {
    Ok(nusb::list_devices()
        .map_err(usb_err)?
        .filter_map(|d| {
            let product = d.product_string()?.to_string();
            if !product.contains("CMSIS-DAP") {
                return None;
            }
            Some(Found {
                vendor_id: d.vendor_id(),
                product_id: d.product_id(),
                product,
                serial: d.serial_number().map(str::to_string),
            })
        })
        .collect())
}

pub struct UsbProbe {
    iface: nusb::Interface,
    ep_out: u8,
    ep_in: u8,
    pub found: Found,
}

impl UsbProbe {
    /// Open the probe with this serial, or the only CMSIS-DAP probe attached when `serial` is None.
    pub fn open(serial: Option<&str>) -> Result<Self, Error> {
        let mut matches: Vec<nusb::DeviceInfo> = nusb::list_devices()
            .map_err(usb_err)?
            .filter(|d| d.product_string().is_some_and(|p| p.contains("CMSIS-DAP")))
            .filter(|d| serial.is_none_or(|s| d.serial_number() == Some(s)))
            .collect();
        let info = match matches.len() {
            0 => return Err(Error::Transport(match serial {
                Some(s) => format!("no CMSIS-DAP probe with serial {s}"),
                None => "no CMSIS-DAP probe attached".into(),
            })),
            1 => matches.remove(0),
            n => return Err(Error::Transport(format!("{n} CMSIS-DAP probes attached: pick one with --probe SERIAL (dory list)"))),
        };
        let found = Found {
            vendor_id: info.vendor_id(),
            product_id: info.product_id(),
            product: info.product_string().unwrap_or_default().to_string(),
            serial: info.serial_number().map(str::to_string),
        };
        let dev = info.open().map_err(usb_err)?;
        let cfg = dev.active_configuration().map_err(usb_err)?;
        // The CMSIS-DAP v2 interface: vendor class, one bulk OUT and one bulk IN endpoint.
        let mut pick = None;
        for alt in cfg.interface_alt_settings() {
            if alt.class() != 0xFF {
                continue;
            }
            let bulk = |dir| alt.endpoints().find(|e| e.transfer_type() == EndpointType::Bulk && e.direction() == dir).map(|e| e.address());
            if let (Some(o), Some(i)) = (bulk(Direction::Out), bulk(Direction::In)) {
                pick = Some((alt.interface_number(), o, i));
                break;
            }
        }
        let (n, ep_out, ep_in) = pick.ok_or_else(|| Error::Transport("no CMSIS-DAP v2 (bulk) interface on the probe".into()))?;
        let iface = dev.claim_interface(n).map_err(usb_err)?;
        Ok(UsbProbe { iface, ep_out, ep_in, found })
    }
}

impl Transport for UsbProbe {
    fn command(&mut self, request: &[u8]) -> Result<Vec<u8>, Error> {
        block_on(self.iface.bulk_out(self.ep_out, request.to_vec())).into_result().map_err(usb_err)?;
        block_on(self.iface.bulk_in(self.ep_in, RequestBuffer::new(512))).into_result().map_err(usb_err)
    }
}
