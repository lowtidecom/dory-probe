# Boot writes to the safety and clock blocks (MPC5777C-DEVB, stock image)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

N's eighth list, item 1. Every store the stock image makes to FCCU, SWT_A/B, the SIU's clock registers, PLLDIG, the
CMUs and ERM between the BAM handing over and the main loop, with the PC and value, against what dulse's walk says
writes them.

How: `dory e200 capture LO --end HI` puts DAC1 and DAC2 into range mode (DBCR2 DAC12M 0b10, LO <= EA < HI) and
records r0-r31 and the 8 bytes before the pc at each hit. `bw-score.py` then finds the store that ends at the pc
(dulsec's VLE disassembler), works out its address and value from the registers, and names the register from the
SVD. One range a boot, as there's only the one DAC pair: `reset --halt --entry` (the BAM has run, stopped on the
image's first instruction, its own SWT and MMU settings), then capture until 3 s go by with no store (`--quiet`),
at most 200 hits. Each hit halts Core0 (debug freeze), so timing in the boot is off but the order of the stores
isn't. Core1 stays in reset, as the stock image leaves it, so NCF 42 doesn't come into it.

## Run BW1, pre-registered (bw1.sh, 3 boots a range, plus controls)

Controls first, on dual-loop.bin:
- C-in: range 0x4001_0200-0x4001_0204 holds Core0's X0 store (`e_stw r3,0(r4)` at 0x4001_0060). Prediction: 5 hits,
  pc 0x4001_0064, decoded to [0x4001_0200]. If the pc isn't after the store, the scorer's 'ends at the pc' is wrong
  and I'll fix that before reading anything else.
- C-out: range 0x4001_0204-0x4001_0208, which no Core0 store goes to (X1 at 0x208 is Core1's). Prediction: 0 hits.

The walk: cov/stock2-walk.json, C's 9a467c67 with DULSE_WALK_BUDGET=300000 (it ended on its budget, 77 stores it
couldn't place). Its write sites in these blocks: SWT_B SR x2 and CR (0x0080_04EA-04FE, reached), CMU_0 CSR and ISR,
PLLDIG PLL0CR/PLL0DV/PLL1CR/PLL1DV/PLL1FD/PLL1FM, SIU SYSDIV (3 reached), HLT1/HLT2 (one each reached), and a long
unreached tail of SYSDIV/HLT/ECCR/xCLKCFG stores (a switch, by the look of it). Nothing for FCCU, ERM or SWT_A.

Predictions:
- SWT: the three SWT_B stores the walk has. Nothing else would surprise me more than a SWT_A store.
- PLLDIG, SIUCLK, CMU: the reached sites above, maybe a few of the unreached ones (the walk's budget cut it off).
- FCCU and ERM: the walk says nothing writes them. I don't know if that's so; if the boot writes either, that's
  the finding for C.
- The same list on all 3 boots.

A store the board makes at a pc the walk has no site for is a 'walk misses it'. A reached site the board never
stores from is a 'walk predicts it, never happens'. I'll redo the comparison against the full-budget walk once it
ends (item 3), since this one stopped early.

## BW1 results (~/dory-n31 467d963, nexus-runs/bw1, all rc 0, stock at the end OSR 0x201)

Controls: C-in 5 hits 3/3, each pc 0x4001_0064 with the code before it `e_addi r3,r3,1; e_stw r3,0(r4)` and
r4 = 0x4001_0200, so the pc is the one after the store and the scorer's reading of it holds. C-out 0 hits 3/3.

| Range | Stores a boot | Same on 3 boots | Against the walk (300 k budget) |
|---|---|---|---|
| FCCU | 0 | yes | the walk has none: agrees |
| ERM | 0 | yes | the walk has none: agrees |
| SWT_A/B | 6: SR 0xC520, SR 0xD928, CR 0xFF00_010A on SWT_B, then the same three on SWT_A, from 0x0080_04EA/04F2/04FE | yes | the pcs are walk sites, but the sites name SWT_B only |
| SIU clocks | 60 (SYSDIV 0x10 --> 0x0400_3110, HLT1/HLT2 bit by bit, ECCR, xCLKCFG) | yes | every pc a walk site; 55 of them the walk marks unreached (its budget) |
| PLLDIG | 8 (PLL0/PLL1 CR off, DV, FD, FM, CR 0x300) | yes | all 8 sites, reached |
| CMU | 18: CSR 0 and ISR 0xF on CMU_0 to CMU_8, from 0x0081_3800/3804 | yes | the pcs are walk sites, but the sites name CMU_0 only |

Of the walk's 89 write sites in these blocks, 73 ran. None it calls reached went unused. The 16 that never ran are
all ones it calls unreached (14 SYSDIV and 2 LFCLKCFG stores in a switch the stock clock set-up doesn't take). No
store came from a pc the walk doesn't have.

So the walk misses no store site here, and its one real gap is in how it reports them: `coverage.sites` carries one
register per pc. The SWT routine runs twice (SWT_B, then SWT_A), and the CMU set-up is a loop over the nine CMUs, but
the sites list only the first instance. The walk does know about the rest: `peripherals_touched` has SWT_A and
CMU_1-8. That's G7880, sent to C. The 55 'unreached' that ran are the budget's doing, which the full walk (item 3)
should settle. I'll redo this comparison against it then.

### Rerun against C's G7880 fix (2026-12-06 ~13:00)

C fixed G7880 on dulse dev ee48ed17 (m77-core bbc3633b): `coverage.sites` is now keyed by (pc, register). I walked
the same devb-stock2.elf again with that build (m77-core f20e56cd, which has it), DULSE_WALK_BUDGET=300000, as
cov/stock2-walk-g7880.json, and scored the same BW1 captures with it (nexus-runs/bw1/score-walk300k-g7880.txt).

All 92 distinct (store pc, register) pairs the boot makes are now sites, with nothing left as 'walk has this pc for
another register': SWT_A.SR/CR sit next to SWT_B's at 0x0080_04EA/04F2/04FE, and CMU_0 to CMU_8 at
0x0081_3800/3804. Of the 108 write sites in these blocks, 92 ran, every site the walk calls reached ran, and the
same 55 marked unreached ran (still the budget). So G7880 is fixed as far as this image shows.
