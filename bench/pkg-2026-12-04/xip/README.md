# Code in flash, hot paths in RAM: before and after

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

D63AAE3CF3F431C4 on the NUCLEO-F429ZI, under `nucleo-f429.lock`, 2026-12-04. The owner's decision: the Pico 2
image stops being copied whole to RAM, only the timing-critical code stays there, and the RAM that frees goes
to the logic analyser.

`measure.sh OUTDIR WORDS` runs the same set each time: `info`, `doctor`, 256 KB reads of the F429's flash at
five clocks (3 each), the command trigger's edge counts, T1 at four delays, W10's UART routine on PD8 and
`la_rates.py` (copied from `bench/la-2026-12-03/rates`, with WORDS so it fills the whole buffer). `la_rates.py`
needs a `dory` with la.rs's MAX_RATE_8/16 at 150e6, built aside for this.

- `before/`: master d245dbb's image (everything in RAM, LA 63 K words).
- `after-a13a5cc/`: the first try. Our hot files and the script loop in RAM, the FreeRTOS kernel in flash.
- `after/`: 017b603, the kernel back in RAM, LA 72 K words. This is what's on the Dory now.
- `reflash.log`: the reflash to 017b603.

256 KB read, connect included, median ms:

| SWCLK | before | a13a5cc | 017b603 |
|---|---|---|---|
| 0.987 MHz | 4002 | 4215 | 3979 |
| 3.75 MHz | 1592 | 1783 | 1609 |
| 9.375 MHz | 937 | 1159 | 983 (945 over 8 more) |
| 18.75 MHz | 779 | 943 | 802 (788 over 8 more) |
| 37.5 MHz | 775 | 950 | 789 |

So a13a5cc cost about 2.4 us per word read, at every clock, which is CPU and not wire. Nothing on our own
per-transfer path calls into flash (checked in the disassembly), so it was the per-op work around it: every
script op takes a semaphore and a task notify and switches context, and with `tasks.c` in flash the XIP
cache (16 KB) couldn't hold that and the USB stack together. I bisected it on the bench with LA_WORDS
dropped to 63 K so things fit, 5 reads at 37.5 MHz each:

| in RAM as well | 37.5 MHz | 9.375 MHz |
|---|---|---|
| nothing (a13a5cc) | 918-955 | 1148-1164 |
| FreeRTOS kernel + TinyUSB | 753-777 | 937-951 |
| FreeRTOS kernel | 750-769 | 937-953 |
| TinyUSB | 770-820 | 980-985 |
| port, queue, list (no tasks.c) | 822-837 | 994-1010 |

The whole kernel it is, about 12.8 KB. TinyUSB stays in flash.

The rest is the same before and after, on both images:

- `doctor`: fastest clean clock 18.75 MHz, 37.5 clean with the synchroniser bypassed, the same one deliberate
  wire error in step 7.
- Command trigger: a DP read fires at edge 46 and not 47, `--peek` at 92 and not 93, `--poke` at 105 and not
  106, 3 of 3 each, at 1 and 37.5 MHz for the DP read and 4 MHz for the others.
- T1 by the probe's own clock: 2, 1001, 10048, 100048 us, as before (one 10 ms shot read 10066 once, the CPU's
  poll noticing late; ten more were 10047-10051). That's the probe timing its own wait, so it can't see the
  PIO's jitter, same caveat as T1's first numbers.
- W10 UART on PD8 at 115200 and 9600: the routine runs and puts the clock back. Nothing listens to PD8 here, so
  that's the routine's own numbers only.
- LA with 256 KB reads at 10 MHz streaming: no lost samples (no RXSTALL) at 8 pins 25/50/75/150 MHz and 16 pins
  12.5/25/50/150 MHz, 3 of 3 each, the buffer filled to 72 K words. SWCLK's pulses look the same width as before.

The first full run on a13a5cc had one 1 MHz read take 46.6 s with no warning; 16 more reads straight after
were all normal, and nothing like it showed on 017b603. I don't know what that was. If it comes back, it's
worth a look.
