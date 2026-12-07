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

## Run 1 (2026-12-05, `nexus-runs/ncf9-r1`): nothing at all

No NCF 9 event in any window of any boot, about 567,000 watcher passes each (A1-A3), including right after `run-ram`.
So none of S, T, R, F, P, K or H set it with the core running from SRAM after `e200 reset --halt`; G2 and G3 wrong.
But I left out a positive control: a watcher that can't see NCF 9 would give the same table. (The heartbeat fit is off
by 1 s because the timebase stops while K and H hold the core; it doesn't matter with no events.)

## Added after run 1 (before run 2): a positive control, and resets (`ncf9b.sh`)

The FCCU's fake fault register (FCCU_NCFF, +0xDC) written with 9 sets NCF 9 from software. NCF 9 has no reaction at
reset (NCF_E0 resets to 0x5040, bits 6, 12 and 14), so the fake only latches the status. Resets can't be watched from
SRAM, so after each one the host reads NCF_S0/S1 (OP10, then the read).

| # | Check | Prediction |
|---|---|---|
| F | B1-B3, the watcher running: NCFF = 9, three times 2 s apart | 3 events per boot, each within 0.5 s of its write. If not, run 1 says nothing |
| C-run | `e200 reset` (stock image), NCF read 1 s, 6 s and 26 s after, 3 times | my guess, given run 1: Dory's reset is where it comes from (JCOMP held high through the reset). NCF 9 set at 1 s. Whether it's still set at 6 s and 26 s says whether the stock image clears it: no guess |
| C-halt | `e200 reset --halt`, NCF read right after and 5 s later | set (the same reset), and still set 5 s later (nothing runs) |

## Run 2 (2026-12-05, `nexus-runs/ncf9-r2`): the watcher works, and resets don't set it

F: 3 events per boot, one per fake, about 2.3 s apart in TBL, each NCF_S0 = 0x200. So the watcher sees NCF 9 and run 1
stands: none of those operations sets it. C-run and C-halt: NCF_S0 0 after every `e200 reset` and `reset --halt`, at
1, 6 and 26 s (NCF_S1 0xC00, 42 and 43, as after every reset). My guess was wrong. Since it never got set, this says
nothing about whether the stock image clears it.

## Added after run 2 (before run 3): what the soak and H ran that runs 1-2 didn't (`ncf9c.sh`)

The soak's samples also ran `e200 nexus watch` and `profile --samples 200`. H runs an older Dory (819cd22, in
~/h-probe) without `--khz`, so its clock check runs. With the watcher, three of each, 2 s apart (D1-D3): W `nexus watch
--seconds 2`, Pr `profile --samples 200`, Q `e200 status --rescan` with no `--khz` (the clock check), Ts `tck-scan`, O
the old 819cd22 `e200 status` with no `--khz`, and F the fake again (the control). Then E: a fake NCF 9 under the stock
image (after `e200 reset`), read 1, 6 and 26 s later.

| # | Prediction |
|---|---|
| D | F: 3 events (control). My guess for the rest: W sets it, once per command (a Nexus watchpoint arming is "debug functionality"; the soak saw it right after a sample with a watch). None from Pr, Q, Ts, O |
| E | no guess: set at 1 s; cleared by 26 s if the stock image clears it |

## Run 3 (2026-12-05, `nexus-runs/ncf9-r3`): none of those either, and the stock image doesn't clear it

D1-D3: the fakes gave one event each at +0.09 s into their command (9 of 9), and nothing else did: not `nexus watch`,
`profile`, the clock check (`status --rescan`, no `--khz`), `tck-scan`, nor 819cd22's `status`. My W guess was wrong. E:
a fake NCF 9 under the stock image was still set at 1, 6 and 26 s, 3 of 3, so the stock image doesn't clear it. Only a
reset does (or the key and w1c).

So the soak's NCF 9 came from something run in the gaps between samples, and went at the next reset. The bench files
changed in those gaps are other sessions' probes: M's m60 (before sample 2), H's p67 (before 3), M's m81, m83, m84
(before 59-60). M's run.py runs `reset --halt`, `run-ram`, `peek`, `reset`, all on my deployed binary, the same
commands as here except `--khz 6000` (mine 5000). H's runs use 819cd22.

## Added after run 3 (before run 4): the soak-gap suspects (`ncf9d.sh`)

M's m60 and m81 boots exactly as run.py runs them (`--khz 6000`), 3 boots each, NCF read after every step. Then 10 bare
`e200 reset` at 6000 kHz and 10 with 819cd22 and no `--khz`, NCF read 1 s after each.

| # | Prediction |
|---|---|
| m60, m81 | my guess: it's in the probe (something it touches), so NCF 9 set at step b (after run-ram) in some boots, and gone at d (the reset) |
| R6, RO | not set after any reset |

## Run 4 (2026-12-05, `nexus-runs/ncf9-r4`): m60 sets it, sometimes, after the program has stopped

NCF_S0 at a (after `reset --halt`), b (after run-ram), c (after the peek), d (1 s after the reset):

| boot | a | b | c | d |
|---|---|---|---|---|
| m60-1 | 0 | 0 | 0x200 | 0 |
| m60-2 | 0 | 0 | 0x200 | 0x200 |
| m60-3 | 0 | 0 | 0 | 0 |
| m81-1..3 | 0 | 0x0018_0000 | 0x0018_0000 | 0 |

R6 (10 bare resets at 6000 kHz) and RO (10 with 819cd22, no `--khz`): 0, all 20. So the resets are clean, as
predicted, and it's m60. But not at b, as I'd guessed: run-ram had already stopped the core at the stop address when b
was read, and NCF 9 turned up later, by c, in 2 of 3 boots. m60's slots are the same in all three boots (187 clean
reads, 5 machine checks), so it isn't something the program did differently. m60-2's d is odd: still set 1 s after
an `e200 reset` that came back OSR 0, where boot 1's reset cleared it (run 3 said only a reset clears it; maybe it
came back). m81 never sets NCF 9, but sets NCF 19 and 20 (0x0018_0000) during its run, and the reset clears those.
That's M's probe touching something, not mine, so I'll pass it on rather than chase it.

## Added after run 4 (before run 5): time or the peek? (`ncf9e.sh`)

Same m60 boot, but NCF read at b (right after run-ram), b2 (1 s later, nothing run), c (after the peek), c2 (1 s
later), d (right after the reset), d2 (1 s after it). m60 6 boots at 6000 kHz, 3 at 5000 kHz, m81 3 at 6000 kHz as the
control.

| # | Prediction |
|---|---|
| m60 | my guess: time, not the peek, so when it shows up it's already there at b2. Some boots clean, as in run 4. When it shows up, cleared at d2 in most boots |
| m60 at 5000 kHz | same as 6000 (I don't think the clock has anything to do with it) |
| m81 | no NCF 9 (control); 0x0018_0000 at b, gone at d2 |

## Run 5 (2026-12-05, `nexus-runs/ncf9-r5`): it's the peek, not time

| boot | a | b | b2 | c | c2 | d | d2 |
|---|---|---|---|---|---|---|---|
| m60-1..5 (6000 kHz) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| m60-6 | 0 | 0 | 0 | 0x200 | 0x200 | 0 | 0 |
| m60-k1..k3 (5000 kHz) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| m81-1..3 | 0 | 0x0018_0000 | same | same | same | 0 | 0 |

Only once in 9 m60 boots this time, but where it showed up, it was clean 1 s after run-ram (b2) and set straight after
the peek (c). So my "time" guess was wrong. The reset cleared it at d both times this run. m81 as predicted. Counting
runs 4 and 5, it's 3 of 12 m60 boots, always right after the peek, and 0 of 6 for m81, which isn't enough to say m81
is different.

With the core halted (run-ram leaves it stopped at `--stop`), `e200 peek` doesn't use Nexus RWA, it uses stuffed loads
through the core (OCR D_DMDIS + D_DI + D_DG). Run 1's peeks were all with the core running, so Nexus. So a halted-core
stuffed read is the new suspect.

## Added after run 5 (before run 6): stuffed vs Nexus peeks, halted (`ncf9f.sh`)

Each block: `reset --halt`, then 15 x (`peek 0x4007e800 391`, NCF read, clear NCF 9 with the key and w1c if set),
then a reset. S: plain peek, so stuffed loads. N: `peek --view nexus`, the same words by Nexus RWA, core still halted.
MS: m60 run first (as M runs it), then the 15 stuffed peeks. Two of each, all at 6000 kHz.

| # | Prediction |
|---|---|
| S | my guess: NCF 9 after some peeks, a few in 30 |
| N | none in 30 |
| MS | about the same rate as S (m60 itself doesn't matter) |

## Run 6 (2026-12-05, `nexus-runs/ncf9-r6`): one in 90, and it was a Nexus peek

NCF 9 showed up once in the 90 halted peeks, after N2's third, which was `--view nexus`. None in S (30 stuffed
peeks) or MS (30 after m60). So stuffed loads aren't it and m60 isn't it. My S and MS guesses were wrong, and so was N
(one, not none).

What runs 4-6 have in common is the core halted between commands. When a command leaves a core halted, Dory keeps
GP8 (JCOMP) driven high after it exits so the halt holds, but the probe's JTAG pins go high-Z at the DAP disconnect
(PORT_OFF), and the next process connects again. With the core running, JCOMP drops at the end of each command, so
the TAP sits in reset between commands. My guess now is that the TAP sees something on the floating TCK/TMS in the
gap between processes, or at the disconnect/connect edges, while JCOMP is high. That's "JTAG ... moved out of reset"
from the FCCU's point of view. Runs 1-3 had the core running the watcher, so JCOMP was low between commands, which
fits them being clean.

## Added after run 6 (before run 7): separate processes vs one session (`ncf9g.sh`, `ncf9g.py`)

Core halted (`reset --halt`), then 150 samples of (OP10 write, NCF read, clear with key + w1c if set) at 5000 kHz.
P: each operation its own `dory` process, so 300+ disconnect/reconnect gaps with JCOMP high. S: the same operations
as requests in one `dory serve` session, which holds the probe (and JCOMP) the whole time. P1, S1, P2, S2.

| # | Prediction |
|---|---|
| P | a few events in 300 samples (runs 4-6 work out to around 1 in 100-300 commands) |
| S | none in 300 |
| both | core still halted at the end (status), no errors |

## Run 7 (2026-12-05, `nexus-runs/ncf9-r7`): processes yes, one session no

| boot | samples | NCF 9 events (sample index) | s/sample | OSR at end |
|---|---|---|---|---|
| P1 | 150 | 59, 128 | 0.358 | 0x209 (halted) |
| S1 | 150 | none | 0.009 | 0x209 |
| P2 | 150 | 40, 69, 83 | 0.361 | 0x209 |
| S2 | 150 | none | 0.009 | 0x209 |

5 in 600 processes (about 1 in 120, as I guessed), none in the serve session, no errors, core halted throughout.
But S went 40 times faster, so it spent 1.4 s halted to P's 54 s. If it's time halted rather than process gaps, S
would expect well under one event anyway. So this doesn't separate the two yet.

## Added after run 7 (before run 8): same time, no process gaps (`ncf9h.sh`)

SS: the serve session again, but with 0.35 s sleep after each sample, so about the same 54 s halted as P, with the
probe open and (I think) the pins still driven between requests. I: separate processes, 12 samples with 5 s idle
between them (60 s halted, 24 process gaps). SS1, I1, SS2, I2.

| # | Prediction |
|---|---|
| SS | none in 300 (it's the process gaps, not the time) |
| I | none or one in 24 samples (the gaps' count, not their length) |

## Run 8 (2026-12-05, `nexus-runs/ncf9-r8`): it's the processes, not the time

| boot | samples | events | span | OSR at end |
|---|---|---|---|---|
| SS1 (serve, paced) | 150 | none | 54.4 s | 0x209 |
| I1 (processes, 5 s apart) | 12 | none | 59.0 s | 0x209 |
| SS2 | 150 | none | 54.5 s | 0x209 |
| I2 | 12 | none | 59.0 s | 0x209 |

Both as predicted. The serve session spent 109 s halted with no events, against 5 in 108 s for run 7's processes. So
it's something each `dory` process does, and how long the pins float between processes doesn't seem to matter (I:
48 processes with 5 s gaps, none, where 1 in 120 would expect 0.4).

What a process does that a serve request doesn't: open USB, check the op table, flush, and drive `--tap-enable` again
(serve drives it once, at the start). The firmware's PINDRIVE (op 0x05, `firmware/src/dory_engine.c`) started with
`gpio_init(pin)`, which clears the pin's output enable and its output, so a pin already driven high goes high-Z for
a moment before `gpio_set_dir(OUT)` drives it again. With a core halted, Dory keeps GP8 high between commands, so
every new process floated JCOMP against the DEVB's 10k pull-down (R21) for that moment. Most of the time it's too
short to matter. Now and then (an interrupt in the window, I'd guess) JCOMP dips far enough that the JTAGC goes
through reset and comes back out of it, and the FCCU calls that NCF 9. With the core running, JCOMP is already low
between commands, which is why runs 1-3 never saw it.

Fix, `2b756e6`: PINDRIVE to a level sets the output, then the direction, then hands the pin to SIO, and never goes
through input. Built for pico2 (UF2 sha256 9118abab...80ef3) and loaded on 1C3EB85637B5D9F5 with `dory bootsel`
and picotool (owner OK, DORY-NEXT 2026-12-04); `dory info` says build 2b756e6, ops 1, matches.

## Added after run 8 (before run 9): the fix (`ncf9i.sh`)

Run 7's P arm three times (P1-P3, 450 samples, 900+ processes) on firmware 2b756e6. At run 7's rate (5 in 300) that
would expect about 7 events.

| # | Prediction |
|---|---|
| P1-P3 | none in 450 |
| all | core halted at each boot's end (0x209), no errors |

## Run 9 (2026-12-06, `nexus-runs/ncf9-r9`): fixed

Firmware build 2b756e6 (`info.json`). P1, P2, P3: 150 samples each, no NCF 9 events, no errors, core halted
(0x209) at each end, 53 s a boot. 0 in 450, where run 7's rate gives about 7.5 (Poisson chance of none about
0.0006). As predicted.

So for G7399: no Dory JTAG operation sets NCF 9 by itself. Runs 1-3 covered IDCODE, OnCE enable, Nexus RWA,
stuffing, halt/go, PAR, watch, profile, the clock check, tck-scan and resets, all clean with the core running. What
did set it was the `--tap-enable` re-drive at the start of each `dory` process while a halted core kept JCOMP high,
about 1 process in 120, and PINDRIVE in 2b756e6 fixes that. The stock image doesn't clear NCF 9; a reset does.

## Run 10, pre-registered before it ran: the rest of G7399, step by step (`ncf9j.sh`)

N's fourth list, item 1. Endurance runs 2-3 (endurance.md) found NCF 9 back on 2b756e6 with the core running,
about 1 in 70 separate `dory` processes, and 0 in 2704 requests inside one `dory serve`. Runs 1-3 here called the
running core clean, but they had about 9 commands per kind: at 1 in 70 that's nothing.

The watcher (`ncf9-mon.bin`, Core0, as runs 1-9) counts and clears every NCF 9 itself. Each step is N = 700
separate processes of one kind, each doing strictly more than the one before, with the watcher's count read before
and after (two `e200 nexus read`s a step, which can add their own event at the same rate). Two passes, the second in
the reverse order, so a drift over time can't pass for a step.

| Step | Each process | Adds |
|---|---|---|
| P0 | `dory info` (no `--tap-enable`) | USB open of Dory's interface, the op-table read, close |
| P1 | `dory info --tap-enable GP8` | PINDRIVE GP8 high (JCOMP up) at open, released to input (the 10k pull-down) at exit |
| P2 | `scan --jtag-only --tap-enable GP8 --khz 5000` | CMSIS-DAP open and connect, the clock, a JTAG IDCODE scan |
| P3 | `e200 status` (the usual probe args) | the OnCE: ACCESS_AUX_TAP_ONCE, OSR |

| # | Prediction | Control |
|---|---|---|
| J1 | P0: 0 events in 1400 | none (no JCOMP, no JTAG) |
| J2 | my guess: JCOMP going up and down is the whole of it, so P1 already shows the rate (about 1 in 70, so 10-30 in 1400), and P2, P3 about the same | P0 |
| J3 | if P1 is clean and P2 isn't: the first JTAG sequence (DAP connect, the TLR) is it; if only P3: the OnCE select left at exit | P1, P2 |

### Run 10 results (2026-12-06, `nexus-runs/ncf9-r10`, dory-probe 0bbdf55 build)

All 5600 processes rc 0. NCF 9 events (the watcher's count, before and after each step):

| Step | pass 1 | pass 2 | total in 1400 |
|---|---|---|---|
| P0 `info`, no tap-enable | 0 | 0 | 0 |
| P1 `info --tap-enable GP8` | 3 | 3 | 6 |
| P2 `scan --jtag-only` | 5 | 2 | 7 |
| P3 `e200 status` | 6 | 2 | 8 |

J1 held, J2 held: the JCOMP cycle alone (up at open, released to the pull-down at exit, no TCK at all) sets it,
about 1 process in 200, and the JTAG on top adds nothing I can tell apart at these counts. A P1 process is 12 ms,
a P3 180 ms, so it's per JCOMP cycle, not per second. (The endurance number, 1 in 70, counted lines of about 3
processes each.)

## Run 11, pre-registered before it ran: which edge (`ncf9k.sh`)

My guess is the release: Dory lets GP8 go to input and the DEVB's 10k pull-down takes JCOMP low through whatever
capacitance is there, a slow edge on what is the JTAGC's reset. Host switch `DORY_TAP_RELEASE=low` (this commit)
drives GP8 low first (PINDRIVE mode 1), then releases it as before. Arms F (float, as now) and L (low), P1 processes,
4 blocks of 700 each, alternating which goes first; then 1400 `e200 status` with L. The watcher's count reads use L.

| # | Prediction | Control |
|---|---|---|
| K1 | if the slow fall is it: L 0 (or 1) in 2800, F about 12 (run 10's rate) | F, same run, interleaved |
| K2 | `e200 status` with L: 0 or 1 in 1400 | run 10's P3: 8 |
| K3 | if L and F come out the same, it's the rising edge (or JCOMP's reset itself), and the next step is the rise: GP8's slew, or TCK/TMS's state as JCOMP comes up | |

### Run 11 results (2026-12-06, `nexus-runs/ncf9k-r1`, dory-probe c182526 build): K1 failed, K3

All rc 0. F (floated, as now) 2, 3, 5, 6 = 16 in 2800; L (driven low first) 3, 4, 4, 4 = 15 in 2800; `e200 status`
with L 7 + 3 = 10 in 1400. So the fall's edge doesn't matter: it's the rise, or JCOMP's reset as such. About 1 JCOMP
cycle in 180 here.

## Run 12, pre-registered before it ran: JCOMP held across processes (`ncf9l.sh`)

Whatever the mechanism inside the part, the evidence says one JCOMP cycle carries a small chance of NCF 9: 0 in
2704 requests in one `dory serve` (endurance E8), 0 in 450 separate processes with JCOMP held over a halted core
(run 9). So the fix I want is not to cycle it: leave GP8 driven high at the end of a process, and the next
process's PINDRIVE finds it high (2b756e6 sets the level before the direction, so that's no edge). Host switch
`DORY_TAP_KEEP=1` (this commit) does that. Arms K (kept) and R (released, as now), 700 `e200 status` processes a
block, two blocks each, K R then R K; each step's two count reads leave the pin as its own arm does.

| # | Prediction | Control |
|---|---|---|
| L1 | K: 0 in 1400, or 1 at a block's start (the one rise after an R block) | R, interleaved: about 8 (run 10's P3) |
| L2 | every process rc 0 in both arms | |

If L1 holds, keeping the pin becomes the default for `--tap-enable` (owner to confirm, G6), with an explicit way
to let it go.

## Run 12 results

All 2800 processes rc 0 (fails 0 in every step), and the watcher's pass count rose all through (nexus-runs/ncf9-r12,
~/dory-n19).

| step | NCF 9 events |
|---|---|
| K-1 (first) | 0 in 700 |
| R-1 | 3 in 700 |
| R-2 | 2 in 700 |
| K-2 (straight after R-2) | 0 in 700 |

K: 0 in 1400. R: 5 in 1400 (run 10's P3 was 8 in 1400). L1 and L2 hold. If K had R's rate, 0 in 1400 would happen
about 1 time in 150 (Poisson, 5 expected). K-2 didn't even pick up the one event I allowed for at a block's start, so
the one rise when K-2's first process found the pin released didn't do it either (one draw at about 1 in 280).

So the rest of G7399 is the JCOMP rise itself, about 1 in 280 rises, and the fix is not to cycle it. From dory
(this commit) `--tap-enable` leaves the pin driven at the end, and `--tap-release` is the explicit way to let it go
(owner to confirm the default, G6). The DORY_TAP_KEEP and DORY_TAP_RELEASE=low switches are gone. Nothing needed
reflashing.

What I didn't find: why a JCOMP rise sets NCF 9 at all, when a debug session opening is exactly what the SSCM
should expect. NCF 9 is "JTAG, NPC, or Debug functionality moved out of reset" and the RM says no more. With
the pin kept up the question only comes back after a power cycle or a `--tap-release`.

