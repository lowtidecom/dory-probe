# Dory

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
  about 1 time in 280 (G7399; bench/mpc5777c/ncf9.md). `--tap-release` lets it go at the end instead, as an input,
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
  `firmware_mismatch`. That last one is a Dory whose firmware speaks another op table than this `dory` (INFO's ops
  byte, `link::OPS` and the firmware's `DORY_OPS`): every command but `dory info` refuses it before sending
  anything, as it would answer nonsense rather than errors. Reflash it from the same commit.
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
| `dory serve` | `[--max-level LEVEL] [--core CORE] [--ws PORT] [--origin URL]..` | - | a session on JSON lines (stdin, stdout, or a WebSocket with --ws) that holds the probe open: one request a line, one answer a line |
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
| `dory e200 id` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | the JTAGC IDCODE, OnCE JTAG ID, SIUL MIDR and PFCR0 |
| `dory e200 status` | `[--both] [--tb] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | the OSR, and the CPUSCR if halted |
| `dory e200 halt` | `[--both] [--tb] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | halt the core |
| `dory e200 go` | `[--both] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | resume the core |
| `dory e200 step` | `[N] [--ints] [--both] [--tb] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | single-step |
| `dory e200 regs` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | the GPRs, CR, LR, CTR, XER and the exception SPRs |
| `dory e200 spr` | `NAME [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | read one SPR of the halted core (a stuffed mfspr) |
| `dory e200 set-spr` | `NAME VALUE [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | write one SPR of the halted core (a stuffed mtspr), read back |
| `dory e200 set-pc` | `ADDR [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | set the pc of the halted core |
| `dory e200 reset` | `[--halt] [--entry] [--keep-mmu] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | reset the part |
| `dory e200 break` | `ADDR [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an IAC breakpoint (kept until clear, or a --tlr) |
| `dory e200 watchpoint` | `ADDR [--read] [--write] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | a DAC watchpoint |
| `dory e200 clear` | `[WHAT] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | clear breakpoints and watchpoints |
| `dory e200 breaks` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | the breakpoints and watchpoints set |
| `dory e200 wait` | `[--seconds S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | wait for a halt (exit 3 if still running) |
| `dory e200 clocks` | `[--seconds S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | the core clock from the registers (MPC5606BK ME/CGM, MPC5777C SIU/PLLDIG), measured with the STM, and the crystal it implies |
| `dory e200 faults` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | the exception registers and the reset flags |
| `dory e200 profile` | `[--samples N] [--gap-ms MS] [--halt] [--host-loop] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | where the core spends its time: on an e200z7 its latest branch targets from the PC FIFO, the core never stopped; otherwise PC samples, each by halting it |
| `dory e200 top` | `[--samples N] [--gap-ms MS] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an MPC5777C: both cores' latest branch targets (PC FIFO) and eTPU engine A's channel in service (CSSR), sampled together, nothing halted |
| `dory e200 pmc` | `[--events E,..] [--seconds S] [--word ADDR] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an e200z7's performance monitor: its registers, or with --events a count with the core running (halts only to set up and to read the end) |
| `dory e200 ecc-inject` | `ADDR [--first DW] [--second DW] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | an MPC5777C: an ECC error in code flash on purpose, by programming a doubleword twice, then read over Nexus and from Core0 with the C55, ERM and FCCU read around each step; refused outside Large 1-31, on a block that isn't blank, or if an FCCU flash/ERM fault would reset the part |
| `dory e200 pins` | `PADS [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an MPC5777C: each pad's SIU PCR (function, buffers, pulls), GPDO and GPDI, and the SIU_IMUX registers; over Nexus, nothing halted, nothing written |
| `dory e200 safety` | `[--watch] [--interval-ms MS] [--seconds S] [--clear-ncf N,..] [--ncf-table FILE] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | an MPC5777C: lockstep, the FCCU (state by OP3, NCF status by OP10, each set NCF named and its reaction), the ERM channels, PMC and CMU events, SIU_RSR; over Core0's Nexus, nothing halted |
| `dory e200 coverage` | `[--seconds S] [--gap-ms MS] [--elf FILE] [--walk WALK.json] [--trace TRACE.json] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an MPC5777C: which code runs, from both cores' PC FIFOs (all eight targets a read) sampled with nothing halted, by function, against dulse's walk of the image |
| `dory e200 edma` | `[--instance A\|B] [--channel N,..] [--all] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an MPC5777C's eDMA: CR, ES with the error channel, the ERQ/INT/ERR/HRS sets and each channel's TCD decoded in the view its bits pick (NBYTES MLNO/MLOFFNO/MLOFFYES, CITER/BITER ELINKNO/YES); over Core0's Nexus, nothing halted |
| `dory e200 dis` | `[ADDR] [--count N] [--before BYTES] [--booke] [--objdump PATH] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | VLE disassembly around the pc, read over Nexus (the core keeps running), by binutils' objdump |
| `dory e200 pcfifo` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an e200z7: the last eight change-of-flow targets, oldest first, read without stopping the core |
| `dory e200 count` | `[--dac ADDR] [--end ADDR] [--read] [--write] [--iac ADDR] [--insns] [--irqs] [--seconds S] [--every S] [--word ADDR] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an e200z7: count events with the debug counter (DBCR3/DBCNT) while the core runs; halts only to set up and to read the end |
| `dory e200 sample` | `ADDR.. [--count N] [--seconds S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | words read at intervals, halting the core for each |
| `dory e200 capture` | `ADDR [--end ADDR] [--count N] [--seconds S] [--quiet] [--read] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | a data watchpoint, stores (or loads with --read): pc, lr and the word at each hit (with --end, every access in a range) |
| `dory e200 once` | `RS [VALUE] [--bits N] [--halted] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | one OnCE register by its select, raw: read, or write and read back |
| `dory e200 exec` | `WORD [--wbbr V] [--ffra] [--booke] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | run one instruction word on the halted core, as the program (its registers are changed); WBBRlow and the OSR after |
| `dory e200 nexus reg` | `INDEX [VALUE] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | one Nexus 3 register through the OnCE (NEXUS3-ACCESS), raw: read, or write and read back; the core isn't stopped |
| `dory e200 nexus watch` | `ADDR [--end ADDR] [--read] [--write] [--seconds S] [--every-ms MS] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an e200z7: Nexus data-trace range 1 as a watchpoint, latched in DC1 through WT/DTSTC; the core never stopped (exit 3 if no hit) |
| `dory e200 nexus bus-watch` | `ADDR [--client WORD] [--read] [--write] [--seconds S] [--every-ms MS] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an MPC5777C: a bus Nexus client's watchpoint #1 starting data trace (WT), its registers polled for anything that moves (exit 3 if nothing) |
| `dory e200 gdbserver` | `[--port PORT] [--log] [--cpu N] [--allow-ncf42] [--wait-s S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | GDB's remote protocol for one connection: registers, memory, hardware breakpoints, watchpoints (Core0's two DACs), step; an MPC5777C's two cores as threads 1 and 2: Core0 halted and run as usual, Core1 read-only and never halted (--allow-ncf42: both halted and resumed together; --cpu 1: Core1 alone, read-only); `monitor` status, flash, reset [halt], dis, safety, edma [a\|b], etpu status [a\|b\|c] |
| `dory e200 etpu id` | `[--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an MPC5777C: which JTAGC instruction reaches the eTPU Nexus (NDEDI, NSEDI): each candidate client's DID |
| `dory e200 etpu status` | `[--engine WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an MPC5777C eTPU engine through its Nexus (NDEDI): running or halted, DC, DS, and when halted the microPC and CFSR (flags, channel) |
| `dory e200 etpu halt` | `[--engine WORD] [--seconds S] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | halt an MPC5777C eTPU engine (DC DBE + DBR) at the end of its microcycle; the halt lasts while the TAP enable does (a session) |
| `dory e200 etpu step` | `[N] [--engine WORD] [--seconds S] [--go] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | single-step an MPC5777C eTPU engine (halted first if running): the microPC, DS and CFSR after each microcycle |
| `dory e200 etpu force` | `WORD [--engine WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | force one microinstruction into a halted MPC5777C eTPU engine (NDEDI INST): a jump moves the microPC, others leave it; the engine stays halted |
| `dory e200 etpu break` | `[MPC] [--slot N] [--clear] [--wait S] [--engine WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | an MPC5777C eTPU instruction breakpoint (NDEDI BWC/BWA), DC DBE on so it halts; the engine halts before the word runs |
| `dory e200 etpu regs` | `[--cpba N] [--aid K] [--engine WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | an MPC5777C eTPU engine's registers (P, A-D, SR, DIOB, TCR1/2, ERTA/B, TPR, TRR, RAR, MACH/L, CHAN, bases), halted inside a thread: forced into the serviced channel's frame (found by a nonce) and read from SDM, P put back |
| `dory e200 etpu cbi` | `STATE [--dbe] [--engine WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | an MPC5777C eTPU engine's DC CBI: halt it on the device's debug request (off out of reset on the DEVB), DC read back; lasts while the TAP enable does |
| `dory e200 etpu profile` | `[--engine a,b,c] [--samples N] [--gap-us US] [--no-burst] [--host-loop] [--names FILE].. [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | an MPC5777C's eTPU engines sampled over Core0's Nexus, nothing halted: the channel in service (CSSR) and its function (CnCR CFS), named from --names; the microPC can't be read while an engine runs |
| `dory e200 etpu go` | `[--engine WORD] [--keep-debug] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | resume an MPC5777C eTPU engine (DBR, SS clear, CBR; DBE off unless --keep-debug) |
| `dory e200 nexus read` | `ADDR BYTES [--out FILE] [--double] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | read memory over the Nexus read/write access (RWA/RWCS/RWD), with the core running or halted as it is |
| `dory e200 nexus write` | `ADDR VALUE.. [--double] [--no-readback] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | write words over the Nexus read/write access, with the core running or halted as it is; read back the same way |
| `dory e200 peek` | `ADDR [WORDS] [--view WORD] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | read words: halting the core for it, except a running e200z7, read over Nexus |
| `dory e200 poke` | `ADDR VALUE.. [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | write words, read back |
| `dory e200 read` | `ADDR BYTES [--out FILE] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | inspect | read bytes: halting the core for it, except a running e200z7, read over Nexus (whole words) |
| `dory e200 load` | `FILE --at ADDR [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | write a file into RAM and read it back |
| `dory e200 run-ram` | `FILE --at ADDR [--entry ADDR] [--stop ADDR] [--seconds S] [--swt-off] [--keep-mmu] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | load code into RAM and run it |
| `dory e200 stub` | `--image FILE CALL.. [--swt-off] [--keep-mmu] [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | load a stub and call its exports in order |
| `dory e200 trace` | `FILE --at ADDR [--entry ADDR] --steps N [--fill ADDR:BYTES].. [--window ADDR:BYTES].. [--spr NAME,..] [--through-exceptions] --out FILE.json [--khz N\|auto\|auto-thorough] [--rescan] [--tlr] [--slow] [--cpu N] [--force]` | debug | reset into debug, load, and step one instruction at a time, recording the state after each |
<!-- dory commands --markdown: end -->

### More about the commands

What the table's one line leaves out: how each works, and what it measured on the bench.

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

*🤖WARNING🤖: This section LLM generated and may read oddly. Will eventually be human-edited for that
real-life touch and typos.*

The `e200` commands as they run on an NXP MPC5777C-DEVB (two e200z759n3 cores in lockstep, eTPU, eDMA, the
FCCU), with output pasted from the board on 2026-12-06 running its stock image. Every example had
`--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000` on the end, which I've cut. GP8 is wired to the DEVB's
JCOMP; you need `--tap-enable` or the TAP stays shut. The raw captures are in `bench/mpc5777c/gd1.sh` and
`gd2.sh`, and the bench notes behind each command are next to them in `bench/mpc5777c/`.

Note that most of these read over the core's Nexus 3 port while the core runs, so the target isn't stopped. Where
a command does halt something it says so in its last line.

### Reset & halt

`reset --halt` pulls the reset pin with the OnCE asking for debug mode, so Core0 stops on the reset vector before
the BAM does anything. Dory then writes the BAM's TLB1 map, as SRAM isn't mapped otherwise.

```
$ dory e200 reset --halt
reset into debug mode
pc 0xfffffffc  ir 0x4bfff054  msr 0x00000000  ctl 0x00000000  wbbr 0x00000000 0x00000000
MMU: the BAM's map in TLB1 entries 0-4 (flash, EBI and SRAM VLE; SRAM and the bridges cache inhibited)
```

Plain `reset` lets it run, and `status` says where it is (0x201 is running, 0x209 is in debug):

```
$ dory e200 reset
reset, running (OSR 0x000 [])
$ dory e200 status
IDCODE 0x1837701d  OSR 0x201 [MCLK]
```

`regs` gives the GPRs and the usual SPRs (it halts the core if it's running, then resumes).

### Count

The performance counters, read while the core runs. `--insns`, `--irqs` and so on, over `--seconds`:

```
$ dory e200 count --insns --seconds 1
   0.251 s       2376281  (read with the core running)
   0.503 s       4756711  (read with the core running)
   0.754 s       7137938  (read with the core running)
9474707 events in 1.004 s (9436715 a second), the core halted only to set up and to read the end
$ dory e200 count --irqs --seconds 1
...
1002 events in 1.003 s (999 a second), the core halted only to set up and to read the end
```

So the stock image takes a 1 kHz tick and spends the rest in its idle loop at ~9.4 M instructions a second.

### PMC

The same counters, four at once by name:

```
$ dory e200 pmc --events cycles,insns,loads,stores --seconds 1
    50038330  cycles (49887304 a second)
     9472427  insns (9443837 a second)
     2366701  loads (2359558 a second)
        8376  stores (8351 a second)
in 1.003 s, the core halted only to set up and to read the end; the registers put back
```

A 50 MHz core doing 0.19 instructions a clock, which is the idle loop polling a flag in flash (I think).

### PC FIFO, Profile & Top

The z7's Nexus keeps the last eight branch targets, readable while it runs. `pcfifo` dumps them, `profile`
samples the newest one over and over, and `top` does that for both cores and the eTPU at once.

```
$ dory e200 pcfifo
the last eight branch targets, oldest first (the core running, not stopped for this):
  0x0081ab2e  Large
  ... (eight the same)
$ dory e200 profile --samples 200
200 PC FIFO reads in 0.87 s, the core never halted; 193 the same as the read before
the latest branch target at each read (where the core last branched to, not the PC):
  0x0081ab2e    198   99.0%  Large
  0x00811ab0      1    0.5%  Large
  0x0081a914      1    0.5%  Large
$ dory e200 top --samples 100
100 samples in 0.94 s, nothing halted for them
Core0 (latest branch target):
  0x0081ab2e    100  100.0%  Large
Core1: held in reset (OSR RESET) in 100 reads; its PC FIFO is left from before, so those aren't counted
eTPU engine A: not read (transport: Nexus read at 0xc3fc0290: bus error (RWCS 0x10000006))
```

Be aware it's the last branch target, not the PC. 0x0081ab2e is the top of the idle loop and 0x00811ab0 is
IVOR4, the external interrupt. The eTPU line fails on the stock image (my guess is the bus error is the
eTPU left in MDIS, see `bench/mpc5777c/etpu-nexus.md`), but with the eTPU on you get its channel in service:

```
$ dory e200 top --samples 50
...
eTPU engine A (CSSR, the channel in service; its microPC can't be read while it runs):
  idle           50  100.0%
  IDLER 0x00f2d569 --> 0x01116e9a
```

### Dis

Disassembles VLE at an address, or by default at the newest PC FIFO target, using `powerpc-linux-gnu-objdump`
(it needs to be on the path):

```
$ dory e200 dis --count 8
0x0081ab2e, the newest PC FIFO target (running, not stopped for this); VLE by powerpc-linux-gnu-objdump:
=> 0x0081ab2e  50 ed 80 30  e_lwz r7,-32720(r13)
   0x0081ab32  7a 12 00 0e  e_beq 0x81ab40
   0x0081ab36  06 67        se_sub r7,r6
   0x0081ab38  7c 9d 38 40  cmplw cr1,r29,r7
   0x0081ab3c  7a 14 00 12  e_blt cr1,0x81ab4e
   0x0081ab40  80 7f        se_lbz r7,0(r31)
   0x0081ab42  18 27 a8 00  e_cmpi cr1,r7,0
   0x0081ab46  7a 16 ff e8  e_beq cr1,0x81ab2e
```

### Nexus Watch

A Nexus data watchpoint on Core0, polled over JTAG, so the core never stops. Here on `dual-loop.bin` (in
`bench/mpc5777c/`), where Core0 counts at 0x4001_0200:

```
$ dory e200 nexus watch 0x40010200 --write --seconds 2
a store in 0x40010200..=0x40010203 within 0.000 s of arming (poll 1 of DC1, 0x00000002)
```

It's Core0's watchpoint only. Watching Core1's counter at 0x4001_0208 the same way says "no hit in 2 s" and
exits 3, which caught me out once.

### Both Cores

`--both` or `--cpu 1` on `status`, `halt`, `go` and `step`. With `dual-loop.bin` both cores run from SRAM:

```
$ dory e200 status --both
core 0: OSR 0x201 [MCLK]
core 1: OSR 0x201 [MCLK]
$ dory e200 halt --both
halting Core1 in lockstep sets NCF 42 (G7398); no reaction is armed, so it only latches in NCF_S1
core 0: OSR 0x209 [MCLK DEBUG]  pc 0x40010060
core 1: OSR 0x209 [MCLK DEBUG]  pc 0x400101aa
$ dory e200 go --both
core 0: OSR 0x201 [MCLK]
core 1: OSR 0x201 [MCLK]
```

### Lockstep Guard

That warning above is the guard. On this part, a debug halt of Core1 while lockstep is on sets FCCU NCF 42
(G7398), and if the software has given NCF 42 a reaction, halting Core1 sets one off. So before anything that
would halt a running Core1 (`halt`/`step --cpu 1` or `--both`, `break`/`watch --cpu 1`, `gdbserver`), Dory reads
SIU_LOCKSTEP and the FCCU's NCF 42 set-up over Core0's Nexus. If lockstep is on and NCF 42 has no reaction you get
the warning, once a session:

```
$ dory e200 halt --cpu 1
pc 0x400101aa  ir 0x18638001  msr 0x00000000  ctl 0x00000002  wbbr 0x0006b1cf 0x00000000
halting Core1 in lockstep sets NCF 42 (G7398); no reaction is armed, so it only latches in NCF_S1
```

If NCF 42 IS enabled it refuses (`refused_by_policy`, exit 1) and spells out the reaction, unless you give it
`--force`. See `bench/mpc5777c/lockstep-guard.md`.

Note that NCF 42 isn't the only way a Core1 halt bites. If Core1 holds a SEMA4 gate when you halt it, Core0 sits in
its critical section waiting for that gate, and on the stock image SWT_A then resets the part (G7900, from C's
`halt --cpu 1 --force`). Core0 can free the gate with SEMA4_RSTGT (0xFFF2_4100: 0xE200, then 0x1D00 + the gate),
but Core1 isn't told, so after that it wants a reset, not a `go`.

Looking at Core1 without halting it is fine. `status`, `nexus read`, `pcfifo`, `profile`, `nexus watch` (all with
`--cpu 1`) and `top` left NCF 42 clear in 3 of 3 boots, while `halt --cpu 1` set it every time
(`bench/mpc5777c/core1-nohalt.md`).

`dory e200 gdbserver --cpu 1` uses the same reads, so gdb can look at Core1 while it runs. Memory comes over Core1's
Nexus, the pc is the newest PC FIFO entry (the last branch target, so a little behind where the core really is), and
every other register shows as `<unavailable>`. A continue, step, breakpoint or write gets a 'read-only' error, as the
core is never halted. gdb still thinks it's stopped, as it has to. `--allow-ncf42` gives the normal halting two-core
session instead.

Plain `dory e200 gdbserver` on an MPC5777C with Core1 running gives you both in one session: Core0 is thread 1 with
everything (halted at connect, step, breakpoints, writes, `load`), and Core1 is thread 2 read-only, as above.
Breakpoints go on Core0 alone (an IAC hit on Core1 would halt it), and a continue runs Core0, as Core1 never
stopped. `--allow-ncf42` is the old session where both halt and resume together. With Core1 held in reset (the
stock image) it's Core0 alone either way.

### eTPU

The eTPU engines' debug state over their own Nexus. `--engine a|b|c`:

```
$ dory e200 etpu status
DID 0x4822401d
eTPU_A (NDEDI ENGINE1): running
DC 0x00000000
DS 0x00000010 STP
(microPC and CFSR read 0 unless halted)
$ dory e200 etpu status --engine c
DID 0x4812401d
eTPU_C (NSEDI ENGINE1): running
...
```

`etpu id`, `halt`, `go`, `step`, `break`, `force` and `regs` are there too, for an engine running your own
microcode.

### Safety

One read of everything that would tell you the part is unhappy: lockstep, the last reset's cause, the FCCU's
state and every NCF that's set, the ERM, the temperature sensor and the CMUs.

```
$ dory e200 safety
lockstep: on (SIU_LOCKSTEP LSE 1)
SIU_RSR 0x40008080: last reset ERS (external pin)
FCCU: NORMAL, IRQ_STAT 0x00000000, NCF_TO 65535
  NCF 42 LOCKSTEP_MODE                    set; reaction: none (not enabled)
  NCF 43 ERROR_IN                         set; reaction: none (not enabled)
  enabled: 6 STCU_UF, 12 WDRS_DBRC0, 14 SWTRS0
ERM: no channel flagged (CR 0x00000000 0x00000000 0x00000000)
PMC ESR_TD 0x00000000: no temperature event
CMU_0-8: all off, no events
```

NCF 42 and 43 are always set on this image (the lockstep-mode flag, and ERROR_IN with nothing on the pin). Nothing
is cleared, it only reads (well, it does write FCCU_CTRL with OP10 and OP3, the FCCU's 'read the status' ops).

`--watch` keeps going: the same report once, then a poll every `--interval-ms` (1000) for `--seconds` (or until
Ctrl-C), printing only what changed, each line with the UTC time of day and the seconds since it started. A part in
reset (or a probe gone) is one 'reads failing' line and one 'reads back' line, not a flood of 'not read'. It holds
the probe the whole time, so you can't run another dory command on it meanwhile.

### eDMA

Both eDMA controllers, and every channel that's set up, decoded:

```
$ dory e200 edma
eDMA_A at 0xfff44000: CR 0x0000e480 [EMLM], ES 0x00000000 (no error)
  ERQ 3
  EEI 0,3
  ch0  0x400011b4 4 32-bit -> 0xfff80010 0 32-bit, NBYTES_MLOFFNO 4, CITER 512 / BITER 512, SLAST -2048, CSR DREQ INTMAJOR
  ch3  0xfff80036 0 16-bit -> 0x400019b4 2 16-bit, NBYTES_MLOFFNO 2, CITER 512 / BITER 512, DLAST -1024, CSR INTMAJOR [ERQ]
eDMA_B at 0xfff54000: CR 0x0000e400 [], ES 0x00000000 (no error)
  no channel in use (every TCD zero, no request, interrupt or error bit)
```

Here that's the stock image pushing a buffer out to a peripheral at 0xFFF8_0010 and filling one from 0xFFF8_0036.

### Coverage

Which functions of an ELF ran, from the PC FIFO over S seconds, against what a `dulsec check` walk says can be
reached. You need the ELF and the walk's JSON:

```
$ dory e200 coverage --elf bench/mpc5777c/cov/devb-stock2.elf --walk bench/mpc5777c/cov/stock2-walk.json --seconds 5
5.0 s: Core0 908 reads (0 halted, 0 in reset), Core1 0 reads (0 halted, 908 in reset); nothing halted for them
14 distinct targets (14 Core0, 0 Core1), in 7 of the ELF's 225 functions; 0 outside every function
walk: 118 of 228 functions reached (ended by budget); 110 not reached (the walk counts 228 functions, the ELF's symbol table 225)
reachable by the walk, never seen to run (111):
  0x00811800 f_00811800
  ...
ran, but the walk says it can't be reached (3):
  0x008132ec f_008132ec: Core0 4 reads, Core1 0
  0x0081a8c8 f_0081a8c8: Core0 4 reads, Core1 0
  0x0081aa2c f_0081aa2c: Core0 908 reads, Core1 0
ran:
  0x00800400 _start: Core0 4, Core1 0
  0x00811ab0 IVOR4_00811ab0: Core0 7, Core1 0
  ...
```

The 'ran but unreachable' list is the interesting one, but note the walk here was cut short
(`DULSE_WALK_BUDGET=300000`, else it takes hours on this image), and all three of those have direct callers in
the ELF the walk just didn't get to. See `bench/mpc5777c/coverage.md`.

### gdbserver & Flash

`e200 gdbserver` serves gdb on port 3333 (`--port`). On an MPC5777C, Core0 is thread 1, halted when gdb
connects, and a running Core1 is thread 2, read-only: never halted (a halt sets the FCCU's NCF 42), pc from the
PC FIFO, memory over its own Nexus. `--allow-ncf42` gives you the old session that halts both. On the stock image
Core1 is held in reset, so you just get Core0. Breakpoints are hardware (IACs). `watch`, `rwatch` and `awatch` use
Core0's two DACs, so two one-word watches at once; a third gets you gdb's 'You may have requested too many hardware
breakpoints/watchpoints'. The DAC compares the access's exact address, so watch the word's first byte. Anything
wider than a word (`watch arr` on an array, or a word that crosses a word boundary) takes both DACs as one range,
so it's alone; any access that starts inside the range hits it, but one that starts below it and runs in doesn't.
It sends gdb a memory map with the C55 flash blocks in it, so `load` programs code flash through the same planner
`dory flash` uses:

```
(gdb) set endian big
(gdb) target remote :3342
0x0081ab2e in ?? ()
(gdb) load devb_blink.elf
Loading section .dulse.head, size 0x8 lma 0x800000
Loading section .text, size 0x1338 lma 0x800008
Start address 0x00800008, load size 4928
Transfer rate: 892 bytes/sec, 2464 bytes/write.
(gdb) x/2wx 0x800000
0x800000:	0x015a0000	0x00800008
```

The 892 bytes/sec is misleading, most of that is the sector erase. Use `set remotetimeout 120` or gdb gives up
during the erase. The `monitor` commands are the CLI's, with the same output:

```
(gdb) monitor status
core 0: OSR 0x209 [MCLK DEBUG] pc 0x0081ab2e
breakpoints (IAC, on every core):
(gdb) monitor reset halt
reset into debug: Core0 at the reset vector, the BAM's MMU map, SWT_CR 0xff00010a; Core1 held in reset until software starts it
(gdb) p/x $pc
$1 = 0xfffffffc
```

You get `status`, `flash`, `reset [halt]`, `dis [0|1|ADDR]`, `safety`, `edma [a|b]` and `etpu status [a|b|c]`.
Do `maint flush register-cache` after a `monitor reset halt`, as gdb doesn't know the PC moved.

### Sick Core

If something has left the core running very slowly (H's probe once left SIU_SYSDIV at /16, so 1 MHz off the
IRC), every command that stuffs instructions into the core times out, and older Dory builds wouldn't even reset
it, as the auto TCK check ran first:

```
$ dory e200 reset --halt
dory e200 reset: transport: write at 0x40000000: e_ori r31 didn't complete (OSR 0x201 [MCLK])
```

That's fixed now. `reset` and `status` skip the check and stay at the 1 MHz start clock, and any other command
whose check fails warns and carries on at the start clock. So from a sick core, no `--khz`:

```
$ dory e200 status
IDCODE 0x1837701d  OSR 0x209 [MCLK DEBUG]
pc 0x00000004  ir 0xffffffff  msr 0x00000000  ctl 0x00000002  wbbr 0x40000018 0x00000000
$ dory e200 reset --halt
reset into debug mode
pc 0xfffffffc  ir 0x4bfff054  msr 0x00000000  ctl 0x00000000  wbbr 0x00000000 0x00000000
MMU: the BAM's map in TLB1 entries 0-4 (flash, EBI and SRAM VLE; SRAM and the bridges cache inhibited)
```

The pin reset puts SYSDIV back, and from there any clock works again. gdb's `monitor reset halt` takes the same
path. See `bench/mpc5777c/sick.md`.

### ECC Inject

`e200 ecc-inject ADDR` tries to make a flash ECC error by programming over a doubleword in a blank Large block,
then reads it back both ways and reports the machine check, ERM, FCCU and C55 status. On this part it can't: the
C55 refuses (PEG clear) any over-program whose check bits would have to go 0 --> 1, and still writes the AND of
the data, which reads clean. So it's only useful for showing that. See `bench/mpc5777c/ecc.md`.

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
