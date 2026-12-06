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
