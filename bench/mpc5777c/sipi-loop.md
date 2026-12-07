# MPC5777C-DEVB: SIPI over LFAST's internal loopback, bench checks (pre-registered 2026-12-05)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of it ran. m77-sipi-1 (results/mpc5777c-model-2026-12/QUESTIONS.md in dulse-bench) asks whether
SIPI_CSR3's RAR and ACKR are w1c: the RM Rev. 8 figure for CSR3 (§44.16.23) has no w1c marks, where CSR0-2's do.
It waited on a link partner, but LFAST has a Tx loopback "without automatic frame generation" (TMCR LPMOD 010,
§45.8.7.1.3) that sends the Tx data straight back into its own Rx inside the chip, bypassing the pads, with "all frames
and error flags decoded". So the SIPI can be its own target: an ID request should come back with an answer, a write
request with an acknowledge.

Same board and wiring as the other Nexus checks (J115 + JCOMP on GP8). Every command is `dory e200 ...
--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000`. No program: Core0 sits halted at its reset entry (`e200
reset --halt`) and everything is a Nexus read or write. Run by `sipi-loop.sh`, scored by `sipi-loop-score.py`.

Bases: the RM's memory map has printed every module I've checked so far one row off, so the script finds them by
fingerprint first, trying the printed base and a row either side. SIPI: CTOR0 (+0x10) 0x0000_00FF and MAXCR (+0xA4)
0xFFFF_FFFC (reset values), printed at 0xFFE7_0000. LFAST: SLCR (+0x18) 0x1201_5F02 and PLLCR (+0x3C) 0x0000_005C,
printed at 0xFFFD_8000. No match, no run.

The set-up, each boot (bit positions from the field tables, which are the readable part of the extracted text):

- SIU_LFCLKCFG (0xC3F9_09C8) = 1: the XOSC (40 MHz) / 2, so 20 MHz into LFAST. Low speed uses it directly (§19.9.3),
  no LFAST PLL.
- LFAST_MCR: MSEN (master), DATAEN, then DRFEN, then RXEN + TXEN; TMCR LPMOD 010 with LPON 0; then TXARBD 0.
- SIPI_MCR: MOEN, then INIT; CCR0 and CCR3 = CHEN + WL 32-bit (0xA0); then MOEN + TEN with INIT clear. PRSCLR is kept
  at whatever the reset value reads.
- The target word is 0x4001_0300 in SRAM, written 0x1111_1111 over Nexus first.

| # | Check | Prediction | Control |
|---|---|---|---|
| C1 | ID request on channel 3 (CCR3 IDT, then CAR3 written) with LPON 0 | nothing comes back: CSR3 RAR 0, CDR3 not the ID, SIPI_ERR TOE3 (0x0400_0000) set within 0.3 s (CTOR 0xFF x prescaler 64 at the system clock is well under 1 ms) | none: this is the control for T1-T3 |
| T1 | TMCR LPON 1, then the same ID request | CSR3 RAR (0x80) set, CDR3 = 0x1837_701D (§44.1.1: the SIPI chip ID is the JTAG ID, which this board reads as 0x1837_701D), TOE3 clear. Then CSR3 written 0x80: my guess is RAR clears (w1c like CSR0-2, the figure just lost its marks), but either reading answers m77-sipi-1 | C1 |
| T2 | write request on channel 3: CCR3 WRT, CDR3 0xC0DE_0003, CAR3 0x4001_0300 | CSR3 ACKR (0x08) set, 0x4001_0300 reads 0xC0DE_0003. Then CSR3 written 0x08: ACKR clears (same guess) | C1 |
| T3 | read request on channel 3 at 0x4001_0300 (CDR3 zeroed first) | RAR set, CDR3 = 0xC0DE_0003. CSR3 written 0x88 clears both (same guess) | C1 |
| K | channel 0, whose figure does show w1c: an ID request, CSR0 written 0x80; a write request (0xC0DE_0000), CSR0 written 0x08 | RAR, then ACKR set, each clear after its write, the word reads 0xC0DE_0000 | the figure itself: if K's bits don't clear either, CSR0-3 all behave the same and the figure's w1c marks are what's wrong |

Three boots (B1-B3). A pass needs all three to agree. Also recorded with no prediction: SIU_HLT2 at 0xC3F9_09BC (SIPI/LFAST clock halt, bit 16,
expected 0 after reset), LFAST GSR and DFSR after each transfer, SIPI_SR, and the CSR3 TID field across transfers
(the RM says TID is random; three boots give a few samples).

Nothing here touches flash, the pads (PCR208/209 stay as they are) or any lock. The board goes back to its stock image
after (`e200 reset`).

## Added after run 1 (2026-12-05, before run 2): fingerprint after a reset

Run 1 stopped at the fingerprint: every SIPI candidate gave a bus error and no LFAST candidate matched. The stock
image halts both clocks: SIU_HLT2 read 0x8000_E333 with it running (bit 16 SIPI/LFAST and bit 0 FEC among them,
HLTACK2 the same), and SIU_LFCLKCFG 0x2000 (LFCLKSEL 10, the PLL's peripheral clock). The script ran the fingerprint
before its first `reset --halt`. Run 2 does `reset --halt` first and records SIU_HLT2 there. Nothing else changes and
no prediction moves.

## Run 2 (2026-12-05, `nexus-runs/sipi-r2`): 7 pass, 9 fail, and m77-sipi-1 answered

Bases by fingerprint: SIPI at 0xFFE6_C000 (one row above where the map prints it, like the others), LFAST at its
printed 0xFFFD_8000. SIU_HLT2 0 after the reset. The loopback works: every transfer came back.

| # | Result, all three boots the same |
|---|---|
| C1 | PASS: loopback off, CSR3 0x10 (TID 1 only), CDR3 0, SIPI_ERR 0x0400_0000 (TOE3), and SIPI_ERR is w1c (0 after writing ones) |
| T1 | FAIL on the ID only: RAR set (CSR3 0xA0, TID 2), no error, but CDR3 = 0x0837_701D. The JTAG IDCODE is 0x1837_701D, so the SIPI chip ID is the JTAG ID with the version nibble 0, not the JTAG ID as §44.1.1 says. Writing 0x80 cleared RAR (0xA0 -> 0x20) |
| T2 | PASS: ACKR set (0x38, TID 3), 0x4001_0300 = 0xC0DE_0003. Writing 0x08 cleared ACKR (0x38 -> 0x30) |
| T3 | FAIL: RAR set (0xC0, TID 4) with no error, but CDR3 read 0, not 0xC0DE_0003. Writing 0x88 cleared RAR |
| K | FAIL on the ID only (0x0837_701D on channel 0 too). Channel 0's RAR and ACKR cleared on writing 1, and its write landed (0xC0DE_0000) |
| m77-sipi-1 | PASS: CSR3's RAR and ACKR are w1c, the same as CSR0's. The CSR3 figure has lost its w1c marks |

TID counted up by one per transfer (1, 2, 3, 4 on channel 3, then 5, 6 on channel 0) in every boot, so "a random
number" in the CSR3 description isn't what this part does: it's a shared counter.

## Added after run 2 (before run 3): where does a read answer's data go? (`sipi-read.sh`)

T3's answer set RAR with CDR3 left at 0, which I had zeroed just before. Run 3 presets the data register to
0xDEADBEEF before each read request, with the same set-up and the loopback on, three boots (R1-R3):

| # | Read request | Prediction |
|---|---|---|
| a | channel 3, 0x4001_0300 (0x1111_1111, written over Nexus) | RAR set. My guess: CDR3 changes from 0xDEADBEEF to 0 (the answer is written, with 0 in it), not to 0x1111_1111 |
| b | channel 3, 0x4001_0304 (0x1234_5678) | the same as a, whatever a shows |
| c | channel 3, 0x0080_0000 (the flash RCHW, read over Nexus beside it) | the same as a |
| d | channel 3, 0xC3F9_0004 (SIU MIDR1, read over Nexus beside it) | the same as a |
| e | channel 0, 0x4001_0304 | the same as a, so it's not a channel 3 thing |

If CDR3 keeps 0xDEADBEEF, the answer isn't written to CDRn at all; if it holds the real word, run 2's T3 was my own
zeroing racing something, and I'd say so. All three boots must agree.

## Run 3 (2026-12-05, `nexus-runs/sipi-r3`): my guess was wrong

All five read requests, in all three boots, set RAR with no error and put the real word in the data register: a
0x1111_1111, b 0x1234_5678, c 0x015A_0000 (the flash RCHW, the same as Nexus reads), d 0x5777_E010 (SIU MIDR1), e
0x1234_5678 on channel 0. TID went 1-5 across them again. So a read answer does land in CDRn, and run 2's T3 zero
needs another explanation. The one difference I can see: T3 was a read straight after a SIPI write on the same
channel.

## Added after run 3 (before run 4): a read right after a write (`sipi-order.sh`)

Same set-up, loopback on, three boots (O1-O3), each data register preset to 0xDEADBEEF before a read:

| # | Step | Prediction |
|---|---|---|
| a | read 0x4001_0300 on channel 3 | 0x1111_1111 (run 3) |
| b | write 0xC0DE_0003 there on channel 3 | ACKR, the word reads 0xC0DE_0003 over Nexus (run 2) |
| c | read it on channel 3 | 0 (run 2's T3 again): the first read after a write returns 0 |
| d | read it on channel 3 again | 0xC0DE_0003 |
| e, f | write 0xC0DE_0005 on channel 3, then read on channel 0 | 0xC0DE_0005 (a guess: the effect is per channel) |
| g | read it on channel 3 | 0xC0DE_0005 |
| h | 0x2222_2222 written over Nexus, then read on channel 3 | 0x2222_2222 |

## Run 4 (2026-12-05, `nexus-runs/sipi-r4`): a read after a write is fine

All three boots: a 0x1111_1111, b ACKR and 0xC0DE_0003 over Nexus, c 0xC0DE_0003 (not 0: my prediction was wrong), d
0xC0DE_0003, f 0xC0DE_0005 on channel 0, g 0xC0DE_0005, h 0x2222_2222. No SIPI_ERR bit anywhere. The TID went 1, 2,
3, 4, 5, 6, 7, then 0 for h: a 3-bit counter shared by both channels.

## Added after run 4 (before run 5): run 2's order again, and an ID request then a read (`sipi-idread.sh`)

P1-P3 repeat run 2's C1, T1, T2, T3 exactly (the same script lines), except that T3 presets CDR3 to 0xDEADBEEF, not
0. Q1-Q3 are an ID request on channel 3, then two reads of 0x4001_0300 (0x1111_1111) on channel 3. Fresh set-up for
each.

| # | Prediction |
|---|---|
| P T3 | my guess: CDR3 keeps 0xDEADBEEF, i.e. in run 2 the answer set RAR without writing CDR3. If it reads 0 the answer carried 0; if 0xC0DE_0003, run 2 doesn't repeat |
| Q b | 0x1111_1111: the ID request isn't what does it. If b is wrong and c right, it's the first read after an ID request |

## Run 5 (2026-12-05, `nexus-runs/sipi-r5`): run 2 repeats

P1-P3: C1, T1, T2 as in run 2 (TOE3, then the ID 0x0837_701D, then ACKR and 0xC0DE_0003), and T3 set RAR (0xC0, TID 4)
with no error while CDR3 kept its 0xDEADBEEF, in all three. So in that order a read answer sets RAR without writing
the data register; my guess was right. Q1-Q3: an ID request, then two reads, all correct (0x0837_701D,
0x1111_1111, 0x1111_1111).

## Added after run 5 (before run 6): the timeout, or the ACKR-only clear? (`sipi-split.sh`)

What run 2's order has that runs 3, 4 and Q don't: C1's ID request that timed out (loopback off) with its TOE3 then
cleared, and T2's ACKR cleared by writing 0x08 alone (the others wrote 0xF8). Three boots each:

| # | Steps | Prediction |
|---|---|---|
| V | the timed-out ID request, TOE3 cleared, loopback on, two reads of 0x4001_0300 (0x1111_1111) | my guess: the timeout is it. The first read sets RAR with CDR3 left at 0xDEADBEEF; the second I can't call |
| W | no timeout: an ID request, a write of 0xC0DE_0003 with ACKR cleared by 0x08 alone, two reads | both reads 0xC0DE_0003 |

## Run 6 (2026-12-05, `nexus-runs/sipi-r6`): neither on its own

V1-V3: the timed-out ID request (CSR3 0x10, TOE3), then both reads correct (0x1111_1111, RAR, TIDs 2 and 3). My
guess was wrong. W1-W3: ID 0x0837_701D, the write with ACKR cleared by 0x08 alone, then both reads correct
(0xC0DE_0003, TIDs 3 and 4). So the lost read answer needs run 2's whole order: a timed-out request, then an ID
request, a write and a read (TIDs 1-4), with RAR and ACKR each cleared alone. It came out the same in six boots
(runs 2 and 5); runs 3, 4, 6 and Q never lost one. I've stopped narrowing it there.

Where this leaves the model (m77-sipi-1 and around it):
- SIPI_CSR3 RAR and ACKR are w1c, like CSR0-2; SIPI_ERR is w1c too.
- The SIPI chip ID answer is 0x0837_701D: the JTAG IDCODE (0x1837_701D) with the version nibble 0.
- TID is a 3-bit counter shared by all channels (1, 2, ... 7, 0), not random.
- SIPI is at 0xFFE6_C000, LFAST at 0xFFFD_8000. The stock image halts both through SIU_HLT2 bit 16.
- In one reproducible order a read answer sets RAR, with no SIPI_ERR bit, without writing CDRn. (WITHDRAWN 2026-12-06:
  a scoring mistake, see run 14.)

## Added after run 6 (before run 7): one change at a time from run 5's P (`sipi-min.sh`)

Coordinator's ask: the minimal sequence. V and W each changed more than one thing from P. W's ID request cleared
RAR with 0xF8 (P's T1 writes 0x80 alone), as well as having no timeout. So this time it's P (C1 timed out, loopback
on, T1 ID with RAR cleared by 0x80, T2 write with ACKR cleared by 0x08, T3 read) with one change per arm, three
boots each, and a second read (T4) after T3 in every arm, CDR3 preset to 0xDEADBEEF before each read.

| arm | change from P | Prediction (T3; T4) |
|---|---|---|
| A | none (control) | T3 RAR with CDR3 0xDEADBEEF (lost, as in runs 2 and 5); T4: my guess correct (0xC0DE_0003) |
| B | no T2 (so the word is 0x1111_1111) | my guess: correct. I think the write is part of it |
| C | no T1 | no guess, a coin toss |
| D | T1's RAR cleared with 0xF8 | my guess: lost (I don't think the clear value matters) |
| E | T2's ACKR cleared with 0xF8 | lost, same reason |

## Run 7 (2026-12-06, `nexus-runs/sipi-r7`): every read lost, in every arm

All 15 boots: C1 timed out (CSR3 0x10), T1's ID came back right (0x0837_701D), T2's write landed (0xC0DE_0003 over
Nexus, ACKR), and then T3 AND T4 both set RAR (TIDs 4 and 5 in A, D, E; 3 and 4 in B, C) with CDR3 left at
0xDEADBEEF and SIPI_ERR 0. So B (no write) and C (no ID) lose their reads too, and so does T4, which I'd guessed
would be correct. The clear values (D, E) don't matter, as guessed. B and C were wrong guesses.

Against run 6's V (timeout, then two reads straight away, both correct) and W and Q (no timeout, ID and/or write,
then reads, correct): the timeout alone doesn't do it, and the ID or the write alone doesn't either. A timed-out
request, then any answered ID or write request, and from then on every read answer on channel 3 sets RAR without
writing CDR3.

## Added after run 7 (before run 8): what survives it (`sipi-after.sh`)

All arms start like run 7's (set-up, C1 timed out, loopback on). Each read presets its own CDR to 0xDEADBEEF and
the other channel's to 0xFEEDFACE, and reads both back, so an answer that lands in the wrong channel shows.

| arm | after C1 | Prediction |
|---|---|---|
| F | read (r0), ID, read (r1), read (r2) | r0 correct (as V). My guess: r1, r2 lost, i.e. what matters is an answered ID/write after the timeout, not what came first |
| G | ID, read on channel 0 (r1), read on 3 (r2), read on 0 (r3) | no guess on channel 0; r2 lost. CDR0 not written by a channel 3 answer (0xFEEDFACE kept) |
| H | ID, read (r1), SIPI INIT and back to normal mode, read (r2), read (r3) | r1 lost; my guess: the re-init clears it and r2, r3 are correct |

## Run 8 (2026-12-06, `nexus-runs/sipi-r8`): all correct, which undoes run 7's reading

All 9 boots, every read correct (0x1111_1111, RAR, no error, the other channel's CDR kept 0xFEEDFACE), on channel 0
and 3, before and after the ID request. That includes H's r1, which is run 7's B (timeout, ID, read) and was lost
there 3 of 3. So F's and H's guesses were wrong, and "any answered request after a timeout" is wrong too.

What differs is my helpers. Run 7's T1 and T2 were run 2's lines, which read more than `iq`/`rq2` do: T1 reads
SIPI_ERR, LFAST GSR and DFSR, and CSR3 again after its w1c; T2 reads SIPI_ERR, the target word over Nexus, and CSR3
again after its w1c. One of those reads is what does it, I think.

## Added after run 8 (before run 9): which of the extra reads (`sipi-k.sh`)

Set-up, C1 timed out, loopback on, `iq` (as run 8, clean), then ONE extra read, then two reads (r1, r2) with `rq2`.

| arm | extra read | Prediction |
|---|---|---|
| K1 | CSR3, after the ID's w1c | my guess: this one (it's in T1, T2 and T3, and not in `iq`/`rq2`); r1 and r2 lost |
| K2 | SIPI_ERR | correct (`rq2` reads it every time in run 8) |
| K3 | LFAST GSR, DFSR | correct |
| K4 | the target word, Nexus | correct |

## Run 9 (2026-12-06, `nexus-runs/sipi-r9`): none of them

All 12 boots correct: r1 and r2 0x1111_1111 with RAR, after the CSR3 re-read (it reads 0x20 after the w1c, TID 2
with RAR and ACKR gone), SIPI_ERR (0), LFAST GSR and DFSR (0x8004_0000, 0), or the word over Nexus. My K1 guess was
wrong, the other three right.

So it isn't the extra reads either. What's left between run 7's lost reads and run 8/9's good ones is the read
helper itself: run 7's T3 touches only channel 3. `rq2` also writes CDR0 (the 0xFEEDFACE preset) and reads CDR0 and
CSR0. Maybe the lost answers went to channel 0 all along, or a CDR0 write puts something right.

## Added after run 9 (before run 10): channel 0 untouched (`sipi-ch0.sh`)

`rq3` is `rq2` with no CDR0 write: CDR0 only read, before the request and after. L: C1 timed out, loopback on, `iq`,
then rq3 (r1), rq3 (r2), rq2 (r3), rq3 (r4). M: the same without C1 (control).

| # | Prediction |
|---|---|
| L r1, r2 | my guess: lost (RAR, CDR3 0xDEADBEEF), and CDR0 unchanged by them (whatever it held from reset) |
| L r3 | correct, as in runs 8 and 9 |
| L r4 | no guess (if the CDR0 write fixes it for good, correct) |
| M | all correct |

## Run 10 (2026-12-06, `nexus-runs/sipi-r10`): channel 0 isn't it

L and M alike, all 6 boots: every read correct, rq3 or rq2, with or without the timeout. CDR0 read 0 until rq2 wrote
0xFEEDFACE, and no channel 3 answer touched it. So my L r1/r2 guess was wrong; M as predicted.

Run 7's B lost its reads with the same C1, an ID request and two reads, and runs 8-10 never have. Looking at run 7's
T1 again against `iq`: it reads SIPI_ERR, LFAST GSR and DFSR while RAR is still set, BEFORE the w1c, then CSR3
after it. Run 9 only tried those reads after the clear. So maybe it's what happens while the answer sits unacked.

## Added after run 10 (before run 11): T1 varied, the rest as run 7's B (`sipi-hold.sh`)

C1 timed out, loopback on, T1 (ID), T3 and T4 (reads), the lines of run 7's arm B, except T1:

| arm | T1 between the CDR3 read and the w1c (0x80) | Prediction |
|---|---|---|
| N0 | SIPI_ERR, GSR, DFSR, and CSR3 after (run 7's B, the control) | T3, T4 lost |
| N1 | SIPI_ERR, and CSR3 after | my guess: lost (I think it's the time RAR stays set, not which register) |
| N2 | a 0.6 s sleep, nothing read | lost, same reason |
| N3 | nothing | correct (as `iq`) |

## Run 11 (2026-12-06, `nexus-runs/sipi-r11`): T1 doesn't matter

All 12 boots lost T3 and T4 (RAR, TIDs 3 and 4, CDR3 0xDEADBEEF, no error), N3 included, where T1 is `iq` but for
its 0x80 clear (and run 7's D already showed the clear value doesn't matter). N0 as predicted; N1 and N2 lost as
guessed, but for the wrong reason, since N3 was lost too.

So the difference with runs 8-10 is in the read, not before it. Run 7's T3 (and run 6's `rq`) write the CDR3 preset
and then CAR, nothing in between. `rq2` and `rq3` access CDR0 between the two (a write, or a read), and those reads
were never lost.

## Added after run 11 (before run 12): between the preset and CAR (`sipi-pre.sh`)

C1 timed out, loopback on, `iq`, then two reads (r1, r2) with `ro`, which is `rq` with one thing varied between the
CDR3 preset and the CAR write:

| arm | between preset and CAR | Prediction |
|---|---|---|
| O1 | nothing (as `rq`, T3) | lost |
| O2 | 0.3 s sleep | my guess: lost (I think it's an access, not time) |
| O3 | a CSR3 read | correct |
| O4 | no preset at all (CDR3 holds the ID answer, 0x0837_701D) | no guess |

## Run 12 (2026-12-06, `nexus-runs/sipi-r12`): all correct, O1 included

All 12 boots correct, both reads (0x1111_1111, TIDs 3 and 4), whatever was between the preset and CAR, and with no
preset at all. So O1 (`ro` with nothing between, which is run 11's N3 step for step) was correct where N3 was lost:
my O1 guess was wrong, O2 right for the wrong reason, O3 right.

N3 and O1 differ in one thing only: the CSR3 w1c values. N3's ID was cleared with 0x80 (RAR alone) and its read with
0x88; O1's (`iq`, `ro`) with 0xF8, which also writes ones to TID (0x70). Every lost arm so far has at least one CSR3
w1c of RAR or ACKR alone (0x80, 0x08, 0x88) after the timeout. Run 7's D and E each kept one, and runs 6's W (0x08,
no timeout) wasn't lost.

## Added after run 12 (before run 13): the w1c value (`sipi-w1c.sh`)

Two reads with `ro` (0xF8 clears) after:

| arm | before the reads | Prediction |
|---|---|---|
| P1 | C1 timed out, loopback on, ID cleared with 0x80 (`iq80`) | lost |
| P2 | C1 timed out, loopback on, ID cleared with 0xF8 (`iq`) | correct (O1 again) |
| P3 | no C1, loopback on, `iq80` | correct |
| P4 | C1 timed out, loopback on, a bare CSR3 write of 0x80 (nothing pending) | my guess: lost (it's the write with TID 0, not the ID) |
| P5 | no C1, loopback on, the same bare write | correct |

## Run 13 (2026-12-06, `nexus-runs/sipi-r13`): all correct again, and that doesn't add up

All 15 boots correct, both reads, P1 and P4 included. So my P1 and P4 guesses were wrong.

But P1 and run 11's N3 send the same commands. I replayed both scripts against a stub `dory` that logs its arguments
(timing aside): N3a and P1a are identical up to and including the read that came back lost in N3. They only differ
after it, in the w1c value (0x88 vs 0xF8) and a CSR3 read. Those can't reach back. So the lost read isn't decided by
the sequence I send, at least not alone. Each run so far came out all lost (2, 5's P, 7, 11) or all correct (3, 4, 5's
Q, 6, 8, 9, 10, 12, 13), and the start-of-boot reads (SIU_HLT2, LFCLKCFG, LFAST MCR, SIPI MCR, GSR, CSR3, ERR) are the
same in every boot of every run.

## Added after run 13 (before run 14): runs 11 and 13 again, back to back (`sipi-hold.sh` then `sipi-w1c.sh`)

One lock hold, no other session in between.

| # | Prediction |
|---|---|
| run 11 again | no real guess. If it's something outside the commands (time, what ran on the board before), both come out the same this time |
| run 13 again | same as run 11 again |

## Run 14 (2026-12-06, `nexus-runs/sipi-r14a`, `-r14b`): there never was a lost read

Run 11's script again lost all 24 reads by my table, and run 13's got all 30 right, back to back, so each repeats.
Timings around the read were the same to a few ms. Then I listed the files: run 2's T3 lines (and my T4 copy of them)
name two steps `t3-cdr3`, the CDR3 preset write (`wrb`, which reads back) and the read. `sipi-loop-score.py` and my
tables took the first match, which is the preset's readback. The read itself, the second `t3-cdr3`, returned the
right word in every boot: 0xC0DE_0003 in runs 2 (B1-B3) and 5 (P1-P3) and run 7's A, C, D, E; 0x1111_1111 in run 7's
B and runs 11 and 14a. The duplicate names are in runs 2, 5, 7 and 11 only, which is exactly the "lost" set.

So nothing happened in the SIPI. Run 2's T3 passes with the scorer fixed (the later step when a name repeats). Every
"lost" result from runs 2, 5, 7 and 11, and the conclusions I drew from them in runs 5-13, are void. What stands from
these runs is what the reads and writes showed directly: answers land in CDRn on both channels, after timeouts, ID
requests, writes, any w1c value, with or without channel 0 touched. No G-number, no rule, no NXP question. My mistake,
and it cost eight runs.
