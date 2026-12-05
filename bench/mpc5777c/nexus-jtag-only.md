# MPC5777C-DEVB: Nexus and OnCE features over JTAG alone, bench checks (pre-registered 2026-12-05)

Written before any of these ran. The DEVB has only J115's TDI/TDO/TCK/TMS/RESET_B and JCOMP (Dory GP8): no MDO,
MSEO, MCKO, EVTI or EVTO. Commands are `dory e200 ... --probe 1C3EB85637B5D9F5 --tap-enable GP8`.

The program: `nexus-loop.s` (assembled with `powerpc-linux-gnu-as -mvle`, 272 bytes) at 0x4001_0000, started with
`e200 reset --halt` then `e200 run-ram nexus-loop.bin --at 0x40010000 --swt-off` (no `--stop`: left running).
Each pass stores the pass count to VAR = 0x4001_0100, calls f, which loads 0x4001_0104, and branches back: six
instructions, three branch targets, LOOP 0x4001_000C, RET 0x4001_0018, F 0x4001_001C. MSR[EE] is 0 after the
reset, so no interrupts.

| # | Check | Prediction, and why | Control that must differ |
|---|---|---|---|
| C1 | `e200 pcfifo`, three runs, the loop running | every entry is LOOP, RET or F, in the order F, RET, LOOP (CRM §12.4.10: the last eight change-of-flow targets, oldest first); OSR shows the core running | the core halted (`e200 halt`), two reads: the same eight both times. The stock image: no entry in 0x4001_0000-0x4001_0FFF |
| C2 | the loop's rate (VAR read over Nexus at two times, host clock) with nothing else, during `e200 profile --samples 2000` (PC FIFO), during `e200 profile --halt --samples 200` | PC FIFO profile: rate at least 0.99 of the free rate (nothing halts the core); halting profile: below 0.8 of it (each sample stops the core for a few USB round trips) | the halting profile is the control |
| C3 | `e200 profile --samples 2000` on the loop | only LOOP, RET and F as newest targets, each 20-47% | the stock image's profile has no SRAM targets |
| C4 | `e200 count --dac VAR --write --word VAR --seconds 1` | the count equals VAR's change exactly (the counter is frozen while halted, and both are read in the same two halts) | `--dac 0x40010104 --write`: 0 while VAR moves. `--dac 0x40010104 --read`: VAR's change exactly |
| C5 | `e200 count --insns --word VAR --seconds 1` | within 6 of 6 x VAR's change (six instructions a pass; the halt lands mid-pass) | C4's store count (one a pass) |
| C6 | `e200 count --iac 0x4001000C --word VAR --seconds 1` | VAR's change, within 1 | `--iac 0x40010020` (se_blr, also once a pass): the same; `--iac 0x40010024` (never run): 0 |
| C7 | `e200 count --irqs --seconds 1` on the loop | 0 (MSR[EE] 0) | the stock image: a reading, no prediction |
| C8 | `e200 nexus watch VAR --write --seconds 2` | a hit within 0.1 s, OSR never in debug, VAR still moving afterwards | `nexus watch 0x40010140 --write`: no hit in 2 s. `nexus watch VAR --read`: no hit (the loop only stores VAR); `nexus watch 0x40010104 --read`: a hit |
| C9 | the running reads in C4-C6 | each reading at least the one before; `reread` small | none (a reading) |

The board goes back to its stock image after (`e200 reset`, the flash untouched by these checks).
