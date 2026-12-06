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
