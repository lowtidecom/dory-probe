# MPC5777C-DEVB: which safety registers the stock image reads at run time

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Tenth list item 4, the read side of boot-writes.md: once the stock image (devb-stock2.elf) is in its command loop, which
FCCU, ERM, SWT and CMU registers does it load, and how often? Compared with the walk.

## The walk's answer

cov/stock2-walk-g7880.json (C's G7880 fix), read sites on those blocks: CMU_0-8 CSR at 0x0081_37FC and ISR at
0x0081_3802, CMU_5 ISR again at 0x0081_4536, all reached, all in the boot clock code (sysdiv-truth.md has that code
at 0x0081_37DE-0x0081_3B2E). No read site on the FCCU, the ERM or either SWT anywhere in the image. The command loop
(f_0081ad5c from 0x0081_AF54 down, sysdiv-truth.md) is past where the walk stops, so it says nothing about the loop
directly; it does say there's no load of these blocks anywhere in the code it decoded.

## New in Dory for this

`e200 count --dac ADDR --end END`: the debug counter on DAC1-2 as a range (DBCR2 DAC12M 0b10), loads only with
`--read`. DAC2 and DBCR2 are put back afterwards, as DAC1 and DBCR3 already were. A test on the fake z7: the range
round the loop's loaded word counts the same loads a pass as the word, and a range that misses it counts 0.

## RA1, pre-registered

`ra1.sh`, 3 boots, each: `e200 reset`, 5 s for the boot to reach the loop, PIT_MCR and STM_CR read (whether FRZ
freezes them while JCOMP is up, freeze.md FZ5, which changes the loop's timing, not what it reads). Then:
- Control: `count --dac 0x0081_D528 --read` 30 s (the loop's object type word, loaded by f_0081a87c every pass) and
  the same as a range 0x0081_D520-0x0081_D530.
- For each block, FCCU 0xC3F8_0000-0xC3F8_4000, ERM 0xFFF6_0000-0xFFF6_4000, SWT_B and SWT_A 0xFFF3_4000-0xFFF3_C000,
  CMU_0-8 0xC3E6_C200-0xC3E6_C440: `capture --read` up to 20 hits in 20 s (pc, LR of each load), then
  `count --read` over the range for 60 s.

Then the hour: `ra1long.sh`, each block counted for 15 min on a boot of its own (reset, 5 s, the control word 30 s,
then the block), one lock per block so H's batch can run between (changed before any run: H's 264 MHz batch is
queued on the same lock). `ra1.sh` runs with LONG=0.

Lines:
- A1 (set-up): both controls count more than 0, and the range's rate is within 20% of the word's (one load a pass,
  nothing else in the 16 bytes that the loop loads, as far as I know; if the range is higher, something else nearby
  is loaded too, and that's not a failure of the range).
- A2: FCCU, ERM and SWT: 0 loads, captured or counted, 3 boots and the hour.
- A3: CMU: 0 loads in the loop (the walk's CMU reads are all boot code, done before the 5 s are up).

Prediction: A1-A3 hold. The stock image checks nothing at run time: it sets the safety blocks up at boot
(boot-writes.md) and never looks at them again, which is what the walk's sites say. If a block shows loads, the
capture's pcs say where, and that is a read the walk doesn't have.

## RA1 results

3 boots plus the hour, all on dory-n35 (546a704), nexus-runs/ra1. PIT_MCR and STM_CR read 0 on every boot, so FRZ
froze nothing here.

| | b1 | b2 | b3 | the hour (15 min each) |
| --- | --- | --- | --- | --- |
| control word 0x0081_D528, 30 s | 149 | 149 | 149 | 149 before each block |
| control range 0x0081_D520-D530, 30 s | 300 | 298 | 298 | |
| FCCU capture / 60 s count | none / 0 | none / 0 | none / 0 | 0 |
| ERM | none / 0 | none / 0 | none / 0 | 0 |
| SWT_A and SWT_B | none / 0 | none / 0 | none / 0 | 0 |
| CMU_0-8 | 20 hits / 299 | 20 hits / 299 | 20 hits / 299 | 4477 |

- A1: both controls count, about 5 a second (the loop's 200 ms wait, f_0081a87c's last argument). But the range counts
  2x the word, not within 20%, so the loop loads one more word in those 16 bytes each pass (or the same word twice). As
  written before the run, that's not a failure of the range, just more in it than I knew. The word count is the one
  to compare rates with.
- A2 holds: no load of the FCCU, the ERM or either SWT, captured or counted, on 3 boots and 15 min each (about 4500 loop
  passes' worth of nothing).
- A3 fails. Every CMU hit is the same load: pc 0x0081_4538 at the stop (the load is the instruction before it, the
  walk's CMU_5 ISR site at 0x0081_4536), LR 0x0081_4296, value 0. It runs 299 times a minute and 4477 in 15 min, 4.97
  a second, the same rate as the control word, so once a loop pass. The walk has this site reached, but I'd read it as
  boot clock code with the others; it's in code the command loop calls too. The CMU_0 CSR and ISR sites (0x0081_37FC,
  0x0081_3802) don't show at run time.

So the stock image does look at one safety register at run time: CMU_5's ISR, once a pass, reading 0 (no clock event)
the whole time. Not the FCCU, not the ERM, not the watchdogs. The walk had the site; what it didn't have was that the
loop gets there, because it stops before the loop (sysdiv-truth.md). Which caller at 0x0081_4292 makes the call, and
what the image does if the ISR isn't 0, I haven't looked at yet.

