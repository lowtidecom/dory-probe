# MPC5777C-DEVB: `e200 top`, both cores and eTPU engine A sampled together (pre-registered 2026-12-06)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before it ran. N, third list, item 5. The coordinator asked for engine A's microPC beside the two PC FIFOs,
nothing halted. The microPC can't be had that way: MPC reads 0 unless the engine is halted (etpu-nexus.md, run 1's
`etpu status` on a running engine), and the eTPU's program trace only leaves by Nexus messages on the Aux port, which
the DEVB's JTAG-only wiring doesn't have. So `top` samples engine A's channel in service instead: ETPU_AB CSSR_ENG1
(0xC3FC_0290), CPSSR_ENG1 (0xC3FC_0280) and IDLER_ENG1 (0xC3FC_0068), read over Core0's Nexus. Those offsets are my
reading of RM §37 (the SVD has none of the global channel registers), so T0 checks them first.

Each sample: Core0's PC FIFO, the three eTPU words (Core0's Nexus), Core1's PC FIFO. `--probe 1C3EB85637B5D9F5
--tap-enable GP8 --khz 5000`, run by `top1.sh`.

| # | Check | Prediction | Control |
|---|---|---|---|
| T0 | the offsets: P104 (m77-etpu's probe, engine A halted inside channel 3's thread by `etpu halt`), then `nexus read` of 0xC3FC_0280 and 0xC3FC_0290 | CSSR has bit 3 set (channel 3 in service while halted in its thread), CPSSR whatever; neither read bus-errors | the same reads on the stock image (eTPU in MDIS): 0 or a bus error, I don't know which |
| T1 | the stock image, `top --samples 500`, 3 boots | Core0's newest target 0x0081_AB2E (the idle loop) in >= 95% of samples, as the soak; Core1 either has no PC FIFO (held in reset: the command says why and goes on) or one target; eTPU engine A "not read" or always idle (MDIS). `status --both` after: Core0 running, nothing halted | none |
| T2 | `dual-loop.bin` (both cores counting), `top --samples 500`, 3 boots | Core0 only 0x4001_005C, Core1 only 0x4001_01AA (their loop targets, nexus-two-core.md T5); X0 and X1 still moving after; NCF_S1 bit 10 not set by `top` (no Core1 halt) | the same image's `halt --cpu 1` (lockstep-guard runs: bit 10 set) |
| T3 | C's devb_dual (or devb_etpu), once C sends the image | each core's targets inside its own loop; with devb_etpu, engine A's CSSR showing the channel its microcode serves | none |

T3 is added to this file with C's image and command before it runs.
