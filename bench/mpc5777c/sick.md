# Resetting a core on a 1 MHz clock (MPC5777C-DEVB)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

From the overnight file's board-state note: at 05:11-05:23 H's P159 left SIU_SYSDIV at /16 (1 MHz on the IRC) and
every Dory command failed with "e_ori r30 didn't complete (OSR 0x201 [MCLK])", the pin `reset` included. With no
`--khz` the auto TCK check runs first, and on a halted core it stuffs instructions, which time out at 1 MHz, so the
command never reached the pin.

Fixed in dory 387f5b8: `e200 reset` and `e200 status` don't run the check (they need OnCE scans and the pin, no
stuffing) and stay at the 1 MHz start TCK. Any other command whose check fails now warns and goes on at the start
clock instead of failing on the check. Fake `e200z7-sick` (halted, stuffing never completes until a pin reset) and
the test `a_sick_core_still_resets` cover it.

## Run K1, pre-registered before it ran

`sick1.sh`, new build ~/dory-n22 (04368e2), old build ~/dory-n21 (11e168c, before the fix) as the control. 3 boots:
`reset --halt` (the core halted at the reset vector, on the IRC), SYSDIV's SYSCLKDIV set to 0x0C (/16) by a Nexus
write, as clklow.inc does; then with no `--khz`: the old build's `regs` and `reset --halt`, the new build's `status`,
`regs` and `reset --halt`; SYSDIV read back; `reset` to the stock image and `status`.

| # | Prediction | Control |
|---|---|---|
| K1a | SYSDIV reads back with 0x0C in SYSCLKDIV after the write | none |
| K1b | old build, `regs` and `reset --halt` with no `--khz`: both fail on the check (an injected instruction that doesn't complete), and the core is still on /16 after | this is the incident, reproduced |
| K1c | new build, `status`: rc 0, halted, TCK 1000 kHz with no check | K1b |
| K1d | new build, `regs`: the warning "TCK check failed", then whatever regs itself manages (not predicted) | K1b |
| K1e | new build, `reset --halt` with no `--khz`: rc 0, reset into debug, the BAM's MMU map set | K1b's `reset --halt` |
| K1f | SYSDIV back to its reset value after K1e (the pin reset clears it) | K1a |
| K1g | the stock image runs after the last `reset`, OSR 0x201 | none |

## Run K1 results

27 commands, 3 boots, every boot the same (nexus-runs/k1 on bench-d9).

| # | Result |
|---|---|
| K1a | passes 3/3: SYSDIV 0x10 at reset, 0x0C after the write |
| K1b | passes 3/3: the old build's `regs` and `reset --halt` both fail with "write at 0x40000000: e_ori r30 (or r31) didn't complete (OSR 0x201 [MCLK])", the incident's message |
| K1c | passes 3/3: rc 0, OSR 0x209 (halted), TCK 1000 kHz with no check |
| K1d | 3/3: the warning, and then `regs` itself worked at 1000 kHz (rc 0) |
| K1e | passes 3/3: reset into debug at 0xFFFF_FFFC, the BAM's MMU map set, no `--khz` |
| K1f | passes 3/3: SYSDIV 0x10 again |
| K1g | passes 3/3: OSR 0x201 after `reset` |

Two things beyond the predictions:
- K1d says the stuffing itself is fine at a 1 MHz core clock if TCK is slow: it's the check, run at the cached
  6 MHz, that fails. So a later improvement could have the check step its clock down rather than give up. As it
  is, the command goes on at 1000 kHz, which is what worked here.
- After the old build's failed check the core sat halted at pc 0x0000_0004 (later 0x8), IR 0xFFFF_FFFF: the
  stuffed instructions that "didn't complete" did leave the core somewhere odd. The pin reset clears it all.

## Run K2, pre-registered before it ran (N's seventh list, item 1)

The coordinator asked for this again; K1 (387f5b8) already did it with `reset --halt`. K2 is K1 on today's build
(~/dory-n29, with JCOMP kept up since 72a2c04 and the rest), recovering with a plain `reset` (no `--halt`, no
`--khz`), and a `peek 0x40000000` added as a second command that runs the check. `sick2.sh`, old build ~/dory-n21
(11e168c) as the control, 3 boots.

| # | Prediction | Control |
|---|---|---|
| K2a | SYSDIV 0x0C after the write | - |
| K2b | old build `regs` and `reset --halt` fail on the check | K1b |
| K2c | new `status`: rc 0, halted, no check | K2b |
| K2d | new `regs` and `peek`: the warning, then rc 0 at 1000 kHz | K2b |
| K2e | new plain `reset` with no `--khz`: rc 0, the stock image runs: SYSDIV back to 0x10, `status` OSR 0x201 | K2b's `reset --halt` |

## Run K2 results (~/dory-n29 b2b613f, nexus-runs/k2, 27 commands, 3 boots, the same each time)

| # | Result |
|---|---|
| K2a | holds 3/3: 0x10 --> 0x0C |
| K2b | holds 3/3: old `regs` and `reset --halt` rc 1, "e_ori r30 (r31) didn't complete (OSR 0x201 [MCLK])" |
| K2c | holds 3/3: OSR 0x209, rc 0 |
| K2d | holds 3/3: `regs` rc 0; `peek` warns "TCK check failed (...); going on at 1000 kHz unchecked. A slow core clock does this (SIU_SYSDIV /16): `e200 reset` recovers" and gives rc 0 |
| K2e | holds 3/3 in what matters: plain `reset`, no `--khz`, rc 0, then OSR 0x201. SYSDIV read 0x0400_3110 after, not 0x10: my prediction was wrong there, as the stock image runs after a plain reset and sets its own clocks |

So today's build gets out of a 1 MHz core with nothing but `dory e200 reset`, and every other command keeps going at
the start clock with a warning that says what to do.
