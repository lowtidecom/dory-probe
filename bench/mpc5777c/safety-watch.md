# MPC5777C-DEVB: `e200 safety --watch` and an hour on the stock image

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Ninth list item 3. `e200 safety --watch` reads what `safety` reads (lockstep, SIU_RSR, the FCCU's NCF status, state,
IRQ_STAT and set-up, the ERM, PMC ESR_TD, the CMUs) over Core0's Nexus every `--interval-ms`, and prints only the
words that changed, decoded (an NCF set or cleared by name, the FCCU state, the reset source, an ERM channel), with
the UTC time and the seconds since the start. The decoding is tested in e200_safety.rs (`watch_says_what_moved`),
the loop on the fake in tests/cli.rs.

## W1, pre-registered: an hour on the stock image

`e200 reset`, 2 s, then `e200 safety --watch --seconds 3600 --interval-ms 1000 --json` under the board lock, output
in nexus-runs/w1. One run (it's an hour), then `e200 status`.

Prediction: the opening report is the stock state (FCCU NORMAL, NCF 42 and 43 set, plus NCF 9 from JCOMP's rise when
the watch starts), about 3600 polls, 0 failed, and no change lines at all: the stock image idles and nothing in
these words moves on its own. Any change line is a finding, and a 'reads failing' means the part reset or the probe
dropped, which is also one.

What this can't show: that a change on the live board would be printed. The watch holds the probe for the hour, so
nothing else can make a change happen meanwhile (a fake fault needs the probe), and the stock image doesn't make one.
So a quiet hour means the words didn't move or the watch missed it; the unit test and the fake are all that say it
would have printed one. If C runs it on a lockstep soak where things do move, that's the real check.

## W1 results

~/dory-n31 83e5c2a, nexus-runs/w1, started 17:48:24Z, rc 0, stock at the end (OSR 0x201).

3600.8 s, 3410 polls (a poll takes ~60 ms on top of the 1 s sleep), 0 failed, and 2287 change lines, so the
prediction failed. Every one of the 2287 is FCCU_STAT going 0x10 --> 0x20 (1143) or 0x20 --> 0x10 (1144) with the
state NORMAL throughout. Nothing else moved in the hour: no NCF set or cleared, no reset, no ERM flag, no CMU or
PMC event, no set-up word changed. The opening report was the stock state, but without NCF 9: I had that wrong,
Dory leaves JCOMP high and a rise sets NCF 9 only about 1 time in 280 (G7399), so there was nothing to expect.

The toggling bits are FCCU_STAT[5:4], PhysicErrorPin, the EOUT pins as they are. FCCU_CFG reads 0 on the stock
image (read after W1), which is the dual-rail protocol, and in dual-rail the two EOUT pins toggle in opposite phase
while the FCCU is fault free. So it's the part doing what the RM says, and my watch was wrong to call it a change.
Fixed: the watch now masks STAT bits 5:4 (`STAT_EOUT`, with a test that 0x10 --> 0x20 isn't a change). So W1 is a
quiet hour apart from the EOUT pins, which is the soak's answer. One plus: the EOUT toggle shows the watch reads the
live STAT each poll rather than a stale copy, which is part of what I said W1 couldn't show.

## W2, pre-registered: ten minutes with the fix

Same as W1 with the fixed build, `--seconds 600`. Prediction: ~570 polls, 0 failed, 0 change lines.

## W2 results

~/dory-n32 e333b1b, nexus-runs/w2: 600.5 s, 567 polls, 0 failed, 0 change lines, as predicted. Stock at the end,
OSR 0x201.
