# Dory: open questions for the owner, 2026-12-01

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Copied word for word from the outbox files and design docs they live in, so answer in either place. Already answered and left out: B Q1 (TRK reruns, done), G7100 Q1-Q2 (done), pins-find Q1 (the F407 wiring, done).

## Answers (owner, 2026-12-01)

- A Q1: the third option: an address with no `0x` is refused with a hint; other numbers stay decimal. A Q2, Q3: as proposed.
- B Q2, Q3: as proposed.
- C Q1-Q3: as proposed.
- pins find Q2: build the reset search now, as an option.
- W1 Q1: yes, run it.
- docs/141 Q10: keep the current VID/PID; NewAE's VID as planned, later.
- docs/149 Q1-Q7: not answered yet.

## A: command table (outbox/2026-11-30-dory-a-cmdtable.md)

Q1: Should an address with hex digits and no `0x` be refused with a hint, rather than read as decimal when it
happens to be all digits?
- Proposed: keep the rule as decided (decimal without `0x`), no special case.
- Detail: the decided rule makes `40000000` decimal. Anyone (or any agent) with the old habit gets a different
  address with no error when the hex happens to have no letters. `c3f90004` is refused already. A refusal for
  bare 8-digit numbers would catch most of it but is a second rule.
- Example: `dory e200 peek 40000000` reads 0x02625A00 (in flash) instead of SRAM.

Q2: `flash-f4` with an address outside the flash: `refused_by_policy` or `usage`?
- Proposed: `refused_by_policy`, as built (found after reading FLASH_SIZE from the part, so it isn't purely the
  arguments). Reversible.
- Detail: the kind list has no "bad address for this part".
- Example: `dory flash-f4 app.bin 0x20000000 --json` gives `{"ok": false, "error": {"kind": "refused_by_policy", ...}}`.

Q3: Is `transport` errors' kind `wire_error` right for host-side protocol faults (a script refused, the engine
sending the wrong number of records)?
- Proposed: yes for now; a `probe_error` kind if agents need to tell "the probe misbehaved" from "the wire lost
  bits".
- Detail: the fixed list has no kind for the probe itself going wrong, short of `probe_busy` and `timeout`.
- Example: `script refused: [01, 02]` comes back as `wire_error`.

## B: part files (outbox/2026-12-01-dory-b-parts.md)

**Q2 summary:** no SWD on a JTAG chain whose TAPs are all non-Arm? (G7065)
- Proposed: yes: `scan` and `check` skip SWD when every IDCODE on the chain has a manufacturer other than ARM's
  (bits 11:1 not 0x23B), and say so; `--swd-only` still forces it.
- Detail: the e200 guard covers only IDCODEs a part file names (now the MPC's OnCE TAP too). Tonight the OnCE TAP,
  unnamed at the time, got the SWD switch and a DPIDR request: only DR states and Test-Logic-Reset, so no IR or OnCE
  command was loaded, but any other unknown non-Arm part would get the same.
- Example: `dory check` on a chain of one unknown Freescale TAP prints "SWD: not tried: the chain's TAPs aren't
  Arm's".

**Q3 summary:** let `bs length/sample/ir` on the e200 shape skip the reset into debug? (G7066)
- Proposed: yes, connect without the reset for the commands that never touch the core, as `check`'s stage 4 does.
- Detail: today any `bs` command on the MPC resets it, so a core that won't enter debug blocks even a length read.
- Example: `dory bs length --probe 1C3EB85637B5D9F5` on a TRK with a stuck core gives 288.

## C: serve and MCP (outbox/2026-12-01-dory-c-mcp.md)

Q1: Is 17 tools all right, against "about a dozen"?
- Proposed: keep 17. They're the §148.2 table's rows with `read_memory`/`regs`, `watch`/`profile`/`faults`,
  `pins`/`bscan` and `stub_call`/`write_memory`/`run_ram` split (they were pairs and triples in one row), plus
  `lock_status`. At inspect it's 13.
- Detail: each tool's description lists its ops with the command and level. A client loads all of them into its
  context, about 9 KB of JSON at full.
- Example: `run_control {"op": "step", "n": 3}` is `dory step 3` on a Cortex-M and `dory e200 step 3` on an e200.

Q2: The `flash` tool: build flash-f4's plan step now, or wait for flash through part files (docs/147 steps 4-7)?
- Proposed: wait for the part files. The plan's contents (sectors, guarded areas) come from them, and a plan built
  on flash-f4's hard-coded F4 layout would be redone.
- Detail: until then an agent through MCP can't flash; through the CLI it can (`dory flash-f4`).
- Example: `flash {"op": "plan", "file": "app.bin", "addr": "0x08000000"}` -> sectors 0-1 erased, 2 skipped, hash
  `ab12..`; `flash {"op": "commit", "plan": "ab12.."}`.

Q3: Streaming in a session: event lines in serve (`{"id": 4, "event": {...}}` before the answer), MCP progress
notifications, and the tap kept on for the whole session with a host buffer?
- Proposed: yes, in that order, as one piece of work.
- Detail: today a 10 s `watch` is one answer at the end, and UART bytes that come between requests are lost. The
  tap's records already carry the probe's time, so a buffer loses nothing but memory.
- Example: `uart {"op": "read", "since": "session start"}` returning the whole boot log, reset edge included.

## pins find (outbox/2026-12-01-dory-pins-find.md)

Q2: the reset search next, or leave it?
- Proposed: leave it until your target shows whether it's needed.
- Detail: opt-in only, since it pulls each unknown pin low for a few ms.

## W1, the WebUSB page (outbox/2026-12-01-dory-w1-page.md)

Note: the F429 Dory has been at `full` since your press earlier on 2026-12-01, so this one can just be run.

Q1. Raise the F429 Dory to `full` for a real `pads` and `doctor` comparison?
Proposed: yes, next time you're at the bench, then `python web/serve.py --check` (about a minute).
Detail: at `debug` both commands are refused by the probe, so today's 4 of 4 only proves the refusals match. It
needs the button, so it's yours. The other way round, leaving it at `debug`, is fine for everything else.
Example: `C:\dwt\dory-e-firmware\host\target\release\examples\lock.exe D63AAE3CF3F431C4 raise full`, press within
10 s, then the check.

## USB VID/PID (dulse-design docs/141, Q10)

`Q10:` Which USB VID/PID does Dory use?
`Proposed:` The pid.codes test ID 1209:0001 on the bench now, the owner's choice for test USB devices
(2026-10-02), and NewAE's VID 0x2B3E with a PID of its own before any Dory leaves the bench. Not
changed yet: the firmware still says 2E8A:000C with bcdDevice 0x0D01. Asking Raspberry Pi for a PID
under 0x2E8A, which they give to open RP2040 and RP2350 projects, is the other way.
`Detail:` Dory's firmware still says 2E8A:000C, Raspberry Pi's own ID for their Debug Probe. The
interface layout is different (two serial ports, JTAG), so a tool or a Windows driver cache that
trusts the ID to mean "Raspberry Pi Debug Probe" can be wrong about it. The bcdDevice change makes
Windows read the new layout, but the VID/PID still claims to be Raspberry Pi's product. The other
choice is a VID the owner controls. pyocd and OpenOCD find CMSIS-DAP probes by the product string
containing "CMSIS-DAP", not by VID/PID, so changing it breaks nothing on the host side as long as
the string stays. Blocks giving a Dory to anyone, not the bench work.
`Example:` A user with a real Raspberry Pi Debug Probe and a Dory on the same PC sees two devices
with the same VID/PID and different interfaces. A udev rule or Zadig driver choice written for one
then applies to both.


## Dory on FPGAs (dulse-design docs/149, a draft)

`Q1:` Where do the core, the build scripts and the images live? (Blocks step 4.)
`Proposed:` In dory-probe: `fpga/` for the Verilog, generator and scripts; built images compressed into the
binary beside the part files; cell tables in the part files.
`Detail:` A separate repo would keep vendor-tool output out of dory-probe's history, but then a `dory` release
depends on a second repo's release, and a part file and its image can drift apart. Images are binary and will
be rebuilt, so the repo grows; if C14 says they're big, they could be release assets and not committed.
`Example:` Somebody adds the XC7A100T: one part file, one generated top level, one image, in one commit.

`Q2:` Which boards are the first two on the bench? (Blocks steps 2 and 8.)
`Proposed:` An Arty A7-35T (bank 0 at 3.3 V, flash on board, plenty of header pins) and a UP5K board such as
an iCEBreaker. Any A35T or iCE40 board already on the bench is as good, if its JTAG is at 3.3 V.
`Detail:` The first board fixes which package is checked first and whether C1 can be answered without buying
a second. A board with pins on 0.1 inch headers makes the per-entry pull checks easy.
`Example:` On an Arty, patch a pull-down on Pmod JA pin 1 with nothing plugged in: SAMPLE has to read 0.

`Q3:` Vivado first for the 7-series images, with the open flow second?
`Proposed:` Yes.
`Detail:` Vivado is the short road and is needed for UltraScale anyway. The open flow builds in CI with a
small install and may be the only way to an image that covers unbonded sites (C1). Starting with the open
flow risks time spent on its gaps before a single pin has moved.
`Example:` CI on a commit to the core: with Vivado only, the 7-series image is rebuilt by hand on the bench PC.

`Q4:` Is a patch always frame writes after the load, never an edit to a bitstream file? And which mode is the
default where both exist? (Blocks step 6.)
`Proposed:` Frame writes, by read-modify-write. Live by default, `--reload` when the user wants every pin
dropped.
`Detail:` Frame writes mean no CRC work and one code path for both modes. Live is faster and disturbs less;
reload is the one whose behaviour is documented by the vendor. The iCE40 has no choice (host-side patch, reload).
`Example:` `dory fpga pull PIN_A up`: live, one pin changes in milliseconds. With `--reload` the same command
drops all pins for about a second and puts them back.

`Q5:` What does Dory do when the FPGA is already running a design?
`Proposed:` Refuse to load without `--replace-design`, say that a power cycle or `dory fpga restore` brings the
design back, and say when it can't tell where the design came from.
`Detail:` Replacing a running design lets go of every pin it was driving. That's what the user asked for on a
bring-up bench and a surprise anywhere else. Layer 1 and the pulls-into-a-running-design idea of §149.4 are
what's left without the flag.
`Example:` A board whose FPGA holds the DDR regulator's enable high: loading the image turns the rail off.

`Q6:` On the iCE40, is the control port on the config SPI pins, and how should the pull test go with no
pull-downs? (Blocks step 8.)
`Proposed:` Config pins first, and other pins from a board file only if C11 says the config pins can't work
on common boards. Pull test: pull-up image against a no-pull image, with the drive-low-and-release read only
on pins the board file allows.
`Detail:` Without drive-and-release a floating pin and a weakly pulled-down pin can't be told from one that
happens to sit low. With it, the test drives nets, which the docs/144 first pass never does.
`Example:` A UP5K board with an unpopulated header: every pin reads 1 with pull-ups, and garbage without.

`Q7:` Is programming the config flash through the image part of this?
`Proposed:` Yes, after step 5: read and identify first, then program behind the same flags as other flash.
`Detail:` It is the first thing people do with an FPGA board, the pass-through gives it for nearly nothing, and
it gives SPI-over-boundary-scan the real flash it has never had. It also overwrites a product's design, so it
sits on the dangerous list.
`Example:` `dory fpga flash read --out backup.bin` on a board about to be reworked.

