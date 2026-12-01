//! The SWD engine's state on the probe, read with a USB control request that the probe's USB task answers, not
//! its DAP task (firmware `main.c`, vendor request 0x44). So it answers while the DAP side is stuck in a wire
//! call, and its unstick form resets the probe's SWD state machine without a reboot (G6796).
//!
//! Firmware before dory-e-firmware doesn't know the request and stalls it: [`ProbeState::decode`] isn't reached
//! then, and the caller says the firmware is too old.

/// Vendor request number (device recipient, IN)
pub const REQUEST: u8 = 0x44;
/// wValue: read only
pub const READ: u16 = 0;
/// wValue: reset the SWD state machine, then read
pub const UNSTICK: u16 = 1;
/// wValue: start wIndex reads of the BOOTSEL button, 1 ms apart (L0), then read
pub const BUTTON_TEST: u16 = 2;
/// Bytes in a version 2 answer
pub const LEN: usize = 4 * 52;

/// The PIO state machine and pins, as `probe_snapshot()` (firmware `probe.c`) takes them
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Snapshot {
    pub fstat: u32,
    pub fdebug: u32,
    pub addr: u32,
    pub instr: u32,
    pub execctrl: u32,
    pub pinctrl: u32,
    pub padoe: u32,
    pub padout: u32,
    /// IO_BANK0 CTRL of SWCLK (low half) and SWDIO (high half)
    pub io_ctrl: u32,
    /// PADS_BANK0 of SWCLK (low half) and SWDIO (high half)
    pub pads: u32,
    pub input_sync_bypass: u32,
    /// the newest wire call (see [`Call`])
    pub last_call: u32,
    pub ctrl: u32,
    pub clkdiv: u32,
    /// bit 0: the SWD engine is set up; bits 15:8 the program's offset
    pub initted: u32,
    pub time_us: u32,
}

impl Snapshot {
    fn from(w: &[u32]) -> Snapshot {
        Snapshot {
            fstat: w[0],
            fdebug: w[1],
            addr: w[2],
            instr: w[3],
            execctrl: w[4],
            pinctrl: w[5],
            padoe: w[6],
            padout: w[7],
            io_ctrl: w[8],
            pads: w[9],
            input_sync_bypass: w[10],
            last_call: w[11],
            ctrl: w[12],
            clkdiv: w[13],
            initted: w[14],
            time_us: w[15],
        }
    }

    /// State machine 0's FIFO levels as (TX full, TX empty, RX full, RX empty)
    pub fn fifo(&self) -> (bool, bool, bool, bool) {
        let b = |n: u32| self.fstat & (1 << n) != 0;
        (b(16), b(24), b(0), b(8))
    }

    /// The PC relative to the program's start
    pub fn pc(&self) -> u32 {
        self.addr.wrapping_sub((self.initted >> 8) & 0xff) & 0x1f
    }

    pub fn words(&self) -> String {
        let (txf, txe, rxf, rxe) = self.fifo();
        let fifo = |full, empty| if full { "full" } else if empty { "empty" } else { "part" };
        format!(
            "engine {}, pc {} (instr {:#06x}), TX {}, RX {}, fdebug {:#010x}, pin directions {:#010x}, SWDIO pad {:#06x}, insync bypass {:#x}, last call {}",
            if self.initted & 1 != 0 { "set up" } else { "off" },
            self.pc(),
            self.instr & 0xffff,
            fifo(txf, txe),
            fifo(rxf, rxe),
            self.fdebug,
            self.padoe,
            self.pads >> 16,
            self.input_sync_bypass,
            Call(self.last_call)
        )
    }
}

/// One wire call from the probe's trail: (function << 8) | first byte | (data << 16), ACK in bits 31:24
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call(pub u32);

impl std::fmt::Display for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let v = self.0;
        match (v >> 8) & 0xff {
            0 => write!(f, "-"),
            1 => write!(f, "SWJ_Sequence {} bits, first byte {:#04x}", v & 0xff, (v >> 16) & 0xff),
            2 => write!(f, "SWD_Sequence info {:#04x}", v & 0xff),
            3 => write!(f, "SWD_Transfer {:#04x} ACK {:#04x}", v & 0xff, v >> 24),
            _ => write!(f, "{v:#010x}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeState {
    pub version: u16,
    /// waits on the state machine that ran out (the probe reset it itself)
    pub stalls: u32,
    /// resets the host asked for (the unstick request)
    pub kicks: u32,
    /// 1 TX full, 2 RX empty, 3 waiting for idle; 0x100 a kick ended it, 0x200 an unstick with the wire free
    pub last_where: u32,
    pub now: Snapshot,
    pub last: Snapshot,
    /// the eight wire calls before the last stall, oldest first
    pub trail: [Call; 8],
    /// something (the DAP task, the engine, RTT) holds the wire right now
    pub wire_held: bool,
    /// wire calls made with the SWD engine off, which the probe dropped (G6796: they used to hang it)
    pub off_calls: u32,
    pub button: Button,
}

/// The BOOTSEL button as the running firmware reads it (L0, firmware dory_button.c)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Button {
    pub reads: u32,
    pub pressed: u32,
    /// reads skipped because the other core didn't park in time
    pub unparked: u32,
    /// the longest time the reading core had its interrupts off, us
    pub max_us: u32,
    /// None: not read yet or couldn't read; Some(true): pressed at the last read
    pub last: Option<bool>,
    /// reads still to do
    pub busy: bool,
}

impl ProbeState {
    pub fn decode(b: &[u8]) -> Result<ProbeState, String> {
        if b.len() < 4 || b[0] != b'D' || b[1] != b'G' {
            return Err(format!("not a probe-state answer: {b:02x?}"));
        }
        let version = u16::from_le_bytes([b[2], b[3]]);
        if version != 2 || b.len() < LEN {
            return Err(format!("probe-state answer version {version}, {} bytes (this host reads version 2, {LEN} bytes)", b.len()));
        }
        let w: Vec<u32> = b[..LEN].chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let mut trail = [Call(0); 8];
        for (i, t) in trail.iter_mut().enumerate() {
            *t = Call(w[36 + i]);
        }
        Ok(ProbeState {
            version,
            stalls: w[1],
            kicks: w[2],
            last_where: w[3],
            now: Snapshot::from(&w[4..20]),
            last: Snapshot::from(&w[20..36]),
            trail,
            wire_held: w[44] != 0,
            off_calls: w[45],
            button: Button {
                reads: w[46],
                pressed: w[47],
                unparked: w[48],
                max_us: w[49],
                last: match w[50] {
                    1 => Some(false),
                    2 => Some(true),
                    _ => None,
                },
                busy: w[51] != 0,
            },
        })
    }

    pub fn where_words(&self) -> &'static str {
        match self.last_where {
            0 => "none yet",
            1 => "the TX FIFO stayed full (the state machine took no command)",
            2 => "the RX FIFO stayed empty (a read never came back)",
            3 => "the state machine never went idle",
            0x101..=0x103 => "a wait ended by the host's unstick request",
            0x200 => "an unstick with the wire free",
            _ => "unknown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(stalls: u32, where_: u32) -> Vec<u8> {
        let mut w = vec![0u32; 52];
        w[45] = 2;
        w[0] = b'D' as u32 | (b'G' as u32) << 8 | 2 << 16;
        w[46] = 1000;
        w[47] = 3;
        w[49] = 17;
        w[50] = 2;
        w[1] = stalls;
        w[3] = where_;
        // now: engine set up at offset 4, pc 6, TX full, RX empty
        w[4] = (1 << 16) | (1 << 8);
        w[6] = 10;
        w[18] = 1 | (4 << 8);
        w[36 + 7] = 0x300 | 0x0f | (0x07 << 24);
        w[36 + 6] = 0x100 | 51 | (0xff << 16);
        w[44] = 1;
        w.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn decodes_a_version_1_answer() {
        let s = ProbeState::decode(&answer(3, 1)).unwrap();
        assert_eq!(s.stalls, 3);
        assert_eq!(s.now.fifo(), (true, false, false, true));
        assert_eq!(s.now.pc(), 6);
        assert!(s.wire_held);
        assert_eq!(s.off_calls, 2);
        assert_eq!((s.button.reads, s.button.pressed, s.button.max_us, s.button.last), (1000, 3, 17, Some(true)));
        assert_eq!(s.trail[7].to_string(), "SWD_Transfer 0x0f ACK 0x07");
        assert_eq!(s.trail[6].to_string(), "SWJ_Sequence 51 bits, first byte 0xff");
        assert!(s.where_words().contains("TX FIFO"));
    }

    #[test]
    fn refuses_short_or_foreign_answers() {
        assert!(ProbeState::decode(&answer(0, 0)[..100]).is_err());
        assert!(ProbeState::decode(&[0x44, 0x47, 2, 0]).is_err());
        let mut v1 = answer(0, 0);
        v1[2] = 1;
        assert!(ProbeState::decode(&v1).is_err());
        assert!(ProbeState::decode(b"XX\x01\x00").is_err());
    }
}
