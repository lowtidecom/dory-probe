# Session C outbox: Dory e200 OnCE (branch mpc-c-once, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

## Done (host, tested on the fake)

- `host/src/e200.rs`: JTAGC -> ACCESS_AUX_TAP_ONCE (0b10001), OCMD/OSR, OCR, DBCR0 (EDM first), DBSR,
  IAC1-4, CPUSCR (192 bits, WBBRlow at TDO), halt (OCR[DR]), reset into debug (nRESET + OCR[DR|WKUP]),
  resume (PCOFST/PCINV fix-up, DBSR cleared), step, GPR/SPR/CR access by stuffing VLE through CPUSCR,
  memory by e_lwz/e_stw with FFRA (the z0h has Nexus 1 only, no Nexus R/W block: AN4365 §3, RM §35.9),
  run-until-IAC1, MIDR decode, stub load/call (EABI r3-r10, r1, LR = stop, IAC1 at the stop).
- Every VLE word was assembled with CodeWarrior's mwasmeppc (-proc zen -vle) and read back from the .o.
- `host/src/fake_e200.rs`: bit-level TAP fake (JTAGC + OnCE + a small VLE core, SRAM ECC modelled).
- `dory e200 id|status|halt|go|step|regs|set-pc|reset [--halt]|peek|poke|read|run-ram|stub`.
- `dory scan` names the part from the IDCODE (`jtag::KNOWN_IDCODES`).
- `Dap::swj_pins` / `Dap::set_reset` (DAP_SWJ_Pins; the bs-host session wanted this hook too).
- `DORY_TRACE=1` prints every CMSIS-DAP request/response.

## Read on the board (2026-11-29, Dory 1C3EB85637B5D9F5 on JP7)

- The JTAGC's Capture-IR is **0b00001**, not RM rev 2 §35.7.1's 0b10101. Document finding.
- A Test-Logic-Reset does **not** take the TAP back from the OnCE: after ACCESS_AUX_TAP_ONCE then TLR,
  `dory scan` saw IR 10 bits capturing 0x201 (OSR: MCLK, running) and IDCODE 0x07C1C01D (the OnCE JTAG
  ID). Only the Pause-DR path gives it back (as RM §35.5.2.2 says). Consequence: anything that selects
  the OnCE must hand back with Pause-DR, or later JTAGC tools see the wrong TAP.
- OnCE JTAG ID 0x07C1C01D.

## Blocked

- The probe's CMSIS-DAP side stopped answering during the second `dory e200 status` (timed out at 60 s,
  no output); since then the first DAP_Info gets no response, the Dory interface (`dory info`) still
  answers, and `dory bootsel` is accepted but no boot ROM appears. Needs a power cycle of the Pico (board
  off first, per the bench's power order). Cause not found; candidate: the DAP thread stuck in the PIO
  JTAG shift (firmware a67507b) holding `dap_wire`. Next run uses DORY_TRACE to name the request.
