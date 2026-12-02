//! The UART tap (dulse-design docs/148 U1, Q6): what the target sends on its UART also comes on Dory's own
//! interface, as records with the probe's microsecond clock (firmware `dory_engine.c`, ops 0x0C-0x0F, records
//! 0x12). The USB-serial ports carry the same bytes as before.

/// One TAP record: bytes from the target's UART
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapRecord {
    pub port: u8,
    /// probe clock (us) when it took the first of these bytes from the UART's FIFO; a byte can be up to half a
    /// FIFO's time older (16 bytes: 1.4 ms at 115200)
    pub ts_us: u32,
    /// bytes lost on this port so far because the probe's tap buffer was full
    pub drops: u32,
    pub data: Vec<u8>,
}

impl TapRecord {
    pub fn decode(f: &[u8]) -> Option<TapRecord> {
        if f.len() < 10 || f[0] != 0x12 {
            return None;
        }
        Some(TapRecord {
            port: f[1],
            ts_us: u32::from_le_bytes([f[2], f[3], f[4], f[5]]),
            drops: u32::from_le_bytes([f[6], f[7], f[8], f[9]]),
            data: f[10..].to_vec(),
        })
    }
}

/// TAP: on for the ports in `mask` (bit 0 port 0, bit 1 port 1), off for the rest; a baud that isn't 0 sets it
pub fn tap_request(mask: u8, baud0: u32, baud1: u32) -> Vec<u8> {
    let mut r = vec![0x0C, mask];
    r.extend_from_slice(&baud0.to_le_bytes());
    r.extend_from_slice(&baud1.to_le_bytes());
    r
}

/// UARTTX: bytes out on `port`; the probe takes what its UART FIFO has room for now (up to 32) and answers how
/// many ([`send_taken`])
pub fn send_request(port: u8, data: &[u8]) -> Vec<u8> {
    let mut r = vec![0x0D, port];
    r.extend_from_slice(data);
    r
}

/// RSTCAP: the tap on for `mask`, then nRESET low for `low_ms` and released; the answer has the release time
pub fn reset_capture_request(mask: u8, low_ms: u16) -> Vec<u8> {
    let mut r = vec![0x0E, mask];
    r.extend_from_slice(&low_ms.to_le_bytes());
    r
}

/// TAPLOOP: the UART's own loopback, TX to RX inside the probe (a self-test with nothing wired)
pub fn loopback_request(port: u8, on: bool) -> Vec<u8> {
    vec![0x0F, port, on as u8]
}

/// How many bytes a UARTTX took
pub fn send_taken(f: &[u8]) -> Option<usize> {
    (f.len() >= 3 && f[0] == 0x0D).then(|| u16::from_le_bytes([f[1], f[2]]) as usize)
}

/// The release time from an RSTCAP answer
pub fn reset_capture_ts(f: &[u8]) -> Option<u32> {
    (f.len() >= 5 && f[0] == 0x0E).then(|| u32::from_le_bytes([f[1], f[2], f[3], f[4]]))
}

/// What a session's tap heard, kept on the host (docs/148 C Q3): the tap stays on for the whole session, and
/// every TAP record that comes on Dory's interface, during a request or between them, lands here
#[derive(Debug, Default)]
pub struct TapBuffer {
    /// (sequence number, record), oldest first
    pub records: std::collections::VecDeque<(u64, TapRecord)>,
    next: u64,
    bytes: usize,
    /// Records the host let go of because the buffer was over [`TapBuffer::CAP`] (oldest first)
    pub host_dropped_bytes: u64,
    /// Where `uart read --since last` starts, per port
    pub mark: [u64; 2],
    /// Ports whose records aren't kept (a selftest's loopback isn't the target's)
    pub paused: u8,
}

impl TapBuffer {
    /// 4 MB of UART data: 6 minutes of a port at 115200 flat out
    pub const CAP: usize = 4 << 20;

    pub fn push(&mut self, r: TapRecord) {
        if r.port >= 2 || self.paused & (1 << r.port) != 0 {
            return;
        }
        self.bytes += r.data.len();
        self.records.push_back((self.next, r));
        self.next += 1;
        while self.bytes > Self::CAP {
            let Some((_, old)) = self.records.pop_front() else { break };
            self.bytes -= old.data.len();
            self.host_dropped_bytes += old.data.len() as u64;
        }
    }

    /// The sequence number the next record gets
    pub fn next(&self) -> u64 {
        self.next
    }

    /// The records on `port` from sequence number `from` on
    pub fn since(&self, port: u8, from: u64) -> Vec<TapRecord> {
        self.records.iter().filter(|(n, r)| *n >= from && r.port == port).map(|(_, r)| r.clone()).collect()
    }
}

/// Dory's interface with a session's tap under it: every TAP record that passes, whoever is reading, is kept in
/// the buffer and still handed on (a command listening gets it as before, a request() skipping it loses nothing)
pub struct TapCatch {
    pub inner: Box<dyn crate::link::Link>,
    pub buf: std::rc::Rc<std::cell::RefCell<TapBuffer>>,
}

impl crate::link::Link for TapCatch {
    fn send(&mut self, payload: &[u8]) -> Result<(), crate::dap::Error> {
        self.inner.send(payload)
    }
    fn recv(&mut self, timeout: std::time::Duration) -> Result<Vec<u8>, crate::dap::Error> {
        let f = self.inner.recv(timeout)?;
        if let Some(r) = TapRecord::decode(&f) {
            self.buf.borrow_mut().push(r);
        }
        Ok(f)
    }
    fn serial(&self) -> Option<String> {
        self.inner.serial()
    }
    // `request` is the trait's: through `recv` above, so records that come during a request are kept too
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buffer_keeps_records_by_port_and_lets_the_oldest_go_past_its_cap() {
        let rec = |port, n: usize| TapRecord { port, ts_us: 0, drops: 0, data: vec![b'x'; n] };
        let mut b = TapBuffer::default();
        b.push(rec(0, 10));
        b.push(rec(1, 5));
        b.paused = 1;
        b.push(rec(0, 7));
        b.paused = 0;
        assert_eq!(b.since(0, 0).len(), 1);
        assert_eq!(b.since(1, 0).len(), 1);
        assert_eq!(b.since(0, 1).len(), 0);
        b.push(rec(0, TapBuffer::CAP));
        assert_eq!(b.host_dropped_bytes, 15);
        assert_eq!(b.since(0, 0).len(), 1);
    }

    #[test]
    fn a_tap_record_decodes() {
        let mut f = vec![0x12, 1];
        f.extend_from_slice(&1234u32.to_le_bytes());
        f.extend_from_slice(&7u32.to_le_bytes());
        f.extend_from_slice(b"boot\r\n");
        let r = TapRecord::decode(&f).unwrap();
        assert_eq!((r.port, r.ts_us, r.drops), (1, 1234, 7));
        assert_eq!(r.data, b"boot\r\n");
        assert!(TapRecord::decode(&f[..9]).is_none());
        assert!(TapRecord::decode(&[0x10; 12]).is_none());
    }

    #[test]
    fn requests_are_laid_out_as_the_firmware_reads_them() {
        assert_eq!(tap_request(1, 115200, 0), vec![0x0C, 1, 0x00, 0xC2, 0x01, 0, 0, 0, 0, 0]);
        assert_eq!(send_request(0, b"hi"), vec![0x0D, 0, b'h', b'i']);
        assert_eq!(reset_capture_request(1, 20), vec![0x0E, 1, 20, 0]);
        assert_eq!(loopback_request(1, true), vec![0x0F, 1, 1]);
        assert_eq!(reset_capture_ts(&[0x0E, 1, 0, 0, 0]), Some(1));
        assert_eq!(send_taken(&[0x0D, 32, 0]), Some(32));
    }
}
