# MPC5777C-DEVB: what the stock image does at the SIU_SYSDIV branches (G7882)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Tenth list item 1, for C. The 4M-step walk of devb-stock2.elf never reaches six functions the board runs
(f_008132ec, f_00813574, f_00819958, f_00819a38, f_0081a8c8, f_0081aa2c), and their reached callers branch on
SIU_SYSDIV (0xC3F9_09A0): f_008135b8 loads it at 0x0081_35D2 and switches on bits 13:12 through the jump table at
0x0082_0E28 (case 0 0x0081_35F0, 1 0x0081_35FE, 2 0x0081_3608, 3 0x0081_3616, which calls f_008132ec at
0x0081_361C); f_00813736 loads it at 0x0081_374A and tests bit 24. coverage.md has the rest.

New for this: `e200 capture --read` (DAC1-2 as a range on loads; the loaded word is in the hit's GPRs).

`sd1.sh`, 3 boots, each:
- SD1: `e200 reset --halt`, then `capture 0xC3F909A0 --end 0xC3F909A4 --read --count 40 --seconds 3 --quiet`: every
  load of SYSDIV from the reset vector on, with pc (the instruction after the load), LR and r0-r31.
- SD2: `reset --halt`, IAC breakpoints on four function entries, then up to 16 times `go`, `wait 3 s`, `regs`
  (pc, LR, r3, r30). Two groups: f_008132ec, f_00813574, f_0081a8c8, f_0081aa2c; then f_00819958, f_00819a38,
  f_008135b8, f_00813736.

Predictions:
- SD1: loads at pc 0x0081_35D6 (f_008135b8) and maybe 0x0081_374E (f_00813736), each with the loaded word in r7.
  After the boot writes SYSDIV (BW1: 0x10 then 0x0400_3110), the loaded value is 0x0400_3110, so bits 13:12 = 3
  (case 3, the f_008132ec call) and bit 24 = 0 (f_00813736 calls f_008135b8 with r3 = 27, not f_008132ec). Loads
  before that write would read the reset value and pick another case; I don't know if there are any.
- SD2: f_008132ec hit with LR 0x0081_3620 (from case 3) at least once; f_00813574 with LR 0x0081_3646, 365E or
  367A (cases by clock id in r30: 22/27, 23, 24); f_0081aa2c with LR 0x0081_9822 or 0x0081_9AD6; f_00819a38 with
  LR 0x0081_A8B8. Same on all 3 boots. If f_008132ec is reached only from 0x0081_4264/4270 (f_008141f4) and never
  from 3620, the SYSDIV switch isn't the way to it and my G7882 pointer was wrong.
- Every command rc 0, stock at the end (OSR 0x201).

## SD3, pre-registered (added after SD2, before it ran)

SD2's groups never got to the idle-loop chain in 16 hits: the clock functions (f_008132ec, f_008135b8) took every
one. SD3 is SD2 with one group, the four the clock functions crowded out: f_0081aa2c, f_00819a38, f_00819958,
f_0081a8c8. `sd3.sh`, 3 boots. Prediction: f_0081aa2c with LR 0x0081_9822 or 0x0081_9AD6, f_00819a38 with LR
0x0081_A8B8, f_00819958 with LR 0x0081_99FC or 0x0081_9AE2, f_0081a8c8 with LR 0x0081_AC5A; the same on all 3.
