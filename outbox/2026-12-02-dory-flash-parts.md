# Flash from part files: plan for docs/147 steps 4-7 (dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-12-01 late. Phase 0 of the session brief: read and plan, no code yet. Read from master db1f763 (with the
uncommitted DORY-NEXT.md that's in the tree): dulse-design docs/147 in full, docs/148 §148.5, docs/141 §141.6,
DORY-NEXT, outbox/2026-12-01-dory-b-parts.md and -dory-c-mcp.md, host/src `flash_f4.rs`, `flash_mpc56.rs`,
`flashplan.rs`, `parts.rs`, `mcp.rs`, the fakes, the README's command table. Work starts on GO, in a worktree on a
branch from master as it is then (A, E and F merged first).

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
