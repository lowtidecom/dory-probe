# MPC5777C-DEVB: debug across resets, bench checks (pre-registered 2026-12-05)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of these ran. Same board, wiring and flags as `nexus-two-core.md` (`--khz 5000`). Run by
`nexus-reset.sh`, scored by `nexus-reset-score.py`. Nothing is loaded: the stock image in flash is the program, and its
idle loop is at 0x0081_AB2E (the PC FIFO's eight entries on every earlier run).

Why a breakpoint might survive: the e200z759n3 CRM's DBCR0 reset note says that with EDBCR0[EDM] 1 the debug
resources the hardware owns aren't touched by p_reset_b, and EDM itself isn't either. Every `dory e200` command sets
EDM when it attaches, and `reset --halt` pulls nRESET while attached, so EDM is 1 at that reset. Against it: run-ram's
code notes that after a reset DBCR0 read 0 (2026-12-04), though nothing was armed then. Between commands the JTAGC
taking the TAP back clears EDM, but `break` says IAC and DBCR0 are kept from command to command, and the two-core runs
leaned on that.

| # | Check | Prediction, and why | Control that must differ |
|---|---|---|---|
| R0 | `reset --halt`, `break 0x0081AB2E`, `breaks`, `go`, `wait --seconds 3` (no reset between) | halted at 0x0081_AB2E on IAC1: the stop works on this image at all | none (it's the baseline R1 needs) |
| R1 | `reset --halt`, `break 0x0081AB2E`, `breaks` (b1), `reset --halt`, `breaks` (b2), `go`, `wait --seconds 3`; 3 boots | b2 still lists IAC1 at 0x0081_AB2E and the wait ends halted there: kept, EDM 1 at the reset | after `clear`: `reset --halt`, `go`, `wait --seconds 3` times out (still running) |
| R2 | `reset --halt --entry`, 3 boots | stops at the word at 0x0080_0004 (read over Nexus first with `nexus read 0x00800000 8`, where the low byte of the upper half of the first word is 0x5A); then `go` and the FIFO is the idle loop again (the image ran normally from there) | plain `reset --halt`, 3 boots: pc 0xFFFF_FFFC, the reset vector |

The board goes back to its stock image after (`clear`, `reset`), the flash untouched.

## After run 1 (2026-12-05, before run 2)

Run 1 (`nexus-runs/reset-r1`): R0 and R1 never armed. Every `break` right after `reset --halt` failed with "IAC2
reads back 0x00000000": `set_break` wrote the IAC before DBCR0/EDBCR0, and with EDM clear the z7 drops an IAC write
(the same thing run-ram's stop hit on 2026-12-04). Fixed: EDM first, with a test that fails on the old order. The R1
controls passed, but with nothing armed they don't say anything. R2 stopped at 0x0080_0400 (the word at 0x0080_0004)
in all three boots and the FIFO was the idle loop after; it scored FAIL only because the scorer compared '0x0081ab2e'
with Python's hex() '0x81ab2e' (now compared as numbers). Run 2 is the same script with the fixed binary; the
predictions don't change.

Run 2 (`nexus-runs/reset-r2`, 10 pass 3 fail): R0 pass (halted at 0x0081_AB2E on IAC2). R1 FAIL in all three boots:
the breakpoint is gone after `reset --halt` and the core runs on, so my prediction was wrong. The R1 controls and R2
(with its control) pass.
