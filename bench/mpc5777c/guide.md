# Examples for the README's MPC5777C guide

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

N's fifth list, item 3. `gd1.sh` runs each command once on the DEVB and keeps what it printed, so the README's
examples are real output from this board and this build. It's a capture, not a probe: no predictions. It runs the
stock image, then `dual-loop.bin` for the two-core commands, and ends on the stock image running. Read-only
throughout except `run-ram` into SRAM. The gdbserver, coverage, sick-core and lockstep-guard examples come from
their own runs (monitor.md GM1, gdb-flash.md F3, coverage.md C1r2, sick.md K1, lockstep-guard.md L1).
