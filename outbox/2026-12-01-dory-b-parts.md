# Session B outbox: part files, docs/147 steps 1-3 (branch dory-b-parts, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-11-30 late evening into 12-01. Brief section B of dulse-bench `briefs/dory-agents-and-parts.md`, dulse-design
docs/147 §147.10 steps 1-3 (decided Q1-Q7). From master 8ab26ed, with master d744d0c (session C, serve and MCP)
merged in at the end. Merged to master, NOT pushed.

## What was built

Step 1, the types and loader:

- `parts/stm32f42x.toml` and `parts/mpc5606b.toml`, format 1. Sections `[part]`, `[identify]`, `[debug]`, `[memory]`,
  `[survey]` (F42x only), `[trace]` (F42x only), `[pins]`, `[bscan]`. Every section has a `checked` line saying where
  it was last run on a bench, and every entry a `cite`. Both are `source = "hand: ..."`: there's no `dulsec gen
  dory-part` yet.
- `host/src/parts.rs`: the serde types (`deny_unknown_fields` everywhere), `PartFile::validate`, the set (`Set`)
  with its checks, picking (`pick_jtag`, `pick_swd`), and the board file (§147.7). The two files are built into the
  binary with `include_str!`, so the wasm build has them too.
- A file is refused for an unknown key, `format` other than 1, an unaligned address, a value outside its mask, a
  pin op on a register the write order doesn't list, a survey value that doesn't fit its bits, opcodes that don't
  fit the IR. The set is refused for two parts with one name, two files claiming one IDCODE (version nibble
  ignored), or two with one SWD identity (DPIDR, ROM table, reads).
- Picking: the chain's IDCODEs, else over SWD the DPIDR and the outer ROM table's designer/part, then the file's
  reads (the F42x's DEV_ID at 0xE0042000) only when those matched. The pick is one line on stderr and the
  result's `part` field (`name`, `title`, `part_source` builtin/external, `by`), not repeated after.
- `dory parts list` and `dory parts show NAME` (`--pins` for the whole pin table in `--json`). `--part NAME` and
  `--parts DIR` on every probe command; a bad file in `--parts` stops the command before the probe is opened.
  Inside `dory serve` `--parts` is refused per request (set it when the session starts).
- `jtag::is_e200` and `known_part` read the set: the `KNOWN_IDCODES` table is gone.
- `dory check` prints the part's reads again (Q2): RDP, nWRP/SPRMOD, BOR_LEV, flash size, DEV_ID/REV_ID, all
  decoded from the file, and a finding when the PCs are in the part's boot ROM (`[memory] boot_rom`: the F42x's
  system memory, the MPC's BAM). check.rs itself still has no part code.
- `dory swo` routes SWO with the file's `[trace] swo_enable` (DBGMCU_CR) and refuses a part with none. The
  ARM-architected TPI/ITM writes stay in Rust.
- The fake `f4` bench now reads as an F42x (ROM table designer 0x020 part 0x411, DEV_ID 0x20036419), so the goldens
  show the pick.

Step 2, pins:

- The F42x's 114 pins come from `dulsec debug pins examples/nucleo_f429zi_eth` (dulse eb3015ca), the MPC5606B's
  121 from `siul.rs` through the old `dory bs list`, both through `scripts/part_pins_from_list.py` (kept: it's how
  the F42x file gets regenerated until `dulsec gen dory-part` exists). PB11 and PD12 are out of the MPC file:
  they aren't GPIOs on the LQFP144. Pins have `roles` (swdio, tck, osc_in, ...), the MPC ones `port = "PAD_n"`
  for the BSDL, and PB4-PB7/PD2-PD11 `no_pull = true` (G6798). **NOTE:** nothing reads `no_pull` yet, the pull pass
  still classes those pads as before (DORY-NEXT's open proposal).
- Board files, CSV `pin,test,net,expect,why`: `bench/f429/nucleo-f429zi-pins.csv` (new, from dulsec's labels and
  never-drive pins) and `bench/mpc5606bk/trk-pins.csv` (rewritten into this form, the schematic class folded into
  `why`). A `net` only one row names is a label; two rows with one net are expected joined.
- `dory pins`, `check` (new `--pins`, and `--board`) and `bs survey|pulls-off|pins|measure` take the part file's
  pins with `--board`, or `--list` as before (not both). The debug wire's own pins are left alone by role (SWD:
  PA13/PA14; JTAG: TCK/TMS/TDI/TDO/nTRST).
- `siul.rs` is deleted. `fake_mpc.rs` models the SIUL and the JTAGC opcodes itself from the RM, so it checks the
  part file rather than agreeing with it.

Step 3, boundary scan:

- `Kind` and `KNOWN` are gone. `bscan/stm32f4.rs` is now `adi_tap.rs` (shape `adi-jtagdp-plus-boundary-tap`,
  `AdiTapBs`), `bscan/mpc5606b.rs` is `e200_jtagc.rs` (shape `e200-jtagc-once`), and `bs` picks by the part file's
  `[bscan] shape`. The e200 shape's opcodes, not-loaded list and BSDL port names come from the file
  (`Opcodes::from_part`). A chain no file names still gets the Arm shape when `--bsdl` matches one of its TAPs.
- `--target` and `bs list` are gone, no aliases. The JSON's `adapter` is now `shape` plus `part`.

Still part-specific Rust after this: the MPC's SWT-off and SIUL-clock-on after a reset into debug (`me` and
`siul_clock_on` in `e200_jtagc.rs`, §147.4's `[after_debug_reset]`), `core_hz`, `flash_f4.rs`, `flash_mpc56.rs`.
Those are steps 4-6.

## Checks

- `scripts/ci-local.sh host wasm`: green on the branch before the merge and on the merged tree (229 tests in host,
  clippy `-D warnings` clean for host and wasm32, `web/` builds). `fwtests`/`fwbuild` not run: no firmware change.
- Each guard broken by hand once, test failed, put back, passed:
  - IDCODE claims check off: `two_files_claiming_one_idcode_fail_the_set` failed.
  - the alignment check off: `a_bad_address_fails_to_load` failed.
  - GPIOA's PUPDR at +0x08 in the shipped F42x file (65 places): `the_f429_part_file_on_a_fake_board` failed with
    "PA0: Some(L), expected F" (the file still loads; only the board can tell).
  - PA8's PCR word moved to PA10's in the MPC file: two `fake_mpc` tests and two `parts_board` tests failed.
- `tests/parts_board.rs`: the F42x file on a fake STM32 GPIO board (a PE9-PE11 short, PF10 to ground, pull-downs on
  PB0 and PC13): classes, the one short, the SWD pins untouched, every register put back. The planted PUPDR offset
  as a test of its own. The list the part file plus board file make is dulsec's list for the F429
  (`tests/data/nucleo-f429zi-dulsec-list.json`) and the 2026-11-29 TRK runs' `trk-list.json`, pin for pin (ops,
  input bits, skipped, never driven, expect, nets).
- CLI: goldens for `parts list`, `parts show` both parts, `pins` with a board file; a test for `--parts` override
  (external), a twin file refused (exit 2), and `--part`.

## Bench

F429 (D63AAE3CF3F431C4, lock level `debug`), under `nucleo-f429.lock`, SWD only, nothing written to flash. Logs in
`bench/parts-2026-12-01/f429/`.

| Check | Result |
|---|---|
| `dory scan`, `check`, `swo`, `pins`: the part with no `--part` | `stm32f42x (DBGMCU_IDCODE DEV_ID 0x419 at 0xe0042000)` each time |
| `dory check` part reads | RDP level 0, nWRP 0xFFF both banks, BOR off, 2048 KB, DEV_ID 0x419 REV_ID 0x2003; 0.42 s |
| `dory swo` (ramtest in SRAM, COM96 read 4 s) | 38 `slow=N` values in 4 s, as on 2026-11-29, but 3 bytes garbled |
| swo A/B, master 8ab26ed vs branch, 3 reads each | master 38/34/38 good lines, 0-3 bad bytes; branch 36/39/38, 0-1 bad bytes: same on both (G7063) |
| `dory pins`: master's binary on dulsec's list, then the branch on the part file + board file `--against` it | the same 112 tested, 100 F, 5 H, 5 L, 2 A, the PA3-PA6 RC net; "no differences"; 3.60 / 3.70 s |
| bs reruns (`length`, `ir`, `survey`, `measure`) | NOT run: raw JTAG is refused at level `debug` |

The JTAG IDCODE pick on the F429 is only checked on the fake, for the same reason.

TRK (1C3EB85637B5D9F5), one try under `trk-mpc5606b.lock` at 23:37, no reset, no halt planned (`scan --jtag-only`,
then `check --samples 0`, which needs neither). The chain read ONE TAP, IDCODE 0x07C1C01D, IR 10 bits: NOT the
MPC5606BK (0x06A4401D, IR 5). So that Dory is wired to another target, probably the CW308T MPC5777C (manufacturer
0x00E, Freescale). `scan` said "no part file names IDCODE 0x07c1c01d", as it should. `check` then tried SWD on that
chain (G7065) and stopped with no SWD port. No retry, and nothing else run there. `dory bs length/sample/ir` weren't
going to be run anyway: on the e200 shape they reset into debug (G7066). So nothing of step 3 ran on silicon
tonight, on either board.

## Merge

Master moved during the session (session C: serve, MCP, the CLI into the library as `base_cli.rs`). Merged master
in; conflicts in `cli.rs` (Ctx has C's `level` and this `part`), `commands.rs`, `check_cli.rs`, `main.rs` (C's, with
`scan`'s part pick moved into `base_cli.rs`) and the README. Goldens re-blessed: only `commands.json` changed.

## Findings (G7063-G7066, appended to dulse-bench GAPS.md, not committed: the file has other sessions' lines in it)

- G7063 SWO at 1 Mbaud garbles a few bytes every few seconds, on master's `dory swo` as on this one.
- G7064 The MPC Dory reads IDCODE 0x07C1C01D (IR 10), not the MPC5606BK.
- G7065 `check` and `scan` try SWD on a JTAG chain no part file names (only known e200 IDCODEs are spared).
- G7066 `bs length/sample/ir` reset an e200 into debug although they only need the JTAGC.

## Not done

- No `parts/index.toml`: with two built-in files, parsing both at start is cheaper than an index.
- No measured cell maps shipped (Q7 allows it): `cells = "bsdl"` in both files, `--bsdl`/`--map` as before.
- `quirks` in `[bscan]` is data only: the e200 shape's code still has those behaviours built in.
- `[after_debug_reset]`, `[clocks]`, `[flash]`, `[[dangerous]]`: later steps or other sessions.
- docs/147 step 1's "bench: both boards picked": the F429 only (G7064).

## Questions

**Q1 summary:** where is the TRK, and which Dory should B's step-3 reruns use? (blocks the e200 reruns)
- Proposed: the owner says what 1C3EB85637B5D9F5 is wired to now; the reruns of `bs length/ir/survey/measure` wait
  for the TRK back on a Dory and its core answering (G7032).
- Detail: tonight's chain is IDCODE 0x07C1C01D with IR 10. Nothing was reset or retried on it.
- Example: `dory scan --jtag-only --probe 1C3EB85637B5D9F5` shows `0x06a4401d MPC5606BK (e200z0h)` again.

**Q2 summary:** no SWD on a JTAG chain whose TAPs are all non-Arm? (G7065)
- Proposed: yes: `scan` and `check` skip SWD when every IDCODE on the chain has a manufacturer other than ARM's
  (bits 11:1 not 0x23B), and say so; `--swd-only` still forces it.
- Detail: the e200 guard only covers IDCODEs a part file names. Tonight an unknown Freescale TAP got the SWD
  switch and a DPIDR request. Only DR states and Test-Logic-Reset, so no IR was loaded, but it's an unknown part.
- Example: `dory check` on the 0x07C1C01D chain prints "SWD: not tried: the chain's TAPs aren't Arm's".

**Q3 summary:** let `bs length/sample/ir` on the e200 shape skip the reset into debug? (G7066)
- Proposed: yes, connect without the reset for the commands that never touch the core, as `check`'s stage 4 does.
- Detail: today any `bs` command on the MPC resets it, so a core that won't enter debug blocks even a length read.
- Example: `dory bs length --probe 1C3EB85637B5D9F5` on a TRK with a stuck core gives 288.
