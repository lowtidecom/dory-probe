# Session C outbox: Dory e200 OnCE (branch mpc-c-once, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

## Done, and run on the board (2026-11-29, Dory 1C3EB85637B5D9F5 on JP7)

- `host/src/e200.rs` + `host/src/fake_e200.rs` + `dory e200 ...` (README, DORY-NEXT "e200 over OnCE").
- JTAGC -> ACCESS_AUX_TAP_ONCE -> OnCE: IDCODE 0x06A4401D, OnCE JTAG ID 0x07C1C01D, OSR read.
- Halt (OCR[DR]), resume, step, reset into debug (nRESET + OCR[DR|WKUP]: stops at the BAM's first instruction
  0xFFFFC000, PC valid). EVTI isn't wired and isn't needed for any of this; what it would add is Nexus-side
  event in/out (a halt or watchpoint signal with no JTAG traffic), which nothing here uses.
- GPRs, CR, SPRs (PVR 0x817F0000), memory by VLE `e_lwz`/`e_stw` with FFRA (Nexus 1 only on the z0h).
- First proof: PFCR0 0x18C780ED (the flashwhisperer value); MIDR1 0x56007400, MIDR2 0x00004200.
- SRAM: a stub's exports called (EABI, IAC1 stop): add 40+2 = 42, load32 of PFCR0 from the stub; and a free-running
  loop with `run-ram --swt-off` (`bench/mpc5606bk/`).
- `dory scan` names the part. `Dap::swj_pins` / `set_reset`. `DORY_TRACE=1` logs CMSIS-DAP traffic.
- 87 host tests pass; an IRSTAT8 mutant fails 5 of them.

## Findings (for session A's findings record / session B)

1. JTAGC Capture-IR is 0b00001; RM rev 2 §35.7.1 says 0b10101.
2. Test-Logic-Reset does not return the TAP from the OnCE to the JTAGC; only Pause-DR -> Update-DR does.
3. CTL[IRSTAT8] must be 1 in debugger-written CPUSCR images (AN4365 §2.6.2: "reserved" on e200z0). Clear, the
   injected e_ori took an exception.
4. MIDR1 0x56007400 / MIDR2 0x00004200 read PARTNUM 0x5600 'B', PKG 0b11101 (not in the RM's list), flash size
   fields 0, EE 0, major/minor mask 0/0. These don't match the RM's field descriptions for a 1 MB 144-pin
   5606BK with data flash; the mask fields 0/0 are what 0N13E (first mask) would give, unconfirmed.
5. MIDR1 is at SIUL + 0x04 (the register figure); the SIUL memory map table's text reads 0x000C (layout garble
   or an error: check the PDF).
6. After a reset into debug the SWT is on (SWT_CR 0x8000011B) and frozen while halted; run and it resets the part
   (RGM_DES 0x8004: F_POR + F_SWT).
7. J17 is at FAB: resets enter the BAM (halted at 0xFFFFCEA6, its serial wait loop).

## Probe incident

Mid-session the probe's CMSIS-DAP side stopped answering (BOOTSEL request accepted but no reboot); the owner
power-cycled it on another USB port and it hasn't recurred over the whole bench run. Cause unknown.

## Board left

Reset and running (in the BAM, as J17 has it). Lock released. Nothing written outside SRAM except SWT_SR/CR.
