# Flash ECC errors on purpose (MPC5777C-DEVB)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

N's fifth list, item 1. `dory e200 ecc-inject ADDR --first DW --second DW` (3357b59 and the clear after it)
makes an ECC error in code flash by programming one doubleword twice with no erase between. Flash cells only go
1 --> 0, so the second program leaves the AND of the two, the 8 ECC bits included, and the stored ECC no longer
matches the stored data. Then it reads the doubleword over Nexus and from Core0, and reads the C55 MCR (EER, RWE,
SBC) and ADR, the ERM's SR0-2 and PFLASH_PFCR3 around each step, and the FCCU before and after.

The rules it keeps:
- Large 1-31 only (Large 0 holds the boot image), and the whole block must read blank first, so it's a scratch
  block. LowMid, UTest, the High (CSE) blocks and the shadow are all outside it (the part file's areas refuse
  them anyway).
- Refused if any FCCU flash or ERM fault (FLASH_INIT, FLS_CE/UCE, EDC_ECC_FLASH(_C), ENC_ERR_FLASH,
  ADDR_FDBK_ECC_ERR (flash), PER_CE/UCE, ERM_CE/UCE) is enabled with a reset reaction. On the stock image none of
  them is enabled at all (SF1a: only NCF 6, 12, 14), so there's nothing to change in the FCCU: an error there
  sets status and nothing else. I don't write the FCCU's configuration.
- The core read is a stuffed `e_lwz` with MSR[ME] set for it. With ME clear a machine check is a checkstop;
  with it set it's an exception, which OnCE should report as ERR on the stuffed instruction.
- After the reads, what this run set is cleared: MCR EER/RWE/SBC and the ERM SR bits (write 1), MCSR (mtspr), and
  the FCCU NCF status bits that weren't set before (NCFK 0xAB34_98FE, then write 1). NCF 42/43 (stock) are left.
  It says if a new NCF bit doesn't clear.
- The block is left programmed; `flash erase` cleans it.

Is over-programming allowed at all? The RM has Over-Program Protection registers (C55FMC_OPP0-3); dory's
preflight refuses a block whose OPP bit is set, and on this part they read 0. So I expect it's taken. The fake
used to refuse it outright, but that was my assumption in 56e7e2e, never a bench result.

The single-bit case: the ECC code isn't given in anything I have, so I can't build a pair that I know leaves one
bit wrong. A SEC-DED code like this one flips some odd number of check bits for each data bit. Programming D, then
D with one more 0 bit, leaves the check bits as E(D) AND E(D'). The syndrome is the check bits E(D') has that E(D)
lacks, anywhere from 0 to 3 of them: 0 = clean, 1 = a check bit error (correctable, data right), 2 = uncorrectable,
3 = might look like a data bit and get "corrected" into wrong data. So X1 tries eight such pairs (bit 1 to bit 8
cleared on top of bit 0) and sorts them by what the part says.

## Run X1, pre-registered before it ran

`ecc1.sh`, dory ~/dory-n25 (the commit that adds this file), `--khz 6000`, ADDR 0x0084_0100, 3 boots. Each boot:
`reset --halt`; then 9 times `flash erase 0x0084_0000` and one `ecc-inject`: U = 5555_5555_5555_5555 then
AAAA_AAAA_AAAA_AAAA (cells 0, check bits the AND of two unrelated codes), and S1-S8 = FFFF_FFFF_FFFF_FFFE then the
same with bit k cleared as well. At the end of each boot: erase Large 1, `flash verify` the stock image
(~/forN/stock-large.bin, sha256 e4079722...b3b8) at 0x0080_0000, `reset`, `safety`. `status` once at the end.

| # | Prediction | Control |
|---|---|---|
| X1a | U: the over-program is taken (PEG set both times). The Nexus read fails (a bus error) or returns with C55 MCR EER set; ADR names 0x0084_01xx; an ERM PFLASH channel (6 or 7) shows non-correctable with EAR 0x0084_0100; FCCU NCF_S gains at least one of FLS_UCE (22), EDC_ECC_FLASH (29), ERM_UCE (46) | the "before" snapshot: MCR without EER/SBC, ERM SR 0, NCF 42+43 only |
| X1b | U, core read: OSR ERR on the load, MCSR non-zero, and MCAR 0x0084_0100 (or 0x0084_0100 + 4) | the S variants that come out clean |
| X1c | S1-S8: at least one comes out correctable (SBC in MCR or ERM SBC, no EER) with the data reading as the cells, and at least one uncorrectable. Which k is which is the same all 3 boots | U |
| X1d | every inject: the clear leaves no new NCF bit set (`ncf_left` empty), MCR without EER/RWE/SBC | none |
| X1e | each boot ends with Large 1 blank, the stock image verified, `safety` as SF1a (NCF 42+43 only, ERM clean); `status` running at OSR 0x201 at the end | SF1a |
| X1f | every command rc 0 (the injects too: a read error is a result, not a failure) | none |

## X1 results

~/dory-n25 (ed33b11), 3 boots, output on the bench in runs/x1. Every boot gave the same answers.

| Variant | Second program | Read (Nexus and core) | Flags |
|---|---|---|---|
| U (5555.. then AAAA..) | refused: PEG clear, MCR 0x0000_0411 | not read (the command stopped there) | - |
| S1, S2, S4, S5, S6, S7 | refused, the same | not read | - |
| S3 (bit 3 too) | taken | FFFF_FFFF_FFFF_FFF6 both ways, the cells' AND | none: MCR 0x600, ADR 0, ERM SR 0, NCF as before, MCSR 0 |
| S8 (bit 8 too) | taken | FFFF_FFFF_FFFF_FEFE both ways | none |

- X1a, X1b: fail. The over-program of U was refused, so there was nothing to read.
- X1c: fails as written: none of the eight came out correctable or uncorrectable. Six were refused and two were
  taken clean. It is the same k each boot (S3 and S8 taken), which was the one part of X1c that held.
- X1d: holds for the two that ran (nothing set, nothing to clear).
- X1e, X1f: X1e holds: each boot ended with Large 1 erased, the stock image verified (143360 bytes, 1.2 s),
  `safety` with NCF 42+43 only and the ERM clean, and `status` OSR 0x201 at the end. X1f doesn't: the refused
  injects exited 1 (target_fault), where I'd said a read error is a result. A refusal stopped the command before
  the reads.

My explanation, not tested yet: the C55 checks an over-program against the ECC. It takes one when the new
doubleword's check bits only clear bits already there (syndrome 0, the S3 and S8 case), and refuses it with PEG
clear when a check bit would have to go 0 --> 1. OPP0-3 read 0 here, so this isn't over-program protection. It
would mean an over-program can't make an ECC error on this part at all, single or double, which would be a good
thing for the part and bad for this item. Nothing I have of the RM text says it, so it's a guess.

Two things X1 didn't look at: what the cells hold after a refused over-program (the command stopped before
reading), and whether the first program of U was the one refused (both look the same in MCR). ecc-inject now
reads on after a refused second program and says so (`second_program.refused`).

## Run X2, pre-registered before it ran

`ecc2.sh`, dory ~/dory-n26 (the commit adding this section), same ADDR and erase each time, 3 boots: U, S1 and
S3 again (S3 as the control).

| # | Prediction | Control |
|---|---|---|
| X2a | U and S1: the second program refused again (PEG clear), the first taken | X1 |
| X2b | after the refusal the cells still hold the first program's doubleword (5555_5555_5555_5555, and FFFF_FFFF_FFFF_FFFE), read clean both ways, no EER/SBC, ERM clean, no new NCF: the refused program wrote nothing | S3, taken, reads the AND |
| X2c | every command rc 0; each boot ends on the stock image verified, `safety` as SF1a | X1e |

## X2 results

~/dory-n26, 3 boots, output on the bench in runs/x2. Same answers every boot, every command rc 0.

| Variant | Second program | Cells after (Nexus and core) | Flags |
|---|---|---|---|
| U (5555.. then AAAA..) | refused: PEG clear, MCR 0x0000_0411, then 0x0000_0400 | 00000000_00000000, the AND | none: no EER/SBC, ERM SR 0, MCSR 0, no new NCF; C55 ADR latched 0x0804_0100 |
| S1 | refused, the same | FFFFFFFF_FFFFFFFC, the AND | none, ADR the same |
| S3 (control) | taken, MCR 0x600 | FFFF_FFFF_FFFF_FFF6 | none, ADR 0 |

- X2a holds: U and S1 refused again, S3 taken.
- X2b FAILS: the refused program wasn't a no-op. The cells hold the AND of both doublewords, as if it had been
  taken, and they read clean both ways. So the C55 wrote the data and (I'd guess) check bits that match it,
  then said PEG clear. Either way nothing is left for the ECC to catch.
- X2c holds: Large 1 erased each boot, stock verified (143360 bytes, 1.2 s), `safety` NCF 42+43 only and the
  ERM clean, `status` OSR 0x201 at the end.

So between X1 and X2: on this part I can't make a flash ECC error, single or double, by over-programming.
A refused program still writes clean, and an accepted one is clean by construction. The other ways I know of
to get one (UTEST ECC logic check, the flash's own ECC-inject test mode, an aborted program) are all UTEST or
self-test territory, which G4 rules out, so item 1 stops here. ecc-inject stays as a tool: it says plainly
when a program was refused and what the cells hold after.

## Sixteenth list: Dory on an ECC-error block (2026-12-06)

The coordinator asked for `flash verify`, `read` and `peek` to be checked on a flash block with a real ECC error, once
H had one. H has none to give: its P275/P276 (dulse-bench 57e12c555) aborted C55 programs of 0 in Mid 1 after 0-8192
loops, and every result read clean both ways (erased within 8 loops, one byte at 16, all 0 from 32; MCR 0x600, ERM SR
0, no machine check, PEG clear on each abort). That's the same as X1/X2 here: neither an over-program nor an aborted
program has made an ECC error on this part. So the check is still not done; nothing about these three commands on an
ECC error is known from the bench.

What I expect from reading the code, untested: `flash verify` on a C55 reads over Nexus in doublewords, so an
uncorrectable doubleword would end the whole verify with a Nexus bus error (as NH1's halted blocks did), saying
neither 'ECC' nor which doubleword, rather than reporting it among the differences. `peek`/`read` on a halted core
are stuffed loads, which would machine-check (OSR ERR) and leave G8061's state until a step; on a running z7 they go
over Nexus, as verify. Worth fixing if an ECC error ever turns up, but I'd rather not build it against a guess of what
the part does.

From H, worth having here: FCCU NCF 17 (FLASH_INIT) sets on every C55 erase and program, aborted or whole, and never
on a read. `ecc-inject` clears the NCF bits that weren't set before it, which is why X1/X2 never showed it.
