# Execution coverage: the PC FIFO against dulse's walk (MPC5777C-DEVB)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

N's fourth list, item 4. `dory e200 coverage --elf IMAGE.elf --walk WALK.json [--trace TRACE.json] --seconds S`
reads both cores' PC FIFOs over and over for S seconds (all eight change-of-flow targets each read, nothing
halted), puts each target in the ELF's function that holds it, and sets that against `dulsec check IMAGE.elf --board
.. --json` of the same image. Out come two lists: functions the walk reaches that never showed up, and functions
(or bare addresses) that ran where the walk says nothing can get. The second is the one to look at.

Some limits, so nobody reads more into it than is there:
- It's function-level. dulse's coverage record names functions reached and not reached (and access sites); it
  doesn't list instructions, so I can't do better than a function against the walk without changing dulsec.
- The PC FIFO holds change-of-flow targets: calls, taken branches, exception entries. A function run once at start
  (before the first read) won't show from sampling. `--trace` adds `e200 trace`'s stepped start-up PCs for that.
- The walk here is `dulsec check --board cw308t-mpc5777c` (C's build, /c/dwt/target-m77core, m77-core 743e3ee3):
  the MPC5777C-DEVB board file is reference-only (no [toolchain]) and `check IMAGE.elf` refuses it. Same chip, so
  for what's reachable it should be the same; the clock and board pins differ, which this doesn't use.
- The walk names functions the ELF doesn't (IVORn_XXXXXXXX stubs, core1_XXXXXXXX): those are taken from its JSON and
  given the address in the name.

## Run C1, pre-registered before it ran

`cov1.sh`, dory 11e168c (~/dory-n21), 3 boots. Images from C: devb_dual (forN/devb_dual: .elf sha256 4ec13a48...,
.bin 53fe0025...) and the stock image as C wrapped it (m77-core-scratch/devb/devb-stock2.elf, 8373ddde...). Walks
in the scratch copy, committed beside this file as cov/.

devb_dual: `e200 trace` 2000 steps from the entry (Core0's start-up), then `reset --halt`, `run-ram`, and 20 s of
`coverage` with the trace, then 5 s more for the JSON, and COUNT/STEPS0/STEPS1/DONE at 0x4004_0000.

| # | Prediction | Control |
|---|---|---|
| C1a | ran: main (Core0) and core1 (Core1), both with thousands of reads; __reset stepped | none |
| C1b | reachable but never seen: __exception, __dulse_ivpr and the IVORn stubs (nothing takes an exception), and core1_40001140 (Core1's start runs once, between the trace and the first read; the trace steps Core0 only) | none |
| C1c | ran but unreachable: nothing. __fault is the walk's one unreached function and should never run | the walk's own list |
| C1d | the end: COUNT 400000 (0x61A80), STEPS0 = STEPS1 = 200000, DONE 3 | C's devb_dual runs |

### C1, devb_dual half: results

`PART=dd`, ~/dory-n22 (2c491f6), 3 boots, output on the bench in nexus-runs/c1.

- C1a: half of it. main ran on Core0 only and core1 on Core1 only, 2353-2429 reads each a boot (921-949 FIFO reads
  a core in the 5 s JSON run). __reset wasn't stepped, as the trace failed in every boot (below).
- C1b: holds, plus __reset and __exception (23 functions: the two, __dulse_ivpr, the 19 IVORn stubs and
  core1_40001140). With no trace, __reset is just start-up the sampling never sees.
- C1c: holds, nothing ran that the walk can't reach, and no target outside the ELF's functions.
- C1d: holds, COUNT 0x61A80, STEPS0 = STEPS1 = 0x30D40, DONE 3, all three boots.
- Not predicted: `e200 trace` failed every boot with "write at 0x40000000: e_stmw didn't complete (OSR 0x309 [MCLK
  ERR DEBUG])", so the 20 s `coverage --trace` step had no trace file (rc 2). The trace resets, halts and writes the
  image without the BAM's MMU map that `run-ram` sets, and the z7 comes out of reset with only the boot page
  mapped, so SRAM isn't there. (It was only ever run on the z4 parts, which don't need it.) Fixed in e200_trace.rs:
  on the z7 it maps the same as run-ram before the write. Golden e200z7-trace added.

The targets per boot are the same four on each core: Core0 0x4000_0320/0344/0356/0438, Core1 0x4000_0458/047C/048E
/0570. COUNT had already reached its end before the first read, so this is the program's last loop, not the count.

### C1r2, the devb_dual half again with the trace fixed (pre-registered)

`PART=dd`, dory with the trace fix (~/dory-n23), same images and script, output nexus-runs/c1r2.

| # | Prediction | Control |
|---|---|---|
| C1r2a | the trace rc 0 every boot, and the 20 s `coverage --trace` rc 0 | C1's failure |
| C1r2b | __reset in ran, stepped (and probably the start of main, as 2000 steps reach it); the rest as C1a-C1d | C1 |

### C1r2: results

~/dory-n23 (c3144e4), 3 boots, output nexus-runs/c1r2.

- C1r2a: holds. The trace rc 0 every boot (2000 steps, 12.7-12.8 ms a step), the 20 s `coverage --trace` rc 0.
- C1r2b: holds for __reset, which is now in ran, stepped, and drops off the never-seen list (22 left: __exception,
  __dulse_ivpr, the 19 IVORn stubs, core1_40001140). The start of main isn't stepped: all 2000 steps stay in
  __reset (the last at 0x4000_006C, 29 distinct start-up PCs), so its loop is longer than that. C1c and C1d the same
  as C1, ran-but-unreachable empty, DONE 3.

So on an image with no interrupts and a walk with nothing missing, the second list comes out empty, which is the
control the stock run needs.

### Stock half: parked

Not run. dulsec's walk of devb-stock2.elf didn't finish: 2h13m on the m77-core build of the time (stopped 06:55),
and over 20 min on C's 06:29 build (9a467c67). C is profiling it (it re-walks after the step budget and walks the
INTC setup about 2,569 times). C1e-C1h stay as pre-registered and run on C's fixed build when there is one.

C then said it isn't a regression: their Dec 4 check4.txt ran with DULSE_WALK_BUDGET=20000 set by hand, and the
default budget is 4M steps, which this image's reset walk uses up (about 2590 s) and then walks again in rounds.
With DULSE_WALK_BUDGET=300000 the check takes about 7.5 min. So:

### C1s, the stock half on a budget-ended walk (pre-registered)

The walk: `DULSE_WALK_BUDGET=300000 dulsec check devb-stock2.elf --board cw308t-mpc5777c --json` on C's 9a467c67
build, committed as cov/stock2-walk.json. Then `PART=stock cov1.sh` as C1 says (dory ~/dory-n25), output
nexus-runs/c1s. Predictions C1e-C1h as above, read with one change: the reset walk ended on its budget, so a
function in ran-but-unreachable may be there because the walk stopped, not because nothing can call it. I'll
sort the C1f list by that by hand (a function the budget cut off is named in the walk's coverage line, or sits
past where it stopped) and say which ones are which.

Stock: `e200 reset`, 1 s, 20 s of `coverage` twice (text, then JSON).

| # | Prediction | Control |
|---|---|---|
| C1e | ran: the idle loop's function (0x0081_AB2E), IVOR4 (0x0081_1AB0, the external interrupt entry `top` saw) and whatever it dispatches; Core1 in reset throughout | top.md T1 |
| C1f | ran but unreachable: at least one function. The walk roots no INTC handler ("INTC: no vector given a priority (PSRn), so no INTC handler rooted"), so anything the INTC dispatches through IVOR4's software-vector call (the 0x0081_A914 and 0x0081_0040 targets `top` saw are my guesses) the walk can't reach | C1c (an image whose walk has no such gap) |
| C1g | reachable but never seen: most of the 75 the walk reaches, as most are start-up or error paths | none |
| C1h | every command rc 0; OSR 0x201 at each boot's end | none |

### C1s results

~/dory-n25, 3 boots, output on the bench in nexus-runs/c1s. Every command rc 0.

| Boot | Core0 reads | ran | reachable, never seen | ran but the walk says unreachable |
|---|---|---|---|---|
| 1 (text) | 3769 | 12 | 109 | 6 |
| 1 (JSON) | 3823 | 8 | 110 | 3 |
| 2 (JSON) | 3739 | 11 | 108 | 4 |
| 3 (JSON) | 3771 | 7 | 110 | 2 |

Core1 sat in reset every time (0 reads). Nothing was ever outside a function.

- C1e holds: `_start`, IVOR4 (0x0081_1AB0) and f_0081aa2c (holds the idle loop at 0x0081_AB2E, ~3800 of the
  reads) ran in every sample, Core1 in reset throughout.
- C1f holds as written (at least one), but not for the reason I gave. All six ran-but-unreachable functions
  (f_008132ec, f_00813574, f_00819958, f_00819a38, f_0081a8c8, f_0081aa2c) have direct `e_bl` callers in
  the ELF (powerpc-linux-gnu-objdump -M vle). Four of the callers the walk did reach (f_008135b8, f_00813736,
  f_008141f4, f_0081abcc), so the 300k budget ran out before it followed the call; the other callers are
  themselves past the budget. So all six are the budget, none is the INTC gap I'd guessed, and nothing ran
  through IVOR4's software-vector call that the walk can't see. A full-budget walk is the proper control (and
  takes hours here).
- C1g holds: 108-110 of the 118 reached never showed up in 20 s, mostly IVORs, start-up and error paths.
- C1h holds: rc 0 throughout, OSR 0x201 at each boot's end.

### C1s against the full-budget walk (2026-12-06, ninth list item 4)

The full walk: the same devb-stock2.elf, m77-core 68d755d6's dulsec, default budget, 4 h 18 min, 4.8 GB, rc 1
(findings), cov/stock2-walk-full.json. It ended on its budget too (`walk_ended_by: budget`, 4,000,337 steps of
4,000,000). Against the 300k walk it reaches 121 functions, not 118 (f_0081482c, f_008153b4 and f_008153ec added),
and 347 access sites, the same 347.

All six functions C1s saw run but the walk calls unreachable are still unreached, f_0081aa2c (the idle loop, ~3800
of every 20 s of reads) among them. So I was wrong in C1s to put all six down to the 300k budget: thirteen times the
budget changes nothing for them. The boot-writes stores say the same: the 55 store sites the board runs that the
300k walk marks unreached are unreached in the full walk too (73 of 89 store pcs ran, the same 55).

Why, as far as I can see from the code (I haven't stepped the walker): the reached callers decide on SIU_SYSDIV
(0xC3F9_09A0), which the boot sets to 0x0400_3110 (BW1). f_008135b8 switches through a jump table at 0x0082_0E28 on
SYSDIV bits 13:12, which are 3 on the board, and case 3 (0x0081_3616) is the `e_bl f_008132ec` at 0x0081_361C.
f_00813736 tests SYSDIV bit 24 before its own call to f_008132ec. f_00813574's three callers are further cases of
f_008135b8 (by clock id). The idle loop's chain (f_0081aa2c <-- f_00819784/f_00819a38 <-- f_0081a87c <-- 0x0081_AF60)
is unreached all the way up, so I can't say where it starts. That's G7882, sent to C. I'm not calling it a SYSDIV bug
until C has looked: the walk may simply spend its 4M steps elsewhere first (C saw it walk the INTC set-up ~2569
times).
