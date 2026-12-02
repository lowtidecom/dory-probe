# Flash from part files: plan for docs/147 steps 4-7 (dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-12-01 late. Phase 0 of the session brief: read and plan, no code yet. Read from master db1f763 (with the
uncommitted DORY-NEXT.md that's in the tree): dulse-design docs/147 in full, docs/148 §148.5, docs/141 §141.6,
DORY-NEXT, outbox/2026-12-01-dory-b-parts.md and -dory-c-mcp.md, host/src `flash_f4.rs`, `flash_mpc56.rs`,
`flashplan.rs`, `parts.rs`, `mcp.rs`, the fakes, the README's command table. Work starts on GO, in a worktree on a
branch from master as it is then (A, E and F merged first).

## Tip 1 built (branch dory-flash-parts, from master 86b7d59), 2026-12-02 early

Steps 4 and 7 and the MCP tool. The plan below is what I wrote before GO; this section is what came of it.

- `dory flash FILE ADDR [--commit HASH] [--routine FILE.flm]`, `flash plan`, `flash verify`, `flash erase ADDR..`.
  `flash-f4` and `ob` are gone, no aliases (G5). The UID that `ob` printed is three `[[survey.read]]` entries in
  both F4 files now, so `dory check` prints it.
- `host/src/flm.rs`: a small ELF32 reader for FLMs (no crate). `host/src/flash.rs`: the plan, the hash, the
  Cortex-M calls (r9 static base, LR at a BKPT the host puts at the bottom of `[flash] ram`).
  `host/src/flash_cli.rs`: the commands.
- `host/flash/stm32f4_flm.c` --> `parts/flash/stm32f4.flm` (1,208 bytes, built in with `include_bytes!`). It has
  Init (keys), UnInit (LOCK), EraseSector (SNB from the address, bank 2 as 16-27), ProgramPage (x32, all-ones words
  left out). No Verify: the host reads back.
- `[flash]` in both F4 part files: routine, ram, clock_hz, page, size_kb (FLASH_SIZE). When the set loads, every
  `[memory] flash` sector has to be one of the routine's FlashDevice sectors, and the RAM has to fit the code, a
  stack and two buffers.
- MCP `flash` tool, ops plan, commit, verify, erase. A commit with no hash is a usage error. At inspect only plan
  and verify are listed.
- Fake: `fake_f4flash.rs` has KEYR/SR/CR and the sector layout written from RM0090, not read from the part file.
  It "runs" an entry point by matching the FLM's bytes in the fake RAM, and checks r9, SP and the BKPT at LR.
  There's a new `--fake f407` bench too.

Found on the way: the first version put the two buffers right after the stack, not on 1 KB boundaries. The
engine's 1 KB block writes then wrapped inside the MEM-AP's TAR block (ADIv5), so the fake's read-back failed at
+0xEB0. The real probe would have done the same. The buffers are 1 KB aligned now.

Checks:

- `scripts/ci-local.sh host wasm` on Rust 1.96: ok. 188 lib tests, 8 cli (130 golden cases), 9 session.
- Broke each guard by hand once, saw its test fail, put it back: the hash compare in `flash_cortexm`
  (`a_commit_refuses_a_changed_flash`), the MCP commit-needs-hash rule (`mcp_flash_is_a_plan_then_a_commit...`),
  and the part-vs-routine sector check (`flash_sections_check_against_their_routine`).
- Goldens re-blessed and diff read: `ob` and `flash-f4-outside` gone, 8 `flash-*` added, `check-f4*` gain the
  three UID reads, `parts-show-stm32f42x` gains `[flash]`, `commands.json`.

Bench (logs in `bench/flash-parts-2026-12-02/`, the .bin images left out of git):

| Board | What | Result |
|---|---|---|
| F429, D63AAE3CF3F431C4 | 2 MB backup, read twice | same sha256 (82e09031...) both times |
| | 32 KB random at 0x08008000, new | 0.89 s (read 0.10, erase 0.41, program 0.25, verify 0.10); flash-f4 was 0.83 s on 11-28 |
| | the same again | 0.13 s, both sectors skipped (flash-f4: 0.22 s) |
| | `flash plan` on bank 2 (core running), then `--commit` with its hash | erase+program of 0x08100000, 0.53 s, read back equal |
| | that same hash once more | refused: "the plan is 4c5f30e3653b06cc now, not 4eab6880ee57378b", nothing written |
| | backup.bin back through `dory flash` | only the changed sectors rewritten; 2 MB read back equal to the backup, twice (after each run) |
| F407, D862B9E03D302176 | part picked with no `--part` | `stm32f40x (DBGMCU_IDCODE DEV_ID 0x413)` every command |
| | the Dulse blink (968 bytes) | `flash verify` equal, `flash` skipped |
| | 16 KB random into sector 11 (blank) | program only, 448 blank pages left out, 0.96 s; verify equal; again: skipped |
| | sector 11's old contents back | erase only, 1.01 s erase; read back equal to before |
| | end | blink verified, `dory reset`, running; lock held about 30 s |

Not done in tip 1:

- docs/141 §141.6's comparison with ST's own `STM32F4xx_2048.FLM`. G1 allows the pack download, but I've asked
  the owner in this session before downloading anything, and there's no answer yet. `--routine FILE` is there for
  it.
- The erase+program path on the F407 itself: it ran on the F429, and on the F407 the two halves ran on their own.
- Step 7 is the weak form of the test. The F407 shares the F42x's routine, so "no Rust change" holds, but it
  doesn't test a part with its own routine. A G474 or L562 would need a new `host/flash/*.c` (not Rust, but
  outside `parts/`), which is what docs/147 §147.9 expects until `dulsec gen flash-algo` exists.

## Tip 2, part done (branch dory-flash-mpc56, from tip 1), fakes only

Merge this after a TRK backup and restore run (Q1): the MPC56 erase and unlock now run as VLE on the target, which
only the fake e200 has run so far.

Step 6 (3b2e451): `[clocks]` in `mpc5606b.toml` (reader `mpc560xb-me-cgm`, fxosc_hz, ME_GS, FMPLL_CR, STM). `core_hz`
and `e200 clocks` read the part file's addresses, and `DORY_FXOSC_HZ` still overrides the crystal. The IDCODE check
and the addresses in `e200_debug.rs` are gone. `parts::BEHAVIOURS` lists the two named behaviours, each with why
it isn't data, and `dory parts list` prints the ones a file uses. The same commit adds `[flash]` and `[clocks]` to
`parts list`'s sections, which tip 1 missed.

Step 5, the routine half (ba963fd): `mpc56_prog.s` gets `init` (MCR idle, then LML/SLL/HBL unlocked by password
for the bits the host passes, then a read-back check), `erase` (one sector) and `uninit` (relock). The host's
`unlock`, `erase_sector` and `relock` call them, and `idle` is gone from the host. The routine is
`parts/flash/mpc56.json` (a dory stub image, built in) from `host/flash/mpc56_extract.py`, which refuses an object
with relocations. Its first 55 words are the old `PROG_CODE` word for word. The convention is ours (§147.9): the
host passes the module's registers and a sector's LMS/HBS bits as arguments.

Checks: all 14 `flash_mpc56` tests pass with the routine running on the fake e200 (the fake's VLE runs it as it
does `prog`). A wrong LML password planted in the routine made 7 of the 14 fail. A part that ignores the password
(`C90.deaf` in the fake) is now refused by `init` returning 2. `ci-local.sh host wasm` ok on 1.96.

Not done, step 5's data half (G7204):

- The modules, sectors, lock bits, the 18 areas and the censorship word addresses are still Rust consts in
  `flash_mpc56.rs`. Moving them to `mpc5606b.toml` (`[[flash.module]]`, `[[flash.area]]`, `[flash.guard] kind =
  "mpc56-censorship"`) means passing the picked part down to some 90 references. Better done fresh than at 1:30
  am. The tests already hold the RM's numbers on their own, so they'll check the file once it moves.
- `dory flash` on an e200, with `flash-mpc56` removed (Q3: `flash`, `flash verify`, `flash erase`, `flash crc`, the
  censorship flags). Waits on the line above.
TRK run, 2026-12-02 00:11-00:13 (the coordinator asked for it; `trk-mpc5606b.lock`, `--probe 1C3EB85637B5D9F5`,
logs in `bench/flash-parts-2026-12-02/trk/`). The backup was taken with master's flasher (90369bb) and the test
sector written with this branch's routine:

| Step | Result |
|---|---|
| `scan --jtag-only` before and after | the JTAGC, 0x06a4401d (not the lone OnCE TAP) |
| CFlash 1 MB and DFlash 64 KB, each read twice | same both times, and the same sha256s as the 2026-11 backup (2bbe3733..., 899f5a0e...) |
| 16 KB random into DFlash sector 1 (0x804000, blank) | init, prog, uninit: programmed, target CRC equal, 1.2 s; `flash-mpc56 verify` equal |
| the same again | skipped (same CRC) |
| sector 1's old contents back (blank) | init, erase, uninit: erase only, 0.236 s, CRC equal |
| CFlash and DFlash read back | both sha256s equal to the backup |
| end | `e200 reset`, running; lock released |

No shadow, TestFlash, censorship, password or BAM reads. The first try stopped before writing anything: my script
gave a bare `0` address, which dory refuses (`log-try1-bad-address.txt`). Erase and program in one write (a
sector that held data and gets new data) didn't run on the board. Each half ran on its own.

## Hand-off: G7204, step 5's data half (not started)

Tip 2 was merged (master 4c1b1ae). The coordinator asked for the data half in this session. The context here was
heavy after both tips and three bench runs, so this is a hand-off for a fresh session instead, as the coordinator
offered. Nothing below is built yet.

What's still Rust in `host/src/flash_mpc56.rs`: `cflash()`/`dflash()` (sector sizes and each sector's lock
bit), `AREAS` (18 rows), `SHADOW`, `SHADOW_SIZE`, `SHADOW_USER_END`, `NVPWD0`, `NVSCC0`, `NVPFAPR`, `NVUSRO`,
`CFLASH_REGS`, `DFLASH_REGS`, and the TestFlash bases inside `check_range_allow`. About 90 references, most of
them in its tests. The keys and the C90LC sequences are in the routine now (`parts/flash/mpc56.json`), so they
stay out of the part file.

The schema I'd use for `mpc5606b.toml`:

```toml
[memory]
flash = [
    { name = "CFlash", base = 0x00000000, sectors = [[1, 0x8000], [2, 0x4000], [2, 0x8000], [7, 0x20000]], what = "code flash, 1 MB" },
    { name = "DFlash", base = 0x00800000, sectors = [[4, 0x4000]], what = "data flash, 64 KB" },
]

[flash]
routine = "mpc56.json"                     # a dory stub image (e200); an FLM on a Cortex-M
ram = { base = 0x40000000, size = 0x14000 }
guard = "mpc56-censorship"                 # a named behaviour (parts::BEHAVIOURS has it already)
censorship = { user_end = 0x00203DD0, nvpwd = 0x00203DD8, nvscc = 0x00203DE0, nvpfapr = 0x00203E00, nvusro = 0x00203E18 }

[[flash.module]]
region = "CFlash"                          # a [memory] flash region, sector by sector
regs = 0xC3F88000
locks = ["L0", "L1", "L2", "L3", "L4", "L5", "M0", "M1", "H0", "H1", "H2", "H3"]   # LML/SLL low, mid, HBL high bit n
shadow = { base = 0x00200000, size = 0x4000 }
test = { base = 0x00400000, size = 0x4000 }

[[flash.module]]
region = "DFlash"
regs = 0xC3F8C000
locks = ["L0", "L1", "L2", "L3"]
test = { base = 0x00C00000, size = 0x4000 }

[[flash.area]]                             # x18, from AREAS
base = 0x00203DE0
end = 0x00203DE8
need = "censorship"                        # nothing | shadow | censorship | otp | refused
what = "NVSCC0/1, the censorship control words"
```

How I'd do it:

1. `parts.rs`: `Flash` gets the e200 fields as `Option`s (`guard`, `censorship`, `module`, `area`). `clock_hz`,
   `page` and `size_kb` are Cortex-M only. `validate` by arch: one lock name per sector, areas in order with no
   overlap, every module region a `[memory] flash` region. `Set::check` parses the routine with
   `flash_mpc56::Routine::parse` on an e200 and with `Flm::parse` on a Cortex-M (today it does the FLM check for any
   part with `[flash]`).
2. §147.5's rule, with its test: an external file can make a `need` stricter and never loosen one a built-in part
   has (compare with the built-in file of the same name). A part known only from an external file gets no `otp`
   or `censorship` write at all.
3. `flash_mpc56.rs`: a `C90` struct (modules, areas, the censorship words) built by `C90::from_part(&PartFile)`.
   The free functions take `&C90`: `check_range_allow`, `areas`, `flash_with`, `erase`, `shadow_change`,
   `Censorship::from_shadow`. Keep `Module`/`Sector`/`Lock` as they are, built from the file.
4. Tests: keep the RM's numbers in the tests (`sector_tables_match_the_rm`, `every_area_has_its_flag`), now
   checking the file against them. That's what makes them catch a wrong file. Add the one the coordinator asked
   for: NVSCC's area planted as `need = "nothing"` in an external `mpc5606b.toml` is refused at load, and a write
   there is still refused with the built-in file. Also a planted wrong lock bit (sector 7 as "M0") that
   `locked_sectors...` catches.
5. CLI: `dory flash` (and `plan`/`verify`/`erase`) has to take an e200. `check_cli.rs:61-62` shows the pattern:
   a JTAG scan, `pick_jtag`, then e200 by the part's `arch`. Give the four commands the E200 options (`--tlr`,
   `--slow`) next to CLOCK, plus the four censorship flags with `flag_levels` at Full, as `flash-mpc56 write`
   has. Add `dory flash crc BYTES --at ADDR` (e200 only). Remove `flash-mpc56 info|write|verify|erase|crc` with
   no alias (G5). `info` becomes `[[survey.read]]` entries: CFlash/DFlash MCR, LML, HBL, SLL and PFCR0/1, as Q3
   decided. `flash erase` on the e200 takes sector start addresses, like the F4.
6. The MCP `flash` tool's e200 column: commit, verify and erase on the e200. Leave `plan` out there for now: the
   e200 plan reads CRCs with the routine, which halts the core. That's fine at debug but not at inspect.
7. Goldens: `flash-mpc56-*` become `flash-e200-*`. Re-bless and read the diff. README table and prose.
8. TRK, as on 2026-12-02 (`bench/flash-parts-2026-12-02/trk/`, the script is in that log's commands): the
   backup read twice with master's binary, DFlash sector 1 programmed and erased back with the branch's
   `dory flash`, everything read back equal, `e200 reset`. Same hard rules. The backup sha256s to expect:
   CFlash 2bbe3733..., DFlash 899f5a0e....

Gotchas from tonight:

- Addresses need their base: `0x0`, not `0` (G7065's change). My first TRK try stopped on that.
- `host/src/e200_debug.rs` and `DORY-NEXT.md` each hold a non-UTF-8 byte or a § that is UTF-8. Edit them as
  bytes, or with an editor that keeps them as they are.
- The routine is rebuilt on Windows: `mwasmeppc -proc zen -big -vle` (C:\Freescale\CW MCU v10.5), then
  `host/flash/mpc56_extract.py`.

## What's there now

- `flash_f4.rs` (402 lines) does the unlock, the SNB numbering and the erase itself, from the host, by register
  writes. Only programming runs on the target: `host/flash/f4_prog.c`, one entry point `prog(dst, src, n)`,
  built to bytes in `f4_prog.rs` by `build.sh` (WSL arm-none-eabi-gcc). The layout is Rust (`bank1()`, `bank2()`,
  `layout(size_kb)` from FLASH_SIZE). The part file's `[memory] flash` already has the same sectors, but nothing
  reads them for flashing.
- `flash_mpc56.rs` (1,281 lines): unlock by password and lock bits, erase, idle cleanup all host-side over the
  OnCE; programming, the buffer checksum and the CRC-32 on the target from `mpc56_prog.s`. The 18 areas, the
  module and sector tables with their lock bits, the censorship check (Table 5-4) and the OTP rule are Rust.
  Five subcommands: info, write, verify, erase, crc.
- `flashplan.rs` is already part-free (sectors, current bytes or CRCs, image, page --> per-sector action).
- `mcp.rs` has no `flash` tool (C's Q2: wait for this).
- The fake F4 bench has no flash controller and the fake core doesn't run Thumb, so `flash-f4` has one golden,
  the "outside the flash" refusal. The fake e200 runs enough VLE for `mpc56_prog.s`, against `fake_c90.rs`.

## The shape

One command, `dory flash FILE ADDR`, and the routine is an FLM: an ELF with `PrgCode`, `PrgData` and the
`FlashDevice` table (`DevDsc`), entry points `Init(adr, clk, fnc)`, `UnInit(fnc)`, `EraseSector(adr)`,
`ProgramPage(adr, sz, buf)`, `Verify(adr, sz, buf)` when present. Called the way pyOCD and probe-rs call them:
loaded at the `[flash] ram` base, r9 the static base (PrgData), SP above the buffers, LR at a BKPT, result in r0.
So a vendor FLM from a CMSIS pack loads the same way ours does, which is what docs/141 §141.6's comparison needs.

Host side, by arch (the Rust stays architecture level):

- `host/src/flm.rs` (new): a small ELF32 reader (no new crate, so the wasm build stays as it is), the
  `FlashDevice` decode, the entry points by symbol. Refuses an ELF with no `ProgramPage`/`EraseSector`, or
  relocations it can't apply (FLMs are position independent).
- `host/src/flash.rs` (new): the driver every part uses. Read first (the engine's fast read on a Cortex-M, the
  target CRC on the e200 as now), plan with `flashplan.rs`, `Init(fnc=1)`, `EraseSector` per planned sector,
  `UnInit`, `Init(fnc=2)`, `ProgramPage` double-buffered (fill one buffer while the core programs the other,
  as flash-f4 does now), `UnInit`, verify (`Verify` if the routine has one, else read back). Plan and commit
  are two functions here, so the MCP tool and `--plan` sit on the same code.
- The Cortex-M caller (registers through DCRSR, halt by the BKPT at LR) moves out of `flash_f4.rs` into
  `cortexm.rs` or `flash.rs`. `flash_f4.rs` goes. The option-byte decode in it is only used by `dory ob`, and
  `check` already gets those reads from the part file's `[survey]`: `dory ob` becomes the part's survey reads
  (Q4).
- `host/flash/f4_prog.c` becomes `host/flash/stm32f4_flm.c` with the five entry points. The unlock and the SNB
  numbering move into it (`EraseSector` works out SNB from the address: bank 2 of a 2 MB part is 16-27, as
  RM0090 says, and that rule is ST's for the F40x, F41x, F42x and F43x alike). Built by `build.sh` to
  `parts/flash/stm32f4.flm`, committed (about 2 KB). One routine for both F4 part files.

## The `[flash]` section

Sectors stay in `[memory] flash`, as now (one list for `check`, the plan, and the FLM cross-check). What's new:

```toml
[flash]
routine = "stm32f4.flm"            # parts/flash/: built in, or beside the part file with --parts DIR
ram = { base = 0x20000000, size = 0x10000 }   # the routine, its stack and two buffers go here
clock_hz = 16000000                # Init's clk: the HSI after reset
page = 256                         # blank pages the plan leaves out
size_read = { addr = 0x1FFF7A20, bits = "31:16", unit = "KB" }   # optional: [memory] flash is cut to this
reset = "halt"                     # reset and halt before flashing (the only value for now)
cite = "RM0090 rev 22 §3.5-3.9 (FLASH_KEYR, SR, CR, the sector erase and program sequences), §39.2 (FLASH_SIZE)"
checked = "bench 2026-12-02, NUCLEO-F429ZI: ..."

# the MPC5606B only (step 5), with the areas from flash_mpc56.rs's AREAS
[[flash.area]]
base = 0x00203DD8
end = 0x00203DE0
need = "censorship"                # nothing | shadow | censorship | otp | refused
what = "NVPWD0/1, the private censorship password"

[flash.guard]
kind = "mpc56-censorship"          # docs/147 §147.5's named behaviour: the Table 5-4 check stays Rust
```

Load-time checks (each with a test that plants the mistake): the routine file exists and parses; its `DevDsc`
start and size cover every `[memory] flash` region the part names; every sector boundary in `[memory] flash`
is a boundary in the FLM's sector list (a wrong sector size in the part file fails to load, not on the board);
`ram` is inside a `[memory] ram` region and big enough for the code, the stack and two buffers; an external file
(`--parts DIR`) can add areas or make a `need` stricter and never loosen a built-in part's (§147.5's rule, a test
for it).

## Steps

1. Step 4, F4 through the entry points. `flm.rs`, `flash.rs`, the C routine, `[flash]` in `stm32f42x.toml`,
   `dory flash`, `flash-f4` gone (no alias, as §147.8 says). A fake STM32F4 flash controller (FLASH_KEYR/SR/CR,
   sector erase by SNB, x32 program, RM0090's layout written into the fake, not read from the part file) and a
   fake that "runs" an entry point by its symbol, doing the C routine's register sequence on that controller.
   That tests the host's side (load, call, r9, buffers, plan, verify) and the part file's sectors against an
   independent layout; the C itself gets tested on the bench.
2. Step 7, the F407: `[flash]` in `stm32f40x.toml`, the same `stm32f4.flm`, no change outside `parts/`. If
   something does need one, it gets written down here and in docs/147 (§147.10 says the note is wrong there).
3. The MCP `flash` tool and `dory flash --plan` / `--commit HASH`. The plan is the per-sector actions, the bytes,
   any area on the dangerous list, and a hash over (part, routine hash, addr, image sha256, the current sectors'
   CRCs, the actions). `--commit HASH` re-reads, re-plans and refuses unless the hash comes out the same (the
   flash or the file changed in between). Stateless, so it works through `serve` and `mcp` with nothing kept.
   Tool ops `plan` (level inspect: it only reads) and `commit` (debug).
4. Step 5, the MPC56 the same way (Q1 on when): `mpc56_prog.s` grows the five entry points (EABI r3-r10, unlock
   by password for the touched sector only, TSLK kept, the erase and program sequences of RM §30.6.2-3), the
   18 areas and the sector/lock map to `mpc5606b.toml` and the routine, the guard stays Rust as
   `mpc56-censorship`, the OTP rule (program once per double word) as a `need = "otp"` behaviour in `flash.rs`.
   `flash-mpc56 write|erase` --> `dory flash` (+ `--erase SECTORS`), `verify` and `crc` --> `dory flash verify`
   and `dory flash crc` (Q3). Assembled with CodeWarrior MCU 10.5's mwasmeppc (it's at C:\Freescale), bytes
   into a `.flm`-shaped file of ours (docs/147 §147.9: the e200 convention is ours, not ARM's).
5. Step 6, `[clocks] reader = "mpc560xb-me-cgm"`, its addresses and `fxosc_hz` from the file, `core_hz` reading
   them. Small.

## Tests

On the fakes (`cargo test`), each guard broken by hand once to see its test fail:

- `flm.rs`: our committed `stm32f4.flm` parses, has the five symbols, `DevDsc` says 0x08000000 + 2 MB; a
  truncated ELF and one with no `ProgramPage` are refused.
- Part files: a planted wrong sector size in `[memory] flash` fails to load against the FLM's sectors; a
  `[flash] ram` outside any RAM region fails; an external file loosening an area is refused.
- The fake F4: a new image into blank, the same image again (all skipped, nothing erased), an image half over
  a sector (the rest kept), bank 2 on the 2 MB fake (SNB 16-27 in the controller's log), a 1 MB fake (FLASH_SIZE
  1024, the F407's 0x413 identity) cut to bank 1, the routine returning an error (r0 != 0) stops the run, a
  routine that never halts times out and the core is halted. Each with the controller's erase log checked, not
  only the end bytes.
- `--plan` / `--commit`: the commit with the plan's hash writes; a byte changed in flash between the two, or in
  the file, gets refused with nothing erased.
- MCP: `flash` listed at debug and full, `plan` only at inspect, `commit` refused at inspect.
- The fake e200 (step 5): every `flash_mpc56.rs` test kept, rewritten against `dory flash` (the flag refusals,
  shadow, OTP, the censorship cases on `fake_c90`), plus the new routine's entry points through the VLE the
  fake runs (more instructions modelled where the routine needs them).
- Goldens re-blessed with DORY_BLESS, the diff read line by line: `flash-f4-*` and `flash-mpc56-*` replaced by
  `flash-*`, `commands.json`, `help`.
- `scripts/ci-local.sh host wasm` on Rust 1.96.

On the bench, `--probe` every time, nothing near option bytes, RDP or write protection (the routine never
touches FLASH_OPTCR, and the plan refuses anything outside `[memory] flash`):

| Board | Lock | What |
|---|---|---|
| F429, D63AAE3CF3F431C4 | `nucleo-f429.lock`, set -C | Save the first 256 KB with `dory read` first. 32 KB at 0x08008000 new, then the same again, against 2026-11-28 (0.83 s / 0.22 s); a bank 2 write (sector 12, 0x08100000) and read back; `--plan` then `--commit`; then the saved image back and its sha256 checked |
| F407, D862B9E03D302176 | `stm32f407-custom.lock`, set -C, short holds | The Dulse blink (`dulse-bench results/f407-errata-2026-12/probe/blink.bin`) through `dory flash` with no `--part`, read back, sha256; left on the blink. One hold, a minute or so |
| TRK, 1C3EB85637B5D9F5 | `trk-mpc5606b.lock` | Step 5 and 6 checks (Q1): the backup and restore of `results/mpc5606bk-flash-2026-11`, same sha256s; `e200 clocks` 7.9994 MHz |

## Questions

**Q1 summary:** steps 5-6 (MPC56) need the TRK for their bench check, which isn't in my brief.
Decided 2026-12-01 (coordinator): as proposed. Tip 1 is steps 4, 7 and the MCP tool; 5-6 on a second branch, fakes only, merged after a TRK backup/restore run the coordinator schedules. The TRK is NOT to be touched tonight (W9/W10, mpc-w910).
- Proposed: build 4, 7 and the MCP tool first and hand that tip over on its own. Then 5-6 on a second branch,
  tested on the fakes, and merged only after a TRK run (backup and restore, same sha256s). If no TRK slot
  tonight, that branch waits, and `flash-mpc56` stays as it is on master until then.
- Detail: `flash_mpc56.rs` works on the board today, and step 5 moves its unlock and erase into VLE assembly.
  Swapping a working flasher for one only the fake has run isn't something I'd land. The TRK is also the MPC
  sessions' board.
- Example: tip 1 `dory flash` on the F4s, `flash-f4` gone; tip 2 `dory flash` on the MPC too, `flash-mpc56` gone.

**Q2 summary:** docs/141 §141.6's comparison with ST's FLM needs ST's FLM file.
Changed 2026-12-01 (coordinator, standing guideline G1, dulse-bench 809648d4d): compare against ST's own STM32F4xx_2048.FLM from Keil.STM32F4xx_DFP, kept in ref_docs and not committed; the pyOCD raw form is optional. The download itself I'll ask about in this session before doing it.
- Proposed: run it against the F429 algorithm pyOCD ships (`pyocd/target/builtin/target_STM32F429xx.py`, a blob
  with its entry points and static base, already installed here), and leave the comparison with ST's own
  `STM32F4xx_2048.FLM` until the owner drops the pack's file in (downloading Keil.STM32F4xx_DFP wasn't asked for).
- Detail: the check is readback, time, and what each does when `Init` gets the wrong clock. pyOCD's blob is a
  plain image, not an ELF, so `flm.rs` would take a small "raw" form too (base, entry offsets, static base) for
  it. Or skip that and only do ST's file later.
- Example: `dory flash app.bin 0x08008000 --routine STM32F4xx_2048.FLM` against `dory flash app.bin 0x08008000`.

**Q3 summary:** the subcommands `flash-mpc56` has (info, verify, crc, erase) under `dory flash`?
Decided 2026-12-01 as proposed (standing guidelines G5, G6): removed with no alias, in the tip where each goes.
- Proposed: `dory flash FILE ADDR` (plus `--plan`, `--commit HASH`, the MPC's flags), `dory flash verify FILE
  ADDR`, `dory flash erase SECTOR..` (by address or the part's sector name), `dory flash crc BYTES --at ADDR` (e200
  only: the Cortex-M has no CRC entry point unless the routine's `Verify` gives one). `flash-mpc56 info` becomes
  part of the e200 survey reads.
- Detail: §147.8 says no aliases. The F4 gains `verify` and `erase` for free from the same code.
- Example: `dory flash erase 0x08100000 --probe D63A..` erases sector 12 on the F429.

**Q4 summary:** `dory ob` (F4 option bytes, read only, Rust decode) goes?
Decided 2026-12-01 as proposed (standing guidelines G5, G6): removed with no alias, in the tip where each goes.
- Proposed: yes, `dory ob` is removed; `dory check` already prints RDP, nWRP, BOR, size and DEV_ID from the part
  file, and the unique ID read becomes a `[[survey.read]]` entry in both F4 files.
- Detail: it's the last F4-specific Rust once `flash_f4.rs` is gone. Not strictly steps 4-7, so it can wait.
- Example: `dory check --probe D63A..` showing `UID 0x.. 0x.. 0x..` with the rest of the survey.

## ST's FLM comparison (G7200), 2026-12-02 evening

Done on both boards after the owner's OK for the pack download. The write-up is in `bench/flm-compare-2026-12-02/README.md`. Both routines were correct on every sector. ST's is 2x slower to erase (x8) and 2-3x slower to program (1 KB pages). dory couldn't load a Keil FLM at all until the `DevDscr` fix (G7206). It also turned up two routine gaps of ours: no IWDG feed (G7207) and an x32 erase with no VDD check (G7208). Both boards were restored and compared equal.

## G7207-G7209 fixed, and why they got in (2026-12-02, late)

The owner asked for the comparison's findings fixed and for a note on why they happened. Branch `flm-fixes`:
* G7207: watchdog fed, and DBG_IWDG_STOP held for the run.
* G7208: an x8 routine, picked by supply. The schema is taken as proposed, for the owner to confirm.
* G7209: ART caches reset after each write.

The fake now runs the routine's real bytes through a small Thumb-1 interpreter (`host/src/fake_thumb.rs`) instead of a Rust copy of what we meant it to do. That copy is the main reason G7207 got past the tests, and it means ST's FLMs run on the fake too. The why for each gap, and a checklist for the next routine, is in `host/flash/README.md`. Bench rerun on both boards is in `bench/flm-fixes-2026-12-02`; both boards were put back.
