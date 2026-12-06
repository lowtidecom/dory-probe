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
