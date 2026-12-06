# MPC5777C-DEVB: Dory's lockstep guard for Core1 halts (G7398), pre-registered 2026-12-06

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of this ran. N, third list, item 1.

G7398 (session H's P44, my T3 in `nexus-two-core.md`): a debug halt of Core1 in lockstep sets NCF 42, whatever the
halt order, and P46 showed that with NCF 42 enabled the FCCU goes to ALARM. So Dory now checks before any command
that would halt a running Core1: `halt --cpu 1`, `step --cpu 1`, anything else that halts Core1 for its work,
`break`/`watch --cpu 1` (a hit halts it), `halt|step --both`, and `gdbserver` (it halts both cores at the start).
It reads SIU_LOCKSTEP (0xC3F9_09D4) and the FCCU's NCF 42 words (NCFS_CFG2 +0x54, NCF_E1 +0x98, NCF_TOE1 +0xA8,
IRQ_ALARM_EN1 +0x100, NMI_EN1 +0x110) over Core0's Nexus, so nothing is halted for the check. Lockstep on and NCF 42
enabled in NCF_E1: refused (`refused_by_policy`, exit 1) unless `--force`, with the reaction spelled out. Lockstep on
and NCF 42 not enabled: a warning, once a bench (so once a process from the shell, once a `dory serve` session).
Core1 already halted: no check, since no new halt.

Two set-ups, 3 boots each, run by `lg1.sh`, every command with `--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000`:

- A, the stock FCCU: `dual-loop.bin` (from `nexus-two-core.md`: Core1 started, counting X1 at 0x4001_0208, NCF 42
  cleared by Core0, which keeps running too). The FCCU at its reset configuration.
- B, an armed IRQ-only reaction: session H's P46 image (`lg-p46.vle.bin`, built from dulse-bench
  results/mpc5777c-errata-2026-12/probe/p46_ncf42_alarm.s unchanged, done at 0x4007_E388). Core1 counts at
  0x4007_FC00; Core0 clears NCF 42, then sets NCF_TO 4000 and NCF_E1, NCF_TOE1, IRQ_ALARM_EN1 each 0x400 through the
  CONFIG round trip, and halts at `done`. That is the same NCF 42 configuration as C's S6 (RESULTS.md S3/S6: the
  three words 0x400, NCF_TO 0xFA0, no NMI, no reset reaction), in a RAM image I can start from the vector.

FCCU state is read the way H and C read it: OP10 (CTRL 0xA) then NCF_S0/S1; OP3 (CTRL 3) then STAT; IRQ_STAT
(+0xE0) bit 1 as the ALARM witness, since C's S6r3 found STAT blind without OP3.

| # | Check | Prediction | Control that must differ |
|---|---|---|---|
| L1-A | A: `halt --cpu 1`, then OP10/NCF_S1; `go --cpu 1`; `halt --both`; `go --both`; `halt --cpu 1` twice; `go --cpu 1` | each halt that finds Core1 running exits 0, its result's `ncf42` has lockstep true, enabled false, words SIU_LOCKSTEP 0x1 and the five FCCU words 0, and `warnings` holds the G7398 line. NCF_S1 bit 10 set after the first halt (it only latches). The second `halt --cpu 1` (Core1 already halted) has no `ncf42` field and no warning | B |
| L1-B | B: block slots 6-12 as P46 (guard 1, NCF_E1/TOE1/IRQ_ALARM_EN1 0x400, NCF_TO 4000); then `halt --cpu 1`, `halt --both`, `step --cpu 1`, `break 0x4007e000 --cpu 1`, `gdbserver --port 0` | all five refused: exit 1, error kind `refused_by_policy`, message naming G7398 and "ALARM, then FAULT after NCF_TO, the alarm interrupt", hint `--force`; gdbserver never prints its listening line. The count at 0x4007_FC00 still moving after them; NCF_S1 bit 10 clear; OP3 STAT & 7 = 0; IRQ_STAT bit 1 clear | A (same commands not refused) |
| L1-F | B, then `halt --cpu 1 --force` | exit 0, a `--force` warning with the same reaction text; NCF_S1 bit 10 set; IRQ_STAT bit 1 set (ALARM), as P46 | the refused commands just before it (bit 10 clear, IRQ_STAT 0) |

If B's slots show the arming didn't take (slot 6 not 1), that boot's B rows don't count and I say so.

`go --cpu 1` after the forced halt, then `e200 reset` at the end of each B boot (the RESET pin resets the FCCU, H's
README) and at the end of the run: the board left on its stock image, flash untouched. No FCCU configuration write
from Dory itself: only the OP3/OP10 reads, as H and C did. No reset reaction is armed anywhere, so the ALARM in
L1-F can only interrupt (EE is off on both cores in P46: not even that).

## Run 1 (2026-12-06, `nexus-runs/lg-r1`, 3 boots): the guard works, but something before the forced halt set NCF 42

| # | Result |
|---|---|
| L1-A | PASS. Every halt that found Core1 running exited 0 with `ncf42` lockstep true, enabled false, words 0x1 then five 0s, and the G7398 warning; NCF_S1 0x800 before (NCF 43 only), 0xC00 after the first halt; the already-halted `halt --cpu 1` had no `ncf42` and no warning. X1 moved (0x5_3786 --> 0xD_C4BD on boot 1). |
| L1-B | Half. All five commands refused on all 3 boots, exit 1, `refused_by_policy`, the reaction text as predicted, and gdbserver never listened; the slots show P46 armed (guard 1, the three words 0x400, NCF_TO 0xFA0, NCF_S1 0x800 after OP2); Core1 still counting after them. BUT NCF_S1 read 0xC00 (NCF 42 set) and IRQ_STAT 0x2 (ALARM) straight after them, on all 3 boots, where I predicted clear and 0. |
| L1-F | Can't be scored: the FCCU was already in ALARM before the forced halt (and stayed there, NCF_S1 0xC00, IRQ_STAT 2 after it). The `--force` warning itself was as predicted. |

H's P46 run (dulse-bench results/mpc5777c-errata-2026-12/probe/runs/p46-vle-vector-2026-12-05T204932-0400.json,
dory 819cd22) read IRQ_STAT 0 before its halt on all three boots, after the same block and counter peeks I did. So
one of the commands between my counter peek and the FCCU read set NCF 42 without halting Core1: a refused `halt
--cpu 1`, `halt --both`, `step --cpu 1`, `break --cpu 1` or `gdbserver`, or the `clear --cpu 1` I put after them.
That is the thing the guard is for, so it has to be found before the guard means anything.

## Run 2, pre-registered before it ran: which command sets NCF 42

`lg2.sh`, P46 set up as in run 1, one candidate a boot, 3 boots each. Each boot: the block peek, then the FCCU read
H's way (`poke 0xc3f80000 0xa`, `peek 0xc3f80080 2`, `peek 0xc3f800e0`), the candidate, the FCCU read again, the
counter twice (Core1 still running?), `reset`.

| Candidate | What it does on the wire |
|---|---|
| s: `status --cpu 1` | attach Core1's OnCE, OSR, release (T3 found this leaves NCF 42 clear, stock FCCU) |
| n: `nexus read` of the six guard words, through Core0 | Core0 (halted at `done`) Nexus RWA reads only |
| h: `halt --cpu 1` (refused) | attach Core1, then the detour: Core1's OnCE let go, Core0's attached, the six Nexus reads, Core0 parked and let go, Core1's selected again, then the refusal |
| b: `halt --both` (refused) | Core1's OSR, then Core0's Nexus reads, no detour |
| c: `clear --cpu 1` | attach Core1, DBCR0/IAC writes on a running core |

Prediction: s, n and b leave NCF 42 clear (bit 10 of NCF_S1 0, IRQ_STAT 0), since none of them touches Core1 beyond
an attach. My guess for the one that sets it is c (a debug-register write on a running lockstep core) or h (the
detour re-selects Core1's OnCE with the core running, which nothing did before tonight). Control: the read before the
candidate on each boot must be clear, or that boot doesn't count.

## Run 2 (2026-12-06, `nexus-runs/lg-r2`, 15 boots): `clear --cpu 1` does it, the guard's own reads don't

Every boot's read before the candidate was clear (NCF_S1 0x800, IRQ_STAT 0), so all 15 count.

| Candidate | NCF_S1 / IRQ_STAT after, boots 1-3 | Core1 counting after |
|---|---|---|
| s `status --cpu 1` | 0x800 / 0, all 3 | yes |
| n the six Nexus reads through Core0 | 0x800 / 0, all 3 (read 0x1, 0, 0x400, 0x400, 0x400, 0) | yes |
| h refused `halt --cpu 1` (with the detour) | 0x800 / 0, all 3 | yes |
| b refused `halt --both` | 0x800 / 0, all 3 | yes |
| c `clear --cpu 1` | 0xC00 / 0x2 (NCF 42 and ALARM), all 3 | yes |

So s, n and b as predicted, and of my two guesses it's c. The reason is in Dory, not the part: `dbg::clear` (like
`break` and `watchpoint`) runs inside `Once::while_halted`, which halts a running core for its DBCR0/IAC writes and
resumes it. That is a Core1 debug halt, so G7398 as H found it, just a short one that the command never mentioned.
The guard missed it because it sat at the commands, not at the halt.

The fix (dory-probe, this commit): the gate is in `Once::halt` itself. `connect()` reads the NCF 42 words for any
`--cpu 1` command that finds Core1 running (the detour, which run 2 shows is clean) and, with lockstep on and NCF 42
enabled and no `--force`, sets `halt_gate`, so every halt the command makes, hidden ones included, is refused before
OCR[DR] is written. `--both` and gdbserver keep the check before their PAR halt. The warning (no reaction armed, or
`--force`) now comes after a halt really happened, not before one that might.

## Run 3, pre-registered before it ran: run 1's script again on the fixed Dory

`lg1.sh` unchanged, so the same A and B sets, 3 boots. Predictions as run 1's table, with these changes:
- B's `clear --cpu 1` is refused too (exit 1, `refused_by_policy`), where run 1 let it through.
- The refusal message now ends "--force halts it anyway" (in the message, since a refusal from inside the OnCE
  carries no separate hint).
- L1-B's FCCU line is the one that matters: NCF_S1 bit 10 clear and IRQ_STAT 0 after all six refused commands; then
  L1-F: after `halt --cpu 1 --force`, bit 10 set and IRQ_STAT 0x2.
Control: run 1 itself (same script, the old Dory: bit 10 already set before the forced halt).

## Run 3 (2026-12-06, `nexus-runs/lg-r3`, 3 boots): as predicted on every line

| # | Result |
|---|---|
| L1-A | PASS, as run 1: three halts each with the warning and `ncf42` (lockstep, not enabled), NCF_S1 0x800 --> 0xC00, the already-halted one with neither. X1 moving. |
| L1-B | PASS: all six refused on all 3 boots (`clear --cpu 1` now too), message ending "--force halts it anyway"; NCF_S1 0x800 and IRQ_STAT 0 after them; Core1 counting (0x4_AFA8 --> 0xC_9947 on boot 1). |
| L1-F | PASS: after `halt --cpu 1 --force`, NCF_S1 0xC00 and IRQ_STAT 0x2, with the `--force` warning. STAT 0x0B (state 3, FAULT) after OP3, same as P46's reading once NCF_TO ran out; no reset reaction was armed, and the board was reset after each boot. |

The board answered `status` at the end (OSR 0x201, the stock image running).

## Reads that don't halt Core1 (core1-nohalt.md, 2026-12-06)

N1-N6: `status --cpu 1`, `nexus read --cpu 1`, `pcfifo --cpu 1`, `profile --cpu 1` (PC FIFO), `nexus watch --cpu 1`
and `top` left NCF 42 clear 3/3 with lockstep on, where `halt --cpu 1` set it 3/3. So the guard is right to leave
them alone: it only needs to look at commands that halt Core1, and that's all it does.
