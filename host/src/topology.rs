//! The boundary between dory and dulse (dulse-design docs/141 §141.5). dory owns these types.
//! `dory` alone fills a [`Topology`] by discovery; `dulsec` fills it from the chip model and
//! implements [`Annotator`] from the model. dulse never sees the wire protocol, and dory never
//! sees the model format.

use serde::Serialize;

/// A TAP on the JTAG chain, CMSIS-DAP index order (0 = nearest TDO).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tap {
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub idcode: Option<u32>,
    pub ir_len: Option<usize>,
    /// Where `ir_len` came from: "model", "discovery" (the only split that fits), or None.
    pub ir_len_from: Option<&'static str>,
    pub what: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ap {
    pub index: u8,
    pub kind: String,
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub idr: Option<u32>,
    /// The core this AP reaches, when the model says.
    pub core: Option<String>,
    pub secure: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct Topology {
    pub chain: Vec<Tap>,
    #[serde(serialize_with = "crate::hex::opt_u32")]
    pub dpidr: Option<u32>,
    pub aps: Vec<Ap>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Read,
    Write,
}

/// What an access means, from whoever knows the part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct Annotation {
    /// "RCC.CR", or None when nothing names the address.
    pub name: Option<String>,
    /// "HSION=1, HSIRDY=1"
    pub decode: Option<String>,
}

/// A refused access: what it would do, and the way around it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub reason: String,
    pub fix: String,
    pub cite: Option<String>,
}

/// Names and decodes an access, or refuses it. `dory` alone uses [`NoModel`] (an SVD annotator is
/// next); `dulsec` implements this from the chip model, which knows the reads that change state.
pub trait Annotator {
    fn describe(&self, addr: u64, value: u64, op: Op) -> Annotation;
    fn check(&self, addr: u64, op: Op) -> Result<(), Refusal>;
}

/// No names, nothing refused.
pub struct NoModel;

impl Annotator for NoModel {
    fn describe(&self, _: u64, _: u64, _: Op) -> Annotation {
        Annotation::default()
    }
    fn check(&self, _: u64, _: Op) -> Result<(), Refusal> {
        Ok(())
    }
}
