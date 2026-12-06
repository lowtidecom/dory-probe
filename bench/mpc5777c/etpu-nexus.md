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
