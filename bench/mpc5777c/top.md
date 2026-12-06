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


## Results (2026-12-06, `nexus-runs/top1-r1`, `top3-r1`, dory-probe d5af7a8)

Every command rc 0 apart from the two control reads on the stock image (T0, which bus-errored as one of my two
guesses). Same picture in all three boots.

| # | Got | Prediction |
|---|---|---|
| T0 | P104 halted in channel 3's thread: CSSR 0x0000_0008 (bit 3), CPSSR 0x0000_000E, IDLER 0x004D_F8EB; on the stock image both reads bus-error (RWCS 0x1000_0006) | held, so the offsets are right; stock is the bus error |
| T1 | Core0 0x0081_AB2E in 495, 496 and 495 of 500 (the rest 0x0081_1AB0, 0x0081_A914). Core1: 500 of 500 at **0x4001_01AA**. eTPU A "bus error", recorded and skipped | Core0 held. Core1 did NOT: see below |
| T2 | Core0 0x4001_005C 500/500, Core1 0x4001_01AA 500/500, each boot; X0/X1 moved (e.g. 0x80010 --> 0x3247BF); NCF_S1 0x800 before and after (43 only); eTPU A idle in 500/500 with IDLER counting (0x0062_D181 --> 0x019C_C901) | held |
| T3a | Core0: 0x4000_092C ~46%, 0x4000_0A84 ~24%, 0x4000_08EE ~18%, 0x4000_0A28 ~10%, 0x4000_0CC0 ~1%. Core1: 0x4000_0D3A ~36%, 0x4000_0D28 ~22%, 0x4000_0CD8 ~22%, 0x4000_0DD4 ~18%. Same order every boot | held: two disjoint sets |
| T3b | STAGE 2 before and after; STEPS0 0xC828 --> 0x2F634, STEPS1 0xCC2F --> 0x2FA42 (boot 1) over the ~5.4 s `top`; NCF_S1 0x800 before and after | held: nothing halted, NCF 42 never set |
| T3c | eTPU A readable and idle 500/500, IDLER counting | partly: not "as T1" (stock bus-errors, the module's off there); after `reset --halt` + `run-ram` it reads |

T1's Core1 is a finding against `top`: the stock image never starts Core1, it sits in reset (OSR 0x241), and the
OnCE still hands over its PC FIFO, which holds the last target from whatever ran before (dual-loop's 0x4001_01AA,
from the earlier runs this morning). So `top` showed a busy core that wasn't running. Fixed in the next commit:
a read with OSR RESET set isn't counted, `reset_reads` says how many, and the text says the core is held in
reset. Fake `e200z7-c1reset` (Core1 held) and golden `e200z7-top-c1reset` cover it. The same thing broke
gdb-flash.md F1 (the gdbserver couldn't halt a core in reset).

A sample of both cores and the three eTPU words takes about 11 ms at 5 MHz (500 in 5.4 s).

## T1r, pre-registered before it ran

T1 again with dory-probe 19f39c9 (`top1r.sh`, 3 boots: `reset`, sleep 1, `top --samples 500`, `status`):
Core1 `reads` 0 and `reset_reads` 500, no targets, and the text says it's held in reset; Core0 as T1.

### T1r results (2026-12-06, `nexus-runs/top1r-r1`, dory-probe 19f39c9): PASS

Three boots: Core0 0x0081_AB2E in 500 of 500; Core1 `reads` 0, `reset_reads` 500, no targets. Held.
