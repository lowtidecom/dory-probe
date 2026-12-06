# MPC5777C-DEVB: which Dory operations set NCF 9 (G7399), pre-registered 2026-12-05

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before it ran. N, second list, item 1. NCF 9 is SPURIOUS_DEBUG: "JTAG, NPC, or Debug functionality moved out of
reset or SSCM activation during application mode" (RM Table 62-2, default reaction none). H saw it set before any
debug access to Core1 (P43/P44), and my soak saw it in 7 of 60 samples, gone again by the next.

What Dory does with JCOMP: `--tap-enable GP8` drives it high at the first wire access of each command and lets it go
(the board's pull-down) at the end, unless the command leaves a core halted (`keep_tap_enable`). So with the core
running, every command takes the JTAGC out of reset once.

A watcher instead of host reads, since any host read of the FCCU is itself a Dory command: `ncf9-mon.s` (196 bytes at
0x4001_0000, Core0, from `e200 reset --halt` + `run-ram --swt-off`) turns the timebase on, then loops: FCCU OP10,
a short wait, NCF_S0; when bit 9 (0x200) is set it logs TBL and NCF_S0 (up to 64 events at 0x4001_0410) and clears it
(NCFK 0xAB34_98FE, then w1c). It also writes TBL to a heartbeat word (0x4001_0404) every pass, and the host's reads
of that word (hb0, R1-R3, hb1) line TBL up with the host clock. Nothing else runs, so nothing else clears NCF 9.

Run by `ncf9.sh`, three boots (A1-A3). After the program starts, each operation three times, 2 s apart:

| Op | Dory command | What it adds over the one above |
|---|---|---|
| N | none (a mark in times.txt) | the baseline: no JTAG at all |
| S | `scan --jtag-only` | JCOMP up, IDCODE only |
| T | `e200 status` | OnCE enabled (ACCESS_AUX_ONCE), OSR |
| R | `e200 nexus read 0x40010404 4` | Nexus RWA |
| F | `e200 pcfifo` | OnCE register reads with the core running |
| P | `e200 status --both` | ACCESS_AUX_PAR, both OnCEs |
| K | `e200 peek 0x40010404` | a halt, a stuffed load, a resume |
| H | `e200 halt`, 1 s, `e200 go` | a halt left in place (JCOMP held between the two), then the resume |

Scoring: each logged event's TBL is turned into host time by a straight-line fit through the heartbeat reads, and put
against the command whose run (t0 to t1, plus 0.5 s) holds it.

| # | Prediction |
|---|---|
| G1 | no event in any N window, nor between commands |
| G2 | my guess: JCOMP going up is it. Exactly one event per command in S, T, R, F, P and K, near its start, the same in all three boots |
| G3 | H: one event for `halt`; none for `go` (JCOMP is still up from the halt, so nothing comes out of reset) |
| control | if S never sets it but T does, it's OnCE enable, not JCOMP; and so on down the table: the first op that sets it is the answer |

The stock image's side (does it clear NCF 9?) waits for this result, since it needs a command known to set it. The
board goes back to its stock image after.
