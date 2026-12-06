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

Stock: `e200 reset`, 1 s, 20 s of `coverage` twice (text, then JSON).

| # | Prediction | Control |
|---|---|---|
| C1e | ran: the idle loop's function (0x0081_AB2E), IVOR4 (0x0081_1AB0, the external interrupt entry `top` saw) and whatever it dispatches; Core1 in reset throughout | top.md T1 |
| C1f | ran but unreachable: at least one function. The walk roots no INTC handler ("INTC: no vector given a priority (PSRn), so no INTC handler rooted"), so anything the INTC dispatches through IVOR4's software-vector call (the 0x0081_A914 and 0x0081_0040 targets `top` saw are my guesses) the walk can't reach | C1c (an image whose walk has no such gap) |
| C1g | reachable but never seen: most of the 75 the walk reaches, as most are start-up or error paths | none |
| C1h | every command rc 0; OSR 0x201 at each boot's end | none |
