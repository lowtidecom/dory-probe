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
