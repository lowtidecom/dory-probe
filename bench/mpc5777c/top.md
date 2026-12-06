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

T3, added before it ran: C sent devb_dual, but it's over in under a second and then both cores sit in `loop
forever`, so C pointed me at their S6r1 image (`m77-core-scratch/sd/s6r1.bin`, ran 3 x 10 min clean): both
cores run forever, Core1 in lockstep with NCF 42 enabled (alarm only), posting to a SEMA4-guarded mailbox. STEPS0
0x4004_0010 (Core0, about 19,000/s), STEPS1 0x4004_0014, STAGE 0x4004_0100 (2 = running). `top3.sh`, 3 boots:
`reset --halt`, `run-ram s6r1.bin --at 0x40000000 --swt-off`, sleep 2, read STAGE/STEPS, OP10 + NCF_S0/S1,
`top --samples 500`, read STAGE/STEPS and NCF again, then `reset`. Nothing in it halts Core1.

| # | Check | Prediction | Control |
|---|---|---|---|
| T3a | `top` on two busy cores | both cores sampled (no error for Core1); Core0's and Core1's targets are two different address sets inside the image (0x4000_0000 up), several targets each, not one idle-loop address | T1's stock run: Core1 in reset, Core0 one idle loop |
| T3b | nothing halted | STAGE still 2 after; STEPS0 and STEPS1 both moved over the `top` run; NCF_S1 bit 10 (NCF 42) not set after (a Core1 halt would set it, G7398) | the reads before `top` |
| T3c | eTPU A | idle (S6r1 doesn't start the eTPU): CSSR/IDLER as T1 | T1 |

