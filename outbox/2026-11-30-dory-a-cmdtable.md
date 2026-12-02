# Session A outbox: the command table (branch dory-a-cmdtable, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-11-30, late evening. docs/148 §148.2 items 1 and 2, step A1. From master 8946d72, with master (D and F,
9416a7b) merged in before the end. Merged to master, NOT pushed.

## What was built

- `host/src/commands.rs`: one table, 79 commands. Each entry is the name (`["e200", "peek"]`), the arguments with a
  type (number, decimal, file, text, khz, choice), the level it will need under the lock, and the function it runs.
  Sub-commands that used to hide inside one handler (`swo off`, `tck-cache clear`, every `bs`, `e200` and
  `flash-mpc56` word) are entries of their own.
- `host/src/cli.rs`: the parser, `dory COMMAND --help`, `dory commands` (`--json` gives the table, which is what
  `dory serve` and `dory mcp` should be made from; `--markdown` gives the README's table), and the result envelope.
  - Unknown flag, missing argument, extra argument, a flag given twice, a bad value: `usage`, exit 2. Checked when the
    line is parsed, before the probe is opened.
  - One number rule: hex with `0x`, decimal without. `main.rs hex()`, `e200_cli num()` and the decimal-only counts
    are gone. **NOTE:** `dory e200 peek 40000000` used to be hex; now it is forty million (decimal), and
    `dory e200 peek c3f90004` is refused. Same for every address. See Q1.
  - `--json` on every command: `{ok, command, probe, part, level, tck_khz, result, findings, warnings,
    elapsed_ms}` and `error: {kind, message, hint}`. `part` and `level` are null (no part files, no lock yet), said
    once in the README and not repeated as warnings. The TCK NOTE is a warning only when it happened.
  - Exit codes: 0, 1 failed, 2 usage, 3 timed out (`cont`, `e200 wait`, `e200 capture` with no store). `cont` was
    already 3; `e200 wait` was 1.
- Error kinds come from the error, not its text: `dap::Error` got `NoProbe`, `ProbeBusy`, `Timeout`, `Refused`
  and `Fault` (an e200 access pre-empted by an exception). They print the same `transport: ...` text as before.
  The drive policy's refusal and `flash-mpc56`'s guarded areas are `refused_by_policy`; `flash-f4` outside the
  flash too (I wasn't sure about that one, it could be `usage`).
- `host/src/link.rs`: Dory's own interface as a trait. Everything in the lib that took `&mut DoryIface` takes
  `&mut dyn Link`. The USB `DoryIface` and F's WebUSB one both implement it.
- `host/src/fake_link.rs` + `host/src/fake_bench.rs`: a fake Dory interface (INFO, scripts run by the engine model
  over the same fake target the CMSIS-DAP side sees, pads, pinmap, the TCK record) and three benches behind
  `--fake`: `f4` (the old fake chain + a FakeCore behind the MEM-AP), `e200` (FakeE200), `bs-t8` (a JTAG-DP + the
  DORY_T8 test part, with a core behind the DP so the stm32f4 adapter can halt it). `dory scan --fake` is now
  `--fake f4` (no alias).
- Small fake additions so commands run: the F4 core runs one instruction per probe command while running (else
  `capture --host` spins forever) and starts with C_DEBUGEN set; FakeE200 has ME_GS and FMPLL_CR (the `--khz auto`
  core-clock cap reads them) and a bigger run limit for the flash routines.
- Smaller fixes on the way: `stub` and `e200 stub` check the call names against the image before touching the
  probe; `flash-mpc56 write`'s guarded-area check now runs before the OnCE is attached (it used to attach, refuse
  and exit without letting go); `bs drive` takes only `PIN=0` or `PIN=1` (anything else used to mean low); `bp
  --clear ADDR..` takes several addresses. `e200 trace` takes parsed values (`Opts::from_args` is gone).
- README: the rules above, the generated table between markers, and the old hand table kept below it as "More
  about the commands" with the arguments cut out of its left column (so it can't drift on flags). The `dory reboot`
  row now says what 62696cf settled.
- `main.rs`'s header no longer says flash-f4 is bank 1 only (it does both banks).

## Checks, and the numbers

- `host/tests/cli.rs`, 6 tests:
  - a golden `--json` result for every command on a fake: 97 cases in `host/tests/golden/`, timings zeroed. 85
    are the success path; the 12 others are on purpose or the fake's limits (below). `every_command_has_a_case`
    fails if a table entry has no case.
  - `--no-such-flag` on all 79 commands: exit 2, kind `usage`. Broke the guard by hand (unknown flags skipped, as
    master did): this test failed, restored, it passed.
  - the number rule, missing/extra arguments, an unknown command, a bad `--fake`.
  - the README's table against `dory commands --markdown`. Changed one row by hand: failed; put back: passed.
  - Ran three times in a row with fresh fixtures: same goldens each time.
- `scripts/ci-local.sh host wasm` on the merged tree: all pass (131 lib, 7+6+21+6+7+6+5+5+8+5 in tests/), clippy
  `-D warnings` clean on host and on wasm, `web/` builds. 3 min, the CLI goldens 71 s of it in a debug build (18 s
  release). I didn't run `fwtests`/`fwbuild` (no firmware change).
- To re-bless after a change meant to change results: `DORY_BLESS=1 cargo test --test cli`, then read the diff of
  `tests/golden`.

Bench smoke runs, master's binary (9416a7b, built from `git archive` in a scratch folder) against this branch,
under the locks, read only:

| Board | `dory scan` | `dory check` |
|---|---|---|
| F429, D63AAE3CF3F431C4 | same stdout and stderr | same lines; differs in PC samples, the time, the TCK cache line, and "reset since last read" |
| TRK-MPC5606B, 1C3EB85637B5D9F5 | same stdout and stderr | same lines; 138 vs 139 ms halted, 0.55 vs 0.54 s |

On the F429 the first run (master) took the sticky reset flag and filled the TCK cache, so the second run showed
neither. Run again in the other order (mine first): only the PC samples and 53 vs 55 ms differ. The MPC Dory on the
ASMedia port answered every time (G6920 not seen; the A/B wedge test wasn't run, as asked). No flashing.

The bench runs were at 21:30-21:31. The TRK's core stopped entering debug mode at about 22:55 (G7032, chain and
IDCODE still fine, needs a power cycle), so the TRK numbers above are from before that and stand. Not rerun since:
TRK `check` rerun not run, TRK down (G7032). Raw output was in my scratchpad only (`bench/*.out`).

## What the fakes don't do (goldens that are errors)

`bootsel`, `reboot` (no USB on the fake: `unsupported`), `cont` and `e200 wait` (timeout, on purpose),
`e200 capture` (the fake core never stores), `e200 clocks` (no STM in FakeE200: the read faults), `flash-f4` (an
address outside the flash: the fake has no flash controller, so only the refusal is tested), `flash-mpc56 verify`
(the image isn't there), `flash-mpc56 write` to the shadow (refused), `bs drive` with `--safe` (refused), `stub` on
the F4 (unknown call: FakeCore runs no code, so a real call can't return), `check --fake bs-t8` (no SWD, no adapter
for the T8 by IDCODE). The `bs` goldens on `bs-t8`
show the result shape, not much else: the fake core's GPIO isn't wired to the T8's pins.

## Not done

- Nothing enforces a level: the table only records it (the lock is firmware, session E). `refused_by_level` is in
  the list and never produced.
- `dory serve` and `dory mcp` (session C, which can start now).
- Engine-script output on stderr from the lib (`dory: wire error at ... clock halved`) still prints in `--json`
  mode, on stderr. stdout is only the JSON.
- `capture --host` still has no timeout on a target that never hits (as master).

## Questions

Q1: Should an address with hex digits and no `0x` be refused with a hint, rather than read as decimal when it
happens to be all digits?
Decided 2026-12-01 (owner): the third option, not either of the two above: an address argument with no `0x` is refused with a hint (`0x40000000` for hex, `0d40000000` for decimal); lengths, counts, clocks and pins stay decimal without `0x`; JSON integers unaffected. Owner: "go with 3rd option to be clear".
- Proposed: keep the rule as decided (decimal without `0x`), no special case.
- Detail: the decided rule makes `40000000` decimal. Anyone (or any agent) with the old habit gets a different
  address with no error when the hex happens to have no letters. `c3f90004` is refused already. A refusal for
  bare 8-digit numbers would catch most of it but is a second rule.
- Example: `dory e200 peek 40000000` reads 0x02625A00 (in flash) instead of SRAM.

Q2: `flash-f4` with an address outside the flash: `refused_by_policy` or `usage`?
Decided 2026-12-01 (owner): as proposed (`refused_by_policy`).
- Proposed: `refused_by_policy`, as built (found after reading FLASH_SIZE from the part, so it isn't purely the
  arguments). Reversible.
- Detail: the kind list has no "bad address for this part".
- Example: `dory flash-f4 app.bin 0x20000000 --json` gives `{"ok": false, "error": {"kind": "refused_by_policy", ...}}`.

Q3: Is `transport` errors' kind `wire_error` right for host-side protocol faults (a script refused, the engine
sending the wrong number of records)?
Decided 2026-12-01 (owner): as proposed (`wire_error` for now; `probe_error` only if agents need it).
- Proposed: yes for now; a `probe_error` kind if agents need to tell "the probe misbehaved" from "the wire lost
  bits".
- Detail: the fixed list has no kind for the probe itself going wrong, short of `probe_busy` and `timeout`.
- Example: `script refused: [01, 02]` comes back as `wire_error`.
