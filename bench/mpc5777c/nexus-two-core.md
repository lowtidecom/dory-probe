# MPC5777C-DEVB: both cores over JTAG, bench checks (pre-registered 2026-12-05)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of these ran. Same board and wiring as `nexus-jtag-only.md` (J115 + JCOMP on GP8, nothing else).
Every command is `dory e200 ... --probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000`: a fixed TCK, so no command
runs the clock check (which can stuff instructions into a halted core). Run by `nexus-two-core.sh`, scored by
`nexus-two-core-score.py`.

The program: `dual-loop.s` (544 bytes at 0x4001_0000), started on Core0 with `e200 reset --halt` then `e200 run-ram
dual-loop.bin --at 0x40010000 --swt-off`. Core0 turns its timebase on (HID0[TBEN]), starts Core1 at 0x4001_0100
through SIU_RSTVEC1, waits for Core1's count, clears NCF 42, then adds 1 to X0 (0x4001_0200) forever: LOOP0
0x4001_005C, one branch target. Core1 maps SRAM and both bridges (session H's P44 map), turns its timebase on and
adds 1 to X1 (0x4001_0208) forever: LOOP1 0x4001_01AA, three instructions a pass, one branch target. MSR[EE] 0 on
both. Lockstep is on on this board (SIU_LOCKSTEP LSE 1, session H P40), so Core1 runs with the checker beside it.

Addresses, read on the board before writing this (stock image running, 2026-12-05): SWT_B at 0xFFF3_4000 (CR
0xFF00_010A, TO 0x5FCD0: its reset values), SWT_A at 0xFFF3_8000, STM at 0xFFF3_C000. The RM's memory-map list
prints each name one row low (as its JTAG table does). FCCU at 0xC3F8_0000: OP10 (CTRL = 0xA) then NCF_S0/S1 at
+0x80/+0x84 (session H's way, here over Nexus).

| # | Check | Prediction, and why | Control that must differ |
|---|---|---|---|
| T1 | `e200 halt --both` (one OCR[DR] write through ACCESS_AUX_PAR), X0/X1 read twice over Nexus, `e200 go --both` (one Go+Exit), X0/X1 read twice | both halted, Core0's pc in LOOP0 (0x4001_005C-0x4001_0066), Core1's in LOOP1 (0x4001_01AA-0x4001_01B4); X0 and X1 the same in both reads while halted; both moving after `go --both` | none: a reading of the new command |
| T2 | the timebases (`--tb`, Core0's less Core1's = skew): `halt --both` (h1), `go --both`, 1 s, `halt --both` (h2) | \|h2 - h1\| <= 200 ticks: both stop and start on the same Update-DR, and TB is frozen while halted (EDBCR0 DFT 00). Also: `status --both --tb` 1 s after h1 shows each core's TB within 50 of h1's | sequential halt (`halt`, then `halt --cpu 1`, h3 after `go --both`, 1 s): h3 below h2 by >= 100,000 (Core1 ran one command longer). Then `go --both`, 1 s, `halt --both` (h4): \|h4 - h3\| <= 200. Sequential go (`go`, `go --cpu 1`, 1 s, `halt --both`, h5): h5 above h4 by >= 100,000 |
| T3 | G7398: NCF 42 (NCF_S1 bit 10) after each halt order, a fresh boot each, 3 boots each: A `halt --both`; B `halt` then `halt --cpu 1`; C `halt --cpu 1` alone (session H's P44) | NCF 42 clear before any halt and after `status --both` (attaching to Core1's OnCE alone); set in all three orders once Core1 is halted, and still set after the cores run again. My guess is that no order avoids it: a halted Core1 is a 'disabled checker' however it got there. In B, with only Core0 halted, still clear. NCF 10/11 never set | C is H's result (set); A or B clear would be the finding |
| T4 | ERR009856: SWT_A and SWT_B on (unlocked, TO 0xFFFF_FFFF, CR 0xFF00_004B: ITR, oscillator clock, FRZ, WEN) with both cores halted, then an action, 3 s, both off (WEN 0) and SWT_CO read: ticks = 0xFFFF_FFFF - CO. All over Nexus. Two boot kinds, 3 boots each. S1: nothing; `step --both`; nothing; `step` (Core0 alone); nothing; `go --both` + `halt --both`, nothing; running. S2: nothing; `peek 0x40010200` (a stuffed load on halted Core0); nothing; `step --cpu 1` (Core1 alone); running | nothing: both < 400,000 ticks (10 ms at 40 MHz), FRZ. `step --both` (the sheet's workaround): both < 400,000. `step` of one core: both SWTs >= 50% of the window at 40 MHz (the erratum) | running (both cores, `go --both`): ticks / 40 MHz within [0.95 x the shortest window, 1.05 x the longest] (the crystal: 40 MHz, part file). Readings with no prediction: the `nothing` right after a one-core step (does it stay running?), and the stuffed load |
| T5 | Core1's tools (one boot): `pcfifo` and `pcfifo --cpu 1`; `profile --cpu 1 --samples 1000`; `count --cpu 1 --dac X1 --write --word X1 --seconds 1`; `count --cpu 1 --insns --word X1 --seconds 1` | Core0's FIFO all 0x4001_005C, Core1's all 0x4001_01AA. The profile only 0x4001_01AA, X1's rate during it >= 0.99 of before. Stores counted = X1's change exactly. Instructions within 3 of 3 x X1's change | `count --cpu 1 --dac X0 --write`: 0 (Core0's stores aren't Core1's), while X0 moves |

The board goes back to its stock image after (`e200 reset`), the flash untouched. SWT timeouts can't fire: TO
0xFFFF_FFFF at 40 MHz is 107 s and each SWT is on for under 10 s; with ITR the first timeout would only be an
interrupt.

## Added after run 1 (2026-12-05, before run 2): T6, ERR009856 with the SWTs started while the cores run

Run 1's SWTs counted at 16 MHz with both cores running (62.3M ticks in 3.76-4.13 s, the IRC, not the crystal: my
T4 control prediction was wrong), and a one-core step changed nothing: about 70 ticks, like doing nothing. But T4
turned the SWTs on while both cores were already halted. The sheet says the SWTs "start and then continue to run",
so T6 turns them on with both cores running, then halts both, then the action. Run by `nexus-err009856.sh`, 3 boots,
each going through every variant (`go --both`, SWTs on, `halt --both`, action, 3 s, SWTs off, CO read).

| # | Check | Prediction | Control |
|---|---|---|---|
| T6 | ticks against the host times: on (t0, the CR write), `halt --both` (t1), action, off (t2) | no action, and `step --both`: ticks <= 16.5 MHz x (t1 end - t0 start), the counters stopped at the halt. My guess after run 1 is that a one-core step (`step`, `step 10`, `step --cpu 1`) doesn't show the erratum here either: same bound | the same with no halt at all (both running throughout): ticks >= 15.5 MHz x (t2 start - t0 end) |
