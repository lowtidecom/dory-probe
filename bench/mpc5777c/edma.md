# `dory e200 edma`: the eDMA's channels and TCDs, read while it runs (MPC5777C-DEVB)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

N's fourth list, item 3. `dory e200 edma [--instance A|B] [--channel N,..] [--all]` reads an eDMA instance over
Core0's Nexus (nothing halted): CR, ES, the ERQ/EEI/INT/ERR/HRS sets, DCHPRI and all 64 TCDs, two block reads. It
shows the channels in use (a TCD that isn't all zero, or a request, interrupt or error bit) with each TCD decoded in
the view its bits pick, which is the Q7 business: word 2 is NBYTES_MLNO, MLOFFNO or MLOFFYES by CR.EMLM and the
SMLOE/DMLOE bits, and CITER/BITER are ELINKNO or ELINKYES by their own ELINK bit. Two extras I wanted while
reading H's P66: a word with SMLOE/DMLOE set while EMLM is off also gets "with it on: ..." (P66's G leaves exactly
that behind), and an ES with VLD clear but its fields kept says so rather than "no error". An ELINK mismatch between
CITER and BITER is flagged.

Bases are H's (eDMA_A 0xFFF4_4000, eDMA_B 0xFFF5_4000, used on silicon in P21-P25, P60, P66). The memory map table
in the extracted RM text reads a row late around there (eDMA_A at 0xFFF4_8000, ERM at 0xFFF6_4000), so I went with
the silicon; the part file's cite says so.

## Run E1, pre-registered before it ran

`edma1.sh`, 3 boots. H's P66 image (~/h-probe/p66.vle.bin, sha256 d0143446...b00f, run as H's hostrun did, stopping
at `done`), then `e200 edma --instance A` halted, H's block, `e200 go` (the core spins at `done`) and the same
read running. Then `e200 reset`, the stock image running, `e200 edma` on both instances.

Predictions, from H's P66 block of 2026-12-05 22:10 (the final TCD state after A-G):

| # | Prediction | Control |
|---|---|---|
| E1a | CR 0x0000_E400 (G put it back); ES 0x0000_0508 with VLD clear, shown as kept fields "[NCE] channel 5" | H's slot 81 (0x508) |
| E1b | channels 0-5 shown and nothing else; ERQ, INT, ERR and HRS empty | none |
| E1c | ch0: CITER/BITER ELINKYES linking ch1, BITER 4, CSR DONE MAJORELINK major link ch1 (0x01A0) | slot 22 0x8204_01A0 |
| E1d | ch1: CITER 4, DADDR 0x4007_F190 | slots 20, 21 |
| E1e | ch2: SADDR 0x4007_F030, DADDR 0x4007_F290, CSR DONE | slots 38-40 |
| E1f | ch3: CSR DONE ESG, next TCD 0x4007_F408 (the unaligned one) | slot 52 0x0001_0090 |
| E1g | ch4: ELINK MISMATCH (CITER ELINK on, BITER off), BITER 4, CSR 0 | slot 57 0x0004_0000 |
| E1h | ch5: DADDR 0x4007_F318, CSR 0, CITER 2 / BITER 3, NBYTES_MLNO 0x4000_4008 with "with it on: 8 MLOFF +16 on dst" | slots 61, 62 |
| E1i | the running read the same as the halted one, word for word in the JSON | E1a-h |
| E1j | stock: not predicted, an observation (I don't know whether the stock image uses the eDMA) | none |
| E1k | every command rc 0, OSR 0x201 at the end | none |

## Run E1 results

39 commands, all rc 0, 3 boots (nexus-runs/e1 on bench-d9, ~/dory-n20, dory 72a2c04). The three boots read the
same, and in each boot the running read was the same JSON as the halted one (E1i passes 3/3).

| # | Result |
|---|---|
| E1a | passes: CR 0xE400, ES 0x508 shown as "no error since the last clear; the fields still read [NCE] channel 5" |
| E1b | passes: channels 0-5 and no others, ERQ/INT/ERR/HRS empty |
| E1c | half: ch0 is CITER/BITER ELINKYES to ch1, BITER 4, major link ch1, but CSR 0x0120 (MAJORELINK) with no DONE |
| E1d | passes: ch1 CITER 4 (BITER 8), DADDR 0x4007_F190 |
| E1e | half: SADDR 0x4007_F030 and DADDR 0x4007_F290 as predicted, CSR 0 with no DONE |
| E1f | half: ESG, next TCD 0x4007_F408, no DONE; and DADDR is 0x800F_E618 (below) |
| E1g | passes: ELINK MISMATCH, BITER 4, CSR 0; CITER 3 (link ch5), so one minor loop ran, as P78 found |
| E1h | passes as written: DADDR 0x4007_F318, CSR 0, CITER 2 / BITER 3, NBYTES_MLNO 0x4000_4008 = 1073758216 with "with it on: 8 MLOFF +16 on dst" |
| E1k | passes: OSR 0x201 at each boot's end |

The three missing DONEs are my prediction, not the tool: I took them from H's slots 22, 40 and 52, which P66 reads
in the middle of its run, and P66 writes CDNE (`e_stb r3, 0x1F(r20)`) in five places after those. I should have
predicted from the end state only.

ch3's DADDR is worth a line. E's TCD had DADDR 0x4007_F200 and DLASTSGA 0x4007_F408 (not 32-byte aligned, the
SGE case). 0x4007_F210 (after the 4 words) + 0x4007_F408 = 0x800F_E618 exactly, so when the scatter/gather load
was refused with SGE, the engine wrote DADDR back as if DLAST_SGA were a plain DLAST adjustment. I don't see the RM
saying what DADDR holds after an SGE. It doesn't matter much (the channel stopped with an error), but a handler
that restarts the channel from its TCD would start writing at 0x800F_E618. For H to look at, not a finding yet.

H confirmed it on silicon as G7627 (P183, dulse-bench 143016a5e, 3/3 on two runs): with ESG and an unaligned
DLAST_SGA the copy still runs and DONE sets, and DADDR comes back as the end address plus DLAST_SGA every time
(0x10 gives end + 0x10, 0xFFFF_FFF0 gives end - 0x10). The control (ESG 0, DLAST 0x10) lands on the same address
with no error.

E1j, the stock image (not predicted): eDMA_A has CR.EMLM set, and two channels in use, every boot the same:
- ch0: 0x4000_11B4 -> 0xFFF8_0010, 4 bytes a request, 512 iterations, DREQ and INTMAJOR, no ERQ left (it ran to the
  end and DREQ cleared its request). 0xFFF8_0010 is eQADC_A's CFPR0 (the map table in the RM text is a row late
  here too: it prints eQADC_A at 0xFFF8_4000), so that's 512 ADC commands pushed into command FIFO 0.
- ch3: 0xFFF8_0036 -> 0x4000_19B4, 16-bit, 512 iterations, INTMAJOR, ERQ on: results popped from RFPR1's low half.
- eDMA_B: nothing in use.
So with EMLM on in the stock image, anyone reading its TCD word 2 with EMLM assumed off gets the wrong numbers
(both channels are MLOFFNO, so here they'd agree, by luck).
