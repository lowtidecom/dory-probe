# Put-back order and the Dory reflash

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Session d152-pkg, 2026-12-03, after W10, from the owner's yes (via the coordinator) to fix the `pins.rs` put-back order
and reflash both bench Dorys with master's firmware. Logs in `bench/pkg-2026-12-03/f407-w10/` (17-28, the README has
the run by run). On master d9fc0e6, a896bff, 72dbf67.

## Put-back

`pins::put_back_writes` now lets go each pin that changed first: back to its input state as found (mode and pull), or
to `float` when it was found as something else (an output, an AF). Only then does every pin register go back as found,
in the part file's order, then the clocks. W9's core-direct buses and `pkg set` both use it. A hold's record on file is
written again after each `pkg set` inside the hold, so a dead process's put-back lets go the same pins. Two tests in
`host/tests/pins.rs` replay the writes and check the pin never drives low and an untouched output pin never lets go.

On the F407, PD5 into Dory GP5, `pkg set PD5=high` and its put-back, 5 times each at 921600 and 115200:

| dory | 921600 | 115200 |
|------|--------|--------|
| before (cb79d9c) | 1 byte (0x00) each of 5 | 1 byte (top bit set) each of 5 |
| after (d9fc0e6) | 0 of 5 | 0 of 5 |

So the low was between ~10 us and ~70 us, which fits docs/153's 47 us. I didn't use the LA spike for this: it needs
the d153 firmware on the Dory, and the tap gives a clean yes/no.

## Reflash

- F407's Dory D862B9E03D302176 (RP2350, level full): now runs `out/dory_on_pico2.master-a1b0759.uf2` (sha256
  50c74ea0...0356c, built from master's firmware, last firmware change a1b0759). `dory doctor` clean (fastest clean
  18.75 MHz, as before), the W10 UART check 5 of 7 as before (the 1200 tail, core-direct at 9600). core-direct now has
  the byte values right at 1200, 2400 and 4800 (W9 had them wrong at 4800), but the tap still loses the tail.
- **NOTE:** the firmware gives no build ID (bcdDevice only) and the RP2350's boot ROM has no CURRENT.UF2 to read
  back, so what says the new image is on there is the copy going through and the core-direct change above.
- F429's Dory D63AAE3CF3F431C4: NOT reflashed at first. Another program had it open (Access denied, no board lock
  held, no dory process: probably a WebUSB page). Later the same day, after the owner closed it: reflashed to master
  4ec331b's firmware (with the LA ops), `out/dory_on_pico2.master-4ec331b.uf2`, sha256 a73466a5...d112. `dory doctor`
  clean (18.75 MHz), W10's routine on USART3/PD8 at 115200 and 9600 by its own numbers (nothing listens on this PC),
  `la capture` answers. Logs in `bench/pkg-2026-12-03/f429-reflash/`.
- The F407's Dory then: left alone, as the d153 session had already put its build on it, and that image
  (`d153-logic/out/dory_on_pico2.d153-build.uf2`) is the same bytes as master-4ec331b's. `la capture` answers on it.
- `scripts/reflash.ps1` timed out waiting for the Dory to come back even when it was back: it read `dory list --json`
  as a bare list, and the answer is `{result: {probes}}` now. Fixed (a896bff), not rerun on a probe since.
