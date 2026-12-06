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

## SD4, pre-registered (after SD3, before it ran)

SD3 got 16 hits on f_00819a38, all with LR 0x0081_A8B8, and none on the other three. Reading the ELF around it: f_0081ad5c
(called from 0x0080_0614) calls f_00817698 twice (0x0081_AE44, 0x0081_AF0C) and halts on `se_illegal` unless the second
returns 0; then it loops at 0x0081_AF54: `f_0081a87c(r2-32664, buf, 1, 200)` at 0x0081_AF60, then compares the byte at
buf with 'g' (103) and 'p' (112). So it is a command loop reading one byte with a 200 timeout. f_0081a87c calls
f_00819a38 when the object's type word is 3; f_00819a38 calls f_0081984c, and only if that returns 0 calls
f_0081aa2c (the wait, 0x0081_AB2E) and then f_00819958 if that returns 3. f_0081a8c8 is called from 0x0081_AC56, inside
f_0081aa2c.

SD3's breakpoints were all set at once, and all 16 hits being identical (no r1 recorded) means I can't tell 16 calls from
one breakpoint `go` didn't get past. SD4 takes them one at a time: `sd4.sh`, 3 boots, for each of 0x0081_AE48 and
0x0081_AF10 (after each f_00817698 call), 0x0081_AF60, 0x0081_AF64 (after f_0081a87c), 0x0081_9AC6 in f_00819a38 (after
f_0081984c), f_0081aa2c, f_00819958, f_0081a8c8: `reset --halt`, one breakpoint, up to 4 `go`/`wait 5 s`/`regs` (pc,
LR, r1, r3, r4, r31).

Predictions:
- 0x0081_AE48 and 0x0081_AF10 hit once each per boot with r3 = 0 (so f_00817698 is the step past which the walk may
  stop: it's the UART-ish set-up that could take the clock from SYSDIV; I haven't read it through).
- 0x0081_AF60 hits 4 times with the same r1 (the loop) and r3 = r2-32664.
- f_0081aa2c hits with LR 0x0081_9AD6, r4 = 200. If it never hits, f_0081984c returns non-zero every time (0x0081_9AC6
  r3 != 0) and the 3800 idle-loop samples in C1e were a different reading of the same pcs; I'll say which.
- f_00819958 and f_0081a8c8: no prediction on whether they hit within 5 s (they wait on a byte or a timeout).
- Same on all 3 boots, every command rc 0, OSR 0x201 at the end.

## SD5, pre-registered (after SD4, before it ran)

SD4 got 4 identical hits at 0x0081_AE48 and 0x0081_AF10, which run once a boot (the loop at 0x0081_AF54 branches back
to itself, never above it). So `e200 go` from those breakpoints ran back into them. My guess: `Once::resume` steps off
an IAC with the breakpoint disabled, but the stock image's timer interrupt went pending during the halt, so the step
takes the interrupt instead of the instruction, and the handler's `rfi` returns to the same pc and the IAC fires again.
SD2's repeated hits were in the boot clock code, before interrupts are on, so they're real.

`sd5.sh`, 3 boots: break at 0x0081_AE48, go, wait, regs (msr), clear, one `e200 step`, regs.
Prediction: MSR EE (0x8000) set at the hit, and the step lands in the external input handler (IVOR4, 0x0081_1AB0) with
SRR0 = 0x0081_AE48, not at 0x0081_AE4A. If it lands at 0x0081_AE4A the repeats are something else and I'll say so.

## SD5 results

3/3 identical. At the hit MSR 0x9000 (EE, ME); after the one step pc 0x0081_0040, MSR 0x1000, SRR0 0x0081_AE48,
SRR1 0x9000. 0x0081_0040 is entry 4 of the vector table at 0x0081_0000 (16 bytes an entry), the external input
interrupt, whose `e_b` goes on to the handler: I'd written the handler's address, not the table's, otherwise as
predicted. So that's G7883, a Dory bug: stepping off a breakpoint takes whatever interrupt went pending while halted, the
handler returns to the breakpoint, and `go` hits it again. Every `go` from a breakpoint in code that runs with EE on
under this image's timer does this. SD3 and SD4's repeated identical hits aren't evidence of a loop running, only of
at least one hit.

Fix (dory, this commit): `Once::resume` steps off the breakpoint with `step_masked`, MSR[EE] and [CE] cleared for the one
instruction and put back after, unless it is an MSR writer (wrtee, wrteei, mtmsr, the rf*i family); if the step takes an
exception anyway, the bits go back into SRR1/CSRR1 instead.

## SD6, pre-registered (with the G7883 fix, before it ran)

`sd4.sh` again, unchanged, with dory built from this commit (~/dory-n34). Prediction: 0x0081_AE48 and 0x0081_AF10 hit
once and then "no hit in 5 s" (they run once a boot); 0x0081_AF60, 0x0081_AF64, 0x0081_9AC6, f_0081aa2c and f_00819958
hit 4 times (the loop really does go round, if f_0081aa2c times out in under 5 s; if it waits longer than 5 s, 1 hit
and no hit, and I'll say so); f_0081a8c8 once, as SD4. The same values as SD4 at each. Same on all 3, OSR 0x201 at the
end.
