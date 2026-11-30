//! The JTAG clock as the target sees it (bench/f429/tckmeter.c): for each clock asked, the F429 times every 16th
//! TCK of JTAG_Sequence bursts on TDI, and this prints the clock between captures inside a burst (the PIO's rate)
//! and over whole bursts (with the gaps between sequences in a command).
//!
//!     cargo run --release --example tckmeter -- SERIAL ../bench/f429/tckmeter.bin ../bench/f429/tckmeter.syms 100,1000,4000,10000,20000

use dory_probe::cortexm::{self, read32, write32};
use dory_probe::dap::{Dap, Error, JtagSeq, Port};
use dory_probe::usb::UsbProbe;
use std::time::{Duration, Instant};

const SEQS: usize = 6;
const CMDS: usize = 20;

fn sym(text: &str, name: &str) -> u32 {
    text.lines()
        .find_map(|l| {
            let mut it = l.split_whitespace();
            (it.next()? == name).then(|| u32::from_str_radix(it.next()?.trim_start_matches("0x"), 16).ok())?
        })
        .unwrap_or_else(|| panic!("{name} not in the symbol file"))
}

fn wait<T: dory_probe::dap::Transport>(dap: &mut Dap<T>, addr: u32, want: u32, what: &str) -> Result<(), Error> {
    let t = Instant::now();
    while read32(dap, addr)? != want {
        if t.elapsed() > Duration::from_secs(3) {
            return Err(Error::Transport(format!("{what}: status stayed {:#x}", read32(dap, addr)?)));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

fn main() -> Result<(), Error> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (serial, image, syms) = (&a[0], std::fs::read(&a[1]).expect("image"), std::fs::read_to_string(&a[2]).expect("syms"));
    let khz: Vec<u32> = a.get(3).map(|s| s.split(',').map(|x| x.parse().unwrap()).collect()).unwrap_or(vec![1000]);
    let (st, arm, n_at, over, src, tclk, buf) =
        (sym(&syms, "status"), sym(&syms, "arm"), sym(&syms, "n"), sym(&syms, "overcap"), sym(&syms, "src_hz"), sym(&syms, "timclk"), sym(&syms, "buf"));
    println!("asked kHz | between captures: median, fastest (kHz) | bursts' average (kHz) | gap between bursts, median us | captures, lost | target clock");
    for k in khz {
        let mut dap = Dap::new(UsbProbe::open(Some(serial))?);
        let _ = dap.disconnect();
        dap.connect(Port::Swd)?;
        dap.swj_clock(4_000_000)?;
        dory_probe::adi::scan_swd(&mut dap)?;
        cortexm::reset_halt(&mut dap)?;
        cortexm::load_and_run(&mut dap, 0x2000_0000, &image)?;
        wait(&mut dap, st, 2, "start")?;
        let timclk = read32(&mut dap, tclk)? as f64;
        let window = (timclk * (0.3 + (CMDS * SEQS * 64) as f64 / (k as f64 * 1000.0) * 3.0)) as u32;
        write32(&mut dap, arm, window)?;
        wait(&mut dap, st, 3, "arm")?;
        // JTAG: Run-Test/Idle, TMS low, TDI 1010...: a rising edge of TDI every 2 TCK
        dap.connect(Port::Jtag)?;
        dap.swj_clock(k * 1000)?;
        dap.jtag_from_swd()?;
        dory_probe::jtag::reset_to_idle(&mut dap)?;
        let seq = JtagSeq { tck: 64, tms: false, tdi: 0x5555_5555_5555_5555, capture: false };
        let t = Instant::now();
        for _ in 0..CMDS {
            dap.jtag_sequence(&[seq; SEQS])?;
        }
        let host_s = t.elapsed().as_secs_f64();
        // back to SWD to read the result
        dap.connect(Port::Swd)?;
        dap.swj_clock(4_000_000)?;
        dory_probe::adi::scan_swd(&mut dap)?;
        let t = Instant::now();
        while read32(&mut dap, st)? != 4 {
            if t.elapsed() > Duration::from_secs(10) {
                return Err(Error::Transport("the capture window never ended".into()));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let n = read32(&mut dap, n_at)? as usize;
        let lost = read32(&mut dap, over)?;
        let source = read32(&mut dap, src)?;
        let caps = cortexm::read_words(&mut dap, buf, n)?;
        let d: Vec<u32> = caps.windows(2).map(|w| w[1].wrapping_sub(w[0])).collect();
        let mut sorted = d.clone();
        sorted.sort_unstable();
        if sorted.is_empty() {
            println!("{k:>9} | no captures (n = {n})");
            continue;
        }
        let median = sorted[sorted.len() / 2];
        let fastest = sorted[0];
        let f = |ticks: f64| 16.0 * timclk / ticks / 1000.0;
        // bursts: runs of captures with no gap over 4x the median; whole-command clock = TCK in the bursts / their time
        let mut bursts = vec![];
        let mut start = 0;
        for (i, &x) in d.iter().enumerate() {
            if x > 4 * median {
                bursts.push((start, i));
                start = i + 1;
            }
        }
        bursts.push((start, d.len()));
        let (tck, ticks): (f64, f64) = bursts.iter().filter(|(s, e)| e > s).fold((0.0, 0.0), |(c, t), &(s, e)| (c + 16.0 * (e - s) as f64, t + caps[e].wrapping_sub(caps[s]) as f64));
        // a gap: the capture interval that spans it less the 16 TCK it also holds
        let mut gaps: Vec<f64> = d.iter().filter(|&&x| x > 4 * median).map(|&x| (x as f64 - median as f64) / timclk * 1e6).collect();
        gaps.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let gap = gaps.get(gaps.len() / 2).copied().unwrap_or(0.0);
        println!(
            "{k:>9} | {:>9.1}, {:>9.1} | {:>9.1} ({} bursts) | {gap:>7.1} | {n}, {lost} | {} ({:.3} s on the host for {} TCK)",
            f(median as f64),
            f(fastest as f64),
            tck * timclk / ticks / 1000.0,
            bursts.len(),
            if source == 8_000_000 { "HSE 8 MHz from the ST-LINK" } else { "HSI 16 MHz" },
            host_s,
            CMDS * SEQS * 64
        );
    }
    Ok(())
}
