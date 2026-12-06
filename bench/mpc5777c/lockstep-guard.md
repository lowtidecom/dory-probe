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
