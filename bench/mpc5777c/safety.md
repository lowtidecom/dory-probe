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

## Run SF1 results

46 commands, all rc 0, 3 boots (nexus-runs/sf1 on bench-d9, ~/dory-n19). Every boot read the same, apart from
STAT's bits 5:4, which toggle in NORMAL as C saw in S6 revision 0.

| # | Result |
|---|---|
| SF1a | passes 3/3: lockstep on, SIU_RSR 0x4000_8080 (ERS), NORMAL with CTRL 0xC0 after both OP3 and OP10, NCF_S1 0xC00 (42 and 43), NCF_S0 0. NCF 9 not in any of the three. Enabled at reset: NCF 6, 12 and 14 (NCF_E0 0x5040), which is H's "the only reset reactions are NCF 6, 12 and 14"; NCF_TO 65535, no alarm, NMI or time-out enables. ERM, PMC ESR_TD and CMU_0-8 all 0 |
| SF1b | passes 3/3: NCF_S1 0x800 (43 only), NCF 42 enabled with its alarm and time-out enables (NCF_E1, TOE1, IRQ_ALARM_EN1 all 0x400; NCF 10/11 enabled too, 0x5C40), NCF_TO 4000, IRQ_STAT 0, NORMAL, ERM clean. C's own log at 0x4004_00EC said 0x800 as well |
| SF1c | fails as written, 3/3: NCF_S1 0xC00 and IRQ_STAT 0x2 as predicted, but the state is FAULT (STAT 0x3B, 0x0B, 0x0B), not ALARM. C's log, refreshed with OP10 only, read NORMAL in the same runs |
| SF1d | passes: every command rc 0, OSR 0x201 at each boot's end |

The SF1c miss is my prediction being too narrow, not the FCCU: NCF 42 is set up with its time-out enable and NCF_TO
4000 (a quarter of a millisecond at 16 MHz), so ALARM with no software reaction runs out and goes to FAULT long before
25 s are up. The image's reaction to NCF 42 is the alarm interrupt and nothing else; with EE clear nothing takes it.

So C's guess holds and goes one further: FCCU_STAT's state field is only refreshed by OP3 (OP10 left it at 0 in
every S6 run), and C's S6r3c control didn't stop at ALARM, it went to FAULT. RESULTS.md revision 3 says "S6r1c most
likely did reach ALARM too"; by this run it more likely reached FAULT. Nothing reset (NCFS_CFG has no reaction for
NCF 42), so on this board FAULT just sits there until the next pin reset.

## SF2, pre-registered (thirteenth list item 2: the wired board)

Since SF1 the owner has fitted: P5C C5-C12 (eTPUC4 pad 445 to TCRCLKC pad 440), the earlier wrong jumper on C9-C15
(eTPUC8 pad 449 to ground; whether it's still on I don't know), EMIOS14 to the LED, the LIN loop (pads 462-463), SENT
(pads 451 to 450) and the four DSPI_C-to-DSPI_A links on J69. New in Dory for this: `e200 pins PADS`, read only over
Nexus: per pad the SIU PCR (PA, OBE, IBE, ODE, pull), GPDO and GPDI, and the nine SIU_IMUX words (dory 2c14ef1).

`sf2.sh`, 3 boots, each: `e200 reset`, 5 s, `e200 safety` (text and JSON), `e200 pins` over the 16 wired pads (445,
440, 449, 450, 451, 462, 463, EMIOS14, SCKA, SINA, SOUTA, PCSA0, SCKC, SINC, SOUTC, PCSC0), `status`. Nothing written.

Prediction: `safety` reads as SF1a: lockstep on, SIU_RSR ERS, FCCU NORMAL, NCF_S1 0xC00 (42, 43), NCF_S0 0 (or NCF 9
now and then, from a JCOMP rise), ERM, PMC and CMUs 0. Wires that nothing drives can't set a fault, so the jumpers
change nothing here. `pins`: the stock image doesn't touch these pads, so every PCR reads its reset value, the same on
all 3 boots, and the IMUX words read 0 (the reset value; H's LIN and SENT notes say IMUX4 MUXSEL2/3 = 01 and IMUX0
MUXSEL10 = 00 after reset, which would make IMUX4 non-zero: I'll take whatever it reads as the reset value, as long as
it's the same 3 times). GPDI says nothing where IBE is 0.

### SF2 result (2026-12-06, dory n40 = aac3bbb, `nexus-runs/sf2`)

Matches the prediction, 3 boots of 3. `safety` reads the same as SF1a on every boot (only `elapsed_ms` differs in
the JSON): lockstep on, SIU_RSR 0x40008080 (ERS), FCCU NORMAL with IRQ_STAT 0, NCF_S1 0xC00 (42 LOCKSTEP_MODE and 43
ERROR_IN, neither enabled), NCF_S0 0 (no NCF 9 this time), ERM, PMC ESR_TD and CMU_0-8 all 0. So the jumpers change
nothing here, as expected for wires nobody drives.

`pins`: all 16 wired pads read PCR 0x0003 (pull-up on, PA 0, OBE/IBE/ODE off), GPDO 0, GPDI 0, the same on all 3
boots, and all nine IMUX words read 0. Note IMUX4 reads 0, not the 01 in MUXSEL2/3 that H's LIN/SENT notes give as
the reset value; I take 0 as the reset value on this part (3 of 3), and H's note is probably off. GPDI tells you
nothing on these pads since IBE is 0. Board left on the stock image, OSR 0x201 (MCLK only, so Core0 not in `wait`).
