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
