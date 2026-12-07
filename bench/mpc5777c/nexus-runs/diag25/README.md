# diag25: where the stream's time goes (G8478)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

A diagnostic firmware, never committed: 92bf3de with `diagpatch.py` laid over a copy of the tree. It stamps
`time_us_32()` in `dory_jtag_sequences` and puts two sums into the DONE frame where the DAP command and record
counts normally go, so the profile's "on the probe" line reads as:

- "N DAP commands": the sum of the first stamp gap over the run, in us
- "M records": the sum of the second, in us

Both over 4000 PC FIFO passes, so divide by 4000. The stamps moved between variants (diag, -b, -c, -d), so only
the last one, diag-e (the patch as it stands here), is split cleanly:

| at 6000 kHz, per pass | us |
|---|---|
| parse + ms_load (t0 to tb) | 10.4 |
| ms_pack (tb to ta) | 45.8 |
| PIO set-up | ~4.2 |
| stream (TCK time ~70) | 93.5 |
| outside, in DAP.c | ~17 |

At 1500 kHz the stream is 294 us, which is the TCK time. So the parse and the packing are the excess, and they
turned out to be out-of-line calls running from flash: 6f33fcd forces them inline into the RAM function. PL11c
(`../pl11-n25c`) is the run after that.

Every diag run ended with the probe put back on 92bf3de (`reflash-back*.log`).
