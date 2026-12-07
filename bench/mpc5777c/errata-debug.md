# MPC5777C-DEVB: the debugger-side errata H's sweep left

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Tenth list item 3: the e200z7 core and Nexus/OnCE errata that H's sweep (dulse-bench results/mpc5777c-errata-2026-12)
didn't run because they're on the debugger's side. Only the ones that need no trace pins. The DEVB is wired JTAG-only
(nexus-jtag-only.md: no MDO, MSEO, MCKO, EVTI or EVTO).

## Which ones

From the 3N45H and 2N45H sheets, plus the sibling e200z7 sheets H used (MPC5674F 0N31E, MPC5676R 3N23A). There's no
separate e200z7 core errata document in hw/vendor-docs, so the IAC/DAC, step/halt, OnCE status and PC FIFO items
the list names aren't here to run from. If there is one (NXP's e200z759n3 core errata), it needs fetching first,
and I haven't.

| Erratum | What | Here |
| --- | --- | --- |
| ERR001279 (5674F) | NZ7C3 RWA/RWD/RWCS cleared by system reset | RW1 |
| ERR002996 (5674F) | PIT_RTI: RTI value corrupted at a breakpoint with MCR FRZ 1 | RT1 |
| ERR007545 | JTAGC TCK low to TDO valid is 14 ns, not 10 | TK1 |
| ERR009856 | SWTs run when one core is stepped with the other halted | already run: nexus-two-core.md T4/T6 |
| ERR010610 | SIU_HLT1 core halt needs NPC on once Nexus is used | already run: H's P152 |
| ERR050782 | TBU/TBL rollover | already run: H's P3, P12 |
| ERR006990 | cJTAG check packet glitch | not run: Dory speaks 4-wire JTAG only |
| ERR008340 | EVTO_B toggles with DTS when MCKO_EN 0 | not run: EVTO isn't wired to anything |
| ERR006726, 007120, 010737, 006481 | MCKO gating, DQTAG length, sync after overflow, resource full | not run: trace messages, need MDO/MSEO |
| ERR004396, 003419 | e200z7 erroneous fetch, exceptions on speculative prefetch | core, not debugger (H: needs trace) |

Also found on the way (sysdiv-truth.md SD5): G7883, Dory's step off a breakpoint taking a pending interrupt. That one is
a debugger bug, not silicon; fixed in dory d8827ce.

Every script takes the board lock per run, 3 boots, stock image at the end. Probe flags `--probe 1C3EB85637B5D9F5
--tap-enable GP8`. Since 72a2c04 Dory keeps JCOMP driven between commands, so a sequence of commands is one JCOMP-high
stretch unless a command says `--tap-release`.

## RW1, pre-registered (ERR001279)

`rw1.sh`, each boot: `e200 reset`; `nexus-reg` writes RWCS 0 (AC 0, so no access starts), RWA 0x4001_2340, RWD
0x5A5A_1234, then reads RWA, RWD, RWCS back. Control: an `e200 status` (a new dory process, JCOMP kept), read again.
Then `e200 reset` (RESET_B, JCOMP held) and read; set again; a software system reset (SIU_SRCR SSR, written over
Nexus with `--no-readback`) and read.

Prediction: not seen. The reads after both resets match what was written, as after the control. VERDICTS.toml has it
as "probably does not hold" (5674F-only; the RM names only POR, JCOMP and TLR as Nexus resets). If the control
already reads 0 or other values, Dory's own attach touches RWA and the run says nothing about the erratum.

RW1 run 1 (nexus-runs/rw1-run1) was a set-up miss: I wrote `nexus-reg` for `nexus reg`, so every register write and
read was a usage error and only the resets ran (the SSR three times, board fine after, OSR 0x201). Fixed in `rw1.sh`,
nothing else changed; run 2 is the run.

### RW1 run 2 results

3/3 boots identical (nexus-runs/rw1/rw1.txt):

| Step | RWA | RWD | RWCS |
| --- | --- | --- | --- |
| written (0x4001_2340, 0x5A5A_1234, 0) and read | 0x4001_2340 | 0 | 0 |
| control, after a new dory process | 0x4001_2340 | 0 | 0 |
| after `e200 reset` (RESET_B, JCOMP held) | 0 | 0 | 0 |
| written again | 0x4001_2340 | 0 | 0 |
| after the Nexus-written SSR | 0xC3F9_0010 | 0x0000_0080 | 0xD000_0005 |

RWD doesn't read back what was written (0 every time, with no access started), so RWA is the only marker; RWCS is 0
as written. RWA survives the control and is cleared by the RESET_B pin with JCOMP held the whole time. Dory's
`e200 reset` (`Once::reset_run`) writes OCR 0 and pulses RESET_B, with no TLR and no JCOMP change, so the clear is the
part's. That's ERR001279's text, against my prediction: seen, for the pin reset.

After the SSR, the three registers hold Dory's own SSR write (RWA the SRCR address, RWCS AC, RW, word, CNT 1, DV). So
either the SSR clears nothing, or the SSR never happened: I didn't check that the write reset the part. RW2 checks.

## RW2, pre-registered (after RW1 run 2, before it ran)

`rw2.sh`, 3 boots: `e200 reset`, read SIU_RSR (0xC3F9_000C) over Nexus; SSR written over Nexus as in RW1; read RWA,
then SIU_RSR; then RWA set to 0x4001_2340, halt, the SSR by a core store (`e200 poke`, as H's P155 did it from code),
go, read RWA, then SIU_RSR.

Prediction: after RESET_B the RSR shows ERS (0x4000_0000 in the SVD's numbering, bit 30). The Nexus-written SSR: I
don't know if a Nexus write to SRCR resets the part; if RSR shows SSRS (bit 17, 0x0002_0000) and RWA still holds
0xC3F9_0010, the SSR leaves RWA alone. The core store: RSR shows SSRS, and RWA reads 0x4001_2340 if a software system
reset doesn't clear it, 0 if it does. My guess is that it does clear it, as the pin did.

### RW2 results

3/3 identical (nexus-runs/rw2). SIU_RSR after RESET_B 0x4000_8080 (ERS). The Nexus-written SSR does reset the part:
RSR 0x0002_8080 (SSRS) after it, and RWA still reads 0xC3F9_0010. The core-store SSR resets it too (the `poke` itself
fails with OSR 0x241 [MCLK RESET] as the reset lands, then RSR 0x0002_8080 again) and RWA still reads 0x4001_2340, as
set before it. So my guess was wrong for the software reset.

G7884: on this part ERR001279 (a 5674F item, on neither MPC5777C sheet) shows for the external reset and not for the
software system reset. RESET_B with JCOMP held clears the core Nexus RWA (RW1, 3/3); an SSR from Nexus or from the
core leaves it (and RWCS) alone (RW2, 3/3 each). A tool that sets RWA before a pin reset has to set it again after,
which Dory does anyway (every access writes RWA first). The sheet's workaround covers it.

## RT1, pre-registered (ERR002996)

`rt1.sh`, each boot: `e200 reset`, halt, record the stock PIT_MCR/RTI registers, then MCR MDIS_RTI 0 and FRZ 1 (the
other MCR bits as stock had them), RTI_LDVAL 0xFFFF_FFFF, RTI_TCTRL TEN (TIE 0). Then 150 cycles of: `e200 halt`,
peek RTI_CVAL twice (two dory processes, ~0.3 s apart), `e200 go --tap-release`. The release matters: with JCOMP high
PIT is frozen the whole time (freeze.md FZ5), so without dropping it the halts wouldn't start or end a freeze at all.
Each cycle is one JCOMP rise plus a debug halt and one go with JCOMP falling. Then MCR FRZ 0 and 20 more cycles as the
control. A JCOMP rise sets NCF 9 about 1 time in 280 (G7399), so expect 0-2 NCF 9 per boot in the `safety` read.

Lines:
- R1 (set-up): CVAL moves between cycles (the RTI runs); the first FRZ 1 cycle reads below 0xFFFF_FFFF.
- R2 (control): with FRZ 0, the two halted reads differ in every cycle (the RTI runs while halted).
- R3 (erratum): with FRZ 1, the two halted reads are equal in every cycle, CVAL goes down from cycle to cycle, and no
  step between cycles is negative or over 5x the median step (a value that jumps). A failure of R3 is the erratum.

Prediction: R1, R2 hold; R3 holds (not seen), as VERDICTS.toml has it "likely fixed" (5674F-only, a 'rare' item). 450
freezes is a small sample for a rare item, so a pass is a bound and nothing more.

RT1 run 1 (nexus-runs/rt1-run1) was a set-up miss: the stock PIT_MCR reads 0, and `e200 poke` to it machine-checked on
its read-back, a load at 0xC3FF_0004 (a hole past MCR), so the RTI never started and every CVAL read 0. R1 failed, so
nothing about the erratum. Run 2: the PIT writes are `nexus write --no-readback` and every PIT read is `nexus read`
(bus accesses, no core load), otherwise as above. The poke read-back is a Dory question of its own (below).

## TK1, pre-registered (ERR007545)

Dory samples TDO as TCK rises (firmware/src/jtag_pio.c, the input synchroniser bypassed at the fast dividers), so the
target gets half a period after TCK falls. Its top speeds are 18.75 MHz (asked 20000, 26.7 ns half period) and 37.5 MHz
(asked 40000, 13.3 ns): 37.5 MHz is between the old 10 ns spec and the erratum's 14 ns.

`tk1.sh`, each boot: `e200 reset`, a reference Nexus read of 0x0080_0000 (8 bytes) at 6 MHz, then at 6000, 20000 and
40000 kHz 50 times each: `e200 status` (IDCODE 0x1837_701D) and the same Nexus read, counted against the reference.

Prediction: 6 and 18.75 MHz 50/50 both. At 37.5 MHz, if the part needs 14 ns plus the DEVB's trace and Dory's pin
delays, some reads fail; if it meets 10 ns plus a little, they pass. I don't know the board's delay, so I'm not
predicting which: a failure at 37.5 MHz with 18.75 clean fits the erratum without proving it, and a clean 37.5 MHz
would mean the TDO valid time here is under 13.3 ns less the wiring, i.e. the erratum doesn't show at room temperature
on this part. Reads only, so a garbled TDO can't write anything.

### TK1 results

3/3 boots: 6 MHz and 18.75 MHz 50/50 IDCODE and 50/50 reads; 37.5 MHz 0/50 of each. Every 37.5 MHz command fails at the
first IR scan, "the JTAGC's IR captured 0b00011, not 0bxxx01", which looks like TDO taken a bit late. So TDO isn't
valid 13.3 ns after TCK falls here, which fits ERR007545's 14 ns. Not proof: the DEVB's traces and Dory's pin and
level-shifter delays are in the same 13.3 ns and I haven't measured them. Dory's ladder has nothing between 18.75 and
37.5 MHz, so this is as close as it gets. Nothing for Dory to change: its auto search already settles at or below
18.75 MHz here, and the default is 6 MHz.

### RT1 run 2 results

3/3 boots (nexus-runs/rt1). Stock PIT_MCR 0, RTI off (LDVAL, TCTRL 0); set MCR 0x1 (FRZ), LDVAL 0xFFFF_FFFF, TCTRL TEN.
- R1 holds: CVAL moves every cycle, from 0xFF96_9665 (b1) down; median step 6.92-6.97 M counts a cycle with FRZ 1.
- R2 holds: FRZ 0, the two halted reads differ in 20/20 cycles each boot (median step 27.7-28.5 M: it runs while halted).
- R3 holds: FRZ 1, the two halted reads equal in 150/150 cycles each boot, CVAL down every cycle, no step over 5x the
  median. 450 freezes (each a JCOMP rise and a debug halt, then a go with JCOMP dropped), no corruption.

ERR002996 not seen, as predicted; a bound on a 'rare' item, nothing more. NCF 9 set on each boot (170 JCOMP rises
each, G7399's 1 in 280 says 0-2), no reaction enabled; FCCU NORMAL.

## PK1, pre-registered (the poke question, G8060)

RT1 run 1's `e200 poke` to PIT_MCR machine-checked on a load at 0xC3FF_0004. The cause is Dory's: on a z7
`Once::write_words` writes aligned doubleword pairs with e_stmw (SRAM's ECC is per 64 bits), so a one-word write
reads the other word of its doubleword first and stores both. At PIT_MCR that's a load of the hole after it, and on
any peripheral it's a store to a register nobody asked to write. Fixed in Dory (G8060): from 0xC000_0000 up the z7
writes one e_stw a word, as the z0h path does; SRAM keeps the pairs. A fake test has a PIT with the same hole.

`pk1.sh`, 3 boots, each: `e200 reset`, halt, read stock PIT_MCR and RTI_LDVAL over Nexus. Control: the old build
(dory-n35, 546a704) pokes MCR 0x1. Then MCR back to 0 over Nexus, and the new build pokes MCR 0x1, RTI_LDVAL
0x1234_5678 and RTI_TCTRL 0 (as stock, so the RTI stays off), each read back over Nexus, then
`e200 status`. MCR and LDVAL back to 0, and a reset at the end.

Prediction: the old poke fails each boot as in RT1 run 1. The new pokes all exit 0 and Nexus reads MCR 0x1 and LDVAL
0x1234_5678, TCTRL 0. `status` shows the core halted, no reset.

## ST1, pre-registered (Q12)

Q12 taken as proposed: `e200 step` masks MSR EE and CE for each instruction, as `Once::resume` does since G7883, and
`--ints` lets interrupts in (the ARM `step`'s flag). The gdbserver's step and its step off a breakpoint mask too.
`step --both` doesn't (both cores go in one scan, and there's no per-core MSR fix-up there yet). The fake now loads the
image's MSR on a Go without exit, as the core does, and has a test that the step runs with EE/CE off and Dory's copy
keeps them.

`st1.sh`: SD5 again, 3 boots with a plain `e200 step` off the 0x0081_AE48 breakpoint, then 3 boots with `--ints`.
Prediction: plain, the step lands at the next instruction (0x0081_AE4A or AE4C, whichever its length gives) and MSR
reads 0x9000 after, SRR0 not 0x0081_AE48 (no interrupt taken). `--ints` (the control): as SD5, pc 0x0081_0040, MSR
0x1000, SRR0 0x0081_AE48.

### PK1 results

3/3 identical (nexus-runs/pk1). The old build's poke fails as in RT1 run 1 (the load at 0xC3FF_0004). The new build's
pokes write what they should, Nexus reads MCR 0x1, LDVAL 0x1234_5678, TCTRL 0, but every one still exits 1: "write
at 0xc3ff0000: e_stw didn't complete (OSR 0x309 [MCLK ERR DEBUG])". `status` after is halted, no reset. So the fix took
away the neighbour load and that fault, and found a second thing: a stuffed e_stw on the z7 lands the word and the OSR
says ERR anyway. Prediction half wrong: the writes are right, the exit codes aren't.

That may be the same thing as the 2026-12-04 SRAM note (a stuffed e_stw into unused SRAM 'took an exception', put down
to ECC then, which is why the z7 writes SRAM with e_stmw pairs). Dory's z7 stores that work all are e_stmw.

### ST1 results

3/3 each way (nexus-runs/st1, dory-n36). At the hit MSR 0x9000 every time. Plain `e200 step`: pc 0x0081_AE4A, MSR
0x9000 after, SRR0 left at its old value (0x0081_6E58, not the breakpoint): no interrupt taken, the instruction ran.
`--ints`: pc 0x0081_0040, MSR 0x1000, SRR0 0x0081_AE48, SRR1 0x9000, SD5 exactly, and the step command itself exits
with an error (the step was pre-empted by an exception), as it did before. As predicted. Q12 done, taken as proposed,
owner to confirm.

## PK2, pre-registered (after PK1, before it ran)

Dory now stores a z7 peripheral word with e_stmw r31,0(r30) (one register, so one word) in place of e_stw; the z0h
keeps e_stw. `pk2.sh`, 3 boots, each: reset, halt, `regs` (pc, MSR, SRR0, SRR1, ESR). Control: PK1's build (dory-n36)
pokes RTI_LDVAL 0x1111_1111, then Nexus read and `regs`. Then this build pokes LDVAL 0x2222_2222, MCR 0x1, TCTRL 0,
each with a Nexus read and `regs`. MCR and LDVAL back to 0 over Nexus, reset at the end.

Prediction: the control exits 1 with ERR as PK1 and the word lands. The e_stmw pokes exit 0 and the words land. If
the control's `regs` shows SRR0/SRR1/ESR changed from the halted values, that's the exception the e_stw took (a
machine check would show in MCSR, which `regs` doesn't read, so unchanged SPRs don't rule one out). If the e_stmw
pokes fail the same way, it's the store to the bridge in debug mode, not the instruction, and I'll say so.

### PK2 results

3/3 identical (nexus-runs/pk2). Against my prediction, the control passes too: PK1's e_stw build pokes LDVAL
0x1111_1111, exit 0, and the word lands. The e_stmw pokes all exit 0 and land. `regs` (pc, MSR 0x9000, SRR0, SRR1, ESR
0) is the same after every poke as at the halt.

So the e_stw was never the problem. The difference from PK1 is that PK1 ran the old build's faulting poke first on
each boot: once a debugger load has machine-checked, the stuffed stores after it (in later dory processes, with a
`halt` and Nexus writes between) report ERR and still land, until the next reset. That's G8061, open: I haven't read
MCSR or found what clears it short of a reset. The e_stmw change went back out (no reason to keep it); Dory's fix is
G8060 alone, peripheral words as single e_stw with no neighbour load, and with it PIT pokes work (PK2's control is that
build, 3/3).

## PK3, pre-registered (G8061, twelfth list item 1)

New in Dory for this: `e200 spr NAME` and `e200 set-spr NAME VALUE` (a stuffed mfspr/mtspr, the names `trace --spr`
knows plus mcsrr0, mcsrr1, mcar).

`pk3.sh`, 3 boots, each: reset, halt, read MCSR, MCSRR0, MCSRR1, MCAR, ESR, SRR0, SRR1. A clean poke of RTI_LDVAL
(control: exits 0, as PK2). Then the fault: dory-n35 (the G8060 bug) pokes PIT_MCR, so its read of 0xC3FF_0004
machine-checks; read the SPRs again. A poke of LDVAL with this build (G8061: exits 1 with ERR, the word lands). Then
`set-spr mcsr` with the value MCSR read (MCSR clears the bits written), the SPRs again, and one more LDVAL poke.

Prediction: MCSR 0 at the halt. After the fault MCSR has a bus-error bit for a load (the read error bit, plus MCP if
it's asynchronous), MCAR 0xC3FF_0004, MSR at the halt unchanged (the debugger's instruction took it, not the program).
The poke after the fault says ERR, as PK1. After MCSR is cleared, the next poke exits 0: a machine-check condition left
in MCSR is what pre-empts every later stuffed store. If the store still says ERR with MCSR 0, it's something else
(the OnCE, or a pending exception MCSR doesn't show), and I'll say so. If the `spr` reads themselves fail after the
fault, that's the same effect on a stuffed mfspr, which tells me loads/moves are hit too, not only stores. Reads and
writes of PIT only, the same as PK1/PK2.

### PK3 results

3/3 the same (nexus-runs/pk3), values as read:

| Step | MCSR | MCSRR0 | MCSRR1 | MCAR | poke |
| --- | --- | --- | --- | --- | --- |
| halted after reset | 0 | 0 | 0 | 0xFFE7_4000 (b1), 0xC3FF_0004 (b2, b3: kept from the boot before) | clean LDVAL: exit 0, lands |
| after the faulted load | 0x0008_A008 | 0x0081_AB42 or 0x0081_AB2E (the halted program's pc) | 0x0000_1000 | 0xC3FF_0004 | |
| after the next LDVAL poke | 0x0009_A008 (0x0001_0000 more) | | | | exit 1 ERR, lands |
| after `set-spr mcsr 0x0009_A008` | 0 | 0x0040_800C | 0 | 0xC3FF_0004 | exit 1 ERR, lands |

ESR 0, SRR0/SRR1 unchanged throughout.

So, what MCSR shows: the faulted debugger load is a real machine-check interrupt, not just a refused instruction.
MCSR is set, MCAR has the address, and MCSRR0/1 save the program's halted pc and the debugger image's MSR (0x1000, ME
only, EE masked as Dory's images are). The store after it sets one more MCSR bit, so every later stuffed store takes a
machine check of its own and still completes. MCAR outlasts a reset (b2 and b3 start with b1's 0xC3FF_0004).

Against my prediction, clearing MCSR doesn't end it: MCSR reads 0, and the next store still says ERR and still lands.
The stuffed mfspr/mtspr reads and writes all ran clean after the fault, so it's stores, not every debugger
instruction. MCSRR0 0x0040_800C after the clear is another machine check, taken during the `set-spr` sequence with
MCSR left at 0 by the time it was read, which I can't place yet. I don't have the e200z759n3 CRM's MCSR bit table on
disk (Q11's fetch problem again), so the bits stay raw here.

G8061 narrowed: not MCSR. Something below the core's exception state (a sticky bus error on the store path, the
peripheral bridge or the XBAR, my guess) stays set from the first fault until a reset. Next would be the same with an
SRAM store after the fault (is it the store path or only the bridge), and reading the PBRIDGE/XBAR error registers over
Nexus. Not run: this list's items 2 and 3 first.

## PK4, pre-registered (G8061, thirteenth list item 1)

PK3 left two questions: is it every store after the fault, or only stores through the bridge; and is anything on the
platform side holding an error. The RM's map has no error registers for the PBRIDGEs (their block is access control),
but it has XBIC (crossbar integrity checker) at 0xFFF0_8000, so its first 32 bytes are read over Nexus each time.

`pk4.sh`, 3 boots, each: reset, halt. Three rounds of: poke an SRAM pair at 0x4007_F000 (e_stmw, the z7's SRAM path),
poke RTI_LDVAL (e_stw, the bridge path), then MCSR and the XBIC words. Round 'clean' before the fault (control: both
exit 0); then dory-n35's faulting poke of PIT_MCR; round 'after'; then `go`, 2 s of the stock loop running, `halt`;
round 'ran'. LDVAL back to 0 over Nexus, reset at the end (and `status` after, to see the core out of `wait`: the
stock image never runs it).

Prediction: clean 0/0. After: PIT rc 1 (PK1/PK3). SRAM: I don't know; my guess is rc 1 as well, which would put it in
the core's store path, not the bridge. XBIC all 0 throughout (it checks integrity, not decode errors). Ran: unchanged
from 'after' (PK1 already crossed processes and halts; running the program for 2 s is the new part). If SRAM stays
clean, the state is on the bridge side, and that's the next place to look.

### PK4 results

3 boots (nexus-runs/pk4, dory-n39 with dory-n35 for the fault):

| Round | SRAM pair (e_stmw) | PIT word (e_stw) | MCSR |
| --- | --- | --- | --- |
| clean | 0/3 ERR | 0/3 ERR | 0 |
| after the fault | 1/3 ERR (b1) | 3/3 ERR | 0x0009_A008 |
| after `go`, 2 s running, `halt` | 0/3 ERR | 0/3 ERR | 0x0009_A008 |

Every store landed, ERR or not. The XBIC column came back null: the script took `.result.words` from a read I didn't
check, so that read either failed or answered in another shape. Nothing about XBIC from this run; the next run reads it
on its own with the whole JSON kept.

So G8061 is wrong about one thing: it's not 'until a reset'. Letting the program run clears it, on all 3 boots, with
MCSR still holding its bits (nothing cleared MCSR: the program never saw a machine check, because Dory's entry image
went back in on `go`). PK1 never ran the core between its pokes (only halts and Nexus writes), so it looked like a
reset was needed. The SRAM path is hit too, but not every time (1 of 3), against my guess of 'always'. My reading now:
the faulted access leaves a pending error in the core's load/store unit that the next debugger store or two trips over,
and that the core clears when it leaves debug mode and runs. Not proven: I haven't tried a single step (does one
instruction of the program's clear it?).

For Dory: a debugger store that comes back ERR after a debugger fault in the same halt isn't to be trusted as a failure
(the word lands). The simple advice for now is a `go` and `halt` after any faulted debugger access. G8061 stays open
until the single-step question is answered; it's not Dory's to fix unless a step clears it, in which case Dory could
step once after a faulted access by itself.

## PK5, pre-registered (G8061: does a step clear it)

`pk5.sh`, 3 boots: reset, halt, XBIC's 32 bytes over Nexus (JSON kept whole), dory-n35's fault, XBIC again, a PIT poke
('after', expect ERR), one `e200 step` (masked, Q12), a PIT poke, ten more steps, a PIT poke; LDVAL back to 0, reset at
the end.

Prediction: after: ERR 3/3 as PK1/PK3/PK4. If one step clears it as a 2 s run does, 'step1' is clean 3/3, and Dory can
do that itself after a faulted access. My guess is that it does (a step is a Go+Exit of one instruction, the same
leaving of debug mode a run starts with). XBIC: whatever it reads, the same before and after the fault (the fault is a
decode error at the bridge, not an integrity error).

### PK5 results

3/3 (nexus-runs/pk5). After the fault the PIT poke says ERR, as every run before; after ONE `e200 step` the next poke is
clean, and after ten more too. So a single step of the program clears it, as I guessed: whatever the faulted access
left pending goes when the core leaves debug mode for even one instruction. XBIC didn't help: the Nexus read of its
32 bytes fails at 0xFFF0_8010 (bus error, RWCS 0x1000_0022), so +0x10 is a hole, before and after the fault alike.

G8061 settled as behaviour: after a debugger access that machine-checks on the z7, the debugger's stores report ERR
and still land (PIT 3/3 boots, SRAM 1/3), until the core steps or runs; MCSR keeps its bits throughout and clearing it
changes nothing. Dory doesn't step the program on its own to clear it (that moves the program on), so its store error
on a z7 now says so: 'if a debugger access faulted since the core last ran, the word may have landed anyway (G8061:
read it back; a step or go clears this)' (dory 2c14ef1).

## NH1, pre-registered (fourteenth list item 3: a halted module seen from Nexus)

H's P266 halts every SIU_HLT1/HLT2 block from a program and reads it with a core load through a resuming
machine-check handler. The question here is whether a Nexus read (RWA/RWCS, the Nexus port as bus master) of a halted
block bus-errors the way the core's load machine-checks. `nh1.sh`, 3 boots, Core0 halted at the reset vector
(`e200 reset --halt`) throughout, five blocks G7395/P266 cover: PIT (HLT1 bit 18), DSPI_A (8), eMIOS_0 (21), eSCI_A
(0), CRC (HLT2 bit 14). For each: the block's first word over Nexus and by a core load (`e200 peek`, stuffed), HLT
set by a Nexus write (read-modify-write of SIU_HLTn), HLTACK polled over Nexus, the halted word over Nexus, by a core
load, and over Nexus again, HLT put back, HLTACK polled clear, the word both ways again. Then `status` and one
`e200 step` (G8061: the faulted core load leaves stores reporting ERR until a step). `e200 reset` at the end.

Prediction: every halt acked on the first poll or two. Pre and after: both reads give the same word, no error. Halted:
the core load fails as a machine check (Dory's 'didn't complete' on the stuffed load, OSR ERR), and the Nexus read
fails too, as a bus error in RWCS (the halt shuts the block's slave port, RM §19.7, so any master gets the error, not
only the core). Both Nexus reads of the halted block fail the same way, so the core load in between changes nothing on
the Nexus side. If the Nexus read instead returns a word (0, or the pre value), then a halted block can't be told
apart from a working one over Nexus, and the core load is the only check.

### NH1 results (2026-12-06, `nexus-runs/nh1`, Dory 5777w a8485bb)

As predicted, 15 of 15 (5 blocks x 3 boots), every command rc 0. Each halt acked on the first HLTACK read and cleared
on the first after; pre and after read the same word both ways (PIT MCR 0, DSPI_A MCR 1, eMIOS_0 0, eSCI_A
0x0004_0000, CRC 0). Halted, both reads fail and the Nexus one fails the same way twice, before and after the core's
load:

- Nexus: 'bus error (RWCS 0x1000_0006)', every time. Note that this isn't the 0x1000_0022 the XBIC hole gave in PK5,
  so RWCS's error bits tell a halted block apart from an unmapped address.
- Core load: the stuffed `e_lwz` pre-empted by an exception, OSR 0x309 [MCLK ERR DEBUG], i.e. the machine check H's
  handler saw (P266: MCSR 0x0008_A008).

So a Nexus read of a halted block bus-errors just as the core's load machine-checks; the Nexus side agrees with
H's P266 (G8006) for these five, and a debugger reading over Nexus finds a halted block the same way the program
would, with no machine check on the core. The core loads leave G8061's ERR on later stuffed stores, which is why the
run steps once at the end of each boot.
