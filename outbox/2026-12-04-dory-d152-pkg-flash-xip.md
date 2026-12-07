# Code in flash, hot paths in RAM

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Session d152-pkg, 2026-12-04, from the coordinator, on the owner's decision about the Pico 2's RAM. Master
6775e77, a13a5cc, 017b603 and the docs commit after. Bench logs and the bisect in `bench/pkg-2026-12-04/xip/`.

## What changed

`copy_to_ram` is gone. The firmware runs from flash, and the hot paths are kept out of it with the SDK's own
override (`pico_add_linker_script_override_path` and our `firmware/ld/default_{text,rodata}_excludes.incl`). Whatever
those leave out of flash, the SDK's .data section takes and runs from RAM. Whole files in RAM: probe.c,
sw_dp_pio.c, jtag_pio.c, DAP.c, JTAG_DP.c, dory_trig.c, dory_la.c and the FreeRTOS kernel. Single functions with
`__not_in_flash_func`: the engine's script loop and what it calls per op, and the lock's per-transfer hooks. Ops
didn't change, so the op table stays at 1.

RAM code and data went from 82.7 KB to 41.3 KB. LA_WORDS 63 K --> 72 K words (252 --> 288 KB), host
`la::MAX_WORDS` and the fake follow it, and 7,560 bytes are spare on a Pico 2 (it was 1,888). The rule for
the next feature is in DORY-NEXT, "Code in flash, hot paths in RAM".

## The gotcha

The first try (a13a5cc) left the FreeRTOS kernel in flash, and reads got about 20% slower: 256 KB at 37.5 MHz
went from 775 to 950 ms, the same ~2.4 us a word at every clock. Our own per-transfer code was all in RAM. The
cost was the per-op semaphore, notify and context switch with `tasks.c` thrashing the 16 KB XIP cache against
the USB stack. Bisected on the bench: TinyUSB in RAM got it to 800 ms, port/queue/list to 830 ms, the whole
kernel to 760 ms. So the kernel went in (about 12.8 KB, which is why it's 72 K words and not more) and TinyUSB
stayed out.

## Before and after, F429 Dory D63AAE3CF3F431C4

| | d245dbb (all RAM) | 017b603 |
|---|---|---|
| 256 KB read, 1 / 3.75 / 9.4 / 18.75 / 37.5 MHz, ms | 4002 / 1592 / 937 / 779 / 775 | 3979 / 1609 / 945 / 788 / 789 |
| doctor, fastest clean | 18.75 MHz | 18.75 MHz |
| command trigger, DP / peek / poke | 46 / 92 / 105 edges | 46 / 92 / 105 edges |
| T1 by the probe's clock, 1 us-100 ms | 2 / 1001 / 10049 / 100049 us | 2 / 1001 / 10048 / 100048 us |
| LA, 8 pins to 150 MHz, 16 to 150 MHz, reads streaming | no lost samples | no lost samples, 72 K words full |
| W10 UART on PD8, 115200 and 9600 | runs | runs |

The reads are within their spread run to run (9.4 and 18.75 MHz are medians of 11). Nothing listens to PD8
here, so the UART is the routine's own numbers. And T1 here is the probe timing its own wait, so it can't
show the PIO's jitter, which still needs the scope.

## Two fixes on the way

- PROBE_VERSION went stale: Ninja decided what to rebuild before the `version` target rewrote `version.h`, so the
  image kept the previous commit's string (it said 8027a9d on what was 6775e77). The header is now that
  target's BYPRODUCT. Checked by committing and rebuilding: the new commit showed up in both images by itself.
- `reflash.ps1 -Uf2 relative\path` read the path relative to the wrong directory and failed after the bootsel,
  leaving the Dory in BOOTSEL mode. The path is resolved and checked first now.

## Firmware

`out/dory_on_pico2.master-017b603.uf2` sha256 5656847a0d4818c039c7d084e18e1e5b279b6f18f1f847e10a365bb03b16ad83,
`out/dory_on_pico.master-017b603.uf2` sha256 17e758813a164f7edaa2b4a4ff09fca06d48d006c94d54a452d9ae1753fa8d7d.
Only the F429's Dory has it. The RP2040 build has the same layout and builds, but no Pico (RP2040) Dory has
run it. **NOTE:** a Dory still on d245dbb's image passes the op table check, but the host now asks for 72 K words
by default, so its `la capture` without `--depth` gets the firmware's refusal. No such Dory exists right now:
the F429's was the only one, and the other three are on op table 0 and need a reflash anyway, which gets them
this image. I didn't bump the op table for it, since no op changed (the coordinator's call).

One thing I couldn't explain: on a13a5cc one 1 MHz read took 46.6 s with no warning. Sixteen straight after
were normal, and none of the 017b603 runs did it.
