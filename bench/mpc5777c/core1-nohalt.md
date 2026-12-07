# MPC5777C-DEVB: does looking at Core1 without a halt set NCF 42? (pre-registered 2026-12-06)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of this ran. N's sixth list, item 2.

G7398 says a debug halt of Core1 in lockstep sets FCCU NCF 42 (NCF_S1 bit 10), whatever the order. What I don't
know is whether the reads that don't halt anything do it too, as the lockstep guard (`lockstep-guard.md`) only
guards halts. Two hints that they don't: T3 in `nexus-two-core.md` saw NCF 42 still clear after `status --both`
(Core1's OnCE status), and `top` on dual-loop (top.md) left it clear. Neither was set up to look at it.

`ch1.sh`, dory ~/dory-n27 (the commit adding this file), `--khz 6000`, 3 boots. Each boot: `e200 reset --halt`,
`run-ram dual-loop.bin --at 0x40010000 --swt-off` (Core1 counts X1 at 0x4001_0208, Core0 clears NCF 42 once Core1
is counting, then counts X0), 0.5 s. Then each access in turn, each followed by `e200 safety --json` (NCF_S over
Core0's Nexus, with OP10 first) and X1 read twice over Core0's Nexus (still moving = Core1 never stopped):

| # | Access to Core1 | Prediction | Control |
|---|---|---|---|
| N0 | nothing for 2 s | NCF 42 clear (dual-loop cleared it), X1 moving | this is the control for N1-N6 |
| N1 | `status --cpu 1` (OnCE status, OSR only) | clear | N0 |
| N2 | `nexus read 0x40010208 8 --cpu 1` (Core1's Nexus RWA) | clear, and the value moving between two reads | N0 |
| N3 | `pcfifo --cpu 1` (Core1's PC FIFO) | clear, all 0x4001_01AA | N0 |
| N4 | `profile --cpu 1 --samples 200` | clear, 100% 0x4001_01AA | N0 |
| N5 | `nexus watch 0x40010208 --write --seconds 1 --cpu 1` (Core1's DC1 watch) | clear, and a hit | N0 |
| N6 | `top --samples 50` (both FIFOs and eTPU A) | clear | N0 |
| N7 | `halt --cpu 1`, then `go --cpu 1` | SET (G7398), the positive control: if it stays clear, the reads above say nothing | N0-N6 |
| N8 | every command rc 0, except none expected; stock image back at the end, OSR 0x201 | - | - |

If N1-N6 are all clear in 3/3 and N7 sets, the non-halting Core1 reads are what `--cpu 1` already uses, so the
change is a sentence in the lockstep guard's notes saying they're safe. If one of them sets NCF 42, the guard
gets that command too.

Board goes back with `e200 reset` to the stock image; no flash touched.

## Run results (2026-12-06, ~/dory-n27, runs/ch1 on bench-d9)

32 commands, 3 boots, every one rc 0, and every boot gave the same answers. NCF_S1 is 0x0000_0800 (NCF 43 only,
ERROR_IN, always set on this board) after the start, N0 and N1-N6; 0x0000_0C00 (NCF 42 too) after N7. X1 moved
between the two Core0 reads after every step, so Core1 never stopped for N1-N6.

| # | Result |
|---|---|
| N0 | clear 3/3 |
| N1 | clear 3/3, OSR 0x201 |
| N2 | clear 3/3, X1 read through Core1's RWA (0x0026_2705 etc.). I only read it once per boot, so "moving between two reads" wasn't tested by N2 itself; the Core0 reads around it moved |
| N3 | clear 3/3, all eight 0x4001_01AA |
| N4 | clear 3/3, 200 of 200 at 0x4001_01AA, never halted |
| N5 | clear 3/3, a hit on the first poll of DC1 |
| N6 | clear 3/3 |
| N7 | SET 3/3 (the control works), with the guard's warning each time; pc 0x4001_01AA |
| N8 | holds: rc 0 throughout, stock image and OSR 0x201 at the end |

So: on this board, only halting Core1 sets NCF 42. Its OnCE status, Nexus RWA reads, PC FIFO, profile, DC1 watch
and `top` don't. Those are already what `--cpu 1` does for reads on a running z7 (`peek`/`read` go over Nexus when
the core runs, `profile` uses the PC FIFO unless `--halt`), so nothing in the code changes. The lockstep guard's
notes now say these are safe.

## N9/N10, pre-registered: gdb on Core1 without a halt

Seventh list item 3: `e200 gdbserver --cpu 1` is now read-only by default (memory over Core1's Nexus, the pc from
the PC FIFO, every other register unavailable, every halt refused), and `--allow-ncf42` gives the old halting
session. `gr1.sh` on dual-loop.bin, 3 boots:

- N9: `gdbserver --cpu 1` with gdb-multiarch running `gr1.gdb`: info threads, pc, r6, X1 read twice 0.5 s apart,
  then continue, stepi, a memory write and a register write (each inside a Python try, so one refusal doesn't end
  the script), `monitor status`, detach. Then `safety` and X1.
- N10 (control): `gdbserver --cpu 1 --allow-ncf42` with `gr1c.gdb` (connect, which halts both cores, read thread 2,
  detach). Then `safety` and X1.

Prediction: N9 leaves NCF 42 clear 3/3 and X1 counting. gdb shows the pc inside dual-loop (0x4001_0xxx), r6
`<unavailable>`, the two X1 reads differ, all four commands are refused with 'read-only', and `monitor status`
shows an OSR without DEBUG. N10 sets NCF 42 3/3 (N7 did the same with a plain halt) and X1 counts again after the
detach. If N10 doesn't set it, the check can't see it, and N9 says nothing.

N9/N10 results (~/dory-n30 e5297a6, nexus-runs/gr1, 3 boots, the same each time, all rc 0, stock at the end, OSR 0x201):

| # | Result |
|---|---|
| start | NCF_S1 0x800 (43 only), X1 counting |
| N9 | NCF_S1 0x800, NCF 42 clear, X1 counting. gdb: thread 'Core1, read-only', pc 0x4001_01AA (Core1's loop), r6 `<unavailable>`, X1 0x000B_F7CF --> 0x000F_D123 across the 0.5 s. `monitor status` OSR 0x201 [MCLK], the PC FIFO all 0x4001_01AA |
| N10 | NCF_S1 0xC00, NCF 42 set by the halting session, X1 counting again after the detach |

So the read-only session never stopped Core1, and the control shows `safety` would have seen it if it had. One part
of the prediction was wrong in how gdb shows it, not in what the server did. The server refused all four, but for
continue and stepi gdb takes the E reply as a warning ("Remote failure reply: E.read-only: ...", then "Program
stopped.") rather than an error, so my Python try printed 'NOT REFUSED'. For the memory write gdb drops the server's
text and says only "Cannot access memory at address 0x40010300". The register write shows the read-only reply in
full. Nothing ran or stopped either way: the OSR and NCF 42 say so.

## N11/N12, pre-registered: one gdb session, Core0 full and Core1 read-only

Ninth list item 2. `e200 gdbserver` on an MPC5777C with Core1 running now serves Core0 as thread 1 (halted at
connect, full control) and Core1 as thread 2, read-only as `--cpu 1`: never halted, stepped or written, the pc from
the PC FIFO, memory over Core1's Nexus, and breakpoints (IACs) on Core0 alone. `--allow-ncf42` gives the old session
that halts both. `gr2.sh` on dual-loop.bin, 3 boots:

- N11: `gdbserver` with gdb-multiarch running `gr2.gdb`: info threads; thread 1's pc, r3 and X0 read twice 0.5 s
  apart; thread 2's pc, r3 and X1 read twice; on thread 2 a stepi, a memory write and a register write (Python try
  each); on thread 1 a stepi, a memory write (0x5A5A_1234 at 0x4001_0300) read back, a breakpoint at 0x4001_0060
  (Core0's store in loop0) and continue; `monitor status`; detach. Then `safety`, X0 and X1.
- N12 (control): `gdbserver --allow-ncf42` with `gr1c.gdb` (connect halts both, read thread 2, detach). Then the
  same reads.

Prediction for N11, all 3 boots: two threads, thread 2 named 'Core1, read-only'. Thread 1's pc in loop0
(0x4001_005C-0064) and r3 a number; X0 the same in both reads (Core0 halted). Thread 2's pc 0x4001_01AA (as N9), r3
`<unavailable>`, the two X1 reads differ. On thread 2 the register write is refused with 'read-only'; the stepi shows
gdb's 'Remote failure reply' warning (as N9 found) and the memory write 'Cannot access memory'. On thread 1 the
stepi moves the pc within loop0, the write reads back 0x5A5A_1234, and the continue stops at 'Breakpoint 1' with pc
0x4001_0060 on thread 1. `monitor status` shows core 0 halted and core 1 'read-only' with an OSR without DEBUG.
After the detach: NCF 42 clear, X0 and X1 both counting. N12 sets NCF 42 3/3 (as N10). If N12 doesn't set it,
`safety` can't see a Core1 halt here and N11 says nothing about NCF 42.

N11/N12 results (~/dory-n31 83e5c2a, nexus-runs/gr2, 3 boots, every command rc 0, stock at the end with OSR 0x201):

| # | Boot 1 | Boot 2 | Boot 3 |
|---|---|---|---|
| start | NCF 42 clear, X0 and X1 counting | same | same |
| N11 threads | 'Core0' and 'Core1, read-only' | same | same |
| N11 thread 1 pc, r3, X0 twice | 0x4001_005C, 0xF37AD, 0xF37AD both | 0x4001_0060, 0xF6772, 0xF6771 both | 0x4001_005C, 0xE4DCC, 0xE4DCC both |
| N11 thread 2 pc, r3, X1 twice | 0x4001_01AA, unavailable, 0x13E9D4 --> 0x17BB0B | 0x4001_01AA, unavailable, 0x141A5C --> 0x17EFEC | 0x4001_01AA, unavailable, 0x130832 --> 0x16DD0D |
| N11 thread 2 stepi / memory write / register write | 'Remote failure reply' warning / 'Cannot access memory' / the read-only reply | same | same |
| N11 thread 1 stepi, write, breakpoint | 005C --> 0060, 0x5A5A_1234 read back, Breakpoint 1 at 0060 (r3 0xF37AF) | 0060 --> 0064, read back, Breakpoint 1 (r3 0xF6773) | 005C --> 0060, read back, Breakpoint 1 (r3 0xE4DCE) |
| N11 monitor status | core 0 OSR 0x209 [MCLK DEBUG] pc 0x4001_0060, core 1 OSR 0x201 [MCLK] read-only | same | same |
| after N11 | NCF 42 clear, X0 and X1 counting | same | same |
| after N12 (control) | NCF 42 set (NCF_S1 0xC00), both counting | same | same |

All of it as predicted. Core0 did everything a normal session does (its count stood still while halted, a stepi
moved it one instruction, the breakpoint stopped it in loop0 after one more pass), while Core1 counted the whole
time, never showed DEBUG, and NCF 42 stayed clear 3/3. The control set NCF 42 3/3, so `safety` would have seen a
Core1 halt. The thread 2 stepi shows up as gdb's warning and 'Thread 2 stopped', as N9 found, so my Python try
printed 'NOT REFUSED' for it again. Nothing stepped: Core1's pc and OSR are unchanged after it.

## CD1, pre-registered: Core1 read-only on a Dulse two-core image (eighteenth list, 2026-12-07)

The coordinator: sample Core1's PC and state read-only over its Nexus on a dual-core Dulse image while both cores
run, check NCF 42 stays clear, and never halt Core1. So unlike the run above, there's no N7: nothing here halts
Core1, and the control is the NCF 42 that a reset leaves set until a clear (H's P41-P43: set after every reset
while Core1 is in reset; once Core1 runs, a clear sticks).

The image: dulse dev's examples/devb_dual with its loop count raised from 200,000 to 200,000,000 so both cores are
still counting minutes later (`devb_dual_long.bin` here, built by dulsec from ~/wt/m77-core 66ac54e7, 0 errors 0
warnings, sha256 9fd03fa5...). Each core adds 1 to COUNT inside `critical` (SEMA4 gate 0) and counts its own
passes, STEPS0 at 0x4004_0004 and STEPS1 at 0x4004_0008. Core1's code is 0x4000_0440-0x4000_0FFF, Core0's `main`
0x4000_0304-0x4000_043F. No image code touches the FCCU; Dory's new `safety --clear-ncf 42` does the clear (the
NCFK key, then 1 to NCF_S1 bit 10, the same writes ecc-inject uses).

`cd1.sh`, 3 boots, each: `reset --halt`, `run-ram --swt-off`, then `safety` and the four words twice 0.2 s apart
over Core0's Nexus after each step:

| # | Step | Prediction |
|---|---|---|
| start | 0.5 s after run-ram | NCF 42 SET (left from the reset); COUNT, STEPS0 and STEPS1 all moving; DONE 0 |
| clear | `safety --clear-ncf 42` | 'cleared' |
| C0 | 2 s, nothing | NCF 42 clear, both STEPS moving |
| C1 | `status --cpu 1` | clear; OSR without DEBUG |
| C2 | `nexus read 0x40040000 16 --cpu 1` (Core1's own Nexus) | clear; the same four words as Core0 sees, give or take the counting |
| C3 | `pcfifo --cpu 1` | clear; every target in 0x4000_0440-0x4000_0FFF |
| C4 | `profile --cpu 1 --samples 500` | clear; 500 of 500 in Core1's code, never halted |
| C5 | `top --samples 200` | clear; Core0 in `main`, Core1 in `core1` |
| C6 | `status --both` | clear |
| end | `reset`, `status` | stock back, OSR 0x201; every command rc 0 |

If NCF 42 sets anywhere from C1 to C6 with Core1 never halted, that's new (it didn't on dual-loop) and the guard
needs that command too. If the clear doesn't stick at C0, the image keeps Core1 from running as I think it does.

### CD1 results (2026-12-07, `nexus-runs/cd1`, dory f8c1a11 in ~/dory-n46)

As predicted, 3 boots of 3, every command rc 0 (33 of 33). Core1 was never halted.

| # | Boot 1 | Boot 2 | Boot 3 |
|---|---|---|---|
| start | NCF_S1 0xC00: 42 SET (and 43, always) | same | same |
| clear | 'NCF 42: cleared' | same | same |
| C0-C6 | NCF_S1 0x800, 42 clear after every step | same | same |
| COUNT, STEPS0, STEPS1 | moving between every pair of reads 0.2 s apart; DONE 0 throughout | same | same |

- C1 `status --cpu 1`: OSR 0x201, no DEBUG.
- C2 Core1's own Nexus read the four words in step with Core0's (COUNT 0x0008_9E7F, STEPS0 0x0004_4F5C, STEPS1
  0x0004_4F68 on boot 1, between the Core0 reads around it).
- C3/C4 Core1's PC FIFO: all branch targets 0x4000_0460, 0x4000_0484, 0x4000_0496, inside `core1`
  (0x4000_0440-0x4000_0FFF); `profile --cpu 1` 500 of 500 there, in 2.25 s, never halted.
- C5 `top`: Core0 at 0x4000_0324-0x4000_035A, inside `main`, Core1 as C4; engine A idle (this image doesn't use
  the eTPU).
- The two cores' counts stay within a few dozen of each other (STEPS1 a little ahead), and COUNT is their sum, so
  the SEMA4 gate keeps working while Core1 is looked at.
- After `reset`: OSR 0x201, stock image.

So this repeats the dual-loop result on a Dulse-built two-core image: nothing that reads Core1 without halting it
sets NCF 42, and a clear done by Dory (`safety --clear-ncf 42`) holds while Core1 runs.
