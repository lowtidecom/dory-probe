//! Nexus 3 read/write access on an e200 core: memory read and written over the system bus by the core's
//! Nexus module, through the OnCE, without stopping the core (e200z759n3 CRM Rev. 2 §13.4.13-13.4.15 and
//! §13.5).
//!
//! The OCMD NEXUS3-ACCESS (register select 0x7C) hands the OnCE's DR to the Nexus module. Each Nexus register
//! access is then two DR passes: an 8-bit select, the register index above a read/write bit (1 = write),
//! then the register's 32 bits, LSB first, captured for a read and updated for a write.
//!
//! A memory access: the address into RWA, then RWCS with AC (start), RW, the size and a count. A read's data
//! is in RWD once RWCS shows DV, and reading RWD starts the next access of a block; a write starts when RWD
//! is written, and RWCS shows DV while it hasn't finished. ERR is a bus error (Table 13-25).
//!
//! RWD holds the bus's bytes in lane order, little end first: on the MPC5777C (bench 2026-12-04) SIU_RSR read
//! 0x808000C0 through RWD and 0xC0008080 with an injected e_lwz. Words are byte-swapped going in and out.

use crate::dap::Error;
use crate::e200::{rs, value, Jtag, Once, Osr, Scan, OCMD_LEN};
use crate::clock::Instant;

/// Nexus register indices (CRM Table 13-8)
pub mod reg {
    pub const DID: u8 = 0x0;
    pub const DC1: u8 = 0x2;
    pub const DC2: u8 = 0x3;
    pub const RWCS: u8 = 0x7;
    pub const RWA: u8 = 0x9;
    pub const RWD: u8 = 0xA;
}

/// RWCS fields (CRM Table 13-24), as integers on the 32 bits shifted LSB first
pub mod rwcs {
    pub const AC: u32 = 1 << 31;
    pub const RW: u32 = 1 << 30;
    pub const SZ_WORD: u32 = 2 << 27;
    pub const SZ_DOUBLE: u32 = 3 << 27;
    pub const CNT_SHIFT: u32 = 2;
    /// CNT is 14 bits
    pub const CNT_MAX: usize = 0x3FFF;
    pub const ERR: u32 = 2;
    pub const DV: u32 = 1;
}

/// How many words go to one batch of scans
const PER: usize = 128;

fn err(s: impl Into<String>) -> Error {
    Error::Transport(s.into())
}

fn select(idx: u8, write: bool) -> Scan {
    Scan::dr(((idx as u128) << 1) | write as u128, 8)
}

fn ocmd() -> Scan {
    Scan::ir(rs::NEXUS3 as u64, OCMD_LEN)
}

/// RWD for an 8- or 16-bit access of `v`, as SW37 found it on the MPC5777C (G9167): a byte in bits 7:0, a halfword
/// in 15:0 with its bytes swapped as a word's are. [`sub_value`] undoes it
pub fn sub_rwd(v: u32, bytes: u32) -> u32 {
    if bytes == 2 { (v as u16).swap_bytes() as u32 } else { v & 0xFF }
}

/// The value an 8- or 16-bit read's RWD holds (SW37's layout)
pub fn sub_value(rwd: u32, bytes: u32) -> u32 {
    sub_rwd(rwd, bytes)
}

/// Bytes or words a 64-bit access moves: the size asked for
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Word,
    /// Two words per access, RWD shifted twice, the lower address first. The MPC5777C's SRAM keeps ECC per
    /// doubleword: a 32-bit write to a doubleword never written is a read-modify-write of bad ECC, which the
    /// Nexus access reports as RWCS ERR (bench 2026-12-04), so the first write to SRAM wants this.
    Double,
}

impl Size {
    fn bits(self) -> u32 {
        match self {
            Size::Word => rwcs::SZ_WORD,
            Size::Double => rwcs::SZ_DOUBLE,
        }
    }
    fn words(self) -> usize {
        match self {
            Size::Word => 1,
            Size::Double => 2,
        }
    }
}

impl<J: Jtag> Once<J> {
    /// One Nexus register by index
    pub fn nexus_read(&mut self, idx: u8) -> Result<u32, Error> {
        let r = self.j.scans(&[ocmd(), select(idx, false), Scan::dr(0, 32)])?;
        self.last_osr = Osr(value(&r[0]) as u16);
        Ok(value(&r[2]) as u32)
    }

    pub fn nexus_write(&mut self, idx: u8, v: u32) -> Result<(), Error> {
        // RWCS with AC starts a bus access: every Nexus read or write of memory comes through here or a gated stream
        if idx == reg::RWCS && v & rwcs::AC != 0 {
            self.bus_ok("a Nexus memory access")?;
        }
        let r = self.j.scans(&[ocmd(), select(idx, true), Scan::dr(v as u128, 32)])?;
        self.last_osr = Osr(value(&r[0]) as u16);
        Ok(())
    }

    fn rwcs_wait(&mut self, what: &str, addr: u32, done: impl Fn(u32) -> bool) -> Result<u32, Error> {
        let t = Instant::now();
        loop {
            let s = self.nexus_read(reg::RWCS)?;
            if s & rwcs::ERR != 0 {
                return Err(Error::Fault(format!("Nexus {what} at {addr:#010x}: bus error (RWCS {s:#010x})")));
            }
            if done(s) {
                return Ok(s);
            }
            if t.elapsed() > self.timeout {
                return Err(err(format!("Nexus {what} at {addr:#010x}: RWCS {s:#010x} didn't finish")));
            }
        }
    }

    /// `n` words from `addr` (aligned to the size) over the Nexus read/write access; the core may be running.
    /// With [`Size::Double`] `n` is even, and words come in address order.
    pub fn nexus_read_words(&mut self, addr: u32, n: usize, size: Size) -> Result<Vec<u32>, Error> {
        self.bus_ok("nexus_read_words")?;
        self.g4_ok(addr, 4 * n as u64, "nexus_read_words")?;
        self.window_ok(addr, 4 * n as u64, "nexus_read_words")?;
        let w = size.words();
        if !addr.is_multiple_of(4 * w as u32) || !n.is_multiple_of(w) {
            return Err(err(format!("{addr:#010x}, {n} words: not aligned to the access size")));
        }
        if n / w >= crate::e200_fast::MIN_WORDS && self.j.bulk(&[]).is_some_and(|r| r.is_ok()) {
            return read_bulk(self, addr, n, size);
        }
        let mut out = Vec::with_capacity(n);
        let accesses = n / w;
        let mut done = 0;
        while done < accesses {
            let cnt = rwcs::CNT_MAX.min(accesses - done);
            let a = addr.wrapping_add((4 * w * done) as u32);
            self.nexus_write(reg::RWA, a)?;
            self.nexus_write(reg::RWCS, rwcs::AC | size.bits() | (cnt as u32) << rwcs::CNT_SHIFT)?;
            let mut i = 0;
            while i < cnt {
                let k = PER.min(cnt - i);
                // each access: RWCS (DV says RWD holds it), then RWD once or twice (the last pass starts the next)
                let mut scans = vec![ocmd()];
                for _ in 0..k {
                    scans.push(select(reg::RWCS, false));
                    scans.push(Scan::dr(0, 32));
                    for _ in 0..w {
                        scans.push(select(reg::RWD, false));
                        scans.push(Scan::dr(0, 32));
                    }
                }
                let r = self.j.scans(&scans)?;
                self.last_osr = Osr(value(&r[0]) as u16);
                let per = 2 + 2 * w;
                for j in 0..k {
                    let at = 1 + per * j;
                    let s = value(&r[at + 1]) as u32;
                    let aa = a.wrapping_add((4 * w * (i + j)) as u32);
                    if s & rwcs::ERR != 0 {
                        return Err(Error::Fault(format!("Nexus read at {aa:#010x}: bus error (RWCS {s:#010x})")));
                    }
                    if s & rwcs::DV == 0 {
                        // RWD was read before the data came: what was read is stale and the block's order is lost,
                        // so start again from this access, waiting for each
                        return self.nexus_read_from_slow(addr, out, n, size);
                    }
                    let d: Vec<u32> = (0..w).map(|m| (value(&r[at + 3 + 2 * m]) as u32).swap_bytes()).collect();
                    match size {
                        Size::Word => out.push(d[0]),
                        // the first pass is the word at the lower address (bench 2026-12-04: written this way, an
                        // injected e_lwz reads them back in order)
                        Size::Double => out.extend([d[0], d[1]]),
                    }
                }
                i += k;
            }
            done += cnt;
        }
        Ok(out)
    }

    /// One word from each of `addrs`, in address order as given, in one batch of scans: for each, RWA and RWCS
    /// written, then RWCS and RWD read back (G8873: `safety --timeline`, where one access a batch took three
    /// round trips, 4.4 ms for seven words on the DEVB). A word whose RWCS didn't have DV yet is read again alone
    pub fn nexus_read_each(&mut self, addrs: &[u32]) -> Result<Vec<u32>, Error> {
        self.bus_ok("nexus_read_each")?;
        for a in addrs {
            self.g4_ok(*a, 4, "nexus_read_each")?;
            self.window_ok(*a, 4, "nexus_read_each")?;
        }
        if addrs.iter().any(|a| a & 3 != 0) {
            return Err(err("a word read that isn't word aligned"));
        }
        // on Dory's engine the whole batch is a command or two of DAP_JTAG_Sequence: scans() sent the same scans
        // as many small packets, about 400 us a word on the DEVB (TL35b)
        if self.j.bulk(&[]).is_some_and(|r| r.is_ok()) {
            return read_each_bulk(self, addrs);
        }
        let mut out = Vec::with_capacity(addrs.len());
        for chunk in addrs.chunks(PER) {
            let mut scans = vec![ocmd()];
            for &a in chunk {
                if a & 3 != 0 {
                    return Err(err(format!("{a:#010x} isn't word aligned")));
                }
                scans.push(select(reg::RWA, true));
                scans.push(Scan::dr(a as u128, 32));
                scans.push(select(reg::RWCS, true));
                scans.push(Scan::dr((rwcs::AC | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT) as u128, 32));
                scans.push(select(reg::RWCS, false));
                scans.push(Scan::dr(0, 32));
                scans.push(select(reg::RWD, false));
                scans.push(Scan::dr(0, 32));
            }
            let r = self.j.scans(&scans)?;
            self.last_osr = Osr(value(&r[0]) as u16);
            for (i, &a) in chunk.iter().enumerate() {
                let at = 1 + 8 * i;
                let s = value(&r[at + 5]) as u32;
                if s & rwcs::ERR != 0 {
                    return Err(Error::Fault(format!("Nexus read at {a:#010x}: bus error (RWCS {s:#010x})")));
                }
                if s & rwcs::DV == 0 {
                    out.push(self.nexus_read_from_slow(a, vec![], 1, Size::Word)?[0]);
                } else {
                    out.push((value(&r[at + 7]) as u32).swap_bytes());
                }
            }
        }
        Ok(out)
    }

    /// The rest of a read from `out.len()` words on, one access at a time, waiting for DV before each RWD read
    fn nexus_read_from_slow(&mut self, addr: u32, mut out: Vec<u32>, n: usize, size: Size) -> Result<Vec<u32>, Error> {
        self.redone += 1;
        let w = size.words();
        while out.len() < n {
            let a = addr.wrapping_add(4 * out.len() as u32);
            self.nexus_write(reg::RWA, a)?;
            self.nexus_write(reg::RWCS, rwcs::AC | size.bits() | 1 << rwcs::CNT_SHIFT)?;
            self.rwcs_wait("read", a, |s| s & rwcs::DV != 0)?;
            let d: Vec<u32> = (0..w).map(|_| self.nexus_read(reg::RWD).map(u32::swap_bytes)).collect::<Result<_, _>>()?;
            match size {
                Size::Word => out.push(d[0]),
                Size::Double => out.extend([d[0], d[1]]),
            }
        }
        Ok(out)
    }

    /// One 8- or 16-bit access (RWCS SZ 0 or 1) at `addr`, waited for, and RWD as the Nexus gives it, not
    /// reinterpreted: where a byte or halfword sits in RWD is what SW37 measures (G9167). `write`: RWD's value, raw
    pub fn nexus_sub_raw(&mut self, addr: u32, bytes: u32, write: Option<u32>) -> Result<u32, Error> {
        self.bus_ok("nexus_sub_raw")?;
        self.g4_ok(addr, bytes as u64, "nexus_sub_raw")?;
        if write.is_none() {
            self.window_ok(addr, bytes as u64, "nexus_sub_raw")?;
        }
        let sz = match bytes {
            1 => 0,
            2 => 1 << 27,
            _ => return Err(err(format!("a sub-word access is 1 or 2 bytes, not {bytes}"))),
        };
        if !addr.is_multiple_of(bytes) {
            return Err(err(format!("{addr:#010x}: not aligned to {bytes} bytes")));
        }
        self.nexus_write(reg::RWA, addr)?;
        match write {
            Some(v) => {
                self.nexus_write(reg::RWCS, rwcs::AC | rwcs::RW | sz | 1 << rwcs::CNT_SHIFT)?;
                self.nexus_write(reg::RWD, v)?;
                self.rwcs_wait("write", addr, |s| s & (rwcs::AC | rwcs::DV) == 0)?;
                Ok(v)
            }
            None => {
                self.nexus_write(reg::RWCS, rwcs::AC | sz | 1 << rwcs::CNT_SHIFT)?;
                self.rwcs_wait("read", addr, |s| s & rwcs::DV != 0)?;
                self.nexus_read(reg::RWD)
            }
        }
    }

    /// `words` to `addr` over the Nexus read/write access; the core may be running. Each access's RWCS is read
    /// after its data: DV still set means the write hadn't finished, and the rest go one at a time.
    pub fn nexus_write_words(&mut self, addr: u32, words: &[u32], size: Size) -> Result<(), Error> {
        self.bus_ok("nexus_write_words")?;
        self.g4_ok(addr, 4 * words.len() as u64, "nexus_write_words")?;
        let w = size.words();
        if !addr.is_multiple_of(4 * w as u32) || !words.len().is_multiple_of(w) {
            return Err(err(format!("{addr:#010x}, {} words: not aligned to the access size", words.len())));
        }
        let accesses = words.len() / w;
        let mut done = 0;
        while done < accesses {
            let cnt = rwcs::CNT_MAX.min(accesses - done);
            let a = addr.wrapping_add((4 * w * done) as u32);
            self.nexus_write(reg::RWA, a)?;
            self.nexus_write(reg::RWCS, rwcs::AC | rwcs::RW | size.bits() | (cnt as u32) << rwcs::CNT_SHIFT)?;
            let mut i = 0;
            while i < cnt {
                let k = PER.min(cnt - i);
                let mut scans = vec![ocmd()];
                for j in 0..k {
                    let d = &words[w * (done + i + j)..w * (done + i + j + 1)];
                    let passes: Vec<u32> = match size {
                        Size::Word => vec![d[0]],
                        Size::Double => vec![d[0], d[1]],
                    };
                    for p in passes {
                        scans.push(select(reg::RWD, true));
                        scans.push(Scan::dr(p.swap_bytes() as u128, 32));
                    }
                    scans.push(select(reg::RWCS, false));
                    scans.push(Scan::dr(0, 32));
                }
                let r = self.j.scans(&scans)?;
                self.last_osr = Osr(value(&r[0]) as u16);
                let per = 2 * w + 2;
                for j in 0..k {
                    let s = value(&r[per * (j + 1)]) as u32;
                    let aa = a.wrapping_add((4 * w * (i + j)) as u32);
                    if s & rwcs::ERR != 0 {
                        return Err(Error::Fault(format!("Nexus write at {aa:#010x}: bus error (RWCS {s:#010x})")));
                    }
                    if s & rwcs::DV != 0 {
                        // not finished when RWCS was captured: a later RWD write may have been dropped, so redo from here
                        self.redone += 1;
                        return self.nexus_write_slow(aa, &words[w * (done + i + j)..], size);
                    }
                }
                i += k;
            }
            done += cnt;
        }
        Ok(())
    }

    /// Nexus writes, each `(addr, size, words)`, then a word read at `read` if given, all in one batch of scans
    /// (one USB transfer). Each access's RWCS is captured after it. Unlike [`Once::nexus_write_words`] nothing can
    /// be redone: the later writes in the batch have acted by the time a fault shows, so an ERR or an access still
    /// running (DV) when the next began is an error. The read's word, if its RWCS shows the data valid in the same
    /// batch, else read again on its own.
    pub fn nexus_batch(&mut self, writes: &[(u32, Size, &[u32])], read: Option<u32>) -> Result<Option<u32>, Error> {
        self.bus_ok("nexus_batch")?;
        let mut scans = vec![ocmd()];
        // the scan index of each access's RWCS capture, with its address
        let mut checks: Vec<(usize, u32)> = vec![];
        for &(addr, size, words) in writes {
            let w = size.words();
            if addr % (4 * w as u32) != 0 || words.len() % w != 0 || words.is_empty() || words.len() / w > rwcs::CNT_MAX {
                return Err(err(format!("{addr:#010x}, {} words: not aligned to the access size, or none", words.len())));
            }
            scans.push(select(reg::RWA, true));
            scans.push(Scan::dr(addr as u128, 32));
            scans.push(select(reg::RWCS, true));
            scans.push(Scan::dr((rwcs::AC | rwcs::RW | size.bits() | ((words.len() / w) as u32) << rwcs::CNT_SHIFT) as u128, 32));
            for (j, d) in words.chunks(w).enumerate() {
                for p in d {
                    scans.push(select(reg::RWD, true));
                    scans.push(Scan::dr(p.swap_bytes() as u128, 32));
                }
                scans.push(select(reg::RWCS, false));
                scans.push(Scan::dr(0, 32));
                checks.push((scans.len() - 1, addr.wrapping_add((4 * w * j) as u32)));
            }
        }
        let rd = read.map(|a| {
            scans.push(select(reg::RWA, true));
            scans.push(Scan::dr(a as u128, 32));
            scans.push(select(reg::RWCS, true));
            scans.push(Scan::dr((rwcs::AC | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT) as u128, 32));
            scans.push(select(reg::RWCS, false));
            scans.push(Scan::dr(0, 32));
            scans.push(select(reg::RWD, false));
            scans.push(Scan::dr(0, 32));
            (scans.len() - 3, scans.len() - 1, a)
        });
        let r = self.j.scans(&scans)?;
        self.last_osr = Osr(value(&r[0]) as u16);
        for (k, a) in checks {
            let st = value(&r[k]) as u32;
            if st & rwcs::ERR != 0 {
                return Err(Error::Fault(format!("Nexus write at {a:#010x}: bus error (RWCS {st:#010x})")));
            }
            if st & rwcs::DV != 0 {
                return Err(Error::Fault(format!("Nexus write at {a:#010x}: not finished when the next access began (RWCS {st:#010x}), in a batch that went on")));
            }
        }
        let Some((ks, kd, a)) = rd else {
            return Ok(None);
        };
        let st = value(&r[ks]) as u32;
        if st & rwcs::ERR != 0 {
            return Err(Error::Fault(format!("Nexus read at {a:#010x}: bus error (RWCS {st:#010x})")));
        }
        if st & rwcs::DV != 0 {
            return Ok(Some((value(&r[kd]) as u32).swap_bytes()));
        }
        Ok(Some(self.nexus_read_words(a, 1, Size::Word)?[0]))
    }

    /// Word accesses in order, writes and reads mixed, all in one batch of scans (one USB transfer, so the whole
    /// sequence takes a fraction of a millisecond with nothing from the host between). Each access's RWCS is captured
    /// after it; a write that bus-errored, or was still running when the next began, is an error. A read gives its
    /// word, or None if its data wasn't valid yet when RWD was captured (the caller reads it again if it matters).
    pub fn nexus_seq(&mut self, accs: &[Acc]) -> Result<Vec<Option<u32>>, Error> {
        self.bus_ok("nexus_seq")?;
        let mut scans = vec![ocmd()];
        // per access: (index of the RWCS capture, index of the RWD capture for a read, address)
        let mut at: Vec<(usize, Option<usize>, u32)> = vec![];
        for a in accs {
            let (addr, w) = match *a {
                Acc::W(addr, v) => (addr, Some(v)),
                Acc::R(addr) => (addr, None),
            };
            if !addr.is_multiple_of(4) {
                return Err(err(format!("{addr:#010x}: not word aligned")));
            }
            scans.push(select(reg::RWA, true));
            scans.push(Scan::dr(addr as u128, 32));
            scans.push(select(reg::RWCS, true));
            let rw = if w.is_some() { rwcs::RW } else { 0 };
            scans.push(Scan::dr((rwcs::AC | rw | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT) as u128, 32));
            if let Some(v) = w {
                scans.push(select(reg::RWD, true));
                scans.push(Scan::dr(v.swap_bytes() as u128, 32));
            }
            scans.push(select(reg::RWCS, false));
            scans.push(Scan::dr(0, 32));
            let ks = scans.len() - 1;
            let kd = if w.is_none() {
                scans.push(select(reg::RWD, false));
                scans.push(Scan::dr(0, 32));
                Some(scans.len() - 1)
            } else {
                None
            };
            at.push((ks, kd, addr));
        }
        let r = self.j.scans(&scans)?;
        self.last_osr = Osr(value(&r[0]) as u16);
        let mut out = vec![];
        for (ks, kd, a) in at {
            let st = value(&r[ks]) as u32;
            if st & rwcs::ERR != 0 {
                return Err(Error::Fault(format!("Nexus {} at {a:#010x}: bus error (RWCS {st:#010x})", if kd.is_some() { "read" } else { "write" })));
            }
            match kd {
                None if st & rwcs::DV != 0 => return Err(Error::Fault(format!("Nexus write at {a:#010x}: not finished when the next access began (RWCS {st:#010x}), in a batch that went on"))),
                None => out.push(None),
                Some(k) => out.push((st & rwcs::DV != 0).then(|| (value(&r[k]) as u32).swap_bytes())),
            }
        }
        Ok(out)
    }

    /// Word writes in one scans batch with no RWCS read between them: the quickest Dory gets a run of bus writes out
    /// (six scans a word), for a peripheral that times its steps (the FCCU's CONFIG window). Nothing is checked: the
    /// caller reads back what matters
    pub fn nexus_writes_unchecked(&mut self, w: &[(u32, u32)]) -> Result<(), Error> {
        self.bus_ok("nexus_writes_unchecked")?;
        let mut scans = vec![ocmd()];
        for &(addr, v) in w {
            if !addr.is_multiple_of(4) {
                return Err(err(format!("{addr:#010x}: not word aligned")));
            }
            scans.push(select(reg::RWA, true));
            scans.push(Scan::dr(addr as u128, 32));
            scans.push(select(reg::RWCS, true));
            scans.push(Scan::dr((rwcs::AC | rwcs::RW | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT) as u128, 32));
            scans.push(select(reg::RWD, true));
            scans.push(Scan::dr(v.swap_bytes() as u128, 32));
        }
        let r = self.j.scans(&scans)?;
        self.last_osr = Osr(value(&r[0]) as u16);
        Ok(())
    }

    fn nexus_write_slow(&mut self, addr: u32, words: &[u32], size: Size) -> Result<(), Error> {
        let w = size.words();
        for (j, d) in words.chunks(w).enumerate() {
            let a = addr.wrapping_add((4 * w * j) as u32);
            self.nexus_write(reg::RWA, a)?;
            self.nexus_write(reg::RWCS, rwcs::AC | rwcs::RW | size.bits() | 1 << rwcs::CNT_SHIFT)?;
            match size {
                Size::Word => self.nexus_write(reg::RWD, d[0].swap_bytes())?,
                Size::Double => {
                    self.nexus_write(reg::RWD, d[0].swap_bytes())?;
                    self.nexus_write(reg::RWD, d[1].swap_bytes())?;
                }
            }
            self.rwcs_wait("write", a, |s| s & rwcs::DV == 0)?;
        }
        Ok(())
    }
}

/// One word access of [`Once::nexus_seq`]
#[derive(Clone, Copy, Debug)]
pub enum Acc {
    W(u32, u32),
    R(u32),
}

/// Nexus writes as an engine stream from Run-Test/Idle back to it, as [`Once::nexus_batch`] scans them: per access
/// RWA, RWCS (start), the RWD passes, then RWCS captured (32 wanted bits each, in order)
fn write_stream(st: &mut crate::e200_fast::Stream, writes: &[(u32, Size, &[u32])]) {
    use crate::e200::bits;
    st.ir(rs::NEXUS3, false);
    for &(addr, size, words) in writes {
        let w = size.words();
        st.dr(&bits(reg::RWA as u128 * 2 + 1, 8), 0);
        st.dr(&bits(addr as u128, 32), 0);
        st.dr(&bits(reg::RWCS as u128 * 2 + 1, 8), 0);
        st.dr(&bits((rwcs::AC | rwcs::RW | size.bits() | ((words.len() / w) as u32) << rwcs::CNT_SHIFT) as u128, 32), 0);
        for d in words.chunks(w) {
            for p in d {
                st.dr(&bits(reg::RWD as u128 * 2 + 1, 8), 0);
                st.dr(&bits(p.swap_bytes() as u128, 32), 0);
            }
            st.dr(&bits(reg::RWCS as u128 * 2, 8), 0);
            st.dr(&[false; 32], 32);
        }
    }
    st.idle();
}

/// A one-word Nexus read as an engine stream: RWA, RWCS (start), then RWCS and RWD captured (64 wanted bits)
fn read_stream(addr: u32, rwcs_too: bool) -> crate::e200_fast::Stream {
    use crate::e200::bits;
    let mut st = crate::e200_fast::Stream::default();
    st.ir(rs::NEXUS3, false);
    st.dr(&bits(reg::RWA as u128 * 2 + 1, 8), 0);
    st.dr(&bits(addr as u128, 32), 0);
    st.dr(&bits(reg::RWCS as u128 * 2 + 1, 8), 0);
    st.dr(&bits((rwcs::AC | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT) as u128, 32), 0);
    if rwcs_too {
        st.dr(&bits(reg::RWCS as u128 * 2, 8), 0);
        st.dr(&[false; 32], 32);
    }
    st.dr(&bits(reg::RWD as u128 * 2, 8), 0);
    st.dr(&[false; 32], 32);
    st.idle();
    st
}

/// Where the `n`th wanted bit lands in a DAP_JTAG_Sequence response: its bit index counted from the response's
/// first byte (the command ID and status take bytes 0-1)
fn wanted_bit_at(seqs: &[crate::e200_fast::Seq], n: usize) -> Option<usize> {
    let mut byte = 2;
    let mut seen = 0;
    for s in seqs.iter().filter(|s| s.want != 0) {
        for k in 0..s.tck as usize {
            if s.want >> k & 1 != 0 {
                if seen == n {
                    return Some(8 * byte + k);
                }
                seen += 1;
            }
        }
        byte += (s.tck as usize).div_ceil(8);
    }
    None
}

/// One step of [`Once::nexus_steps`]: writes, then a wait until the word at `poll` has the bits `mask` all set
/// (polled on the probe), then that word read and returned
pub struct Step<'a> {
    pub writes: Vec<(u32, Size, &'a [u32])>,
    pub poll: u32,
    pub mask: u32,
}

impl<J: Jtag> Once<J> {
    /// [`Step`]s run as engine scripts, many to a USB round trip: each step's writes go out, the probe reads
    /// `poll` until `mask` is set (an engine WAITDAP on the word's RWD bits, `timeout` each), then reads it once
    /// more with its RWCS. The polled read can only see a stale RWD while the bits are clear (the last RWD shifted
    /// was this step's own write, or a read that failed the test), so it can't end the wait early. None: the
    /// probe has no engine. Each write's RWCS is checked as [`Once::nexus_batch`] checks it, each final read's DV;
    /// the steps after a failing one have run by then. A wait that times out ends the script: an error.
    pub fn nexus_steps(&mut self, steps: &[Step], timeout: std::time::Duration) -> Option<Result<Vec<u32>, Error>> {
        if let Err(e) = self.bus_ok("nexus_steps") {
            return Some(Err(e));
        }
        // bulk(&[]) runs nothing: it only says whether there's an engine
        self.j.bulk(&[])?.ok()?;
        Some(steps_engine(self, steps, timeout))
    }
}

/// What [`Once::nexus_sample_engine`] brought back
#[derive(Debug, Default)]
pub struct Samples {
    /// One entry a pass: every block's words, in the order asked
    pub rows: Vec<Vec<u32>>,
    /// Passes dropped because a word's RWCS didn't show DV when its RWD was shifted (stale data)
    pub stale: usize,
}

impl<J: Jtag> Once<J> {
    /// The same `blocks` (address, words) read `count` times by the probe's engine, one LOOP the host sends once:
    /// per pass, per block, RWA and RWCS (start, word size, the block's count) then each word's RWCS and RWD
    /// captured, and the pass emitted. `gap_us` waits between passes. The core keeps running and nothing is
    /// halted, as with [`Once::nexus_read_words`]. A word with RWCS ERR is a bus error (Err); a word read before
    /// its data came (DV clear) drops that pass. None: the probe has no engine.
    pub fn nexus_sample_engine(&mut self, blocks: &[(u32, usize)], count: u32, gap_us: u32) -> Option<Result<Samples, Error>> {
        if let Err(e) = self.bus_ok("nexus_sample_engine") {
            return Some(Err(e));
        }
        for (a, n) in blocks {
            if let Err(e) = self.g4_ok(*a, 4 * *n as u64, "nexus_sample_engine").and_then(|()| self.window_ok(*a, 4 * *n as u64, "nexus_sample_engine")) {
                return Some(Err(e));
            }
        }
        self.j.bulk(&[])?.ok()?;
        Some(sample_engine(self, blocks, count, gap_us))
    }
}

/// One pass of [`Once::nexus_sample_engine`] as an engine stream: per word 64 wanted bits, RWCS then RWD
fn sample_stream(blocks: &[(u32, usize)]) -> crate::e200_fast::Stream {
    let mut st = crate::e200_fast::Stream::default();
    sample_into(&mut st, blocks);
    st.idle();
    st
}

/// [`sample_stream`]'s scans, added to `st` (left in an Update state): the NEXUS3 OCMD, then per block RWA, RWCS
/// and per word RWCS and RWD, 64 wanted bits a word
pub(crate) fn sample_into(st: &mut crate::e200_fast::Stream, blocks: &[(u32, usize)]) {
    use crate::e200::bits;
    st.ir(rs::NEXUS3, false);
    for &(addr, n) in blocks {
        st.dr(&bits(reg::RWA as u128 * 2 + 1, 8), 0);
        st.dr(&bits(addr as u128, 32), 0);
        st.dr(&bits(reg::RWCS as u128 * 2 + 1, 8), 0);
        st.dr(&bits((rwcs::AC | rwcs::SZ_WORD | (n as u32) << rwcs::CNT_SHIFT) as u128, 32), 0);
        for _ in 0..n {
            st.dr(&bits(reg::RWCS as u128 * 2, 8), 0);
            st.dr(&[false; 32], 32);
            st.dr(&bits(reg::RWD as u128 * 2, 8), 0);
            st.dr(&[false; 32], 32);
        }
    }
}

fn sample_engine<J: Jtag>(o: &mut Once<J>, blocks: &[(u32, usize)], count: u32, gap_us: u32) -> Result<Samples, Error> {
    use crate::e200_fast::{cmd_bytes, commands, wanted, SCRIPT_ROOM};
    if count == 0 {
        return Ok(Samples::default());
    }
    for &(addr, n) in blocks {
        if !addr.is_multiple_of(4) || n == 0 || n > rwcs::CNT_MAX {
            return Err(err(format!("{addr:#010x}, {n} words: a sample block is 1-{} aligned words", rwcs::CNT_MAX)));
        }
    }
    let cmds = commands(&sample_stream(blocks).seqs());
    let words: usize = blocks.iter().map(|b| b.1).sum();
    let mut s = crate::engine::Script::new();
    s.repeat(count);
    for c in &cmds {
        s.dap(0, &cmd_bytes(c));
    }
    if gap_us > 0 {
        s.delay_us(gap_us);
    }
    s.end();
    if s.0.len() > SCRIPT_ROOM {
        return Err(err(format!("{words} words a pass don't fit one engine script")));
    }
    let recs = o.j.script(&s.0).ok_or_else(|| err("the probe lost its engine"))??;
    if recs.len() != cmds.len() * count as usize {
        return Err(err(format!("the engine sent {} records for {} passes of {} commands", recs.len(), count, cmds.len())));
    }
    let mut out = Samples::default();
    let addrs: Vec<u32> = blocks.iter().flat_map(|&(a, n)| (0..n).map(move |k| a.wrapping_add(4 * k as u32))).collect();
    for pass in recs.chunks(cmds.len()) {
        let mut b = vec![];
        for (c, r) in cmds.iter().zip(pass) {
            b.extend(wanted(c, r)?);
        }
        let mut row = Vec::with_capacity(words);
        let mut stale = false;
        for (w, a) in b.chunks(64).zip(&addrs) {
            let st = value(&w[..32]) as u32;
            if st & rwcs::ERR != 0 {
                return Err(Error::Fault(format!("Nexus read at {a:#010x}: bus error (RWCS {st:#010x})")));
            }
            stale |= st & rwcs::DV == 0;
            row.push((value(&w[32..64]) as u32).swap_bytes());
        }
        if stale {
            out.stale += 1;
        } else {
            out.rows.push(row);
        }
    }
    Ok(out)
}

fn steps_engine<J: Jtag>(o: &mut Once<J>, steps: &[Step], timeout: std::time::Duration) -> Result<Vec<u32>, Error> {
    use crate::e200_fast::{cmd_bytes, commands, wanted, SCRIPT_ROOM};
    use crate::engine::Script;
    let tmo = timeout.as_micros().min(u32::MAX as u128) as u32;
    let mut out = vec![];
    let mut i = 0;
    while i < steps.len() {
        // as many steps as fit a script, with each one's commands kept to decode its records
        let mut s = Script::new();
        let mut plan: Vec<(Vec<Vec<crate::e200_fast::Seq>>, Vec<crate::e200_fast::Seq>)> = vec![];
        while i < steps.len() {
            let st = &steps[i];
            let mut ws = crate::e200_fast::Stream::default();
            write_stream(&mut ws, &st.writes);
            let wcmds = commands(&ws.seqs());
            let poll = read_stream(st.poll, false).seqs();
            let fin = read_stream(st.poll, true).seqs();
            if commands(&poll).len() != 1 || commands(&fin).len() != 1 {
                return Err(err("a Nexus read that doesn't fit one engine command"));
            }
            // the polled word's mask bits, in the response: RWD holds the bus bytes swapped
            let raw = mask_swapped(st.mask);
            let (lo, hi) = (raw.trailing_zeros() as usize, 31 - raw.leading_zeros() as usize);
            let (a, b) = (wanted_bit_at(&poll, lo).ok_or_else(|| err("no RWD bits in the poll"))?, wanted_bit_at(&poll, hi).ok_or_else(|| err("no RWD bits in the poll"))?);
            let off = a / 8;
            if b - 8 * off >= 32 || (0..32).filter(|k| raw >> k & 1 != 0).any(|k| wanted_bit_at(&poll, k).is_none_or(|p| p < 8 * off || p >= 8 * off + 32)) {
                return Err(err(format!("the mask {:#010x} doesn't fit one word of the poll's response", st.mask)));
            }
            let m = (0..32).filter(|k| raw >> k & 1 != 0).fold(0u32, |m, k| m | 1 << (wanted_bit_at(&poll, k).unwrap() - 8 * off));
            let need: usize = wcmds.iter().map(|c| cmd_bytes(c).len() + 4).sum::<usize>() + cmd_bytes(&poll).len() + 17 + cmd_bytes(&fin).len() + 4;
            if !plan.is_empty() && s.0.len() + need > SCRIPT_ROOM {
                break;
            }
            for c in &wcmds {
                s.dap(0, &cmd_bytes(c));
            }
            s.wait(&cmd_bytes(&poll), off as u16, m, m, tmo);
            s.dap(0, &cmd_bytes(&fin));
            plan.push((wcmds, fin));
            i += 1;
        }
        let recs = o.j.script(&s.0).ok_or_else(|| err("the probe lost its engine"))??;
        let first = i - plan.len();
        let mut r = recs.iter();
        for (k, (wcmds, fin)) in plan.iter().enumerate() {
            let st = &steps[first + k];
            // the writes' RWCS captures, in order, one per access chunk
            let mut caps: Vec<bool> = vec![];
            for c in wcmds {
                caps.extend(wanted(c, r.next().ok_or_else(|| err("the engine sent too few records"))?)?);
            }
            let mut addrs = vec![];
            for &(addr, size, words) in &st.writes {
                for j in 0..words.len() / size.words() {
                    addrs.push(addr.wrapping_add((4 * size.words() * j) as u32));
                }
            }
            for (cap, a) in caps.chunks(32).zip(addrs) {
                let v = value(cap) as u32;
                if v & rwcs::ERR != 0 {
                    return Err(Error::Fault(format!("Nexus write at {a:#010x}: bus error (RWCS {v:#010x})")));
                }
                if v & rwcs::DV != 0 {
                    return Err(Error::Fault(format!("Nexus write at {a:#010x}: not finished when the next access began (RWCS {v:#010x}), in a batch that went on")));
                }
            }
            let b = wanted(fin, r.next().ok_or_else(|| err("the engine sent too few records"))?)?;
            let (s1, d) = (value(&b[..32]) as u32, (value(&b[32..64]) as u32).swap_bytes());
            if s1 & rwcs::ERR != 0 || s1 & rwcs::DV == 0 {
                return Err(Error::Fault(format!("Nexus read at {:#010x} after the wait: RWCS {s1:#010x}", st.poll)));
            }
            out.push(d);
        }
        if r.next().is_some() {
            return Err(err("the engine sent too many records"));
        }
    }
    Ok(out)
}

/// A mask on a bus word as it sits in RWD (the bytes swapped)
fn mask_swapped(m: u32) -> u32 {
    m.swap_bytes()
}

/// One access of a block read as the engine runs it: RWCS (whose DV vouches for RWD), then RWD once or twice
fn read_access_stream(w: usize, k: usize) -> crate::e200_fast::Stream {
    use crate::e200::bits;
    let mut st = crate::e200_fast::Stream::default();
    st.ir(rs::NEXUS3, false);
    for _ in 0..k {
        st.dr(&bits(reg::RWCS as u128 * 2, 8), 0);
        st.dr(&[false; 32], 32);
        for _ in 0..w {
            st.dr(&bits(reg::RWD as u128 * 2, 8), 0);
            st.dr(&[false; 32], 32);
        }
    }
    st.idle();
    st
}

/// [`Once::nexus_read_each`] on Dory's engine: the scans for every address as one stream, cut into as few
/// commands as fit, sent once. A word whose RWCS hadn't DV is read again alone
fn read_each_bulk<J: Jtag>(o: &mut Once<J>, addrs: &[u32]) -> Result<Vec<u32>, Error> {
    use crate::e200::bits;
    use crate::e200_fast::{cmd_bytes, commands, wanted};
    let mut st = crate::e200_fast::Stream::default();
    st.ir(rs::NEXUS3, false);
    for &a in addrs {
        st.dr(&bits(reg::RWA as u128 * 2 + 1, 8), 0);
        st.dr(&bits(a as u128, 32), 0);
        st.dr(&bits(reg::RWCS as u128 * 2 + 1, 8), 0);
        st.dr(&bits((rwcs::AC | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT) as u128, 32), 0);
        if o.each_dwell > 0 {
            st.dwell(o.each_dwell);
        }
        st.dr(&bits(reg::RWCS as u128 * 2, 8), 0);
        st.dr(&[false; 32], 32);
        st.dr(&bits(reg::RWD as u128 * 2, 8), 0);
        st.dr(&[false; 32], 32);
    }
    st.idle();
    let parts = commands(&st.seqs());
    let cmds: Vec<(Vec<u8>, u32)> = parts.iter().map(|p| (cmd_bytes(p), 1)).collect();
    let resps = o.j.bulk(&cmds).ok_or_else(|| err("the probe lost its engine"))??;
    let mut b = vec![];
    for (p, r) in parts.iter().zip(&resps) {
        b.extend(wanted(p, r)?);
    }
    if b.len() != 64 * addrs.len() {
        return Err(err(format!("Nexus reads: the engine gave {} bits for {} words", b.len(), addrs.len())));
    }
    let mut out = Vec::with_capacity(addrs.len());
    let mut late = false;
    for (acc, &a) in b.chunks(64).zip(addrs) {
        let word = |k: usize| acc[32 * k..32 * (k + 1)].iter().enumerate().fold(0u32, |v, (j, &x)| if x { v | 1 << j } else { v });
        let s = word(0);
        if s & rwcs::ERR != 0 {
            return Err(Error::Fault(format!("Nexus read at {a:#010x}: bus error (RWCS {s:#010x})")));
        }
        if s & rwcs::DV == 0 {
            late = true;
            out.push(o.nexus_read_from_slow(a, vec![], 1, Size::Word)?[0]);
        } else {
            out.push(word(1).swap_bytes());
        }
    }
    if late {
        o.each_dwell = (2 * o.each_dwell).clamp(8, 512);
    }
    Ok(out)
}

/// [`Once::nexus_read_words`] with the scans packed into one engine command that the probe repeats (as
/// e200_fast.rs does for injected loads): a block costs a few USB round trips. An access whose RWCS hadn't DV
/// when captured, and the rest after it, go through the one-at-a-time path.
fn read_bulk<J: Jtag>(o: &mut Once<J>, addr: u32, n: usize, size: Size) -> Result<Vec<u32>, Error> {
    use crate::e200_fast::{cmd_bytes, commands, wanted};
    let w = size.words();
    let mut per = 1;
    while commands(&read_access_stream(w, per + 1).seqs()).len() == 1 {
        per += 1;
    }
    let mut out: Vec<u32> = Vec::with_capacity(n);
    while out.len() < n {
        let a = addr.wrapping_add(4 * out.len() as u32);
        let cnt = rwcs::CNT_MAX.min((n - out.len()) / w);
        o.nexus_write(reg::RWA, a)?;
        o.nexus_write(reg::RWCS, rwcs::AC | size.bits() | (cnt as u32) << rwcs::CNT_SHIFT)?;
        let (full, rem) = (cnt / per, cnt % per);
        let full_seqs = read_access_stream(w, per).seqs();
        let rem_seqs = read_access_stream(w, rem).seqs();
        let mut cmds = vec![];
        if full > 0 {
            cmds.push((cmd_bytes(&full_seqs), full as u32));
        }
        if rem > 0 {
            cmds.push((cmd_bytes(&rem_seqs), 1));
        }
        let resps = o.j.bulk(&cmds).ok_or_else(|| err("the probe lost its engine"))??;
        let start = out.len();
        for (i, r) in resps.iter().enumerate() {
            let b = wanted(if i < full { &full_seqs } else { &rem_seqs }, r)?;
            for acc in b.chunks(32 * (1 + w)) {
                let word = |k: usize| acc[32 * k..32 * (k + 1)].iter().enumerate().fold(0u32, |v, (j, &x)| if x { v | 1 << j } else { v });
                let s = word(0);
                let aa = addr.wrapping_add(4 * out.len() as u32);
                if s & rwcs::ERR != 0 {
                    return Err(Error::Fault(format!("Nexus read at {aa:#010x}: bus error (RWCS {s:#010x})")));
                }
                if s & rwcs::DV == 0 {
                    return o.nexus_read_from_slow(addr, out, n, size);
                }
                out.extend((1..=w).map(|k| word(k).swap_bytes()));
            }
        }
        if out.len() - start != cnt * w {
            return Err(err(format!("Nexus read at {a:#010x}: the engine gave {} words of {}", out.len() - start, cnt * w)));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap::Dap;
    use crate::e200_fast::{EngineJtag, ModelRunner};
    use crate::fake_e200::FakeE200;

    /// HWSM PB31: software that owns DAC1 as a stack limit keeps it under DORY_SW_DEBUG; without it attach
    /// takes EDM, as Dory's own `watch` needs (the control)
    #[test]
    fn a_dac_the_software_owns_stays_the_softwares_under_sw_debug() {
        for (sw, edm) in [(false, true), (true, false)] {
            let mut f = FakeE200::new_z7();
            f.dbcr0 = crate::e200::dbcr0::DAC1W;
            let mut d = Dap::new(f);
            d.connect(crate::dap::Port::Jtag).unwrap();
            let o = Once::attach_core_with(d, true, crate::e200::IR_ACCESS_AUX_TAP_ONCE, sw).unwrap();
            assert!(!o.halted());
            assert_eq!(o.j.transport.edbcr0 & crate::e200::edbcr0::EDM != 0, edm, "sw_debug {sw}");
            assert_eq!(o.j.transport.dbcr0 & crate::e200::dbcr0::DAC1W, crate::e200::dbcr0::DAC1W, "the enable is left alone");
        }
    }

    fn z7() -> Once<Dap<FakeE200>> {
        let mut d = Dap::new(FakeE200::new_z7());
        d.connect(crate::dap::Port::Jtag).unwrap();
        Once::attach(d, true).unwrap()
    }

    /// G8873: words from scattered addresses, on the engine and word by word, agree with a block read
    #[test]
    fn read_each_agrees_with_a_block_read() {
        let a = [0x4001_0000u32, 0x4001_0008, 0x4001_0004, 0x4001_0000];
        let mut e = z7_engine();
        e.nexus_write_words(0x4001_0000, &[0x1111_2222, 0x3333_4444, 0x5555_6666, 0x7777_8888], Size::Double).unwrap();
        let want = vec![0x1111_2222, 0x5555_6666, 0x3333_4444, 0x1111_2222];
        assert_eq!(e.nexus_read_each(&a).unwrap(), want);
        let mut s = z7();
        s.nexus_write_words(0x4001_0000, &[0x1111_2222, 0x3333_4444, 0x5555_6666, 0x7777_8888], Size::Double).unwrap();
        assert_eq!(s.nexus_read_each(&a).unwrap(), want);
    }

    fn z7_engine() -> Once<EngineJtag<FakeE200, ModelRunner>> {
        let mut f = FakeE200::new_z7();
        f.max_request = 1040;
        let mut dap = Dap::new(f);
        dap.connect(crate::dap::Port::Jtag).unwrap();
        Once::attach(EngineJtag { dap, runner: ModelRunner, off: false }, true).unwrap()
    }

    /// G8364: the probe's sample loop reads each block every pass, in order, the same words a host read gets;
    /// with no engine it says so (None) and the caller reads from the host
    #[test]
    fn the_probe_sample_loop_reads_every_block_each_pass() {
        let mut o = z7_engine();
        o.nexus_write_words(0x4000_0000, &[0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444], Size::Double).unwrap();
        o.nexus_write_words(0x4000_0100, &[0xA5A5_0001, 0xA5A5_0002], Size::Double).unwrap();
        let blocks = [(0x4000_0004, 3), (0x4000_0100, 2)];
        let s = o.nexus_sample_engine(&blocks, 7, 0).expect("an engine").unwrap();
        assert_eq!(s.stale, 0);
        assert_eq!(s.rows.len(), 7);
        let mut want = o.nexus_read_words(0x4000_0004, 3, Size::Word).unwrap();
        want.extend(o.nexus_read_words(0x4000_0100, 2, Size::Word).unwrap());
        assert_eq!(want, vec![0x2222_2222, 0x3333_3333, 0x4444_4444, 0xA5A5_0001, 0xA5A5_0002]);
        assert!(s.rows.iter().all(|r| *r == want), "{:x?}", s.rows);
        // a gap between passes is a DELAY in the loop; a count of 0 reads nothing
        assert_eq!(o.nexus_sample_engine(&blocks, 2, 50).unwrap().unwrap().rows.len(), 2);
        assert!(o.nexus_sample_engine(&blocks, 0, 0).unwrap().unwrap().rows.is_empty());
        assert!(o.nexus_sample_engine(&[(0x4000_0002, 1)], 1, 0).unwrap().is_err(), "unaligned");
        assert!(z7().nexus_sample_engine(&blocks, 1, 0).is_none(), "no engine on a plain CMSIS-DAP");
    }

    /// G7376: on a probe with an engine the z7's reset into debug asks again from the probe itself, the first
    /// round straight after nRESET's release; the host path (`--slow`) is the control, with its Pause-DR first
    #[test]
    fn z7_reset_halt_asks_again_on_the_probe() {
        let release = |log: &[Vec<u8>]| log.iter().rposition(|r| r[0] == crate::dap::ID_SWJ_PINS && r[1] & 0x80 != 0).expect("nRESET released");
        let mut o = z7_engine();
        let cmd = crate::e200::rerequest_cmd(o.aux_ir);
        o.reset_halt(std::time::Duration::from_millis(1)).unwrap();
        assert!(o.status().unwrap().debug());
        let log = &o.j.dap.transport.log;
        let i = release(log);
        assert_eq!(log[i + 1], cmd, "the first round right after the release");
        assert_eq!(o.j.dap.transport.reset_pulses, 1);
        let mut c = z7_engine();
        c.j.off = true;
        c.reset_halt(std::time::Duration::from_millis(1)).unwrap();
        let log = &c.j.dap.transport.log;
        let i = release(log);
        assert_ne!(log[i + 1], cmd, "the host path goes round by Pause-DR first");
        assert!(!log.contains(&cmd));
    }

    #[test]
    fn nexus_writes_and_reads_sram_with_the_core_running_in_address_order() {
        let mut o = z7();
        assert!(!o.status().unwrap().debug(), "the fake starts running");
        let w = [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444];
        o.nexus_write_words(0x4000_0100, &w, Size::Double).unwrap();
        assert_eq!(o.nexus_read_words(0x4000_0100, 4, Size::Double).unwrap(), w);
        assert_eq!(o.nexus_read_words(0x4000_0100, 4, Size::Word).unwrap(), w);
        // a 32-bit write into a doubleword now written
        o.nexus_write_words(0x4000_010C, &[0x5555_5555], Size::Word).unwrap();
        assert!(!o.status().unwrap().debug(), "none of it stopped the core");
        assert!(o.j.transport.nexus_accesses >= 9);
        // the injected loads agree word for word (the doubleword's two RWD passes are the lower address first)
        o.halt().unwrap();
        assert_eq!(o.read_words(0x4000_0100, 4).unwrap(), [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x5555_5555]);
    }

    /// G9532: under --no-bus every bus path and every halt, step and reset is refused before a scan reaches the
    /// part (the fake's Nexus access count doesn't move, the core keeps running); OnCE and Nexus register reads run
    #[test]
    fn no_bus_refuses_every_bus_access_and_halt() {
        let mut o = z7();
        crate::e200::set_no_bus(Some("test".into()));
        let before = o.j.transport.nexus_accesses;
        let refused = |r: Result<(), Error>| matches!(r, Err(Error::Refused(_)));
        assert!(refused(o.nexus_read_words(0x4000_0000, 1, Size::Word).map(|_| ())));
        assert!(refused(o.nexus_read_each(&[0x4000_0000]).map(|_| ())));
        assert!(refused(o.nexus_write_words(0x4000_0100, &[1, 2], Size::Double)));
        assert!(refused(o.nexus_sub_raw(0x4000_0000, 1, None).map(|_| ())));
        assert!(refused(o.nexus_writes_unchecked(&[(0x4000_0100, 1)])));
        assert!(refused(o.nexus_write(reg::RWCS, rwcs::AC | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT)));
        assert!(refused(o.halt().map(|_| ())));
        assert!(refused(o.read_words(0x4000_0000, 1).map(|_| ())));
        assert!(refused(o.write32_mem(0x4000_0100, 1)));
        assert!(refused(o.step().map(|_| ())));
        assert!(refused(o.reset_halt(std::time::Duration::from_millis(10)).map(|_| ())));
        assert!(refused(o.reset_run(std::time::Duration::from_millis(10))));
        assert_eq!(o.j.transport.nexus_accesses, before, "no bus access reached the fake");
        assert_eq!(o.halts, 0);
        // OnCE and the Nexus registers still answer, and the core never stopped
        assert!(!o.status().unwrap().debug());
        o.nexus_read(reg::RWCS).unwrap();
        crate::e200::set_no_bus(None);
        // control: the same read goes through once the gate is gone
        o.nexus_read_words(crate::e200::SIUL_MIDR1, 1, Size::Word).unwrap();
        assert!(o.j.transport.nexus_accesses > before);
    }

    /// G9534: the z7 fake stops on an address outside the MPC5777C's map, here the MPC560xB's RGM_FES (G9531's bug)
    #[test]
    #[should_panic(expected = "G9534")]
    fn the_z7_fake_stops_on_a_560xb_address() {
        let mut o = z7();
        let _ = o.nexus_read_words(crate::e200_debug::RGM_FES, 1, Size::Word);
    }

    /// G9830, G9831: a read of FlexCAN RXFIR (+0x4C) or its RAM window (+0xA80-0xADF), A to D, is refused in the Once
    /// layer at every read entry point; the documented words either side read; --raw lets a read through (the fake
    /// bus-errors RXFIR as never written)
    #[test]
    fn flexcan_rxfir_and_its_window_are_refused_before_the_probe() {
        let mut o = z7();
        for r in [
            o.nexus_read_words(0xFFFC_0A80, 1, Size::Word).map(|_| ()),
            o.nexus_read_words(0xFFFC_0A70, 8, Size::Word).map(|_| ()),
            o.nexus_read_words(0xFFFC_0AA8, 2, Size::Double).map(|_| ()),
            o.nexus_read_words(0xFFFC_404C, 1, Size::Word).map(|_| ()),
            o.nexus_read_words(0xFFFC_0048, 2, Size::Word).map(|_| ()),
            o.nexus_read_each(&[0xFFFC_0000, 0xC3E6_4ADC]).map(|_| ()),
            o.nexus_read_each(&[0xC3E6_004C]).map(|_| ()),
            o.nexus_sub_raw(0xFFFC_4AA9, 1, None).map(|_| ()),
            o.nexus_sub_raw(0xFFFC_004F, 1, None).map(|_| ()),
        ] {
            assert!(matches!(&r, Err(Error::Refused(m)) if m.contains("G9830") || m.contains("G9831")), "{r:?}");
        }
        assert_eq!(o.nexus_read_words(0xFFFC_0044, 1, Size::Word).unwrap(), vec![0], "control: CRCR reads");
        // G9845: the rest of FlexCAN's RAM-backed words (masks, MBs, RXIMRs) the same
        for a in [0xFFFC_0010, 0xFFFC_0018, 0xFFFC_0048, 0xFFFC_4080, 0xC3E6_047C, 0xC3E6_4880, 0xFFFC_097C] {
            let r = o.nexus_read_words(a, 1, Size::Word);
            assert!(matches!(&r, Err(Error::Refused(m)) if m.contains("G9845")), "{a:#x}: {r:?}");
        }
        assert!(o.nexus_read_words(0xFFFC_001C, 1, Size::Word).is_ok(), "control: ECR, after the masks, reads");
        use crate::e200::flexcan_no_read_5777c as nr;
        assert!(nr(0xFFFC_0A7C, 4).is_none() && nr(0xFFFC_0AE0, 4).is_none() && nr(0xFFFC_0050, 4).is_none());
        assert_eq!(nr(0xFFFC_0ADC, 4).map(|x| x.1), Some("FLEXCAN_A"));
        assert_eq!(nr(0xC3E6_404C, 4).map(|x| (x.0, x.2)), Some((0xC3E6_404C, "RXFIR")));
        crate::e200::set_raw_reads(true);
        let r = o.nexus_read_words(0xFFFC_404C, 1, Size::Word);
        crate::e200::set_raw_reads(false);
        assert!(r.is_err() && !matches!(r, Err(Error::Refused(_))), "{r:?}");
        o.halt().unwrap();
        assert!(matches!(o.read_words(0xC3E6_0A80, 1), Err(Error::Refused(m)) if m.contains("G9830")));
        assert!(matches!(o.read_bytes(0xFFFC_004E, 1), Err(Error::Refused(m)) if m.contains("G9831")));
    }

    /// G9564: a CSE access is refused in the Once layer before any scan, every entry point; a raw RWA/RWCS access
    /// around them reaches the fake, which stops (the backstop for paths that skip the entry points)
    #[test]
    fn the_cse_is_refused_before_the_probe() {
        // G9840: the TDM's slot and SSCM_LCSTAT the same way
        let mut o = z7();
        for r in [
            o.nexus_read_words(0xFFF1_8004, 1, Size::Word).map(|_| ()),
            o.nexus_read_words(0xFFFF_8030, 2, Size::Word).map(|_| ()),
            o.nexus_read_each(&[0xFFF1_BFFC]).map(|_| ()),
            o.nexus_write_words(0xFFF1_8000, &[0], Size::Word),
        ] {
            assert!(matches!(&r, Err(Error::Refused(m)) if m.contains("G9840")), "{r:?}");
        }
        assert!(crate::e200::g4_never_5777c(0xFFFF_8030, 4).is_none() && crate::e200::g4_never_5777c(0xFFF1_C000, 4).is_none());
        let mut o = z7();
        for r in [
            o.nexus_read_words(0xFFF1_4004, 1, Size::Word).map(|_| ()),
            o.nexus_read_words(0xFFF1_3FFC, 2, Size::Word).map(|_| ()),
            o.nexus_read_each(&[0xC3F9_0004, 0xFFF1_7FFC]).map(|_| ()),
            o.nexus_write_words(0xFFF1_4000, &[0], Size::Word),
            o.nexus_sub_raw(0xFFF1_4010, 1, None).map(|_| ()),
        ] {
            assert!(matches!(&r, Err(Error::Refused(m)) if m.contains("G9564")), "{r:?}");
        }
        o.nexus_read_words(0xFFF1_3FFC, 1, Size::Word).map(|_| ()).or_else(|e| if matches!(e, Error::Refused(_)) { Err(e) } else { Ok(()) }).expect("control: the word before the CSE isn't refused");
        o.halt().unwrap();
        assert!(matches!(o.read_words(0xFFF1_4000, 1), Err(Error::Refused(_))));
        assert!(matches!(o.write32_mem(0xFFF1_4000, 0), Err(Error::Refused(_))));
    }

    /// G9566: the z7 fake machine-checks a halted core's load from FlexCAN_A +0x0C as P461 saw (a stop in tests), and
    /// reads the documented words either side of it
    #[test]
    fn the_z7_fake_core_reads_flexcan_registers() {
        let mut o = z7();
        o.halt().unwrap();
        assert_eq!(o.read_words(0xFFFC_0000, 3).unwrap(), vec![0x5980_000F, 0, 0]);
        assert_eq!(o.read_words(0xFFFC_001C, 2).unwrap(), vec![0, 0]);
    }

    #[test]
    #[should_panic(expected = "G9566: a core load at 0xfffc000c")]
    fn the_z7_fake_core_load_from_the_flexcan_hole_machine_checks() {
        let mut o = z7();
        o.halt().unwrap();
        let _ = o.read_words(0xFFFC_0008, 2);
    }

    #[test]
    #[should_panic(expected = "G9564: a read at 0xfff14004 in the CSE")]
    fn the_z7_fake_stops_on_a_cse_access_around_the_gate() {
        let mut o = z7();
        o.nexus_write(reg::RWA, 0xFFF1_4004).unwrap();
        let _ = o.nexus_write(reg::RWCS, rwcs::AC | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT);
        let _ = o.nexus_read(reg::RWD);
    }

    /// G9539: the z7 fake stops on a read of a block its SIU_HLT1 bit halts, here REACM2 under ETPUC (it has no bit of
    /// its own, RM §38.1); the same read with the bit clear is fine (the control)
    #[test]
    #[should_panic(expected = "G9539: a read at 0xffe04000 in REACM2")]
    fn the_z7_fake_stops_on_a_halted_block() {
        let mut o = z7();
        o.nexus_write_words(0xC3F9_09A4, &[0], Size::Word).unwrap();
        // control: with ETPUC clear the same read gets the fake's plain answer (no REACM2 registers: a bus error), no stop
        let _ = o.nexus_read_words(0xFFE0_4000, 1, Size::Word);
        o.nexus_write_words(0xC3F9_09A4, &[0x0800_0000], Size::Word).unwrap();
        let _ = o.nexus_read_words(0xFFE0_4000, 1, Size::Word);
    }

    #[test]
    fn nexus_reads_a_peripheral_byte_swapped_back() {
        let mut o = z7();
        // SIUL_MIDR1 in the fake; RWD carries it little end first
        let v = o.nexus_read_words(crate::e200::SIUL_MIDR1, 1, Size::Word).unwrap()[0];
        o.halt().unwrap();
        assert_eq!(v, o.read_words(crate::e200::SIUL_MIDR1, 1).unwrap()[0]);
        o.nexus_write(reg::RWA, crate::e200::SIUL_MIDR1).unwrap();
        o.nexus_write(reg::RWCS, rwcs::AC | rwcs::SZ_WORD | 1 << rwcs::CNT_SHIFT).unwrap();
        assert_eq!(o.nexus_read(reg::RWD).unwrap(), v.swap_bytes(), "control: RWD itself is swapped");
    }

    #[test]
    fn a_word_write_to_sram_never_written_is_a_bus_error() {
        let mut o = z7();
        match o.nexus_write_words(0x4000_0200, &[1], Size::Word) {
            Err(Error::Fault(m)) => assert!(m.contains("bus error") && m.contains("0x40000200"), "{m}"),
            r => panic!("{r:?}"),
        }
        // control: the 64-bit write takes, and then a word write does too
        o.nexus_write_words(0x4000_0200, &[1, 2], Size::Double).unwrap();
        o.nexus_write_words(0x4000_0204, &[3], Size::Word).unwrap();
        assert_eq!(o.nexus_read_words(0x4000_0200, 2, Size::Word).unwrap(), [1, 3]);
    }

    #[test]
    fn the_engine_block_read_matches_the_scan_by_scan_one() {
        let mut o = z7_engine();
        let w: Vec<u32> = (0..600u32).map(|k| k.wrapping_mul(0x9E37_79B9)).collect();
        o.nexus_write_words(0x4000_1000, &w, Size::Double).unwrap();
        let before = o.j.dap.transport.nexus_accesses;
        assert_eq!(o.nexus_read_words(0x4000_1000, 600, Size::Double).unwrap(), w);
        assert_eq!(o.nexus_read_words(0x4000_1000, 600, Size::Word).unwrap(), w);
        assert_eq!(o.j.dap.transport.nexus_accesses - before, 300 + 600);
        assert_eq!(o.redone, 0);
        assert!(!o.status().unwrap().debug());
        // control: the scan-by-scan path (a probe without the engine) gives the same
        let mut p = z7();
        p.nexus_write_words(0x4000_1000, &w, Size::Double).unwrap();
        assert_eq!(p.nexus_read_words(0x4000_1000, 600, Size::Double).unwrap(), w);
    }
}
