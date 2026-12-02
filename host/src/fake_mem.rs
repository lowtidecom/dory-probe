//! A fake probe with memory behind AP 0, for testing engine scripts (engine_model.rs) without a board: DAP_Transfer
//! and DAP_TransferBlock to DP SELECT and the MEM-AP's CSW, TAR and DRW, with TAR auto-increment (CSW bits 5:4 = 0b01)
//! wrapping inside its 1 KB block, as ADIv5 allows and the Cortex-M AHB-AP does. Words not set read as 0.
//! `on_read` lets a test make memory change as it is read (a counter, a register that sets a bit).

use crate::dap::{Error, Transport};
use std::collections::BTreeMap;

pub struct FakeMem {
    pub mem: BTreeMap<u32, u32>,
    csw: u32,
    tar: u32,
    /// every DRW access, (address, written value or None for a read)
    pub log: Vec<(u32, Option<u32>)>,
    pub on_read: Option<Box<dyn FnMut(u32, &mut BTreeMap<u32, u32>)>>,
    /// a word that reads as something other than memory (an unclocked register reading 0, say)
    pub read_as: Option<Box<dyn FnMut(u32, &BTreeMap<u32, u32>) -> Option<u32>>>,
    /// false: the write is dropped (address, value); a peripheral the test models takes it here
    pub write_ok: Option<Box<dyn FnMut(u32, u32, &BTreeMap<u32, u32>) -> bool>>,
    /// What an AP read of register 0x8 gives: the MEM-AP's BASE (bank 0xF; banks aren't modelled)
    pub base: u32,
}

impl Default for FakeMem {
    fn default() -> Self {
        FakeMem { mem: BTreeMap::new(), csw: 0, tar: 0, log: vec![], on_read: None, read_as: None, write_ok: None, base: 0xFFFF_FFFF }
    }
}

impl FakeMem {
    pub fn with(words: &[(u32, u32)]) -> Self {
        let mut m = FakeMem::default();
        for &(a, v) in words {
            m.mem.insert(a, v);
        }
        m
    }

    fn drw(&mut self, write: Option<u32>) -> u32 {
        let a = self.tar & !3;
        self.log.push((a, write));
        let v = match write {
            Some(v) => {
                if self.write_ok.as_mut().is_none_or(|f| f(a, v, &self.mem)) {
                    self.mem.insert(a, v);
                }
                v
            }
            None => {
                if let Some(f) = self.on_read.as_mut() {
                    f(a, &mut self.mem);
                }
                match self.read_as.as_mut().and_then(|f| f(a, &self.mem)) {
                    Some(v) => v,
                    None => *self.mem.get(&a).unwrap_or(&0),
                }
            }
        };
        if (self.csw >> 4) & 3 == 1 {
            self.tar = (self.tar & !0x3FF) | ((self.tar + 4) & 0x3FF);
        }
        v
    }

    fn access(&mut self, req: u8, value: u32) -> Option<u32> {
        let (ap, read, a) = (req & 1 != 0, req & 2 != 0, req & 0x0C);
        match (ap, read, a) {
            (false, _, _) => None, // DP: SELECT, ABORT, CTRL/STAT are accepted and not modelled
            (true, false, 0x0) => {
                self.csw = value;
                None
            }
            (true, true, 0x0) => Some(self.csw),
            (true, false, 0x4) => {
                self.tar = value;
                None
            }
            (true, true, 0x4) => Some(self.tar),
            (true, true, 0x8) => Some(self.base),
            (true, false, 0xC) => {
                self.drw(Some(value));
                None
            }
            (true, true, 0xC) => Some(self.drw(None)),
            _ => None,
        }
    }
}

impl Transport for FakeMem {
    fn command(&mut self, r: &[u8]) -> Result<Vec<u8>, Error> {
        match r.first() {
            Some(0x05) => {
                let n = r[2] as usize;
                let (mut i, mut out) = (3, vec![]);
                for _ in 0..n {
                    let req = r[i];
                    i += 1;
                    let v = if req & 2 == 0 {
                        let v = u32::from_le_bytes([r[i], r[i + 1], r[i + 2], r[i + 3]]);
                        i += 4;
                        v
                    } else {
                        0
                    };
                    if let Some(x) = self.access(req, v) {
                        if req & 2 != 0 {
                            out.extend(x.to_le_bytes());
                        }
                    }
                }
                let mut resp = vec![0x05, n as u8, 1];
                resp.extend(out);
                Ok(resp)
            }
            Some(0x06) => {
                let n = u16::from_le_bytes([r[2], r[3]]) as usize;
                let req = r[4];
                let mut resp = vec![0x06, r[2], r[3], 1];
                for k in 0..n {
                    if req & 2 != 0 {
                        let v = self.access(req, 0).unwrap_or(0);
                        resp.extend(v.to_le_bytes());
                    } else {
                        let o = 5 + 4 * k;
                        self.access(req, u32::from_le_bytes([r[o], r[o + 1], r[o + 2], r[o + 3]]));
                    }
                }
                Ok(resp)
            }
            Some(&c) => Ok(vec![c, 0]),
            None => Err(Error::Transport("empty command".into())),
        }
    }
}
