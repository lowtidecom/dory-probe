# Session F outbox: `dory check` model-free, and the e200 survey (branch check-e200-survey)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-11-30. The owner answered bs-unify's Q3: "take proposed, and build the e200 survey (check stage 2)".

## Tip (nothing pushed)

dory-probe `check-e200-survey` (worktree C:\dwt\dory-bs-guard), from master 4064ae7; the commit with this file is the
tip. `cargo test` in host: 174 pass.

## What was built

- **ST-specific reads out of `check`.** check.rs no longer reads any of these:
  - the STM32F42x/43x's option bytes, or their RDP and write-protection/PCROP findings;
  - the flash size (0x1FFF7A22);
  - DBGMCU_IDCODE (0xE0042000);
  - and it no longer makes the "PC in 0x1FFFxxxx is the boot loader" finding.

  They belong to `dulsec debug survey`, which doesn't have them yet, so they're listed in DORY-NEXT for whoever builds
  it. flash_f4.rs keeps the decoders, since `dory ob` uses them. A test now checks that none of those addresses is
  read, even on an ST part. Kept, because they're ARM-architected: DHCSR, DFSR, CFSR/HFSR, CPUID, the ROM table's
  outer PIDR, DWT_PCSR.
- **The e200 survey** (`check::survey_e200` and `findings_e200`; check stage 2 on an e200 chain) uses only what the
  e200 core and OnCE architecture give:
  - Core state from the OSR: running, halted in debug, waiting, stopped, checkstop, or held in reset.
  - Identity: PVR, SVR, and the JTAGC IDCODE from the scan.
  - **Exception state is read only when the core is found halted; this is the choice asked for.** That covers DBSR
    (read first), MSR, ESR with its bits named, MCSR, SRR0/1, CSRR0/1 and IVPR. The core is then parked, so it's left
    halted. A running core's exception registers are history, and reading them would hold it halted longer.
  - When the core is running, it takes PC samples, each by halting the core and resuming it. The default is 32
    samples (`--samples N`), 5 ms apart. PVR, SVR and IVPR are read during the first sample's halt.
  - The output says the sampling halts the core, unlike DWT_PCSR, and gives the total time halted.
  - Findings: checkstop; held in reset; halted, with where and why; ESR or MCSR set; every sample on one PC; a tight
    loop; samples inside IVPR's vectors (+0x00-0xFF).
  - Nothing is read from SIUL, RGM, SWT or the flash.
- **`check` leaves the core as found.**
  - With no `--list`, the boundary-TAP stage runs on the survey's own OnCE session, using the mpc5606b adapter with
    `reset_at_end` off. That's JTAGC scans only, with no reset.
  - `--list` (the pull pass) still resets into debug and resets the part to run at the end, and says so.
- Smaller changes:
  - The adapters now report how they left the core (`Target::left_as`).
  - The adapter's status lines go to stderr, so `check --json` and `bs --json` print clean JSON.
  - The fake e200's PVR is now the silicon value.
- **Tests:**
  - Four for the e200 survey on fake_e200: running, sampled and left running; found halted with ESR, left halted;
    held in reset; the vector and tight-loop findings.
  - The Cortex-M survey tests are updated, including the "no ST registers read" check.

## Bench (logs in bench/check-e200-survey-2026-11-30; read only: no flash writes, no EXTEST; each lock per run)

- **TRK-MPC560xB** (Dory 1C3EB85637B5D9F5, fold2), the core running in the BAM as E left it. Three clean runs:
  - OSR 0x201 [MCLK]; PVR 0x817F0000; SVR 0x00000000; IVPR 0x00000000.
  - 32 samples at 10.9 ms halted each (349 ms in all), every one in 0xFFFFCE9A-0xFFFFCEA8. Finding: a tight loop.
  - OSR 0x201 after, so the core was left running.
  - The boundary TAP reads 288 cells.
- **OPEN: the found-halted case has not been run on silicon.** It's tested only on fake_e200. `dory e200 halt` worked
  and `e200 status` showed the core halted before and after. But `check` failed at its first USB request (G6920).
  `dory e200 go` put the core back running. The branch was merged to master (fast-forward) with this case still open.
- **NUCLEO-F429ZI**: `check --list --bsdl` gives no findings, 100 of 112 pins floating, boundary 490, 1.7 s. That's
  the same as before, without the ST lines. `scan` and `check` run back to back with no trouble, and `check --json`
  parses.

## Findings (G6920-G6929, claimed for this session; G6920-G6921 used)

- **G6920** The MPC's Dory (1C3EB85637B5D9F5, fold2 firmware) stops taking CMSIS-DAP requests.
  - Symptom: `scan`, `check` and `e200 status` fail with "the probe didn't take the request within 5000 ms" at
    their first DAP_Info. The probe's vendor interface still answers (`dory info`).
  - It isn't this branch: master's binary (4064ae7) and plain `dory scan` fail the same way.
  - It came and went at first: a `check` would fail, then `e200 status` worked, then the next `check` worked. Then
    it stayed: `dory reboot` reported "the probe never went away within 10 s", and a later retry still failed.
  - The F429's Dory, on the same firmware, didn't show it.
  - Bench work on the MPC Dory stopped there, per the standing rule.
  - Later on 2026-11-30 the owner power-cycled its USB and the TRK board, and it still didn't come back on USB. It
    will be reset once a ChipWhisperer capture on the same hub can be paused. Until then, nobody touches the MPC
    Dory.
  - The trace of a failing run is check-next-run-stuck.trace: DAP_Delay answers, then the DAP_Info write times out.
- **G6921** On silicon the e200z0h in the MPC5606BK reads PVR 0x817F0000 and SVR 0x00000000. The fake had guessed
  PVR 0x81710000. SVR reads 0, so the z0h doesn't seem to implement it; the survey shows it and draws nothing from it.

## For `dulsec debug survey` (part knowledge, not in check)

- STM32F42x/43x: option bytes (RDP, WRP/PCROP), flash size, DBGMCU_IDCODE (DEV_ID, REV_ID), and "PC in 0x1FFFxxxx =
  the system memory boot loader".
- MPC56xx:
  - BAM against user code: a PC in 0xFFFFC000-0xFFFFFFFF is the BAM on the MPC5606BK, as tonight's run shows.
  - Censorship and the flash's protection state.
  - RGM's reset flags (FES/DES).
  - The SWT; the mode entry module's state; the PC's region (CFlash, DFlash, SRAM).

## Questions

**Q1 summary:** run the halted-case check once the MPC Dory is back (G6920). OPEN, waiting on the probe.
- Proposed: once the owner has reset the MPC Dory and it shows on USB again, run the halted-case check. It's read
  only:
  `dory e200 halt`, `dory check`, `dory e200 status` (expect the same PC), then `dory e200 go`.
- Detail: `dory reboot` didn't take, and a USB and board power cycle didn't bring it back. The reset waits on
  pausing a ChipWhisperer capture on the same hub. Reflashing isn't called for unless a reset doesn't bring it back.
- Example: under C:/h/locks/trk-mpc5606b.lock:
  `dory check --probe 1C3EB85637B5D9F5` should print "found halted: PC 0xffffce.., DBSR ..; left halted, as found".

**Q2 summary:** the default e200 sample count.
- Proposed: keep 32. That's about 0.35 s of halts in total, each about 11 ms at 1 MHz TCK over plain DAP_JTAG.
- Detail: `--khz` and E's engine path would shorten each halt; check uses the plain path today. 256 samples (the
  Cortex-M default) would hold the core halted for about 2.8 s.
- Example: `dory check --samples 8` for a lighter touch.
