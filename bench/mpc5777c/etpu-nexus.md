# eTPU Nexus (NDEDI/NSEDI) from Dory

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Session N's second list, item 3: `dory e200 etpu id|status|halt|step|go` for the eTPU engines, so the eTPU session
(m77-etpu) can step its microcode. Code in `host/src/e200_etpu.rs`, RM Rev. 8 ch. 60. Board: MPC5777C-DEVB on
bench-d9, Dory 1C3EB85637B5D9F5, `--tap-enable GP8 --khz 5000`.

What I'm going on, from the RM:
- Table 58-2's description column is printed one row low (as it was for NXDM/NXSI), so by the instruction names the
  NDEDI (eTPU_A = ENGINE1, eTPU_B = ENGINE2) is ACCESS_AUX_eTPU 0b10010 and the NSEDI (eTPU_C) is
  ACCESS_AUX_eTPU_Secondary 0b10110. The eTPU session's README has 0b10011/0b10111 (the descriptions' rows), which
  are the eDMA Nexus clients.
- DID (index 0): NDEDI 0x4822_401D, NSEDI 0x4812_401D (Table 60-1: PRN 4, DC 0x20, PIN 0x224/0x124, MIC 0xE).
- CSC (index 1, 8 bits) picks the engine: 2 and 3 on the NDEDI, 0xA on the NSEDI.
- DC (index 2): DBE bit 13, DBR 12, SS 8, CBR 24 (write-only; the figure has it between 25 and 24, so a step is the
  test). DS (4): DBS bit 5, SSS 0, HAT 28. MPC (70) and CFSR (71) read 0 unless halted.

## Run 1 (pre-registered): `etpu1.sh`

Three boots of each: P101 (eTPU_A on, five channels, threads that end) and P104 (the watchdog probe), both run as
the eTPU session runs them (`reset --halt`, `run-ram --at 0x4007e000 --entry 0x4007e000 --stop ... --swt-off`), so
Core0 is left halted at the stop and the TAP enable is kept between commands. Then on engine A: `status`, `halt`,
`status` again (a new command), `step 3`, `go`, `status`. Engines B and C: `status` only (never started). `e200 etpu
id` once at the start, under the stock image.

| # | Prediction |
|---|---|
| id | 0b10010 DID 0x4822_401D, 0b10110 0x4812_401D, 0b10011 and 0b10111 something else (the eDMA clients) |
| status (first) | running: DS DBS 0, MPC and CFSR 0 |
| halt | DS DBS 1 within 1 s. HAT 0 (no thread running: P101's threads are done; P104's watchdog ends its loops). MPC: no guess |
| status again | still halted (DC kept, since the core is halted and JCOMP stays high) |
| step 3 | each step comes back halted with SSS; with no thread, the microPC doesn't move (my guess) |
| go | DS DBS 0, then status running |
| B, C | running or stopped, DBS 0 (B and C never ran), DID-level access fine |

### Run 1 results (2026-12-06, `nexus-runs/etpu-r1`)

All 63 commands rc 0, and the three boots of each image came out the same, word for word.

| # | P101 (x3) | P104 (x3) | Prediction |
|---|---|---|---|
| id (stock image) | 10010 and 10110: DID 0, IR captured 0b0000. 10011 and 10111: DID 1 and 7, captured 0b1110 | (same run) | FAILED, see below |
| status (first) | running, DS 0, MPC 0, CFSR 0 | same | held |
| halt | DS 0x20 (DBS), MPC 0x868, CFSR 0x8000 (SRI) | DS 0x1000_0020 (DBS, HAT), MPC 0x800, CFSR 0x9000 | DBS held. HAT 0 held for P101, FAILED for P104 |
| status again | still halted, same values | same | held |
| step 3 | DS 0x21 (DBS, SSS) each, MPC 0x868 all three | DS 0x1000_0021, MPC 0x800 all three | held, but says nothing yet (below) |
| go | DS 0, then status running | same | held |
| B | DS 0x10 (STP), not halted | same | held (stopped: B was never enabled) |
| C | DS 0 | same | held |

So the halt, status, go and the CSC select on all three engines work, through 0b10010 (ENGINE1/2) and 0b10110 (the
NSEDI). Those are the eTPU's instructions, as I read Table 58-2: halt and status on 10010 and 10110 answered as eTPU
debug registers would, and 10011/10111 captured 0b1110, not the 0b0001 the NDEDI/NSEDI give.

The id failure. Under the stock image 10010 and 10110 read DID 0, not 0x4822_401D, and their client IR captured
0b0000. The status path reads registers fine after the CSC write, so either the DID needs the eTPU out of MDIS
(the stock image never starts it), or a DID read needs an engine selected first. Run 2 reads `id` with the eTPU on,
and `status` now prints the DID read after the CSC select.

The microPC is a byte address: 0x800 is word 0x200, P104's `jump 0x200` (`p104_listing.txt`), the thread that jumps to
itself until the watchdog ends it. Its last trials run with WMO 1, which (per the eTPU session's README) leaves the
thread running, and that's why P104 halted with HAT set. So a step that stays at 0x800 is what a working step
does there. P101 halted with its threads finished, in halt_idle at 0x868 (word 0x21A, one past its last word), and
§37.15.11.6 only single-steps from halt_exec. So run 1 can't tell a working step from a step that does nothing,
and the CBR bit (24 or 25) is still open. Run 2 moves the microPC with a forced jump first.

## Run 2 (pre-registered): `etpu2.sh`

P104 only, three boots, same start as run 1. Then `id` (eTPU running now), `status`, `halt`, `force 0xf7c0407f`
(`jump 0x203` with flush, from `etpu_asm.jump`), `step 3`, `force 0xf7c0401f` (`jump 0x200`), `step 2`, `go`,
`status`. P104's code: 0x200 `jump 0x200`, 0x201 `end`, 0x202 `link = chan; end`, 0x203 `nop`, 0x204 `link = chan;
end`.

| # | Prediction |
|---|---|
| id | 10010 DID 0x4822_401D, 10110 0x4812_401D (the eTPU is out of MDIS now). If still 0: a DID read needs the CSC first, and `status`'s DID (read after the CSC) says so |
| status | running; its DID line 0x4822_401D |
| halt | MPC 0x800, HAT (as run 1) |
| force jump 0x203 | MPC 0x80C, still halted (§37.15.11.7: a forced branch loads PC with BAF) |
| step 3 | the microPC leaves 0x80C within the three steps, which is the test of the step itself (CBR at bit 24). Step 1 runs the NOP the flush left; I'd guess 0x810 after it. Word 0x204 ends the thread, so the last step may land anywhere (idle, or the channel's next entry, the link being to itself) |
| force jump 0x200 | MPC 0x800 (a second forced jump, to a known target) |
| step 2 | stays at 0x800 (the control: P104's jump to itself, as in run 1) |
| go, status | running |

If the microPC never leaves 0x80C, the step is broken (most likely CBR is bit 25), and run 3 tries that.

### Run 2 results (2026-12-06, `nexus-runs/etpu-r2`)

All 35 commands rc 0; the three boots identical.

| # | Got | Prediction |
|---|---|---|
| id (eTPU on) | 10010 DID 0x4822_401D, 10110 0x4812_401D; 10011/10111 1 and 7 as before | held |
| status | running, its DID 0x4822_401D | held |
| halt | MPC 0x800, DS 0x1000_0020 (HAT) | held |
| force jump 0x203 | MPC 0x80C, still halted, HAT | held |
| step 3 | 0x810 (HAT), 0x814 (HAT gone), 0x814 | held: the step works with CBR at bit 24 |
| force jump 0x200 | MPC stays 0x814 | FAILED |
| step 2 | 0x814, 0x814 | (the control, but from 0x814, not 0x800) |
| go, status | running | held |

So the DID read 0 in run 1 because the stock image leaves the eTPU in MDIS: with the engine on, both DIDs are
Table 60-1's. The step works, and CBR at bit 24 is right.

Reading the step trail against P104's code: from the forced 0x80C, the first step left MPC at 0x810 and the second
at 0x814 with HAT clear. Word 0x204 is `link = chan; end`, so the second step ran it and ended the thread, and MPC
stays one word past the END while idle (as P101's 0x868 was). So MPC reads as the next word to run, and the NOP the
flushed jump left in the pipeline didn't cost a step of its own (or the first step ran it and 0x203 together; the
trail can't tell those apart, and 0x203 is a NOP anyway).

The failure: a forced `jump 0x200` with the engine in halt_idle left MPC at 0x814. §37.15.11.7 says forced
instructions work in halt_idle too, and only the ones that depend on the serviced channel are unspecified there; a
jump doesn't. Either the jump didn't load the PC in halt_idle, or MPC doesn't show it until a thread starts. Not
chased further: the eTPU session's uses all halt inside a thread (breakpoints), where it worked. The step 2 control
then ran in halt_idle, so it only repeats run 1's P101 result (no step from halt_idle, as §37.15.11.6 says).

## Run 3 (pre-registered): `etpu3.sh`, the instruction breakpoint

`e200 etpu break MPC` writes BWC1 0 (§60.6.1.7 wants BWE off while other fields change), BWA1 = BWAM all ones |
the byte address, BWC1 with BWE 00, then BWE 01 (breakpoint) with BWO 100 (instruction address) and SCMSK 0 (any
channel), then sets DC DBE. `--wait` polls DS DBS. Field positions are my reading of Figures 60-7 and 60-9, whose
text columns are hard to line up: BWE 31:30, BWO 17:15, SCMSK 10:6, SCMV 4:0, BWAM 31:18, BWA 15:2.

P104 again, three boots. Its WMO 1 thread sits in `jump 0x200` (byte 0x800), so word 0x201 (0x804, `end`) never runs.

| # | Prediction |
|---|---|
| break 0x804 --wait 1 | the control: no halt in 1 s (exit 3). BWC1 reads 0x4002_0000, BWA1 0xFFFC_0804 |
| break --clear | BWC1 0 |
| break 0x800 --wait 1 | halts at once: DBS, DS BP field BWC1 (DS bit 14) and HWB, microPC 0x800 |
| status | still halted, same |
| clear, go, status | running |

If 0x800 doesn't halt either, the field positions are wrong (the first suspect is BWO, then BWE).

### Run 3 results (2026-12-06, `nexus-runs/etpu-r3`)

All as predicted, three boots identical:

| # | Got |
|---|---|
| break 0x804 --wait 1 | no halt (exit 3); BWC1 0x4002_0000, BWA1 0xFFFC_0804 read back as written; DC DBE |
| clear | BWC1 0 |
| break 0x800 --wait 1 | halted: DS 0x1000_4024 = HAT, DBS, HWB, BP:BWC1; MPC 0x800 |
| status | the same |
| clear, go, status | running, DC 0 |

So my reading of Figures 60-7 and 60-9 is right for BWE, BWO and the address (a byte microPC in BWA 15:2, the mask in
31:18), and a breakpoint halts before the word runs (MPC is the breakpoint's own address). SCMSK/SCMV (a breakpoint
on one channel only) are untested: `break` always sets SCMSK 0.

## Run 4 (pre-registered): `etpu4.sh`, the register dump

`e200 etpu regs --cpba N [--aid K]` forces the eTPU session's 20 words (one B2 `p[23:0] = REG; chan_prm[AID] =
p[23:0]` per register, P first since each overwrites it; their message of 2026-12-06), AID K.. K+19 (0x20 by
default), then reads the 20 slots at SDM + CPBA x 8 + AID x 4 through the halted core, and forces A1 `p = P[23:0]`
to put P back (A1's immediate bits laid out as etpu_asm.enc does it, checked against five of its words). TB1R/TB2R
are read over the bus just before and after. It refuses unless the engine is halted with DS HAT (in halt_idle the
RM leaves channel-dependent forced instructions unspecified). Only the P and TCR1 words had run on silicon before.

P104, three boots: the slots read first (P104 zeroed SDM 0x200-0x2FF, its channels' frame, CPBA 0x40), halt, `regs`
twice, status, go, status.

| # | Prediction |
|---|---|
| slots before | all 20 zero (the control: anything nonzero after was written by the dump) |
| regs (1st) | 20 slots written. TCR1 within [TB1R before, TB1R after] (24 bits, mod 2^24), same for TCR2/TB2R. CHAN below 8 (P104's thread-length channels are 0-7). CFSR the same before and after (B2 with CCS 1 and A1 leave the flags) |
| regs (2nd) | every register as the 1st except TCR1/TCR2 (which may move); P[23:0] and P[31:24] the same, which says the A1 put P back and didn't touch P[31:24] |
| status after | still halted, MPC 0x800, HAT: forced non-branch words don't move the PC |
| go, status | running |

No prediction for A, B, C, D, SR, DIOB, ERTA/B, TPR, TRR, RAR, MACH/L or the bases: this run is about the words
doing what they say and agreeing with themselves. Their values against something known come later, as the eTPU
session suggests (forced loads).

### Run 4 results (2026-12-06, `nexus-runs/etpu-r4`): inconclusive

All 29 commands rc 0; three boots alike. The slots read zero before (as predicted), and every one of the 20 registers
read 0 in both dumps, TB1R and TB2R too. CFSR (0x9000) was the same before and after each dump, MPC stayed 0x800
with HAT, and `go` ran the engine again: so the 22 forced words didn't move the PC, end the thread or touch the flags.

But all-zero can't tell "each word wrote its register, which is 0" from "nothing was written". Most zeros are
believable for P104 (its thread is `jump 0x200`, it never starts the time base, so TB1R 0 and TCR1 0 agree, ETB 0),
but not all: CHAN_BASE 0 with CPBA 0x40 looks wrong unless CHAN_BASE means something else. The control I wrote
(zero slots before) can't catch this. Run 5 puts a known value in P first.

## Run 5 (pre-registered): `etpu5.sh`, the dump with a known P

P104, three boots: halt, `force 0x05512d40` (A1 `p = 0x123456`, `etpu_asm.enc("A1", IMM=0x123456, T2D=0)`),
`regs`, `regs`, `force 0x00000400` (`p = 0`, P104's P as run 4 read it, if run 4 read anything), `regs`, go.

| # | Prediction |
|---|---|
| force p = 0x123456 | still halted, MPC 0x800, HAT |
| regs (1st) | P[23:0] 0x123456 in slot AID 0x20. That's the test: it shows the forced A1 and the B2 store to the frame both work, and that the slots are where `regs` reads them |
| regs (2nd) | P[23:0] still 0x123456 (the A1 put it back); other registers as in the 1st |
| force p = 0, regs | P[23:0] 0 |
| go, status | running |

If P reads 0 after the A1: either the forced A1 didn't load P, or the B2 stores land somewhere else (a different
frame: CHAN_BASE/CPBA units), and the next step is to read the whole of SDM 0x000-0x3FF around a dump.

### Run 5 results (2026-12-06, `nexus-runs/etpu-r5`): FAILED

All rc 0, three boots alike. After the forced A1 `p = 0x123456` the engine stayed halted at 0x800 with HAT, but
every dump read P[23:0] 0 and every other register 0, CFSR 0x9000 throughout. So either the A1 didn't load P, or the
B2 stores don't land in the slots `regs` reads (or don't land at all while halted).

## Run 6 (pre-registered): `etpu6.sh`, where do the stores go

P104, three boots: the eTPU MCR and all 6 KB of eTPU_A/B's SDM (0xC3FC_8000, in 256-byte reads, since SDM nobody
wrote may fail its ECC check) read before; halt, force `p =
0x123456`, `regs`; SDM and MCR read again; go.

| # | Prediction |
|---|---|
| SDM diff | some word changed. If the 0x123456 shows up, its address says where chan_prm[0x20] really is (frame or units wrong in `regs`), and the A1 works. If only other words change, the stores land but P wasn't loaded. No change at all: forced stores don't reach SDM while halted (or never ran) |
| MCR | the same before and after (no global exception, SDMERR or ILF from the forced words) |
| go, status | running |

Control: two SDM reads with nothing forced between them would say what moves on its own; here P104's thread is held
in a halt, so I expect nothing to move except what the dump wrote. Not a separate step.

### Run 6 results (2026-12-06, `nexus-runs/etpu-r6`): the stores land, in another frame

The 0x123456 turned up at SDM 0x080 on boot 1: AID 0x20 of a frame at CPBA 0, not 0x40. Boots 2 and 3 showed no
change only because SDM keeps its contents over a reset, so the value was already there. The 20 slots at
0x080-0x0CF, the same after each of the three dumps:

| P[23:0] | P[31:24] | A, SR, DIOB, TCR1, TCR2, ERTA, ERTB, D, C, TPR, B, TRR | RAR | MACH, MACL | CHAN | CHAN_BASE, ENGINE_BASE |
|---|---|---|---|---|---|---|
| 0x123456 | 0 | 0 | 0x3FFF | 0 | 3 | 0 |

So the forced A1 loads P and the B2 words store each register into the serviced channel's frame: the whole dump
works, and only `regs` read the wrong place. The thread halted in P104 is channel 3's, whose frame is at CPBA 0
(CHAN_BASE 0 agrees), and runs 4 and 5 had written there too (0x3FFF and 3 were in SDM before boot 1). RAR 0x3FFF
is believable for a thread that never called anything. Most of SDM outside 0x000-0x0FF and 0x200-0x2FF failed to
read (ECC: never written), which is expected.

MCR went from 0x000B_0000 to 0x400B_0000 on every boot: bit 30, SDMERR if I have §37.6's MCR right. Between the
two reads came both the dump and 21 core reads of unwritten SDM that failed, so this run can't say which; my guess is
the core's reads.

## Run 7 (pre-registered): `etpu7.sh`, the frame found by a nonce

`regs` now finds the frame: it stores P (slot AID), loads a nonce into P with A1, stores P again (slot AID + 20),
dumps the rest, then looks for the nonce in the frames of the enabled channels (CnCR CPR != 0), reads all 21 slots
there and puts P back. `--cpba` skips the search, and the nonce slot is checked either way.

P104, three boots: MCR, halt, `regs`, MCR, `regs`, `regs --cpba 0x40` (the control), MCR, go, status.

| # | Prediction |
|---|---|
| regs (found) | CPBA 0, CHAN 3, channel 3's CnCR CPBA 0, nonce found; P[23:0] whatever P104 leaves (no guess), RAR 0x3FFF, CHAN_BASE 0; CFSR unchanged; still halted at 0x800 with HAT |
| MCR around it | unchanged (no SDMERR: this time only written SDM is read) |
| regs again | the same registers, P the same (the A1 put it back) |
| regs --cpba 0x40 | nonce_ok false (the control: slots read from a frame that wasn't written) |
| go, status | running |

### Run 7 results (2026-12-06, `nexus-runs/etpu-r7`): FAILED, an empty search

Every `regs` without `--cpba` stopped with "the nonce isn't in any enabled channel's frame (CPBAs )": no channel had
CnCR CPR != 0 at the halt, so there was nothing to search. Channel 3's thread runs on with the channel disabled (P104's
last trials are WMO 1, which leaves the thread running). The rest held on all three boots: MCR 0x000B_0000 before,
between and after (so run 6's SDMERR came from the core's reads of unwritten SDM, not from the dump), CFSR and MPC/HAT
unchanged, `--cpba 0x40` said nonce_ok false (the control), and go ran the engine.

Fixed: the search takes the enabled channels' frames first, then every other channel's, and `regs` puts all 32
CnCR words in its result.

## Run 8 (pre-registered): `etpu7.sh` again with the fix

Same script and predictions as run 7. Added: the CnCR words are recorded, and the frame found is CPBA 0 by the second
pass (a disabled channel's), unless channel 3's CnCR reads something else, in which case the CnCR list says why.

### Run 8 results (2026-12-06, `nexus-runs/etpu-r8`): PASS

All rc 0, three boots alike. `regs` found the frame at CPBA 0 by the second pass (every CnCR reads 0 at the halt,
so channel 3 is disabled and its CPBA field is 0, which agrees). Both dumps on each boot: CHAN 3, RAR 0x3FFF, P[23:0]
0, every other register 0; the nonce read back; MCR 0x000B_0000 throughout; CFSR 0x9000 and MPC 0x800 with HAT
unchanged; `--cpba 0x40` gave nonce_ok false (the control); go ran the engine.

So `e200 etpu regs` works. What's left unchecked is the value of each register against something known (only P
here, through the A1): A-D after forced loads, TCR1/TCR2 on an image that runs the time base. The eTPU session saw
TCR1 counting while the engine is Nexus-halted (their P137), so a TCR1 read is a moment, not a frozen value.


## Run 9, pre-registered before it ran: `regs` against known values (P141), and G7706

N's third list, item 2, and m77-etpu's G7706 (dulse-bench ee442e18e): on Set 2, `regs` at a breakpoint halt (P139)
or after a step (P140) found no nonce, and the engine then ran on to the end of the thread. My reading: halted by
a breakpoint or a step, DC DBR is clear, and with no halt request standing the first forced instruction lets the
thread go on; run 8's halt was `etpu halt`, which sets DBR. Fix (this commit): `et::hold` sets DBE|DBR before the
forced words and DC goes back after (also in `etpu force`); the not_found path now puts DC back and says P holds the
nonce.

m77-etpu's P141 (dulse-bench fd37168e8): engine A, channel 0 (CnCR 0x30000020, CPBA 0x20), a thread that loads
known constants and spins on a jump-to-self at byte 0x868. `etpu9.sh`, 3 boots: `reset --halt`, `run-ram p141
--stop 0x4007e342`, then (a) `etpu halt`, `etpu status`, `etpu regs`, `etpu status`; (b) `etpu step 1`, `etpu
status`, `etpu regs`, `etpu status`; `etpu go`; `reset`.

| # | Check | Prediction | Control |
|---|---|---|---|
| R9a | `regs` after `etpu halt` | frame CPBA 0x20 found by the nonce; A 0x110A01, SR 0x220B02, DIOB 0x330C03, ERTA 0x440D04, ERTB 0x550E05, TRR 0x660F06, C 0x771007, B 0x991209, D 0xAA130A, MACH 0xBB150C, MACL 0xCC160D, P[31:24] 0xEE, P[23:0] 0xDD170E; TPR's and RAR's low bits as 0x881108 and 0x00140B (their widths may cut the top); CHAN 0. TCR1 differs between before and after | each value against the others: a register read from the wrong source would show another register's top byte |
| R9b | the same after `etpu step 1` (DBR clear, the G7706 case) | the same values; status after `regs` still DBS with HAT, microPC 0x868 (the spin), so the engine didn't run on | P140 on the old Dory: not_found, and the engine ran to the thread's end |
| R9c | P put back | the status/regs after show P[23:0] 0xDD170E again in (b), after (a)'s regs put it back | none |

### Run 9 results (2026-12-06, `nexus-runs/etpu-r9`, dory-probe fc6d52f): PASS

Every rc 0, three boots, the same values each time. Frame found by the nonce (CPBA 0x20, `cpba_given` false).

| # | Got | Prediction |
|---|---|---|
| R9a | A 0x110A01, SR 0x220B02, DIOB 0x330C03, ERTA 0x440D04, ERTB 0x550E05, TRR 0x660F06, C 0x771007, B 0x991209, D 0xAA130A, MACH 0xBB150C, MACL 0xCC160D, P[31:24] 0xEE, P[23:0] 0xDD170E, TPR 0x1108, RAR 0x140B, CHAN 0, CHAN_BASE 0x100, ENGINE_BASE 0, TCR2 0; TCR1 0x22D663 then 0x51B4BA | held, every register; TPR and RAR as the low bits (16 and 16) |
| R9b | after `etpu step 1`: DC 0x2100 (DBE + SS, DBR clear: the G7706 case), DS 0x1000_0021; `regs` gave the same values and status after still MPC 0x868 with HAT | held: the engine didn't run on |
| R9c | P[23:0] 0xDD170E in (b) after (a)'s `regs` | held |

So the dump is right register by register, and G7706 is fixed for a step halt. m77-etpu's P139/P140 (a
breakpoint halt) is the case they'll rerun.

m77-etpu's reruns on the G7706 build: P140 (step halts) and P139 (`regs` at the entry breakpoint, DS HWB) both
passed every line (G7707, dulse-bench 64eb8a6c4 and 9e08b1911). So G7706 is closed for breakpoint and step halts.

## `etpu profile` (N's seventeenth list, 2026-12-07)

The list asked for each engine's microPC sampled over the NDEDI without halting. That can't be done here: MPC and
CFSR read 0 unless the engine is halted (run 1 above, and EP1's control below), and the program trace that would
carry the microPC needs a trace port the DEVB doesn't give Dory. m77-etpu knows of no other way either. So `e200
etpu profile` samples what can be read with nothing halted, over Core0's Nexus: each engine's CSSR (the channel in
service, one bit a channel) and CPSSR (channels waiting), with every channel's CnCR read before and after for its
function number (CFS). `--names` takes NXP's `*_auto.h`/`etpu_set2.h` defines (`FS_ETPU_CRANK_FUNCTION_NUMBER 1`) or
`n NAME` lines. Engine B is ETPU_AB's second set (CSSR_B at +0x294, channels at +0x800, from NXP's etpu_struct.h);
eTPU_C is ETPU_C at 0xFFE0_0000, as P116 found it.

Neither run below was pre-registered: EP0 was a control I ran while waiting for m77-etpu, and EP1 was a first look
inside a 30-minute slot on its setup.

### EP0: the stock image (`nexus-runs/ep0`, dory ea9ef3f, 3 boots)

Every CSSR and CnCR read bus-errored, RWCS 0x1000_0006, on all three engines, every boot. That's G8065's code for
a halted or disabled block, so the stock image leaves the eTPU off. The core kept running (OSR 0x201) and the FCCU
stayed NORMAL. The command now says so ('the eTPU looks switched off') instead of just giving the bus error.

### EP1: m77-etpu's P191 image (`nexus-runs/ep1`, `ep1.sh`)

Set 2 preloaded, CRANK on ETPU_C ch0 at FIRST_HALF_SYNC, Core0 driving the 12-1 tooth on pad 445 for ever (m77-etpu's
P190/P191). Names from `etpu_set2.h`'s defines.

| | Run 1 | Run 2 | Run 3 | Run 4 (JSON) |
|---|---|---|---|---|
| eTPU_C: CSSR busy, of 2000 | 25 (1.2%) | 26 (1.3%) | 31 (1.6%) | 25 |
| ...and the channel | ch0, CFS 1 = CRANK, every time | same | same | same |
| ch0 waiting (CPSSR) | 0.2% | 0.5% | 0.3% | |
| eTPU_A, eTPU_B | 0 busy | 0 | 0 | 0 |
| time for 2000 samples of 3 engines | 12.07 s | 12.03 s | 12.02 s | 12.01 s |

- CnCR ch0 0x2101_0030 (CFS 1, CPBA 0x30) before and after; no CFS changed.
- About 6 ms a sample of all three engines (two Nexus reads each), so a thread has to be about a percent of the
  engine's time to show at all; `--engine c` would sample one engine three times as often. It's a sampler, not a
  trace.
- Control: `etpu status --engine c` 5 times while it ran: 'running', microPC and CFSR 0, 5 of 5.
- `top` beside it: Core0 at 0x4007_E5A2 97.5% (P190's tooth loop in SRAM), engine A idle, its IDLER counting.
- Core0 was never halted (OSR 0x201 before and after). Reset to stock at the end: OSR 0x201, FCCU NORMAL.

m77-etpu has no probe that keeps all five functions running (P185/P186 end and put the pads back). It offered to
make one if the profile is wanted on the whole set.

### EP2, pre-registered: the burst sampler on P191 (eighteenth list, 2026-12-07)

`etpu profile` now reads 0x280-0x297 of each eTPU block (CPSSR_A, CPSSR_B, two reserved words, CSSR_A, CSSR_B) as
one 6-word Nexus burst a sample, not two single reads an engine; `--no-burst` keeps the old way. `ep2.sh` on
P191, one boot: one `--no-burst` run, three burst runs, one `--engine c` run, 2000 samples each, then reset.

| # | Prediction |
|---|---|
| burst reads | no bus error on the reserved words 0x288-0x28F (EP1's CnCR reads crossed reserved channel words fine); `burst` true in the JSON |
| speed | the no-burst run about 12 s, as EP1; burst about 2.5x faster, 4-6 s (2 bursts a sample instead of 6 reads) |
| answers | the same as EP1: ETPU_C ch0 CRANK 1-2% busy, A and B idle, in every run |
| `--engine c` | one burst a sample, so faster again, about 2-3 s |
| after | Core0 OSR 0x201 throughout; reset to stock |

### EP2 results (2026-12-07, `nexus-runs/ep2`, dory f8c1a11 in ~/dory-n46)

Everything held except the speed, which missed.

| Run | Time for 2000 samples | eTPU_C busy (all ch0 CRANK) | A, B |
|---|---|---|---|
| `--no-burst` | 12.05 s | 24 (1.2%) | 0, 0 |
| burst 1 | 9.05 s | 26 | 0, 0 |
| burst 2 | 9.14 s | 33 | 0, 0 |
| burst 3 | 9.10 s | 29 | 0, 0 |
| `--engine c` | 4.39 s | 27 (1.4%) | (not read) |

- The burst crossed the reserved words with no error; `burst` true in all three JSONs.
- Speed: 1.3x, not the 2.5x I predicted. The per-read cost is about 1.0 ms (12,000 single reads in 12 s) and a
  6-word burst about 2.25 ms (4,000 in 9.1 s), so most of a read is a USB round trip a word, not the address set-up a
  burst saves. `--engine c` gets one burst a sample, 2.2 ms, about 450 samples a second. To go much faster the
  sampling loop would have to run in the probe's engine (a few USB round trips a batch, not a few a sample).
- Core0 OSR 0x201 throughout; reset to stock after, FCCU NORMAL.

### EP3, pre-registered: all of Set 2 on ETPU_C (eighteenth list, 2026-12-07)

m77-etpu's P210 (dulse-bench bc0ff09ef, its own run 3/3: FULL_SYNC, and in two engine cycles FUEL 2 pulses, SPARK 4,
KNOCK 4): Set 2 at 0x4007_B000, the probe stops Core0 at `done` 2-3 s in with everything on ETPU_C left running
and nothing put back. Channels: ch0 CRANK (fn 1), ch9 CAM (0), ch4 TOOTH_GEN (5, ch10 its cam pin), ch2 FUEL (2),
ch5 SPARK (4), ch6 KNOCK (3). `ep3.sh`, 3 boots, each: P210's run-ram line, 1 s, `etpu profile --engine c --samples
5000` (about 11 s at EP2's 450 a second) with `etpu_set2.h`'s names, a 1000-sample run of all three engines, `status`,
reset to stock.

| # | Prediction |
|---|---|
| names | each channel seen gets the function m77-etpu lists (ch0 CRANK, ch4 TOOTH_GEN, ch9 CAM, ch2 FUEL, ch5 SPARK, ch6 KNOCK), from CnCR CFS; no CFS changes during a run |
| who's busiest | TOOTH_GEN (ch4) and CRANK (ch0), each about 1-2%: both run on every tooth edge. CAM, FUEL, SPARK and KNOCK a few times an engine cycle each, so under 0.3% each, and some may show 0 in 5000 samples (a sampler, not a trace) |
| total busy | ETPU_C about 2-4%, more than P191's 1.2-1.6% (CRANK alone) |
| other engines | A and B idle |
| core | Core0 halted at `done` (OSR DEBUG) for the profile; it doesn't matter to Core0's Nexus reads; stock back after each reset, OSR 0x201 |

The boots should agree to within sampling noise (a 1% channel is about 50 of 5000, give or take 7).

### EP3 results (2026-12-07, `nexus-runs/ep3`, dory 0ae6619 in ~/dory-n46, P210 sha256 9ce39087...)

As predicted, 3 boots of 3, every command rc 0.

| ETPU_C, of 5000 samples | Boot 1 | Boot 2 | Boot 3 |
|---|---|---|---|
| busy | 212 (4.2%) | 200 (4.0%) | 192 (3.8%) |
| ch4 TOOTHGEN (CFS 5) | 113 (2.3%) | 109 (2.2%) | 103 (2.1%) |
| ch0 CRANK (1) | 78 (1.6%) | 71 (1.4%) | 58 (1.2%) |
| ch5 SPARK (4) | 10 | 12 | 14 |
| ch2 FUEL (2) | 7 | 4 | 10 |
| ch6 KNOCK_WINDOW (3) | 2 | 1 | 4 |
| ch9 CAM (0) | 2 | 3 | 3 |
| time | 11.26 s | 11.17 s | 11.12 s |
| all three engines, 1000 samples: A / B / C busy | 0 / 0 / 34 | 0 / 0 / 44 | 0 / 0 / 38 |

- Every channel got m77-etpu's function from its CnCR CFS, named from `etpu_set2.h` (its define says TOOTHGEN and
  KNOCK_WINDOW); no CFS changed in any run. ch10 (TOOTH_GEN's cam pin) never ran a thread of its own.
- Waiting (CPSSR) most often on ch0 (1.1-1.3%), then ch4 (0.4%): CRANK is the one kept waiting, behind TOOTH_GEN.
- The four rare functions were each seen at least once every boot. At 10 or fewer samples each, their shares are
  only good to a factor of two or so.
- Core0 sat at `done` (pc 0x4007_E6EE, OSR DEBUG, P210's own stop) all through, and Core0's Nexus read the eTPU
  regardless. The profile's 'nothing halted' means the profile didn't halt anything; the OSR printed beside it says
  the image had. Stock back after each boot, OSR 0x201, FCCU NORMAL.

### PL1, pre-registered: the sample loop on the probe (nineteenth list, 2026-12-07)

G8360 left the profile at about 2.2 ms a sample of one engine because every word is still a USB round trip. The
probe's script engine can already loop (LOOP, DAP, END) and blocks rather than drops when USB is behind, so no new
firmware op: the host builds one pass (each block's RWA, RWCS, then RWCS and RWD captured per word), sends it inside
a LOOP once, and decodes a record a pass. A pass whose RWCS shows DV clear is dropped and counted (`stale`). Same
for the z7's PC FIFO profile (`profile`): eight FIFO reads and the OSR a pass. `--host-loop` keeps the old way for
the control. Firmware unchanged, so the MPC Dory isn't reflashed.

`pl1.sh`, 3 boots, each: P210's run-ram line (as EP3), 1 s, then `etpu profile --engine c --samples 5000` on the
probe, the same `--host-loop`, all three engines 5000 on the probe; reset to stock; `profile --samples 2000
--gap-ms 0` on the probe and `--host-loop`; `safety` at the end.

| # | Prediction |
|---|---|
| speed, eTPU | 5000 samples of ETPU_C on the probe in under 2 s (2500 a second or more) against about 11 s on the host (EP3: 11.1-11.3 s), so 5x or better |
| same answer | the probe loop's ETPU_C busy and per-channel shares within sampling noise of the host loop's and EP3's (busy 3.8-4.2%, TOOTH_GEN 2.1-2.3%, CRANK 1.2-1.6%); `stale` 0 or a handful |
| all three | A and B idle, C as above, no error from the reserved words |
| speed, PC FIFO | 2000 reads on the probe at least 3x faster than the host loop |
| same answer, PC FIFO | the same top latest-branch target on stock both ways, with most of the reads (the idle loop: 1955 of 2000 in 2026-12-05's run) |
| nothing halted | OSR 0x201 and NCF_S as at the start (43, and 42 as reset leaves it) after every step; stock at the end |

### PL1 results (2026-12-07, `nexus-runs/pl1`, dory e4fe7d3 in ~/dory-n47, P210 sha256 9ce39087...)

As predicted, 3 boots of 3, every command rc 0, no pass dropped as stale.

| ETPU_C, 5000 samples | Boot 1 probe / host | Boot 2 probe / host | Boot 3 probe / host |
|---|---|---|---|
| time | 1.80 s loop (2.00 s command) / 11.39 s | 1.81 (2.00) / 11.34 | 1.80 (2.01) / 11.21 |
| busy | 204 (4.1%) / 237 (4.7%) | 191 (3.8%) / 195 (3.9%) | 191 (3.8%) / 205 (4.1%) |
| ch4 TOOTHGEN | 98 / 121 | 106 / 96 | 99 / 120 |
| ch0 CRANK | 78 / 85 | 67 / 77 | 71 / 63 |
| SPARK, FUEL, KNOCK, CAM | 13, 10, 3, 2 / 16, 9, 5, 1 | 8, 6, 1, 3 / 11, 6, 3, 2 | 9, 6, 3, 3 / 8, 6, 4, 4 |
| all three engines on the probe, 5000 | A 0, B 0, C 173; 3.26 s | C 196; 3.26 s | C 183; 3.26 s |

| PC FIFO on stock, 2000 reads, `--gap-ms 0` | Boot 1 probe / host | Boot 2 | Boot 3 |
|---|---|---|---|
| time | 0.512 s / 2.83 s | 0.512 / 2.83 | 0.512 / 2.76 |
| top target 0x0081_AB2E | 1947 / 1971 | 1998 / 1983 | 1997 / 1984 |
| halted reads | 0 / 0 | 0 / 0 | 0 / 0 |

- eTPU: 360 us a pass on the probe, about 2770 samples a second, 6.2x the host loop (2270 us). The two loops agree to
  within the noise a sampler has (a 4% share of 5000 is 200 give or take 14); boot 1's host run is the high one.
  Two blocks a pass (all three engines) is 650 us.
- PC FIFO: 256 us a read on the probe, 5.5x the host loop. That it's exactly 256 us all three boots makes me think
  something paces it (the engine's records going out?), not the JTAG work; I haven't looked.
- Nothing halted: Core0 OSR 0x209 (halted at P210's `done`, as P210 leaves it) during the eTPU runs and 0x201 on
  stock; NCF_S1 as reset leaves it (42 and 43) at the start and the end. Stock after each reset.
- Every prediction held. Firmware unchanged: the engine's LOOP already does what a new op would, so the MPC Dory
  wasn't reflashed.

