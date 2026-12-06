# `dory e200 safety`: lockstep, FCCU, ERM, PMC, CMUs and reset cause in one read (MPC5777C-DEVB)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

N's fourth list, item 2. One command for the state H and C have been piecing together with `peek` and `poke`:
SIU_LOCKSTEP, SIU_RSR, the FCCU (OP10 then NCF_S0/S1, OP3 then STAT, plus IRQ_STAT, N2AF, the enables, NCF_TO and
NCFS_CFG), ERM CR/SR with EAR/SYN for a flagged channel, PMC ESR_TD and CMU_0-8 CSR/ISR. NCF and ERM channel names
come from the part file's new `[safety]` section (RM Table 62-2 and Table 18-1). It runs over Nexus with the cores
left running. OP3 and OP10 write FCCU_CTRL, so it's at Debug level, not Inspect.

The one thing it changes on the target: a program polling CTRL itself (C's S6 logger runs OP10 every pass) could
see my operation, or overwrite it between my OP3 and my STAT read. I'll note that if STAT looks odd.

## Run SF1, pre-registered before it ran

`safe1.sh`, dory b9e7fe0 (~/dory-n19), 3 boots. Each boot: stock (`e200 reset`, 1 s, `e200 safety` text and JSON),
then C's S6r1 and S6r3c images (results/mpc5777c-safety-2026-12, sha256 026f9a54... and d355ea27..., run as C did:
`e200 reset --halt`, `run-ram --at 0x40000000`, 25 s, TCK 6000), `e200 safety` and C's own log at 0x4004_0000
after it. Ends `e200 reset` and `status`.

| # | Arm | Prediction | Against |
|---|---|---|---|
| SF1a | stock | lockstep on; SIU_RSR 0x4000_8080 (ERS, after Dory's pin reset); FCCU NORMAL with OP3 done; NCF 42 and 43 set (NCF_S1 0xC00), NCF 9 in some boots (G7399), nothing else; no alarm or NMI enables; ERM, PMC ESR_TD and CMUs clean | H's P40/P41 (errata README) |
| SF1b | S6r1 at 25 s | NCF_S1 0x800 (43 only: Core1 runs so 42 stays cleared), NCF 42 enabled with its alarm, NCF_TO 4000 (0xFA0), IRQ_STAT 0, NORMAL; ERM clean | C's S6r1 LAST (NCF_S0 0, NCF_S1 0x800, ERM 0/0/0) |
| SF1c | S6r3c at 25 s | NCF_S1 0xC00, IRQ_STAT 0x2 (ALRM_STAT), and the state ALARM. This last one is the new reading: C saw STAT & 7 at 0 after OP10 only and guessed STAT needs OP3 (RESULTS.md, revision 3) | SF1b; C's S6r3 LAST (IRQ_STAT 0x2, STAT 0 after OP10) |
| SF1d | all | every command rc 0, OSR 0x201 at the end | none |

If SF1c reads NORMAL with IRQ_STAT 0x2 in all three, either OP3 doesn't refresh STAT either or the logger's OP10
raced mine; the JSON keeps CTRL after each operation, which should tell those apart.
