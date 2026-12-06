# MPC5777C-DEVB: the debugger-side errata H's sweep left

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Tenth list item 3: the e200z7 core and Nexus/OnCE errata that H's sweep (dulse-bench results/mpc5777c-errata-2026-12)
didn't run because they're on the debugger's side. Only the ones that need no trace pins. The DEVB is wired JTAG-only
(nexus-jtag-only.md: no MDO, MSEO, MCKO, EVTI or EVTO).

## Which ones

From the 3N45H and 2N45H sheets, plus the sibling e200z7 sheets H used (MPC5674F 0N31E, MPC5676R 3N23A). There's no
separate e200z7 core errata document in hw/vendor-docs, so the IAC/DAC, step/halt, OnCE status and PC FIFO items
the list names aren't here to run from. If there is one (NXP's e200z759n3 core errata), it needs fetching first,
and I haven't.

| Erratum | What | Here |
| --- | --- | --- |
| ERR001279 (5674F) | NZ7C3 RWA/RWD/RWCS cleared by system reset | RW1 |
| ERR002996 (5674F) | PIT_RTI: RTI value corrupted at a breakpoint with MCR FRZ 1 | RT1 |
| ERR007545 | JTAGC TCK low to TDO valid is 14 ns, not 10 | TK1 |
| ERR009856 | SWTs run when one core is stepped with the other halted | already run: nexus-two-core.md T4/T6 |
| ERR010610 | SIU_HLT1 core halt needs NPC on once Nexus is used | already run: H's P152 |
| ERR050782 | TBU/TBL rollover | already run: H's P3, P12 |
| ERR006990 | cJTAG check packet glitch | not run: Dory speaks 4-wire JTAG only |
| ERR008340 | EVTO_B toggles with DTS when MCKO_EN 0 | not run: EVTO isn't wired to anything |
| ERR006726, 007120, 010737, 006481 | MCKO gating, DQTAG length, sync after overflow, resource full | not run: trace messages, need MDO/MSEO |
| ERR004396, 003419 | e200z7 erroneous fetch, exceptions on speculative prefetch | core, not debugger (H: needs trace) |

Also found on the way (sysdiv-truth.md SD5): G7883, Dory's step off a breakpoint taking a pending interrupt. That one is
a debugger bug, not silicon; fixed in dory d8827ce.

Every script takes the board lock per run, 3 boots, stock image at the end. Probe flags `--probe 1C3EB85637B5D9F5
--tap-enable GP8`. Since 72a2c04 Dory keeps JCOMP driven between commands, so a sequence of commands is one JCOMP-high
stretch unless a command says `--tap-release`.

## RW1, pre-registered (ERR001279)

`rw1.sh`, each boot: `e200 reset`; `nexus-reg` writes RWCS 0 (AC 0, so no access starts), RWA 0x4001_2340, RWD
0x5A5A_1234, then reads RWA, RWD, RWCS back. Control: an `e200 status` (a new dory process, JCOMP kept), read again.
Then `e200 reset` (RESET_B, JCOMP held) and read; set again; a software system reset (SIU_SRCR SSR, written over
Nexus with `--no-readback`) and read.

Prediction: not seen. The reads after both resets match what was written, as after the control. VERDICTS.toml has it
as "probably does not hold" (5674F-only; the RM names only POR, JCOMP and TLR as Nexus resets). If the control
already reads 0 or other values, Dory's own attach touches RWA and the run says nothing about the erratum.

RW1 run 1 (nexus-runs/rw1-run1) was a set-up miss: I wrote `nexus-reg` for `nexus reg`, so every register write and
read was a usage error and only the resets ran (the SSR three times, board fine after, OSR 0x201). Fixed in `rw1.sh`,
nothing else changed; run 2 is the run.

## RT1, pre-registered (ERR002996)

`rt1.sh`, each boot: `e200 reset`, halt, record the stock PIT_MCR/RTI registers, then MCR MDIS_RTI 0 and FRZ 1 (the
other MCR bits as stock had them), RTI_LDVAL 0xFFFF_FFFF, RTI_TCTRL TEN (TIE 0). Then 150 cycles of: `e200 halt`,
peek RTI_CVAL twice (two dory processes, ~0.3 s apart), `e200 go --tap-release`. The release matters: with JCOMP high
PIT is frozen the whole time (freeze.md FZ5), so without dropping it the halts wouldn't start or end a freeze at all.
Each cycle is one JCOMP rise plus a debug halt and one go with JCOMP falling. Then MCR FRZ 0 and 20 more cycles as the
control. A JCOMP rise sets NCF 9 about 1 time in 280 (G7399), so expect 0-2 NCF 9 per boot in the `safety` read.

Lines:
- R1 (set-up): CVAL moves between cycles (the RTI runs); the first FRZ 1 cycle reads below 0xFFFF_FFFF.
- R2 (control): with FRZ 0, the two halted reads differ in every cycle (the RTI runs while halted).
- R3 (erratum): with FRZ 1, the two halted reads are equal in every cycle, CVAL goes down from cycle to cycle, and no
  step between cycles is negative or over 5x the median step (a value that jumps). A failure of R3 is the erratum.

Prediction: R1, R2 hold; R3 holds (not seen), as VERDICTS.toml has it "likely fixed" (5674F-only, a 'rare' item). 450
freezes is a small sample for a rare item, so a pass is a bound and nothing more.

## TK1, pre-registered (ERR007545)

Dory samples TDO as TCK rises (firmware/src/jtag_pio.c, the input synchroniser bypassed at the fast dividers), so the
target gets half a period after TCK falls. Its top speeds are 18.75 MHz (asked 20000, 26.7 ns half period) and 37.5 MHz
(asked 40000, 13.3 ns): 37.5 MHz is between the old 10 ns spec and the erratum's 14 ns.

`tk1.sh`, each boot: `e200 reset`, a reference Nexus read of 0x0080_0000 (8 bytes) at 6 MHz, then at 6000, 20000 and
40000 kHz 50 times each: `e200 status` (IDCODE 0x1837_701D) and the same Nexus read, counted against the reference.

Prediction: 6 and 18.75 MHz 50/50 both. At 37.5 MHz, if the part needs 14 ns plus the DEVB's trace and Dory's pin
delays, some reads fail; if it meets 10 ns plus a little, they pass. I don't know the board's delay, so I'm not
predicting which: a failure at 37.5 MHz with 18.75 clean fits the erratum without proving it, and a clean 37.5 MHz
would mean the TDO valid time here is under 13.3 ns less the wiring, i.e. the erratum doesn't show at room temperature
on this part. Reads only, so a garbled TDO can't write anything.
