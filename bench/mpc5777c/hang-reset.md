# MPC5777C-DEVB: `e200 reset` on a hung core (H's P217)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Tenth list item 2. H's P217 (EIM channel 1, two bits, running from PRAMC_1 at 0x4007_E000) hung the core: every
fetch from PRAMC_1 machine-checks, the IVOR1 handler's too. Dory's TCK check then failed at every speed, and only
`e200 reset --halt --khz 1000` brought it back (G7830). The coordinator asks that `reset` fall back to RESET_B with no
search when every check fails, and say so.

What Dory does today: since 387f5b8 (sick.md K2, 05:41 this morning) `e200 reset` and `e200 status` don't run the
TCK check at all. They go at the start clock (1 MHz) with only OnCE scans and the pin, and the JSON's `tck.source`
says "start clock, no check". Any other command whose check fails goes on at the start clock with a warning. H's
harness runs ~/h-probe/dory-819cd22, which is older than that. So I think the fall-back already exists, and the job is
to show it on the real hang.

`hg1.sh`, 3 boots, with H's image (~/h-probe/p217.vle.bin, sha256 df6ce21a..., the same as a fresh build of
p217_eim_all_channels.s, done 0x4007_E68E): `reset --halt`, `run-ram` it at 0x4007_E000 (`--swt-off`, `--stop done`,
15 s), then `status` and `peek 0x4000_0000` with the auto clock, then dory-819cd22's `e200 reset` (the control),
then today's `e200 reset`, `status` and `safety`.

Predictions, 3/3:
- run-ram doesn't reach done (the hang).
- today's `status` answers (no check), with the core not in debug or showing a machine-check state; `peek` warns
  that the TCK check failed and goes on at 1 MHz (it may then fail on its own stuffing into a core that can't
  fetch).
- dory-819cd22's `reset` fails, as H saw (the control: if it works, the hang isn't the one H had).
- today's `reset` returns rc 0 without `--khz`, and after it `status` is OSR 0x201 with the stock image running.
If today's reset fails, the fall-back needs building after all (a RESET_B pulse at the start clock with no OnCE).
