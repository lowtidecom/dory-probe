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

- `scripts/ci-local.sh host wasm`: green on the branch before the merge and on the merged tree (231 tests in host after the OnCE fix,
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
| bs reruns (`length`, `ir`, `survey`, `measure`) | not run that night (raw JTAG refused at level `debug`); run 2026-12-01 late morning, below |

F429 bs reruns, 2026-12-01 late morning. The owner's BOOTSEL press put the F429 Dory back at level `full` (10:44).
From master 06ae7d7 (B merged), under `nucleo-f429.lock`, `--probe D63AAE3CF3F431C4`, the part with no `--part`.
Logs in `bench/parts-2026-12-01/f429/bs/`. The same board file, ST's LQFP144 BSDL and drive policy as bs-unify (no
new EXTEST pins).

| Run | Result |
|---|---|
| `scan --jtag-only` | `part stm32f42x (IDCODE 0x06419041)`: the JTAG IDCODE pick, on silicon now |
| `bs length` | 490 (the BSDL says 490), TCK 10 MHz |
| `bs ir` (`--dp-bsdl CortexMx.bsd`) | the boundary TAP BYPASS 1, EXTEST/SAMPLE/PRELOAD 490, IDCODE 32, capture 11101; the DP's 14 rows as documented; EXTEST with the safe image captured 211 ones (210 on 2026-11-30) |
| `bs sample` | 110 pins, 99 high |
| `bs survey --board` | 215 agree, 3 differ: PA1 up and down, PH0 up (both clocks, `check` calls them active; 217/218 on 2026-11-30, PA1 only) |
| `bs measure --board`, twice | 99 learned, 97 driven under EXTEST, 97/99 against ST's BSDL (PA3, PA6: the RC net), noisy [388, 409]; 8 s each |
| measure1.json against bs-unify's measure1.json (2026-11-30) | byte for byte the same file |
| measure2.json against it | the same pins and cells; the safe image differs only at the noisy cells 388 and 409 |
| `check --samples 0` | no findings, 0.36 s |

The first try passed no `--bsdl` and every `bs` command stopped with "the opcodes come from the part's BSDL: --bsdl
FILE" (logs in `bs/try1-no-bsdl/`). That's how master was before B too (8ab26ed says the same), not a regression;
`cells = "bsdl"` in the part file means the user's file. So step 3 on the F429 is done: picking the adapter from the
part file changes nothing on the chain. The e200 reruns on the TRK waited for W8 (Q1), below.

TRK bs reruns, 2026-12-01 after W8 (the TRK power-cycled 10:10, healthy since). From master 3102042, under
`trk-mpc5606b.lock`, `--probe 1C3EB85637B5D9F5`, the part with no `--part`, the committed measured BSDL
(`bench/mpc5606bk/results-2026-11-29/mpc5606bk_lqfp144_measured.bsd`) and `bench/mpc5606bk/trk-pins.csv`. Only the
Q1 runs: no `check` (it would read the BAM's PCs), no other EXTEST than measure's. The script stopped if `scan`
didn't show the JTAGC. Logs in `bench/parts-2026-12-01/trk/bs/`.

| Run | Result |
|---|---|
| `scan --jtag-only` | `0x06a4401d MPC5606BK (e200z0h)`, `part mpc5606b (IDCODE 0x06a4401d)`, SWD not tried |
| `bs length` | 288 (TCK 1 MHz: auto needs the OnCE on an e200 chain) |
| `bs ir` | IDCODE 32, SAMPLE/PRELOAD, SAMPLE and EXTEST 288, BYPASS 1, ACCESS_AUX_TAP_ONCE not loaded; capture 00001; EXTEST with the safe image captured 11 ones: all as bs-unify's; the opcodes now from the part file |
| `bs survey --board` | 188 agree, 0 differ, 23 pins with no input cell (bs-unify: 162, 0, 36) |
| `bs measure --board --held`, twice | 97 and 96 pins mapped (73 floating, 8 held, 16 and 15 pull only), 81 driven under EXTEST each time, no noisy cells |
| the maps against bs-unify's measure1/2.json | all 95 pins bs-unify mapped: the same cells; IDCODE, IR, length, safe image the same. New entries: PAD_19 (both runs) and PAD_42 (run 1), pull-only pads whose pulls moved no cell |
| against 2026-11-29's measure3.json | the same cells for every pin; only the `extest` wording differs ("board"/"list", "pad"/"pin"), plus PAD_42 |

The survey's 13 extra pins (PA1, PB8, PB9, PC6, PC7, PD0, PD1, PG6-PG9, PH1, PH2) are pull-only pads. The committed
BSDL has an INPUT cell for each (PA1 = PAD_1 cell 213, PB8 = PAD_24 cell 150, ...), and all 26 readings agree. The
port names are the same as before B (PA1 to PAD_1 both ways), so I think bs-unify's survey ran on an older measured
BSDL ("measure2's BSDL" in its outbox) that didn't have the pull-only input cells yet. That file isn't in the repo,
so not checked. Each `bs` command leaves the part reset to run, as before (G7066 is about the reset into debug at
the start). So step 3 is done on both boards.

TRK (1C3EB85637B5D9F5), one try under `trk-mpc5606b.lock` at 23:37, no reset, no halt planned (`scan --jtag-only`,
then `check --samples 0`, which needs neither). The chain read ONE TAP, ID 0x07C1C01D, IR 10 bits. That's the
MPC5606BK's e200 OnCE TAP (doctor expects OnCE JTAG ID 0x07C1C01D, and the OnCE's IR is the 10-bit OCMD): the JTAGC
had handed the chain over (ACCESS_AUX_TAP_ONCE still in effect) and `scan`'s Test-Logic-Reset didn't take it back,
as seen on the bench 2026-11-29 (e200.rs: only a DR scan through Pause-DR does). So it's the TRK in the G7032 state,
NOT another target. The first version of this outbox said the Dory had been moved to another board (the CW308T
MPC5777C?); that was wrong, the coordinator caught it. `scan` said "no part file names IDCODE 0x07c1c01d", and
`check` then tried SWD on that chain (G7065) and stopped with no SWD port. No retry, and nothing else run there.

After that: `parts/mpc5606b.toml` names the OnCE TAP (`[debug] once = { idcode = 0x07C1C01D, ir_len = 10 }`), the
set counts it as one more IDCODE claim, `is_e200` covers it (so no SWD and no Arm path on that chain), and `dory
scan` on a lone OnCE TAP picks `mpc5606b` ("OnCE JTAG ID 0x07c1c01d: the e200 OnCE TAP left selected") with a
finding saying a `dory e200` command hands the chain back and, failing that, a power cycle. Tested on the fake
(`tests/scan.rs`); taking the `once` line out of the file makes that test fail (SWD gets tried). Not run on the TRK:
no more board runs there tonight, the owner power-cycles it first. `dory bs length/sample/ir` weren't
going to be run anyway: on the e200 shape they reset into debug (G7066). So nothing of step 3 ran on silicon
tonight, on either board.

## Merge

Master moved during the session (session C: serve, MCP, the CLI into the library as `base_cli.rs`). Merged master
in; conflicts in `cli.rs` (Ctx has C's `level` and this `part`), `commands.rs`, `check_cli.rs`, `main.rs` (C's, with
`scan`'s part pick moved into `base_cli.rs`) and the README. Goldens re-blessed: only `commands.json` changed.

## Findings (G7063-G7066, appended to dulse-bench GAPS.md, not committed: the file has other sessions' lines in it)

- G7063 SWO at 1 Mbaud garbles a few bytes every few seconds, on master's `dory swo` as on this one.
- G7064 At 23:37 the TRK's chain read as the e200 OnCE TAP alone (ID 0x07C1C01D, IR 10): the JTAGC handed it over
  and a TLR doesn't take it back (with G7032). First written up as the Dory moved to another target, wrongly.
- G7065 `check` and `scan` try SWD on a JTAG chain no part file names. The OnCE case is fixed; other non-Arm chains
  still get it.
- G7066 `bs length/sample/ir` reset an e200 into debug although they only need the JTAGC.

## Not done

- No `parts/index.toml`: with two built-in files, parsing both at start is cheaper than an index.
- No measured cell maps shipped (Q7 allows it): `cells = "bsdl"` in both files, `--bsdl`/`--map` as before.
- `quirks` in `[bscan]` is data only: the e200 shape's code still has those behaviours built in.
- `[after_debug_reset]`, `[clocks]`, `[flash]`, `[[dangerous]]`: later steps or other sessions.
- docs/147 step 1's "bench: both boards picked": done 2026-12-01, the F429 over SWD and JTAG, the TRK over JTAG
  after its power cycle (the night before, its chain showed only its OnCE, G7064).

## Questions

**Q1 summary:** DONE 2026-12-01 (see the TRK table above). Was: the step-3 reruns on the TRK, after the owner's power cycle
- Proposed: once the TRK is power-cycled and `dory scan --jtag-only` shows the JTAGC again, rerun `bs length/ir/
  survey/measure` there and compare with bs-unify's maps cell for cell.
- Detail: at 23:37 the chain showed only the OnCE TAP (G7064, the G7032 state). Nothing was reset or retried.
- Example: `dory scan --jtag-only --probe 1C3EB85637B5D9F5` shows `0x06a4401d MPC5606BK (e200z0h)` and the part line
  `part mpc5606b (IDCODE 0x06a4401d)`.

**Q2 summary:** no SWD on a JTAG chain whose TAPs are all non-Arm? (G7065)
Decided 2026-12-01 (owner): as proposed (skip SWD when no TAP on the chain is Arm's; `--swd-only` forces it).
- Proposed: yes: `scan` and `check` skip SWD when every IDCODE on the chain has a manufacturer other than ARM's
  (bits 11:1 not 0x23B), and say so; `--swd-only` still forces it.
- Detail: the e200 guard covers only IDCODEs a part file names (now the MPC's OnCE TAP too). Tonight the OnCE TAP,
  unnamed at the time, got the SWD switch and a DPIDR request: only DR states and Test-Logic-Reset, so no IR or OnCE
  command was loaded, but any other unknown non-Arm part would get the same.
- Example: `dory check` on a chain of one unknown Freescale TAP prints "SWD: not tried: the chain's TAPs aren't
  Arm's".

**Q3 summary:** let `bs length/sample/ir` on the e200 shape skip the reset into debug? (G7066)
Decided 2026-12-01 (owner): as proposed (`bs length/sample/ir` on the e200 shape connect without the reset into debug).
- Proposed: yes, connect without the reset for the commands that never touch the core, as `check`'s stage 4 does.
- Detail: today any `bs` command on the MPC resets it, so a core that won't enter debug blocks even a length read.
- Example: `dory bs length --probe 1C3EB85637B5D9F5` on a TRK with a stuck core gives 288.
