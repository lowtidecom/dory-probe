# Dory

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Dory is the Dulse bring-up probe: one Raspberry Pi Pico or Pico 2 that does the debug port and
the serial ports, so a new board needs one tool. The design is dulse-design docs/141.

Dory only does wires. It knows SWD, JTAG, the UARTs and so on, and nothing about any CPU. The
debug architectures (ADIv5/v6, the RISC-V debug module) and discovery are in the host crate here.
What a particular part needs (its debug topology, register names, which reads change state, flash
algorithms) comes from the Dulse chip models, through `dulsec`, which depends on this repository.

| Directory | What's in it |
|---|---|
| `firmware/` | The probe firmware, forked from Raspberry Pi's [debugprobe](https://github.com/raspberrypi/debugprobe) |
| `host/` | The `dory-probe` Rust crate (`dory_probe` in code) and the `dory` command |
| `board/` | The carrier board (not started) |

State and what's next: [DORY-NEXT.md](DORY-NEXT.md). Wiring: [WIRING.md](WIRING.md). The probe's own
interface and its script engine are described at the top of `firmware/src/dory_engine.c`; the second
design note is dulse-design docs/142.

## USB

Each Dory shows up as CMSIS-DAP v2 (pyOCD, OpenOCD and probe-rs use it as they would any probe), three
USB-serial ports (Dory UART0 on GP4/GP5, Dory UART1 on GP12/GP13, and Dory data, which carries the
target's RTT or SWO), the pico-sdk reset interface, and Dory's own interface for the commands below.

pyOCD over JTAG needs the chain's IR lengths: it always sets CMSIS-DAP up for one TAP with IR 4, which a part with a
boundary-scan TAP beside its JTAG-DP (any STM32F4) doesn't fit, and it fails with "Unexpected ACK '0'". The user
script `scripts/pyocd_jtag_chain.py` sets the chain (`DORY_JTAG_IRLEN=4,5`, the default, for an STM32F4):

```
python -m pyocd commander -u SERIAL -t cortex_m -O dap_protocol=jtag --script scripts/pyocd_jtag_chain.py
```

The write-up for pyOCD (cause, line numbers, a tested patch) is in `upstream/pyocd-jtag-one-tap.md`, not sent yet.

OpenOCD needs nothing special. Checked with xPack OpenOCD 0.12.0-7 and its stock `stm32f4x.cfg` on the
NUCLEO-F429ZI (2026-11-30): IDCODE, halt, resume, `reg pc`, memory reads, and the stm32f2x flash driver's
`flash write_image erase` + `verify_image` (128 KB in bank 2, read back identical) all work on SWD and on JTAG, where
both TAPs are found (0x4BA00477 and 0x06419041). The gdbserver comes up on 3333 as usual.

```
openocd -f interface/cmsis-dap.cfg -c "adapter serial SERIAL" -c "transport select jtag" -f target/stm32f4x.cfg -c "adapter speed 4000"
```

| OpenOCD through Dory | SWD | JTAG |
|---|---|---|
| read (64 KB flash) at 1 / 4 / 10 / 20 MHz | 62 / 179 / 289 / 363 KiB/s | 14 / 17 / 18 / 18 KiB/s |
| `flash write_image erase`, 128 KB at 4 MHz | 34 KiB/s (3.7 s) | 13 KiB/s (10.0 s) |
| `verify_image`, 128 KB at 4 MHz | 135 KiB/s | 127 KiB/s |

Note OpenOCD's JTAG reads stay at about 17.5 KiB/s from 4 to 20 MHz, so the clock isn't what limits them.

## Commands

Every command is one entry in a table in `host/src/commands.rs`: its name, its arguments and their types, the
level it needs (the lock of dulse-design docs/148, `dory lock status`) and the function it runs. The parser,
`dory COMMAND --help`, `dory commands` and the table below all come from it. The rules, the same for every command:

- A flag the command doesn't take is refused, and so is a missing argument or one too many: exit code 2.
- An address says its base: `0x20000000` (hex) or `0d536870912` (decimal). A bare `20000000` is refused (exit 2),
  with both spellings in the message, since to most people it reads as hex and to a number rule as decimal (owner,
  2026-12-01). Other numbers (lengths, counts, clocks, pins) are hex with `0x` and decimal without: `16` or `0x10`.
- `--probe SERIAL` (from `dory list`) when more than one probe is attached; `--fake f4|e200|e200z7|bs-t8|not-arm` runs against a
  simulated probe and target instead (`host/src/fake_bench.rs`).
- `--part NAME` names the part file when the target doesn't pick one, and `--parts DIR` adds part files to the
  built-in set or replaces one of it (below).
- `--tap-enable GPn[=high|low]` names a free Dory pin wired to the target's TAP enable, such as an MPC5777C's JCOMP,
  which holds every TAP in reset while it is low. Dory drives it (high unless `=low`) before it connects and leaves
  it driven when the command or the `serve` session ends, since on the MPC5777C each rise of JCOMP sets FCCU NCF 9
  about 1 time in 32 (G9569; G7399 had 1 in 280, bench/mpc5777c/ncf9.md). `--tap-release` lets it go at the end instead, as an input,
  so the board's pull decides; never while a command leaves a core halted. `dory scan` names the parts that need
  one when nothing answers.
  **NOTE:** on the MPC5777C, JCOMP up also holds the chip's debug freeze, so every module with FRZ set (PIT,
  STM, and SWT_A, whose reset value has FRZ) stops counting while the pin is kept up, with the cores running and
  after Dory has exited. Use `--tap-release` if the target's timers matter (bench/mpc5777c/freeze.md).
- On an e200z759n3 (MPC5777C) that is running, `e200 peek`, `e200 read` and the `--khz` check read memory over
  the core's Nexus 3 read/write access (`e200 nexus`, host/src/e200_nexus.rs), so the core isn't stopped. On the
  MPC5777C-DEVB it read 172 KB/s in 64-bit accesses and 91 KB/s in 32-bit ones, the same bytes as halted reads
  (8 MB of flash, 2026-12-04). A halted core is still read by injected loads. A 32-bit Nexus write to SRAM whose
  doubleword was never written is a bus error: write SRAM first with `e200 nexus write --double`.
- `dory flash`, `flash plan`, `flash verify` and `flash erase` write an MPC5777C's C55 flash (host/src/flash_c55.rs)
  from the host over Nexus, with no routine: the blocks, their lock bits and the refused areas come from the part
  file's `[flash_c55]` (LowMid and Large written; UTest and the CSE's High blocks never). A write reads the touched
  blocks, programs in place when only erased doublewords change, erases a block when one that holds data changes
  (keeping its bytes outside the image), and reads every touched block back. Never a block marked one time
  programmable, and only while PASS says Customer Delivery. Plan and verify read with the core running. On the
  DEVB the stock image (140 KB) went over itself through an erase in 11.6 s, a 256 KB block reading in 2.2 s
  (2026-12-05).
- `--json` prints one JSON object on stdout and nothing else there:
  `{"ok", "command", "probe", "part", "level", "tck_khz", "result", "findings", "warnings", "elapsed_ms"}`, and
  `"error": {"kind", "message", "hint"}` when `ok` is false. `kind` is one of `usage`, `no_probe`, `probe_busy`,
  `no_target`, `wire_error`, `target_fault`, `timeout`, `refused_by_level`, `refused_by_policy`, `unsupported`,
  `firmware_mismatch`. That last one is a Dory whose firmware is at a level this `dory` can't drive (INFO's ops
  byte, `link::OPS_MIN` to `link::OPS` and the firmware's `DORY_OPS`): every command but `dory info` refuses it
  before sending anything, as it would answer nonsense rather than errors. Below OPS_MIN, reflash it; above OPS,
  the firmware is newer than this `dory`, so update `dory`. Level 2 (the JTAG stream, G8478) needs a `dory` that
  paces its OnCE writes; `dory` before it takes only level 1, so it refuses 2 instead of failing on a write.
  `part` is the part file picked (`name`, `title`, `part_source`: `builtin` or `external`, and `by`: what the
  target read as), null when none was; `level` is the probe's lock level in a session (below), null from a single
  command.
- Exit codes: 0 done, 1 failed, 2 usage, 3 timed out (a core still running when the command waited for a halt).

Part files (dulse-design docs/147): what `dory` knows about a part is data, in `parts/*.toml`, one file per die, built
into the binary. `dory parts list` shows them, where each one is from and how far each section has been checked on a
bench; `dory parts show NAME` prints one. A command picks the part from what the target reads as: the JTAG chain's
IDCODEs, or over SWD the DPIDR and the ROM table, then the reads the file lists (the F42x's DEV_ID), and says which in
one line on stderr and the result's `part`. A part with no file still gets everything the architecture gives; a
command that needs one says so. `--parts DIR` adds files or replaces one (`part_source` is then `external`); a file
with a key this format doesn't know, an address that can't be right, or an IDCODE another file claims is refused
before the command runs. Shipped: `stm32f42x` (the STM32F42x/43x 2 MB die), `stm32f40x`, `mpc5606b`, and `stm32l562`
(the STM32L552/562: identify, survey and pins only, the UFBGA132's 106 pins; not yet run on a board). The board's half
of the pin checks is a board file, CSV with `pin,test,net,expect,why` (`test` is `yes`, `pull` or `skip`);
`bench/f429/nucleo-f429zi-pins.csv` and `bench/mpc5606bk/trk-pins.csv` are two.

How the clock is chosen: `--khz auto` is the default for JTAG, the e200 and SWD (`--khz N` is a fixed clock;
`dory read` and doctor's step 7 keep a fixed 4 MHz; `dory bs` on an e200 chain, where the search needs the
OnCE, runs at 1 MHz and says so). A wrong clock can lose bits without any error, and boards differ, so auto
finds one per target, in a few seconds at most: a binary search over 13 steps from 250 kHz with cheap checks (a BYPASS
loopback and the IDCODEs over JTAG, the DPIDR over SWD), the full checks at the highest cheap-clean step and,
if they fail there, a second binary search below it, then the fastest step at or below half the highest
step the full checks pass, checked once more. `--khz auto-thorough` (and `dory tck-scan --thorough`) sweeps
every step upward instead, every check, three times each. The checks: the BYPASS loopback (every TAP's IR
filled with ones, pseudo-random bits through DR, TDO compared with TDI delayed by the number of TAPs: needs
nothing on the target), the IDCODEs against those read at 250 kHz, and on an e200 SRAM read and then written
through the OnCE (saved and put back). Over SWD, the full check adds the MEM-AP's TAR written and read back.
The clock the probe runs is never above the one asked (the F429 timed it), and both are reported. On the
MPC5606BK the BYPASS loopback and IDCODE stay clean at 12.5 MHz where the OnCE's loads already go wrong
above the core clock (9.4 MHz TCK on its 8 MHz crystal), so on an e200 it is the SRAM check that sets the
limit, and the pick is also held to half the core clock read from ME_GS and the FMPLL (the crystal taken as
8 MHz, `DORY_FXOSC_HZ` otherwise; `dory e200 clocks` measures it). Measured: `--khz auto` searches in 0.1-0.3 s on the F429 (JTAG chain or
SWD) and 1.2 s on the MPC5606BK, against 0.5-0.9 s and 18.8 s for the sweep. Every command prints the
clock it used (`TCK 4000 kHz (cached in probe RAM, ...)` on stderr; with `--json`, `tck_khz` and the result's
`tck`). When the check halted a running core (the e200's SRAM check does, for about 250 ms), it adds
`NOTE: Core halted for check, specify connect frequency with --khz to avoid this` (`halted_core` in the
JSON, and the NOTE as a warning). The probe keeps one record: on a board used over both SWD and JTAG, switching between them searches
again (0.1 s on the F429).

Wire errors: a DAP_Transfer that ends in a parity error, an ACK that isn't one, or no ACK once the link has
worked (not the target's WAIT or FAULT) halves the clock, sets the SWD port up again, resyncs the line and
runs the transfer again, if it can run again unchanged (every DRW access after its TAR write). Clean, the
command carries on at the lower clock, a line says so, and the next `--khz auto` on the same target starts
from the lower clock. It halves again on each error, down to 100 kHz; below 1 MHz it warns once that the
link is slow and points at the wiring and `dory doctor`. Only errors at 100 kHz end the command, with a
`wire errors:` message.
`dory doctor` step 7 counts them at the default clock; `dory scan --json` carries a `wire` object in its result. The
sweeps and doctor's measuring steps turn this off: there the errors are the measurement.

### Sessions: serve and MCP

`dory batch FILE` is the same session for a shell script: one command line a line, as you'd type it after `dory`
(`#` comments, `sleep SECONDS`), the usual text out, stopping at the first line that fails unless `--keep-going`.
`--each "--tap-enable GP8 --khz 6000"` adds options to every line that doesn't give its own. On an MPC5777C that
means JCOMP rises once for the whole file instead of once a command (G9572), which matters since each rise sets NCF 9
about 1 time in 32 (G9569). The catch: after a halt, JCOMP up holds the debug freeze for the rest of the batch, so
FRZ timers stay stopped; `--tap-release` on any line lets the pin go when the batch ends.

`DORY_RISE_LOG=FILE` (G9575, off unless set) appends one line to FILE for each process that raises the TAP-enable
pin from low: the time, command, probe and pin, whether the pin was let go at the end, and on an MPC5777C NCF 9's
status read right after the rise (`set`, `clear`, or `unread` when the command didn't read the FCCU). So a bench's
ordinary use counts rises and NCF 9 sets too. Reading it costs an OP10 (a write to FCCU_CTRL that latches status,
the same one `safety` does) in any command that raises the pin.

`dory serve` holds the probe open and takes one JSON request a line on stdin, one answer a line on stdout (the
same result shape, with the request's `id`). So the clock is found once and kept, a halt stays a halt between
requests, and breakpoints stay set until cleared. Its first line, before any request, has the standing facts
(probe, level, part, what the session keeps) in words; they aren't repeated in each answer, and
`{"command": "session"}` gives them again.

```
{"id": 1, "command": "halt"}
{"id": 2, "command": "peek", "args": {"addr": "0x20000010"}}
{"id": 3, "command": "bp", "args": ["0x08000100"]}
```

`args` is an object (each argument by its name in `dory COMMAND --help`, any case, `--` or not, `-` or `_`; a flag
is `true`) or the command line's words as a list. A string follows the command line's rules; a JSON number is
decimal, an address too (it is passed on as `0d...`).

A long command sends what it sees as it goes, as event lines with its request's `id`, before its answer (which
still has all of it): a watch's samples, a capture's hits, an e200 `sample` or `capture`, UART bytes in `uart read`
and `reset-capture`. So a 10 s watch on the F429 at 10 reads a second gives 100 event lines over the 10 s, not one
answer at the end.

```
{"id": 4, "event": {"kind": "sample", "t_s": 0.1, "values": ["0x0001a2b3"]}}
```

The UART tap is on for the whole session, both ports at 115200 (a `uart` command with `--baud` changes it), and
every byte it hears is kept on the host, including what comes between requests while the client is quiet (4 MB,
the oldest let go past that, and said so). `uart read --since "session start"` gives all of it, the boot log
included; `--since "last read"` what came since the last one. Outside a session `--since` is a usage error.

`dory mcp` is an MCP server on stdio over the same session (no HTTP), with about a dozen tools by what they're
for rather than one per command: `probes`, `lock_status`, `doctor`, `scan`, `check`, `read_memory`, `regs`,
`run_control`, `watch`, `profile`, `faults`, `uart`, `pins`, `bscan`, `write_memory`, `run_ram`, `stub_call`, `flash`. A tool
with several ops takes `op` (`run_control {"op": "step", "n": 3}`); the ops map to `dory step` or `dory e200 step`
by the session's core (`--core`, cortex-m unless `--fake e200`). Each tool's arguments, level and annotations come
from the table (`host/src/mcp.rs`). A `tools/call` with a `progressToken` in its `_meta` gets each of the
command's events as a `notifications/progress` on it, the event as JSON in `message` (MCP sends none without a
token). `flash` is two calls (docs/148 §148.5): op `plan` says what would be erased and
programmed and gives a hash, and op `commit` needs that hash and writes only if the plan still comes out the same
(the flash or the file changed in between: refused, nothing written).

Both take `--max-level inspect|pintest|debug|full`. The session's level is the lower of that and the probe's lock,
and follows the lock if a `lock` command lowers it. A command above the level is refused before the probe sees it
(`refused_by_level`), and a tool above it isn't listed at all. When the probe's lock refuses a transfer (a FAULT, a
DAP_ERROR), the session asks the lock why and the answer is `refused_by_level` with the lock's reason. A second
client on a probe a session holds gets `probe_busy`, with the holder's process ID when it is a `dory` session.

To try it with no hardware: `dory mcp --fake f4`. `host/src/mcp.rs` has a small client (`mcp::Client`), and
`cargo run --example mcp_client -- --probe SERIAL` lists the tools and runs `check` with it. Neither changes any
MCP client's settings.

### The command table

Made by `dory commands --markdown` from the table in `host/src/commands.rs`; `cargo test` fails if this copy differs.
Every command takes `--json`, and every one that opens a probe takes `--probe SERIAL` and `--fake BENCH`. Level is
what the command will need once the lock is in (docs/148 §148.4); `-` touches no target.

<!-- dory commands --markdown: begin -->
| Command | Arguments | Level | What it does |
|---|---|---|---|
| `dory commands` | `[--markdown]` | - | every command: its arguments, level and summary |
| `dory rises` | `FILE.. [--by cmd\|probe\|day]` | - | what DORY_RISE_LOG files say: rises of the TAP-enable pin from low, NCF 9 set or clear just after, and the rate with a 95% interval (G9660) |
| `dory serve` | `[--max-level LEVEL] [--core CORE] [--ws PORT] [--origin URL]..` | - | a session on JSON lines (stdin, stdout, or a WebSocket with --ws) that holds the probe open: one request a line, one answer a line |
| `dory batch` | `FILE [--max-level LEVEL] [--core CORE] [--each WORDS] [--keep-going] [--echo]` | - | command lines run in one session, so the probe and an MPC5777C's JCOMP are raised once for all of them (NCF 9 about 1 rise in 32); after a halt JCOMP up holds the debug freeze for the rest of the batch, so put --tap-release on a line (the pin goes at the end) to let FRZ timers count again |
| `dory mcp` | `[--max-level LEVEL] [--core CORE]` | - | an MCP server on stdio over the same session: about a dozen tools by intent, those the level allows |
| `dory list` |  | - | the CMSIS-DAP probes attached, and any Pico in BOOTSEL |
| `dory scan` | `[--jtag-only] [--swd-only] [--khz N]` | inspect | the JTAG chain (IDCODEs, IR lengths) and the SWD DP and APs, with no model |
| `dory parts list` |  | - | the part files this dory knows (built in, and --parts), and how far each section has been checked |
| `dory parts show` | `NAME [--pins]` | - | one part file as dory read it |
| `dory info` |  | - | Dory's engine version, its limits, the firmware's commit and op table, the probe's chip |
| `dory pads` |  | inspect | each debug pin pulled up then down by Dory: held by the target, or floating |
| `dory doctor` | `[--addr ADDR] [--reads N] [--map SWCLK,SWDIO,TDI,TDO] [--khz N]` | inspect | the wiring: pins, SWD and JTAG (swapped and moved wires found), the speed sweep, pads, sample point |
| `dory bootsel` |  | full | restart the probe into its boot ROM (UF2 drive), to reflash it with no button |
| `dory reboot` |  | - | the probe restarts its own firmware: a watchdog reboot, no reflash |
| `dory tck-scan` | `[--swd] [--ram ADDR:WORDS] [--thorough] [--repeats N] [--bits N]` | inspect | find the highest clean debug clock and pick half of it (what --khz auto does) |
| `dory tck-cache` |  | - | what --khz auto has kept for this probe (its RAM, or a host file with older firmware) |
| `dory tck-cache clear` |  | - | forget it |
| `dory lock status` |  | - | the probe's level, what it refuses, the last refusal |
| `dory lock show` |  | - | the level and the dangerous list the probe keeps |
| `dory lock set` | `LEVEL [--list LIST]` | - | lower the probe's level (no button) |
| `dory lock raise` | `LEVEL [--list LIST]` | full | ask to raise it: somebody presses the probe's BOOTSEL button within 10 s |
| `dory uart read` | `[--port N] [--baud B] [--seconds S] [--until TEXT] [--since WHEN]` | inspect | what the target sends on a UART, from the probe's tap, with the probe's microsecond times |
| `dory la capture` | `[--pins GPn,..] [--rate HZ] [--depth T\|N] [--trigger WHEN] [--pre N%] [--wait S] [--out FILE] [--uart GPn[:BAUD]] [--i2c SCL,SDA] [--spi CS,SCK,MOSI[,MISO][,MODE]]` | inspect | a logic-analyser capture of the probe's own pins: armed, taken, brought back, decoded (docs/153; RP2350 only) |
| `dory la arm` | `[--pins GPn,..] [--rate HZ] [--depth T\|N] [--trigger WHEN] [--pre N%]` | inspect | a capture armed, to read after a transaction (in a `dory serve` session) |
| `dory la read` | `[--wait S] [--pins GPn,..] [--out FILE] [--uart GPn[:BAUD]] [--i2c SCL,SDA] [--spi CS,SCK,MOSI[,MISO][,MODE]]` | inspect | the capture `la arm` started, back from the probe |
| `dory la decode` | `FILE [--pins GPn,..] [--rate HZ] [--out FILE] [--uart GPn[:BAUD]] [--i2c SCL,SDA] [--spi CS,SCK,MOSI[,MISO][,MODE]]` | - | a capture file decoded (or written as another format) |
| `dory uart send` | `TEXT [--port N] [--baud B]` | inspect | send bytes on a UART |
| `dory uart reset-capture` | `[--port N] [--baud B] [--seconds S] [--low-ms MS] [--until TEXT]` | inspect | the boot log: the tap armed on the probe, then nRESET pulsed by it, times from the release |
| `dory trigger` | `[--after-reset US] [--cycles N] [--at POINT] [--until POINT] [--dp REG] [--peek ADDR] [--poke ADDR=VALUE] [--on-pin EDGE] [--delay US] [--delay-cycles N] [--measure] [--seconds S] [--width US] [--active LEVEL] [--low-ms MS] [--shots N] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect (with --poke: debug) | a trigger for a glitcher on GP14: N probe clocks after nRESET's release, on a chosen bit of an SWD transaction, or after an edge the target raises on GP15, all counted in PIO |
| `dory uart selftest` | `[--port N] [--baud B] [--bytes N]` | - | the UART's own loopback inside the probe: every byte back in the tap? |
| `dory read` | `ADDR BYTES [--out FILE] [--khz N]` | inspect | a fast read through the engine (block reads, split at 1 KB) |
| `dory peek` | `ADDR [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | read a word |
| `dory poke` | `ADDR VALUE [--khz N\|auto\|auto-thorough] [--rescan]` | debug | write a word |
| `dory halt` | `[--khz N\|auto\|auto-thorough] [--rescan]` | inspect | halt the core; its pc |
| `dory go` | `[--khz N\|auto\|auto-thorough] [--rescan]` | inspect | resume the core |
| `dory step` | `[N] [--ints] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | single-step, halting first |
| `dory regs` | `[--khz N\|auto\|auto-thorough] [--rescan]` | inspect | the core registers (halted for the read and resumed, if it was running) |
| `dory why` | `[--khz N\|auto\|auto-thorough] [--rescan]` | inspect | the core's state, DFSR, and the breakpoints and watchpoints set |
| `dory cont` | `[--seconds S] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | resume and wait for a halt (exit 3 if it is still running) |
| `dory reset` | `[--halt] [--pin] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | reset the target |
| `dory bp` | `[ADDR..] [--list] [--clear] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | FPB breakpoints |
| `dory wp` | `[ADDR..] [--size N] [--read] [--write] [--rw] [--list] [--clear] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | DWT watchpoints |
| `dory watch` | `ADDR.. [--every-us N] [--seconds S] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | words read on the probe while the core runs; only changes come back, timestamped |
| `dory capture` | `ADDR [--count N] [--host] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | a write watchpoint; at each hit the engine reads PC, LR, r0-r3 and the word and resumes |
| `dory profile` | `[--seconds S] [--syms FILE] [--base ADDR] [--shift N] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | DWT_PCSR sampled on the probe into a histogram |
| `dory faults` | `[--seconds S] [--syms FILE] [--now] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | a vector catch on HardFault: CFSR, HFSR, the fault addresses and the stacked frame |
| `dory run-ram` | `FILE [--at ADDR] [--no-reset] [--khz N\|auto\|auto-thorough] [--rescan]` | debug | load an image into RAM and run it from its vector table |
| `dory stub` | `--image FILE CALL.. [--no-reset] [--khz N\|auto\|auto-thorough] [--rescan]` | debug | load a stub into RAM and call its exports in order; r0 of each |
| `dory pins` | `[--list LIST.json] [--board BOARD.csv] [--skip PIN,..] [--no-walk] [--settle-us N] [--out FILE] [--against GOOD.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | the pull pass and the walking test through the core (docs/144) |
| `dory pins find` | `--pins GP,.. [--khz N] [--swd-only] [--reset-search]` | full | which listed pins SWD (then JTAG) is on, JTAGulator style; drives every listed pin, so wire through ~100 R |
| `dory rom` | `[--khz N\|auto\|auto-thorough] [--rescan]` | inspect | each MEM-AP's ROM table, walked |
| `dory flash` | `FILE ADDR [--commit HASH] [--routine FILE.flm] [--vdd MV] [--read-verify] [--reset-after] [--no-reset] [--shadow] [--i-understand-censorship] [--i-accept-debug-lockout] [--i-understand-otp] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow]` | debug (an e200's shadow sector and OTP: full) | the flash, by the part file's sectors and routine: reads first, skips what is there, erases only what changes, verifies |
| `dory flash plan` | `FILE ADDR [--routine FILE.flm] [--vdd MV] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow]` | inspect | what `dory flash` would erase and program (a Cortex-M's with the plan's hash; a C55's read over Nexus); nothing written, the core left running |
| `dory flash verify` | `FILE ADDR [--routine FILE.flm] [--vdd MV] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow]` | inspect | the flash against a file |
| `dory flash erase` | `ADDR.. [--routine FILE.flm] [--vdd MV] [--reset-after] [--no-reset] [--shadow] [--i-understand-censorship] [--i-accept-debug-lockout] [--i-understand-otp] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow]` | debug (an e200's shadow sector: full) | whole sectors, by the part file's routine |
| `dory flash crc` | `BYTES --at ADDR [--file FILE] [--reset-after] [--no-reset] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow]` | inspect | the target's CRC-32 of a range, by the routine (an e200's), after a reset into debug |
| `dory swo` | `[--baud B] [--cpu-hz H] [--khz N\|auto\|auto-thorough] [--rescan]` | debug | SWO in UART mode, ITM port 0, to the Dory data port (the pin routed by the part file's [trace]) |
| `dory swo off` | `[--khz N\|auto\|auto-thorough] [--rescan]` | inspect | the Dory data port back to RTT |
| `dory check` | `[--pins] [--board BOARD.csv] [--list LIST.json] [--walk] [--against GOOD.json] [--bsdl FILE] [--map MAP.json] [--samples N] [--syms FILE] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect (with the pin pass: pintest) | a board's quick status with no test: the wire, the core, the pins, the boundary TAP |
| `dory pkg show` | `[PART] [--package NAME\|FILE.toml] [--bsdl FILE]` | - | the part's package: each pad's number, name, kind and place (no probe) |
| `dory pkg get` | `[PIN..] [--via WORD] [--setup] [--package NAME\|FILE.toml] [--list LIST.json] [--board BOARD.csv] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect (with --setup: pintest) | each pad's level and mode, by the core's registers or by SAMPLE; nothing written (but --setup's clocks, put back) |
| `dory pkg take` | `[--package NAME\|FILE.toml] [--board BOARD.csv] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | a session's hold (the page's Take control): the core halted and the ports' clocks on until pkg release or the session ends |
| `dory pkg release` | `[--left HOLD.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | the session's hold put back (every register, the clocks, the core resumed if it ran); or one a dead process left |
| `dory pkg set` | `PIN=STATE.. [--via WORD] [--hold S] [--allow P,Q] [--package NAME\|FILE.toml] [--list LIST.json] [--board BOARD.csv] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | set pins (input with the pull up, down or off; output high or low), read back, then put everything back |
| `dory pkg cross` | `PIN.. [--allow P,Q] [--package NAME\|FILE.toml] [--list LIST.json] [--board BOARD.csv] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | each pin set by the core and read by SAMPLE, then driven by EXTEST and read back: the two back ends against each other |
| `dory bus i2c` | `ADDR --scl PIN --sda PIN [--write HEX] [--read N] [--hz HZ] [--half-us US] [--via WORD] [--hse-hz HZ] [--bang] [--pull up\|none] [--capture GPn,..] [--rate HZ] [--capture-out FILE] [--allow P,Q] [--package NAME\|FILE.toml] [--list LIST.json] [--board BOARD.csv] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | I2C master: write, then read after a repeated start (the target's own I2C, or bit-banged) |
| `dory bus i2c-scan` | `--scl PIN --sda PIN [--hz HZ] [--half-us US] [--via WORD] [--hse-hz HZ] [--bang] [--pull up\|none] [--allow P,Q] [--package NAME\|FILE.toml] [--list LIST.json] [--board BOARD.csv] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | which I2C addresses 0x08-0x77 ACK |
| `dory bus spi` | `--cs PIN --sck PIN --mosi PIN --miso PIN [--write HEX] [--read N] [--jedec] [--hz HZ] [--half-us US] [--via WORD] [--hse-hz HZ] [--bang] [--pull up\|none] [--capture GPn,..] [--rate HZ] [--capture-out FILE] [--allow P,Q] [--package NAME\|FILE.toml] [--list LIST.json] [--board BOARD.csv] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | SPI master (mode 0) on four pins: the target's own SPI, or bit-banged |
| `dory bus uart` | `PIN --text TEXT [--baud B] [--via WORD] [--hse-hz HZ] [--bang] [--capture GPn,..] [--rate HZ] [--capture-out FILE] [--allow P,Q] [--package NAME\|FILE.toml] [--list LIST.json] [--board BOARD.csv] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | a UART transmitter (8N1) on one pin: the target's own USART, or bit-banged (not boundary scan) |
| `dory bs length` | `[--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | the boundary register's length, by shifting |
| `dory bs sample` | `[PIN..] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | SAMPLE: each pin's level |
| `dory bs ir` | `[--max N] [--out F.json] [--bsdl FILE] [--map MAP.json] [--dp-bsdl FILE] [--khz N\|auto\|auto-thorough] [--rescan]` | inspect | every instruction's register length, on each TAP |
| `dory bs survey` | `[--list LIST.json] [--board BOARD.csv] [--out FILE] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | the CPU's input register against SAMPLE, pulled up then down |
| `dory bs pulls-off` | `[--list LIST.json] [--board BOARD.csv] [--out FILE] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | how long floating pins keep a level with SAMPLE loaded |
| `dory bs pins` | `[--list LIST.json] [--board BOARD.csv] [--no-walk] [--settle-us N] [--out R.json] [--against GOOD.json] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | the pull pass and walking test through the adapter |
| `dory bs measure` | `[--list LIST.json] [--board BOARD.csv] [--held] [--no-extest] [--out MAP.json] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | learn the cell map from the chain: each pin's input, output and control cells |
| `dory bs drive` | `PIN=LEVEL.. [--safe P,Q] [--allow P] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | EXTEST: drive pins and read them back |
| `dory bs toggle` | `PIN [--scans N] [--safe P,Q] [--allow P] [--bsdl FILE] [--map MAP.json] [--khz N\|auto\|auto-thorough] [--rescan]` | pintest | EXTEST: toggle a pin, host-driven and on the probe, and compare |
| `dory bs write-bsdl` | `--map MAP.json [--bsdl REF] [--entity NAME] --out F.bsd` | - | a BSDL from a measured map, with nothing in it that wasn't measured (no probe) |
| `dory bs diff` | `--bsdl MEASURED.bsd --ref REF.bsd [--all]` | - | a measured BSDL against a reference, by cell and by port (no probe) |
| `dory e200 doctor` | `[--khz N]` | inspect | the JTAGC, the OnCE hand-over, the core, SRAM, and the speed sweep |
| `dory e200 id` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | the JTAGC IDCODE, OnCE JTAG ID, the MIDR and the flash configuration (SIUL MIDR1/2 and PFCR0; the MPC5777C's SIU_MIDR and PFCR1) |
| `dory e200 status` | `[--both] [--tb] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | the OSR, and the CPUSCR if halted |
| `dory e200 halt` | `[--both] [--tb] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | halt the core |
| `dory e200 go` | `[--both] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | resume the core |
| `dory e200 step` | `[N] [--ints] [--both] [--tb] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | single-step |
| `dory e200 regs` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | the GPRs, CR, LR, CTR, XER and the exception SPRs |
| `dory e200 spr` | `NAME [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | read one SPR of the halted core (a stuffed mfspr) |
| `dory e200 set-spr` | `NAME VALUE [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | write one SPR of the halted core (a stuffed mtspr), read back |
| `dory e200 set-pc` | `ADDR [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | set the pc of the halted core |
| `dory e200 dreg` | `NAME [VALUE] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | read or write one debug register through the OnCE (IAC5-8, the IAC/DAC compare modes) |
| `dory e200 reset` | `[--halt] [--entry] [--keep-mmu] [--catch] [--seconds S] [--write ADDR=VALUE,..] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | reset the part |
| `dory e200 break` | `ADDR [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an IAC breakpoint (kept until clear; a --tlr keeps it too, TL37) |
| `dory e200 watchpoint` | `ADDR [--read] [--write] [--value V] [--size 1\|2\|4] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | a DAC watchpoint; with --value, an e200z7's data value compare as well (DVC1-2) |
| `dory e200 clear` | `[WHAT] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | clear breakpoints and watchpoints |
| `dory e200 breaks` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | the breakpoints and watchpoints set |
| `dory e200 wait` | `[--seconds S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | wait for a halt (exit 3 if still running) |
| `dory e200 clocks` | `[--seconds S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | the core clock from the registers (MPC5606BK ME/CGM, MPC5777C SIU/PLLDIG), measured with the STM, and the crystal it implies |
| `dory e200 faults` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | the exception registers and the reset flags |
| `dory e200 profile` | `[--samples N] [--gap-ms MS] [--halt] [--host-loop] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | where the core spends its time: on an e200z7 its latest branch targets from the PC FIFO, the core never stopped; otherwise PC samples, each by halting it |
| `dory e200 top` | `[--samples N] [--gap-ms MS] [--host-loop] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: both cores' latest branch targets (PC FIFO) and eTPU engine A's channel in service (CSSR), sampled together, nothing halted; the loop runs on the probe |
| `dory e200 pmc` | `[--events E,..] [--seconds S] [--word ADDR] [--latch N] [--every-ms MS] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an e200z7's performance monitor: its registers, or with --events a count with the core running, or with --latch the time to the Nth event (halts only to set up and to read the end) |
| `dory e200 ecc-inject` | `ADDR [--first DW] [--second DW] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | an MPC5777C: an ECC error in code flash on purpose, by programming a doubleword twice, then read over Nexus and from Core0 with the C55, ERM and FCCU read around each step; refused outside Large 1-31, on a block that isn't blank, or if an FCCU flash/ERM fault would reset the part |
| `dory e200 pins` | `PADS [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: each pad's SIU PCR (function, buffers, pulls), GPDO and GPDI, and the SIU_IMUX registers; over Nexus, nothing halted, nothing written |
| `dory e200 powercycle` | `STEP [--state FILE] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C, around a power cycle with Dory left plugged in. pre: checks the firmware pairs with this dory, both nothing halted on Core0 and the safety state, then lets JCOMP (--tap-enable) go, so with the JTAG pins (inputs after every command) nothing of Dory's drives the header. post: the firmware and pairing again, JCOMP up, the part running, SIU_RSR for a power-on, and the NCFs against pre's |
| `dory e200 pins follow` | `PAD [--pads LIST] [--toggles N] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | an MPC5777C: which pads follow one pad, to find where a wire goes. Drives only PAD (GPIO, PCR 0x0300), turns on the input buffer of the pads read, toggles PAD and reads every GPDI each time, then puts every PCR and GPDO back as found; the core running, over Nexus. Refuses a pad the image uses (a peripheral function, or OBE already set) |
| `dory e200 stcu` | `[--unhalt] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | an MPC5777C: what the self-test unit recorded (G9215): SIU_RSR's sources, whether JCOMP was already up, every STCU2 status word with ERR_STAT named, and per side (off-line, on-line) nothing recorded or what is set; over Core0's Nexus, nothing halted |
| `dory e200 periph` | `[NAMES] [--model DULSE/hw] [--all-fields] [--survey] [--skip BLOCK,..] [--from BLOCK] [--max-blocks N] [--at-reset] [--expect FILE] [--hold SIU.HLTn.X] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: a block's registers read over Core0's Nexus, the core running, each with its fields from the SVD (G9210). A block its SIU_HLTn bit halts isn't read, nor is a register whose read has a side effect |
| `dory e200 boot` | `[--dis N] [--objdump PATH] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: how it booted, read over Core0's Nexus with the core running: SIU_RSR's reset sources and BOOTCFG, the five RCHW places in the BAM's search order (valid, flags, start address) and the words at the taken one's start (G9661). SSCM_LCSTAT is never read |
| `dory e200 safety` | `[--watch] [--panel] [--interval-ms MS] [--seconds S] [--timeline] [--ops] [--cmu] [--count N] [--until-ncf N] [--clear-ncf N,..] [--unhalt-stcu] [--ncf-table FILE] [--armed] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | an MPC5777C: lockstep, the FCCU (state by OP3, NCF status by OP10, each set NCF named and its reaction), the ERM channels, PMC and CMU events, SIU_RSR; over Core0's Nexus, nothing halted |
| `dory e200 safety inject` | `NCF [--reaction WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | an MPC5777C: fake one NCF through FCCU_NCFF and clear it, its reaction for the run set in CONFIG and put back (never a lock, NMI, EOUT or reset reaction); STAT, IRQ_STAT and the NCF's status bit read in between, over Core0's Nexus |
| `dory e200 coverage` | `[--seconds S] [--gap-ms MS] [--elf FILE] [--walk WALK.json] [--trace TRACE.json] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: which code runs, from both cores' PC FIFOs (all eight targets a read) sampled with nothing halted, by function, against dulse's walk of the image |
| `dory e200 audit` | `[--model DULSE/hw] [--block NAME,..] [--passed] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: the peripheral configuration of a running image, read over Core0's Nexus with nothing halted or written, judged against dulse's field rules (the ones a snapshot can judge: never, only, as_stored) |
| `dory e200 intc` | `[--model DULSE/hw] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: the INTC as it stands (vector modes, each core's priority, every source with a priority and which core it goes to), read over Core0's Nexus with nothing halted or written, IACKR never read; with dulse's model, each source's enables too: a priority on a source not enabled, or a source enabled with priority 0 |
| `dory e200 edma` | `[--instance A\|B] [--channel N,..] [--all] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C's eDMA: CR, ES with the error channel, the ERQ/INT/ERR/HRS sets and each channel's TCD decoded in the view its bits pick (NBYTES MLNO/MLOFFNO/MLOFFYES, CITER/BITER ELINKNO/YES); over Core0's Nexus, nothing halted |
| `dory e200 dis` | `[ADDR] [--count N] [--before BYTES] [--booke] [--objdump PATH] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | VLE disassembly around the pc, read over Nexus (the core keeps running), by binutils' objdump |
| `dory e200 cores` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: both cores' state and PC FIFOs (read twice, 10 ms apart) and INTC's CPR per core, nothing halted or written, so safe on a lockstep Core1 with NCF 42 armed |
| `dory e200 pcfifo` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an e200z7: the last eight change-of-flow targets, oldest first, read without stopping the core |
| `dory e200 count` | `[--dac ADDR] [--end ADDR] [--read] [--write] [--iac ADDR] [--insns] [--irqs] [--seconds S] [--every S] [--word ADDR] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an e200z7: count events with the debug counter (DBCR3/DBCNT) while the core runs; halts only to set up and to read the end |
| `dory e200 sample` | `ADDR.. [--count N] [--seconds S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | words read at intervals, halting the core for each |
| `dory e200 capture` | `ADDR [--end ADDR] [--count N] [--seconds S] [--quiet] [--read] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | a data watchpoint, stores (or loads with --read): pc, lr and the word at each hit (with --end, every access in a range) |
| `dory e200 once` | `RS [VALUE] [--bits N] [--halted] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | one OnCE register by its select, raw: read, or write and read back |
| `dory e200 exec` | `WORD [--wbbr V] [--ffra] [--booke] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | run one instruction word on the halted core, as the program (its registers are changed); WBBRlow and the OSR after |
| `dory e200 nexus reg` | `INDEX [VALUE] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | one Nexus 3 register through the OnCE (NEXUS3-ACCESS), raw: read, or write and read back; the core isn't stopped |
| `dory e200 nexus watch` | `ADDR [--end ADDR] [--read] [--write] [--seconds S] [--every-ms MS] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an e200z7: Nexus data-trace range 1 as a watchpoint, latched in DC1 through WT/DTSTC; the core never stopped (exit 3 if no hit) |
| `dory e200 nexus bus-watch` | `ADDR [--client WORD] [--read] [--write] [--seconds S] [--every-ms MS] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: a bus Nexus client's watchpoint #1 starting data trace (WT), its registers polled for anything that moves (exit 3 if nothing) |
| `dory e200 gdbserver` | `[--port PORT] [--log] [--cpu N] [--allow-ncf42] [--wait-s S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | GDB's remote protocol for one connection: registers, memory, hardware breakpoints, watchpoints (Core0's two DACs), step; an MPC5777C's two cores as threads 1 and 2: Core0 halted and run as usual, Core1 read-only and never halted (--allow-ncf42: both halted and resumed together; --cpu 1: Core1 alone, read-only); `monitor` status, flash, reset [halt], dis, safety, edma [a\|b], etpu status [a\|b\|c] |
| `dory e200 etpu id` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C: which JTAGC instruction reaches the eTPU Nexus (NDEDI, NSEDI): each candidate client's DID |
| `dory e200 etpu status` | `[--map FILE] [--lst DIR] [--engine WORD] [--tcr] [--count N] [--every MS] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C eTPU engine through its Nexus (NDEDI): running or halted, DC, DS, and when halted the microPC and CFSR (flags, channel); --tcr adds TCR1/TCR2 |
| `dory e200 etpu halt` | `[--map FILE] [--engine WORD] [--seconds S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | halt an MPC5777C eTPU engine (DC DBE + DBR) at the end of its microcycle; the halt lasts while the TAP enable does (a session). On an engine running CRANK or CAM the halt loses the engine's sync, and go doesn't bring it back (NB59, G9664) |
| `dory e200 etpu step` | `[--map FILE] [--lst DIR] [N] [--engine WORD] [--seconds S] [--go] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | single-step an MPC5777C eTPU engine (halted first if running): the microPC, DS and CFSR after each microcycle. On an engine running CRANK or CAM the halt loses the engine's sync, and go doesn't bring it back (NB59, G9664) |
| `dory e200 etpu force` | `[--map FILE] [--lst DIR] WORD [--engine WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | force one microinstruction into a halted MPC5777C eTPU engine (NDEDI INST): a jump moves the microPC, others leave it; the engine stays halted |
| `dory e200 etpu break` | `[--map FILE] [--lst DIR] [--at SYM] [MPC] [--slot N] [--clear] [--wait S] [--data ADDR] [--rw WORD] [--value V] [--mask M] [--engine WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | an MPC5777C eTPU instruction or data breakpoint (NDEDI BWC/BWA/BWD), DC DBE on so it halts; the engine halts before the word runs (or the SPRAM access happens). A data breakpoint needs --wait and is cleared at the end. On an engine running CRANK or CAM the halt loses the engine's sync, and go doesn't bring it back (NB59, G9664) |
| `dory e200 etpu regs` | `[--cpba N] [--aid K] [--engine WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | an MPC5777C eTPU engine's registers (P, A-D, SR, DIOB, TCR1/2, ERTA/B, TPR, TRR, RAR, MACH/L, CHAN, bases), halted inside a thread: forced into the serviced channel's frame (found by a nonce) and read from SDM, P put back |
| `dory e200 etpu cbi` | `STATE [--dbe] [--engine WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | an MPC5777C eTPU engine's DC CBI: halt it on the device's debug request (off out of reset on the DEVB), DC read back; lasts while the TAP enable does |
| `dory e200 results` | `[PROBE] [--at ADDR] [--slots N] [--count N] [--every MS] [--all] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | a probe's results block (magic, probe id, status, spare, then slots at +0x10 + 4n) read over Core0's Nexus with nothing halted, each slot named from the probe's source |
| `dory e200 etpu params` | `CH [--engine a\|b\|c] [--names FILE].. [--map FILE] [--param SPEC].. [--global SPEC].. [--count N] [--every MS] [--globals] [--watch NAME,..] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C eTPU channel's parameter frame, read from SDM over Core0's Nexus with nothing halted (not the engine, not the core): its CnCR's CPBA and function, then the frame, named from --names or --map; raw words without |
| `dory e200 etpu set` | `CH SETS [--engine a\|b\|c] [--names FILE].. [--param SPEC].. [--global SPEC].. [--dry-run] [--restore] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | write named parameters of a running MPC5777C eTPU channel's frame over Core0's Nexus, then read them back: 24-bit ones through the PSE mirror so the word's top byte is never written, 32-bit ones as words, 8- and 16-bit ones as sub-word Nexus writes |
| `dory e200 etpu profile` | `[--engine a,b,c] [--samples N] [--gap-us US] [--no-burst] [--host-loop] [--names FILE].. [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | an MPC5777C's eTPU engines sampled over Core0's Nexus, nothing halted: the channel in service (CSSR) and its function (CnCR CFS), named from --names; the microPC can't be read while an engine runs |
| `dory e200 etpu go` | `[--map FILE] [--lst DIR] [--at SYM] [--engine WORD] [--keep-debug] [--to MPC] [--data ADDR] [--rw WORD] [--value V] [--mask M] [--wait S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | resume an MPC5777C eTPU engine (DBR, SS clear, CBR; DBE off unless --keep-debug), or run it to a microPC (--to) or an SPRAM access (--data) |
| `dory e200 nexus read` | `ADDR BYTES [--out FILE] [--double] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | read memory over the Nexus read/write access (RWA/RWCS/RWD), with the core running or halted as it is |
| `dory e200 nexus sub` | `ADDR [--size WORD] [--write V] [--value V] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | one 8- or 16-bit Nexus access, RWD shown raw with the word around it (where the Nexus puts a byte or halfword in RWD, G9167) |
| `dory e200 nexus write` | `ADDR VALUE.. [--double] [--no-readback] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | write words over the Nexus read/write access, with the core running or halted as it is; read back the same way |
| `dory e200 peek` | `ADDR [WORDS] [--view WORD] [--raw] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | read words: halting the core for it, except a running e200z7, read over Nexus |
| `dory e200 poke` | `ADDR VALUE.. [--raw] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | write words, read back |
| `dory e200 read` | `ADDR BYTES [--out FILE] [--raw] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | inspect | read bytes: halting the core for it, except a running e200z7, read over Nexus (whole words) |
| `dory e200 load` | `FILE --at ADDR [--raw] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | write a file into RAM and read it back |
| `dory e200 run-ram` | `FILE --at ADDR [--entry ADDR] [--stop ADDR] [--seconds S] [--swt-off] [--keep-mmu] [--sw-dacs] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | load code into RAM and run it |
| `dory e200 stub` | `--image FILE CALL.. [--swt-off] [--keep-mmu] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | load a stub and call its exports in order |
| `dory e200 trace` | `FILE --at ADDR [--entry ADDR] --steps N [--fill ADDR:BYTES].. [--window ADDR:BYTES].. [--spr NAME,..] [--through-exceptions] --out FILE.json [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force] [--no-bus]` | debug | reset into debug, load, and step one instruction at a time, recording the state after each |
<!-- dory commands --markdown: end -->

### More about the commands

The table only gets one line per command, so here's how each one works and what it measured on the bench.

| Command | More about it |
|---|---|
| `dory list`, `dory info` | Probes attached; the firmware, the probe chip and its clock |
| `dory pads` | Each debug pin pulled up, then down, then released and read: held by the target, or not |
| `dory doctor` | Pins, SWD (and swapped), JTAG (and every pin arrangement), a speed sweep with error counts at each real clock step, pad settings, the sample point |
| `dory scan` | The JTAG chain (IDCODEs, the IR split) and the SWD DP and APs |
| `dory read` | A fast read through the probe's engine (437 KB/s at 37.5 MHz on an F429) |
| `dory peek`, `poke`, `halt`, `go` | One word, the core |
| `dory run-ram` | Reset, load an image into RAM, run it from its vector table |
| `dory watch` | Words read on the probe while the core runs; only changes come back |
| `dory capture` | A DWT write watchpoint; on each hit the probe reads PC, LR, r0-r3 and the word, and resumes |
| `dory profile` | PC sampling (DWT_PCSR) into a histogram on the probe; by function with a symbol file |
| `dory faults` | A HardFault caught: CFSR/HFSR decoded, the stacked frame, the faulting function |
| `dory flash` | Flash from the part file (docs/147 §147.6): its `[memory] flash` sectors and a routine with FLM's entry points (`parts/flash/stm32f4.flm` for the F40x and F42x, or a vendor's FLM with `--routine`). Reads first, skips unchanged sectors, erases only what changes, verifies. `flash plan` gives the plan and a hash, `--commit HASH` writes only that plan. Both banks on a 2 MB F42x |
| `dory regs`, `step`, `why`, `cont` | Cortex-M core registers; one instruction at a time (off a breakpoint too); the run state and why it halted (DFSR); run until it halts |
| `dory bp` | FPB breakpoints (version 1: code below 0x20000000 only, so not in SRAM on a Cortex-M4); `--clear` with addresses clears those, alone it clears all |
| `dory wp` | DWT watchpoints: the core halts on the access |
| `dory reset` | SYSRESETREQ, or the nRESET pin; `--halt` stops at the reset vector |
| `dory rom` | Each MEM-AP's ROM table walked: every CoreSight component with its CIDR/PIDR, ARM's Cortex-M parts named |
| `dory bs ...` | Boundary scan and the board checks through it: one command set over a target adapter. The part comes from the chain's IDCODEs (`--part` overrides) and its file's `[bscan] shape` picks the adapter: `adi-jtagdp-plus-boundary-tap` (an Arm JTAG-DP and the boundary TAP on one chain; the opcodes from the BSDL) or `e200-jtagc-once` (an MPC56xx JTAGC and the e200 OnCE on one TAP; the opcodes from the part file). A chain no part file names gets the Arm shape when `--bsdl` matches one of its TAPs. The cell map is `--bsdl F` (the part's BSDL) or `--map M.json` (a measured map); the pins are the part file's (`--board` for the board's limits) or `--list`. A command the adapter can't do says so. Every run ends with EXTEST off, IDCODE loaded and the core as it was found (the MPC5606BK reset to run) |
| `dory bs length`, `bs sample`, `bs ir` | The boundary register's length by shifting; the pins as SAMPLE sees them; every documented instruction of every TAP loaded and its register's length measured (an instruction that takes the pins only with the safe image, the part held as for EXTEST; nothing undocumented is ever loaded) |
| `dory bs survey`, `bs pulls-off`, `bs pins` | The CPU's input register against SAMPLE, every pin pulled up then down; how long floating pins keep a level with SAMPLE loaded; the pull pass and walking test through the adapter's core access (`dory pins` without the boundary-scan chain) |
| `dory bs measure` | Each floating pin's input, output and control cells learned by SAMPLE while the core drives it (`--held`: held pins the list lets be driven, too; pull-only pins by their input cell), then each pin driven by its own cells under EXTEST for one scan high and one low; the map against the cell map. The map also records IDCODE, IR length and capture, the boundary register's length, the safe image |
| `dory bs drive`, `bs toggle` | EXTEST by pin (with `--safe` pins from the board and `--allow`), read back; a toggle every scan from the host and, where the adapter has one, as a program on the probe |
| `dory bs write-bsdl`, `bs diff` | No probe: a BSDL from a measured map (measured cells only, opcodes from REF, else the part file's, else BYPASS only; read back through the parser before it's written); two BSDLs compared by cell and by port |
| `dory check` | A board's quick status with no test (docs/144 §144.7). The Rust is model-free (the core and debug architecture, and the `dory bs` adapter); what's part-specific comes from the part file picked. The wire (no SWD tried on an e200 chain); the survey: on a Cortex-M over SWD the core state, fault status (CFSR/HFSR), CPUID, ROM table and DWT_PCSR samples (the core not stopped); on an e200 the OnCE status, PVR/SVR, the exception registers when the core is found halted (left halted), and PC samples that halt the core for each one (32 by default, about 11 ms each at 1 MHz; the core left running). Then the part file's reads, decoded (the F42x's RDP, write protection, flash size, DEV_ID), and a finding when the PC is in its boot ROM. Then the pin pull pass (`--pins`, `--board` or `--list`; on the e200 through the adapter's reset into debug) and the boundary-scan TAP through the adapter; findings at the end |
| `dory reboot` | The probe restarts its own firmware (pico-sdk RESET_REQUEST_FLASH). Firmware with reset-to-flash stalls the request and then reboots, so the probe leaving the bus is what says it worked, not the stall (62696cf). `scripts/reflash.ps1` reflashes it |
| `dory swo`, `swo off` | SWO (UART mode) to the Dory data port, ITM port 0 decoded on the probe; off returns it to RTT |
| `dory pins` | Each pin pulled up, then down: floating, held high, held low or active; then each floating pin driven in turn to find shorts. `--against` lists what differs from a saved run of a good board. The pins are the part file's, the debug wire's own left alone, with a board file's limits (`--board`); or a list from `dulsec debug pins` (`--list`, dulse-design docs/144) |
| `dory pins find` | Which of the listed Pico pins a target's SWD is on, then JTAG, JTAGulator style. Each pin first gets the `dory pads` survey; then every ordered pair is tried as SWCLK/SWDIO (line reset, JTAG-to-SWD, line reset, DPIDR; and again after a dormant wake), and a DPIDR counts only if it looks like one and reads the same twice and once at a tenth of the clock. JTAG goes over TCK/TMS/TDO triples for an IDCODE (TDI doesn't matter for that), then finds TDI by sending a pattern through BYPASS. Every hit is listed, not just the first. 1 MHz by default. Dory's own pins (GP1 nRESET, GP4/5 and GP12/13 the UARTs, GP25 the LED, and the ones not on the header) are refused by name. At the end the listed pins are inputs with no pulls and the debug pins are back on GP2/3/6/7. **NOTE:** this drives every listed pin as a clock or data output, so on an unknown board it can fight one of the target's outputs for a few hundred clocks. Wire through series resistors (~100 R) unless you know the pins are inputs, and join GND first. No multi-drop SWD (an RP2040's TARGETSEL) yet. `--reset-search` (opt in) then pulls each other listed pin low for 5 ms in turn and reads DHCSR's S_RESET_ST over the SWD it found; a pin that resets the core twice (with a no-pull control before each) is the reset. It does reset the target, and it stops if the target resets by itself (a watchdog) or drops off for good |
| `dory lock raise` | Press the probe's BOOTSEL button only once this is running and the LED blinks fast (10 s). A press with no raise pending does nothing |
| `dory stub` | A stub from `dulsec debug stub` loaded into RAM (after a reset) and its exports called in order, r0 printed |
| `dory e200 id`, `status`, `halt`, `go`, `step`, `regs`, `set-pc`, `reset` | An e200 (MPC56xx) over JTAG and OnCE: the JTAGC's IDCODE, the OnCE ID and status, SIUL MIDR1/2 and PFCR0; run control; GPRs and SPRs. Works on the MPC5606BK (TRK-MPC560xB); a command that needs a halt and finds the core running halts it and resumes after |
| `dory e200 peek`, `poke`, `read`, `load` | Memory through the core (VLE loads and stores through the CPU scan register: the e200z0h has no Nexus read/write block). Blocks go through Dory's script engine: 1 MB of CFlash at 4 MHz in 27.7 s (37.8 KB/s); 1 KB SRAM write-and-read at 1, 4 and 8 MHz: 8.3/11.5, 15.3/32.6 and 17.7/41.1 KB/s on the MPC5606BK. After each injected instruction the TAP spends 2 TCKs in Run-Test/Idle: with none, the OnCE sometimes lost the instruction (one word per USB trip: 3.4-4.7 KB/s, `--slow`) |
| `dory e200 trace` | A program in SRAM stepped one instruction at a time after a reset into debug (SWT off, fills zeroed, image read back), PC, MSR, r0-r31, CR, SPRs and memory windows recorded after each step into JSON (`dory-e200-trace/1`), up to a branch to itself or an exception; the part is reset running after. The oracle for dulse's VLE simulator. About 15 ms a step at 4 MHz (12 SPRs, 8 window words) through the engine, 39 ms with `--slow` |
| `dory e200 clocks` | The MPC5606BK's clock: the source and the core clock from ME_GS and FMPLL_CR, the system clock measured with the STM over S seconds (1 by default; the core halted meanwhile, then left as found, the STM put back), and the crystal that implies against the 8 MHz taken, with the `DORY_FXOSC_HZ` to set when they disagree. On the TRK-MPC5606B: 7.9994 MHz, agrees |
| `dory e200 doctor` | A JTAG-only e200 chain checked in order: the TAP (and the OnCE still holding it, which a Test-Logic-Reset doesn't undo), Capture-IR, IDCODE at 1/4/8 MHz, the OnCE ID and OSR, nRESET, then halted a moment: the PC's region (BAM ROM means J17 at FAB), the SWT, RGM's reset flags, the flash controllers, PFCR0/1 (ERR006620), the engine path against the plain one, and the speed `--khz auto` would pick |
| `dory tck-scan` | The clock search above on its own (`--thorough`: the sweep): a table of every point run (asked and real clock, each check), the highest clean speed, the pick and the time taken |
| `--khz auto` again, `--rescan`, `dory tck-cache`, `tck-cache clear` | `--khz auto` keeps its pick with the target's ID (IDCODEs and IR lengths, or DPIDR and AP IDRs, or an e200's two IDs); the next run with the same ID checks that clock once (about 250 ms on the MPC5606BK, 55 ms on the F429 over SWD) instead of searching, and says so (`TCK 4000 kHz (cached in probe RAM, ID matched, check ok in 256 ms)`), with why it was held lower when it was (`held from 6000 kHz to half the core clock, ...`). The record is in the probe's RAM (unplugging forgets it), or a host file with firmware older than engine version 2 |
| `dory e200 break`, `watchpoint`, `clear`, `breaks`, `wait` | Hardware breakpoints (IAC1-4) and data watchpoints (DAC1-2), kept by every later command until cleared; `wait` says what stopped the core (DBSR) |
| `dory e200 faults`, `profile`, `sample`, `capture` | SRR0/1, CSRR0/1, ESR, DEAR, MCSR, IVPR and RGM's reset flags; PC samples, memory samples and store captures by halting the core for each (the z0h can't be read while it runs) |
| `dory flash`, `flash verify`, `flash erase`, `flash crc` on an MPC5606B | The same commands, picked by the JTAG chain (or `--part`): the modules, their sectors and lock bits, the areas and the censorship words all come from `parts/mpc5606b.toml`'s `[flash]`; the routine is `parts/flash/mpc56.json`. The locks are unlocked by their passwords for the sectors touched only (TSLK kept), each buffer is checksummed on the target before it is programmed, and the plan and the check are a CRC-32 the target computes (1 MB in 5 s). About 330 KB/s, 128 KB in 8.4 s at 4 MHz. The core is left halted at reset; `--reset-after` resets it running instead. `flash erase` takes sector start addresses, as on an F4. No `flash plan` here yet (its CRCs halt the core). The registers `flash-mpc56 info` printed are `dory check`'s part reads now |
| `dory flash --shadow` and the louder flags (e200) | Every other flash area, each behind its flag, checked before any DAP command: the shadow sector's user area (`--shadow`); its NVPWD/NVSCC/NVPFAPR/NVUSRO words, or any shadow erase while they hold a value (`--i-understand-censorship` too); new words that close JTAG by RM Table 5-4 (`--i-accept-debug-lockout` too); TestFlash's OTP areas and NVLML/NVHBL/NVSLL (`--i-understand-otp`: programmed once, never erased). The censorship state before and after is printed first. Additions to erased double words are programmed in place with no erase; reserved space is refused. A `--parts` file can make an area stricter, never looser, and a part known only from one gets no OTP or censorship write at all (docs/147 §147.5) |
| `dory e200 run-ram`, `e200 stub` | A raw image into SRAM and run (or run until IAC1 at `--stop`); a stub's exports called with EABI arguments in r3-r10, r3 printed. `--swt-off` turns off the watchdog a reset into debug leaves on. On the MPC5777C's z7 it writes the BAM's TLB1 map first (`--keep-mmu` leaves the MMU alone) |
| `dory bootsel` | The probe into BOOTSEL mode for reflashing (`scripts/reflash.ps1` does the whole reflash) |

## MPC5777C Guide

The short version, what works and what a halt costs: [docs/mpc5777c-summary.md](docs/mpc5777c-summary.md).
Moved to [docs/mpc5777c.md](docs/mpc5777c.md): every MPC5777C command with an example from the DEVB, the board
rules (`--tap-enable GP8`, never halt Core1, TCK after a SYSDIV change) and the known limits.

## The page

`web/` is the same host crate built for wasm, in a page that talks to the Dory over WebUSB (Chrome 137 or later,
which has JSPI). It runs `dory`'s own command table, so `info`, `pads`, `scan` and `doctor` print the lines the
native `dory` prints; for now those four are the only buttons (none writes the target). `python web/serve.py`
builds it, takes the F429 bench lock and opens it; click Connect once and pick the Dory, after that it connects
on load. `--check` runs the four natively and on the page and compares the lines, `--test` does that on the
fake bench with headless Chrome (CI runs it). `bootsel` and `reboot` can't work from a page (the probe comes
back as a new device, which needs a new grant) and say so.

## Building the firmware

It needs pico-sdk 2.3.0 or newer and arm-none-eabi-gcc. Get the submodules first (FreeRTOS has its own nested one, with the RP2350 port):

```bash
git submodule update --init --recursive
cmake -S firmware -B build-pico2 -DPICO_SDK_PATH=/path/to/pico-sdk -DPICO_BOARD=pico2
cmake --build build-pico2
cmake -S firmware -B build-pico -DPICO_SDK_PATH=/path/to/pico-sdk -DPICO_BOARD=pico
cmake --build build-pico
```

Copy the `.uf2` to the board while it's in BOOTSEL mode.

## Licence

New code is Apache-2.0 ([LICENSE](LICENSE)). The forked firmware keeps its own MIT, Apache-2.0
and BSD-3-Clause headers file by file: see [NOTICE](NOTICE).
