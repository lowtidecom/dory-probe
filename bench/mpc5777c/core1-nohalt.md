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
