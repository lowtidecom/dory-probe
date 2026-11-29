# Boundary Scan & Flash Planning Notes

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Host-side boundary scan (dulse-design docs/142 §142.6) and the read-before-write flash planner (§142.4), written by the host-only session against fakes. Nothing here has touched the NUCLEO-F429ZI or any USB device, so everything below is "passes on the fake" and nothing more.

## What's here

- `src/bscan/bsdl.rs`: BSDL reader for the subset we need. Entity, ports (grouped names, `bit_vector`), PIN_MAP through the PHYSICAL_PIN_MAP generic, INSTRUCTION_LENGTH/OPCODE (several opcodes per instruction OK)/CAPTURE, IDCODE_REGISTER with X bits, BOUNDARY_LENGTH, BOUNDARY_REGISTER cells (type, port, function, safe, control cell, disable value, result), COMPLIANCE_PATTERNS. Not a VHDL parser: it strips comments, joins the `"..." & "..."` strings and reads the attributes it knows, the rest is skipped.
- `src/bscan/mod.rs`: `BsTap`, one boundary-scan TAP on a chain with the others in BYPASS. SAMPLE, PRELOAD, EXTEST drive/read, outputs off through the control cells (`highz`), the register length measured by shifting, the compliance pattern through a `Compliance` hook, and the `DrivePolicy` (Q7).
- `src/bscan/learn.rs`: learn which cells follow a pin the core drives (low, high, low), and compare with the BSDL.
- `src/bscan/spi.rs`: SPI mode 0 over four BS pins as a vector `Program`, a slow `HostRunner` over `Dap`, and `SpiNor` (0x9F, 0x03, 0x06, 0x02, 0x20, 0x05).
- `src/fake_bs.rs`: `FakeBsProbe`, a JTAG-only fake whose TAPs each run their own 1149.1 state machine. `FakeBsDevice` is built from a parsed BSDL (cells, pins with core/BS/board drivers, contention record), and `FakeSpiNor` can sit on four of its pins. It answers DAP_SWJ_Pins, and nRESET holds a named port of each device.
- `src/flashplan.rs`: `plan()` and `crc32()`, pure functions, plus `stm32f4_bank1()` (4x16K, 64K, 7x128K at 0x08000000) and `uniform()`.
- `tests/bscan.rs`, `tests/flashplan.rs`, and `tests/data/dory_t8.bsd`, a made-up part I wrote by hand so CI tests the parser without ST's file.

The ST test reads `C:\dev\dulselang\dulse-dory\bsdl\st\STM32F42x_43x_LQFP144.bsd` from that absolute path and skips (prints, passes) when it isn't there. It checks 490 cells, the opcodes, PC13 469/470/471 with disable 1, PB14 238/239/240, and that the IDCODE pattern matches 0x06419041 (the bench chain's BS TAP). Nothing from ST's file is in git.

Every feature has a test that fails when the feature is broken. I checked that by breaking each one by hand (SPI capture timing, the policy, the allow list, blank page skip, length offset, the learn rule, compliance hold, output enable) and watching tests fail.

## API for the bench session

Chain on the F429 as the scan reports it: index 0 is the JTAG-DP (IR 4), index 1 the BS TAP (IR 5).

```rust
use dory::bscan::{bsdl::Bsdl, BsTap, ChainPos, DrivePolicy, Drive, SwjNrst};
let b = Bsdl::parse(&std::fs::read_to_string(path)?)?;
let mut t = BsTap::new(b, ChainPos { index: 1, ir_lens: vec![4, 5] }, DrivePolicy::board(&["PB0", "PB7", "PB14"]))?;
t.check_length(&mut dap)?;                  // 490 by shifting, or BsError::Length
let s = t.sample(&mut dap)?;                // core running, NRST not held
s.pin(&t.bsdl, "PC13")?;                    // the button
let mut nrst = SwjNrst::new("NRST");
t.extest_begin(&mut dap, &mut nrst)?;       // NRST low, safe image preloaded, EXTEST
t.drive(&mut dap, &[("PB0", Drive::High)])?; // LD1
t.read(&mut dap)?;                          // pins after the drive
t.extest_end(&mut dap, &mut nrst)?;         // outputs off, TLR, NRST released
```

Learning, with the core driving through SWD (the closure does the GPIO writes):

```rust
let l = learn_pin(&mut t, &mut dap, "PB0", |dap, level| { /* ODR write over SWD */ Ok(()) })?;
let checks = learn::compare(&t.bsdl, &[l]);  // Verdict::Agrees / Disagrees / NotSeen / NotInBsdl
```

Note that learn needs the core running, so NRST must NOT be held then. Also the JTAG-DP and the BS TAP share the chain, so the SWD writes in the closure mean switching JTAG-->SWD and back between samples, or doing the GPIO writes over JTAG-DP (I think the latter is less painful, but that's the bench's call). `BsTap::select` resets the chain on its first scan, and after `extest_end`.

SPI over BS:

```rust
let bus = BsSpi::new(&mut t, SpiPins::new("CS", "SCK", "MOSI", "MISO"), HostRunner::new(&mut dap))?;
let mut f = SpiNor::new(bus);
f.probe()?;  // errs on FFFFFF / 000000
```

`BsSpi` takes any `Runner`, so the engine version is a type that implements `Runner::run(&Program) -> Vec<bool>` (the captured bits in order) and that's all.

## The vector program

One `Program` per SPI transfer: the chain image the engine already holds (`start`), then per scan the chain bit positions to flip and optionally one TDO position to keep. Positions are in the chain's DR (BS cells plus one bypass bit per other TAP), so the engine needs no BSDL. A scan's Capture-DR sees the pins as the previous scan left them, so the MISO bit for an edge is kept by the scan after it. n bits = 2n + 1 scans (plus one idle scan when the latches aren't idle), and each scan flips 1-3 bits.

`Program::encode()` is a proposal for the wire format: format byte 1, length u16, step count u32, start image packed LSB first, then per step a header byte (flip count, bit 7 = capture), u16 flips, u16 capture position. Header 0x7F means 126 flips and no scan yet (for big flips). The bench's engine decides the real one.

Watch out for size: a 256-byte page program is about 4200 scans, roughly 17 KB encoded. That won't go in one 64-byte packet, so either the engine takes it in pieces or (probably better) the engine gets an SPI-specific op: the four cell positions plus the bytes, and it expands the edges itself. The `Program` is still the reference to check that against.

## Flash planner

`plan(layout, Current::Bytes(..) | Current::Crc(..), base, image, page, Outside::Erased | Outside::Keep)` gives, per sector the image touches: `Skip`, `EraseOnly` (new content all 0xFF), `ProgramOnly` (blank now, so no erase), `EraseProgram`, with the page writes (runs merged) and the 0xFF pages left out. The `Summary` has sectors skipped/erased/programmed, bytes written, bytes saved, bytes not erased. `Keep` needs the current bytes, not CRCs. CRC is plain IEEE CRC32 (zlib), so the target/probe routine must compute the same one over whole sectors.

The F429ZI is 2 MB dual bank; `stm32f4_bank1()` is only the first 1 MB. Bank 2 (sectors 12-23 at 0x08100000) is the same shape, so `stm32f4_bank1()` again with the addresses moved, but I haven't added it.

## Not tested on hardware

All of it. In particular:

- The fake's compliance model (EXTEST without the pattern leaves pins to the core) is my guess, not ST's behaviour. ST only says to keep NRST low.
- The fake's SAMPLE capture of output and control cells is the core's data and enable. That's the usual BC_1 wiring, and the learn code counts a pin's output cell as its own, but on the F429 it may differ.
- `SwjNrst` checks that nRESET reads back at the level it set. If Dory's NRST pin can't read back while driving, it will report a compliance error.
- `check_length` shifts 2x the BSDL length of zeros then ones, about 2000 bits on the F4. Fine on the fake, never timed on the Pico.
- The SPI side has never seen a real flash (no board has one wired).

## Hooks I need in files I don't own

- `dap.rs`: a `swj_pins(output, select, wait_us) -> u8`. `SwjNrst::set` builds DAP_SWJ_Pins (0x10) raw through `dap.transport.command` for now, and `bscan::ID_SWJ_PINS` / `PIN_NRESET` should go once `dap.rs` has them.
- The engine: a `Runner` for the probe-side vector runner (or the SPI op above), wherever the bench session's engine client lives.
- `main.rs`: nothing yet. `dory bs sample|drive|length|learn` would be the obvious commands, with `--allow PIN` feeding `DrivePolicy::allowing` and the board model's safe pins from wherever the board file ends up (the `dulsec` side).
- `fake.rs`: none. `fake_bs.rs` has its own TAP state machine, so I didn't need to touch the existing fake, but `fake::FakeTap` is reused as the plain TAP description.
