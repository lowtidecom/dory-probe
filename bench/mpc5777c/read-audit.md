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

## Who reads CMU_5's ISR, and what for (twelfth list item 2)

From devb-stock2.elf (objdump -d, VLE):
- f_0081aa2c, the loop's wait (called with 200 each pass, sysdiv-truth.md), starts with `f_00814784(26, &freq)`, a
  stub for f_008141f4(clock, &freq), and turns the frequency into ticks a millisecond (freq / 1000, the mulhwu by
  0x1062_4DD3 and >> 6). Then it clears PIT_MCR MDIS (0xC3FF_0000, bit 0x2) and loads PIT channel `3 - PIR` (3 on
  Core0) with that: the loop's 200 ms timeout is PIT channel 3. If the call returns non-zero, or the frequency is 0,
  it hits `se_illegal; e_b .` (an assert) at 0x0081_AA72 / 0x0081_AA8E.
- f_008141f4 for clock 26 (20 < id <= 39) calls f_008135b8 (that's the LR 0x0081_4296 the capture saw), then, if that
  returned 0, looks the clock up in a table at 0x0082_1134 (one CMU base per clock id, 0 for none). Clock 26's is
  0xC3E6_C340, CMU_5 (the CMUs are 0x40 apart). It loads base + 0x10, the ISR (0x0081_4536), and switches on its low
  4 bits through the table at 0x0082_0F60: 0 -> 0 (fine); 1 -> 0x1403; 2 -> 0x1402; 4 -> 0x1404; 8 -> 0x1401;
  3, 5, 6, 7 -> 0 (fine); above 8 -> 0 (fine).
- The program interrupt (IVOR6, the vector table's 0x0081_0060) goes to 0x0081_1B32, which saves ESR, calls
  f_00811980, sets MSR SPE, then calls f_00811800, which is `e_b .` (0x7800_0000) and nothing else.

So on a non-zero CMU_5 ISR with exactly one flag set, the next pass of the command loop asserts and the core spins in
f_00811800 for good; the serial loop is dead until a reset. With two or more flags set at once (3, 5, 6, 7, or anything
with bit 8 and another) the switch falls through to 'fine' and the loop carries on as if the clock were good. The ISR
flags are never cleared here either (it only reads), so one event, once seen, stops it on the very next pass. That's
the walk's site with a reason behind it: it isn't a safety check that reacts to anything, it's a clock driver
asserting.

That the switch passes combined flags is a finding about the image, not the part: G8062 (two CMU_5 events at once read
as a good clock in the stock image's f_008141f4). Static only. CM1 below checks the one-flag path on the board without
making any clock event: a breakpoint after the load and the pc moved to the case-1 arm.

## CM1, pre-registered

`cm1.sh`, 3 boots each way: reset, 5 s, break at 0x0081_453A (after the ISR load), wait. Control: clear, break at
0x0081_AA78 (just past the assert check), go, wait 2 s. Case 1: the same with `set-pc 0x0081_455E` first (the arm for
ISR & 0xF == 1, r3 = 0x1403). Then halt and read pc, LR, SRR0, SRR1, ESR, r3 each time; reset at the end.

Prediction: the 0x0081_453A break hits within 3 s on every boot (once a pass). Control: the 0x0081_AA78 break hits
(r3 0 at it, the call returned fine). Case 1: no hit in 2 s; the halt finds the pc at 0x0081_1800 (the `e_b .`), SRR0
0x0081_AA72 (the se_illegal), ESR with the illegal-instruction bit (0x0800_0000, PIL, if I have the Book E layout
right). No clock or CMU register is written by any of it, so nothing here can raise a clock event; the reset at the end
puts the image back.

### CM1 results

3/3 each way (nexus-runs/cm1, dory-n38).
- The 0x0081_453A break hits on every boot (r3 0x68, 26 x 4, as the RA1 capture had), so the read runs each pass.
- Control: the 0x0081_AA78 break hits (IAC2), r3 0: the frequency call came back fine.
- Case 1: r3 0x1403 back from f_008141f4 (5123, the case-1 code), and the core stops at 0x0081_AA74, just past the
  se_illegal at 0x0081_AA72, with no DBSR event, ESR 0 and SRR0/SRR1 not those of a program interrupt. Not in
  f_00811800 as I predicted.

The error path is as worked out; the last hop isn't, and that's Dory's doing. Dory keeps OCR[FDB] set (e200.rs: 'FDB,
se_illegal breaks'), which turns any se_illegal into a debug entry, and it stays set while the core runs. So with Dory
attached the image's asserts halt the core where they are (a `wait` says 'no DBSR event (OCR[DR], or se_illegal with
FDB)') instead of going through IVOR6 into the `e_b .` at 0x0081_1800. Without a debugger the static reading stands
(program interrupt, then the spin), but I haven't seen that, as anything that watches it is a debugger. Worth knowing
for anyone reading a stock-image stop under Dory: a stop with no DBSR event at an se_illegal is the image's own assert.

## NW1, pre-registered (twelfth list item 3: G7100 on this part)

G7100 was an F4 thing: running reads of flash came back wrong while the core slept with DBGMCU_CR 0. The question here
was whether Nexus running reads (RWA, no halt) hold up while the stock image has Core0 in wait/sleep. It never does:
there's no `wait` in devb-stock2.elf at all (objdump), and the loop's wait in f_0081aa2c is a busy poll of a byte an
interrupt sets (0x0081_AB2E-0x0081_AB46). The MC_ME low-power modes would mean mode and clock changes, which this list
rules out. So the closest test that changes no clock: Core0 sent to a two-word loop in spare SRAM, `wait` then `e_b`
back to it, with the stock image's MSR (EE on), so the stock interrupts (PIT channel 3 among them) wake it, the
handlers run, and it goes back to `wait`.

`nw1.sh`, 3 boots, each: reset, 5 s, halt, poke 0x4007_F000 = 0x7C00_007C (wait), 0x79FF_FFFC (e_b -4), and take
halted references of flash 0x0081_0000 (4 KB), SIU 0xC3F9_0004 (8 bytes) and the two SRAM words. Control: go (the
stock loop, busy-polling), 20 running reads of each, compared with the references; halt, pc. Then `set-pc 0x4007_F000`,
go, the same 20 reads of each; then three halt/go pairs reading pc, MSR, SRR0.

Prediction: 60/60 match each way on each boot; the halts in the `wait` phase find pc 0x4007_F000 or 0x4007_F004 (or in
a handler, 0x0081_xxxx with SRR0 0x4007_F00x, now and then). Nexus is its own bus master and `wait` stops the core's
fetch, not the platform clock, so the reads shouldn't care. If a halt finds pc 0x0081_1800, the core doesn't take
`wait` (an illegal instruction, into the image's spin) and the phase says nothing about sleep; I'll say so. The poke
and set-pc change the program, not the hardware; the reset at the end puts the stock image back.

NW1 run 1 (nexus-runs/nw1-run1, dory-n38) was a set-up miss, and a Dory bug. b1's loop phase read 60/60 equal (flash,
SIU, SRAM). Once Core0 was in `wait`, every command failed: 'OnCE status 0x205 [MCLK] hasn't its fixed 0b001: the OnCE
TAP didn't answer'. That includes the `reset` at the start of b2 and b3 and at the end, so the 'DIFF' counts after
that are reads that never ran, and the board sat in my wait loop until I recovered it. OSR bit 2 is WAIT, as far as
I can tell, and Dory took the low three bits for the fixed IR capture (0b001), where only the low two are fixed. So a
core in `wait` (OSR 0x205) looked like no TAP at all. G8063, fixed in dory 7614914 (FIXED_MASK 0x3, WAIT named); with
it `status` reads 'OSR 0x205 [MCLK WAIT]' and `reset` brought the board back to the stock loop (0x0081_AB36), at
19:50. Between 19:44 and 19:50 any other session's Dory command would have failed the same way; the coordinator has
that. The stock image never runs `wait`, so this didn't show before.

Run 2: `nw1.sh` unchanged, dory-n39 (7614914).

### NW1 run 2 results

3/3 (nexus-runs/nw1, dory-n39). Every running read equal to its halted reference: flash 4 KB, SIU 8 bytes and the SRAM
words, 20 each, in the stock loop and with Core0 in `wait`, 360 of 360. The loop-phase halts land in the busy poll
(0x0081_AB2E-0x0081_AB42). Every wait-phase halt (9 of 9) finds pc 0x4007_F004 with SRR0 0x4007_F004 and MSR 0x9000:
the core took `wait`, an interrupt woke it (SRR0 is the instruction after the wait, where the handler's rfi went back
to), and it went back round. Status during the wait phase reads 'OSR 0x205 [MCLK WAIT]' with the fixed build.

So G7100 doesn't carry over: Nexus running reads hold up with Core0 in `wait`, as predicted. That's `wait` only; the
MC_ME low-power modes (STOP, HALT) gate clocks and weren't tried (mode changes are out for this list). The one thing
`wait` did break was Dory itself (G8063, above).


## NX1, pre-registered (fourteenth list item 2: every write to an SRAM range, stock image running)

What the chip RM says first (Rev. 8.1 §58.4, §59.5.2): Nexus data trace messages (DTM) leave only through the
auxiliary port (MDO/MSEO/MCKO), queued in a FIFO that discards on overrun; nothing in the NPC or NDI chapters reads a
message back over JTAG. The DEVB gives Dory J115's JTAG and JCOMP only (nexus-jtag-only.md), no aux port, and the
e200z759n3 core RM isn't on disk (Q11). So a message log of every write isn't on offer over JTAG; I'm not testing that
further (nexus-bus.md already found the NXDM watchpoint latches nowhere JTAG reads). What JTAG does give, on a range
of the stock image's stack:

`nx1.sh`, 3 boots, each: `e200 reset`, 5 s, `regs` for r1, range = r1 - 0x200 to r1 + 0x100 (16-byte aligned), then:
- `count --dac LO --end HI --write --seconds 2`: the exact number of stores (DAC1-2 range, debug counter, halts only
  to set up and read). Prediction: more than 0; the stock loop makes a call chain every 200 ms (PIT 3) and the PIT
  and eDMA interrupts push frames, so hundreds to thousands a second (a reading beyond 'more than 0').
- `nexus watch LO --end HI-1 --write --seconds 2 --every-ms 1`: the DC1 latch. Prediction: a hit on the first poll
  or two; it says that a store happened, not where or what.
- `capture LO --end HI --count 50 --seconds 10`: every store, halting Core0 at each one (DAC range, pc, lr, r0-r31).
  Prediction: 50 hits inside 10 s, pcs in function prologues (`se_stw r0,44(r1)`, `e_stmw` at 0x0081_AA32-34 as GD3
  disassembled) and interrupt entry code. No store is missed (each halts the core), but the program runs slower while
  it's watched.
- After: OSR 0x201 (not halted, not in `wait`), PC FIFO in the loop (0x0081_AB2E), FCCU NORMAL with IRQ_STAT 0 and
  NCF_S1 0xC00 as SF2.

So the answer I expect: yes for every write in a range, but only by halting at each (`capture --end`), with an exact
count of them for free (`count`); without a halt, a count and a one-shot latch only.

### NX1 results (2026-12-06, `nexus-runs/nx1`, Dory 5777w a8485bb)

As predicted, 3 boots of 3. r1 0x4000_2FF0 each boot, so the range is 0x4000_2DF0-0x4000_30F0.

| | Boot 1 | Boot 2 | Boot 3 |
|---|---|---|---|
| `count` stores in 2 s | 10,510 | 10,505 | 10,510 |
| `nexus watch` latch (DC1 0x2) | 0.5 ms, poll 1 | 1.7 ms, poll 2 | 0.4 ms, poll 1 |
| `capture` 50 stores | 1.29 s (hits 0.025-1.320 s) | 1.32 s | 1.31 s |
| after | OSR 0x201, PC FIFO 0x0081_AB2E x8, NORMAL, NCF_S1 0xC00, IRQ_STAT 0 | same | same |

The stock image stores about 5,250 times a second into that range, and the running count goes up evenly (1,305 or so
every 0.25 s). `capture` caught 50 of 50, all five stores of one code run at 0x0081_1AB4, AB8, ABA, ACC, AD2, ten times
each: interrupt entry code saving registers, not the loop's prologues I'd guessed. While it's watched the core does
about 38 of these stores a second against 5,250 free, so about 140 times slower: each hit is a halt, a register dump
and a resume over USB, and while halted the next interrupt is already pending, so every resume goes straight back into
the same handler. The image came out of it fine all 3 times.

So the answer to item 2: Dory logs every store to a range while the stock image runs, but only by halting at each one
(`e200 capture --end`); at this image's rate that's a slowed-down program, not a trace. Without halting you get the
exact number of stores (`count`, 0 lost, it's a hardware counter) and a one-shot 'a store happened' (`nexus watch`).
Data-trace messages, which would be the real answer, need the aux port. Next on this, if it's wanted: gdb `watch`
(Z2-Z4 on the DACs) so a gdb session can do what `capture` does.
