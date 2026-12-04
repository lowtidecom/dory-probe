# The trigger's ops moved, and re-measured (2026-12-04)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

docs/153's logic analyser landed on master first and took the op numbers the FI trigger had been using, so the
trigger moved up: script ops 0x12 TRIGARM, 0x13 TRIGWAIT, 0x14 TRIGPIN, and firmware op 0x18 TRIG. Nothing about
the trigger's behaviour changed with the numbers, but the measurements were taken against the old firmware, so
they are re-taken here on the new image.

Rig: Dory 34FB66857DDFD38C (Pico 2, clk_sys 150 MHz) on the CW308 with an STM32U585 (DPIDR 0x0be12477, DPv2).
That is a different target from the one the first measurements used (the owner's F407 board on Dory
D862B9E03D302176), which is the useful part: the edge counts are SWD framing and should not care which part is
answering.

## The edge counts, re-taken

| what is on the wire | edges, F407 (2026-12-04 am) | edges, U585 (this run) |
| --- | --- | --- |
| `--dp 0` (a DP read) | 46 | 46 |
| `--peek` (an AP read) | 92 | 92 |
| `--poke` (an AP write) | 105 | 105 |

Same numbers on both parts. `--at 46` on a DP read fires 3 of 3 and the read still answers 0x0be12477; `--at 47`
never asserts and says so. 91 and 92 fire on a `--peek`, 93 does not; 104 and 105 fire on a `--poke`, 106 does
not. The named points (request, ack, data, parity) all fire.

T1 (`--after-reset 0 --cycles 1500`) fires 3 of 3, the shot taking 11 us by the probe's own clock against the
10.0 us the cycle count asks for - which is the microsecond-resolution sanity check, not a jitter number. T2
(`--on-pin rising`) correctly reports "no edge came on GP15": nothing is wired to the trigger-in pin on this rig.

## What the renumbering turned up: the two features cannot share pio2

Both the trigger and a capture live in pio2, and there is not instruction room for both. Worse than that, with a
pre-trigger capture armed, the trigger *armed and asserted and then never released* - GP14 left high, the shot
reported as "asserted and not released". A capture and a trigger interfere in the block rather than failing to
fit in it.

So there is now an interlock in the firmware, both ways: `dory_la_holds_pio()` and `dory_trig_holds_pio()`. The
trigger refuses to arm while a capture holds pio2 (status 5, DONE 2 from a script) and LAARM refuses while a
trigger holds it (a new status 3, which it had been calling bad arguments). Both messages name the other feature
and the way out. Checked on the bench:

- trigger alone: 2 of 2 fired
- `la arm --pre 50%` then the trigger: refused, "a logic-analyser capture is armed in it (`dory la read` takes it and stops it)"
- `la arm` with no pre, then the trigger: refused the same way
- `la read` then the trigger: 2 of 2 fired again
- a capture after that: 1024 samples, fine

## The RAM that cost

With the trigger's code in the same image, the Pico 2 build put `.heap` 632 bytes past the end of RAM - the whole
image is copied to RAM here. LA_WORDS went from 64 K words to 63 K (256 KB -> 252 KB of capture depth), which
leaves 1,888 bytes spare in a 524,288-byte RAM. The next thing added to this image will have to take another page
off it, and that is worth a decision rather than a reflex: 252 KB at 150 MHz is still 1.7 ms of 8-pin capture.

Images: `dory_on_pico2.uf2` sha256 2377296d6829162e0727a8a08500933f2424d24a701b0f604fd912720adb4c0e (the
interlock build, what 34FB66857DDFD38C runs now).
