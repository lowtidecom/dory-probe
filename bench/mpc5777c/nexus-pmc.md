# MPC5777C-DEVB: `dory e200 pmc`, bench checks (pre-registered 2026-12-05)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of these ran. Same board, wiring and flags as `nexus-two-core.md` (`--khz 5000`). Run by
`nexus-pmc.sh`, scored by `nexus-pmc-score.py`. The program is `nexus-loop.bin` again (`nexus-jtag-only.md`): VAR
0x4001_0100 up by one a pass, six instructions a pass (e_addi, e_stw, e_bl, e_lwz, se_blr, e_b), one load, one store,
three taken branches, one simple integer instruction (e_addi). `pmc --events` halts Core0, saves every PMR, sets
PMLCa's events, zeroes the counters, unfreezes, resumes, waits, halts, freezes, reads, and puts the PMRs back.

| # | Check | Prediction, and why | Control that must differ |
|---|---|---|---|
| P1 | `pmc --events insns,stores,loads,taken --seconds 1 --word VAR`, 3 boots | stores and loads = VAR's change, within 1 (the halt lands mid-pass); instructions within 12 of 6 x the change (a few stuffed instructions around the resume and halt may count); taken branches within 3 of 3 x | `pmc --events 0` (CRM: "Nothing"): 0 |
| P2 | `pmc --events cycles,insns,branches,int --seconds 1 --word VAR` | branches within 3 of 3 x VAR's change; int within 3 of 1 x. Cycles: a reading (and cycles per instruction) | none |
| P3 | `pmc` (read) before the counts and after them | the same registers both times: everything put back | none |
| P4 | the stock image (`e200 reset`): `pmc --events insns --seconds 1`, then `count --insns --seconds 1` (the debug counter) | instructions a second the same within 5% (two independent counters on the same core) | none |

The board goes back to its stock image after.
