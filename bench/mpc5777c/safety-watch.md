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
