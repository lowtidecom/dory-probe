# Session E outbox: Dory PowerPC (e200z0h over OnCE) debug and flash (branch mpc-e-flash, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Overnight 2026-11-29/30, MPC5606BK 0N13E on the TRK-MPC560xB, Dory 1C3EB85637B5D9F5 on JP7, J17 at FAB (not
moved). Session C's outbox, which this file replaces, is in git at df369bf.

## Tips (nothing pushed)

- dory-probe `mpc-e-flash` (worktree C:\dwt\dory-mpc-e), from master df369bf; the commit with this file is the tip.
  `cargo test` in host: all pass (54 lib tests, 106 in all; the flash tests take about 40 s, the fake runs the
  CRC routine instruction by instruction).
- dulse-bench `mpc-e-flash` d585c2788 (worktree C:\dwt\mpc-e-bench): `results/mpc5606bk-flash-2026-11/`.
- Shared files touched in dory-probe: `host/src/lib.rs` (four `pub mod` lines), `host/src/main.rs` (one dispatch
  line, `flash-mpc56`), `README.md` (the command table's e200 rows). Session F's files untouched.

## The board at the end

Flash as it started: final byte reads of CFlash, DFlash and the shadow sector have the backup's sha256s
(CFlash `2bbe3733...ee9723`, DFlash `899f5a0e...c13544`, shadow `0fbba07a...0dee`). Core reset and running in
the BAM, OnCE released (`dory scan`: 1 TAP, IR 5, 0x06A4401D), no breakpoints left. Lock released.

## Built

- `host/src/e200_fast.rs`: block reads and writes as DAP_JTAG_Sequence commands run by Dory's script engine.
  Reads: one constant image (`e_lwzu r31,4(r30)`) in an engine loop, a 33-bit read of WBBRlow per word. Writes:
  29 words into r3-r31 by `e_ori` with FFRA, the address into r2, one `e_stmw`. The scans as one TCK stream cut
  where TMS changes, no Run-Test/Idle between scans (11 sequences a word, from 22). Every instruction's OSR
  checked; a bad one is redone by the one-word path, which reports a real bus error's address.
  `EngineJtag` (CMSIS-DAP for plain scans, the engine for bulk), `ModelRunner` (engine_model.rs) for the fake.
- `host/src/flash_mpc56.rs` + `host/flash/mpc56_prog.s` (assembled with CodeWarrior's mwasmeppc, bytes in the
  .rs): `dory flash-mpc56 info | write FILE --at ADDR [--read-verify] | verify | erase cflash|dflash N.. | crc`.
  check_range refuses anything outside the two user arrays and names the shadow sector or TestFlash when a range
  reaches them; unlock writes the passwords (LML A1A11111, HBL B2B22222, SLL C3C33333) and clears only the
  touched sectors' bits, TSLK/STSLK kept and checked; erase by stuffing (RM §30.6.3); program by an SRAM routine
  (§30.6.2 per double word, erased double words left out), each buffer checksummed by the target before it is
  programmed; plan and check by a CRC-32 the target computes (flashplan's Current::Crc), so only partly covered
  sectors are read over JTAG; locks put back; PFCR never written (ERR006620). Debugger instructions run with
  their PC in SRAM during flash work (`Once::exec_pc`).
- `host/src/e200_debug.rs`: `dory e200 break | watchpoint [--read|--write] | clear | breaks | wait` (IAC1-4,
  DAC1-2, kept across commands; run_until borrows IAC1 and puts it back), `faults` (SRR0/1, CSRR0/1, ESR, DEAR,
  MCSR, IVPR, RGM_FES/DES decoded), `profile`, `sample`, `capture` (by halting: Nexus 1 only), `doctor`.
- `dory e200 load FILE --at ADDR`, `--slow` (no engine, for A/B), a count of fast-path redos printed when nonzero.
- `host/src/fake_c90.rs` (the C90LC twice: passwords, locks, select, interlock, PEAS, program/erase, TSLK) and
  fake_e200.rs grown: e_lwzu/e_stwu/e_stmw, e_li/e_lis/e_or2i, e_addi/e_andi., e_cmp16i, e_b/e_bc, e_rlwinm,
  and/or/xor/nor/nand, se_mr, CR0, DAC watchpoints, RGM, PFCR1, up-to-1040-byte requests from the engine.
- Tests for each, including: shadow/test refusal with no DAP command issued; TSLK kept; a locked sector's
  PEG 0; the routine's failed double word reported with its address; target CRC = flashplan::crc32; the fast
  path's mid-block fault redone and reported; a TAP left with the OnCE seen by doctor. Mutants: dropping the
  shadow/test check fails the refusal test, letting unlock clear TSLK fails the lock test.

## Bench numbers (4 MHz TCK unless said)

| | Before tonight | After |
|---|---|---|
| Read | 3.4 KB/s (1 MHz), 4.7 KB/s (4 MHz) | 25.6 KB/s (4 MHz), 32.6 KB/s (8 MHz); 9.1 KB/s at 1 MHz |
| Write (SRAM) | one word per USB trip (not timed) | 20 KB/s (4 MHz), 22.5 KB/s (8 MHz) |
| 1 MB CFlash read | about 5 min (from the 4 KB rate) | 40.7 s; its CRC-32 on the target 5.25 s |
| 128 KB program into a blank sector | | 8.4 s (CRC plan) from 31.8 s (first version) |
| 1 MB random image over all of CFlash | | 137 s before the CRC plan (2 x 40.7 s of reads in it); programming itself 3.13 s |

Erase: 16 KB 0.21-0.23 s, 32 KB 0.25-0.27 s, 128 KB 0.53-0.55 s. Program routine about 330 KB/s. A no-op
write of the 1 MB backup (all sectors the same): 5.4 s. Profile: 100 PC samples in 0.66 s. Capture: a store
every 8 ms caught.

## Found on silicon

1. Probe time per JTAG sequence is about 7.7 us whatever its length (reads at 1, 4 and 8 MHz fit that), so
   throughput is set by the sequence count, not TCK (G6772).
2. At 12 MHz TCK a block write produced a wrong word that every OSR check passed: the OSR says an instruction
   ran, not that its bits arrived. Hence the on-target buffer checksum before programming (G6770).
3. At 8 MHz the next OSR capture came before a 29-word `e_stmw` finished (fast path fell back, data right); a
   32-TCK Run-Test/Idle dwell after it fixed that (G6777).
4. The first IAC stop after a breakpoint is enabled on a running loop can come with PC on the branch to the
   breakpoint (IR = `e_b`, not run, CTL 0x02); `go` runs the branch and stops at the breakpoint (CTL 0x42).
   After that every go/wait advances one loop (G6771).
5. Flash controllers at reset: CFlash MCR 0x03200600, DFlash 0x06600600; LML/SLL 0x0013FFFF both; CFlash HBL
   0x00000FFF (HLK bits beyond the four high sectors read 1); DFlash's reserved +0x08 reads 0x0000003F (G6774,
   G6775).
6. The shadow sector is erased throughout: NVPWD all ones (the BAM password 0xFFFF... the earlier work found),
   NVSCC0/1 erased, and JTAG debug works (G6773).
7. RGM after tonight's resets: FES 0x8001 (F_EXR, F_JTAG), DES 0x8004 (F_POR, F_SWT) (G6778).
8. From flash the counter loop ran about 5 M loops/s, from SRAM (session C) 2.2 M.
9. PFCR0 0x18C780ED, PFCR1 0x18C78081: APC = RWSC = 3 in both (ERR006620 holds at reset).

## Numbers (for dulse-bench GAPS.md)

| G | What | State |
|---|---|---|
| G6770 | OSR checks don't cover data on the wire (a 12 MHz write passed them with a wrong word): flash buffers are checksummed on the target; plain `e200 load`/`poke` read back; reads have no check but repetition | done for flash; open for reads (Q2) |
| G6771 | IAC on a branch target, enabled while the loop runs: the first stop has PC on the branch, not the target | observed; not in RM/core docs read |
| G6772 | ~7.7 us of probe time per DAP_JTAG_Sequence entry bounds e200 throughput (firmware JTAG path) | open: firmware (Q4) |
| G6773 | Shadow sector erased: NVPWD = all ones, NVSCC0/1 erased, debug open | record (session A's findings) |
| G6774 | CFlash HBL reads 0x00000FFF, the RM's text says HLK5-0 / HLK11-8 unused; DFlash +0x08 (reserved) reads 0x3F | record (session A's model) |
| G6775 | MCR reset values CFlash 0x03200600, DFlash 0x06600600 (SIZE/LAS/MAS) | record (session A's model) |
| G6776 | Erase and program times on this part (above) | observations for the C90LC/PFLASH model |
| G6777 | `e_stmw` of 29 words outlasts the next OSR capture at 8 MHz: dwell added | done |
| G6778 | RGM FES/DES flags after debugger resets (F_JTAG set) | record |
| G6779 | flash-mpc56 leaves the lock enables (LME/SLE/HBE) set until the next reset | Q1 |
| G6780 | Profile/sample/capture stop the core (Nexus class 1 only): ~150 samples/s | by design; noted in help |
| G6781 | doctor's speed check is IDCODE at 1/4/8 MHz, which passed where a data pattern at 12 MHz failed: add an SRAM pattern sweep | open |
| G6782 | Shadow sector programming not built (refused in code) | Q3 |
| G6783 | RGM field names come from CodeWarrior's MPC5606B.h (RM rev 2's figures lost them in the PDF); check against the PDF's figures | open (session A) |
| G6784 | dulse `debug` for mpc5606bk could drive these (`dulsec debug ...` over e200/flash-mpc56) | open (dulse side) |

## Questions

Q1 summary: should `flash-mpc56 write` reset the part when it is done?
Proposed: no, leave the core halted at reset (as now) and add `--reset-after`.
Detail: halted is what running a flash image needs with J17 at FAB (`e200 set-pc`, `e200 go`); a reset clears
the lock enables (G6779) but sends the part into the BAM, so the image doesn't run.
Example: `dory flash-mpc56 write app.bin --at 0` then `dory e200 set-pc 100` and `dory e200 go`.

Q2 summary: is the TCK default right: `dory e200` 1 MHz, `flash-mpc56` 4 MHz?
Proposed: 4 MHz for both; 8 MHz was clean all night but the Pico drives 3.3 V against a 3.25 V VIH.
Detail: every MB read at 4 MHz matched (two backup reads, three restores, final reads); 12 MHz lost bits.
Example: `dory e200 read 0 1048576 --out f.bin` at 4 MHz: 40.7 s.

Q3 summary: is shadow-sector programming wanted at all?
Proposed: not until you ask; then a separate command that refuses NVPWD/NVSCC/NVPFAPR/NVUSRO bytes in code.
Detail: tonight's rules forbid it and check_range refuses it; the user area (0x200000-0x203DCF) is the only
part with a use (boot code, options).
Example: `dory flash-mpc56 shadow-user FILE` writing below 0x203DD0 only.

Q4 summary: try a PIO JTAG path in the firmware to cut the per-sequence cost (G6772)?
Proposed: yes, on the F429 Dory first (brief rule), the MPC5606BK one only after a clean run there.
Detail: reads would be bounded by TCK (267 TCKs a word: about 60 KB/s at 4 MHz) instead of 11 x 7.7 us.
Example: `dory e200 read` 1 MB in about 17 s at 4 MHz, from 40.7 s.

## Not done

- Nothing reflashed on either Dory. No EXTEST (session F's). Level shifters on JP7 still to come (owner).
- Fast reads have no integrity check beyond repeating them (G6770); the backup was read twice.
- watch/capture/profile on the e200 halt the core: no non-intrusive equivalent without Nexus class 2+.

## DORY-NEXT section draft (for "e200 over OnCE", after session C's paragraph)

> 2026-11-29/30 (session E, branch mpc-e-flash): debug and programming on the e200 brought to the Arm side's
> standard. Block reads and writes go through the engine (25.6 KB/s read, 20 KB/s write at 4 MHz TCK, from
> 3.4-4.7 KB/s; 32.6/22.5 KB/s at 8 MHz; 12 MHz loses bits). `dory e200 doctor` checks a JTAG-only e200 chain
> (the OnCE holding the TAP after a TLR, Capture-IR 0b00001, IDCODE at 1/4/8 MHz, OSR and nRESET, the PC's
> region, SWT, RGM, flash locks, PFCR/ERR006620, the engine against the plain path). Breakpoints (IAC1-4) and
> watchpoints (DAC1-2) as commands, kept across commands; `wait`, `faults`, and `profile`/`sample`/`capture`
> by halting. `dory flash-mpc56` programs CFlash and DFlash: passwords for the touched sectors only, TSLK kept,
> an SRAM routine (330 KB/s), buffers checksummed on the target, plan and check by target CRC-32 (1 MB in 5 s);
> the shadow sector and TestFlash refused in code. 128 KB into a blank sector 8.4 s; erase 0.21-0.55 s a
> sector. Backup and restore on the board: dulse-bench `results/mpc5606bk-flash-2026-11/` (the board ended as it
> started, sha256s there). Found: ~7.7 us a JTAG sequence on the probe (G6772), OSR checks don't cover data
> (G6770), the first IAC stop on a branch (G6771), the shadow sector erased (G6773). Open: Q1-Q4 in that
> branch's OUTBOX.md, PIO JTAG, a data-pattern speed check in doctor (G6781).
