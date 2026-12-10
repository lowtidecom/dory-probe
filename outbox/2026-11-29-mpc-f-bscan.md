<!-- Session F's outbox for branch mpc-f-bscan (MPC5606BK board checks and boundary scan), found uncommitted as
OUTBOX.md in the worktree C:\dwt\dory-mpc-f at the 2026-12-10 pause and copied here unchanged below this note. It's
out of date in one way: fdfc4c9 is merged into main, and `dory bs e200` became the mpc5606b adapter of `dory bs`
(DORY-NEXT, "Board checks and boundary scan on the MPC5606BK"). G6785-G6799 are in dulse-bench GAPS.md. -->

# Session F outbox: board checks and boundary scan on the MPC5606BK (docs/144 on the PowerPC side)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Branch `mpc-f-bscan` in dory-probe (worktree `C:\dwt\dory-mpc-f`), from master df369bf. Tip **fdfc4c9** (two
commits: c01c7d8 code, fdfc4c9 measure additions + stub + results). Not pushed, not merged. `cargo test` in `host/`
passes (45 lib tests, 13 of them new for this work, plus the integration tests). This outbox replaces session C's
committed `OUTBOX.md` in this worktree only and is NOT committed, so a merge keeps C's.

## What was built

- `host/src/bscan/e200.rs`: the `Port` trait (core memory through the OnCE, JTAGC scans, reset into debug) and
  `OnceBs`, which moves the one TAP between the JTAGC and the OnCE (ACCESS_AUX_TAP_ONCE in, Pause-DR out, never a
  Test-Logic-Reset). Only RM Table 35-3's documented instructions are loaded; `jtagc()` refuses anything else and
  refuses ACCESS_AUX_TAP_ONCE (only `mem()` hands over). On top: `probe_ir`, `survey` (GPDI against SAMPLE),
  `pulls_off`, `learn_pin`, `measure` (the F429's algorithm, plus held drivable pads learned by drive and
  pull-only pads by the pulls alone), `compare`, `diff_bsdl`, `siul_clock_on`.
- `host/src/bscan/siul.rs`: the SIUL as a `PinList` (PCR words, PGPDO/PGPDI bit order from RM §20.5.3), so the
  existing `pins::check` (pull pass + walking test) runs unchanged; a board CSV reader.
- `host/src/bscan/fake_mpc.rs`: a simulated MPC5606BK at the `Port` level (SIUL words, pads with board nets, a
  boundary register in NXP's bidir+control layout, SAMPLE turning pulls off, EXTEST resetting the part, an IR log).
  Tests: undocumented opcodes refused, IR lengths, EXTEST forces a reset into debug, survey, pulls-off, measure
  against the fake's own BSDL and back through write-bsdl, walking test finds a short, nothing driven against
  another chip's output. `nxp_bsdl_parses_when_present` reads NXP's file only if it is unpacked locally.
- `host/src/bscan/measured.rs`: a BIDIR role (one cell that captures and drives, written as BC_7), and
  `write_bsdl_with` for opcodes from a document.
- `host/src/bscan_e200_cli.rs` + one dispatch line and the usage line in `main.rs`: `dory bs e200 list | ir |
  survey | pulls-off | pins | measure | write-bsdl | diff`. Every probe command resets into debug first, turns the
  SIUL clock on, and ends with IDCODE loaded and nRESET pulsed with no debug request.
- `bench/mpc5606bk/trk-pins.csv` (the tool's board file: test yes / pull / skip per pad) from
  `trk-schematic-pins.csv` + `.md` (every LQFP144 pad against schematic Rev. D, data sheet Table 2, RM Table 4-1).
- `bench/mpc5606bk/stub_board/` (stub.c, stub.lcf, build.sh, stub_board.json) and `stub_image.py` (S-record + map
  to `dory e200 stub`'s image). CW MCU 10.5 `mwcceppc` with the brief's flags, `-sdata 0 -sdata2 0`.
- `bench/mpc5606bk/results-2026-11-29/`: every run's log and JSON, the measured map, and the measured BSDL.
- BSDL zips unpacked under `bsdl/nxp/` (gitignored, not committed).

## Bench numbers (Dory 1C3EB85637B5D9F5 on JP7, 1 MHz TCK, lock held per run)

| Run | Result | Time |
|---|---|---|
| `bs e200 ir` (twice) | Capture-IR 00001; IDCODE 32 bits (0x06A4401D); SAMPLE/PRELOAD 00010 288; SAMPLE 00011 288; BYPASS 1; EXTEST 288 (only the safe image ever in the latches) | 0.04 s |
| `bs e200 pins --no-walk` | 117 pads: F 87-89, H 11, L 17-19 (below) | 2.0 s |
| `bs e200 pins` (twice) | 73 pads driven, **no shorts**; the second run `--against` the first: no differences | 3.0 s |
| `bs e200 measure` (three runs) | 96 pads mapped; 81 driven high and low under EXTEST by their own cells, **81 of 81** followed; cell map identical run to run | learn 8.1 s, EXTEST 0.3 s |
| `bs e200 survey` (against the measured BSDL) | 162 of 162 GPDI/SAMPLE readings agree | 0.4 s |
| `bs e200 pulls-off` | pulled up, SAMPLE held: 86/86 at 10 ms, 85 at 30, 81 at 300, 41 at 1 s, 0 at 3 s; pulled down: 86/86 at 3 s | 9 s |
| `e200 stub` board stub | 406 bytes loaded in 253 ms; calls 10-12 ms | |

Stub calls (`dory e200 stub --image bench/mpc5606bk/stub_board/stub_board.json init leds:0x5 keys adc:0 adc:1 ...`
after `dory e200 reset --halt`): `init` 0x80000003 (ADC_0, ADC_1 and the SIUL running); `leds:0x5` PGPDI2 0x05000000
(PE4, PE6 low: LEDs 1 and 3 lit); `leds:0xA` 0xFA000000 (LEDs 2 and 4); `keys` 0xF (S1-S4 released, high); `adc:0` (pot,
PB4) 0x000801BF: VALID, 447 of 1023, about 2.2 V of 5 V, the same twice; `adc:1` (light sensor, PB5) 0x0008034A, 842.
Nobody saw the LEDs: the GPDI read-back is the evidence.

## The BSDL match

**No NXP BSDL matches this part.** The four zips are all the MPC5604B: 236 cells, IDCODE part number 0xAE41. The
MPC5606BK's register is **288 cells** (SAMPLE and EXTEST both, by shifting), IDCODE 0x06A4401D. On the board this is
LQFP144 (MIDR1 PKG 0b11101, schematic U1), so the closest is `MPC5604BLQFP144BSDL.bsdl` (2008, "TQFP144" pin map).
Against it by port: all 81 measured bidir ports exist in it with the same shape (a BC_6 bidir cell, its control cell
one below, off at 0, Z), but only 4 (PAD_5, PAD_6, PAD_34, PAD_35, cells 0-7) have the same numbers; the rest are
shifted by 8 to 52 cells and reordered in places. The two TQFP files are older (entity `jpc5604b`) and differ from the
LQFP144 one only in four internal cells' types.

The measured BSDL (`results-2026-11-29/mpc5606bk_lqfp144_measured.bsd`, `dory bs e200 write-bsdl`): 288 cells,
94 ports, 175 measured cells (81 BIDIR + 81 CONTROL, 13 INPUT), 113 written as INTERNAL "not measured"; opcodes from
RM Table 35-3 with their measured lengths, no PIN_MAP. No NXP text in it.

## Pins against the schematic

Pull pass classes, read against `trk-schematic-pins.csv`:

- H, as drawn: PA9 (FAB strap: **J17 at 1-2**, every reset enters the BAM, as session C saw), PB2 (R73 10 k up on
  U10's input), PB5 (light sensor, 4.1 V by the ADC), PE0-PE3 (keys: **J26 fitted, J25 KEY_PULL to P5V**), PE4-PE7
  (LEDs: **J27 fitted**, the anode resistors hold the pad up).
- L, as drawn: PA8 (ABS strap: **J18 at 2-3**), PB4 (pot wiper at 2.2 V, under VIH: **J30 fitted**).
- F, nothing driving: the 73 free header pads; PA1 (the SBC's ~INT: not asserted), PC6/PC7 (LIN TXD/RXD through
  J13/J14 2-3: those jumpers are at 1-2 or off), PG6-PG9 (DIP: switches open or J28 off), PH1-PH3 (J38 SPI to the SBC:
  not fitted, as session A's board file says).
- L, another chip or unexplained: PC11 (CAN RXD from the MC33905), PD15 (MUX_OUT), PH0 (MISO: J38 is said not
  fitted, so this one is odd), and the input-only ADC pads PB6, PB7, PD2-PD11 (header-only by the schematic) read 0
  under both pulls while PB8, PB9, PD0, PD1 float (Q3).
- PB3 (OSJTAG RXD via U12) and PC10 (CAN TXD) read F in the first run and L in the three after. PH3 is slow: in both
  walking tests the first four driven pads (PA0, PA2, PA3, PA4) show "PH3 not back at its pull", nothing after; not a
  short (one way only, and it stops).

Nothing was driven on a pad the board file marks pull or skip; the 81 EXTEST pads are the 73 free headers, the
4 LEDs and the 4 keys. Every run ended with the JTAGC holding IDCODE and the part reset to run (into the BAM).

## Silicon and document findings (G6785-G6799, for GAPS.md)

- **G6785** NXP publishes no BSDL for the MPC5606BK; the MPC5604B files don't fit it (288 vs 236 cells, part number
  0x6A44 vs 0xAE41, other cell numbers). The measured BSDL above is the only one for this part.
- **G6786** After a reset into debug (halted at 0xFFFFC000, before the BAM) every peripheral is frozen: ME_RUN_PC0 0,
  ME_PS1/PS2 0. The SIUL then reads its reset values and **drops writes with no error** (a PCR write read back
  unchanged). RUN_PC0 on and DRUN re-entered fixes it (`siul_clock_on`). Anything that drives pins from a reset-halted
  part has to do this.
- **G6787** SAMPLE turns the pads' weak pulls off, as RM §35.8.4.5 says, seen on silicon: pulled up then held in
  SAMPLE, floating pads keep the level for 10 ms or more and lose it by 3 s (pulled down they stay). So every SAMPLE
  here is IR SAMPLE, one DR scan, IR IDCODE in one probe command.
- **G6788** EXTEST asserts the internal reset (RM §35.8.4.3): after it the core is out of debug mode and the SIUL at
  reset; `measure` does all core work first and resets into debug after.
- **G6789** The Arm `dory bs` path must never touch this part: `connect_jtag` does a DAP transfer, which shifts the
  JTAG-DP's DPACC (0b1010, in 5 bits 01010) into the JTAGC, a "Factory Debug Reserved" code. Not guarded yet (Q1).
- **G6790** Every MPC5606BK pad with a boundary cell measured so far is a bidirectional cell with its control cell
  one below it, enable 1, off 0. Input-only pads (PB8, PB9, PD0, PD1 measured) are one input cell.
- **G6791** Capture-IR is 00001 on silicon and in NXP's BSDL; RM Rev. 2's text says 10101 (session C's finding,
  confirmed twice more).
- **G6792** PB6, PB7, PD2-PD11 (input-only, analog) read 0 in GPDI under both pulls; PB8/PB9/PD0/PD1 don't (Q3).
- **G6793** PH3 (J38 to the SBC's ~CS) settles slowly at the start of a walking test (repeatable); PB3 and PC10
  changed class between the first run and later ones.
- **G6794** The MPC5604B BSDL has PAD_27 (PB11) and PAD_60 (PD12) at package pins 81/82, which are VSS_HV_ADC1 and
  VDD_HV_ADC1 on the MPC5606BK; the TRK routes them through J19/J20, which must be at 2-3 for this part. Skipped here;
  J19/J20's position isn't known.
- **G6795** Pads with no cells mapped: PB3, PH3 (didn't follow their pulls), PA8, PA9, PB2, PB5 (held, pull only),
  PB4, PB6, PB7, PD2-PD11, PC11, PD15, PH0 (held low, pull only), the four JTAG pads (no cells, as in NXP's file).
- **G6796** CodeWarrior's `mwldeppc` dead-strips every export but the entry: a stub needs `FORCEACTIVE` in its lcf.
- **G6797** Dulse-written stubs wait for the VLE back end: below.
- **G6798** (2026-11-30, Q3) PB4-PB7 and PD2-PD11 have no weak pulls: written 0x0103 or 0x0102, their PCRs read
  back 0x0100 (WPE and WPS don't stick; IBE does), as RM Table 20-10 gives the type I pad ("pad dedicated to ADC":
  APC and IBE only). PB8, PB9, PD0 and PD1 keep WPE/WPS and follow the pulls (GPDI 1 up, 0 down). With nothing on
  them, PB6, PB7 and PD2-PD11 convert at 0x078-0x13B on ADC_0 (12-31% of the reference), creeping up over
  successive conversions (a floating node charged by the sampling), so GPDI reads 0: the pull pass's "held low" on
  them is a pad with no pull floating below VIL, not a short. The control pads read as before (PB4 the pot 0x1C0,
  PB5 the light sensor 0x355-0x382, GPDI 1). Proposed: the pull pass reads each PCR back after writing a pull and
  classes a pad whose WPE didn't stick as "no pull" (model-free, any part). Logs:
  bench/mpc5606bk/results-2026-11-30/q3-stub*.log on dory-probe branch bs-unify; stub exports `adcp`, `padr`.
- **G6799** (2026-11-30) `dory scan`'s IR-length scan ended by shifting zeros, so its Update-IR loaded 00000 into an
  e200's JTAGC for a few TCKs (not one of RM Table 35-3's opcodes), and the SWD half then ran its TMS traffic past the
  same TAP. Fixed on bs-unify: the fill ends in ones (BYPASS), and SWD isn't tried on a chain with an e200.

## What Dulse-written stubs need (V5-V8)

`dulsec debug stub` for an e200 needs: VLE code generation (V6-V8); the EABI calling convention (r3-r10 in, r3 out,
r1 16 below the stack top for the LR save, as `e200::call_stub` sets up); no small-data base (`-sdata 0`: nothing
sets r2/r13 before a call); and stubimg.rs's placement for PowerPC relocations (R_PPC_ADDR16_HA/LO, R_PPC_ADDR32,
R_PPC_VLE_REL24 / REL15 / REL8 at least) where today it has the three Arm kinds. The model side needs ME (RUN_PC,
MCTL, GS), SIUL (PCR, GPDO/GPDI/PGPDI) and ADC_0 (MCR, MSR, ISR, NCMR0, CDR) protocols, which session A's model has.
`dory e200 stub` loads the same JSON; the C stub here is the reference to compare against.

## Questions

**Q1 summary:** guard the Arm `dory bs` commands against an e200 TAP.
- Proposed: in `main.rs`'s `connect_jtag`, before the DAP transfer, read the IDCODE and refuse 0x06A4401D (and any
  part `jtag::known_part` names as e200), pointing at `dory bs e200`.
- Detail: today nothing stops `dory bs sample --irs 5 --index 0` from loading 01010 into the JTAGC (G6789). Left
  undone because it touches the Arm path outside this session's files.
- Example: `dory bs length --bsdl X --irs 5 --index 0 --probe 1C3E...` -> "the chain's TAP is an MPC5606BK (e200
  JTAGC): use dory bs e200".
- Done (2026-11-30): bs-e200-guard, merged; then `dory bs` became one command set over target adapters (bs-unify).

**Q2 summary:** the DIP switch pads PG6-PG9 stay pull-only.
- Proposed: yes, until someone looks at SW1: a closed switch puts the J29 rail on the pad through RP2 (10 k), which
  is safe, but the drawing isn't certain.
- Detail: they read F (open, or J28 off), so they'd be measurable with `test = yes`.
- Example: `PG6,dipswitch,yes,...` in `trk-pins.csv`.
- Decided (owner, 2026-11-30): as proposed. PG6-PG9 stay pull-only until someone looks at SW1; nothing to build.

**Q3 summary:** why PB6, PB7, PD2-PD11 read 0 under both pulls.
- Proposed: a stub run converting those ADC_0 channels while each pad is pulled up, then down, and the RM's pad
  type table for whether their pulls or input buffers exist.
- Detail: they are input-only analog pads on headers only; PB8/PB9/PD0/PD1 of the same kind float normally.
- Example: `dory e200 stub --image stub_board.json init adc:N` with the pad pulled up, then down.
- Decided (owner, 2026-11-30): as proposed. Done after the bs unify work: G6798 (no pulls on those pads; they float).

**Q4 summary:** where the board's pad table lives.
- Proposed: `trk-pins.csv` moves into the dulse board file as `[pinscan]` once `dulsec debug pins` writes SIUL
  lists; until then the CSV + `dory bs e200 list` stand in.
- Detail: the F429's list comes from the model; there's no SIUL writer in dulse yet.
- Example: `dulsec debug pins hw/boards/trk-mpc560xb --out L.json` giving the same list `dory bs e200 list` does.
- Decided (owner, 2026-11-30): as proposed. `trk-pins.csv` stays as it is; the move to `[pinscan]` waits on
  `dulsec debug pins` writing SIUL lists (listed in DORY-NEXT's open items on bs-unify; the command is now
  `dory bs list --target mpc5606b`).

## DORY-NEXT section (draft)

```markdown
## Board checks and boundary scan on the MPC5606BK (docs/144 on e200, 2026-11-29, branch mpc-f-bscan)

`dory bs e200 list | ir | survey | pulls-off | pins | measure | write-bsdl | diff` (src/bscan/e200.rs, siul.rs,
bscan_e200_cli.rs; fake in bscan/fake_mpc.rs). One TAP: core memory through the OnCE, boundary scan through the
JTAGC, the TAP moved by ACCESS_AUX_TAP_ONCE and Pause-DR, never TLR; only RM Table 35-3's instructions. Every run
resets into debug, turns the SIUL clock on (frozen after a reset into debug, it drops writes silently), and ends
with IDCODE loaded and the part reset to run. Board file: bench/mpc5606bk/trk-pins.csv.

On the TRK-MPC560xB: IR 5, capture 00001; IDCODE 32, SAMPLE/PRELOAD, SAMPLE and EXTEST 288, BYPASS 1. No NXP BSDL
fits (the MPC5604B's are 236 cells). Pull pass 117 pads in 2 s, walking test 73 driven in 3 s, no shorts,
repeatable. measure: 96 pads mapped, 81 confirmed under EXTEST (free headers, LEDs, keys), each a bidir cell with
its control below it; written as a 288-cell BSDL (bench/mpc5606bk/results-2026-11-29). GPDI against SAMPLE
162/162. SAMPLE turns the pulls off: a pulled-up floating pad holds 10 ms or more, gone by 3 s. Board stub
(bench/mpc5606bk/stub_board): LEDs, keys, ADC_0 on the pot and light sensor, 11 ms a call.

Open: guard the Arm `dory bs` path against the e200 (it would load the factory code 01010); PB6/PB7/PD2-PD11 read
0 under both pulls; Dulse-written stubs wait for VLE codegen (V6-V8) and PowerPC relocations in stubimg.rs.
```
