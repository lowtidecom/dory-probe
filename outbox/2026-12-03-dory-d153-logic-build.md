# docs/153 built: Dory as a logic analyser

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Session d153-logic, 2026-12-03. Branch `d153-logic` rebased on dory-probe master cb79d9c (my copies of the DELAY and
uart_tx fixes dropped, master has them as a1b0759 and f4b8050). docs/153 decided by the owner, Q1-Q10 as proposed
(dulse-design 60bc3c2). The spike's note is `2026-12-03-dory-d153-logic.md`, this one is the build.

## What's there

- Firmware `dory_la.c`: pio2 + DMA into 256 KB. Ops 0x13 LAARM, 0x14 LASTAT, 0x15 LAREAD, 0x16 LASTOP, 0x17 LAMARKS.
  Engine script ops 0x10 LASTART and 0x11 LAMARK. A straight capture stops the state machine through a chained DMA
  channel at the last word (without that, the FIFO stalled afterwards and showed up as a false RXSTALL). Pre-trigger
  runs the DMA as a ring, and a second state machine on pio2 waits for the pin and fires an IRQ that sets an alarm
  for the post part. RXSTALL comes back as flag bit 0 of LASTAT. A Pico (RP2040) Dory says "not on this chip" (Q9).
- Host: `dory la capture/arm/read/decode`, and `--capture` (with `--rate`, `--capture-out`) on `bus i2c`,
  `bus spi` and `bus uart`. GP0-GP15 in blocks of 1/2/4/8/16. 50 MHz at up to 8 pins and 25 MHz at 16 are the
  promise, and anything faster is refused before anything is sent. Decoders for UART (with baud found from the
  low pulses), I2C and SPI. Files out as VCD and sigrok .sr. No RLE (Q4).
- `bus ... --capture` checks what was sent against the wire: the bytes, plus the worst edge against the ideal
  timing for UART. `--via core-direct` triggers on LASTART at the script start, while the target's own peripheral
  (core) and bs trigger on the pin with 10% pre.
- Page: a Logic view (`web/page/views/logic.js`) with capture, zoom and pan, decode, saving .vcd and .sr, and a
  "Run + capture" row for a bus command. It's checked on the fake f4 over ws, not on a real Dory in the page. Its
  "Run + capture" lives in logic.js rather than package.js, to stay off d152-pkg's file.
- Tests: 7 unit tests in la.rs. The cli goldens are la-arm, la-read, la-capture, la-too-fast, la-pre-needs-pin,
  la-decode-bin (on a real 9600 baud capture from run 3) and bus-uart-capture. README table regenerated.

## Max rates (D862B9E03D302176, F407 board, 256 KB SWD flash reads at ~9.4 MHz streaming at the same time)

| pins | rates tried (MHz), 3 reps each | lost samples |
|------|--------------------------------|--------------|
| 1, 4 | 150 | none |
| 8 | 25, 50, 75, 150 | none |
| 16 | 12.5, 25, 37.5, 50, 75, 150 | none |
| 32 (`la_raw_stall` example, past the host limits, no SWD load) | 75 / 150 | none / STALLS, flag set |

So the hardware does 150 MHz at 16 pins even with USB busy. I kept the promise at 50/25 as decided, as I'd rather
not promise the headroom until it's been seen on a second Dory. The 32-pin stall is the useful bit, as it shows RXSTALL
catches a real overflow. SWCLK pulse widths in those captures fit ~10 MHz (8 samples high at 150 MHz). Scripts and
summaries in `bench/la-2026-12-03/rates/` (the .bin captures deleted, 256 KB each).

## On the bench

- core-direct `bus uart --capture` at 1200, 2400, 4800 and 9600: the bytes are right, but the stop-bit edge comes
  40-90 us early, as each byte runs about 8-18 us short. That's in uart_tx (bus.rs, d152-pkg's), so I'm reporting
  it rather than fixing it. On the first try at 9600 one byte was wrong (0xa5 for 0x65), and I haven't seen it again.
- Target USART (`--via core`) at 9600 and 115200: right, worst edge 2.5 and 0.9 us.
- Triggers: a pin without pre gives the trigger at sample 0. pre 20% put it at sample 10010 of 50000. pre 50% on a
  ring that hadn't filled yet keeps all of it (trigger at 89491 of 214484). The host snaps the trigger to the edge.
- .sr is a stored zip with version 2 metadata, and `la decode` reads it back. PulseView isn't installed here, so it
  hasn't been opened there (worth a try).
- Captures in `bench/la-2026-12-03/capture/`.

## Left out and found

- Q10 (UART0 receiver dropping bytes with `drops` 0) is in DORY-NEXT.md, Open item 9, as its own task.
- pkg_cli's warning that core-direct's UART "isn't seen to work" is stale now. It's d152-pkg's text.
- `scripts/reflash.ps1` timed out on every reflash of D862 here (the probe came back fine). a896bff on master fixes
  that, so it's only for the record.
- No page test for the Logic view (serve.py and test.js are d152's). A `lines` step running `la capture` on the fake
  would be the cheap one.
- D862 is left on this build's firmware. d152-pkg's reflash to master-a1b0759 came before my bench runs, and master
  hasn't touched firmware since, so what's on D862 is master's firmware once this lands.
