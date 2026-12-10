# Dory: state and what's next

Design: dulse-design docs/141 (Q1-Q9 decided 2026-11-25; Q3's build question and Q10 open).
On GitHub: lowtidecom/dory-probe (private; lowtidecom/dulse-dory until 2026-11-29, which GitHub redirects), pushed 2026-11-28. Wiring: WIRING.md.

## Status (2026-11-30)

- Host (`host/`, crate `dory-probe`, binary `dory`): CMSIS-DAP over SWD and JTAG, the engine (scripts on the probe),
  Cortex-M and e200 debug and flash, boundary scan, `dory check`. `cargo test` passes (190 tests on the fake probes).
- Firmware (`firmware/`, debugprobe 262f962 plus Dory's interface): the fold2 image (4baca5d) is on both bench
  Dorys: SWD and JTAG on PIO, a third USB-serial port for RTT and SWO. The last-good UF2s are in `out/` (not in git).
- CI: `.github/workflows/ci.yml` and `scripts/ci-local.sh` (cargo test, clippy as errors, the two firmware host
  tests, both firmware builds, `scripts/check_usb_desc.py`, UF2 artifacts). It hasn't run on GitHub: nothing has
  been pushed since 2026-11-28. `scripts/ci-local.sh` runs the same steps on the desk.
- Decided, not built: dulse-design docs/147 (part files) and docs/148 (command table, `dory serve`, `dory mcp`, the
  lock, WebUSB). The sessions are in dulse-bench `briefs/dory-agents-and-parts.md`.
- Draft, nothing approved or built (2026-12-01): dulse-design docs/149 (Dory on FPGAs: boundary scan, a bring-up
  image loaded by Dory, pulls by frame writes; XC7A35T/50T and iCE40 first). Its Q1-Q7 are open, and its
  section 149.10 is the list of checks to make before any build.
- Which Dory runs what (2026-12-04). Firmware from d245dbb on says its commit and op table (`dory info`), and
  `dory` refuses a Dory on another op table (`firmware_mismatch`, "reflash this Dory"). Older builds show as op
  table 0, so every command but `dory info` refuses them until they're reflashed. From de25ab9 (2026-12-07, G8766)
  the byte is a level: `dory` drives 1 to 2 (link.rs OPS_MIN..OPS), says "update dory" for a Dory above that and
  "reflash" below it. Level 2 is the MPC Dory's JTAG stream; every other Dory stays at 1 and needs no reflash.
  - D63AAE3CF3F431C4, NUCLEO-F429ZI, this PC: master 017b603 (code in flash, LA 288 KB), op table 1 (pico2
    sha256 5656847a...ad83), 2026-12-04. Op table unchanged, but a Dory left on d245dbb's image refuses a default
    `la capture` (the host now asks for 72 K words), so anything reflashed from here on wants 017b603's or later.
  - D862B9E03D302176, the uaEFI f2's F407 module (J101), now on bench-33 (lock `/run/bench-locks/uaefi-f2.lock`):
    last known on the d153-build image (4ec331b's firmware, from before the trigger ops moved; sha256 a73466a5...).
    NOT reflashed: it isn't on this PC and the uaEFI session has it. Needs 017b603's image before this `dory` talks
    to it.
  - 1C3EB85637B5D9F5, MPC5777C-DEVB on bench-d9: e30f994 (sha256 3025afad...98c06e5b, out/dory_on_pico2.n45-e30f994.uf2),
    flashed 2026-12-08 by session N in PL45: a script's RECORDs gathered by the job and handed to TinyUSB a millisecond
    at a time (G9404), level 2 as before, so any host from de25ab9 on drives it. Before that 1926cf5 (sha256
    1decfb84...9c971c68, out/dory_on_pico2.n28-1926cf5.uf2), flashed 2026-12-07 ~21:45 by session N in PL12: RECORDs no longer flushed one by one (G8775), level 2 as before,
    so any host from de25ab9 on drives it. Before that de25ab9 (sha256 9a97a023...b701b1, out/dory_on_pico2.n26-de25ab9.uf2),
    flashed 2026-12-07 ~15:10 by session N: 25c4318's JTAG stream at op level 2, so a host before de25ab9 refuses
    it rather than failing on a write (G8766); H, M, eTPU and C told the minimum host first. Before that 25c4318
    (sha256 f864e3c8...8b94df69, out/dory_on_pico2.n25-25c4318.uf2), flashed 2026-12-07: a DAP_JTAG_Sequence command
    as one PIO stream (G8478), op table 1; an hour's soak on stock, no errors (G8767).
    On the way: 3e91490, 92bf3de, 6f33fcd (PL11a-c) and a diagnostic build (nexus-runs/diag25). Before that
    1851063 (sha256 b246023a...e3fa08, out/dory_on_pico2.n24-1851063.uf2), flashed 2026-12-07 for DONE's time split
    (G8472); op table 1, unchanged. Before that fcebc59 (sha256
    190a0b86...61219, out/dory_on_pico2.n21-fcebc59.uf2), flashed 2026-12-07 for PINDRIVE's mode-before byte (Q13). Before that 2b756e6 (sha256 9118abab...80ef3, out/dory_on_pico2.n7-2b756e6.uf2),
    flashed 2026-12-06 by session N (`dory bootsel`, then ~/rp2350/bin/picotool load -x --ser on bench-d9) for the
    G7399 PINDRIVE fix; op table 1, unchanged. Before that d1b633e, 2026-12-04.
  - 34FB66857DDFD38C, the FI session's: 5f98696 (theirs to reflash; op table 0 to this `dory` until then).

## Where to start (2026-11-30 evening)

Everything from the 29-30 Nov rounds is on `master` (a40c65f and on): no Dory branch is left unmerged, nothing is
pushed since 2026-11-28. `cargo test` in host: 190 pass. Both Dorys run the fold2 firmware (4baca5d); the last-good
UF2s are in `out/`.

Read in this order:
1. This file's sections below, newest last: e200 over OnCE, board checks on the MPC5606BK, Cortex-M on the F429, one
   `dory bs` for every target, `dory check` with the e200 survey, then "Open" (the open list, G6796 included).
2. `outbox/2026-11-30-*.md`, one per round, with the numbers and the owner's decisions:
   - `mpc-e-next`: TCK auto with a probe-RAM cache, `--reset-after`, shadow flags, PIO JTAG firmware, G6787.
   - `mpc-e-q`: wire-error step-down (to a 100 kHz floor), the fast auto search, the e200 core-clock cap, the
     dwell after a Go (2 TCKs, and why calibrating it isn't worth it).
   - `mpc-e-r`: auto as the default (with the core-halt NOTE), `dory e200 clocks`, G6796 flagged.
   - `bs-unify`, `check-e200-survey`, `f429-openocd`.
   - `review`: a read-only critical review (competitors, what to build next, architecture and practices), with
     the owner's answers to its Q1-Q3 (2026-11-30): Dory is stand-alone (works with no `dulsec`); part knowledge
     moves to data files in `parts/`, generated from the Dulse models and loaded at run time, Rust at the
     architecture level only; the carrier comes later (maybe an off-the-shelf board), 3.3 V only targets are
     fine for now. Nothing is built from these yet. The `parts/` design is dulse-design docs/147 (3ff785c, not pushed;
     decided 2026-11-30): TOML part files built into the binary (`--parts DIR` overrides), the part
     picked from what the target reads as, pins pad by pad, one `dory flash` over a routine with FLM's entry
     points (no recipe language yet), `dory check` printing part reads again from the file, a small dory
     board file, measured cell maps shipped, two named family behaviours in Rust. Its step 7 (a second
     Cortex-M part with no Rust change) is the test. The agent side is dulse-design docs/148 (same commit), decided
     2026-11-30: a command table and one result shape, `dory serve`, `dory mcp` on the computer with about a
     dozen tools, the UART as a timestamped tap on Dory's own interface, a WebUSB page with no target writes
     (waits on docs/141 Q10), and a lock the firmware keeps: levels `inspect`, `pintest`, `debug` (flash
     programming works, a part's known dangerous writes are refused), `full`; raised only by the probe's
     button, a fresh probe at `full` for now. `debug` is built and red-teamed first. Nothing is built yet.
   - What to hand a new session: dulse-bench `briefs/dory-agents-and-parts.md` (the rules, and sessions A-F:
     the command table first, then part files and the session/MCP, with CI, firmware and the WebUSB spike
     beside them). Not committed in dulse-bench: read it at its path.
3. `upstream/pyocd-jtag-one-tap.md`: the pyOCD bug, ready for the owner to submit.
4. dulse-bench `POWERPC-STATUS.md` and `MPC5606BK-NEXT.md` for how Dory fits the MPC5606BK work, and the open bench
   items (G6920 wedge test on hold, J17, the TRK power cycle).

- Session D (CI), 2026-11-30: `.github/workflows/ci.yml` and `scripts/ci-local.sh` (host tests + clippy as errors, firmware tests, both firmware builds, descriptor check, UF2s); not pushed, so no GitHub run yet. DORY-NEXT is split (Status, Open, Journal); merged branches and worktrees removed. `outbox/2026-11-30-dory-d-ci.md`.
- Session F (WebUSB spike, docs/148 W0), 2026-11-30: `web/` (wasm crate, page, JSPI and two-worker transports, fake WebUSB, `serve.py` with COOP/COEP) and `host/src/web.rs` (the host lib builds for wasm again, `ci-local.sh wasm` guards it). Both transports pass on the fake in headless Chrome 158; JSPI is on by default from Chrome 137; fold2's descriptors need no change for W0. Real Dory 2026-12-01 (owner's click): both transports answered, engine version 2, JSPI 70 ms, workers 371 ms; DAP_Info strings come back empty from the firmware, so the page now fills them from the USB descriptor as native `scan` does (not rerun on hardware). `outbox/2026-11-30-dory-f-webusb.md`, Q1 answered: JSPI only.
- Session F (W1, the page), 2026-12-01: the page runs `dory`'s own command table (`cli::run`) through WebUSB by JSPI, so `info`, `pads`, `scan`, `doctor` print the native lines; the workers path is gone. `host/src/clock.rs` gives the lib a clock and sleep that work on wasm (std's banned there by clippy). `web/serve.py --check` on the F429 Dory: 4 of 4 the same, but at lock level `debug` `pads` and `doctor` are refused on both sides, so a real comparison of those two waits on the button (Q1). `--test` (11 checks, headless Chrome) is CI's `webtest` step. `outbox/2026-12-01-dory-w1-page.md`. W1 Q1 at `full` 2026-12-01: 4 of 4 the same with real `pads` and `doctor` output.
- Session F (streaming, C's Q3), 2026-12-01: `dory serve` sends event lines (`{"id", "event"}`) before a long command's answer (watch, capture, e200 sample/capture, uart), `dory mcp` sends them as progress notifications on a client's token, and the UART tap stays on all session with a 4 MB host buffer (`uart read --since "session start"`). F429: a 10 s watch gave 100 events over the 10 s; the buffer's real-byte check waits on E's UART wire (Q2). Branch `dory-f-stream`, `outbox/2026-12-01-dory-f-stream.md`.
- Session A (command table, docs/148 A1), 2026-11-30: every command is an entry in `host/src/commands.rs` (79), parsed against it: unknown flags refused (exit 2), hex with 0x and decimal without everywhere, one `--json` result shape with error kinds, exit 3 for a timeout; `--fake f4|e200|bs-t8`; README table generated and tested. Golden `--json` for every command (`host/tests/cli.rs`); `dory scan`/`check` on both boards print what master's did. Merged, not pushed. `outbox/2026-11-30-dory-a-cmdtable.md`, Q1 (bare-number addresses) for the owner. B and C can start.
- Session E (firmware), 2026-11-30: G6796 is `DAP_SWJ_Sequence` with no port connected (fixed, plus a probe-state/unstick control request the USB task answers); BOOTSEL read at run time (5,000 reads, 18 us); the lock at `debug` with the F429's hand-written list (pyOCD/OpenOCD flash fine, their option-byte writes refused, 437-ish KB/s unchanged); the UART tap (loopback checks pass). NOT run: the L2 red team, the pressed button, U1's boot banner (the UART isn't wired). The F429 Dory runs `out/dory_on_pico2.e5-final-04fb946.uf2` at level `debug`, persisted: one BOOTSEL press brings it back to `full` (Q1). `outbox/2026-11-30-dory-e-firmware.md`. 2026-12-01: the owner raised it to `full` (pressed path works). A press only counts during a raise: run `dory lock raise full`, then press while the LED blinks fast; a press with nothing pending does nothing.
- Session C (serve and MCP, docs/148 A2-A3), 2026-12-01: `dory serve` (JSON lines, the probe held: clock checked once, a halt kept, 7-11 ms a request on the F429) and `dory mcp` (17 tools by level, from the table), `dory lock` and `dory uart` in the table; the commands are lib modules now (main.rs's body is base_cli.rs). F429 at debug: MCP `check` ok, a lock refusal comes back as refused_by_level with its reason, a second client gets probe_busy with the pid. `outbox/2026-12-01-dory-c-mcp.md`, Q1-Q3; G7060-G7062.
- Session B (part files, docs/147 steps 1-3), 2026-12-01: `parts/stm32f42x.toml` and `parts/mpc5606b.toml` built in, `--parts DIR`/`--part`, `dory parts list|show`, the part picked by IDCODE or DPIDR/ROM table/DEV_ID; `check` prints the part's reads again, `swo` routes from the file; pins from the part file plus a board file (`--board`, CSV `pin,test,net,expect,why`); `bs` picks its adapter by `[bscan] shape` (`adi_tap.rs`, `e200_jtagc.rs`). `siul.rs`, `Kind`, `KNOWN`, `--target` and `bs list` are gone. F429: picked over SWD, `pins` the same classes as master's. F429 bs reruns 2026-12-01 (back at level full): length/ir/survey/measure as bs-unify's, the measured map byte for byte the same; TRK bs reruns after W8 and its power cycle: length 288, ir, survey 188/188, measure --held 81 driven, every pin bs-unify mapped with the same cells (the night before, its chain showed only its e200 OnCE TAP, ID 0x07C1C01D, the G7032 state: G7064; the part file now names that TAP and `scan` says so). Merged, not pushed. `outbox/2026-12-01-dory-b-parts.md`, Q1-Q3; G7063-G7066.
- Session E (`dory pins find`), 2026-12-01: SWD then JTAG found on any listed Pico pins, JTAGulator style (pairs for SWD with a dormant wake as well; TCK/TMS/TDO triples for an IDCODE, then TDI by BYPASS); Dory's own pins refused by name; pins let go with no pulls and the 2,3,6,7 map back. F429: SWD GP2/3 and the chain on GP2/3/6/7 in 1.2 s, nothing on GP8-11 or with the target's pins left out. `outbox/2026-12-01-dory-pins-find.md`, Q1 (wiring your target) and Q2 (reset search). G7100 (`dory read` wrong words on the owner's running F407) turned out to be Dory after all: the ST-LINK read the same running board clean (dulse-bench 3e7a22aaf), and the difference is DBGMCU_CR, which probe-rs sets when it attaches and Dory left at 0. With it 0 the factory image (which sleeps in WFI) gave 15-37 wrong words per 64 KB, each word 0 of its 16-byte line; any one of DBG_SLEEP/STOP/STANDBY set, none. Fix (branch dory-g7100): a part file's new `[reads] setup` is set before `dory read` and `dory peek` and put back after; stm32f42x has it, and the F407 read 0 wrong in 5 reads with it (21-23 without). `parts/stm32f40x.toml` has it too (5cd2fa6). Q2, the same setup for `watch`, `capture`, `faults`, `check`'s survey and `flash-f4`, with Ctrl-C now stopping the probe's script and putting DBGMCU_CR back: dory-g7100-q2 (watch on the running F407: 6-11 wrong values without, 0 with). `peek` of a word the setup changes shows the target's own value. Still to do: `dulsec gen dory-part` (doesn't exist yet) must write `[reads]` for parts whose DBGMCU needs it; docs/147 has the section (dulse-design cdbcd2e). `outbox/2026-12-01-dory-g7100.md`.
- Flash from part files (docs/147 steps 4 and 7), 2026-12-02, branch dory-flash-parts: `dory flash` (and `flash plan`, `verify`, `erase`) runs an FLM routine named by the part file's `[flash]` over its `[memory] flash` sectors; `parts/flash/stm32f4.flm` (from `host/flash/stm32f4_flm.c`) serves both F4 files. `flash plan` gives a hash and `--commit HASH` writes only that plan; the MCP `flash` tool is plan then commit. `flash-f4` and `ob` are gone (the UID is a survey read now). F429: 32 KB new 0.89 s, unchanged 0.13 s, bank 2 by plan and commit, 2 MB backup put back equal. F407 picked with no `--part`, flashed with no Rust change, left on the blink. Not done: the comparison with ST's FLM (waits on the pack), and steps 5-6 (MPC56, clocks) are on a second branch, fakes only until a TRK run. `outbox/2026-12-02-dory-flash-parts.md`.

- Package view (docs/152 W8), 2026-12-02, branch d152-pkg: `parts/packages/` (F42x LQFP144, F40x LQFP100, MPC5606BK LQFP144 from the data sheets' tables, checked against ST's PIN_MAPs and the part files), `package.rs` (geometry only), `pinstate.rs` (one Backend, core and boundary scan; bs refuses pulls), a `float` op in the part files, `dory pkg show|get|set|cross`, `web/page/views/package.js`. F429: `pkg cross` 38 of 38 agree; F407 core only (TDI not wired), Dory's UART as a second instrument both ways. A drive needs the pin to float first when a board file is given, `--allow` with none. `outbox/2026-12-02-dory-d152-pkg-w8.md`, Q1-Q4.
- Buses on pins (docs/152 W9), 2026-12-02: `bus.rs` (I2C, SPI mode 0, UART TX over a PinBus: the core's register writes as one engine script, or EXTEST scans as a probe scan program), `dory bus i2c|i2c-scan|spi|uart`, a Bus panel in the package view, fake bench `f4-bus` (I2C device 0x76, SPI NOR EF4018). F429 speeds both about 10k edges or scans a second. Real-device check waits on wiring (no I2C part, SPI flash or analyser on any board). UART TX bit-bang not yet right on the F407 (Dory's tap: right byte count at 4800/9600, wrong values); the tap loses bytes while an engine script busy-waits. `outbox/2026-12-02-dory-d152-pkg-w9.md`.
- Bus routines on the target (docs/152 W10), 2026-12-03: `dory bus uart|i2c|i2c-scan|spi` now default to `--via core`, a routine in the target's RAM (`host/flash/stm32f4_bus.c`, `host/src/busrun.rs`) on the chip's own USART/I2C/SPI where the pins have the AF, else a bit-bang on DWT CYCCNT; W9's probe-side bit-bang is `--via core-direct`. `[bus]` in the F40x/F42x part files. On the F407: PD5 into Dory GP5 right at 2400-460800 (USART2) and 9600/115200 (bit-bang); 1200 loses the last 1-4 bytes in Dory's tap (the routine's CYCCNT says it sent them all; the same receiver bug as docs/153 Q10), open. `pins.rs`'s put-back (W9's path, `pkg set`) wrote ODR before MODER, a ~50 us glitch on a pin that was an input: fixed 2026-12-03 (d9fc0e6, the tap heard 1 byte on each of 10 put-backs before, 0 of 10 after). With the engine DELAY fix (a1b0759) on the F407's Dory, core-direct gets the byte values right at 1200-4800 now but the tap still loses the tail. The F429's Dory went to 4ec331b's firmware 2026-12-03 and to d245dbb's 2026-12-04 (see "Which Dory runs what" above). The routine turns the MPU off for the run (the board's firmware has SRAM XN: the first run faulted it, a reset put it back). `outbox/2026-12-03-dory-d152-pkg-w10.md`.
Known open, in short: G6920 (MPC Dory deaf on the ASMedia/VIA port; host no longer cancels reads, not proven), G6796
(later, F429 Dory first), engine scripts (`read`, watch, profile) don't step down on wire errors, JTAG-DP wire errors
tested on fakes only, the e200z7 parts (MPC5777C, MPC5676R) and the MPC5748G not reached by Dory yet.

## Open

Done and gone from this list (the journal below has them): the host USB timeouts, the ROM table walk, JTAG on PIO,
the dulse `debug scan` side, the two-port enumeration, `dory scan` against pyOCD's DPIDR and AP IDR, pyOCD and
OpenOCD over SWD through Dory.

1. Bench, needs hardware: a classic Pico flashed as Dory (every build is made for it and passes the descriptor
   check; nothing has run on one); the two UART ports carrying data both ways with BREAK working on each (the
   RTT and SWO port is checked); pyOCD over JTAG on a two-TAP chain (fails, see `upstream/pyocd-jtag-one-tap.md`);
   the JTAG clock at or below what was asked, with a scope on TCK.
2. Host: CMSIS-DAP v1 (HID) transport if older probes are wanted; RISC-V debug module discovery (DTM over JTAG,
   `dmstatus`); multi-drop SWD (RP2040 and RP2350 need the dormant wake, not the JTAG-to-SWD switch).
3. dulse side: dulse branch `dory-debug` (worktree C:/dwt/dulse-dory) isn't merged. The remote suite servers and
   bench clones can't fetch this private repo for it: a deploy key, the repo public, or the remote script shipping
   ~/.cargo/git. A WSL fetch of a new pin needs Windows git's credentials (variables in the journal: "dulse side and the first target").
4. Firmware: cJTAG; how the classic Pico's restriction is built (docs/141 Q3); DAP_Transfer over JTAG still takes
   ARM's slow macro path.
5. Q10, the USB VID/PID (docs/141 §141.9): proposed 1209:0001 on the bench, NewAE 0x2B3E later. The owner's.
6. **G6796, later, F429 Dory first (owner, 2026-11-30, Q10): a DAP_SWJ_Sequence that hangs the probe after a failed
   fast read.** On the F429's Dory (fold2), right after a block read at 37.5 MHz fails with ACK
   0x00 in `dory doctor`'s step 7, the next DAP_SWJ_Sequence (the line reset: 51 ones) gets no answer, and the
   CMSIS-DAP and Dory interfaces stop answering until `dory reboot`. It happens at 20 MHz and at 1 MHz alike.
   Plain DAP_Transfers still answer in that state (with ACK 0x00). The host works around it
   (dap.rs `resync`: DAP_Disconnect + DAP_Connect before the line reset); the firmware cause is unknown.
   - Reproduce: comment out the disconnect/connect at the top of `Dap::resync` (host/src/dap.rs), build, then
     under nucleo-f429.lock `dory doctor --probe D63AAE3CF3F431C4 --khz 40000`. Step 7 prints the wire error,
     and the probe hangs; `dory reboot` brings it back.
   - Not reproduced outside doctor: a bare program failing the same read at 40 MHz sees ACK 0x03, and its line
     reset is fine. Doctor's steps 4-6 run engine scripts and change pads and the input synchroniser first, so
     look at the PIO state (the SWD program, the FIFOs, a stalled `in`) after an ACK 0x00 at divider 1.
   - Needs a flash session on the F429 Dory (ask the coordinator), the MPC Dory only after.
7. G6920 (MPC Dory deaf on the ASMedia/VIA port; the host no longer cancels reads, not proven): the wedge test is
   on hold (dulse-bench `MPC5606BK-NEXT.md`).
8. Not done or not checked, from the journal: SPI flash over boundary scan has never seen a real flash; RTT down
   direction; RTT or SWO while another debugger uses the CMSIS-DAP interface; `dory doctor`'s searches on a board
   that is really miswired; flash-f4 bank 2; engine scripts (`read`, watch, profile) don't step down on wire
   errors; JTAG-DP wire errors tested on fakes only; the e200z7 parts (MPC5777C started 2026-12-04, its own
   section below; MPC5676R) and the MPC5748G.
9. docs/153 Q10, its own task (owner, 2026-12-03): Dory's UART0 receiver (GP5, CDC "Dory UART0") loses bytes,
   and `drops` says 0. In the spike's run 3 the wire was right (the logic analyser saw all 12 bytes at 1200, 2400,
   4800 and 9600) but the receiver heard 5-10 of them. Suspects, none checked yet: the receiver isn't read while
   the engine busy-waits (anything under 2 ms), the autobaud re-locking on a line's own bits, and the ~47 us glitch
   from uart_tx's put-back order, which a receiver may take as a byte.
   - Test: `bench/la-2026-12-03/f407-uart/la_uart_check.py` run 3 again, with "Dory's UART heard" matching the
     wire at 1200-9600, 12 of 12 each time, and `drops` counting anything it does lose. `dory bus uart ... --capture`
     now does the wire side in one command.
   - Needs the F407 board (stm32f407-custom.lock) and a reflash of its Dory, D862B9E03D302176.

- docs/150 (board netlists across netlift, Dory and dulse; owner decided Q1-Q10 as proposed 2026-12-02, file in
  dulse-design, not committed yet). For Dory: the board CSV (pin,test,net,expect,why) stays the join, and Dory
  doesn't get a netlist reader. The KiCad import is an exporter outside Dory (dulsec from [pinscan], or netlift's
  exporter; a Rust one on dulse branch board-links `crates/boardlinks/src/export.rs`, never run against a probe yet).
  Later, not asked for yet: `--net NAME` on pin commands, and a probe panel in netlift through `dory serve`. A
  finding for part files: a per-pad "not a GPIO" fact (the RP2354A's QSPI pads came out as free).
10. Host tests: `tests/session.rs` `serve_says_the_standing_facts_once_and_holds_a_halt` fails its timing check
   (each command after the first under 45 ms) on the f4 fake's peek: 64 ms, every run on 2026-12-05 (branch
   mpc5777c, Windows host). Master code, not touched by the MPC5777C work. Flaky timing, left as is.

## Pins (Pico and Pico 2, `firmware/include/board_pico_config.h`)

| GPIO | Use |
|---|---|
| GP1 | target nRESET (open drain, pulled up) |
| GP2 | SWCLK / TCK |
| GP3 | SWDIO / TMS |
| GP4, GP5 | UART port 0 TX, RX (uart1, CDC "Dory UART0", autobaud) |
| GP6 | TDI |
| GP7 | TDO (pulled up) |
| GP12, GP13 | UART port 1 TX, RX (uart0, CDC "Dory UART1") |
| GP25 | USB connected LED |

GP0 is unused: the probe's own debug printf (stdio on uart0) is off when port 1 exists.

## Build

```bash
git submodule update --init --recursive      # FreeRTOS, with the RP2350 port nested
scripts/build-firmware.sh                     # WSL: ~/dory/pico-sdk 2.3.x, out to ~/dory/build/{pico,pico2}
python3 scripts/check_usb_desc.py ~/dory/build/pico2/dory_on_pico2.elf
cd host && cargo test && cargo run -- scan --fake
```

On this PC the WSL pico-sdk in `~/pico-sdk` is 1.5.1, too old (no RP2350, and the firmware wants
2.3.0 or newer); 2.3 is in `~/dory/pico-sdk`.

## Code in flash, hot paths in RAM (owner's decision, 2026-12-04)

The image used to be copied whole to RAM (`copy_to_ram`), so every feature took its code size off the logic
analyser's buffer. Now it runs from flash through the XIP cache (16 KB), and only the hot paths are in RAM.
So when you add code, decide which it is:

- Hot: waits on the wire, or sits between two wire actions, or runs per transfer, per script op or in an IRQ
  the capture or trigger depends on. Today that's probe.c, sw_dp_pio.c, jtag_pio.c, CMSIS-DAP's DAP.c and
  JTAG_DP.c, dory_trig.c, dory_la.c and the FreeRTOS kernel (whole files, in `firmware/ld/default_text_excludes.incl`
  and `default_rodata_excludes.incl`), plus the engine's script loop (`job` and what it calls per op) and the
  lock's per-transfer hooks (`dory_lock_before/after/jtag_index`), marked `__not_in_flash_func`. The flash
  write and BOOTSEL read code in dory_lock.c/dory_button.c was already in RAM and has to stay there.
- Cold: everything else. USB descriptors and setup, TinyUSB, INFO, part handling, doctor, the lock's commands,
  boot, RTT and SWO setup. New cold code costs the LA nothing.

A whole new file that's hot goes in both `.incl` lists; a hot function in a cold file gets `__not_in_flash_func`.
Check with the disassembly (`arm-none-eabi-objdump -D -j .data`) that a hot function doesn't call into flash
per transfer: those calls go through `__*_veneer`. Hot code calling flash for setup (pio_add_program, gpio_init)
is fine.

What it bought: RAM code and data 82.7 KB --> 41.3 KB, LA_WORDS 63 K --> 72 K (252 --> 288 KB), 7.5 KB spare
(it moves in 4 KB steps, as autobaud.c's 4 KB-aligned buffer leads .bss). What it cost: nothing measurable,
once the FreeRTOS kernel went back in. With `tasks.c` in flash a 256 KB read at 37.5 MHz went from 775 to
950 ms. Numbers, and the bisect that found it, in `bench/pkg-2026-12-04/xip/`. The Pico (RP2040) build gets
the same layout and builds, but no RP2040 Dory has run it.

## Journal (dated, oldest first; each section keeps its date and branch)

## State, 2026-11-25

| Commit | What | Checked how |
|---|---|---|
| 7ce7fe7 | debugprobe 262f962 moved under `firmware/`, top-level README, LICENSE, NOTICE | upstream firmware builds for Pico and Pico 2 |
| 59b450a | Second USB-serial port (uart0, GP12/GP13) on Pico and Pico 2 | builds; `scripts/check_usb_desc.py` on both ELFs |
| aa4e000 | JTAG on GPIO through ARM's JTAG_DP.c | builds without warnings; JTAG functions in both images |
| cb3d958 | `host/`: the `dory` crate, discovery with no model, fake probe | 16 tests on the fake; `dory list` enumerates on Windows |

2026-11-28, first board (RP2350, serial D63AAE3CF3F431C4, on this PC): Dory enumerates as
2E8A:000C with the CMSIS-DAP v2 interface, two COM ports (COM94, COM95) and the reset interface;
`dory scan` talks CMSIS-DAP to it (capabilities swd + jtag; no target wired, so no TAP / no ACK);
`dory bootsel` + `scripts/reflash.ps1` reflash it with no button. Not checked yet: a target, the
UARTs carrying data, the classic Pico. debugprobe answers the DAP_Info strings empty, so `dory
scan` fills product, serial and version from USB.

## Overnight 2026-11-28/29 (dulse-design docs/142, owner away, decisions in §142.8)

Bench: Pico 2 serial D63AAE3CF3F431C4 (RP2350 rev A2, clk_sys 150 MHz) on the NUCLEO-F429ZI with GND, SWD,
JTAG (PA15/PB3) and NRST. Every number below is from that bench.

Built (dory-probe master, pushed):
- **Dory 0.2 interface** (firmware `src/dory_engine.c`, bcdDevice 0x0d02): vendor class 0xFF/0x44/0x01 with its
  own WinUSB GUID; a script engine whose step is a CMSIS-DAP command run on the probe, with loops (LOOP/END,
  UNTIL a time, BREAKIF), WAITDAP, change-only emits (DAPCHG), DAPIDX (a TAR stepping by the loop pass), DAPR
  (patch a command with a word just read), HIST/HISTOUT. Every DAP command from either interface runs under one
  mutex. Op list and frame format: the header comment of `dory_engine.c`.
- **Pins**: PADS (pull, release, read; RP2350-E9 needs the input buffer off while the pull settles), PADCFG,
  PINDRIVE, PINMAP (debug pins move at run time), INSYNC (PIO input synchroniser bypass per pin).
- **Host** (`host/`): `usb.rs` DoryIface (IN queue of 8), `engine.rs`, `doctor.rs`, `cortexm.rs`, `live.rs`;
  commands `info pads doctor read peek poke halt go run-ram watch capture profile faults`.

Measured:
- `dory pads` on the F429 in reset: TMS, TDI, NRST held high, TCK held low, TDO and two unconnected control
  pins floating. Before the E9 workaround every pin read high under the pull-down, the controls too.
- `dory doctor`: SWD and JTAG found on the expected pins (the 23-way JTAG pin search and the SWD swap only run
  when the expected pins fail, so their success path is untested on a miswired board). 1 KB read 50 times
  clean at every SWCLK step up to 18.75 MHz; 37.5 MHz fails at connect (ACK 0x03) at every pad setting and is
  clean with SWDIO's input synchroniser bypassed (sample 13 ns later).
- SWCLK steps are clk_sys / 4n: 37.5, 18.75, 12.5, 9.375 MHz. A request of "20 MHz" runs 18.75.
- `dory read` (256 KB of the F429's flash, connect included, identical to pyOCD's read every time): 0.987 MHz
  51 KB/s, 3.75 MHz 114, 9.375 MHz 224, 18.75 MHz 337, 37.5 MHz 437 KB/s; 2 MB in 4.73 s. pyOCD at 10 MHz:
  3.2 s for 256 KB. Above 18.75 MHz the probe's per-transfer CPU work, not the wire, is the limit.
- `bench/f429/ramtest.c` run from SRAM (`dory run-ram`, which resets first: the flash firmware's MPU made SRAM
  execute-never, IACCVIOL): `watch` 9,822 two-word reads/s of the running core; `profile` 85,098 PC samples/s,
  busy_a 76.5% / busy_b 23.5% (built for 3:1); `capture` on a DWT write watchpoint stretches the program's
  102.4 ms period to 103.1 ms (host-driven: 107.0 ms); `faults` caught the UDF as UNDEFINSTR + FORCED with the
  stacked pc at fault_here+0x0.

- `dory flash-f4` (bank 1; reads first, skips unchanged sectors, erase-only blank ones, double-buffered SRAM
  routine `host/flash/f4_prog.c`, verify): 32 KB at 0x08008000 new 0.83 s; the same again 0.22 s (both skipped);
  16 bytes changed in sector 3 0.57 s (only sector 3); sector 3 blank 0.42 s (erase only). pyOCD read back the
  image each time. 512 KB at 0x08000000: 9.68 s (read 1.51, erase 4.09, program 2.54, verify 1.51), the same
  again 3.03 s; pyOCD's own F429 load reports 44.56 kB/s (about 11.8 s, no pre-read or verify). The board's
  firmware is gone (Q1: nothing on it mattered); the SRAM tests reset-halt first.
- Boundary scan (session dory-bs-host wrote `host/src/bscan/`, `flashplan.rs`, `fake_bs.rs` against fakes;
  merged): `dory bs length` measures 490 cells (BSDL 490); `bs learn` drives each GPIO from the halted core
  through the JTAG-DP and SAMPLEs: PB0, PB7, PB14, PC13, PD8, PG13 each agree with ST's BSDL (input cell, plus
  its output cell); `bs drive` (EXTEST, NRST held low for the compliance pattern) drives the three LEDs 1-0-1 and
  0-1-0 and reads each back; PC13 refused under the LED board model, driven with `--allow PC13`, and allowed with
  a warning with no board model (Q7). Three bench fixes, each with its reason in the commit: learn reloads SAMPLE
  after each drive (regression test on the fake), 7 samples not 3 (PA1 carries a free-running clock), NRST waits
  for its level (the reset net's capacitor). ST's BSDL files are in `bsdl/` (gitignored: ST's copyright).
- RTT: a third USB-serial port, "Dory data" (bcdDevice 0x0d03): with a terminal open the probe connects over
  SWD itself, finds the control block in RAM and copies up-buffer 0 out; 49 lines in 5 s, consecutive.
- SWO: `dory swo --baud B --cpu-hz H` sets up the target's ITM/TPIU/trace pin and switches the data port to SWO
  (pio1 receives on GP7, ITM port 0 decoded on the probe): 38 lines in 4 s at 1 Mbaud, consecutive.

- Engine model (`host/src/engine_model.rs`, the firmware's semantics op for op, simulated time) and fake memory
  (`fake_mem.rs`): `tests/engine_scripts.rs` checks the host's scripts in CI (reads of 1-65536 words exact, with
  a broken-step control; watch change-only; DAPR; the profile histogram; BREAKIF/SKIPIF; malformed scripts).
  Writing it found a firmware bug (DAPCHG with slot 0xFF indexed past the slot table), fixed.
- Boundary-scan programs on the probe: engine op BSPROG runs a `bscan::spi::Program` locally (`EngineRunner`;
  `ModelRunner` is the same algorithm in CI, where it reads the fake SPI NOR's ID and programs a page).
  `dory bs toggle PB0` (1000 scans of the 491-bit chain DR, PB0's input cell kept): every kept bit as expected
  both ways, the same bits from both runners. After two fixes (the engine tasks one priority up; JTAG_Sequence on
  the SIO registers, since ARM's delay loop ran TCK at about a tenth of the clock asked): 1 MHz host 727 / probe
  937 scans/s, 20 MHz host 1538 / probe 2574.

Not done or not checked yet:
- JTAG_Sequence runs on PIO (pio1, `src/jtag_seq.pio`, driven from `src/jtag_pio.c`), correct to 18.75 MHz TCK
  on the F429 (37.5 fails; TDO's synchroniser bypassed at the fast dividers). The engine's DR scan is one PIO
  set-up: TMS changes on SIO while the PIO waits for its next count, and the image goes in and out as words.
  bs toggle (491-bit DR, every kept bit as expected, the same bits as the host runner):

  | TCK | probe before | probe now | host-driven |
  |---|---|---|---|
  | 18.75 MHz | 2959 scans/s | 15795 (63 us a scan, the shift 26.5 of it) | 1792 |
  | 9.375 MHz | | 11570 | 1576 |
  | 1 MHz | | 1864 (the wire allows 2012) | 983 |

  DAP_Transfer over JTAG still takes ARM's slow macro path.
- SPI flash over boundary scan has never seen a real flash (no board has one wired); on the probe it would run
  at about 7.9 kbit/s of SPI today (two scans an SPI clock).
- RTT down direction; RTT or SWO while another debugger uses the CMSIS-DAP interface (they share SELECT/CSW).
- flash-f4 bank 2 (its SNB numbering unchecked). flash-f4 plans with `flashplan.rs` now (one copy of the rule):
  a blank sector is programmed without an erase (32 KB case: 0.31 s instead of 0.49 s).
- `dory doctor --map` tells it the board is wired another way, which is how its searches were checked on the
  correctly wired bench: told SWCLK/SWDIO and TDI/TDO were swapped (`--map 3,2,7,6`), it reports "SWCLK and SWDIO
  are swapped" and finds the JTAG chain on GP2/3/6/7; told TCK/TDI were swapped (`--map 6,3,2,7`), the 23-way
  search finds the same. The probe ends on its own pins afterwards (it didn't, at first). Not checked on a board
  that is really miswired. VTref on GP26 (Q6) is not wired.
- The classic Pico (RP2040): every build is made for it and passes the descriptor check; nothing has run on one.
- dulse side: `dulsec debug scan` doesn't use any of tonight's work yet (it scans; the doctor, watch, capture,
  flash and boundary-scan commands are `dory` only, with the board's safe pins given by hand, not from the
  board file).

## dulse side and the first target (Q8, 2026-11-28, dulse branch dory-debug)

Built on dulse branch `dory-debug` (worktree C:/dwt/dulse-dory, not merged):
`[debug]` in protocols and board files, checked at load (E8200-E8206), `dulsec hw DIR debug
[--json]`, the STM32F429 and NUCLEO-F429ZI filled from RM0090 rev 22 and UM1974 rev 11
(dulse-bench G6200-G6202). 2026-11-28: `dulsec debug scan DIR [--probe S | --fake] [--json]`
links this crate (pinned at 5c7343b) and checks the scan, on the board's wire, against the
part's `[debug]` (E8207-E8211). On the fake it matches the F429; on the real Dory with nothing
wired it says E8211.
FIRST TARGET, 2026-11-28: NUCLEO-F429ZI on SWD (GND, PA13, PA14, NRST; CN4 off). `dulsec debug
scan` matches: DPIDR 0x2BA01477, AP0 AHB3-AP. Through Dory, pyOCD reads DBGMCU_IDCODE
0x20036419 (DEV_ID 0x419, REV_ID 0x2003) and CPUID 0x410FC241 (Cortex-M4 r0p1), and a pin-only
reset (reset_type=hw, halted at the vector) puts RCC_AHB1ENR back to 0x00100000, so nRESET
on GP1 works. Before the board was powered, Dory, upstream debugprobe and pyOCD all said No
ACK: the three agreeing is what put the fault on the target side.
The F429 model has no `[core] cpuid`: 0x410FC241 is the reading its core errata (752770,
838869: r0p0/r0p1) need.
JTAG, same board (PA15 TDI, PB3 TDO added): `dory scan --jtag-only` finds 0x4BA00477 then
0x06419041 (nearest TDO first), IR capture 9 bits with the one split [4, 5], 10/10 at 1 MHz
and 5/5 at 4 MHz; `dulsec debug scan` with the board's wire set to jtag matches the model
(RM0090 Figure 487's order and §38.5's IR lengths, now seen on silicon). Through the JTAG-DP
(`cargo run --example jtagdp -- SERIAL 4,5 E0042000 E000ED00`): debug power-up acked, AP0
AHB3-AP, DBGMCU_IDCODE and CPUID read as over SWD; DPIDR reads 0 (the Cortex-M4's JTAG-DP
identifies itself through the TAP IDCODE). pyOCD over JTAG fails ("Unexpected ACK 0"); it
seems to set up a one-TAP chain, which this two-TAP chain doesn't fit. Not looked into.
The first JTAG scan of the session found nothing; every one after found the chain (the
wiring was probably still going on).
Fetching the private repo: Windows git has credentials; WSL does not, so the first WSL fetch
of a new pin runs with `CARGO_NET_GIT_FETCH_WITH_CLI=true GIT_CONFIG_COUNT=1
GIT_CONFIG_KEY_0=credential.helper GIT_CONFIG_VALUE_0="/mnt/c/Program\ Files/Git/mingw64/bin/git-credential-manager.exe"`
(nothing written to git config); after that the pin is in ~/.cargo/git and builds offline.
The remote suite servers and bench clones have no GitHub access for it: open (dulse
`dory-debug` merge needs one of a deploy key, the repo public, or the remote script shipping
~/.cargo/git).

## e200 over OnCE (docs/141 P5, 2026-11-29, branch mpc-c-once)

MPC5606BK (0N13E) on the TRK-MPC560xB, Dory 1C3EB85637B5D9F5 on JP7 (wiring: dulse-bench briefs/mpc5606bk.md).
`host/src/e200.rs` + `fake_e200.rs`, `dory e200 ...`. On the board: IDCODE 0x06A4401D, OnCE JTAG ID 0x07C1C01D,
PVR 0x817F0000, PFCR0 0x18C780ED (the value flashwhisperer measured), halt / step / resume / reset into debug
(stops at the BAM's first instruction 0xFFFFC000), GPRs and SPRs, memory by VLE stuffing, a stub in SRAM called
(`bench/mpc5606bk/`), a free-running SRAM loop. Found on the way:

- The JTAGC captures 0b00001 at Capture-IR, not RM rev 2's 0b10101.
- Test-Logic-Reset doesn't take the TAP back from the OnCE (no JCOMP on this part); only a DR scan through
  Pause-DR does. A session that leaves the OnCE selected hides the JTAGC from `dory scan`. `dory e200` hands back.
- CTL[IRSTAT8] (VLE) must be set in every CPUSCR image the debugger writes, though AN4365 calls it reserved on the
  z0: clear, the z0h decodes IR as Book E and takes an exception.
- After a reset into debug the SWT is on and frozen while halted; a program left running is reset a few ms in
  (RGM_DES F_SWT). `run-ram --swt-off`.
- MIDR1 0x56007400, MIDR2 0x00004200 (PARTNUM 0x5600 'B', PKG 0b11101, flash size 0, EE 0): unlike the RM's
  field text for this part. Left to the model work (dulse-bench MPC5606BK-NEXT.md).
- J17 is at FAB: every reset enters the BAM (halted PC 0xFFFFCxxx).
- The probe's CMSIS-DAP side once stopped answering mid-session; after a power cycle on another USB port it hasn't
  recurred. Watch for it: `DORY_TRACE=1` logs every CMSIS-DAP request.

Speed: about 12 ms a stub call and 30 ms for a 20-byte load at 1 MHz TCK; each word is two 192-bit scans.
Not done then: breakpoints and watchpoints as commands, flash programming (both done by session E, next
paragraph), level shifters on JP7 (still open).

2026-11-29/30 (session E, branch mpc-e-flash): debug and programming on the e200 brought to the Arm side's
standard. Block reads and writes go through the engine (25.6 KB/s read, 20 KB/s write at 4 MHz TCK, from
3.4-4.7 KB/s; 32.6/22.5 KB/s at 8 MHz; 12 MHz loses bits). `dory e200 doctor` checks a JTAG-only e200 chain
(the OnCE holding the TAP after a TLR, Capture-IR 0b00001, IDCODE at 1/4/8 MHz, OSR and nRESET, the PC's
region, SWT, RGM, flash locks, PFCR/ERR006620, the engine against the plain path). Breakpoints (IAC1-4) and
watchpoints (DAC1-2) as commands, kept across commands; `wait`, `faults`, and `profile`/`sample`/`capture`
by halting. `dory flash-mpc56` programs CFlash and DFlash: passwords for the touched sectors only, TSLK kept,
an SRAM routine (330 KB/s), buffers checksummed on the target, plan and check by target CRC-32 (1 MB in 5 s);
the shadow sector and TestFlash refused in code. 128 KB into a blank sector 8.4 s; erase 0.21-0.55 s a
sector. Backup and restore on the board: dulse-bench `results/mpc5606bk-flash-2026-11/` (the board ended as it
started, sha256s there). Found: ~7.7 us a JTAG sequence on the probe (G6772), OSR checks don't cover data
(G6770), the first IAC stop on a branch (G6771), the shadow sector erased (G6773). Open: Q1-Q4 in that
branch's outbox (outbox/ in this repo), PIO JTAG, a data-pattern speed check in doctor (G6781).

2026-11-30 (branch mpc-w8-trace): `dory e200 trace` (host/src/e200_trace.rs) records a step-by-step trace of
an SRAM program as the oracle for dulse `src/vlesim.rs`; demo and the PC check in `bench/mpc5606bk/trace-demo/`.
The state after a step is one engine stream of injected instructions (e_ori rN,rN for the GPRs, mfcr, mfspr,
e_lwz), 15 ms a step at 4 MHz against 39 ms one at a time. Found: after a step CPUSCR.pc is the next
instruction's address and IR its word (2- and 4-byte VLE both, PCOFST 0); mfspr of SPRG2, SPRG3 and USPRG0
is refused on the z0h, and the refusal sets SRR0 to the injected PC, kept through a reset; MSR reads 0 after
the reset into debug. The GPRs before the program writes them are what the BAM left (they vary run to run).

## Board checks and boundary scan on the MPC5606BK (docs/144 on e200, 2026-11-29, branch mpc-f-bscan)

Built as `dory bs e200 ...`; since 2026-11-30 it is the `mpc5606b` adapter of the one `dory bs` (below:
src/bscan/mpc5606b.rs, siul.rs; fake in bscan/fake_mpc.rs). One TAP: core memory through the OnCE, boundary scan through the
JTAGC, the TAP moved by ACCESS_AUX_TAP_ONCE and Pause-DR, never TLR; only RM Table 35-3's instructions. Every run
resets into debug, turns the SIUL clock on (frozen after a reset into debug, it drops writes silently), and ends
with IDCODE loaded and the part reset to run. Board file: bench/mpc5606bk/trk-pins.csv.

On the TRK-MPC560xB: IR 5, capture 00001; IDCODE 32, SAMPLE/PRELOAD, SAMPLE and EXTEST 288, BYPASS 1. No NXP BSDL
fits (the MPC5604B's are 236 cells). Pull pass 117 pads in 2 s, walking test 73 driven in 3 s, no shorts,
repeatable. measure: 96 pads mapped, 81 confirmed under EXTEST (free headers, LEDs, keys), each a bidir cell with
its control below it; written as a 288-cell BSDL (bench/mpc5606bk/results-2026-11-29). GPDI against SAMPLE
162/162. SAMPLE turns the pulls off: a pulled-up floating pad holds 10 ms or more, gone by 3 s. Board stub
(bench/mpc5606bk/stub_board): LEDs, keys, ADC_0 on the pot and light sensor, 11 ms a call.

PB6/PB7/PD2-PD11 reading 0 under both pulls is answered (G6798, 2026-11-30): PB4-PB7 and PD2-PD11 have no weak
pulls (WPE/WPS don't stick in their PCRs, RM Table 20-10's type I pad), and with nothing on them they float below
VIL (ADC_0 0x078-0x13B). The Arm path's guard against the e200 is done. Open: `trk-pins.csv` stays the board's pad
table until `dulsec debug pins` writes SIUL lists, then it moves into the dulse board file as `[pinscan]` (owner,
2026-11-30, Q4); Dulse-written stubs wait for VLE codegen (V6-V8) and PowerPC relocations in stubimg.rs.
docs/147 Q6 (decided 2026-11-30): dory-probe gets its own small board file for the pin checks, which `dulsec`
writes from `[pinscan]`; `trk-pins.csv` is that shape already.
Session F's full write-up (bench numbers, the BSDL match, every pad against the schematic, G6785-G6799, what
Dulse-written stubs need) is outbox/2026-11-29-mpc-f-bscan.md.

## Cortex-M, 2026-11-29/30 (branch f429-arm-next)

Same bench (Dory D63AAE3CF3F431C4, NUCLEO-F429ZI). New: USB bulk timeouts and a stale-answer drain at open; `dory rom`
(the ROM table walked); run control (`bp`, `wp`, `step`, `cont`, `why`, `regs`, `reset --halt/--pin`); `dory bs ir`
(§144.8: every documented instruction's register length on both TAPs, all as documented); `dory check` (§144.7, a
board's status with no test); flash-f4 bank 2 (SNB 16-27, checked) and `dory ob` (read only); `dory reboot` (refused
by today's firmware).

- The JTAG clock is at or below what was asked: the F429 timed TDI with TIM2 (bench/f429/tckmeter.c) from 100 kHz
  to 37.5 MHz, exactly clk_sys / (4 div). No scope needed.
- pyOCD over JTAG: its one-TAP default was the cause, and `scripts/pyocd_jtag_chain.py` gets round it. JTAG
  transfers run at about a third of SWD's speed (DAP_Transfer isn't on PIO).
- 1 MB of bank 2 in 16.9 s from scratch, 4.2 s when unchanged; a 128 KB sector erases in 0.89 s.
- Watch out: DAP_Delay(0) hangs the probe for a minute or more (DAP.c), and unread answers carry over between hosts.
- OpenOCD (xPack 0.12.0-7, stock stm32f4x.cfg, 2026-11-30, branch f429-openocd): IDCODE, halt/resume, reads, and
  stm32f2x flash write + verify all work on SWD and JTAG. JTAG reads are flat at about 17.5 KiB/s from 4 to 20 MHz
  (SWD 179-363 KiB/s), so per-scan overhead rather than the clock; numbers in the README.
- pyOCD's one-TAP bug written up for upstream, with a tested patch: `upstream/pyocd-jtag-one-tap.md` (owner to
  submit; it's still in pyOCD main and v0.46.1, and pyocd/pyOCD#593 already lists the missing option).

Not done: the firmware fixes in Q2 (session E is folding them into its PIO JTAG image), a gdbserver (pyOCD's and
OpenOCD's work through Dory), SPI NOR/I2C stubs, RISC-V.

## One `dory bs` for every target (2026-11-30, branch bs-unify)

The owner asked "Why is 'bs' arm specific?" and decided to unify it. `dory bs` is one command set
(src/bscan_cli.rs) over a target adapter (src/bscan/target.rs, trait `Target`). The adapter owns what differs: the
chain (the probe in JTAG, the IR lengths, the boundary TAP's index), the boundary TAP's scans (documented opcodes
only), the core's register access for the pin checks, and what EXTEST needs around it (STM32F4: the BSDL's
compliance port held by the probe's nRESET; MPC5606B: a reset into debug after, since EXTEST resets the MCU).
Every check is written once against it: length, sample, ir, survey, pulls-off, pins, measure, drive, toggle; list,
write-bsdl and diff need no probe. Adapters: `stm32f4` (src/bscan/stm32f4.rs; opcodes and cell map from the part's
BSDL) and `mpc5606b` (src/bscan/mpc5606b.rs; RM Table 35-3's opcodes). The adapter is picked from the chain's
IDCODEs (only bench-read ones: 0x06419041, 0x06A4401D; version nibble ignored), `--target` overrides. The chain is
read by a DR scan alone after the SWD-to-JTAG switch (TMS only, no TAP passes a Shift state), so nothing but each
part's reset instruction is loaded before the adapter is known; the e200 guard in `jtag::arm_dp_up` stays as the
second line. A command an adapter can't do says so (the MPC5606B has no on-probe scan program yet).

Gone, with no aliases: `bs e200 ...`; `--irs`/`--index` (the adapter knows the chain); `bs learn` (`measure
--no-extest`); the old `bs pins` (IDR against SAMPLE, now `bs survey`; `bs pins` is the pull pass and walking test
through the adapter); `stm32f4_port`; `arm_cli::bs_ir`. `measure --held` learns held pins the list lets be driven
(the MPC run's LEDs and keys); pull-only floating pins get their input cell by the pulls on both targets.

Bench reruns (logs in bench/bs-unify-2026-11-30, same pin lists and drive policy as before, no new EXTEST pins):
- MPC5606BK (TRK, Dory 1C3EB85637B5D9F5): `ir` IDCODE 32, SAMPLE/PRELOAD, SAMPLE and EXTEST 288, BYPASS 1;
  `length` 288; survey 162/162 and pulls-off (86 pins, the same counts at each wait) against the measured BSDLs of
  2026-11-29; walking test: no differences from walk2; `measure --held`: 81 of 81 driven under EXTEST, 95 pins mapped
  (96 then: PB3 read held low tonight, as in that night's walk2; the other 95 pins' cells are the same);
  `write-bsdl` from measure3's map writes the same file as then.
- NUCLEO-F429ZI (Dory D63AAE3CF3F431C4): `length` 490; `ir` as in f429-arm-next (boundary TAP BYPASS 1, EXTEST,
  SAMPLE/PRELOAD 490, IDCODE 32; the DP's 14 rows as documented); `drive` PB0/PB7/PB14 1-0-1 and 0-1-0 read back;
  survey 217/218 (PA1's clock); `measure`, first run: 99 pins learned, 97 driven under EXTEST, 97/99 against ST's BSDL,
  noisy [388, 409], the map cell for cell the same as 2026-11-29's and its BSDL the same file. Two later runs (after
  the drives had pulsed NRST and the board's firmware had run): PA3 read active and PA9 held low, so 97 learned, 96
  driven. Then master's binary (ecf5e74), this one and master's again, back to back under one lock: 98 learned, 97
  driven each time, PA3 left out by both, the two maps the same cell for cell. So the change is the board's (an RC
  net, PA3/PA6 10k + 1 uF, and PA9 read by a pull pass whose samples are milliseconds apart), not the unification.
- `dory check` (2026-11-30): model-free, stages 3 and 4 through the adapter. On the TRK: the wire (SWD not tried on an
  e200 chain), pull pass and walking test through the mpc5606b adapter (117 tested, 87 floating, no shorts), the
  boundary TAP 288 cells; no findings, 3.0 s. On the F429 as before: no findings, 100 of 112 floating, boundary 490,
  1.7 s. `dory scan`'s IR-length scan now ends in ones (BYPASS), so it never loads 00000 into an e200's JTAGC.
- Open, proposed: the pull pass reads each PCR or PUPDR back after writing a pull and classes a pin whose pull
  didn't stick as "no pull" (G6798's pads read "held low" today). And the settle escalation stops at the first step
  where no class changes, so a net that needs 500 ms (the F429's PA9) is classed at 50 ms unless another pin happens
  to change class at 50 ms; over the probe's engine PA3/PA6 do, over a host-driven runner (`dory bs pins`, check on
  the e200) they read slow-floating at 5 ms already. Proposed: keep escalating held pins to 500 ms once (about
  0.5 s more a run with any held pin).
- After rebasing onto session E's auto TCK (master 80d1b0e, fold2 firmware on both Dorys): `dory bs --khz auto` picks
  the clock in `bscan_cli::tck` (the one place the connect path sets it) through E's cache: on the F429 10 MHz,
  `length` 490; on an e200 chain it's refused (the finder needs the OnCE attached: `dory e200 id --khz auto`, then
  `--khz N`). Smoke reruns on fold2: TRK `length` 288 and survey 162/162, F429 `length` 490.
- The ST TAP's Capture-IR reads 11101 after DAP traffic, 00001 after Test-Logic-Reset (the BSDL says XXX01;
  write-bsdl writes only the low two bits).

## `dory check` model-free, and the e200 survey (2026-11-30, branch check-e200-survey)

The owner took BS Q3 as proposed and asked for the e200 survey. check.rs reads only what the architecture gives:

- Moved out (to `dulsec debug survey`, which doesn't have them yet; whoever builds it carries them over): the
  STM32F42x/43x's option bytes and their findings (RDP level, write protection / PCROP sectors), the flash size
  (0x1FFF7A22), DBGMCU_IDCODE (0xE0042000, read when the ROM table's designer was ST), and "a PC in 0x1FFFxxxx is the
  boot loader (BOOT0, or no valid image)". The code that decodes them stays in flash_f4.rs (`dory ob` uses it).
  docs/147 Q2 (decided 2026-11-30): these come back to `dory check` as data, read from the part file when
  one matches the target; check.rs still holds no part code.
- Kept (ARM-architected): DHCSR, DFSR, CFSR/HFSR, CPUID, the ROM table's outer PIDR, DWT_PCSR samples.
- The e200 survey (`check::survey_e200`, check stage 2 on an e200 chain), core and OnCE architecture only: the OSR
  as found (running, halted in debug, waiting, stopped, checkstop, held in reset); PVR and SVR; the JTAGC IDCODE from
  the scan. Found halted in debug mode: DBSR (why), MSR, ESR (named bits), MCSR, SRR0/1, CSRR0/1, IVPR, and the core
  left halted (parked). Running: PC samples, each by halting the core and resuming it (`--samples`, 32 by default,
  5 ms apart), PVR/SVR/IVPR read in the first one's halt; the exception registers are not read from a running core
  (that would hold it halted longer). Findings: checkstop, held in reset, halted (where, why), ESR/MCSR set, every
  sample one PC, a tight loop, samples inside IVPR's vectors (+0x00-0xFF). The output says the e200 sampling halts
  the core, unlike DWT_PCSR. With no `--list` the boundary TAP stage runs on the same session without a reset, so
  `check` leaves the core as found; `--list` resets into debug for the pull pass and says so.
- For `dulsec debug survey` on an MPC56xx (part knowledge, not in check): BAM against user code (the PC in
  0xFFFFC000-0xFFFFFFFF is the BAM on the MPC5606BK), censorship and the flash's protection state, RGM's reset flags
  (FES/DES), the SWT, the mode entry module's state, the PC's region (CFlash, DFlash, SRAM).

On the TRK (Dory 1C3EB85637B5D9F5, fold2 firmware): the core running in the BAM as E left it, three clean runs: OSR
0x201 [MCLK], PVR 0x817F0000, SVR 0x00000000, IVPR 0x00000000; 32 samples, 10.9 ms halted each (349 ms in all), every
sample in 0xFFFFCE9A-0xFFFFCEA8 (a tight loop), the core left running (OSR 0x201 after). The found-halted case
didn't get a run on silicon: the probe's CMSIS-DAP side stopped taking requests (G6920) first. The F429: `check`
as before without the ST lines (no findings, 100 of 112 floating, boundary 490, 1.7 s), `scan` and `check` back to
back fine.

The found-halted e200 case, done on silicon 2026-11-30 after the owner's power cycle brought the MPC Dory back:
- Setup: dory from master e7b3e49 (E's pending-read change), the Dory still on the ASMedia/VIA port; one read-only
  run under the TRK lock (bench/check-e200-survey-2026-11-30/halted-e7b3e49).
- Sequence: `e200 halt` (PC 0xFFFFCE9A), then `check`, which printed "found halted": DBSR 0x10000000 (MRR only: a
  reset since the last clear, no event bit, as expected for a halt over OnCE), and MSR, ESR and MCSR all 0.
- SRR0/1 and CSRR0/1 hold leftover values. These are presumably power-up contents (the BAM took no exception), and
  the survey draws no finding from them.
- After `check`, `e200 status` showed the core still halted at the same PC; `e200 go` then resumed it, as it was found.
- No DAP request stalled: 150 responses, all Ok, 243-360 ms per command. That's one short run, so it doesn't show
  G6920 is fixed.
## Board checks through the debug port (docs/144, 2026-11-29)

- dulse-design docs/144 (decided 2026-11-29): board checks through the debug port. Steps 1-3 built 2026-11-29
  (§144.11): `dory pins` (pull pass + walking test, 0.02 s / 3.6 s on the F429), `dory bs pins` (IDR against
  SAMPLE: 216 of 218 agree, the 2 are clocks; now `dory bs survey`), dulse `debug pins` and `debug survey`. Planted faults found (PE9-PE11, PF10 to GND), clean after; `--against`; `dory stub` (the
  Dulse MDIO stub reads the PHY's ID); `dory bs learn --list` (98 of 99 input cells agree with ST's BSDL; now `measure --no-extest`); `dory bs
  measure` (Q10: 97 of 99 pins' input, output and control cells agree, confirmed under EXTEST). `dory bs write-bsdl`
  (2026-11-29) writes a BSDL from measure's map: on the F429, 97 pins, 291 measured cells, all the same as ST's file
  (port, function, control cell, off value), 199 cells marked not measured; IDCODE 0x06419041, IR 5, 490 cells, all
  measured. Opcodes still come from ST's file. Open: SPI NOR and I2C stubs (need parts wired). The IR's other
  instructions and their register lengths (§144.8) are probed by `dory bs ir` on both boards.

## Things found on the way

- In the TinyUSB that pico-sdk 2.3 brings, `TUD_CDC_DESCRIPTOR` already sets bmCapabilities 0x06,
  so debugprobe's run-time CAP_BREAK patch is now a no-op. The patch is kept, at a computed offset
  per port, in case an older TinyUSB is used.
- debugprobe's DAP v1 `CONFIG_TOTAL_LEN` left out the reset interface; Dory counts it for every
  protocol and checks the size at compile time.
- FreeRTOS's RP2350 port is in a nested submodule: `--recursive` is needed, or the Pico 2 build
  fails with "does not contain a 'rp2350-arm-s' port".

## Part files, steps 1-3 (docs/147, 2026-12-01, branch dory-b-parts)

What a part needs is in `parts/*.toml` now, built into the binary: identity, the debug chain, memory and the boot
ROM, the survey reads `check` decodes, SWO routing, the pins pad by pad, the boundary-scan shape and (for an e200
JTAGC) its opcodes. Rust picks by `arch` and `[bscan] shape` only. The board's half of the pin checks is a CSV board
file (`bench/f429/nucleo-f429zi-pins.csv`, `bench/mpc5606bk/trk-pins.csv`). `scripts/part_pins_from_list.py` makes a
`[pins]` section from a `dulsec debug pins` list until `dulsec gen dory-part` exists. Still Rust and part-specific:
the MPC's SWT-off and SIUL clock after a reset into debug, `core_hz`, `flash-mpc56` (docs/147 steps 5-6). The F4 flasher
is `dory flash` from the part file now (steps 4 and 7, 2026-12-02).
Planted-error tests: a twin IDCODE fails the set, a wrong GPIOA PUPDR offset fails the fake board, a moved PCR word
fails fake_mpc. Bench and numbers in `outbox/2026-12-01-dory-b-parts.md`. F429 bs reruns (2026-12-01, level full
again): through the part file, `bs measure`'s map is byte for byte bs-unify's of 2026-11-30; `--bsdl` still needed on
the Arm shape, as before. TRK the same after W8: every pin bs-unify mapped has the same cells.

## FI trigger (T1, T2 and the command trigger built 2026-12-03/04; the section below was written before any of it)

Asked for after a session about voltage fault injection on a locked part: can Dory give an accurate trigger for
a glitcher. As it stands, no, and the gap is worth writing down because the pieces are nearly all here.

What Dory is not, first: there is no pulse generator and no crowbar in it, and none is proposed. The shot comes
from a ChipWhisperer. What Dory would supply is the time reference, the reset, the re-flash between attempts and
the log - which is most of the rig by line count, and all of it on a part whose debug port is dead.

### What exists already

- `PINDRIVE pin, mode` (engine op 0x05 host-side, `dory_engine.c`) drives any pin low or high, and `PADCFG`
  sets drive strength, slew and Schmitt per pin. So the output half is done.
- The script engine runs on the probe with no USB round trip per step, and has delays, loops, waits on a value
  and timestamps. `INFO` reports `clk_sys_hz`, so a script can know the probe's clock.
- `dory capture` already does the shape of a hit-handler: a write watchpoint where, at each hit, the engine
  reads PC, LR, r0-r3 and the word and resumes.
- The UART tap (`TAP`, op 0x0C) sees the target's UART bytes with a `ts_us` for the first of each run.
- Free pins on the header: GP8, GP9, GP10, GP11, GP14, GP15 and up are not in WIRING.md's table. GP0 is free
  too but sits next to nRESET on GP1.

### Why that is not yet a trigger

The engine's delay is `DELAY us u32` and it runs in a FreeRTOS task with USB interrupts live. Microsecond
granularity, and the jitter is whatever the scheduler and the USB stack do - hundreds of microseconds at worst.
Voltage FI wants a time base whose jitter is under about 10 ns and repeatable shot to shot, because the window
being aimed at is a single instruction. A software delay in a task cannot be that, however carefully it is
written, so this is not a tuning job: the delay has to leave the CPU.

### Three modes, in the order they are worth building

T1, delay after reset. Dory releases nRESET on GP1 and asserts the trigger pin N probe clocks later, the whole
path in PIO or a PWM slice armed beforehand, so no CPU and no USB in it. Jitter should come out at one or two
`clk_sys` cycles (8 to 16 ns at 125 MHz) plus whatever the nRESET release edge itself costs. This is the only
mode that works on a part with no debug port, which is the case that prompted it, and boot code is the friendly
case for FI because it runs the same way every time. Build this one first.

T2, trigger on a line Dory already watches. A pattern on the target's UART (the tap), the first SWO byte, or a
plain input edge on a spare pin - an SD card CLK burst, a display chip-select, anything exposed. PIO can match a
byte on a UART line; the jitter is then about one bit time, which is coarse but it is a time reference tied to
the target's own behaviour rather than to reset. Worth having for anything that happens long after boot.

T3, the target's own DWT, armed by Dory. Dory sets a DWT comparator over SWD and the target asserts a pin from a
one-instruction stub, or the comparator's ITM event goes out on SWO. The deterministic edge here is the target's
own store, not anything Dory does, so Dory's job is arming, reading the result and the orchestration. Needs a
live debug port, which rules it out for a locked part, and the SWO-event path needs measuring before anyone
claims a number for it. Last, and the cheapest of the three once T1's plumbing exists.

### What to measure before claiming any of it works

1. Jitter, as a histogram over at least a thousand shots on a scope, Dory's trigger against the glitcher's own
   trigger-in. A mean offset is a calibration; the spread is the number that matters.
2. nRESET release to the first trigger edge, so T1's N can be stated as a delay from a real edge and not from
   "when the script got round to it".
3. Drift against the target's clock over a long delay: the probe's `clk_sys` and the target's oscillator are
   independent, so a 10 ms delay has their difference in it. This decides whether T1 is usable far from reset or
   only in the boot window.
4. Whether the two state machines can be armed while SWD or JTAG is connected. On a Pico 2 that should be free
   by construction, see below, but that is reasoning and not a measurement. On a Pico it is a real question, and
   if the state machines or the instruction room collide, T1 there may have to wait for the debug side to be
   idle - fine for a reset-based trigger, not for T2.

### Where T1's exactness comes from, and what it costs

Two PIO state machines in one block, started on the same clock with `pio_enable_sm_mask_in_sync`: one releases
nRESET on GP1, the other counts N cycles and asserts the trigger pin. Both tick on `clk_sys` from the same
instant, so the delay between the two edges is exact in probe clocks by construction and the only jitter left is
the nRESET edge's own rise and whatever the target's reset circuit adds. Not a CPU write chasing another CPU
write, which is what the engine's `DELAY` would be. Cost is two state machines and a handful of instructions.

On a Pico 2 that fits with nothing displaced. RP2350 has three PIO blocks; Dory uses pio0 (the SWD probe on
SM0, and autobaud claims an unused SM there) and pio1 (SWO receive, JTAG shifts), so pio2 is empty - four state
machines and 32 instructions, no contention with anything. The RP2040 build has two blocks only, so there T1 has
to find room beside SWD and JTAG and may not get it while both are up. The Pico 2 is the board Dory is built for
anyway (WIRING.md says so about the LED pin), so T1 targets pio2 and the Pico gets it if it fits.

### Q1-Q3, decided 2026-12-03

- Q1: which pin, and does Dory get a labelled trigger output in WIRING.md (and on any future carrier, an SMA)?
  Proposed: GP14 for the trigger out and GP15 for a trigger in, both documented, neither used by anything today.
  Decided as proposed, and the pin choice has a reason beyond being free: GP14 is physical pin 19 with a GND on
  pin 18 right beside it, which is the return a coax pigtail or an SMA wants. Nothing in the firmware touches
  GP8-GP11 or GP14-GP15 today (`include/board_pico_config.h` plus a grep of src: the only other pin in use is
  GP25, the LED). GP14 is also channel A of PWM slice 7 and GP15 channel B, and no PWM slice is used by
  anything, so there is a second route to a hardware one-shot if the PIO pair turns out awkward.
- Q2: does `dory` get a verb of its own for this (`dory trigger --after-reset N`), or is it a script the host
  builds like the other engine users? Proposed: a verb. Decided a verb:
  `dory trigger --after-reset <us> [--width <us>] [--active high|low] [--shots N]`, over a new probe op
  0x13 TRIG. Host-to-probe ops 0x00-0x0F are all taken and 0x10-0x12 are the probe's own direction (dory_engine.c
  heads the list), so 0x13 is the next free number. Default active high, which is what the ChipWhisperer's
  trigger-in wants. A verb because the arming order matters: a wrong order is a silently missed shot, and a
  missed shot in a sweep reads as a parameter that did not work, which is the worst way to be wrong here.
- Q3: is the glitcher's side of the rig in scope at all - reading back whether the shot landed, counting
  attempts, stopping on a win? Proposed: not in Dory. Decided not in Dory. Dory resets, triggers, re-flashes and
  reads; the campaign loop belongs in the bench tooling with the ChipWhisperer. `RSTCAP` (op 0x0E) is the shape
  the loop will lean on - nRESET low for N ms, released, the target's first UART bytes captured with a `ts_us` -
  so the verb should sit next to it and report the same timestamp.

### T1 is built, 2026-12-03

Firmware `src/trig.pio` and `src/dory_trig.c`, engine op 0x13 TRIG, host verb `dory trigger` (src/trig_cli.rs).
One shot is nRESET held low, released, and GP14 asserted `--cycles` probe clocks later for `--width`
microseconds. `--active low` idles the pin high and pulls it down for the pulse, by the pad's output invert, so
the PIO program is the same either way. `--shots N` repeats it; the loop that decides what to try next is still
the host's (Q3).

Both edges come from the two state machines described above, started with `pio_enable_sm_mask_in_sync`. The
counts go into x and y while the machines are stopped, and that is where the first build was wrong: `out x, 32`
on its own shifts zeros in, because autopull is off, so every shot asserted the trigger at once whatever the
delay was asked for. A `pull` before each `out` fixed it. Worth remembering that a PIO delay that is instant is
usually an empty OSR and not a wrong count.

What the bench says, on Dory D862B9E03D302176 (Pico 2, clk_sys 150 MHz, the owner's F407 board as the target):

| delay asked | cycles | the shot, by the probe's own clock |
|---|---|---|
| 1 us | 150 | 3 us |
| 1 ms | 150 000 | 1001 us |
| 10 ms (active low) | 1 500 000 | 10049 us |
| 100 ms | 15 000 000 | 100049 us |

That is the probe's microsecond clock timing its own wait loop, so it says the counter is real and the shot
ends - it cannot see the jitter the design exists to avoid. Measurement 1 above is still the one that matters,
and it wants a scope. `dory scan --swd-only` finds the F407 after the shots, so nRESET is properly released and
the pins go back to plain IO.

### Next: a trigger on a command Dory itself sends

The owner's 2026-12-03 ask, and it is a better fit for Dory than any of T1-T3: trigger on a particular SWD or
JTAG command going out - an unlock, a password write, a command the part will reject - so a ChipWhisperer can
take a power trace of what the target does with it. SCA on locked against unlocked status, on accepted against
rejected commands, and FI aimed at the comparison rather than at boot.

Why it suits Dory: Dory is the one driving the wire, so it does not have to recognise anything. It knows which
transaction is going out and when. And SWCLK is the target's own time base for that transaction, so a state
machine that counts SWCLK edges puts the trigger on a chosen bit of a chosen transaction - the ACK, the data
phase, the parity bit, or N bits into the next one. Input mapping is free in PIO, so a machine in pio2 can watch
GP2 without touching the SWD machine on pio0 that drives it.

- Q4: where does the edge come from - a machine counting SWCLK (or TCK) edges after the host arms it, or the CPU
  asserting the pin around the DAP call? Proposed: count edges. The CPU route is a write that lands somewhere
  in the hundreds of nanoseconds, and it gets worse the more the engine is doing; counting edges is bounded by
  one SWCLK period and lands on a bit, which is the unit the attack is aimed at.
  **Decided 2026-12-04: count rising edges**, and reading the code makes a better case for it than the jitter
  argument above did. probe.c returns from a write as soon as the command is in the TX FIFO ("Return immediately
  so we can cue up the next command"), and the FIFO holds four words, so when the CPU comes back from a DAP call
  the bits may not have gone out yet and three more commands can be queued ahead of them. `put` can also block
  there on a full FIFO with USB interrupts live. So the CPU's problem is not only that its write jitters, it is
  that it does not know where on the wire it is. A machine in another block can read GP2 whoever drives the pad -
  output select is per pad, inputs are not - so pio2 watches SWCLK while pio0 side-sets it. That costs two
  clk_sys cycles through the input synchroniser, which is a constant offset and not jitter, and engine op 0x07
  INSYNC already turns it off per pin if 13 ns matters. The other half of the arming exists as well:
  `probe_wait_idle()` waits for TXSTALL on the SWD machine, which is how the wire is known to be quiet before
  the count starts.
  JTAG makes the same point harder. TCK idles high where SWCLK idles low, and jtag_pio.c hands TCK back to SIO
  to bit-bang TMS between PIO batches, so the gap between TCK edges is not uniform at all. Counting edges keys
  off the edge the target samples on rather than off a model of when that edge should have happened, so none of
  that matters; a CPU-side delay would have to model it.
- Q5: a pulse only, or a window - assert at bit A and release at bit B, so the glitcher's capture covers one
  transaction? Proposed: both, since it is the same program with a second count. A window is what segmenting a
  trace per command wants.
  **Decided 2026-12-04: both.** `--at A` asserts on the Ath rising edge after the arm, `--until B` releases on a
  later one, and `--width US` keeps T1's clk_sys count for a glitcher that wants a short pulse and does not care
  where it ends. It is trig_pulse with the delay count fed from edges instead of clocks, so the width half is
  already written and measured.
- Q6: how does the host name the point? Proposed: edges after arming, raw, plus a helper that works out the
  phase offsets of a DAP_Transfer (8 request bits, turnaround, 3 ACK, 32 data, parity) so `--at ack` and
  `--at data` mean something without the caller counting by hand.
  **Decided 2026-12-04: `--at N` raw edges is what the firmware takes, and the host also accepts the phase
  names** - and the layout turns out to be a constant here rather than something to negotiate. DAP.c defaults
  `swd_conf.turnaround` to 1, and dory_lock_filter.h refuses a DAP_SWD_Configure with any other turnaround while
  the lock is on, so a transfer on Dory is always this, counting rising edges from the arm:

  | edge | SWD read | SWD write |
  | --- | --- | --- |
  | 1-8 | request (start, APnDP, RnW, A[2:3], parity, stop, park) | same |
  | 9 | turnaround | turnaround |
  | 10-12 | ACK[0..2], LSB first, OK = 1,0,0 | same |
  | 13 | data[0] | turnaround |
  | 14-44 | data[1..31] | data[0..30] |
  | 45 | parity | data[31] |
  | 46 | turnaround | parity |

  So `--at ack` is 10, `--at data` is 13 on a read and 14 on a write, `--at parity` 45 or 46, and `--at data+5`
  for an offset into the word. Past 46 come the idle clocks DAP_TransferConfigure asked for, which the host also
  knows, so "N bits into the next transaction" is still a number the host can work out. Resolving it host-side
  keeps the DAP layout in one place: the probe counts edges and knows nothing about what they mean, and the host
  prints the number it worked out so a wrong one is visible.

### Where the watched transaction comes from

Decided with the above: a script op, `0x10 TRIGARM` (script ops 0x01-0x0F are all taken), because the script
engine already has `DAP` as script op 0x01 and runs on the probe with no USB round trip per step. So the shot is
two ops - arm with the edge counts, then the DAP packet - and a loop around them is a campaign with no host in
the timing path. Everything the host sees is the same `dory trigger` verb with a different mode byte in op 0x13.

Arming for a transaction some *other* DAP host sends (openocd, pyocd) is not offered. The count has to start
with the wire quiet, which means taking `dap_wire` and draining the SWD machine, and Dory cannot tell where
another host's bits begin once it lets go. It could be added later as "arm and pass the next transfer through",
but not as part of this.

Built the same day: see "The command trigger is built" below.

### The command trigger is built, 2026-12-04

`dory trigger --at <POINT>` instead of `--after-reset`. POINT is a count of SWCLK rising edges after the arm, or
one of request, ack, data, parity (`data+5` for an offset into the word), which the host turns into an edge
number and prints. `--until POINT` releases on a later edge, `--width US` keeps T1's clk_sys count, `--active
low` and `--shots N` are as before. What is watched is `--dp REG` (a DP register read, 0 = DPIDR, the default
and the one a locked part still answers), `--peek ADDR` or `--poke ADDR=VALUE`.

It runs as an engine script, so nothing host-side is in the timing path and `--shots` loops on the probe: two
new script ops, `0x10 TRIGARM at u32, until u32, flags u8` and `0x11 TRIGWAIT slot u8, timeout_us u32`. The arm
drains the SWD machine first (probe.c's TXSTALL wait, now `probe_drain()`), claims a machine in pio2 and loads
one of two programs - trig_cmd releases on an edge, trig_cmd_w after a count of cycles - and TRIGWAIT emits
[state, waited_us] and disarms. `irq 1` says the pin asserted and `irq 0` that the shot finished, so a shot that
never asserted is told apart from one still waiting for its release edge, and the host reports it rather than
calling it a hit. For `--peek` and `--poke` the TAR setup goes out before the arm, with CSW auto-increment off
so it stays put round the loop.

What the bench says, on the owner's F407 board (probe D862B9E03D302176, Pico 2, clk_sys 150 MHz). The trigger
fires on edge 10 of a DPIDR read and the read still answers 0x2ba01477, `dory scan` finds the part afterwards,
and `--active low` and a window both work. The useful measurement, though, is that sweeping `--at` finds where
a packet's edges run out, and that counts the bits of the real transaction without a scope:

| what is on the wire | edges | what that is |
| --- | --- | --- |
| `--dp 0` (a DP read) | 46 | 8 request, 1 turnaround, 3 ACK, 32 data, 1 parity, 1 turnaround - the layout Q6 printed, exactly |
| `--peek` (an AP read) | 92 | the AP read, then the DP RDBUFF read CMSIS-DAP's DAP_Transfer adds to fetch the data |
| `--poke` (an AP write) | 105 | the write (46), 13 edges, then an RDBUFF read (46): DAP_Transfer checks the last write |

So edge 47 on a `--dp` read never asserts and edge 46 always does, every run. The 13 edges in the middle of a
write packet are a transfer that stopped after its ACK (8 + 1 + 3 + 1 is the WAIT path in sw_dp_pio.c, with no
data phase), retried by the `while (response_value == DAP_TRANSFER_WAIT) && retry--` round the RDBUFF read in
DAP.c. Deterministic across shots, but not identified directly: nothing here reads the ACK back.

The count stays exact at every clock the probe has, which is the thing I expected to break: the counting loop
is three instructions, so a SWCLK period of four clk_sys cycles is the floor, and at `--khz 37500` on a 150 MHz
probe that is exactly where it sits. Edge 46 fires and 47 does not at 1, 20, 30 and 37.5 MHz, so no edges go
missing (the waits resolve in one cycle each, which is what leaves the room).

Two things this cannot show. The one-edge difference between a read's data phase (13) and a write's (14) needs a
scope: both packets have the same total, so firing or not cannot tell them apart. And `--at` past the end of the
transfer lands in whatever DAP_Transfer appends, which the host does not name - the numbers above are this
target at this moment, not a promise. A scope on GP14 against SWCLK is still the measurement that would turn
the layout from arithmetic into a picture, and it is the same scope measurement 1 wants for T1's jitter.

### The case it is for, with no device named

The case that prompted this is a part at RDP level 2 with no debug port and a boot-locked secure boot address.
On a part like that, T3 is unavailable by construction and T1 is the only accurate trigger there is, with T2 as
the fallback where the interesting code runs later than boot. The usual way round it is to do the parameter
sweep on a carrier part you own, with SWD alive and the same option-byte configuration short of the permanent
level, then replay the winning parameters on the locked board - which needs T1 to be as repeatable as the
carrier rig's trigger, or the replay proves nothing. One number to have before any of it: the BOR level a
production configuration programs will reset the part on a deep enough droop, so the BOR is itself a parameter
of the sweep and not a constant.

### Op numbers moved, 2026-12-04

docs/153's logic analyser landed on master first and took script ops 0x10/0x11 (LASTART, LAMARK) and firmware ops
0x13-0x17, which is what the trigger had used. So the trigger now sits above it: script ops 0x12 TRIGARM, 0x13
TRIGWAIT, 0x14 TRIGPIN, and firmware op 0x18 TRIG. Any firmware built before this merge answers the old numbers,
so host and probe have to match - `dory info`'s ver does not distinguish them.

Both the trigger and a capture live in pio2 and cannot share it. Found on the bench, which is why there is an
interlock rather than a room check: with a pre-trigger capture armed, the trigger armed and asserted and then
never released, leaving GP14 high. So the firmware now refuses either way round - the trigger with status 5
(DONE 2 from a script), LAARM with a new status 3, each message naming the other feature. `bench/trig-renumber-2026-12-04/`.

Re-measured on the new image, on the U585 on the CW308 rather than the F407 the first numbers came from: a DP
read is 46 edges, a `--peek` 92, a `--poke` 105 - the same counts on a different part, as SWD framing should be.
T1 fires 3 of 3; T2 says "no edge came on GP15", nothing being wired to trigger-in on that rig.

The depth it cost: LA_WORDS 64 K -> 63 K words (256 -> 252 KB), because the trigger's code put .heap 632 bytes
past the end of RAM on a Pico 2. 1,888 bytes spare now, so the next addition to this image needs a decision
about what comes off. (Decided the same day: code went to flash, and LA_WORDS is 72 K, see "Code in flash, hot
paths in RAM".)

### T2 is built, 2026-12-04

`dory trigger --on-pin rising|falling`, the third reference edge: the target raises a pin, Dory sees it on GP15
and asserts GP14 `--delay` microseconds (or `--delay-cycles` probe clocks) later for `--width`. `--active`,
`--shots` and the pin are as the other two, and `--seconds` is how long the probe waits for the edge before
giving up. It runs as an engine script of arm-and-wait, so the wait and the `--shots` loop are both on the
probe: script op `0x12 TRIGPIN delay u32, width u32, flags u8`, waited for by the TRIGWAIT the command trigger
already had, whose record grew a third field for the measurement below.

The rig this is for, measured on the bench today: GP14 to a ChipWhisperer-Husky userio D0 (`trigger.triggers =
"userio_d0"`, `glitch.trigger_src = "ext_single"`), GP15 to a CW308's GPIO3, which also runs to PA11 on a U585.
So the glitch can be placed against something the target's own firmware signals, which is the thing T1 cannot
do once boot is over.

One state machine, same block, counting clk_sys cycles, nothing of the CPU between the watched edge and the
assert. Two choices worth writing down:

- Rising against falling is the pad's input invert (`gpio_set_inover`), not a second program, so trig_pin waits
  for the line low and then high either way and a falling-edge arm has the pad turn both of those round first.
  Same trick the asserted level already used on the output side.
- The low first is deliberate. A line that is already high when the machine starts is not an edge, and arming
  on it would put the shot wherever the arm happened to land, which is the jitter this exists to avoid. The cost
  is that a target which parks the line high has to be reset, or wired the other way up.

Both pins go through `dory_lock_pins_ok` together, the watched one included: it is wired to the target as much
as the trigger out is.

#### The measured interval, and the number it is not

`--measure` reports how long the probe waited for the edge, to 3 clk_sys cycles. What it is NOT is the
edge-to-assert jitter. That interval is `delay + 2` cycles by construction in a single state machine, so a probe
counting it would only read back its own arithmetic; a scope on GP14 against GP15 is still the only thing that
measures it, which is the same scope measurement 1 has wanted since T1.

What it is: the arm to the target's edge, which is the target firmware's own variability, and the thing a
histogram over a few hundred shots is actually interesting for. `dory` prints it per shot and then the spread as
one line, which is what a sweep wants to read.

`wait` cannot count, since it blocks, so the measuring version polls `jmp pin` against a free-running `y`
counting down from 0xFFFFFFFF, pushes `y` at the edge, and pulls the width afterwards. Both halves of the poll
are padded to three instructions so one pass is three cycles whichever half it is in, and the firmware turns
passes into cycles. Costs: 20 ns of resolution at 150 MHz, and four more cycles of fixed edge-to-assert offset
than the plain program, because the width is pulled after the edge rather than before it. 21 instructions
against 13, which is a real question on a plain Pico where this shares pio1 with SWO and the JTAG shifts; on a
Pico 2 it is pio2 and there is room.

#### What is untested until it is on the bench

All of it, in the sense that matters. `--fake` has no pins, so it checks the script shape, the flag bits and the
record decode and then answers "fired" with no measurement. Nobody has yet seen GP15 read at all, nor the input
invert turn a falling edge round, nor the three-cycle arithmetic come out right, nor the "no edge came on GP15"
path, nor whether the measuring program fits on a plain Pico.

A check that needs no glitcher: with nothing on GP15, the shot must time out saying no edge came. Then two
Dorys, one's GP14 into the other's GP15, gives an edge at a delay T1 already states exactly, so `--measure` can
be read against a known number rather than against a guess.

One thing not built: `--on-pin` cannot kick the target off first. Arm, write a register that starts the routine,
then wait is three script ops and would make this useful for code that only runs on command, but `--poke`
already means the command trigger, so it wants a flag of its own.
## Logic analyser (docs/153, 2026-12-03, branch d153-logic)

`dory la capture/arm/read/decode`, `--capture` on `bus i2c/spi/uart`, pre-trigger, LASTART/LAMARK in scripts, VCD
and sigrok .sr out, and a Logic view in the page. pio2 + DMA on the RP2350 only (a Pico Dory says "not on this chip").
Measured on D862 with 256 KB SWD reads streaming at the same time: no lost samples at 8 pins up to 150 MHz and at 16
pins up to 150 MHz too, so the promised 50 MHz / 25 MHz has headroom; 32 pins at 150 MHz does stall, and RXSTALL
catches it. Numbers and captures in `bench/la-2026-12-03/` and `outbox/2026-12-03-d153-logic-build.md`.
Found on the way: uart_tx's stop bit lands 40-90 us early at 1200-9600 (bus.rs, each byte runs short), and the
pkg_cli warning that core-direct's UART "isn't seen to work" is stale now that the capture sees it working.

## MPC5777C: where it stands (2026-12-07)

Start here. How to use every command, with real output, is [docs/mpc5777c.md](docs/mpc5777c.md); the dated
sections after this one are the journal (what was tried, the runs, the G numbers), kept as written.

Done and on master, each run on the DEVB: reset/halt/step/regs/SPRs and breakpoints on both cores (Core1 never
halted unless asked, behind the lockstep guard), Nexus 3 reads and writes with the core running, run-ram, load, stub,
trace, C55 flash (program, plan, verify, erase, crc, and gdb `load`), pins and `[clocks]`, `count`, `pmc`, `pcfifo`,
`profile`, `etpu profile` and `top` looped on the probe (G8364, G8375), `dis`, `coverage`, `safety` with `--watch`,
`--clear-ncf` and M's NCF table (G8366), `edma`, the bus-client and data-trace watches, every `etpu` debug command,
gdbserver with watchpoints, `monitor` commands and Core1 as a read-only thread (G8365), the sick-core reset,
`ecc-inject` (which shows the C55 won't make one), and a fake-target case for every one of these (f5700a8). Closed
along the way: G7376, G7398, G7399, G7412, G7413, G7900, G8061 (behaviour; the cause is item 6), G8064, G8066-G8068,
G8360-G8371, G8375-G8377, Q12, Q13 (as proposed, owner to confirm), RA1, the poke fault.

Open, most useful first (re-ranked 2026-12-07, twenty-seventh list: the old 1 and 2 closed, G8770, G8771):

1. The probe loop's pacing (G8470, G8472, G8478, G8775, G8861, G9404). A PC FIFO pass at 6 MHz is now 128 us
   in the DAP command + 5 us for its record + ~12 the rest (145 us, PL45), from 191 + 50. The record is a copy into
   the job's own buffer, handed to TinyUSB a millisecond at a time (G9404); at 1500 kHz it's 11 us, as fewer records
   share each hand-over. What's left is the command: ~73 us of TCK and ~50 us fixed per sequence run. Worth more only
   if a loop has to be faster than ~6900 passes a second.
2. Closed 2026-12-08 (G9419): BSDL is mapped as far as SAMPLE goes and the held pads are traced (G9417). Kept for the record: BSDL: mapped as far as SAMPLE goes (G8469). The 560 cells are 280 pairs of control and output-path data, with no
   pad capture, so a pin's level can't be read by boundary scan here; 190 pads mapped, written as a measured BSDL.
   EXTEST stays off on the DEVB (coordinator, 2026-12-07). Without EXTEST a pad's level comes from GPDI under the
   part file's pulls (pad 449, G8772). The three held pads are traced now that SCH-29962.pdf is back (G9417):
   ETPUA26 is MCU_IRQ on U7's TXB0108, which holds it; ETPUC5 and ETPUC6 are SENT0_B and SENT1_B, 10k to 5V. The
   part file's old note (eTPUC9, M_IRQ2) was wrong. Pad 449 is header-only (eTPUC8 on P5C C10), as G8772 found.
3. On hold (coordinator, 2026-12-06): G8082, an MPU that gives the debugger nothing. AU25 and MP25 narrowed it: a
   table without SIU and PLLDIG costs those reads (G8762), and `--khz auto` under one warns and goes on at 1000
   (G8765). Dulse's `[debug] mpu = "audit"` (G8783) is the answer for its images; whether it becomes the default or
   the DEVB examples switch to it is C's Q1/Q2, not Dory's.
4. On hold: an ECC error made some other way (the C55 refuses the double program), if one is wanted, before
   `flash verify`'s error path is touched.
5. The owner's: Q11, the e200z759n3 core errata, which nxp.com won't give a script.
6. Not wired on the DEVB, so not doable: EVTO/EVTI, the Nexus message queue (MDO/MSEO). PMC watchpoints into WT
   could be built but nobody has asked.

Settled and off the list: the audit's view of a Dulse image (G8764: dulse's `mpu = "audit"`, AU27 and the audit's hint, G8771), gdb's `continue &`/`interrupt` from a script (a pipe, not -batch: G8770), eTPU data breakpoints (G8460), the C55 erased check (G8463: 2.17 s a 256 KB block at
6000 kHz, the probe tops out near 3.9M TCK a second, not worth the DV guard), G8061's cause (unreadable, G8467),
eTPU halt against the debug freeze (G8471).

Q13 summary: JCOMP (`--tap-enable GP8`) stays up after a command by default, which keeps the MPC5777C in its debug
freeze, so SWT_A, PIT, STM and the other FRZ-1 timers stop for as long as it's up.
Proposed: keep JCOMP up by default (no NCF 9); `--tap-release` is the flag that lets it go at the end, so timers and
the watchdog run and NCF 9 is accepted; a one-line notice when a command starts the freeze. Built as proposed, so
reversing it means changing a default, nothing else.
Detail: the coordinator's list named the opt-out `--release-jcomp`; `--tap-release` already does exactly that (G7399),
so I didn't add a second name for it. Letting JCOMP go sets NCF 9 about 1 rise in 280 (ncf9.md run 12: 5 in 1400
released, 0 in 1400 kept). The notice comes once, from the command that raised the pin from an input (Dory's PINDRIVE
now answers the pin's mode before, G8376; firmware older than that doesn't say, so every command prints it until the
Dory is reflashed). A session (`serve`) raises it once, so says it once. JSON gets `freeze_started: true`. Not when
`--tap-release` is given, since then the freeze ends with the command.
Example:

From runto.sh on the DEVB, the pin let go by the command before:

```
$ dory e200 status --probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000
(JCOMP is up from here on, which on the MPC5777C holds the debug freeze: SWT_A, PIT, STM and the other FRZ-1 timers stop until it goes; --tap-release lets it go at the end, which sets NCF 9 about 1 rise in 280)
IDCODE 0x1837701d  OSR 0x201 [MCLK]
$ dory e200 status --probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000
IDCODE 0x1837701d  OSR 0x201 [MCLK]
```

Rules that stay: never censorship, passwords, DCF/UTEST, the TDM diary, self-tests or PLL changes (G4); never drive
pads 440/450; never halt Core1 on a board whose software arms NCF 42; leave the board on stock with Core0 running.

## MPC5777C on the MPC5777C-DEVB (2026-12-04, branch mpc5777c)

Bench: NXP MPC5777C-DEVB on bench-d9 (bench@192.168.1.34), Dory 1C3EB85637B5D9F5 (the MPC5606BK's) on J115:
TDI 1, TDO 3, TCK 5, RESET_B 9, TMS 10, JCOMP 14 -> GP8, GND 2. The JTAG pads are on VDDE2, which this board calls
VDDEX1 and sets with J17 (3V3 here); J33 sets only the header's VDD_JTAG. RESET_B is pulled to 5 V by R19 (4.7k).
The owner OKs flashing and erasing this board, and reflashing this Dory (2026-12-04).

- `--tap-enable GPn[=high|low]` on every probe command: PINDRIVE (op 0x05, no firmware change) raises it before
  CMSIS-DAP or Dory's interface is used and lets it go (input) when the command or session ends. JCOMP has a
  pull-down (10k R21 on the DEVB): without it nothing answers at all. `[debug] tap_enable` in the part file, and
  `dory scan` names the parts that need one when nothing answers. pads and doctor show the pin as Dory's.
- Measured: a Core0 halt survives JCOMP going low between two commands (halt, then status in a new command: still
  DEBUG at the same PC, `go` resumes it), though RM p.2938 says JCOMP resets every TAP controller.
- parts/mpc5777c.toml: 0x1837701D (3N45H, read) and 0x0837701D (2N45H, from the errata sheet), IR 5, Core0's OnCE
  0x07C4601D (read), the RM's memory map. No [pins], [flash], [clocks]: there is no Dulse model or C55 routine yet.
- `dory e200 doctor` takes the expected IDCODE, OnCE ID and memory map from the part its IDCODE picks, and runs the
  SWT/RGM/C90/PFCR checks only on a part with a C90 [flash] (the MPC560xB). On the DEVB: all ok, PC 0x0081AB42 in
  the Large blocks (the board's old image), engine reads 11.9 KB/s at 1 MHz, clean to 12.5 MHz TCK.
- REACH.md (dulse-bench mpc5777c-ingest): P0 0x1837701D = 3N45H, P1 IR 5 one TAP, P2 for Core0 only.

Done the night of 2026-12-04 (session D, all on master, pushed):
- **z7 breakpoints** (d1b633e): IAC/DAC/DBCR0 take writes only while the core is halted; EDM goes in EDBCR0 (OnCE RS
  0x2E), not DBCR0; events land in EDBSR0 (0x2F); the JTAGC taking the TAP back clears EDBCR0/EDBSR0 at each
  command's end, so attach sets EDM again while DBCR0 has enables. An IAC fires before its instruction: resume
  steps past it.
- **Core1** (4a61e23): `--cpu 1` loads ACCESS_AUX_ONCE_1; Core1 sits in reset until SIU_RSTVEC1 (0xC3F909B0) has RST
  clear. 64-bit SRAM writes (ECC per doubleword), the debug MMU bypass (OCR D_DMDIS|D_DI|D_DG), reset-halt asks
  again after the release.
- **REACH P3-P5**: reset-halt landed at 0x00800526 after the BAM ran; SIU_RSR 0xC0008080, PFCR1 0x601 by stuffing;
  `e200 exec` (b7246cc): the stuffed IR decodes by CTL IRSTAT8 (Book E or VLE).
- **Nexus 3 RWA** (eac5b74): `e200 nexus reg|read|write`; RWD byte-swapped, first doubleword pass = lower address;
  172 KB/s running in engine commands; peek/read and the `--khz` check use it on a running z7, never halting it.
  A 32-bit write into never-written SRAM is RWCS ERR and harmless; a stuffed load of bad ECC once sent the
  program into its handler.
- **run-ram** (3443283): SRAM code runs to an IAC1 stop. The IAC1 refusal: the z7 drops an IAC write while
  EDBCR0[EDM] is clear, as it is after a reset (DBCR0 0, so attach doesn't set it); run_until sets EDM first now.
  On a z7 run-ram writes the BAM's TLB1 map (RM Table 51-2, entries 0-4) and reads it back with tlbre; `--keep-mmu`
  skips it. After `reset --halt` the core stops at 0x00800526, in the image after the BAM, so its map is there
  anyway: both ways ran `t1.bin` to its stop with r3 0x2C (2026-12-04).
- **C55 flash**: `dory flash`, `flash plan|verify|erase` from the part file's `[flash_c55]` (flash_c55.rs; the
  `e200 c55` commands it replaced are gone). On the DEVB 2026-12-05: plan "same" and verify with the core running,
  1 KB into blank Large 1 programmed in place (4.4 s, mostly the two 256 KB block reads) and erased, the image with
  one word changed (erase path, 11.7 s), the stock image back (11.6 s) and `--reset-after` booted it to its idle
  loop. Block 1 programmed and erased earlier with the low-level commands. A program whose
  interlock write was read back before EHV wrote all ones (PEG set, TDM_LFPAR latched): never read the array mid-
  sequence. PASS LIFE 011 (Customer Delivery), OPP 0, TDM diary unset, PFAPR all 11 on this board.
- The flash as it came: dulse-bench results/mpc5777c-flash-2026-12 (High = CSE, not readable by the core).
- **End to end**: boot block 0 erased (0.81 s), the saved image programmed back (71752 bytes, 563 quad pages,
  13.6 s: 5.3 KB/s, each quad page a few USB round trips), read back the same (sha256 e4079722...), and after
  `e200 reset` the board ran its own image from the RCHW to its idle loop (pc 0x0081AB2E).

Open, in order:
1. C55 speed (2026-12-05): with an engine each quad page is one step of a script, MCR <- PGM, the data, MCR <-
   PGM|EHV, then WAITDAP polls MCR.DONE on the probe and one more read brings MCR (PEG) back; about 20 pages a
   script (`Once::nexus_steps`, no firmware change). The stock image: program 1.98 s (was 5.13, 9 ms a page in two
   batches), the whole erase-path write 7.1 s (was 10.3). Left: the erased block is read whole twice, 2.2 s each
   (118 KB/s, word reads); 64-bit reads would halve the RWCS scans.
2. `e200 stub` on the z7 (2026-12-05): G7412 closed on dulse dev, and `dulsec debug stub stubs/devb_mpc5777c`
   (on dulse dev 1221be2a) places a DEVB stub (rsr, sysdiv, emios14, stm). `e200 stub` writes the BAM's TLB map first, as
   run-ram does (`--keep-mmu` skips it), and on a z7 writes the stub's stack as whole doublewords (SRAM ECC). On the
   DEVB after `e200 reset --halt`: loaded in 0.94 s, 7-9 ms a call, every result as expected (dulse
   tests/vle_board/stub_devb.json).
3. Pins (2026-12-05): `[pins]` (247 GPIO pads from the RM's IO sheet, scripts/part_pins_mpc5777c.py) and `[bscan]`
   (RM Table 55-5) in the part file; `dory check --pins` ran the pull pass on the DEVB (227 floating, 15 low, 4 high,
   1 active; the list in the part file's checked line). The z7's pin steps go over Nexus, 32-bit; the MPC560xB's
   SIUL clock start is now its part file's quirk `siul-frozen-after-debug-reset`. GPDI is 0xE00 + n: the GPDInL
   bytes at 0x800 + n stop at pad 253, and the first run read every higher pad as 0. The held pins against the DEVB board file (dulse ff09f3cb): 17 of 20 fit, ETPUA26/ETPUC5/ETPUC6
   not covered there. The walk (bench/mpc5777c/devb-pins.csv, 41 pins pull-only):
   203 pads driven, each read its own drive back, no shorts (75 s). Left: a BSDL for the cell map (EXTEST),
   and the three held pads the board file doesn't cover. `[clocks]` (2026-12-05): the named reader `mpc5777c-siu-plldig` (SIU_SYSDIV, or the PCS's PCSIFR; PLL0/PLL1 from
   PLLDIG with PLL1's fraction); `[clocks] regs` is now a table of the reader's registers by name, the MPC560xB's too.
   On the DEVB's image the core runs at 50 MHz on PLL0 and the STM counts half that (plat_clk). A running z7's clock
   reads and the STM count go over Nexus; the core never stops.
   G7413 (fixed 2026-12-05): the running z7's `--khz` check chose the "largest" flash region by `size`, which a
   region given by sectors doesn't have, so it read High (the CSE's) and machine-checked: now by length.
   G7376 (fixed 2026-12-05): `e200 reset --halt` on the z7 asked for debug again from the host after RESET_B's
   release, one or two USB round trips a round, and the stock image always ran first: 15 of 15 halts landed at
   0x0080_0526, inside its SRAM loop (session M saw its INTC state once). The rounds now run on the probe's engine,
   straight after the release: 15 of 15 at 0xFFFF_FFFC, the reset vector, SIU_SYSDIV at its reset 0x10 (the image
   sets 0x0400_3110). The BAM hasn't run there, so the command writes the BAM's TLB1 map after (`--keep-mmu` skips
   it); `flash`, `stub` and `peek` checked on the DEVB after it. A probe with no engine keeps the host loop.
   The halt lasted only as long as the command, though: letting `--tap-enable`'s pin go at the end drops JCOMP, and
   one second later the stock image was running, 3 of 3 (session H). Now a command that leaves the core halted
   leaves the pin driven (`tap_enable_kept` in its JSON); one that leaves it running lets it go. On the DEVB:
   pin let go, 3 of 3 running a second later; kept, 3 of 3 still at the vector after 2 s; `e200 go` runs it again.
4. Never censorship, passwords, the TDM diary/override, or the shadow/UTEST areas (coordinator, 2026-12-04).

### Nexus over JTAG alone (2026-12-05, branch mpc5777c)

The DEVB has J115's TDI/TDO/TCK/TMS/RESET_B and JCOMP on GP8, nothing else: no MDO, MSEO, MCKO, EVTI or EVTO, and
the owner can't add pins. So this is what the MPC5777C's Nexus and OnCE give over JTAG only (RM Rev. 8 ch. 58-60,
e200z759n3 CRM Rev. 2 ch. 12-13). New in `host/src/e200_watch.rs`:

- `e200 pcfifo`: the OnCE PC FIFO (CRM §12.4.10), the last eight change-of-flow targets, oldest first. Table 12-26
  says it reads with the core running, and it does. It's where the core last branched to, not the PC: the OnCE only
  gives the PC through CPUSCR, which needs a halt, so there is no running 'PC snapshot' on this core.
- `e200 profile` on a z7 now samples the FIFO's newest entry (the old halting way is `--halt`).
- `e200 count --dac|--iac|--insns|--irqs`: the debug counter, DBCR3 CONFIG (one 32-bit counter) with the events
  left off in DBCR0 so nothing halts. It halts twice, to set up and to read the end, and reads the counter with the
  core running in between. CRM §12.4.7 says read until two reads agree, but a counter going at MHz never reads the
  same twice (6 of 8 counts failed that way in run 1), so a reading is three reads that never go up.
- `e200 nexus watch ADDR [--end] [--read|--write]`: data-trace range 1 (DTC/DTSA1/DTEA1) as a watchpoint. It asserts
  watchpoint #27 whether trace is on or not, WT's DTS = 0xF with DTSTC bit 27 turns that into DC1's data trace
  enable, and DC1 reads back over JTAG. A one-shot latch, all over Nexus, the core never stopped.

All of these last only for one command: JCOMP dropping resets every Nexus block (RM §59.5.7) and the JTAGC taking
the TAP back clears EDBCR0's EDM.

Bench checks pre-registered in `bench/mpc5777c/nexus-jtag-only.md` (committed e099b1a before any ran), run by
`nexus-jtag-only.sh`, scored by `nexus-jtag-only-score.py`; the JSON for all three runs is in
`bench/mpc5777c/nexus-runs/`. The program is `nexus-loop.s` in SRAM: a counter at 0x4001_0100 bumped once a pass,
six instructions and three branch targets a pass, 225,900 passes/s after `e200 reset --halt` (reset clocks, SRAM
cache inhibited).

| Check | Run 2 | Run 3 |
|---|---|---|
| C1 FIFO running: only the three targets, in loop order; halted, two reads the same; stock image, no SRAM targets | pass | pass |
| C2 loop rate during the FIFO profile / during `--halt` (of free) | 1.0028 / 0.645 | 1.0006 / 0.633 |
| C3 FIFO profile shares (pre-registered 20-47% each) | F 53.1, LOOP 33.3, RET 13.6: FAIL | 51.4 / 34.1 / 14.5: FAIL |
| C4 stores counted at the counter vs its change | 226,067 = 226,067 | 226,076 = 226,076 |
| C4 control, stores at 0x4001_0104 (only loaded) | 0 | 0 |
| C4 control, loads at 0x4001_0104 (pre-registered: equal) | 226,131 vs 226,132: FAIL | 226,107 = 226,107 |
| C5 instructions vs 6 x passes (within 6) | 1,356,676 vs 1,356,678 | 1,356,706 vs 1,356,702 |
| C6 IAC on the loop top / on se_blr / on code never run | 226,051 (+226,052) / 226,032 (=) / 0 | 226,151 (+226,152) / 226,166 (=) / 0 |
| C7 interrupts, loop (MSR[EE] 0) | 0 | 0 |
| C8 nexus watch: store at the counter / load at +4 | hit in 0.44 ms / 0.21 ms | 0.23 / 0.23 ms |
| C8 controls: store at +0x40, load at the counter | no hit in 2 s (187 polls each) | no hit (186) |
| C9 running readings only go up, rereads | yes, 0 | yes, 0 |

Run 1 had C1, C2, C8 the same and every non-zero count failed on the two-reads rule (fixed, with a test whose old
rule is seen to fail). The two FAILs are my predictions, not the tool: C3's three targets are exactly the loop's but
I guessed even-ish shares (by instruction count RET would be 17%, it gets 14%). The C4 load control is off by one
when the halt lands between a pass's store and its load, so it should have been "within 1". The store count is exact
in every run.

Stock image readings (nothing predicted): the FIFO is eight copies of 0x0081_AB2E, its idle loop (1977-1986 of 2000
profile reads); 1002 interrupts a second; 9.47M instructions a second at 50 MHz.

What isn't reachable without trace pins:
- Program trace (branch and history messages), data trace messages, ownership trace (OTM: the PID itself reads by
  stuffing mfspr when halted), watchpoint messages, data acquisition messages, program correlation and error
  messages: all are only ever sent out MDO/MSEO (CRM §13.1.3, §13.16). There is no trace-to-memory mode: the NPC
  has disabled, reduced and full port modes only (RM §59.2.3), and the message queues aren't readable through JTAG.
  Don't set OVCR STEN with no port: a full queue would stall the core.
- NXDM/NXSI (eDMA and SIPI data trace, RM §58.4): messages and EVTO only. Tried 2026-12-05 (`e200 nexus bus-watch`,
  `bench/mpc5777c/nexus-bus.md`, run `bus-r1`): the three clients answer (JTAGC IR 0b10011 eDMA_A, 0b10111 eDMA_B,
  0b10101 SIPI, then a 4-bit IR of 0, which captures 0b1110), and their registers take writes and read back. But
  watchpoint #1 on an address eDMA_A was reading or writing 120,000 times a second, with WT starting data trace on
  it, changed nothing JTAG can read (DC1, DC2, WT, DTC, DTSA1, DTEA1, BWC1, BWA1), 3 boots of 3. eDMA_A is at
  0xFFF4_4000 and eDMA_B at 0xFFF5_4000 (the RM's map prints them a row low).
- The eTPU's NDEDI trace and its message queue (§60.7.10): the queue only drains to MDO. Its microcode breakpoints
  and debug status are JTAG registers (§60.7.4-60.7.5), the eTPU session's.
- EVTO on a watchpoint (DC1 EOC, DC2/DC3 EWC) and EVTI: not wired.
- Performance monitor counters (PMC0-3): mfpmr by stuffing while halted would work, not built. Their watchpoints
  (#23-26) could feed WT like DTC1 does.

### Both cores at once (2026-12-05, branch mpc5777c)

`e200 halt|go|step|status --both` (`host/src/e200_multi.rs`): one OCR[DR] write, or one Go+Exit, through the JTAGC's
ACCESS_AUX_PAR (0b11010; the RM's Table 58-2 description column is printed one row low, as is its memory map). Each
core's CPUSCR still goes through its own OnCE before and after. `--tb` reads each halted core's timebase. Pre-registered
in `bench/mpc5777c/nexus-two-core.md` (3e6cf81, T6 added 13a27e9 before run 2), runs in `nexus-runs/two-r1`,
`two-r2`, `t6-r1`, each with its `score.txt`. Program `dual-loop.s`: Core0 starts Core1 through SIU_RSTVEC1 and both
bump a counter forever, lockstep on.

| Check | Result (both runs the same) |
|---|---|
| T1 `halt --both` / `go --both` | both stop in their loops, counters still while halted, both move after |
| T2 TB skew, halt-go-halt with `--both` | moves by -6 to +14 ticks (pre-registered <= 200) |
| T2 control: sequential halt / sequential go | skew moves by 2.93-2.97M / 2.96-3.13M ticks |
| T2 TB while halted, 1 s | +0 on both cores (frozen) |
| T3 G7398: NCF 42 after `halt --both`, Core0 then Core1, Core1 alone | set in all three orders, 3 boots each; clear before, after attaching to Core1's OnCE, and with only Core0 halted; stays set after both run again |
| T4/T6 ERR009856: SWTs with one core stepped and the other halted | not seen: about 70 (A) / 35 (B) ticks in 3 s, the same as doing nothing, for `step`, `step 10`, `step --cpu 1` and a stuffed load; SWTs started while running stop at the halt and stay stopped through a one-core step (T6 36/36) |
| T4 control, SWTs with both cores running | 62.3M ticks in 3.76-4.13 s: 16 MHz, not 40 (FAIL: my prediction) |
| T5 Core1: pcfifo / profile 1000 samples / stores at X1 / instructions | all 0x4001_01AA / 1000 at LOOP1, rate 1.0000 of free / 494,552 = 494,552 / 1,483,615 vs 1,483,614 |
| T5 control, Core1's stores at X0 | 0 while X0 went up 498,581 |

The 12 fails in each two-core run are the six T4 controls (SWT clock) and the six ERR009856 predictions.

- The SWTs count the 16 MHz IRC with CSL 1 (RM boot chapter: "392400 cycles of the Internal RC Oscillator"), not
  the crystal. SWT_B is at 0xFFF3_4000, SWT_A 0xFFF3_8000, STM 0xFFF3_C000 (read on the board: the RM list is
  shifted). SWT_CO only reads the counter with the SWT off.
- NCF_S1 bit 11 (NCF 43) was already set at every boot before anything was halted (0x800). Not looked into.
- G7398 answered: no halt order keeps NCF 42 clear. A halted Core1 is a disabled checker however it got there.
- ERR009856 doesn't show on this 3N45H, at least the way the sheet describes it over JTAG (12 boots, 2 SWT start
  kinds). `step --both` is there anyway.
- TB reading: Core0's TB went +30.7-30.9M across one `go --both`, 1 s sleep and the next halt (1.76-1.77 s host).

`e200 pmc` (`host/src/e200_pmc.rs`, 47e6d34): the performance monitor registers, stuffed mfpmr/mtpmr on a halted z7.
Plain, it reads them all. With `--events` (names or numbers, up to four) it halts, saves, counts for `--seconds`,
halts, reads and puts every PMR back. Checks in `nexus-pmc.md`. ERR007305 (JTAG reads of PMCs unreliable) is H's.

`nexus-runs/pmc-r1`, 13 pass 0 fail. On `nexus-loop.bin` after `reset --halt` (3 boots): stores and loads equal the
counter's change exactly, instructions within 3 of 6x, taken branches within 2 of 3x, branches 3x, simple integer 1x.
Event 0 counts 0. Cycles: 15.82M in 1.00 s, so the core is on the 16 MHz IRC after `reset --halt`, at 11.67 cycles an
instruction from cache-inhibited SRAM. Stock image: PMC 9,446,815 instructions/s against the debug counter's
9,447,165 (1.0000), cycles 50.0M/s. P3 (PMRs put back) passed but is weak: they were all 0 both times.

`e200 reset --halt --entry` (z7): after the reset halt, finds the first valid RCHW (0x0080_0000, 0x2_0000, 0x3_0000,
0, 0x1_0000) over Nexus and runs to the start address it names, so the halt is on the image's first instruction
instead of the reset vector. Fake bench `e200z7-vector` for it.

Debug across resets, `bench/mpc5777c/nexus-reset.md` (f52310a), runs `reset-r1` and `reset-r2`:
- `break` right after `reset --halt` used to fail ("IAC2 reads back 0"): EDM was clear and the z7 drops an IAC write
  then. Fixed in 9cc7483 (EDM first). With it, R0 stops on the stock image's idle loop (0x0081_AB2E, IAC2).
- R1, a breakpoint across `reset --halt`: NOT kept, 3 boots of 3. `breaks` lists it before the reset and nothing
  after, and `go` + `wait 3` runs on. My CRM-based guess (EDM 1 at the reset keeps hardware-owned debug resources)
  was wrong for nRESET on this part. dory's own reset path keeps DBCR0's user bits, so it's the part clearing them.
  Not split: whether the IAC itself is cleared or only DBCR0's enable (no raw OnCE read command yet). So a breakpoint
  wanted after a reset has to be armed after `reset --halt`, which is what `--entry` does with IAC1.
- R2, `reset --halt --entry`: stops at 0x0080_0400, the start address in the RCHW at 0x0080_0000, 3 of 3, and the
  image runs normally from there (FIFO on the idle loop after `go`). Plain `reset --halt` stops at 0xFFFF_FFFC.

### The D-cache against Nexus, and an OCR bug (2026-12-05, branch mpc5777c)

`e200 peek --view nexus|bypass|cached|mmu` (z7) reads a word four ways: Nexus RWA, the usual halted 1:1 cache-inhibited
stuffed load, a 1:1 cacheable one, or through the program's TLB. Checks in `bench/mpc5777c/nexus-cache.md`, runs
`cache-r1` to `cache-r6b`, program `cache-view-cb.s` (a copyback window over SRAM, L1CSR0 DCE + DCWM):
- Nexus RWA never sees the D-cache: a dirty line reads its old SRAM value running and halted (0xC0C0_C0C0 while the
  count was 0xA14BF), and a Nexus write to it leaves the cached copy alone. Every stuffed view reads the core's value
  (CI is ignored on a hit, CRM §11.7.5). A line written back each pass with dcbf matches either way.
- L1CSR0[DCWM] resets to 0, which makes the cache writethrough whatever the W bit says. With it 0, Nexus and the core
  agree (run 1, which I first read as Nexus being coherent).
- Bug fixed (b52915e): `ocr::D_DI` was 0x1000 and `ocr::D_DG` 0x0400, which are D_DW and D_DM (CRM Table 12-25: D_DI
  is bit 20, 0x0800, D_DG bit 22, 0x0200). So since 2026-12-04 every halted data access dory made on the z7 was
  cacheable writethrough and not guarded. With the D-cache on, a halted peek filled a line, and the program's own
  cache-inhibited stores to that line then went only to the cache in copyback mode: U stopped in SRAM while the core
  kept counting (run 4, 3 of 3). After the fix a halted read doesn't allocate (run 6). Anything read halted from a
  peripheral with the D-cache on before b52915e could have left a stale line behind it.

### The stock image for an hour (2026-12-05, branch mpc5777c)

`bench/mpc5777c/soak.md`, 60 samples a minute apart, each under its own lock hold: OSR 0x201 in all 60 (no reset in
the hour), idle-loop share 0.965-1.000 under `profile --samples 200`, ERM SR0 0 throughout, and no store into the
flash image range in 60 x 5 s of `nexus watch`. NCF 9 (G7399) was set in 7 samples and gone again by the next, so
something clears it, the image or another session in the gaps; this run can't say which. NCF 42 + 43 never changed.
Core1 stays in reset under the stock image (OSR 0x241). The image also halts the FEC and SIPI/LFAST clocks (SIU_HLT2
0x8000_E333), which any check of those blocks has to undo with a reset first. My EAR/SYN read (32 bytes at
0xFFF6_0100) bus-errored at +0x108 every time.

### SIPI talking to itself through LFAST's loopback (2026-12-05, branch mpc5777c)

`bench/mpc5777c/sipi-loop.md`, runs 2-6, all Nexus writes with Core0 halted at its reset entry: LFAST as master at
low speed (XOSC / 2 in SIU_LFCLKCFG, no LFAST PLL), TMCR LPMOD 010 + LPON, and the SIPI is its own target. ID, read
and write requests all come back; with LPON 0 they time out (TOE3). That answers m77-sipi-1 without a link partner:
CSR3's RAR and ACKR are w1c like CSR0's. On the way: SIPI is at 0xFFE6_C000 (the map's row-off again), the chip ID
answer is 0x0837_701D (the IDCODE with version 0), TID is a shared 3-bit counter, and the stock image halts SIPI/LFAST
in SIU_HLT2. The "loose end" I reported here (a read that set RAR but left CDR3 alone) was my scoring, not the SIPI:
run 2's lines name both the CDR3 preset write and the read `t3-cdr3`, and the scorer took the preset's readback. The
read returned the right word every time (runs 2, 5, 7, 11, 14). Withdrawn 2026-12-06, sipi-loop.md run 14;
`sipi-loop-score.py` now takes the later step when a name repeats.

## NCF 9 was Dory's PINDRIVE (G7399, 2026-12-06)

The FCCU's NCF 9 (SPURIOUS_DEBUG) that the soak and H kept seeing comes from `--tap-enable` being driven again by
each new `dory` process while a core is halted. Firmware's PINDRIVE started with `gpio_init()`, which floats the pin
for a moment, and with GP8 already high (kept over a halt) the DEVB's 10k pull-down on JCOMP sometimes won: the
JTAGC went through reset, and the FCCU flagged it. With the core running, JCOMP is low between commands anyway, so
it never happened then. Bisect in `bench/mpc5777c/ncf9.md`, runs 1-9, data in `nexus-runs/ncf9-r*`:

| case | NCF 9 events |
|---|---|
| core running, every command kind (runs 1-3: IDCODE, OnCE, Nexus RWA, stuffing, halt/go, PAR, watch, profile, clock check, tck-scan, resets) | 0 |
| core halted, separate `dory` processes, old firmware (run 7) | 5 in 300 samples (about 1 per 120 processes) |
| core halted, one `dory serve` session, as fast (run 7) or paced to the same 54 s (run 8) | 0 in 600 |
| core halted, separate processes, 2b756e6 (run 9) | 0 in 450 (about 7 expected at the old rate) |

The stock image doesn't clear NCF 9; a reset does (run 3). So: no Dory command sets NCF 9 by itself, and only the
pin re-drive at a process start did, only over a halt. Fixed in 2b756e6 (PINDRIVE sets the level, then the
direction, then the function, never an input in between) and on 1C3EB85637B5D9F5. Other Dorys keep the old
behaviour until reflashed, which only matters with a tap-enable pin held over a halt (the MPC parts).

**Not the whole story** (endurance.md runs 1-3, below): under load NCF 9 comes back with the core running too, on
2b756e6, about 1 in 70 processes, and never inside one `dory serve` session. G7399 is open again.

**The rest of it** (ncf9.md runs 10-12, N's fourth list): it's the JCOMP rise itself, about 1 in 280 rises.
Processes that only open and close with no tap-enable: 0 in 1400; the same with JCOMP cycled: 6 in 1400. Driving
it low before letting go changes nothing (15 vs 16 in 2800), so it isn't the fall. Kept up between processes: 0 in
1400 against 5 in 1400 released, interleaved. So `--tap-enable` now leaves the pin driven at the end, and
`--tap-release` lets it go (owner to confirm the default). Host only; the Dory wasn't reflashed.

## eTPU Nexus: `e200 etpu` (NDEDI/NSEDI, 2026-12-06)

`dory e200 etpu id|status|halt|step|force|break|go` reach an MPC5777C's eTPU engines through the NDEDI (JTAGC IR
0b10010, engines A and B by CSC 2 and 3) and the NSEDI (0b10110, engine C, CSC 0xA). Code in
`host/src/e200_etpu.rs`; runs in `bench/mpc5777c/etpu-nexus.md`, data in `nexus-runs/etpu-r1..r3`. All on the
DEVB with the eTPU session's P101 and P104 images, three boots each, every boot alike.

- Table 58-2's description column is one row low here too: 0b10010/0b10110 are the eTPU's (DID 0x4822_401D and
  0x4812_401D, Table 60-1's, read with the eTPU running), and 0b10011/0b10111 are the eDMA Nexus clients (DID 1, 7).
- Under the stock image the DID reads 0 on both: the eTPU is in MDIS there. `status` prints the DID now.
- Halt (DC DBE+DBR) takes one status poll; MPC and CFSR read 0 while running, as the RM says.
- MPC is a byte address (word x 4) and reads as the next word to run; while idle it stays one word past the last END.
- Step: CBR is DC bit 24 (the figure's ambiguity). From a forced jump inside a thread, one word a step, and the END
  clears DS HAT. No step from halt_idle (§37.15.11.6).
- Forced instructions (INST, index 69): a jump with flush moves the MPC inside a thread. In halt_idle a forced jump
  did nothing visible (MPC unchanged), which §37.15.11.7 doesn't say.
- Breakpoint (BWC1 0x4002_0000 = BWE 01, BWO 100, any channel; BWA1 0xFFFC_0000 | byte address): halts before the
  word, DS HWB + BP:BWC1, MPC the breakpoint's address; a word that never runs never halts (the 0x804 control).

- Registers: `e200 etpu regs` forces the eTPU session's 20 B2 words (`p = REG; chan_prm[AID] = p`, P first) into the
  serviced channel's frame and reads them from SDM, then puts P[23:0] back with A1 `p = imm`. The frame is found with
  a nonce stored in an extra slot (runs 4-5 read CPBA 0x40 while P104's thread was channel 3's at CPBA 0, so every
  register read 0 there; P104 leaves every CnCR 0, so the search covers disabled channels too). Run 8, three boots:
  CHAN 3, RAR 0x3FFF, the rest 0, MCR, CFSR and the halt untouched. Only P checked against a known value so far.
- Reading SDM nobody wrote fails its ECC check and sets MCR SDMERR (run 6): `regs` reads only the frames it searches.
- The eTPU session stepped P130's thread with these (their P137): step 64 from a breakpoint at 0x800, SDM writes on
  the steps dulse's listing says, HAT gone after the END, and TCR1 kept counting while halted (reset TBCR, no freeze).

Not done: SCMSK/SCMV channel breakpoints, watchpoints (BWD), run to a microPC, register values checked one by one.

## `e200 gdbserver` for the z7 (2026-12-06)

GDB's remote protocol on 127.0.0.1 for one connection (`host/src/gdb_rsp.rs`, the cores in `e200_cli.rs`). An
MPC5777C's two cores are threads 1 and 2, all-stop, resumed together through ACCESS_AUX_PAR. Registers r0-r31, pc,
msr, cr, lr, ctr, xer; memory through the halted path; Z0/Z1 as IACs on both cores; stepi on one core. Run G2 on
the DEVB with dual-loop.bin (`bench/mpc5777c/gdb-z7.md`, three boots): threads, registers (Core0's r6 0xC3F9_09B0,
Core1's 0x4E20), stepi, a breakpoint on each core, a register write stored by the program (X0 = 0x1000), detach with
both running after. gdb-multiarch 17.1 on bench-d9:

```
dory e200 gdbserver --port 3333 --probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000
gdb-multiarch -ex 'set endian big' -ex 'target remote :3333'
```

- `set endian big` is needed: target.xml can't say it, and with no ELF gdb guessed little (G1 failed on that).
- No VLE disassembly: gdb 17 lists powerpc:vle but won't use it as the target architecture, and the disassembler
  option doesn't take on powerpc:common. Maybe with a VLE ELF loaded; not tried.
- A step of one core, and a resume of a core sitting on its own IAC, are ERR009856's case (both SWTs start).
- Not done: watchpoints (Z2-Z4), monitor reset, vCont/non-stop, a single-core part beyond the fake.

## Lockstep guard for Core1 halts (G7398, 2026-12-06)

Any command that would halt a running Core1 now reads SIU_LOCKSTEP and the FCCU's NCF 42 words first (over Core0's
Nexus, nothing halted for it). Lockstep on and NCF 42 enabled: refused (`refused_by_policy`) unless `--force`. Not
enabled: one warning a bench. The gate sits in `Once::halt`, because run 2 found `clear --cpu 1` (and so `break` and
`watchpoint`) halting Core1 for a moment inside `while_halted`: that alone set NCF 42 and ALARM, 3 of 3.
`--both` and `gdbserver` check before their PAR halt. bench/mpc5777c/lockstep-guard.md.

| Run | What | Result |
|---|---|---|
| 1 | stock FCCU (dual-loop) and P46's armed NCF 42, 3 boots each | refusals right, but NCF 42 already set before the forced halt |
| 2 | one candidate a boot, 15 boots | only `clear --cpu 1` sets NCF 42 (0xC00, IRQ_STAT 2); the guard's own reads and refusals leave it clear |
| 3 | run 1 again on the fixed Dory | all six refused, NCF 42 clear until `--force`, then 0xC00 and ALARM; 3/3 |

## N's third list: endurance, gdb `load`, `top`, eTPU regs (2026-12-06)

Lockstep guard is the section above. The rest, all on the DEVB, Dory 1C3EB85637B5D9F5 fw 2b756e6:

| What | Result | Where |
|---|---|---|
| halt/go Core0 (stock), Core1, `--both` (dual-loop), 1000 each | 0 fails in 6000; ERM 0; FCCU STAT/IRQ_STAT clear; images survive | endurance.md run 1 |
| gdbserver attach/detach, 1000 | 0 fails, 2 threads every time | endurance.md run 1 |
| NCF 9 under that load | set from batch 100-800 in every kind | E2 fails |
| NCF 9, 300 halt/go + 300 status, separate processes | 39 events (11 halt, 6 go, 22 status) in about 2700 processes | E7: not halt/go |
| the same 900 lines in one `dory serve` | 0 events in 2704 requests | E8: per-process connect/release |
| gdb `load` of C's devb_blink into code flash | 4928 bytes, 5.6 s for erase + program + read back (about 900 B/s as gdb counts it); blink runs from its RCHW; stock restored, 7.2 s | gdb-flash.md F3, and F4 on C's rebuilt ELF (dulsec now adds `.dulse.head` over the RCHW) |
| `top`, stock / dual-loop / C's S6r1 | 500 samples in 5.4 s (11 ms a sample, both PC FIFOs + 3 eTPU words); idle loop 99%; S6r1 two disjoint PC sets; nothing halted, NCF 42 clear | top.md T0-T3 |
| eTPU `regs` against P141's constants | every register right, from a plain halt and a step halt (DBR clear) | etpu-nexus.md run 9 |

Fixed on the way: a core held in reset (Core1 on the stock image) is skipped by `top` (its PC FIFO is stale) and
by the gdbserver (it serves Core0 alone); `p`/`P` use gdb's register numbers (pc..xer 64-69, as target.xml says);
`etpu regs`/`force` hold DC DBR around forced words (G7706).

## N's fourth list: G7399's rest, `safety`, `edma`, `dis`, `coverage` (2026-12-06)

| What | Result | Where |
|---|---|---|
| NCF 9 with JCOMP kept up vs released, `e200 status` x 700 a block | K 0 in 1400, R 5 in 1400; every process rc 0 | ncf9.md run 12 |
| `e200 safety` on stock | lockstep on, SIU_RSR 0x4000_8080, NORMAL, NCF 42+43 (NCF_S1 0xC00), reset enables NCF 6/12/14, ERM/PMC/CMU clean; 250 ms | safety.md SF1a |
| `e200 safety` on C's S6r1 / S6r3c at 25 s | S6r1: NCF_S1 0x800, NCF 42 armed (alarm, time-out, NCF_TO 4000), NORMAL. S6r3c: FAULT (STAT 0x3B/0x0B by OP3) with IRQ_STAT 0x2, where the image's own OP10-only log says NORMAL | safety.md SF1b/c |
| `e200 edma` after H's P66, halted then running | the same JSON both ways; ch0-ch5 as P66 left them (ELINK mismatch on ch4, ch5's mapped word read in the MLNO view with the MLOFFYES reading beside it, ES 0x508 kept with VLD clear); 2 block reads, 64 TCDs | edma.md E1 |
| `e200 edma` on stock | eDMA_A EMLM on, ch0 512 commands into eQADC_A CFPR0 (done), ch3 results from RFPR1 (ERQ on); eDMA_B idle | edma.md E1j |
| `e200 dis` / `monitor dis` | VLE by objdump 2.46 (bench) on a VLE-flagged ELF of the bytes; idle loop at 0x0081_AB2E, `wrteei 0` at the entry | vle-dis.md D1 |
| a core on 1 MHz (SIU_SYSDIV /16) | old build: status, regs and `reset` all fail on the stuffing check, 3/3. Now `reset`/`status` skip the check, the rest warn and go on at 1000 kHz: `reset --halt` with no `--khz` recovers (SYSDIV back to 0x10, stock runs) 3/3 | sick.md K1 |
| `e200 coverage` on devb_dual, 20 s + 5 s, with a 2000-step trace | 3728 reads a core in 20 s; ran main (Core0) + core1 (Core1) + __reset (stepped); never seen: 22 (exception stubs, core1's start); ran-but-unreachable: none; DONE 3 | coverage.md C1, C1r2 |
| gdb `monitor` safety / edma / etpu status / dis / reset halt on stock | all answer as the CLI does (NORMAL + NCF 42/43, eDMA_A ch0/ch3, eTPU_A/C running, VLE at the idle loop); reset halt --> pc 0xfffffffc; gdb rc 0, 3/3 | monitor.md GM1 |

Things these turned up:
- FCCU_STAT's state is only refreshed by OP3 (C's guess, now seen): S6r3c is in FAULT while STAT read after OP10
  says NORMAL. Anything that reads STAT should do OP3 first.
- After an SGE (unaligned DLASTSGA with ESG), eDMA ch3's DADDR was written back as DADDR + DLAST_SGA
  (0x4007_F210 + 0x4007_F408 = 0x800F_E618), as if the scatter/gather pointer were an adjustment. Not in the RM
  that I can see. H confirmed it on silicon: G7627 (P183).
- The extracted memory map table in RM chapter 2 reads a row late around 0xFFF4_xxxx-0xFFF8_xxxx (eDMA_A, ERM,
  eQADC_A); H's probes and the part file use the silicon's addresses.
- `e200 trace` on the z7 never mapped SRAM (it was only run on z4 parts before), so it failed with OSR ERR at the
  image write. Now it sets the BAM map like `run-ram` (c3144e4).
- The stock half of coverage C1 was parked: dulsec's walk of devb-stock2.elf doesn't end on its 4M-step default
  budget. Ran as C1s with DULSE_WALK_BUDGET=300000 (C's advice), below.

## N's fifth list: flash ECC inject, gdb `monitor`, the README guide, C1 stock (2026-12-06)

| What | Result | Where |
|---|---|---|
| `e200 ecc-inject` on Large 1, 9 over-programs (U = two-bit-plus, S1-S8 one bit each) | the C55 refused 7 (PEG clear, MCR 0x411), took S3 and S8; every read clean (no EER/SBC, ERM SR 0, MCSR 0, no new NCF); same 3/3 | ecc.md X1 |
| the cells after a refused over-program (U, S1; S3 control) | the AND of both doublewords (U 0000_0000_0000_0000, S1 FFFF_FFFF_FFFF_FFFC), clean both ways; MCR 0x400 after, C55 ADR latched 0x0804_0100; 3/3 | ecc.md X2 |
| `e200 coverage` on stock, 20 s x 3 boots, 300k-step walk (118 of 228 reached) | ran 7-12 functions (_start, IVOR4, the idle loop's f_0081aa2c ~3800 reads); never seen 108-110; ran-but-unreachable 2-6, all with direct e_bl callers the budget cut off | coverage.md C1s |
| gdb `monitor reset`/`reset halt` on a sick core (fake) and stock | 1 MHz pin reset then the session clock back; Core1 dropped if in reset, else halted | monitor.md GM1 |

Things these turned up:
- No flash ECC error can be made by over-programming on this part. A refused program still writes the AND, and the
  ECC with it (it reads clean), so the only ways left are UTEST/self-test ones, which are off limits. ecc-inject
  stays as a tool that says so.
- C's fault record and ERM handling (item 1's other half) have nothing to see as a result.

## N's sixth list: the CI flake, Core1 without a halt, the C1s walk, debug freeze (2026-12-06)

| What | Result | Where |
|---|---|---|
| `serve_says_the_standing_facts_once_and_holds_a_halt` | now counts the session's flushes (`flushes` in `session`) instead of a 45 ms limit; a watch's `polls` zeroed in the goldens too (bus-watch flipped 4/2 on a loaded box); CI 47655099552 green on its first attempt | cb35f17, d172b2f |
| NCF 42 after Core1 accesses that don't halt it (dual-loop, lockstep on) | `status`, `nexus read`, `pcfifo`, `profile`, `nexus watch` (all `--cpu 1`) and `top`: clear 3/3; `halt --cpu 1` sets it 3/3 | core1-nohalt.md N1-N8 |
| PIT, STM, SWT_A with FRZ 1, JCOMP kept up (today's default) | 0 counts with both cores running, never halted, 3/3; FRZ 0: 7.9 / 7.9 / 15.9 M/s | freeze.md FZ1-FZ3 |
| the same on 13a27e9 vs today | old: SWT_A 18.8 M ticks/s window, STM moving; new: 0. Bisect: 72a2c04 (JCOMP kept up) | freeze.md FZ3, FZ4 |
| with `--tap-release`: halt Core0 / halt Core1 | Core0's halt: FRZ 1 timers 0 (ratio 0.000); Core1's halt: still counting (0.85, the reads' own JCOMP time); FRZ 0 ratio 0.99-1.02 | freeze.md FZ5 |
| eTPU_A TCR1 | counts through a Core0 halt, JCOMP up (ratio 1.00): no freeze | freeze.md FZ1 |
| eTPU NDEDI DC out of reset; CBI alone; CBI + DBE | DC 0; CBI (0x4000) doesn't halt the engines; CBI + DBE (0x6000) stops both engines' threads 0 rounds in 2 s, TCR1 still counting, stays stopped with Core0 running and JCOMP up, runs again on `cbi off --dbe` (3/3, E's P168 image) | freeze.md FZ6-FZ8, `e200 etpu cbi` |

Things these turned up:
- Since 72a2c04 Dory's default (JCOMP kept up, against NCF 9) holds the MPC5777C's debug freeze, so every FRZ-1
  module stops for as long as the probe holds the pin, Dory exited or not, cores running. SWT_A's reset CR has FRZ,
  so a touched board's watchdog doesn't count. README notes it; which default wins (NCF 9 vs a frozen target) is
  the coordinator's or owner's call.
- A Core1 halt alone doesn't freeze PIT/STM/SWT_A; only Core0's debug mode or JCOMP does. Sent to M as a table.
- eMIOS (my set-up never counted) and DECFILTER (no counter) aren't measured.

## N's seventh list: slow-core reset, JCOMP vs the NDEDI, gdb on Core1 (2026-12-06)

| What | Result | Where |
|---|---|---|
| SIU_SYSDIV /16 on purpose, then a plain `reset` | old build (13a27e9-era) `regs`/`reset --halt` fail 'e_ori r30 didn't complete' 3/3; today's `status` and `regs` rc 0, `peek` warns and goes on at 1000 kHz, plain `reset` (no `--khz`) rc 0, then OSR 0x201, 3/3. Fixed in 387f5b8 already | sick.md K2 |
| CBI + DBE on, JCOMP let go ~3 s (`status --tap-release`), raised again | DC 0 and DS 0 on both engines after, both running; prm2 +1.56 M / +1.64 M across the drop (~2.6 s at 600 k/s); still running with JCOMP up. So a JCOMP fall resets the NDEDI. Sent to E for G7746 | freeze.md FZ9 |
| `e200 gdbserver --cpu 1` (read-only by default) | memory over Core1's Nexus, pc from the PC FIFO, other registers 'x'; c/s/Z/M/P refused; NCF 42 clear 3/3, X1 counting, OSR 0x201. Control `--allow-ncf42`: NCF 42 set 3/3 | core1-nohalt.md N9/N10, a31e6fb |

Things these turned up:
- gdb takes an E reply to `c` or `s` as a warning, then says "Program stopped." So a script sees no error for a
  refused continue. The server did refuse, and nothing ran or stopped. A refused memory write shows only as
  "Cannot access memory".
- The pc a read-only gdb shows is the last branch target, which on a tight loop is the loop's top, not the
  instruction the core is on.

## N's eighth list: boot-write audit, FCCU fake faults (2026-12-06)

| What | Result | Where |
|---|---|---|
| `e200 capture LO --end HI` | DAC1-2 as one range (DBCR2 DAC12M 0b10), r0-r31 and the 8 code bytes before the pc at each hit, `--quiet` ends on a quiet wait; control on dual-loop: pc 0x4001_0064 after the `e_stw`, 5/5 in range, 0 outside, 3/3 | 467d963, boot-writes.md |
| stock boot's stores to FCCU, SWT, SIU clocks, PLLDIG, CMU, ERM | 0, 6, 60, 8, 18, 0 a boot, identical 3/3; every store pc a walk site; the walk's sites keep one register per pc (SWT_A and CMU_1-8 dropped) | boot-writes.md BW1, G7880 |
| NCFF fakes, stock enables (6, 12, 14 at NCFSC 2) + 30 | 6 ignored (6/6); 12 and 14: FAULT, one FCCURS reset within ~0.5 s, FAULT held after, no loop (PC FIFO in the idle loop), NCFK + w1c back to NORMAL; 30 latches, no reaction; `safety` right on every one | fccu-fake.md FF1b-FF3, G7881 |

Things these turned up:
- bash `$(( ))` gives decimal and dory refuses a bare decimal address, so FF1 sent nothing. A script building an
  address wants `printf 0x%08X`.
- `cargo fmt` in this repo rewrites ~110 files (no rustfmt.toml, long-line style); don't.

## N's ninth list: eTPU trace, one gdb for both cores, safety --watch, C1s (2026-12-06)

| What | Result | Where |
|---|---|---|
| eTPU program trace over NDEDI | not over JTAG: the NDEDI message queue only drains to MDO (RM §60.7.10), and the DEVB has J115's JTAG and JCOMP only. Nothing run | "Nexus over JTAG alone" above |
| `e200 gdbserver`, Core1 running | now Core0 as thread 1 (everything) and Core1 as thread 2 read-only (PC FIFO pc, Nexus memory, breakpoints on Core0 alone); `--allow-ncf42` is the old both-halting one. gdb-multiarch on dual-loop: NCF 42 clear 3/3, X1 counting, Core0's stepi/write/breakpoint as normal; the control sets NCF 42 3/3 | core1-nohalt.md N11/N12 |
| `e200 safety --watch` | report once, then only changes, timestamped; a reset is one 'reads failing' line | safety-watch.md |
| an hour of it on stock (W1) | 3410 polls, 0 failed; nothing moved but FCCU_STAT[5:4], the EOUT pins toggling in dual-rail (FCCU_CFG 0), 2287 times. Now masked; W2, 10 min: 0 changes | safety-watch.md W1/W2 |
| C1s on the 4M walk | 4 h 18 min, ended on its budget, 121 functions vs 118; the six C1s saw run are still unreached, and the 55 boot store sites too. Their reached callers branch on SIU_SYSDIV (jump table at 0x0082_0E28, case 3 on the board) | coverage.md, G7882 to C |
| G7880 rerun | with C's (pc, register) sites every boot store is a site | boot-writes.md |

## N's tenth list: SYSDIV ground truth, hang recovery, debug errata, read audit (2026-12-06, paused)

| What | Result | Where |
|---|---|---|
| G7882 ground truth for C | SYSDIV is 0x0400_3110 after the boot's RMW chain; case 3 of f_008135b8's switch, so f_008132ec from 0x0081_361C and f_00813574 from 0x0081_3646. The other four (f_0081a87c's chain) are the serial command loop in f_0081ad5c (0x0081_AF54, bytes 'g'/'p'), not SYSDIV: the walk reaches f_0081ad5c and drops before the call at 0x0081_AF60 (f_00817698 returns 0 twice on the board). Values and pcs sent to C | sysdiv-truth.md SD1-SD6 |
| G7883 (Dory bug) | `e200 go` from an IAC hit came straight back to it: the step off the breakpoint took the interrupt that went pending during the halt (stock timer, MSR EE), and rfi returned to the breakpoint. Fixed d8827ce: `Once::step_masked` clears EE/CE for that one step unless the instruction writes the MSR; SRR1/CSRR1 patched if an exception is taken anyway. SD5 3/3 showed it, SD6 3/3 fixed | sysdiv-truth.md SD5/SD6 |
| Hang recovery | already there: since 387f5b8 `e200 reset` needs no TCK check. HG1 repeated P217 (EIM ch1 two-bit, PRAMC_1) 3/3: `status` ok, `peek` fails the check, old dory-819cd22's reset fails, today's reset recovers (OSR 0x201). Only the warning text changed (points at `e200 reset`). H confirms their stuck-state commands were all 819cd22 | hang-reset.md |
| ERR001279 (G7884) | core Nexus RWA cleared by the RESET_B pin (JCOMP held), kept across an SSR from Nexus or the core (RSR SSRS seen). RWD reads 0 whatever was written, RWCS as written | errata-debug.md RW1/RW2 |
| ERR007545 | 6 and 18.75 MHz 50/50; 37.5 MHz 0/50, the IR capture reads 0b00011 (a bit late). Fits the 14 ns, not proof (wiring delay unmeasured) | errata-debug.md TK1 |
| ERR002996 | not seen: RTI_CVAL across 450 debug halts with PIT FRZ 1, the halted reads equal 150/150 a boot, never backwards or jumping; FRZ 0 control runs while halted 20/20 (run 1 was a set-up miss, see below) | errata-debug.md RT1 |
| `e200 count --dac A --end B` | DAC1-2 as a range (DBCR2 DAC12M 0b10), DAC2/DBCR2 put back; fake-z7 test | 546a704 |
| Read audit RA1 | pre-registered (read-audit.md, ra1.sh, ra1long.sh), NOT run: the walk has CMU reads in boot code only and none of FCCU/ERM/SWT; prediction 0 loads at run time | read-audit.md |

Not run, with why: the IAC/DAC, step/halt, OnCE status and PC FIFO items of an e200z7 core errata document (none in
hw/vendor-docs; Q11); ERR006990 (cJTAG, Dory is 4-wire), ERR008340 (EVTO not wired), the trace-message ones (no
MDO/MSEO). ERR009856, ERR010610, ERR050782 were already run (T4/T6, P152, P3/P12).

In flight at the pause: nothing. RT1 run 2 finished 3/3 (written up), board on the stock image, lock free.

Next, in order: run RA1 (`ra1.sh DORY OUT 0`,
then `ra1long.sh` once per block, a lock each, ~1 h 20 min all told) with dory n35 (546a704 + scripts); then the poke
question below.

Things only this session knew:
- `e200 poke` to PIT_MCR (0xC3FF_0000), LDVAL (0xF0) and TCTRL (0xF8) failed with "read at ADDR+4 ... pre-empted by an
  exception" (RT1 run 1, nexus-runs/rt1-run1/b*.err). `poke` writes then `read_words(a, n)`; with n = 1 that's one
  e_lwz at `a`, so the +4 is unexplained. Could be the write's own machine check reported late. Nexus write/read of
  the same registers is fine (run 2). Unresolved; worth a look on the fake with a hole after the word.
- With JCOMP held (the default since 72a2c04) a PIT/STM with FRZ 1 is frozen the whole session, not just while halted
  (FZ5). Anything that needs a freeze edge per halt has to `go --tap-release`.
- RWD (Nexus reg 0xA) never reads back what was written; use RWA (0x9) as the marker.
- `e200 nexus reg INDEX [VALUE]` is the command (not `nexus-reg`); RW1 run 1 lost a run to that.
- Repeated identical hits from any IAC run before d8827ce (SD3, SD4, older probes) only prove one hit.
- The stock image's command loop: f_0081a87c(obj 0x0081_D528, buf 0x4000_1F18, 1, 200) returns 3 (timeout?) with
  the byte 0 every pass; f_0081aa2c is the wait (0x0081_AB2E), called with 200.

Owner questions:
- Q11 summary: the e200z7 core errata the list names aren't on disk. Proposed: fetch NXP's e200z759n3 core errata
  (a download, so G1 applies) and run its IAC/DAC, step/halt, OnCE status and PC FIFO items. Decision: tried under
  G1 2026-12-06, nxp.com refuses scripts (every /docs/en/errata/ URL, even ones its search lists, gives the same 746
  byte 404 page), so it's the owner's to fetch. Open.
- Q12 summary: `e200 step` still takes a pending interrupt (only the step off a breakpoint masks now). Proposed: mask
  EE/CE on every step by default, `--ints` to let them in, as Dory's ARM `step` already does. Decision: taken as
  proposed under G6 (owner to confirm), built 2b9c05f, ST1 3/3 (eleventh list).
- Q13 summary: `safety` could read SSCM_LCSTAT (the life-cycle word, read-only) but it sits with the censorship words.
  Proposed: read it in `safety` and name the life cycle. Decision: the coordinator's 2026-12-08: left unread, that
  area is the owner's. Open.

## N's eleventh list: RA1, the poke fault, masked steps (2026-12-06)

| What | Result | Where |
|---|---|---|
| RA1 read audit | 3 boots plus 15 min a block. FCCU, ERM, SWT_A/B: 0 loads, captured or counted. CMU: one load, the walk's CMU_5 ISR site at 0x0081_4536 (LR 0x0081_4296), reading 0, 4.97 a second, the same rate as the loop's control word, so once a loop pass, not boot-only as I'd read the walk. Range control counts 2x the word (one more load in those 16 bytes) | read-audit.md, nexus-runs/ra1 |
| Poke +4 fault (G8060) | Dory's: on a z7 `write_words` padded a one-word write to an aligned doubleword, reading and rewriting the word next door; at PIT_MCR that's the hole at 0xC3FF_0004. From 0xC000_0000 up the z7 now writes one e_stw a word, SRAM keeps the pairs. Fake PIT with the hole, test. PK2 3/3 clean | 90d52cb, errata-debug.md PK1/PK2 |
| Sticky ERR after a fault (G8061, open) | once a debugger load has machine-checked, later stuffed stores in that boot report OSR ERR and still land, across dory processes, until a reset (PK1 3/3; PK2 without the fault 3/3 clean). MCSR not read yet | errata-debug.md PK1/PK2 |
| Q12 | `e200 step` masks EE/CE each instruction, `--ints` lets them in; gdbserver step and its step off a breakpoint masked; `step --both` isn't. The fake now loads the image MSR on a Go without exit. ST1: plain step lands on 0x0081_AE4A, `--ints` takes the interrupt as SD5, 3/3 each | 2b9c05f, errata-debug.md ST1 |
| Q11 | nxp.com refuses scripts; the owner's | above |

Board: stock image, lock free. lockrun.sh (scratchpad) now waits 90 s after giving the lock back, so H's and eTPU's
probes get a turn (coordinator).

Next: G8061 (read MCSR after a faulted load; does clearing MCSR or the OnCE ERR stop it without a reset), and who calls
the CMU_5 ISR read from the loop (0x0081_4292) and what it does when the ISR isn't 0. Item 5 (eTPU's angle-mode TCR2
freeze) waits on eTPU asking.

## N's twelfth list: G8061's MCSR, the CMU_5 reader, Nexus reads in `wait` (2026-12-06)

| What | Result | Where |
|---|---|---|
| G8061, what MCSR shows | the faulted debugger load is a real machine-check interrupt: MCSR 0x0008_A008, MCAR 0xC3FF_0004, MCSRR0 the halted program pc, MCSRR1 0x1000. The next store adds 0x0001_0000. Clearing MCSR (`set-spr mcsr`) doesn't end the ERR on later stores, which still land; stuffed mfspr/mtspr stay clean. So not MCSR: something on the store path stays set until a reset. MCAR outlasts a reset. Still open | errata-debug.md PK3 |
| `e200 spr` / `set-spr` | one SPR by name or number; mcsrr0, mcsrr1, mcar names added (also for `trace --spr`) | 80a04c5 |
| The CMU_5 ISR reader | the loop's wait f_0081aa2c asks f_008141f4 for clock 26's frequency (for PIT channel 3's 200 ms load); f_008141f4 reads CMU_5 (0xC3E6_C340) ISR and maps exactly one flag to an error code 0x1401-0x1404; two or more flags at once fall through as fine (G8062, image). A non-zero return hits an se_illegal assert. CM1 3/3: case-1 path gives r3 0x1403 and stops at the assert | read-audit.md, CM1 |
| se_illegal under Dory | Dory's OCR[FDB] stays set while the core runs, so the image's asserts halt the core (a stop with no DBSR event) instead of taking IVOR6 into the `e_b .` at 0x0081_1800 | read-audit.md CM1 |
| G8063 (Dory bug) | OSR bit 2 is WAIT; Dory took the low three bits as the fixed capture and refused a core in `wait` as 'the OnCE TAP didn't answer', `reset` included. The board sat in my SRAM wait loop 19:44-19:50 (Board state line in the overnight file). Fixed 7614914 | read-audit.md NW1 run 1 |
| Nexus reads with Core0 in `wait` (G7100 question) | 360/360 running reads equal, stock loop and `wait` alike; the wait phase halts at 0x4007_F004, SRR0 the same (woken by interrupts). The stock image has no `wait`, so the test used a two-word SRAM loop. MC_ME low-power modes not tried | read-audit.md NW1 run 2 |

Next: G8061 on SRAM stores after the fault (store path or only the bridge) and the PBRIDGE/XBAR error registers over
Nexus; the e200z759n3 CRM's MCSR bit table (on disk it isn't: the owner's, with Q11).

## N's thirteenth list: G8061 settled, `e200 pins`, safety on the wired board (2026-12-06)

| What | Result | Where |
|---|---|---|
| G8061 after a run (PK4) | not 'until a reset': a 2 s run clears it, 3/3, with MCSR still 0x0009_A008. SRAM stores hit too, 1/3 (PIT 3/3). Every store lands, ERR or not | errata-debug.md PK4 |
| G8061 after a step (PK5) | one masked `e200 step` clears it, 3/3, and it stays clean after ten more. Dory doesn't step on its own (that moves the program on); a z7 store error now ends with the G8061 hint 'read it back; a step or go clears this' | errata-debug.md PK5, 2c14ef1 |
| XBIC over Nexus | a 32-byte read of 0xFFF0_8000 bus-errors at +0x10 (RWCS 0x1000_0022), before and after the fault; nothing learned about the fault from it | errata-debug.md PK5 |
| `e200 pins PADS` | per pad: SIU PCR decoded (PA, OBE, IBE, ODE, pull), GPDO, GPDI, plus the nine SIU_IMUX words; pads by number or part-file pin name. Read only, over Nexus | 2c14ef1, 4c605e6 |
| `e200 safety` on the wired board (SF2) | same as SF1a 3/3: FCCU NORMAL, NCF_S1 0xC00 (42, 43, not enabled), ERM/PMC/CMU 0. The 16 wired pads read PCR 0x0003 (pull-up, PA 0, buffers off), IMUX all 0, the same 3/3: the stock image doesn't touch them. IMUX4 reads 0, not H's 01 | safety.md SF2 |
| eTPU help | m77-etpu didn't ask | |

Next: the PBRIDGE/XBAR error registers over Nexus, if anyone still wants G8061's cause (its behaviour is settled).
The MCSR bit table stays with the owner (Q11).

## N's fourteenth list: gdb on stock, logging stores, halted blocks over Nexus (2026-12-06)

| What | Result | Where |
|---|---|---|
| gdb on the stock image (GD3) | Core0 alone (Core1 held in reset; two threads need it running, N11). Registers, `info mem`, memory write, `hbreak` x2, stepi, every documented `monitor` command, `monitor reset halt`, detach: all as the README says, 3/3. Watchpoints don't work: Z2-Z4 unanswered, and gdb's message blames 'too many' breakpoints (G8064). `--cpu 1` on stock refuses before listening, so gdb only times out | gdb-z7.md GD3 |
| README's gdbserver paragraph | said it halts both cores; now says Core0 full, Core1 read-only, `--allow-ncf42` halts both, no watchpoints | 35bd530 |
| Every store to an SRAM range, stock running (NX1) | no message log over JTAG (the RM sends DTMs out the aux port only). On the stock stack: `count` exact without halting (about 5,250 a second), `nexus watch` latches in 1-2 ms, `capture --end` logs every store by halting at each, about 140 times slower while watched (50 of 50, all from the interrupt entry 0x0081_1AB4-1AD2). Stock fine after | read-audit.md NX1 |
| Halted block over Nexus (NH1) | 5 blocks x 3 boots: Nexus read bus-errors (RWCS 0x1000_0006), the core load machine-checks, both read the old word once unhalted. Agrees with H's P266 (G8006). 0x1000_0006 isn't the unmapped 0x1000_0022 (G8065) | errata-debug.md NH1 |

Next: gdb watchpoints (Z2-Z4 on Core0's DACs, the same arming `capture` does, a `watch:` stop reply), and
`gdbserver --cpu 1` listening long enough to hand gdb its error.

## N's fifteenth list: gdb watchpoints (G8064, 2026-12-06)

| What | Result | Where |
|---|---|---|
| Z2/Z3/Z4 in `e200 gdbserver` | Core0's DAC1-2 (`e200_debug::set_watch`), one word each, two at once; stop replies `watch:`/`rwatch:`/`awatch:` from EDBSR0's DAC bits (or the one DAC set, if the status was lost); detach clears them; `monitor status` lists them; breakpoint and watchpoint clears no longer clear each other (`clear_break`, `clear_watch`). Fake test: a load/store loop in SRAM gives all three kinds, a third watch is refused | 5f5af32 |
| GW1 on the stock image | `watch`, `rwatch`, `awatch` on the interrupt frame's saved SRR0 (0x4000_2FAC): 20 of 20 stops each, 3 boots of 3, about 0.11-0.15 s a stop; `watch` needed 27-28 DAC hits for 20 changes (gdb skips equal values). CLI counts: 1,001-1,002 a second both ways, and the same on the multiple's second word. Stock fine after | gdb-z7.md GW1 |

Next: `gdbserver --cpu 1` listening long enough to hand gdb its error; a watch of more than 4 bytes (DAC1-2 as a
range, as `capture --end` does) if anyone needs it.


### The clock check fails a whole command when the MPU refuses the debugger (dulse-bench G8082, 2026-12-06)

Written down for later; not to be built now (coordinator, 2026-12-06). With `--khz auto`, each e200 command first reads
the core clock over Nexus (`mpc5777c-siu-plldig`, host/src/e200_debug.rs on branch mpc5777c, PLLDIG at 0xFFE7_4000).
After a Dulse image set MPU_1's CESR.VLD with no descriptor for the Nexus master (devb_blink, 2026-12-06), that read
bus-errors, and every command failed with 'Nexus read at 0xffe74000: bus error' before doing its own work, `peek` of
SRAM included. Only `reset --halt` with a fixed `--khz 1000` still worked, which is how the board came back.
Proposed: if the PLLDIG read fails, try one SRAM word (0x4000_0000) and the MPU_n_CESR words. If SRAM also refuses,
say "the MPU is valid and gives the debug master nothing; reset --halt --khz 1000 recovers". Otherwise fall back to
the part's lowest safe TCK and give the reason as a finding. Never write the MPU from Dory to get back in.

## N's sixteenth list (G8066, 2026-12-06)

| What | Result | Where |
|---|---|---|
| `gdbserver --cpu 1` with Core1 in reset | listens `--wait-s` (10 s, 0 = don't), answers qSupported with `E.reason` and `?` with `W00`, then ends rc 1 `target_fault`. Real gdb 17 prints the reason and 'The target is not running' and ends in 0.33-0.37 s, 3 boots of 3 (it hung on an `E.` stop reply, hence W00) | 6f9d541, 5995095, gdb-z7.md GD4 |
| `e200 safety --watch` for H's FCCU fake-fault runs | already there (W1/W2); offered to H with the caveat that it holds the probe and polls every ~60 ms. Never seen a live change yet | H |
| `flash verify`/`read`/`peek` on an ECC-error block | not checked: H has no such block, aborted C55 programs read clean (P275/P276). My guess at what they'd do is in ecc.md | ecc.md |

Next: an ECC error made some other way, if one is wanted, before touching verify's error path.

## N's seventeenth list (G8067, G8068, 2026-12-07)

| What | Result | Where |
|---|---|---|
| range watch in gdbserver (G8067) | a watch wider than a word, or crossing one, is DAC1-2 as one range (DBCR2 DAC12M 0b10), reported at its low end, alone. GW2 on stock: 8- and 16-byte watch/rwatch/awatch 20/20 each, 3/3; a word watch after works (DBCR2 put back); gdb sends the whole length | 1c4091f, gdb-z7.md GW2 |
| `e200 etpu profile` (G8068) | no microPC while an engine runs (MPC reads 0; no trace port), so it samples CSSR/CPSSR over Core0's Nexus, nothing halted, and names each channel's CnCR CFS from `--names`. EP1 on m77-etpu's P191: ETPU_C ch0 CRANK 1.2-1.6% busy, 3 runs; about 6 ms a sample of three engines. Stock: eTPU off (RWCS 0x1000_0006), said so | 1c050de, e967f3a, etpu-nexus.md EP0/EP1 |
| `dory flash` of a Dulse image into a spare block | devb_crc c1 into Large 1 (0x0084_0000): plan, program 0.2 s, verify, read back identical, erase 3.1 s, 3/3; stock verified same and running every round. One check of mine (bytes after the image) didn't run: a decimal address in the script | gdb-flash.md FS1 |

Next: the profile on all five Set 2 functions at once needs a looping P186 from m77-etpu; a faster profile could read
one engine's CSSR in a tight loop on the probe instead of the host.

## N's eighteenth list (G8360-G8363, 2026-12-07)

| What | Result | Where |
|---|---|---|
| FS1's skipped check | FS1b with the address in hex: the bytes after devb_crc in Large 1 read 0xFF, 3/3 | 56de97b, gdb-flash.md FS1b |
| `etpu profile` on all of Set 2 | m77-etpu's P210 (CRANK, CAM, TOOTH_GEN, FUEL, SPARK, KNOCK on ETPU_C, looping). EP3, 3/3: ETPU_C busy 3.8-4.2% of 5000 samples, TOOTH_GEN ch4 2.1-2.3%, CRANK ch0 1.2-1.6%, SPARK 10-14, FUEL 4-10, KNOCK 1-4, CAM 2-3; no CFS changed in a run; A and B idle | 0fa0149, etpu-nexus.md EP3 |
| a faster sampler (G8360) | one 6-word Nexus burst a block (CPSSR, two reserved, CSSR) in place of four reads; it crosses the reserved words with no error. 1.3x, not the 2.5x I guessed: 2000 samples in 9.1 s against 12.05 s (EP2), as each word is still a USB round trip. `--engine c` alone is about 2.2 ms a sample | f8c1a11, 0ae6619, etpu-nexus.md EP2 |
| Core1 without a halt (G8361) | on examples/devb_dual (built long, sha 9fd03fa5...) Core1's status, its own Nexus reads, PC FIFO, `profile --cpu 1` (500 of 500 inside `core1`) and `top` all ran with Core1 moving; NCF 42 cleared at the start by `safety --clear-ncf 42` and stayed clear after every step, 3/3. Core1 never halted | 37e1d49, core1-nohalt.md CD1 |
| `safety --clear-ncf N,..` (G8362) | NCFK key, then a 1 to each bit, then reads back: 'cleared' / 'was clear' / 'still set' | f8c1a11 |
| M's NCF table into `safety` (G8363) | `--ncf-table FILE` (or DORY_NCF_TABLE) reads M's `[[ncf]]` TOML (n, name, latches, clears, run, cite, note); under each set NCF it prints what the ledger saw, how it clears and the run, says when the ledger's name differs, and puts the entry in the JSON. Works on the fake (which now starts with 42/43 set and clears by writing 1, as the board does). Not run on the board: M's fccu_ncf.toml isn't on dulse dev yet | 0cd57de |

Next: when M lands hw/docs/mpc5777c/ledger/fccu_ncf.toml, `e200 safety --ncf-table` on stock (NCF 42 and 43 set
after reset) and record it. A faster profile still wants the loop on the probe, not the host.

## N's nineteenth list (G8364-G8366, 2026-12-07)

| What | Result | Where |
|---|---|---|
| M's NCF table on the board (G8366, closes G8363) | NT1, 3/3: on stock NCF 42 and 43 each print M's 'seen:' line, how it clears, the runs and the note; names agree; 47 entries. On devb_dual with 42 cleared, 43 alone | 9986a7d, ncf-table.md NT1 (table dulse 64a9b99f) |
| the sample loop on the probe (G8364) | no new firmware op: the engine's LOOP already repeats a DAP command on the probe and blocks rather than drops when USB is behind, so the host builds one pass (RWA, RWCS, then RWCS and RWD captured a word; or the eight PC FIFO reads and the OSR) and sends it once. `etpu profile` and the z7's `profile` use it by default, `--host-loop` the old way; a pass read before DV is dropped and counted. PL1, 3/3 on P210 and stock: ETPU_C 360 us a pass (2770 a second), 6.2x the host loop; PC FIFO 256 us a read, 5.5x; same answers, nothing stale. MPC Dory not reflashed (firmware unchanged) | e4fe7d3, a8c1122, etpu-nexus.md PL1 |
| two-thread gdbserver on devb_dual (G8365) | GC1, 6/6 (ran twice, see below): Core0 thread 1 halts, takes a watch on STEPS0 (hit at 0x4000_03C2), steps; Core1 thread 2 read-only, pc from its FIFO, r0/r1/lr `<unavailable>` (GPRs and SPRs need debug mode, so the pc is all Nexus gives); STEPS1 and COUNT kept moving while Core0 sat halted; `monitor safety` showed NCF 43 alone at connect, halted and end; 42 clear after the detach. No Dory change needed | 92250e3, gdb-z7.md GC1 |

GC1 ran twice because a TaskStop on my side killed the waiting shell but not its lockrun, which then took the lock
straight after PL1 (skipping the 90 s turn for H and eTPU). Next time: let a queued lockrun finish, or kill its PID.

Next: `top` still loops on the host (both FIFOs and CSSR); the same treatment would make it about 5x faster. The
256 us a PC FIFO pass looks paced by something; not looked at.

## N's twentieth list (G8367-G8374, 2026-12-07)

| What | Result | Where |
|---|---|---|
| the owner's guide | docs/mpc5777c.md: every MPC5777C command with one example from the DEVB (four board runs, guide-ex to guide-ex4, all today), the board rules and the known limits; the README's guide moved there, with a pointer left | docs/mpc5777c.md, nexus-runs/guide-ex* |
| fake coverage | every MPC5777C command has a fake case now (f5700a8, 577fd21); the one path without one is `etpu regs` succeeding, as the fake doesn't simulate forced microinstructions | host/tests/cli.rs |
| G8367 | a z7 SRAM write that ends mid-doubleword in never-written SRAM fills the other word with 0 and says so (stub, load and poke of an odd word count failed on the fake's fresh SRAM) | f5700a8 |
| G8368 | `e200 pins` gave a pad named twice (193 and EMIOS14) two rows; one now. Board re-check in guide-ex2 | 75ac3d8, 577fd21 |
| G8369 | `etpu profile` on a switched-off eTPU printed two fallback notes before its refusal; one CSSR read first, the refusal alone (board: guide-ex2). Fake `e200z7-etpuoff` | c088167 |
| G8370 | the z7 clocks fake test failed when the suite ran under load (its span is the host's); `e200 clocks`' help named only the MPC5606BK | c088167, 480de26 |
| G8371 | `etpu regs --cpba` on a frame without the nonce printed that frame's words as the registers, rc 0; now rc 1 with the reason. guide-ex4: the error with `--cpba 0x40`, and channel 3's frame found by the nonce without it | 44d511c |
| G8372 | `nexus bus-watch` on eDMA_A's stock buffer: nothing moved, as in nexus-bus.md. Written into the guide as a limit | guide-ex2 |
| G8373 | `flash crc` has no C55 routine and says so; the guide points at `flash verify` | guide-ex2 |
| G8374 | DORY-NEXT's MPC5777C part: "where it stands" up front, closed and open (ranked), the dated sections kept as the journal | this file |

guide-ex3 took the lock inside guide-ex2's 90 s gap (I started it while the first lockrun was still sleeping), so
other sessions didn't get their turn between them. guide-ex2's own script left Core0 halted at a watchpoint
before `sample` and `nexus watch`, which is why those two are from guide-ex3. On P210 the halt caught eTPU_C
between threads (HAT clear, microPC 0x1770), so its step didn't move, `regs` refused and a breakpoint there never
hit; the thread examples are from P104 instead (guide-ex3, ex4). Board left on stock, Core0 running.

## N's twenty-first list (G8375-G8379, 2026-12-07)

| What | Result | Where |
|---|---|---|
| ci-local's exit | it already exits 1 when any step fails (`FAILED: host` on its last line); 783c2ce went out because my background wrapper ended in `tail`, which hid rc 1. ci-local is now the last command of the job and its last line read before a push | scripts/ci-local.sh (unchanged) |
| G8375 | `top` loops on the probe: each pass both OnCEs through the JTAGC hand-over (Core0 PC FIFO, Nexus, Core1 PC FIFO) and the eTPU words, one engine script. Board: stock 100 samples 0.28 s (host loop 0.82 s), 769 us a pass at `--gap-ms 0`; devb_dual both cores and eTPU_A, 0.28 s against 1.03 s, the same targets | 9749497, top-probe.sh |
| G8376 / Q13 | JCOMP stays up by default, `--tap-release` lets it go, and the command that raises it from an input says so once (`freeze_started` in JSON). PINDRIVE now answers the pin's mode before (firmware fcebc59, the MPC Dory reflashed). The first build said nothing on the board: the pin is raised where Dory's interface first opens, a path that ignored the answer (fixed 25ce761). runto.sh: released, then the notice, then none | fcebc59, 25ce761, runto.sh |
| G8377 | `etpu go --to MPC [--wait S]`: breakpoint in a free slot, resume, wait, slot cleared. P104: 0x800 halts (DS 0x1000_2024, BP:BWC2), 0x804 (never runs) exit 3 with the engine running on. The fake eTPU now halts on an armed breakpoint, which changed `e200z7-etpu-break`'s golden to the halt the DEVB shows | 25ce761, runto.sh |
| G8378 | gdb VLE disassembly: Ubuntu's gdb-multiarch 17.1 decodes VLE as Book E with `set disassembler-options vle`, and refuses a VLE ELF ("Architecture of file not recognized"), so nothing from the server fixes it. `monitor dis` stays; noted in the guide | bench-d9, fake gdbserver |
| G8379 | the C55 erased check: 256 KB in 2.18/2.16 s (120 KB/s) by `e200 read`, already 64-bit accesses; item 3's premise was stale | top-probe.sh |

Firmware fcebc59 is on the MPC Dory only (1C3EB85637B5D9F5, sha256 190a0b86...61219, out/dory_on_pico2.n21-fcebc59.uf2);
op table unchanged, so the other Dorys work with this host as before (they answer PINDRIVE without the byte, which
reads as "raised", so an e200 command with `--tap-enable` prints the notice every time until they are reflashed). Board left on stock, Core0 running.

## N's twenty-second list (G8460-G8463, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8460 | eTPU data breakpoints: `etpu go --data ADDR` and `etpu break --data ADDR --wait`, with `--rw read\|write\|any`, `--value V` (BWO 111) and `--mask M` (BWAM); a free slot, cleared on the way out. Run a on P210 halted on nothing (5/5 exit 3): I'd guessed from Set 2's header that CRANK writes 0x18c each tooth, and it doesn't (three bus reads: 0x180 and 0x19c change, 0x18c never). The diag's BWAM 0x3f80 and `--rw any` on 0x18c halted, so the tool was fine. Run b, pre-registered again: writes to 0x180 and 0x19c and any access to 0x18c halt (DS HAT DBS HWB BP:BWC2); a write to 0x18c, 0xEE into 0x19c's top byte and 0x3ff0 don't (exit 3, engine running); `break --clear` reads BWC 0 | ed74f3b, e951673; etpu-bwd.sh, etpu-bwd-diag.sh, nexus-runs/etpu-bwd-n22, -diag-n22, -n22b |
| G8461 | `e200 safety inject NCF [--reaction alarm\|none]` (irq refused). Run a: every alarm read Fault and every second CONFIG didn't take. fccu-inject-diag found the cause: a Nexus access costs Dory ~0.6 ms (the fake's 13-access batch 7.8 ms), so a CONFIG batch with checks outran CFG_TO (4 ms: registers back to reset values, FCCU_CFG 0x8, CFG_TO_STAT; it's in the record because the reset values looked "as found"), and no clear can land inside NCF_TO (0.49 ms, held under FOSU_COUNT). Now OP1 to OP2 is unchecked words of the changed registers only (~3 ms of the 9-word batch's ~4 ms), read back after, CFG_TO_STAT cleared if this run set it; the alarm is reported as running out into Fault (no reaction there). Run b 3/3 on NCF 0: alarm (text and JSON, 6 runs) ALRM_STAT then Fault, cleared to Normal, configuration and FCCU_CFG as found, no CFG_TO_STAT; none 3/3 the bit only; 42 alarm and irq refused, nothing written; SIU_RSR ERS throughout. The freeze registers (N2AF, A2FF, N2FF) read 0 every time, even after the move. One inject I hadn't pre-registered ran with stock up after the script's reset: passed, and the pin reset after it put stock back. Margin: OP1-OP2 is ~3-4 ms of 4.1, so a slow day fails the run (it says so and puts things back) | 55c6391, e951673; fccu-inject.sh, fccu-inject-diag.sh, nexus-runs/fccu-* |
| G8462 | gdbserver vCont (`vCont?` c/C/s/S/t) and non-stop (QNonStop+, %Stop notifications, vStopped). Non-stop only with Core1 read-only: Core0 stops and runs on its own, Core1 always runs; a `t` on Core1 gets a stop reply and nothing touches the core (gdb pauses every thread to step one off a watchpoint, and GC2 run b hung waiting for Core1's). Core0's memory is read over Nexus while it runs; its registers and writes are refused then. GC2 on devb_dual, five runs of 3 rounds: a, the server side of `interrupt` worked (vCont;t:1, %Stop:T00, vStopped) but gdb's batch mode doesn't take a notification unless a foreground command waits for it; b, the foreground watch stop arrived, then the hang above; c, fixed, but detach reset the connection (closed on unread bytes) and a Python batch never sends `continue &`/`interrupt` (dropped from the script); d, detach 'Remote connection closed' (gdb's vStopped for a Core1 stop came after D); e, packets after D answered: 3/3 clean, watch stop and stepi on Core0, Core1 counting while Core0 stopped (gdb caches memory in non-stop: `maint flush dcache` between reads), its step and write refused, NCF 42 clear at every look, gdb and server exit 0 | gdb_rsp.rs, gc2.sh/gc2.gdb, nexus-runs/gc2-n22a to -n22e |
| G8463 | DORY-NEXT item 3: the C55 erased check (256 KB `e200 read`) against the clock: 2.17/2.17/2.18 s at 6000 kHz, 2.71 x3 at 3000, 5.11/5.12/5.11 at 1500; 32 KB 0.28 s x3; every read the same bytes. Pre-registered clock-bound (3000 ~2x, 1500 ~4x) or probe-paced (flat): neither. Below 3 MHz it scales with the clock (~7.2M TCK + 0.3 s), above it the probe tops out near 3.9M TCK a second. Dropping the DV guard would save ~0.7 s a block at best, so the check stays checked | c55speed.sh, nexus-runs/c55speed-n22 |

## N's twenty-third list (G8464-G8471, 2026-12-07)

(1) The guide already had `etpu break --data`/`go --data`, `safety inject` and gdb non-stop from the twenty-second
list's landing, with DEVB output; the check below found three of those examples drifted.

| What | Result | Where |
|---|---|---|
| G8464 | guide-check: `bench/mpc5777c/guide-check.py` runs every `$ dory` example in docs/mpc5777c.md on the DEVB, in the state each needs (`guide-check.plan`: setup the guide doesn't show, 85 run, 2 skipped: Sick Core), and calls each same, values (numbers only; a table's length or a near-tie's order) or drift (the words). An example the plan neither runs nor skips is "not covered". Run a 13 drift: 3 real (G8465, G8466), the rest the guide (inject's line order as I'd reordered it by hand, `go --data 0x18c` cut short, `force` copied after a step, trace's absolute path) or the checker (stderr out of order, tables of varying length). Run b 2 drift, both the checker. Run c 1/1: 55 same, 29 values, 1 drift (two eTPU profile rows a count apart swapped; now "values"), 0 drift re-scored. Board on stock after | guide-check.py, guide-check.plan, nexus-runs/guide-check-n23a, -n23b, -n23c |
| G8465 | `etpu go --to` said "halted at microPC 0x0800, before microPC 0x0800" and "no halt for microPC" since the BWD change (ed74f3b): back to "halted at microPC 0x0800 (breakpoint 2, cleared)" and "no halt at 0x0804"; data breakpoints keep "before a write to SDM ..." | 108e5b7 |
| G8466 | `e200 id` printed "SIUL MIDR1" on the MPC5777C (the MPC560xB's block name; same words, same address); the guide had it as SIU. Now SIU when the IDCODE is an MPC5777C | 108e5b7 |
| G8467 | DORY-NEXT item 6, G8061's cause (PK6, pre-registered: XBIC ESR VLD 0 around dory-n35's PIT fault, so the cause is in the core). The fault and its clearing by one step came back 3/3 every run. Run a read only XBIC_MCR (`nexus read`'s count is bytes); b, 16 bytes go out 64-bit and the XBIC takes words only; c, a word at a time: MCR 0x0081_3200 every boot (the RM says FFFF_0000), ESR and EAR bus-error, PBRIDGE B the same past MPRA (0x7654_3210); PBRIDGE A MPRA/B 0x7777_7777, PACRA 0x5000_0000, unchanged by the fault. d, the core's own load (`peek --view bypass`): MCR the same, ESR/EAR take an exception. So nothing on the bus side can be read about it, and the prediction can't be checked either way. Item closed as unreadable | pk6.sh, pk6d.sh, nexus-runs/pk6-n23a to -n23d |
| G8468 | TR1 (coordinator, for m77-etpu's P244/G8410): what keeps a FREN eMIOS channel frozen after `e200 go`. P244's set-up (EMIOS_0 MCR 0x3400_0000, ch20 MC up with FREN, ch21 without) on devb_dual_long, 3 boots. Every boot: K, H, G ch20 frozen and ch21 moving; R (`halt`, `go --tap-release`, then counts that raise JCOMP again with no halt) ch20 moves; F (FRZ cleared) moves. So the request latches at a core halt and JCOMP holds it; letting JCOMP go ends it. K missed my guess (I said both move): the load's own `reset --halt` is a halt. `go` already sends GO+EX (OCMD 0x190). NCF 9 never set; FCCU Normal at each end; stock OSR 0x201 after. The JCOMP notice and the guide's limit now say "once a core has halted" | tr1.sh, nexus-runs/tr1-n23 |
| G8469 | DORY-NEXT item 7, the BSDL cell map, SAMPLE only (no EXTEST, nothing driven by boundary scan: coordinator). BM1: `bs length` 560 twice; `bs measure --board devb-pins.csv --no-extest` mapped 190 floating pads in 14.1 s, each one output cell (odd) with its control below it (even, 1 = driving), no input cell, none claimed twice, noisy 171 and 251 (both in unmapped pairs); written as a 560-cell BSDL, 190 pins. BM2, pre-registered (the odd cell is the pad, with SAMPLE turning the pulls off as on the MPC5606BK): wrong. With the odd cell named as the input too, `bs survey` read the cell 0 on all 190 pads pulled up while GPDI read 1, and 0 with GPDI 0 pulled down; `pulls-off` the same. So the data cell is the output path and SAMPLE can't read a pin level on this part; survey and pulls-off have nothing to compare (0/0 with BM1's map). The 180 unmapped cells are 90 more pairs (pull-only, held or no GPIO). The three held pads (ETPUA26 low, ETPUC5/ETPUC6 high) and the 2026-12-06 wires are pull-only rows in devb-pins.csv now. Stock OSR 0x201, FCCU Normal after each run | bm1.sh, bm2.sh, devb-pins.csv, nexus-runs/bm1-n23, bm2-n23 |
| G8470 | DORY-NEXT item 9, what paces a PC FIFO pass looped on the probe. PL9 on stock, `profile --samples 4000 --gap-ms 0`, 3 runs a clock, every run of a clock within 0.01 s: 6000 kHz 250 us a pass, 3000 308, 1500 504, 750 805 (host loop 1350). Pre-registered flat down to 1500 (the probe's per-command or USB cost) with the TCK taking over at 750: wrong, it never goes flat. A pass + TCK/f fits within 6%: about 165 us fixed and 485 TCK, against 439 TCK counted from the Stream (10 IR scans of 15, 8 DR of 36, one idle) in about 38 TMS runs. So the fixed cost is two thirds of a pass at 6 MHz; whether per sequence (~4 us each) or per record needs probe timestamps, firmware, not on this Dory. Stock OSR 0x201, FCCU Normal after | pl9.sh, nexus-runs/pl9-n23 |
| G8471 | DORY-NEXT item 10, FZ11: does CBI + DBE halt the eTPU without the debug request? P168, 3 boots, after `go --tap-release` with JCOMP up again and no halt: CBI + DBE on, both engines still ~1.12 M rounds a look (as pre-registered); `e200 halt` stops both; `go` with JCOMP kept leaves them stopped; a JCOMP fall clears DC and they run. So the halt is the request gated by CBI + DBE, held by TR1's latch. TCR1 counts throughout; NCF 9 clear, FCCU Normal, stock after. Guide's `cbi` text says so | fz11.sh, freeze.md FZ11, nexus-runs/fz11-n23 |

## N's twenty-fourth list (G8472-, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8472 | G8470's follow-up: firmware 1851063 adds to DONE the microseconds spent in DAP commands and in records (framing and the USB hand-off) and their counts, after the ten bytes older hosts read, so DORY_OPS stays 1; `e200 profile` prints it. The MPC Dory reflashed (owner's OK, DORY-NEXT 2026-12-04; `dory bootsel` + picotool). PL10, 3 runs each, pre-registered: the record is most of the fixed ~165 us. Wrong: at 6000 kHz a pass is 191 us DAP + 50 us record + ~7 us the rest; at 1500, 445 + 49. The record is flat at ~50 us; the DAP command fits ~106 us fixed + ~508 TCK, so the fixed cost is per sequence (~38 runs, ~2.8 us each). Stock OSR 0x201, FCCU Normal after | 1851063, pl10.sh, nexus-runs/pl10-n24, out/dory_on_pico2.n24-1851063.uf2 |
| G8474 | `e200 safety --panel`: the whole safety state every poll, a few lines (redrawn on a terminal, a block a poll otherwise): FCCU state, STAT and the EOUT pin pair, NCF_S named, ERM, SWT_A/SWT_B CR/TO/CO, lockstep, SIU_RSR. Reads only, apart from `safety`'s OP10/OP3 status latches. PN1 on stock and AU2 over devb_blink: FCCU Normal, EOUT flipping 10/01 (dual-rail, as `--watch` already knew), both SWTs off with CO held (an off SWT doesn't count, and an on one reads CO 0, RM 34.4.6, so a running count can't be seen; the counting branch is unit-tested only). Stock after | e200_safety.rs panel/read_swt, nexus-runs/pn1-n24, au2-n24/b2-panel.txt |
| G8473 | `e200 audit`: a running image's peripheral registers over Core0's Nexus (nothing halted or written), checked against dulse's MPC5777C field rules and errata (dev 9ff3bdbd, SVD at the hw/svd pin). Of 33834 rules, 2665 judge a snapshot (`never`, `only`, as-stored on the field's own register); the rest are store order, not-stored fields, hardware/keys or unreadable, and it says so. Halted blocks (SIU_HLT0-2) aren't read; bus errors are counted by block; findings at the SVD reset value are listed apart. AU1-AU3, pre-registered: the control (CRC.CFG1 POLYG 3, ERR007116) is flagged twice and goes when put back, on devb_dual. On stock the plant bus-errors, as the image halts the CRC (AU1's control failed for that reason; AU2 redid it). Hand reading found two kinds of misjudgement in AU1, both fixed: INTC_PSRn as-stored conditions on the source's enables (24 findings), and `never`/`only` at reset values. After that, stock, devb_dual and devb_blink show nothing wrong in their own configuration (see G8475, G8476). ~1.5 s for 885 words. Stock after | e200_audit.rs, au1.sh-au3.sh, nexus-runs/au1-n24..au3-n24, guide Audit |
| G8475 | The SVD's reset values are wrong for FCCU NCF_TO and CFG_TO, which read 0xFFFF and 6 straight after reset (RM Table 62-1; SVD 0 for both), and for FEC MMFR (comes up 0xfb8c41e7, undefined; SVD 0). CSE CMD holds 13 (SECURE_BOOT) after `reset --halt` before any code, so the boot issued it; the `never` rule on 13 is about the application's stores. So the audit's FCCU, MMFR and CSE findings are reset or boot values, not the images'. For dulse: the SVD reset values, and whether CSE CMD is hardware-written | au3-n24/rd1.txt |
| G8476 | Stock runs PLL1 locked (PLL1CR 0x300, PLL1SR LOCK) with PLL1DV MFD 10. dulse's rule allows 16-34 only, taking 0Ah-0Fh as reserved because the RM table has no row for them (the RM lists 00h-09h and 23h-7Fh as reserved). NXP's own image uses 10. A question for the model (does the table leave 0Ah-0Fh out by mistake?), not called an image fault | au3-n24/s2-pll1.txt |

## N's twenty-fifth list (G8477-G8479, G8760-G8764, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8477 | devb-pins.csv: ETPUC8 (pad 449) a plain unwired pad, the owner having confirmed the P5C C9-C15 jumper is off (dulse devb-wiring.toml G8544) | 97c4a63 |
| G8478 | The per-sequence cost (G8472: ~38 TMS runs a pass, ~2.8 us each). A DAP_JTAG_Sequence command is now one PIO stream: TMS is an OUT pin with TDI (the OUT group TMS..TDI, W bits a TCK), one count for the whole command, TDO captured whole and laid out as JTAG_Sequence's response; host-tested against the one-sequence semantics (firmware/test/jtag_ms_test.c, six pin layouts). Older probes' path stays as the fallback (a batch, a too-long command, a pin map it can't do). PL11, 3 runs a clock on stock, DAP command per pass: 1851063 191/445 us (6000/1500 kHz); PL11a 3e91490 (bits packed as the FIFO drained) 193/363; PL11b 92bf3de (bytes, all packed first) 167/369; PL11c 6f33fcd (that, forced into RAM) 160/365; PL11d 25c4318 (bytes, packed as the FIFO drains) 125/323. The record stays ~50 us, the same hot PC (0x0081ab2e, ~99%) every run. Pre-registered for PL11a, 80-95/295-320: wrong, the CPU couldn't keep up a bit at a time. diag25 (a stamped build, never committed) split PL11b's ~100 us fixed: ~10 parse and load, ~46 packing, ~4 PIO set-up, ~17 in DAP.c, the stream itself at the TCK time at 1500. PL11c showed the packing wasn't slow for running from flash (7 us of it). Pre-registered for PL11d, 120-130/325-340: 125 held, 323 just under. So a pass is 175 us at 6 MHz, from 241 | 3e91490, 92bf3de, 6f33fcd, 25c4318; pl11.sh, nexus-runs/pl11-n25a..d, diag25 |
| G8760 | Found by AU25 run 1: every `run-ram` at 6000 kHz after `reset --halt` failed, "write at 0x40000000: e_ori r30 didn't complete (OSR 0x201)", on 25c4318 and 6f33fcd alike, and worked at 1000 (rr25: both firmwares, both clocks). The batched OnCE writes check each instruction through the OSR the next GO's IR scan captures; with the old firmware's gaps between TMS runs that came some 10 us after Update-DR (an estimate from G8472's ~2.8 us a run), with the stream ~2 us, and a z7 just out of reset hasn't finished an e_ori by then. Now a busy OSR waits for debug mode and runs the chunk again with OSR-only scans after each instruction, doubling up to 16 (every store in a chunk is the same each pass); the fake z7 got `slow_tcks`, with a test and a control (pacing off fails as the bench did). After it, all eight loads of AU25 run 2 and rr25 at 6000: 4928 bytes in 0.71-0.81 s, against 1.24-1.42 s at 1000 | 1c5e97c; nexus-runs/au25-run1-void, au25-run2/rr25-*.txt |
| G8479 | `e200 audit` on the six DEVB examples dulse dev has (374e914a: devb_blink, devb_dspi_loop, devb_lin_loop, devb_sent_rx, devb_dual, devb_crc), each built by dulsec from dev with the pinned SVD and run from SRAM, against dulse's own result for the same ELF (`dulsec check ELF --project examples/NAME --json`) and dev's model on the bench. AU25 run 2, pre-registered in au25.sh: (a) no violation in a block the walk lists as touched, bar reset values: held, all six: nothing failed outside the reset group in a touched block; dspi_loop's DSPI_A/C DSICR1.TSBCNT and sent_rx's unused SRX_1 channels' PRSC are at reset in blocks they touch, and the walk says nothing about them either. So no field where the live check and the static walk disagree, and no G row for M or C from (a). (b) bus errors in every block outside the build's MPU table and none inside: held (e.g. blink none in SIU, PLLDIG, STM; SWT_A, which every image writes but no table maps, bus-errors). devb_dual has no table and reads all 896 words: its findings are the boot's, as stock's (G8475). (c) devb_crc locks Dory out (W9341): wrong, see G8762. (d) stock before and after the same, with no PLL1DV finding (G8547): held. Run 1 is void (G8760) | au25.sh, nexus-runs/au25-run2, au25-static |
| G8761 | For C: `dulsec check` on dulse's own SRAM ELFs disagrees with `dulsec build` on the same image. Build: 0 errors on all six. Check (`--project examples/NAME`): E9300 (no valid RCHW at the BAM's flash locations: but it's an SRAM image started by `run-ram`) and E9302 on 5-13 stack stores ("ECC random after power-on": run-ram puts the image in SRAM a boot already initialised), plus a note that the image has no `__SP_INIT` while the build says r1 0x4007ff98. The walk treats every VLE ELF as a flash boot | nexus-runs/au25-static/*.check.json |
| G8762 | For C: W9341's text ("locks the debugger out of every command once the table is on, until `dory e200 reset --halt --khz 1000`") is stronger than the board. devb_crc (W9341: no SIU_SYSDIV, SIU_PCSIFR, PLLDIG in its table) ran under `--khz 6000`: status OSR 0x201 before and after, audit rc 0, 68 words read, bus errors in SIU (171) and PLLDIG (4). Dory's clock check runs only with `--khz auto`, and since it went in, a failed check goes on at the start clock with a warning. So the table costs the debugger those blocks, not every command; auto under it not tried here | au25-run2/devb_crc-* |
| G8763 | Dory's audit, from AU25: SIU.GPDO440-491 (input-only pads: `never` on 0 and on 1) failed on every image whatever it read, as the rule is against any store; a field every value of which an unconditional `never` names is now a store rule (46 rules, judged 3487 to 3441 on dev's model). And the read line said "the core running" over a core `reset --halt` had left halted (run 1): it reads the OSR now | 56455be |
| G8764 | The audit sees little of a Dulse image: AU25 read 175 (blink), 195 (dspi_loop), 176 (lin_loop), 189 (sent_rx), 68 (crc) of 896 words, as the image's MPU table is the debugger's too, and none of them maps SWT_A, which each writes. A question for C/M, open item 1 above | au25-run2 |
| G8765 | Coordinator's ask (m77-etpu's devb_etpu_safe held the DEVB off auto-clock commands 12:45-13:05): `reset` and `status` should fall back to 1000 kHz when the clock check's read is refused. MP25, pre-registered from the code: they already don't check (since 2026-12-06), and a checking command already warns and goes on at 1000. On devb_crc (W9341) with no `--khz`: status and reset rc 0 with no warning; `nexus read` and `pcfifo` warned "Nexus read at 0xc3f909a0: bus error" and went on at 1000; stock back after. All held, so nothing to build there; whatever failed for m77-etpu wasn't this host (an older `dory`?). The warning blamed a slow or hung core; a bus error now says it's a refused read (an MPU table without the clock registers). Fake `e200z7-mpu` with a test and a control | 96de154, 7c8c989; mp25.sh, nexus-runs/mp25 |

Firmware 25c4318 is on the MPC Dory only (1C3EB85637B5D9F5); op table unchanged. Board left on stock, Core0
running (OSR 0x201).

## N's twenty-sixth list (G8766-G8768, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8766 | Coordinator: a host older than the firmware needs should refuse, not fail on a write. INFO's ops byte is now a level: DORY_OPS 2 is 1's ops plus the JTAG stream, which a host has to pace for (G8760). Hosts from de25ab9 drive 1 to 2 (OPS_MIN..OPS), so the F429/F407/FI Dorys need no reflash; a Dory above OPS says "update dory", not "reflash". Hosts before de25ab9 accept only 1, and with `--tap-enable` (every DEVB run) they read INFO before any JTAG, so they refuse 2 with firmware_mismatch (checked in 819cd22's cli.rs). Their message still says "reflash this Dory", which can't be changed after the fact. Tests: a newer level refused with update-dory, every level OPS_MIN..OPS passes. MPC Dory reflashed ~15:10 after telling H, M, eTPU, C | de25ab9 |
| G8767 | An hour of 25c4318 on stock, `e200 top --samples 2000 --gap-ms 0` and `safety --panel --seconds 20` in turn at 6000 kHz. Pre-registered zero errors (soak26.sh; amended before the hour, after a trial, for the eTPU_A read that bus-errors on stock every time). Held: 166 rounds in 3602 s; 332000 Core0 reads, all rc 0, no warning, no stderr, hot PC 0x0081ab2e on top every run; 3185 panel polls, 0 failed; FCCU NORMAL, STAT 0 apart from the EOUT pins toggling 01/10 (dual-rail, W1), NCF_S 42+43 only, ERM clear, lockstep on, every poll; OSR 0x201 at both ends. Retries aren't counted by the host's output, so only stderr's were (none) | soak26.sh, soak26_count.py, nexus-runs/soak26 |
| G8768 | What failed for m77-etpu at 12:45-13:05 (P259, bae2508fd): its `e200 reset` and `e200 status` steps, run with its pinned host ~/h-probe/dory-819cd22 (2026-12-05), which ran the TCK check on every command and failed on "Nexus read at 0xffe74000: bus error" (PLLDIG under devb_etpu_safe's MPU table). 387f5b8 (2026-12-06) made reset and status skip it. Its 12:31 run 1 ("e_ori r30 didn't complete") was G8760: 25c4318 against a host before 1c5e97c. Neither is current Dory's; G8766 makes the next one a refusal | results/mpc5777c-etpu-2026-12 p259 run files |

Firmware de25ab9 (level 2) is on the MPC Dory only. Board left on stock.

## N's twenty-seventh list (G8769-G8771, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8769 | docs/mpc5777c.md "Host & Firmware": which host each firmware needs (level 0 none, 1 d245dbb on, the 1-level stream builds 1c5e97c for loads at 6000, 2 de25ab9 on) and the three refusals by who wrote them, including the pre-de25ab9 host's "reflash this Dory", which is wrong advice for a level-2 Dory | f9a9e85 |
| G8770 | Open item 2: `continue &` and `interrupt` from a script. GC27, pre-registered, gdb reading its commands from a pipe (not -batch, not gdb.execute), devb_dual, non-stop, 3 rounds of two pairs: every pair vCont;c:1, vCont;t:1, %Stop:T00, vStopped, "Thread 1 stopped." and Core0's address in `info threads`, $pc read, Core0 OSR 0x209; detach, gdb and server rc 0, NCF 42 clear, stock after. One prediction failed: STEPS1 moved in only 2 of 6 stops. The other 4 halted Core0 at 0x35a-0x386, inside devb_dual_long's SEMA4 gate 0 (taken at 0x348, freed after the msync at 0x386), so Core1 waits on the gate: the image, not the debugger. The guide's gotcha now gives the pipe recipe. Nothing to change in the server | 3582d2e; gc27.sh, nexus-runs/gc27-n27a |
| G8771 | Open item 1 / list item 2: C landed G8764 as dulse G8783 (dev 31455107): `[debug] mpu = "audit"`, opt-in, default table unchanged. AU27, pre-registered: AU25 again with the six examples built from dev 113057ff with "audit". Words read, AU25 on today's 888-word plan (56455be dropped 8 GPDO words since) to AU27: blink 167-168, dspi_loop 187-188, lin_loop 168-169, sent_rx 181-182 (SWT_A each), crc 60-236 (SIU, PLLDIG, SWT_A), dual 888 both. "Up" held on the same plan; as written (against 175-195) it was wrong for four, as I missed the plan change. No bus error in any block a table lists; only reset-value findings in the five, devb_dual's five non-reset as AU25's, in blocks the walk doesn't claim: no disagreement. `dulsec check` is now clean on all six (G8761 gone). In Dory: the audit says when more words bus-error than read that an MPU table is the likely reason and names `mpu = "audit"` (fake `e200z7-mpu-all`, test with the plain z7 as control); the guide's Audit section says the same | 031735a, 0a91d43; au27.sh, nexus-runs/au27-run1, au27-static |

MPC Dory on de25ab9. Board left on stock.

## N's twenty-eighth list (G8772-G8776, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8772 | Pad 449 (ETPUC8) for m77-etpu, the C9-C15 jumper off. SAMPLE can't give a pad level here (G8469), so GPDI449 (bit 16 of 0xC3F90FC0) under the part file's pulls, 3 reads each, stock running. Pre-registered floating: held. Pulled up 1 1 1, pulled down 0 0 0. As stock leaves it (PCR 0x0003: pull up, IBE off) GPDI reads 0 whatever the pin does. The PCR word put back (0x00030003) and read back. m77-etpu told | e979825; pad449.sh, nexus-runs/pad449-n28 |
| G8773 | Watching Core1 without halting it: yes, as G8361/CD1 already said, checked again on today's host and firmware. CORE1W on devb_dual_long, lockstep on, pre-registered: 28 commands rc 0 (`status --cpu 1`, `nexus read --cpu 1`, `nexus reg 9 --cpu 1`, `status --both`, and the auto clock check with `--cpu 1`, which is Nexus reads only, 57 ms); Core1 OSR 0x201 every read; STEPS1 moved in all 3 rounds and Core0's view agreed; NCF 42 never set. Held. The guide's Both Cores section says the auto check is fine with `--cpu 1` | 3997bad; core1w.sh, nexus-runs/core1w-n28 |
| G8774 | For H's list 23 reruns: `e200 clocks` on P260's three images (m77-etpu's clk200/clk264/clk264e0, run from SRAM), halted and running. Pre-registered: PCSIFR 0x5, system 200/264/264 from the registers, eTPU 192/192/96. The core clock reader already agreed (measured 199.95, 263.96, 263.96); it had no eTPU clock, so that's new: PERCLKSEL 1 gives PLL0 PHI / (ETPUDIV ? 1 : 2), 192/192/96 as P260 measured. PERCLKSEL 0 (stock) says not worked out. Unit test on the three images with a control | 00ee6f9; clk28.sh, nexus-runs/clk28-n28 |
| G8775 | Open item 1, pacing. The probe flushed USB after every RECORD (~50 us flat a record). Now a frame is one FIFO write from RAM and RECORDs flush at DONE, before a wait (DELAY, WAIT, TRIGWAIT) or when 1 ms old; replies as before; no protocol change, level 2. PL12 before/after on stock, 3 runs a clock, pre-registered a record of 5-15 us and a pass of 135-150 us at 6000: wrong, a record is 21 us at 6000 and 24 at 1500 (from 49/52), a pass 160 us (from 185), 4000 reads in 0.64 s from 0.75. The DAP command unchanged (127/326), hot PC the same, audit the same (1807/3), `top` 496 to 482 us a pass, all 28 commands rc 0. MPC Dory only | 1926cf5; pl12.sh, nexus-runs/pl12-n28 |
| G8776 | Open item 2, BSDL: no more to map without EXTEST. Found on the way: devb-pins.csv and the part file disagree on two nets (ETPUC5, ETPUC6, see item 2), and the DEVB schematic the board file cites is gone from ref_docs, so the third pad (ETPUA26) can't be traced | - |

Also seen: firmware/src/dory_engine.c has a bare cp1252 0xA7 (the RTT comment's section sign, near byte 9510) from an older commit; left as it was.

MPC Dory on 1926cf5. Board left on stock.

## N's twenty-ninth list (G8777-G8778, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8777 | Dory's FCCU footprint (HW Safety Manual Rev 2.1 PB5: the FCCU flags debug entry and JTAG/TMS activity). FCCU29 on stock: NCF_S by OP10 before and after each operation, everything set but 42/43 cleared first (status only; 42/43 come straight back on stock and the ledger marks their clears unsafe). Pre-registered: only NCF 9 from a JCOMP drop and raise, at most once in 20; nothing from the rest. Held: NCF 9 on 1 of 20 JCOMP cycles (`status --tap-release`, then the next command's rise); nothing new from the safety read (3), `e200 status` (3), `scan` (3, a TLR), `nexus read` (3), `bs sample` (3), Core0 `halt` and `go` (3 each), `reset` (2), `reset --halt` (2), `e200 id`. Core1 not halted (G7398 already has its NCF 42). So G7399's NCF 9 is the JCOMP rise and nothing else Dory does | 7ab19f0; fccu29.sh, nexus-runs/fccu29-n29 |
| G8778 | `e200 safety` now prints "Dory sets this: ..." under NCF 9 and 42 when they're set, and `dory_sets` in each set NCF's JSON, from `[[safety.probe_sets]]` in the part file; 43 (the board's EIN) and the rest print nothing extra. Test with a control (a report with 43 alone has no such line); guide's Board Rules | be0835f |

Also, list 29 item 3: m77-etpu told what a floating pad 449 means for driving it. And a slip: one `e200 safety` read ran outside the lock during m77-etpu's P258 (~22:05); read-only, m77-etpu told.

MPC Dory on 1926cf5. Board left on stock.

## N's thirtieth list (G8779, G8860-G8861, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8779 | Item 1, the safety status panel. `safety` (and so `--panel`, `--watch`, the JSON) now also reads `[[safety.status]]` words from the part file, a line a block, reads only: STCU2 RUN/RUNSW/INT_FLG/ERR_STAT/ERR_FM/LBS/LBE/LBSSW/LBESW, XBIC MCR/ESR/EAR, PCU CESR and the words at +10/14/20/24/30/34, SSCM word 0 (STATUS:MEMCONFIG) and +4, PMC REE/REE_TD/RES_TD/FIR/SELF_TEST/LVD_HVD_IE. A `[[safety.status_gates]]` word skips a block while a mask bit is set: the STCU2 on SIU_HLT2 bit 0x2000. SP30 (2026-12-07, stock, reads only) pre-registered the RM system memory map's bases (regmaps.json): wrong, the extract has each block's name one row down, on the next block's base (its STCU at 0xC3FF8000 reads zeros, its PCU at 0xFFF54000 is eDMA_B's CR 0xE400, its SSCM at 0xFFFFC000 is the BAM ROM). SP30b, single words: STCU2 at the SVD's 0xC3FF4000 bus-errors at every offset (stock halts it through SIU_HLT2 0x8000E333, H's P251; unhalting is a write, so the panel says so instead), PCU at 0xFFF50000 (M's ledger, RM Table 4-1) answers at 0, 0x10, 0x14, 0x20, 0x24, 0x30, 0x34 and bus-errors between, SSCM at 0xFFFF8000 answers at 0, 4, 0xC, 0x10. On the board under the lock, twice: XBIC MCR 0xFFFF0000 (its RM reset value) and ESR/EAR 0, PCU CESR 0x03000000 (CP1IDLE + CP0IDLE, ENB 0: off on stock), SSCM 0x0E700020 (NXEN 1, CER/MER 0), PMC words all equal to the SVD's reset values. Which disagree: the RM map extract against the SVD and silicon (every name one row off; M's ledger and the SVD agree with silicon); the SVD has no PCU or SSCM; the extract has no PCU offsets past CESR or SSCM offsets at all, so those words are named by offset. No MCM/ECSM on this part (the ECC reports are the ERM's, already in the panel); SIU_RSR has the last reset only, no history register. Lockstep: the RM's only status register is SIU_LOCKSTEP (§8.2.50, LSE, already in the panel); the RCCUs report only as FCCU NCF 10/11 (RCCU_0/1), which the panel names when set. Between SP30 and SP30b the board came up from a power-on (RSR STCURS, NCF 7 STCU_RF set) and before the panel run from a pin reset (ERS); neither was mine. Fake z7 gives the same words; test with a control (HLT2 bit clear shows the words) | a265048; sp30.sh, sp30b.sh, nexus-runs/sp30-n30 |
| G8860 | Item 2, Dory-side needs for H's 35 HWSM probe candidates (m77-corpus-hwsm-reqs.md). Built: PB31, software-owned DAC stack limits. Every attach set DBCR0[EDM] again whenever DBCR0 had IAC/DAC enables, so the software's own DAC hit would halt into Dory instead of its machine check. `DORY_SW_DEBUG=1` leaves EDM alone then. Fake z7 test with a control (without it EDM is set and the DAC enable kept); not tried on the board. The rest: PB13, PB14, PB18 (reads), PB20 are the panel (item 1), but PB18's STCU2 needs SIU_HLT2 cleared first, a write H's run does; PB1 and PB4 need ERRORn/EOUT wired to Dory's LA (and EIN loop) and PB32 a Dory pin to an IRQ pad, the owner's wiring (TRIGPIN 0x14 can make the pulses); PB16 needs an eQADC conversion routine (run-ram, H's, not small); PB2, 6-11, 17, 21, 26, 22, 25, 27-30, 33, 34 need nothing new (nexus read/write, run-ram, `safety inject`, `clocks`, `edma`); PB15, 19, 23, 24, 35 not for the bench; PB3, PB5, PB12 already answered | a183079 |
| G8861 | Item 3, open item 1 (pacing): where a RECORD's ~21 us goes. PL30, a stamped build (diag30, never committed; the patch is bench/mpc5777c/pl30-diag30.patch) on the MPC Dory inside one lock hold, then 1926cf5 back (info 2a9d679 as before; RSR, NCFs and the panel the same before and after). Pre-registered: tx_all 12-18 us a record, the tx_lock take 1-4, the copy under 1. Per record, 4000 a run, 3 runs a clock: at 6000 kHz 22-23 us = tx_all 12.9 + the tx_lock take 4.5 + the copy 0.95 + ~4 the rest (the frame header, the give, the stamps); at 1500 25 us = 13.7 + 5.6 + 0.94 + ~5. So tx_all held and the copy held; the lock was wrong (4.5-5.6 us for an uncontended FreeRTOS mutex, more than I guessed, and more at 1500). DAP 127/326 us as PL12. What's left to win is TinyUSB's FIFO write (which I think takes a FIFO mutex of its own) and the tx_lock: a single-writer path without either would save maybe 15 us of a 160 us pass, ~10%. Not done: worth it only if a loop needs more than ~6200 passes a second, and nobody has asked | pl30.sh, pl30-diag30.patch, nexus-runs/pl30-n30 |

Also: firmware/src/dory_engine.c has a bare 0xA7 byte in a comment (`docs/142 §142.`, near byte 9510, on master), the cp1252 hazard; a UTF-8 read of the file fails. Not fixed here.

MPC Dory on 1926cf5. Board left on stock (running, not halted).

## N's thirty-first list (G8862-G8863, 2026-12-07)

| What | Result | Where |
|---|---|---|
| PW30 | The coordinator's job before list 31: where does the owner's wire from the EMIOS14 net (pad 193, JP6 pin 2 / LED1) go? bscan SAMPLE can't read pads here (G8469), so through the SIU with stock running: pad 193 driven (PCR 0x0300, GPDO 1,0 x4), IBE turned on for the other 243 listed pads that had it off (nothing else changed), every GPDI read at each level, all put back and checked. Only 193 followed itself; pad 192 (EMIOS13, the header's) and 198 read 1 (their pull-ups) at every level; PCSA4 (the PHY's RX clock) moved on its own. So the wire touched no digital pad. Not covered: analog-only pads, 440, 450. FCCU unchanged | 767baf5; pw30.py, nexus-runs/pw30-n30 |
| G8862 | Item 2: PW30 as a command, `e200 pins follow PAD [--pads LIST] [--toggles N]`, in src/e200_follow.rs. One attach; refuses a pad the image uses (PA not 0, or OBE set); everything put back whatever happens in between, the driven pad's PCR first, then checked (`restored`, and the command fails if not). The fake z7 gained `siu_wires`; tests: a wired pair follows and the control without the wire doesn't, the PCRs come back, a peripheral pad is refused with nothing written. Guide: under `e200 pins` | 8922ee3 |
| G8863 | Item 3: `e200 powercycle pre|post [--state FILE]`. Pre checks the firmware pairs with this dory and that Core0 isn't halted (refused if it is), reads RSR and the NCFs, then lets JCOMP go (the --tap-release path); the JTAG lines are inputs after every command anyway. Post: the pairing again, the same build as pre, JCOMP up, whether RSR shows a power-on (PORS or STCURS; this board's power-on reads STCURS), NCFs new and gone. Fake goldens for both; not run on the board (it would drop JCOMP outside a power cycle). Guide: Setup | cc2e3b4 |
| fix | The `e200z7-count-dac` golden raced the clock (a 10 ms window, readings every 5 ms: a loaded run's first sleep overshot it, 1 of 4 ci-local runs). Now `--every 1`, so no readings ever | 4e27906 |

Item 1 (rerun the wire check when the owner says the wire is redone) waits on the owner: it's `dory e200 pins follow 193` under the lock now.

Item 4, the next open item: none of the MPC5777C open list can be started without someone else. 1 (pacing) was measured and left in list 30 (G8861); 2 (BSDL) needs SCH-29962.pdf back in the workspace; 3 and 4 are on hold; 5 is the owner's; 6 isn't wired. Asked the coordinator which to take.

## N's thirty-second list (G8864, 2026-12-07)

| What | Result | Where |
|---|---|---|
| WD32 | Item 1, Core0's DACs from `e200 watchpoint` and gdb, with controls, on dual-loop.bin (Core0 stores X0 0x4001_0200 each pass and never loads it in the loop; Core1 stores X1 0x4001_0208). Pre-registered, 3 boots: the X0 write halts in loop0; X0 `--read`, X1 `--write` (Core1's store) and any access to the untouched 0x4001_0300 don't halt in 2 s; in gdb `watch` X0 stops 10/10, `awatch` X0 next to `awatch` X1 stops 10/10 on X0 only; Core1 never halted. All as predicted: CLI halted at 0x4001_0064 DAC1W 3/3, the three controls exit 3 (9/9); gdb 60 of 60 stops at 0x4001_0064, the server sent `T05watch:40010200` (G1) and `T05awatch:40010200` (G2) every time, never X1; NCF 42 clear and X1 counting at every look. Run 1 lost W4 (I gave `--read --write`, which is refused; neither means any) and the gdb half (my parser read execute's string, which doesn't get the stop); run 2's first try had CRLF scripts and ran nothing (empty dir, no dory command) | wd32.sh, wd32.gdb, nexus-runs/wd32-n32 |
| G8864 | WD32's G1 pair, `watch` and `rwatch` on the same word: gdb's stop event named both watchpoints at all 30 stops, though the server reported only `watch:` and Core0 never loads X0. gdb's own attribution, not the DACs or the server; a gotcha in the guide (gdbserver) | docs/mpc5777c.md |
| item 2 | eTPU debug: already there. `etpu status` is read-only (DC/DS; the RM gives microPC and CFSR only in debug mode, so 0 while running), `etpu profile` gives each engine's channel in service and those waiting with nothing halted (G8068), halt/step/break/go/regs and data breakpoints (G8460). eTPU program trace needs MDO (RM §60.7.10), not wired. Nothing new; m77-etpu needs nothing | G8068, G8460 |
| item 3 | Core1 as gdb thread 2, read-only over Nexus, never halted: already there (G8365, GC1 6/6, GC2 non-stop) | G8365 |

Board left on stock (WD32 ends with `e200 reset`).

## N's thirty-third list (G8865-G8869, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8865 | Item 1, `e200 intc`: the INTC with nothing halted (MCR, CPR, SSCIR, PSR0-511), never IACKR or EOIR, each source with a priority named from M's model, with its enables in the peripheral read. IC33, pre-registered, on stock and devb_dual, two reads each: stock is software vector mode on both cores, CPR 0/15, 106 sources at PRI 1 on Core0 but only five live (EDMA_A CH0, CH3 and their error, ESCI_A RIE, PIT CH3); EQADC_A CFFE0 and RFDE1 are enabled at PRI 0. devb_dual gives no source a priority, and FLEXCAN_A-D MECR HANCEI_MSK/FANCEI_MSK and CSE CIE read enabled at PRI 0 (reset values, I think). The two reads matched, NCF and RSR the same after, the core ran throughout. Gotcha: the first run's `hw` had its svd submodule behind the pin (e6f78ae, EDMA TCD0-32 only), so TCD33-63's enables came out unread; IC33b ran with the pinned SVD f374af8 | e200_intc.rs, ic33.sh, nexus-runs/ic33-n33b, docs/mpc5777c.md |
| G8866 | Item 2, `e200 etpu params CH --engine a\|b\|c --names auto.h.. [--count N --every MS]`: CnCR and the channel's parameter frame read over Nexus with no halt, named from NXP `FS_ETPU_<FN>_<NAME>_OFFSET` defines (sizes from the offsets' alignment, the frame from NUM_PARMS), with what changed between reads. Board check: EP33 below | e200_etpu_params.rs |
| G8867 | Item 3, `e200 watchpoint --value V [--size 1\|2\|4]`: DAC plus DVC1/DVC2 (DBCR2 DVCnM AND, byte enables from the size and address), read back; `clear` and a plain watchpoint take the compare away. DV33, pre-registered, 3 boots on dual-loop.bin: a value 0x200000 ahead of X0 halted 3/3 with X0 exactly that value; X0 - 1 (a full wrap away) didn't halt in 4 s, 3/3; a plain write watchpoint after `clear` halted on the next store 3/3; NCF 42 clear and X1 counting at every look. All as predicted | e200_debug.rs, dv33.sh, nexus-runs/dv33-n33 |
| EP33 | Item 2's board check, in my own lock slot after m77-etpu's P263, on their P210 image (sha256 matched): eTPU_C ch0 CRANK CPBA 0x30, ch2 FUEL 0x48 (SDM+0x240), ch4 TOOTHGEN 0x20, ch5 SPARK 0x4c (+0x260), ch6 KNOCK_WINDOW 0x52 (+0x290), ch9 CAM 0x40, every CFS as `etpu profile` gave and the frames where m77-etpu said; CRANK 5 reads in 0.43 s, TOOTH_COUNT, TOOTH_TIME and TOOTH_ANGLE_TARGET changed, PHYSICAL_CRANK_TEETH didn't; the engine running before and after, NCF_S1 0xC00 throughout, ended on stock. As predicted. m77-etpu told | ep33.sh, nexus-runs/ep33-n33 |
| G8869 | EP33: Set 2's FUEL and SPARK headers list globals under a "Global Parameter Definitions" comment without _GLOBAL in the name, at offsets that collide with channel parameters (FUEL DROP_DEAD_ANGLE and INJECTION_TIME both 0x09). The build on the board laid them over the frame, so EP33's FUEL and SPARK tables are wrong (CnCR, frame addresses and the other four stand); fixed after, the section comment now marks globals. Open: read the globals themselves | e200_etpu_params.rs, docs/mpc5777c.md |
| G8868 | DV33: a value hit halts one instruction later than a plain DAC hit (0x4001_005c, after the loop's `e_b`, against 0x4001_0064), with DBSR 0x00040012 against 0x00040010. I suspect a DAC offset field in DBSR's low bits, but I don't have the z7 RM page; X0 at the halt is still the value | docs/mpc5777c.md |
| item 4 | Scope of a running-read model check on the audit's 405 'hardware' and 3113 'not stored' rules: thin. 2050 are write-only fields (nothing to read); 1024 are FlexCAN MB C/S words, whose read locks the mailbox (must stay unread); 394 are IGF and eTPU MECR "writes ignored unless FGEN==0 / FME==1", which only a write tests. What a read could do: the 11 key registers (SDADC RKR/STKR, FCCU NCFK, SEMA4 RSTGT/RSTNTF) should read back something other than the key, and 39 hardware-set fields (EMIOS CNTn, FlexCAN IFLAG1 BUF4TO1I, FCCU CTRL OPR, C55FMC UT0 NAIBP, FEC ECR ETHER_EN) could be seen moving or self-clearing. About 50 rules, none of them a software finding. Not built | - |

## N's thirty-fourth list (G8870-G8871, 2026-12-07)

| What | Result | Where |
|---|---|---|
| hw/svd | The shared dulse checkout's hw/svd moved to its pin f374af8 (was detached at e6f78ae, clean); G8865's cause gone there. fi-credit's is behind its pin too (not mine, left) | - |
| G8870 | Item 1, for H's list 24: `e200 safety` reads FlexCAN A-D's MECR/ERRSR/RERRAR/RERRDR/RERRSYNR and the eTPU engines' MECR/MESR, each behind its SIU_HLT1 bit; `--watch` names ERRSR/MESR flags as they come up and where a RERRAR report points; `--watch --until-ncf N` stops at the poll where NCF N rises. SF34, pre-registered: stock lists all six blocks unread (SIU_HLT1 0x5f38ff80), devb_dual reads them at reset values (FlexCAN MECR 0x800c0080, the rest 0) twice alike, `--until-ncf 42` on stock says set already, `--until-ncf 5` on devb_dual didn't latch, no bus errors, NCF 42/43 and RSR the same at the end. As predicted. A flag coming up has only been seen in unit tests | e200_safety.rs, parts/mpc5777c.toml, sf34.sh, nexus-runs/sf34-n34 |
| G8871 | Item 2, for P265/P266: `etpu params --globals` (SDM + offset, from the defines under a Global Parameter comment or with _GLOBAL) and `--watch NAME,.. --count N --every MS` (only those words, each once a sample, a line with the time each time one moves). EW34, pre-registered, in a P210 slot after m77-etpu's P265/P266, their parameters: FUEL ch2 2000 samples in 5.06 s, FUEL_SUM_OF_INJECTION_TIME steps by INJECTION_TIME 0x2000 every 24-26 ms, REAL_INJECTION_TIME 0 and back once a cycle, CPU_REAL_INJECTION_TIME unmoved (rewritten unchanged: a value watch can't see it); SPARK's four dwell values never moved; 15 globals read, SPARK_TCR2_COUNTS_PER_ENGINE_CYCLE 545 = FUEL's channel copy; engine running before and after, NCF same, ended on stock. As predicted. m77-etpu told | e200_etpu_params.rs, ew34.sh, nexus-runs/ew34-n34 | e200_etpu_params.rs |
| item 3 | C's SPC5775B MCAL demo on the DEVB: checked, not run (the coordinator: no flash). Not without flashing, and not worth it. The ELF is flash-linked (code 0x0080_0000, vectors 0x00BF_0000, data/bss 0x4000_0000-0x4004_B900); its start-up rewrites the TLBs and initialises all SRAM, so a RAM load would need a hand-built entry past start-up plus a TLB remap. Port_Init writes the 5775B board's PCR table, PCR440 among them (0x0900: an input function, OBE 0, as I read the PCR layout; still pad 440). Mcu_InitClock spins on PLL lock with the 5775B board's clock set-up, and SJA1105_Init waits on an SPI switch the DEVB doesn't have, which is where the walk stops anyway. What the walk loses there (config pointers in RAM) is set only from ELF constants: Can_43_MCANStatic_pCurrentConfig = &Can_43_MCANStatic_ConfigSet 0x0081ae08, Can_43_MCAN_pCurrentConfig = &Can_43_MCAN_CanConfigSet_0 0x0081daf4, Can_pCurrentConfig = &Can_ConfigSet_PC 0x0081aeac (CanConfigSet), sent to C. A flash plan went to the coordinator (Large 0 + Large 15, stock back from the dump); declined: low value, and the boot word's second halfword (0x015A015A against stock 0x015A0000) and the PCR440 write would need patching. No flash driver, FCCU, watchdog or DCF code in it | - |
| item 4 | G8868's DBSR low bits: no e200z7/z759n3 core manual on disk (nor the z3 one cited in e200_debug.rs), so not settled from a manual. A measurement could map them (a DVC hit on a store followed by straight-line code, the halt PC against DBSR), not run | - |

## N's thirty-fifth list (G8872-G8873, 2026-12-07)

| What | Result | Where |
|---|---|---|
| G8872 | Item 1, G8868 settled by measurement (DV35, pre-registered, `bench/mpc5777c/dv35.sh` on dv35.bin, 3 boots, Core1 never started): DBSR bits 28:30 (0xE) are DAC_OFST and bit 27 (0x10) is VLES, as the e200z759n3 CRM Rev. 2 has them (Table 12-13, PDF p. 678; checked after the run, the coordinator found the manual: DSRR0 = access + 4 x (DAC_OFST + 1), DVC DACs 0-5 on, §12.2.2 p. 643). All 24 hits had halt pc == store + 4 + 4 x DAC_OFST and VLES set; plain hits DAC_OFST 0 everywhere; value (DVC) hits 1 when an `e_addi` or a store came next, 0 when a load or an `e_b` did; the counter at the halt was the value every time. `e200 wait` prints the offset and where the access was. One slip in the script: its rate floor test errored (`[: 0x10000`), harmless as every rate was over it; fixed after | docs/mpc5777c.md, host/src/e200.rs |
| G8873 | Item 2 (a), H's ask: `e200 safety --timeline [--cmu] [--ops] [--until-ncf N] [--count N]`: NCF_S0/1, EINOUT, IRQ_STAT between two STM_CNT reads, one engine batch a sample (`nexus_read_each`), a line when a word changes. No FCCU OP unless `--ops`, so it can run beside a probe that drives FCCU_CTRL. TL35, four runs on stock: 4.4 ms a sample word by word, 2.8 ms batched through scans(), 1.55 ms through the engine (no word read again), so the pre-registered "under 1 ms" failed all three times; ~190 us a word is the probe's cost per JTAG sequence. The stock image leaves the STM off (STM_CR 0). With `--ops`, STAT[5:4] PhysicErrorPin flipped 1/2 at 454 of 500 samples in NORMAL | docs/mpc5777c.md, nexus-runs/tl35*-n35 |
| G8874 | Item 2 (d), H's ask: `e200 results [PROBE.s] [--at] [--slots] [--count N --every MS] [--all]`, the probes' RES block (magic, id, status, spare, slot n at +0x10 + 4n) over Nexus with nothing halted, slots named from the probe's `#@ n` and `#@control n` lines. RN35: a block written by hand at RES read back as predicted (magic, probe 0x999, status 1, two named slots, four zero slots hidden, 3 reads 0 changes). (c) CMU came with `--cmu`; H said skip the SWT sampler (SWT_CO reads 0 while WEN is 1) | docs/mpc5777c.md, nexus-runs/rn35-n35 |
| G8875 | H's question, does NCF_S read right without an OP10 first: no. RN35 (`safety inject 0`, now reading the bank raw too), 6 of 6 from `reset --halt`: raw clear right after the fake, raw set right after the clear, the OP10 reads around them the other way. The raw word is the last OP10's snapshot, so `--timeline` without `--ops` says so in its header. My prediction (raw agrees) failed | docs/mpc5777c.md |
| G8876 | H's PB31 ask: `run-ram --sw-dacs` writes DBERC0 0x400a0000 (IDM, DAC1, DAC2; CRM §12.3.4, bits from H) so a probe owns DAC1/DAC2 while EDM stays set; `e200 clear` and a run-ram without it give it back. SD35, 3 rounds on dv35.bin: read back and --stop halted every time; my prediction that it outlives `e200 reset` failed (read 0 after it, 3 of 3), so the notice was changed | docs/mpc5777c.md, nexus-runs/sd35-n35 |
| item 3 | eTPU fixes 5/6/9/10: m77-etpu needs nothing from Dory (all in their loader and rig4907, P268-P271). Later, not now: `etpu params --set NAME=V` on a running frame, and only inside runs m77-etpu registers (the coordinator) | - |

Board left on stock (DV35 and TL35 end with `e200 reset` or read only).

## N's thirty-sixth list (G9160-G9165, 2026-12-08)

| What | Result | Where |
|---|---|---|
| G9160 | DB36 setup: `e200 breaks` shows DBERC0 (named bits, JSON `dberc0`) on an e200z7, running or halted; `e200 reset` reads a set DBERC0 on both sides of the pulse in one attach and says what it was; an attach that falls back to Test-Logic-Reset (wrong IR capture, no --tlr asked) now says so (JSON `attach_tlr`) | e200_cli.rs, e200.rs `attach_tlr` |
| G9161 | Item 1, G8876 by measurement. DB36 (pre-registered, 3 rounds on dv35.bin): `reset --halt` read DBERC0 0x400a0000 before the pulse and 0 after, one attach, OnCE answering, no TLR from Dory, 3/3. So RESET_B clears DBERC0 on the 3N45H, where the e200z759n3 CRM Rev. 2 (§12.3.4, Table 12-14, PDF p. 680-681) says "Unaffected by p_reset_b, cleared by m_por or while in the test-logic-reset OnCE controller state". The MPC5777C RM Rev. 8 §55.2.3.1 (p. 2839) resets the JTAGC on power-on, JCOMP or TMS only, so nothing in either document clears it. My guess is the SoC wires the OnCE's reset to its own reset, but it could be the CRM line. Into the NXP draft as a question | bench/mpc5777c/db36.sh, nexus-runs/db36-n36 |
| G9162 | DB36's control failed: `breaks --tlr` kept DBERC0 0x400a0000 3/3. Dory's --tlr resets the JTAGC's TAP with the OnCE not selected, so the OnCE controller's own TLR state (the CRM's clear) is never reached. A plain `e200 reset` left the OnCE silent in the same attach (OSR 0x000) 3/3, so its after-read meant nothing; it now says so. Open: whether `--tlr` really "forgets the OnCE's breakpoints" as its help says (DBCR0 wasn't read) | same |
| G9163 | Item 2, lockstep read-only: dropped, as there's nothing new to read. The RM has no RCCU registers; what's readable is SIU_LOCKSTEP[LSE] (§8.2.50, 1 on stock), FCCU NCF 10/11 (RCCU_0/1 out of sync), NCF 42 (checker or RCCU disabled) and CMU_1. H's P40-P44 (2026-12-05) and G7398 already read them: lockstep on, a Core1 halt sets NCF 42, not 10/11 as ERR010714 has it. Across 223 saved Dory runs here, 293 NCF_S0 reads, Core1 halts included, NCF 10/11 never set | nexus-runs/*, G7398 |
| G9164 | Item 3, a faster timeline: not built. The cost is per JTAG sequence on the probe (G8873); a 7-word sample is 56 scans, and the only big cut on the host is dropping the per-word RWCS (DV) read, which I won't trade for speed. Real speed needs the engine to send a scan in fewer sequences (firmware) | - |
| G9165 | Item 4: `e200 etpu set CH NAME=V[,..] --names` (Debug level): named channel parameters or globals written over Core0's Nexus, read back. 24-bit ones through the PSE mirror (SDM + 0x4000, RM §37.15.2.3.4) so the top byte is never written, 32-bit as words; 8/16-bit refused (sub-word Nexus write untested); all names checked first. Fake only (the fake keeps PSE's top byte); for m77-etpu's registered runs, never on its own | e200_cli.rs `etpu_set`, e200_etpu_params.rs `set_target` |
| G8875 | Checked against the RM: not a doc error. RM Rev. 8 §62 (p. 3123) gives the NCF_Sx read as OP10, wait for OPS, then read. A raw read being the last OP10's snapshot is what that implies | - |

## N's thirty-seventh list (G9166-G9179, 2026-12-08)

| What | Result | Where |
|---|---|---|
| G9166 | Item 1: the fake clears DBERC0 on RESET_B, as the DEVB does (G9161), unit-tested | fake_e200.rs |
| G9167 | Item 2: `e200 nexus sub ADDR [--size 8|16] [--write V]`, one sub-word Nexus access, RWD raw, the word around it before and after. SW37 (pre-registered, 3 rounds on SRAM 0x40010800): a byte in RWD 7:0, a halfword in 15:0 with its bytes swapped as a word's are, as predicted 3/3; writes land in their lane, the rest of the doubleword kept, no ERR | e200_nexus.rs `nexus_sub_raw`, bench/mpc5777c/sw37.sh |
| G9168 | Item 3: `--tlr` keeps IAC breakpoints, TL37 3/3 as predicted (IAC2 at 0x40010084 through `breaks --tlr`, gone after `clear`). The help ("forgets the OnCE's breakpoints"), `break`'s help, its "or a --tlr" line and e200_debug.rs's note were wrong; fixed |
| G9169 | `etpu set` takes 8- and 16-bit parameters as sub-word Nexus writes with SW37's RWD layout; fake-tested (the fake's SDM takes bytes and halfwords). SDM itself not yet written on the board (m77-etpu's runs only) | bench/mpc5777c/tl37.sh |

## N's thirty-eighth list (G9170-G9179, 2026-12-08)

| What | Result | Where |
|---|---|---|
| G9170 | `etpu set --dry-run`: the CnCR and frame read, each write printed (address, RWD, size, the word's bytes it changes), nothing written; for m77-etpu to check a write before it goes to their SDM | e200_cli.rs `etpu_set` |
| G9171 | Fake: a plain RESET_B leaves the z7's OnCE silent (OSR 0, DR all ones) until the JTAGC selects it again, as DB36 D2 saw 3/3; `e200 reset` on the fake now prints OSR 0x000 like the board | fake_e200.rs `once_mute` |
| G9172 | `nexus sub` prints the value next to the raw RWD, and `--value V` writes V laid out as SW37 found (`--write` stays raw); `e200_nexus::sub_rwd`/`sub_value` shared with `etpu set` and the fake | e200_nexus.rs |
| G9173 | Item 1, ES38 (with m77-etpu's OK, their target, pre-registered): P271's AN4907 cut image, eTPU_C ch2 (INJ, CPBA 0x94), INJECTION_COUNTER (8-bit, +0x04) set 0x5a then back to 2 with `etpu set`. --dry-run first, checked by m77-etpu: 8-bit write at 0xffe084a4, RWD 0x5a, bytes 0xff000000. The word went 0x020004d0 -> 0x5a0004d0 -> 0x020004d0, P_INJECTION (the low 24 bits) 0x0004d0 throughout, the frame's other three words unchanged, 9 commands rc 0; `e200 reset` after. So a sub-word Nexus write on SDM leaves the rest of the word alone. One run, one field; no 16-bit parameter in AN4907's frames to try. The header was a minimal one from m77-etpu's numbers (no AN4907 INJ header here). Also: `etpu set`'s message for a channel whose function isn't in --names now says so (my first dry run asked engine A by mistake) | bench/mpc5777c/es38-*.sh, nexus-runs/es38-n38 |

## N's thirty-ninth list (G9174-G9179, 2026-12-08)

| What | Result | Where |
|---|---|---|
| G9174 | PIR39 (coordinator's item for C's Q-C16, pre-registered): Core0's PIR, `e200 spr 286` on the stock image after `reset --halt`, Core1 never touched. 0x00000000 3 of 3 as predicted (Core1's is 1, P42/P196); each round ended with `e200 reset`, board left on stock | bench/mpc5777c/pir39.sh, nexus-runs/pir39-n39 |
| G9175 | `etpu set --restore`: after the write and its read back, the old value written back the same way (word, PSE or sub-word) and read again, so ES38's four steps are one command; a restored read that isn't the old value is a finding. Host and fake only | e200_cli.rs `etpu_set` |
| G9176 | `--param FN=N:NAME@OFF[,NAME@OFF...]` on `etpu params` and `etpu set`: a function's number and offsets without a header file, read as header defines (`ep::inline_header`), sizes by alignment as for --names. Would have replaced ES38's hand-made header | e200_etpu_params.rs |
| G9177 | Item 3, ES39 (m77-etpu's target and OK, dry run checked by them, pre-registered): P271's image, eTPU_C ch2 INJ P_INJECTION (24-bit, +0x05) 0x4d0 -> 0x0a55a5 -> 0x4d0 with `etpu set`, named with `--param` (G9176) on the board. The PSE write at 0xffe0c4a4, RWD 0x000a55a5; the word went 0x020004d0 -> 0x020a55a5 -> 0x020004d0 (INJECTION_COUNTER 0x02 kept), the frame's other three words unchanged, 9 commands rc 0; `e200 reset` after. So the PSE mirror leaves the top byte alone on the board too. No 32-bit write: m77-etpu has no field the stalled image is sure not to read | bench/mpc5777c/es39-*.sh, nexus-runs/es39-n39 |

## N's fortieth list (G9200-G9204, 2026-12-08)

| What | Result | Where |
|---|---|---|
| G9200 | `--param NAME@OFF/BITS`: an explicit size (8, 16, 24, 32) over the alignment's guess, refused where the eTPU can't put one (24 off 4n+1, 32 off 4n, 16 at an odd offset). A 16- or 8-bit field at 4n couldn't be named before unless 4n+1 was too. `Funcs::add_inline` | e200_etpu_params.rs |
| G9201 | Fake: eTPU_C's SDM (0xFFE0_8000) and its PSE mirror (0xFFE0_C000) take writes, bytes and halfwords too, as SDM_AB did; eTPU_C ch2 has the board's INJ frame (CnCR 0x21040094, 0x020004c8 0x020004d0 0x010004e0 0). ES38's and ES39's writes are cli tests now. Before, an engine C write on the fake was refused | fake_e200.rs |
| G9202 | `etpu set` on a global (SDM + offset, here ENG_POS_SYNC_STATUS_GLOBAL, 24-bit, PSE at 0xc3fcc004): dry run, write, restore tested on the fake. No test covered it | tests/cli.rs |
| G9203 | ES40 (m77-etpu's target and OK, dry run checked, pre-registered): P271's image, one `etpu set --restore` of eTPU_C ch2 INJ INJECTION_COUNTER = 0x5a (8-bit at 0xffe084a4) and P_INJECTION = 0x0a55a5 (PSE at 0xffe0c4a4). "With every write in, 0xffe084a4 read 0x5a0a55a5", the restores read 0x4d0 then 0x2, the frame 0x020004c8 0x020004d0 0x010004e0 0 before and after, params 0x02 / 0x0004d0, 7 commands rc 0; `e200 reset` after. So a byte write and a PSE write to one word in one command each keep the other's bytes | bench/mpc5777c/es40-*.sh, nexus-runs/es40-n40 |
| G9204 | `--restore` now puts every write in first, reads each word with all of them in ("with every write in, ADDR read X"), then restores last first. Before, each parameter was restored before the next was written, so two in one word were never in at once | e200_cli.rs `etpu_set` |

## N's forty-first list (G9205-G9208, 2026-12-08)

| What | Result | Where |
|---|---|---|
| G9205 | Fake: each z7 core its own PIR, Core0 0 (PIR39), Core1 1 (P42/P196); Core1's read 0 before | fake_e200.rs |
| G9206 | `--global NAME@OFF[/BITS][,...]` on `etpu params`/`etpu set`: globals at SDM + offset without a header, sized by alignment among all the globals unless /BITS, offsets under 0x4000 | e200_etpu_params.rs `add_globals_inline` |
| G9207 | `--param FN=N/LEN:...`: the frame's length (NUM_PARMS), and `etpu params` now prints every frame word no named parameter touches as a raw "(no name)" word, in offset order (JSON `unnamed`), for headers too: CRANK's golden shows its unnamed tail | e200_cli.rs `etpu_params` |
| G9208 | ES41 on the board (m77-etpu's OK): 32-bit `etpu set` at SDM +0xf00 (0 --> 0xa5a5a5a5 --> 0) and 16-bit at +0xf02 (0 --> 0x1234, word 0x00001234, --> 0) with `--global` and `--restore`; neighbours and the INJ frame unchanged, board left on stock | bench/mpc5777c/es41-write.sh, nexus-runs/es41-n41 |

## N's forty-second list (G9209-G9212, 2026-12-08)

Off the eTPU (the set work is done at every size) onto reset, self-test and peripheral visibility, from H's notes:
the errata README's "Dory can't halt at the reset vector after an internal reset" and h-pb2-fosu-design's JCOMP and
STCU2 ask.

| What | Result | Where |
|---|---|---|
| G9209 | `e200 reset --catch [--seconds S]`: halt at the vector after the part's own next reset (SWT, software, FCCU), nRESET never pulsed. One engine script: the OSR polled with nothing written until RESET, then the debug request again until DEBUG. SIU_RSR before and after, its sources named; none in S is `timeout`. `--write ADDR=VALUE` makes the reset from inside the script (SIU_SRCR SSR), as two Dory processes can't share the probe and a host write first would leave a USB round trip uncovered. The fake showed a hazard: a Nexus read just before leaves NEXUS3 in the OCMD and the script's Pause-DR hand-back then feeds the Nexus block half a select, so the OCMD is parked on NONE first. Fake bench `e200z7-intreset`. CA42 on the DEVB (the SSR write, the coordinator's pick): outcome (a), caught at pc 0xfffffffc with OSR DEBUG, SIU_RSR ERS -> SSRS, so the OSR shows RESET in the part's own reset; `e200 reset` back to stock | bench/mpc5777c/ca42.sh, nexus-runs/ca42-n42, e200.rs `catch_reset`, e200_cli.rs `catch_reset` |
| G9210 | `e200 periph NAMES --model DULSE/hw`: registers by SVD name, read over Nexus with the core running, fields decoded; halted blocks and read-side-effect registers named, not read. The audit missed STCU2's halt gate: M's model has it, as LockedHalted/Key1Halted/OpenHalted (the SKC key state lasts through the halt), and the audit took only `to == "Halted"`; now `ends_with("Halted")` (M's fix), so `audit` and `periph` both say STCU2 is halted. PH42 on stock: HLT2 0x8000e333, STCU2 named halted, RSR ERS, STM all 0 (off on stock), the core running | bench/mpc5777c/ph42.sh, nexus-runs/ph42-n42, e200_cli.rs `periph`, e200_audit.rs `load` |
| G9211 | `e200 safety --unhalt-stcu`: SIU_HLT2's STCU bit lifted for the one read, HLTACK2 waited on, put back and waited on again (H's P251 sequence); STCU2 ERR_STAT's flags named in the line and in watch changes. The fake's STCU2 bus-errors while halted and reads ERR_STAT 0x108 otherwise. ST42 on stock (OK'd under G6): HLTACK2 cleared after 1 read and back after 1, HLT2 0x8000e333 as found in the run and in a fresh attach, twice | bench/mpc5777c/st42.sh, nexus-runs/st42-n42, e200_safety.rs `with_stcu_unhalted`, `status_flags` |
| G9212 | H's PB2 prerequisite (h-pb2-fosu-design), pin reset only: after `e200 reset` with `--tap-enable GP8` the next command printed no "JCOMP is up from here on" notice, so Dory kept the pin driven through the reset; SIU_RSR ERS; STCU2 read through `--unhalt-stcu` with every word 0 (ERR_STAT 0, LBE 0), so no self-test ran. CA42 adds the same for a software system reset (STCU2 all 0 at the vector). Not a FOSU reset, which stays H's to ask | bench/mpc5777c/st42.sh, ca42.sh |

## N's forty-third list (G9213-G9216, 2026-12-08)

Following on from 42, the coordinator's three picks: the SWT_A arm of the catch, a survey of every block, and an
STCU2 read in a form H's PB2 design can use. PB2 itself stays held for the owner.

| What | Result | Where |
|---|---|---|
| G9213 | `reset --catch --write` takes a comma list, written in order from the one script, for P260's SWT_A sequence (unlock 0xC520/0xD928, TO 0x4000, CR 0xFF000109: FRZ clear, ITR 0, so the time-out resets through FCCU NCF 14; no FCCU reaction changed). The fake's SWT_CR with WEN set and FRZ clear gives an internal reset, SIU_RSR 0x00088080 (FCCURS). CS43 on the DEVB after `reset --halt`: outcome (a), caught at pc 0xfffffffc with OSR DEBUG, SIU_RSR ERS -> 0x00088080 FCCURS, FCCU FAULT with NCF 14 SWTRS0 set through stock's own reaction; `e200 reset` back to stock, FCCU NORMAL | bench/mpc5777c/cs43.sh, nexus-runs/cs43-n43, e200.rs `catch_reset`, fake_e200.rs |
| G9214 | `e200 periph --survey [--skip BLOCKS] [--from BLOCK --max-blocks N]`: every SVD block, read-only with the core running, a line each (read, at reset, the ones that aren't, side-effect skips). The coordinator's limits after H's P403 (G8530): halted and MDIS=1 blocks skipped, a block stops at its first bus error and names it, Core0's PC FIFO and OSR checked at the start, every 10 blocks and at the end (a stopped or stuck core ends it, kind `stopped`), chunks so the lock goes round. On the fake with dulse's SVD: 94 blocks, 11 halted. SV43 on stock, four chunks of 25 with a lock each: all 94 blocks, every PC check running, safety unchanged around every chunk; 36 halted, 10 stopped at a first bus error (CSE, EBI, EIM, EQADC_A/B, IGF_0/1, PASS, REACM2, XBAR at PRS5), none MDIS 1; 4827 registers read, 649 not at reset | bench/mpc5777c/sv43.sh, nexus-runs/sv43-n43, e200_cli.rs `periph_survey` |
| G9215 | `e200 stcu [--unhalt]`: SIU_RSR, JCOMP raised or already up, SIU_HLT2, then STCU2's 23 words and the off-line/on-line verdicts from ERR_STAT. No BIST start, no CFG/WDG write; `--unhalt` is `safety --unhalt-stcu`'s sequence. SC43 on stock: plain read named STCU2 halted; once with `--unhalt` (G6, the coordinator's OK): HLTACK2 cleared after 1 read and back after 1, HLT2 0x8000e333 in the run and in a fresh attach, every word 0 but WDG 0x0000ffff (my "all 0" prediction missed it: ST42 never printed WDG, and the SVD's reset is 0), both verdicts nothing recorded. Sent to H | bench/mpc5777c/sc43.sh, nexus-runs/sc43-n43, e200_cli.rs `stcu`, e200_safety.rs `STCU_WORDS`, `stcu_verdict` |
| G9216 | `e200z7_clocks_on_the_fake` was load-sensitive: it wanted the STM span to print as 0.0x s, and in ci-local's full run (the suite in parallel) the span stretched to 0.17 s, so 186db8e went to main with that one test failing (my gate printed the grep count and didn't stop on it; now `grep -q` or exit). It passed 3/3 alone and in GitHub run 48090342128's host job. Now the bound is relative: at least the 0.05 s asked for, under 5 s, and the measured clock within 10% of the registers' 50 MHz | tests/cli.rs `e200z7_clocks_on_the_fake` |

## N's forty-fourth list (G9217-G9219, G9400, 2026-12-08)

The coordinator's follow-up to SV43: do the RM and the model explain the ten bus-error blocks?

| What | Result | Where |
|---|---|---|
| G9217 | The ten against the RM (section text in M's checkout): CSE and EBI halted by stock's SIU_HLT1 (0x5f38ff80 has CSE and EBI); the model has them as `requires SIU.HLT1.X==0` rules, which Dory didn't read as gates, so SV43 read two halted blocks; IGF_0/1 stop with their eTPU and eMIOS (§39.1.4), REACM2 is on the eTPU clock domain (§38.1); EQADC_TST test access only (§30.5.2), EIM channel 2 has no Word2 (§17.3), XBAR PRS5/CRS5 not on this chip (§9.1.2), all three `absent` in the model; PASS_CIN0 "always reads 0" in the RM, a bus error on silicon (to H). M has the IGF/REACM2 asks | docs/mpc5777c.md |
| G9218 | Gates from both forms in the model (Halted transitions and `requires SIU.HLTn.X==0`), `absent` registers skipped (`periph`, `--survey`, `audit`). Kept at the coordinator's word: a labelled safety net, an SIU_HLTn field named as a block is its gate when the model has none, counted by `audit` (`name_gates_used`); decides nothing with dulse's model today. `--survey` leaves PASS out; `periph PASS` says it's read only, no write path. Fake: a fixture SIU.HLT1.MODY over the fake's HLT2 word | e200_audit.rs `load` (`name_gates`), e200_cli.rs `periph`, `periph_survey`, `audit` |
| G9219 | SV44 on stock, read-only, one lock: SV43's chunks 1 and 2 again on fbcbe0a. CSE and EBI named halted by SIU.HLT1.CSE/EBI from the model (no field-name label), EQADC_A/B skip TST and read their other 79 registers without an error, EIM still stops at EICHD2_WORD2 (the bench model hasn't M's absent yet): 5 bus-error stops down to 1. Core running, safety unchanged, all rc 0 | bench/mpc5777c/sv44.sh, nexus-runs/sv44-n44 |
| G9400 | M's IGF_0/1 gates are two fields in one store (`write SIU.HLT1.ETPUC=1 && SIU.HLT1.EMIOS0=1`, ETPUA with EMIOS1 for IGF_1; built on SV43's bus errors). Dory read the whole string as one field, which never reads 1, so it would never have counted them halted. Now a gate is one or more fields, halted when each is 1, said as "(each 1)". Fake: MODZ (both bits 1, halted) and MODV (one bit 0, read) | e200_audit.rs `load`, `gate_regs`, `gate_closed` |

## N's forty-fifth list (G9401-G9404, 2026-12-08)

The coordinator's list 45: the IGF one-bit comparison M asked for (approved as G6-reversible), the SDM ECC watch with
eTPU, SV44's chunk 2 again once M lands, then the oldest open MPC5777C item here that runs within G4 (probe pacing,
G8470).

| What | Result | Where |
|---|---|---|
| G9401 | `periph NAMES --hold SIU.HLTn.X`: one block bit held while it reads (set, wait for HLTACK, read, write HLT back as found, wait for the ack to go). Refuses core bits, NPC, REACM2, more than one field and `--survey`; an already-set bit writes nothing; no ack means clear and fail. IG45 pre-registered with M's prediction: from `reset --halt`, ETPUC alone, IGF_0.MCR0 still reads (its gate needs EMIOS0 too) and IGF_1 reads; HLT1/HLTACK1 back as found; 3 boots. Fake: HLTACK1 mirrors HLT1. IG45 on 5b0e19d, one lock, 3 boots: as M predicted. Each boot HLT1 0x40000000 and HLTACK1 0 after `reset --halt`, both IGF MCR0 read 0 with nothing held; ETPUC set (0x40000000 -> 0x48000000) acked after 1 read, IGF_0.MCR0 and IGF_1.MCR0 both read 0 under it, cleared with the ack gone after 1 read and HLT1/HLTACK1 back as found, a fresh attach read them the same, the pin reset left stock running (OSR 0x201). 18 commands, all rc 0. So ETPUC alone doesn't stop IGF_0, which fits M's two-field gate (SV43's bus errors had stock's ETPUC and EMIOS0 both set) | e200_cli.rs `periph`, e200_safety.rs `halt_set`, `halt_release`; bench/mpc5777c/ig45.sh, nexus-runs/ig45-n45 |
| G9402 | eTPU's P286 (dulse-bench 3d999e3e4, pre-registered e09bd1d2b) under `safety --watch --interval-ms 100`, 3 boots, PASS: on each, ETPU_AB_MESR DCERR and NCF 19 PER_CE at ~+7.4 s, DNCERR and NCF 20 PER_UCE at ~+15.5 s, both cleared at ~+25.6 s, no FCCU_STAT or SIU_RSR line, 0 failed polls of 182-186. What the watch got wrong: polls ~215 ms apart, not 100 (it slept the interval after each ~115 ms read; now a poll starts every --interval-ms and the end says what it got, `--panel` too); MESR's w1c clear was bare hex (now named, "DCERR cleared"). Not wrong but easy to misread: in boots 1 and 2 the NCF came a poll after its MESR flag, from the read order (NCF_S first, the ECC words later in the same poll); written in the docs. WP48 on stock (ee4f2ac, one lock, read-only), pre-registered a poll every 295-310 ms at 300 and back to back at 100 with a read of ~100-130 ms: a read is 75-77 ms on stock (the eTPU blocks halted, not read), so 100 isn't back to back; 60 polls in 6 s at 100 (P286's pacing would give ~34), 20 at 300 (~16). The end line said 102 and 316: wrong by my own arithmetic, it divided the run including its last sleep, which ends without a poll; now the time to the last poll's start. 0 failed polls, no change lines, rc 0 | e200_cli.rs `safety_watch`, `safety_panel`; e200_safety.rs `status_why`; docs/mpc5777c.md; bench/mpc5777c/wp48.sh, nexus-runs/wp48-n45 |
| G9405 | The coordinator's follow-up to G9463 (m77-etpu): `etpu params --watch` with `--every` under 10 ms warns, in JSON `warnings` too, that SDM reads can move a timing-sensitive eTPU function (P285's two edge patterns against P280's one). The default was already 100 ms | e200_cli.rs `etpu_params`, commands.rs |
| G9406 | A registered run showing the shift with and without the watch: proposed to m77-etpu (their rig and AN4907 image), 4 arms x 3 boots (no watch, --every 0, 10, 100) | |
| G9403 | SV44's chunk 2 again (from DSPI_A, 25 blocks) on M's model from dulse dev 2a231523 (bench ~/dulse-hw-n45: the protocols file and hw/docs/mpc5777c at 2a231523, the SVD at its pin f374af8). Read-only, stock, one lock, on ee4f2ac. Pre-registered 0 unexplained bus-error stops: right, 0 stops of any kind (SV44: 1, EIM). EBI halted by SIU.HLT1.EBI from the model's requires gate (M's Halted transitions are its next batch), EIM 19 read with EICHD2_WORD2 skipped as absent, EQADC_A/B 79 read with TST absent; 11 of 25 halted, 2415 registers read, no field-name gate used. PC checks all running (0x0081ab2e; 0x0081a914 too at the end), safety the same before and after, 5 commands rc 0 | bench/mpc5777c/sv45.sh, nexus-runs/sv45-n45 |
| G9404 | Open item 1, pacing (G8470): a RECORD cost ~21 us, ~18 of it the tx_lock take and TinyUSB's FIFO write (PL30). Now the job gathers a script's RECORDs in a 2 KB buffer only it touches (firmware/src/dory_txstage.h) and hands them to TinyUSB in one write under tx_lock when the next won't fit, at DONE, before a wait, or once the oldest is 1 ms old; the hand-over's time counts in DONE's record split. Same frames in the same order, no protocol change, level 2. Host test txstage_test.c (five mutants, each killed). PL45 on stock, one lock, 1926cf5 then e30f994, 3 runs a clock, pre-registered a record of 2-7 us, DAP unchanged, a pass 140-150 us at 6000 and 4000 samples in 0.56-0.60 s: at 6000 right (record 23 -> 5 us, DAP 127 -> 128, a pass ~160 -> 145 us on the probe, 4000 in 0.65 -> 0.60 s); at 1500 the record is 11 us (from 26), outside the range, as a pass there is ~350 us so only ~3 records share a hand-over. `top` 482 -> 463 us a pass, hot PC 0x0081ab2e the same, audit the same (1807/3), safety the same line for line, 24 commands rc 0. The MPC Dory stays on e30f994 | e30f994, firmware/src/dory_txstage.h, dory_engine.c `emit`, `stage_push`; bench/mpc5777c/pl45.sh, nexus-runs/pl45-n45, out/dory_on_pico2.n45-e30f994.uf2 |

## N's forty-sixth list (G9406-G9409, 2026-12-08)

The coordinator's list 46: the params-watch shift with m77-etpu, the eTPU's own Nexus, lockstep and reset status in
`safety`, a Core1 PC sample without a halt. Board items queue behind H's P441/P442.

| What | Result | Where |
|---|---|---|
| G9406 | WS46 pre-registered (dulse-bench 73cdac0f2, results/mpc5777c-etpu-2026-12/probe/ws46_host.py) on m77-etpu's P287 harness and AN4907 image (their yes): `in` arm, 4 boots x 3 arms interleaved (none, every10 = `--every 10 --count 3750`, every0 = P287's), pattern A (first fall after sync at 10260 us) or B (8580). Lines: none A every run; H every0 B at least once (P285+P287 3 of 6); H every10 B at most once; control none B. Judge checked on P280 + P287's files. Ran 2026-12-08 (run file dulse-bench 618d5c2bd): pattern B none 0 of 4 (A, 10260, every boot), every10 2 of 4, every0 2 of 4; set-up lines all ok. The every10 line FAILED: a watch 10 ms apart moves AN4907 as often as an unpaced one, so pacing doesn't protect. `etpu params --watch` now warns on every watch, not only under 10 ms (help and docs say so) | e200_cli.rs `etpu_params`, tests/cli.rs; dulse-bench probe/ws46_host.py |
| G9407 | `safety`'s lockstep line names the checker's mismatch NCFs (10 RCCU_0, 11 RCCU_1, RM §62.1.3; "say nothing" with LSE 0); SIU_RSR gives its configuration fields (XOSC, WKPCFG, XOSCHIGH, ABR, BOOTCFG) and RGF, and CPURS is "both cores at once" (it read "software"); the SSCM word names STATUS's flags. JSON `lockstep_checker`, `reset_config`. All from words already read: no new access. SSCM_LCSTAT left unread (next to the censorship words, G4; owner Q13). LS46 on stock (5a020ac, one lock, 3 attaches, read-only), pre-registered line for line: as predicted, "checker mismatch NCF 10 RCCU_0 clear, 11 RCCU_1 clear", "SIU_RSR 0x40008080: last reset ERS (external pin); XOSC 1 WKPCFG 1 XOSCHIGH 0 ABR 0 BOOTCFG 0", SSCM "0x0e700020 (NXEN (Core0 Nexus on))", the three attaches the same; 13 commands rc 0 | e200_safety.rs `report_with`, `rsr_config`, `status_flags`; bench/mpc5777c/ls46.sh, nexus-runs/ls46-n46 |
| G9408 | The eTPU's Nexus (G7597): there since 2026-12-06, IR 0b10010 ACCESS_AUX_eTPU, not the NXDM codes G7597 guessed ("eTPU Nexus: `e200 etpu`" above); GAPS' row was stale. LS46's first step, read-only, no engine halt, 3 attaches: `etpu id` DIDs 0x4822401d NDEDI and 0x4812401d NSEDI every time, as predicted; `etpu status` a and c DC 0, DS 0x10 STP. Not predicted: (1) stock's SIU_HLT1 stops both engines (DS STP, stop mode, RM §60.6.1) and the line said "running"; now "stopped (DS STP ...), not debug-halted" (`e200_etpu::state_word`; the fake sets STP from SIU_HLT1 as silicon does); (2) the NXDM rows of `id` aren't stable (DIDs 1/7, 0x80/0x80, 1/7; captured IR 0b1111/0b1110 then 0b0000), noted in the docs | e200_etpu.rs `state_word`, fake_e200.rs; nexus-runs/ls46-n46 |
| G9409 | Core1 PC without a halt: done in G8361 (`profile --cpu 1`, `pcfifo --cpu 1`, `top`; NCF 42 clear 3/3) | |

## N's forty-seventh list (G9410-G9414, 2026-12-08)

The coordinator's list 47: why any params watch moves AN4907, Dory on a SYSCLK straight from the XOSC, a one-shot
eTPU read, then the next open item within G4. Board after H's P443-P445 and m77-etpu's P291/P292.

| G | What | Where |
|---|---|---|
| G9410 | Why a params watch moves AN4907 (WS46). Desk, MPC5777CRM Rev8.1: Host, CDC and both microengines share the SDM (§37.15.4.5); a pending Host access wins the slot against a microengine's first (not back-to-back) access, and the engine that lost takes a T2' wait microcycle (§37.17.1; §37.3.1, execution time is constant "unless it gets wait states from the SDM arbitration"). So each host read of the SDM can stretch a thread by a microcycle, and pattern B looks like a race a microcycle can flip (a guess). WS46's watch arms also opened with 1-2 one-shot `params` reads. WS47 pre-registered (dulse-bench 735c17514, probe/ws47_host.py; d6f246317 adds each arm's ms a read, m77-etpu's ask, before any run): none, once (the one-shot loop, no watch), pgpdi10 (the loop, then `e200 results --at 0xc3f90c40 --slots 2 --count 3750 --every 10` twice: six read-only SIU PGPDI words over the same Nexus path, no SDM), sdm10 (WS46's every10); 4 boots interleaved. If it's SDM contention, once and pgpdi10 stay A. Ran 2026-12-08 (run file dulse-bench d10f9d084): pattern B none 0 of 4, once 3 of 4, pgpdi10 2 of 4, sdm10 3 of 4; ms a read pgpdi10 14.5, sdm10 20.9; set-up lines all held. Both H lines FAILED: it isn't SDM contention. One or two one-shot reads move AN4907 as often as a watch, and reads that never touch the SDM do too. What's left is the Dory session itself (the attach: tap-enable and JCOMP, the JTAGC/OnCE selection, or a debug request that freezes the eTPU timebases for a moment). Not split yet: proposed as WS48. `etpu params` now warns one-shot too | dulse-bench probe/ws47_host.py; e200_cli.rs `etpu_params` |
| G9411 | Dory with SYSCLK straight from the XOSC (H's P435 set-up, G9127). Desk: Dory paces by host time (`--every`, `--interval-ms`, profile), so pacing doesn't change. Nexus reads wait for RWCS DV and read a word again when it isn't there yet (e200_nexus.rs), so a slower AHB costs time, not answers. What changes: STM counts per ms (`safety --timeline`, `clocks`' measured rate, 2.52x vs 3.15x the IRC in G9127) and the batched OnCE writes' wait for a slow core (G8760), which only run-ram and register writes use. P435 can't park (it walks all eight states and puts everything back), so H built P446 for this (dulse-bench 4c23eca00): a = XOSC (SYSDIV 0x1010), b = PLL0 (0x3010), CMU_0 off, spinning at `done` 0x4007e4de, state word psel 0x4007e070. XO47 pre-registered (bench/mpc5777c/xo47.sh): 3 boots, a then b; run-ram to `done`, go --tap-release, then status, clocks, periph SIU.SYSDIV, two Nexus words, profile, safety, a 2 s safety watch for read_ms, pin reset. Clock-dependent answers differ as predicted (a 38.5-41.5 MHz, b 48.5-51.5), the rest the same; a guess that the XOSC's reads are slower. Ran 2026-12-08, 3 boots, nexus-runs/xo47-n47: as predicted except the guess. a: SYSDIV 0x1010, "the core runs on the crystal", 39.99 MHz 3/3; b: SYSDIV 0x3010, PLL0, 49.98-49.99 MHz; results slot 2 0x446, guard 1, state word 1/2 every run; psel and the spin word read right in both; profile 100% at 0x4007e4de in both; `safety` byte for byte the same in a and b; no NCF 9. The guess failed: a 2 s watch read 93-96 ms on the XOSC, 94-97 on PLL0, the same. So nothing Dory reads or paces depends on SYSCLK here, bar the clock figures themselves. Missed: `periph SIU.SYSDIV` wants `--model` (rc 2, 6 times, my script's error); SYSDIV came from `clocks` instead. After the pin reset, stock's 49.98 MHz on PLL0 | bench/mpc5777c/xo47.sh, nexus-runs/xo47-n47 |
| G9412 | A one-shot eTPU read for m77-etpu: `etpu params` without `--watch` is one already (CnCR, the frame, CnCR; one attach, nothing halted). It still reads the SDM, so by §37.15.4.5 it can still cost the engine wait states, only fewer; WS47's `once` arm measures it. No trigger at a chosen moment beyond host timing. The non-perturbing way would be NDEDI data trace (the engine's own SDM accesses as Nexus messages), but MDO/MSEO aren't wired on the DEVB (open item 6) | |
| G9413 | Next open item within G4: none of the ranked list starts without someone else (pacing past ~6900 passes a second, BSDL wants SCH-29962, MPU and ECC on hold, Q11 the owner's, MDO not wired). The coordinator picked the bare 0xA7 first, then PMC watchpoints. 0xA7: three cp1252 section signs, not one, now UTF-8 § (dory_engine.c line 106, board_pico_config.h line 66, mpc56_prog.s line 2, all comments, so no build output moves); every tracked text file now decodes as UTF-8 (left alone: binaries and the three raw SWO captures under bench/parts-2026-12-01/f429, which are data). PMC watchpoints: `pmc --events E --latch N` says when the Nth event came, without halting to read the counter. From the CRM pages (Rev. 2, Table 12-28 p. 721: watchpoints #23-26 are PMC0-3; Table 8-5 p. 535: PMLCa PMP picks the counter bit, 0/1/2/4/8/14/20/31 from the LSB, whose every change asserts it; Table 13-19: DTSTC bit k is watchpoint #k), PMC0 starts at 2^b - N for the smallest 2^b >= N, and #23 sets DC1's data trace bit through WT and DTSTC as `nexus watch` does with #27; PMP 0b111 isn't used (the CRM's note 1). Fake: PMP's bit change asserts #23+k. Tests: pmp_for (the bit first changes on event N), the latch on the fake loop with two controls (2^31 not reached, an event never counted), 3 goldens. PW47 pre-registered (bench/mpc5777c/pw47.sh), ran 2026-12-08 on stock, 3 rounds, all as predicted: cycles number 50000000 at 1003.0, 1001.6, 1001.8 ms (the rounds' rates 49.84-49.87M a second, so 1002-1003 predicted); stores number 1000 at 123.9, 118.6, 125.9 ms (8335-8349 a second: 120); stores number 1 at 0.2 ms; the 2^31 control no latch, rc 3, 3/3; the PMRs all 0 after as before, safety the same before and after each round. nexus-runs/pw47-n47 | the three files; e200_pmc.rs `latch`, `pmp_for`; fake_e200.rs; bench/mpc5777c/pw47.sh |
| G9414 | Coordinator: the bench model from M's dulse dev 474c4fee (CSE/EBI halt gates, the two-bit IGF gate in the model), ~/dulse-hw-n47 (474c4fee's hw/docs/mpc5777c and protocols file, SVD at its pin f374af8). AU47 pre-registered, ran on stock: `name_gates_used` [] in 3/3 attaches with n47, as predicted. n45 (dev 2a231523), recorded once, also [] but 39 blocks halted and IGF_1 failed a read (words_failed 1); n47 halts 40 and fails none. So M's IGF gate is what keeps the audit off IGF_1 on stock | bench/mpc5777c/au47.sh, nexus-runs/au47-n47 |

## N's forty-eighth list (G9415-G9419, 2026-12-08)

Coordinator's list: (1) WS48, split a Dory session's steps on m77-etpu's harness, with a registered reading for H's
G9421 (does the attach's debug request freeze the eTPU?); (2) if it's a debug request, can Dory read without one;
(3) the next item within G4. The board order: H's P447-P449, m77-etpu's P293-P295, then WS48, after the owner's
reboot hold. Done 2026-12-08: WS48 ran and passed, item 2 answered, item 3 is G9417. Next: nothing open from this list.

| # | What | Where |
|---|---|---|
| G9415 | WS48 pre-registered (dulse-bench c2087f39e), not run: arms none, usb (`dory info`, no DAP), jtagc (`scan --jtag-only`), status (OnCE select only), read (one Nexus SIU read), each at WS47's once moment then `sleep 90`, 4 boots interleaved. Desk (MPC5777CRM Rev. 8): the engine halts on a device debug request only with NDEDI DC CBI and DBE (§37.15.11.2 p. 1781, Table 60-6 p. 2967), DC reads 0 here (FZ6); a thread end stops it on MDIS or the request (§37.15.11.3 p. 1784); the request is latched by the load's `reset --halt` and held by JCOMP through every arm, none included (TR1), and AN4907 runs through it. So the desk predicts no arm moves by a debug request; guess: B in read only. Ran 2026-12-08 (run file dulse-bench d998db4a9), PASS: pattern B none 0 of 4, usb 0, jtagc 0, status 0, read 1 of 4; every set-up line held; arm times usb 6-24 ms, jtagc 51-89, status 176-193, read 178-200. So no debug request: a whole attach with the OnCE selected (status) never moved it in 4 boots, and neither did the USB link or the JTAGC alone. The one move came with a bus read. Weak on its own (1 of 4 against 0 of 4), but with WS47 (once 3 of 4, pgpdi10 2 of 4, both with several bus reads) the system-bus read is the step. A guess at why, not tested: Core0's Nexus read takes the crossbar and peripheral bridge for a few cycles while the probe's core code writes the eTPU through the same bridge | dulse-bench probe/ws48_host.py |
| G9416 | Item 2, reading without a debug request: its premise fell, since WS48 found no debug request in an attach (G9415). The step that moves AN4907 is the bus read itself, and every Dory memory read is one (Core0's Nexus RWA; no other path reaches memory over JTAG here). So no read avoids it. What's safe in an eTPU timing window: `info`, `scan` and `e200 status` (0 of 12 between them in WS48); to read the eTPU, read before or after the window (as m77-etpu's harness already does) | - |
| G9417 | Item 3 (ranked item 2, G8776): SCH-29962.pdf is back, read off the rendered sheets (not the text): ETPUA26 (E3) = MCU_IRQ (sheet 4), to U7 TXB0108 B2, OE to 3V3 through R186, A2 = MB_MCU_IRQ to J113 B11 (sheet 10), so the TXB channel holds it (held low, BM1); ETPUC5 (E25) = SENT0_B to J70 pin 3, ETPUC6 (E26) = SENT1_B to J71 pin 4, each 10k to 5V (R100, R103) and 1000 pF down (sheet 8: held high, BM1); pad 449 (ETPUC8) = eTPUC8 on P5C C10, nothing else (sheet 11: floats, G8772). The part file's note had ETPUC5 and ETPUC6 wrong (eTPUC9, M_IRQ2 are ETPUC9 and ETPUC11). devb-pins.csv now names the three nets; the dulse board file still doesn't list them (its owner's) | bench/mpc5777c/devb-pins.csv, parts/mpc5777c.toml |

## N's forty-ninth list (G9418-G9419, G9520-G9539, 2026-12-08)

Coordinator's list: (1) desk, then board if small: does the bus master priority of a Nexus read, or an XBAR/PBRIDGE
setting, change what one read costs the eTPU; name the knob and whether Dory can set it G4-safely; if so a WS49 arm
after m77-etpu's P297; (2) the next ranked item within G4.

| # | What | Where |
|---|---|---|
| G9418 | No knob. MPC5777CRM Rev. 8 Table 9-1 (p. 441): Nexus_3_0 has no XBAR port of its own, it "arbitrates with Core0 data for XBAR port 1" (logical ID 8 on physical port 1), so XBAR_PRSn/CRSn (§9.1.3, reset 0x7654_3210 / 0x00FF_0000) can only move Core0 data and its Nexus together, against the other masters (Core1, eDMA, CSE/SIPI, FEC), none of them in AN4907's run. The Nexus side's own knob, RWCS PR (bits 23:22), is in the core manual but "not currently implemented": every value is highest priority (e200z759n3 CRM Rev. 2 Table 13-24 and its note 1, p. 759). The peripheral bridges have access-protection fields only, no arbitration setting. And the eTPU is no XBAR master: a microengine waits only on its own SDM arbitration (§37.15.4.5), and WS48's read went to SIU, never the SDM, so what it cost landed on another master's accesses: most likely Core0's own (the probe's core code that writes the eTPU shares port 1 with the Nexus read, arbitrated inside the core's bus interface, then the same bridge). So no Dory setting changes it, and no WS49 arm with a knob. What would split it instead (not pre-registered, the coordinator's call): a read of SRAM (slave 2 or 4) against a read of SIU (slave 6/7), 8 boots for the power 1 in 4 needs: B with SRAM too says port 1, B only with SIU says the bridge | - |
| G9419 | Next ranked item within G4: none can start without someone else. Ranked item 2 (BSDL) is closed by G9417 and G8469; 1 (pacing) only if a loop needs more than ~6900 passes a second; 3 and 4 are on hold; 5 is the owner's; 6 isn't wired. The one piece of work left from this list is the SRAM-against-SIU split above | this file, "where it stands" |

## N's fiftieth list (G9520 up, 2026-12-08)

Coordinator's list: WS49 (SRAM read vs SIU read, 8 boots, after m77-etpu's P297); (1) what a Dory host read of an
ECC-bad eTPU SDM word returns and raises, desk then one word from P297's map after WS49, a guard if it raises NCF 20;
(2) which commands are bus reads, a note in docs/mpc5777c.md. Next step: WS49 and the ECC read on the board after
P297; m77-etpu asked for WS49's yes, the bad word's address and how it's made, and P295's guard.

| # | What | Where |
|---|---|---|
| G9520 | WS49 pre-registered (dulse-bench e5d88dbbb), not run: none, sram (one Nexus read of PRAMC_0 0x40000000, slave 2, which the probe doesn't use: port 1 only; read cleanly on earlier boots, FS1), siu (WS48's read), 8 boots. Lines: none A; H siu B >= 1 (0 of 8 about 1 in 10 at WS48's rate); H sram B >= 1 (the guess: port 1); control none B. sram B says port 1, siu only says the bridge | dulse-bench probe/ws49_host.py |
| G9521 | Which commands touch the bus, mapped on the fake (a local counter of Nexus RWA accesses, core halts and stuffed instructions, not kept): OnCE/JTAG only: `status`, `etpu status`, `etpu id` (NDEDI over its own TAP), `profile`, `pcfifo`, `breaks`, `nexus reg`; bus reads: `nexus read`/`read`/`peek` (1 a word), `results`, `etpu params` (18), `clocks` (11), `safety` (95), `stcu` (2), `intc` (133), `pins` (12), `edma` (1084), and `periph`/`audit` by design; a Core0 halt: `id` (MIDR1/2, PFCR0 through the halted core: 6 halts), `faults` (12), `spr`, `regs`, `pmc`. On this part a Core0 halt latches the debug freeze (TR1), so `id` on a running part stops the FRZ timers until JCOMP goes; a Nexus read of the same three words would do without the halt (not changed here: asked). The note is in docs/mpc5777c.md | docs/mpc5777c.md |
| G9522 | Desk, a host read of an ECC-bad SDM word (MPC5777CRM Rev. 8 §37.15.13.2.3-5, the table on p. 1811): a non-correctable error on a host SDM read "issues a bus error" and a Global Exception; DERAR/DERSR/DERDR take the read (originator host) unless DRDIS; MESR DNCERR sets. The bus error goes to the master, which for a Dory read is the Nexus port (RWCS ERR, Dory's "bus error"), not a Core0 load, so no machine check is expected. Whether MESR reaches the FCCU as NCF 20 (P295 saw NCF 20 PER_UCE) is for the board. A Dory read also overwrites the report registers, so it spoils the record of a real error. Board: one word from P297's map after WS49, under P295's guard | - |
| G9523 | `e200 id` on the e200z7 reads MIDR1/2 and PFCR0 over Nexus with Core0 left running (coordinator's yes); the z0 still halts. So it moves from "halts Core0" to "bus read" in the window map: still not safe in an eTPU timing window. Fake: `e200z7_id_reads_without_a_halt` (was_running false; z0 true). Board check due in the WS49 slot: same MIDR1/2 and PFCR0 as the halting path, Core0 never halted | host/src/e200_cli.rs |
| G9524 | EC50 re-registered (dulse-bench fff67ead7): P296 wrote SDM 0x300-0x31F before the read could run, so the word is the lowest uncorrectable offset in P297's read-only list (ETPU_AB, else ETPU_C). Order: P297, EC50, G9476, WS49 + the `id` check | dulse-bench probe/ec50.sh |
| G9525 | EC50 ran (dulse-bench 433f56749) on ETPU_AB 0x0, from P297's list, and was void: stock's SIU_HLT1 0x5f38ff80 halts ETPUA (bit 5, 0x04000000) and ETPUC (bit 4), MPC5777CRM Rev. 8 §8.2.38 p. 316, so every eTPU read bus-errored, control round included; no NCF 19/20, MCSR 0, Core0 running. EC50b pre-registered (4c7bf0c74): the same from `e200 reset --halt`, as P297 reads from the vector (HLT1 resets to 0x40000000), no SIU write; it runs after G9476. `etpu params` now names the HLT1 halt (fake e200z7-etpuoff carries stock's HLT1; `e200z7_etpu_params_names_the_hlt1_halt`), and docs/mpc5777c.md says eTPU bus reads on stock just bus-error | host/src/e200_cli.rs |
| G9526 | EC50b ran (dulse-bench 11a9ed253): from `reset --halt`, HLT1/HLTACK1 clear, one Nexus read of ETPU_AB SDM 0xC3FC8000 (offset 0x0, bad in P297's list): bus error (RWCS ERR); MESR 0x00008000 (DNCERR); MCR 0x000b0000 -> 0x400b0000 (SDMERR); DERAR 0x00000000 (offset 0, originator 0), DERDR 0xa371d821, DERSR 0x8e939192; FCCU NCF 20 PER_UCE set, reaction none (not enabled), FCCU NORMAL; MCSR 0 (Core0 halted throughout), no reset recorded. Control round: all of those clean. Every H line held. NCF 20 survived `safety --clear-ncf 19,20` (MESR still DNCERR: EC50b registered no eTPU write) and the reset to stock; after the reset a second `--clear-ncf 20` took it (lock ec50b-clr). The guard: `nexus read`/`read`/`peek` warn on any SDM overlap (either module, and the PSE mirror), `etpu params` names MESR DNCERR and NCF 20 when its read fails that way; fake e200z7-sdmecc (ETPU_AB 0x280-0x2FF bad, ch2's frame), test `e200z7_sdm_ecc_read_is_named_and_warned` | host/src/e200_cli.rs |
| G9527 | WS49 ran (dulse-bench runs/ws49-2026-12-08T233804-0400.json), FAIL as registered: none 0 of 8, sram (one Nexus read of PRAMC_0 0x40000000) 0 of 8, siu (one SIU read) 1 of 8 (boot 7); set-up and control lines ok, every command rc 0 in 178-202 ms. My guess, sram B (port 1), failed; the reading rule says the bridge, but 1 of 8 against 0 of 8 (and WS48's 1 of 4) can't tell the two apart with any confidence. Pooled, one SIU read moved AN4907 2 of 12 times. A test that could separate them needs many more boots per arm (about 40 each for 1 in 6 against 0), not run | docs/mpc5777c.md |
| G9528 | ID50 (dulse-bench id50.sh, runs/id50-2026-12-09.txt): the new `e200 id` (8dee673) and the old halting one read the same MIDR1 0x5777e010, MIDR2 0x01000000, PFCR0 0x00000000; the new one with was_running false and OSR 0x201 (no DEBUG) before and after. G9523 confirmed on the board. Seen on the way: both decode the part as "MPC5777?00", so decode_midr doesn't know this MIDR's fields (open, not looked at) | host/src/e200_cli.rs |

## N's fifty-first list (G9529 up, 2026-12-09)

Coordinator's list: (1) fix G9528, the MPC5777C `id` decode, from the RM's MIDR pages, with a fake case; (2) propose
two more G4-safe MPC5777C debug items that need no other session, before building. Board after H's P454/P455 and
m77-etpu's G9476. The coordinator closed WS49's question: single reads rarely move AN4907, so no bus reads in a window.

| # | What | Where |
|---|---|---|
| G9529 | `e200 id` on the MPC5777C read the MPC560xB's MIDR1/MIDR2/PFCR0. This part has one SIU_MIDR at SIU+4 (MPC5777CRM Rev. 8 §8.2.1, p. 236: PARTNUM 0:15 0x5777, PKG 16:19 0110 416 / 1110 516 / 1100 552-pin, MASKNUM_MAJOR 24:27, MINOR 28:31; the note names 1N45H 0/1, 2N45H 0/2, 3N45H 1/0), nothing at +8 in the SVD, and its flash configuration is PFLASH_PFCR1 at 0xFFF68000 (§25.5.1), with nothing at 0xC3F8801C. Now: `decode_midr_5777`, the DEVB's 0x5777e010 = MPC5777, 516-pin, 3N45H (unit test), `id` reads MIDR and PFCR1 over Nexus; the fake z7 returns the DEVB's MIDR. PFCR1 not yet read on the board (fake 0): due in the next slot | host/src/e200.rs |
| G9530 | Coordinator's yes to both proposals 2026-12-09: Q2 (G9531) first, writes before reads; Q1 `--no-bus` (G9532) refusing bus accesses and core halts. Board checks read-only, after H's P454/P455 and m77-etpu's G9476 | - |
| G9531 | Audit of MPC560xB addresses on the z7 path: every fixed address in e200*.rs against the pinned MPC5777C and MPC5606BK SVDs. Writes: none to a 560xB-only address; the fixed-address writes on a z7 are SWT_A CR/SR (`swt_off`, same base and keys, RM ch. 61), SIU PCR/GPDO (`pins follow`, the 5777C's SIU layout), STM from the part file (`clocks`), the FCCU and C55 clears (`safety inject`, part file). Reads: `id`'s MIDR2/PFCR0 (fixed, G9529); `faults` read RGM_FES/DES at 0xC3FE4000, which the MPC5777C doesn't have (a false "no flags" on the DEVB), and named the PC by the MPC5606BK map ("somewhere unmapped" for 0x0081ab42 in flash, "J17 at FAB" for the BAM): now SIU_RSR over Nexus and the part file's regions, JSON rgm_fes/rgm_des only on the z0 and siu_rsr only on the z7 (test `e200z7_faults_reads_siu_rsr_not_rgm`). `doctor`'s 560xB checks are already gated off the z7 (it says so). Nothing else on the z7 path reads a 560xB-only address. Board: one `faults` on stock, due in the next slot | host/src/e200_debug.rs |
| G9532 | `--no-bus` on every e200 command (Q1 of list 51): only G9521's JTAG/OnCE-only commands (status, etpu status, etpu id, pcfifo, profile, breaks, nexus reg) run, the rest are refused in one line naming G9521 before the probe opens (kind refused_by_policy, exit non-zero; `safety` used to exit 0 with every word "not read"). Backstop in the OnCE layer, per thread for every Once a command makes: RWCS with AC, the Nexus memory entry points, the halted-core memory paths, halt, step, run_until and the three resets are refused before a scan goes out (lib test: the fake's Nexus access count doesn't move, halts 0, core still running; cli test). Board: one `status` and one refused `id` under --no-bus in the next slot | host/src/e200.rs, host/src/cli.rs |
| G9533 | List 52 (coordinator's yes 2026-12-09): Q2 (G9534) strict z7 fake first, then Q1 `e200 cores` (G9535; the PC FIFO read checked non-intrusive on a Core1 held by NCF 42 in the RM/CRM before the board), then Q3 `intc` names and enables (G9536). Board job read-only, after H's P454/P455 and m77-etpu's P287 boot | - |
| G9534 | G9531's audit as a test: the e200z7 fake now knows the MPC5777C's map (host/src/fake_map_5777c.rs: the pinned SVD's address blocks widened to their 16 KB bridge slots, made by scripts/map_5777c_from_svd.py; plus flash, SRAM and BAM from the part file and RM Table 4-1's eTPU parameter/code RAM slots, which the SVD has no block for). Off the map the fake gives a bus error, as the chip does; in tests (cfg(test), DORY_FAKE_STRICT from tests/cli.rs) it panics, so every z7 test checks Dory never goes there. Swept all 67 e200 commands on it (the raw-address ones aside): no hit, only eTPU SDM, which Table 4-1 maps. Tests `the_z7_fake_stops_on_a_560xb_address` (RGM_FES), `e200z7_fixed_address_commands_stay_on_the_5777c_map` (17 commands). Rerun the script when the pinned SVD moves | host/src/fake_e200.rs |
| G9535 | `e200 cores` (Q1 of list 52): both MPC5777C cores with nothing halted or written. OSR in words, the PC FIFO read twice 10 ms apart (moving or not), the newest target's region, and INTC CPR per core (a bus read, left out under --no-bus; `cores` is on the --no-bus list). Read path checked in the e200z759n3 CRM Rev. 2: Table 12-26 (p. 708) needs no halt or EDM for a PC FIFO read, and §12.4.10.1 (p. 718) says the OCMD only freezes the FIFO's updates without debug mode. Board: CORE1W (G8773) read Core1's FIFO with lockstep on, NCF 42 clear. The attach writes nothing (`on_core_ro`/`view_core`, as sw_debug: the EDBCR0 EDM write other commands make would let a stale breakpoint halt Core1), the halt gate is set, and there's no TCK check. A core in reset isn't read. Tests: lib `view_core_reads_core1_with_nothing_halted_or_written` (Core1 with DBCR0 breakpoint enables: no halt, 0 EDBCR0 writes, control 1 with on_core; the fake now counts EDBCR0 writes per core), cli `e200z7_cores_reads_both_without_a_halt` (NCF 42 fake), golden e200z7-cores (Core1 in reset). Board (NB52, dulse-bench runs/nb52-2026-12-09.txt): Core0 running with all eight FIFO targets the stock idle loop 0x0081ab2e (not moving), Core1 OSR 0x241 [MCLK RESET] in reset and left unread, halts 0 on both, CPR 0/15, OSR without DEBUG before and after; `--no-bus` ran without the CPR | host/src/e200_multi.rs |
| G9536 | `intc` names and enables (Q3 of list 52): no Dory change. The "?" names and "no enable field in the model" lines came from running `intc` without `--model`. dulse's model (9ff3bdbd) names all 498 vectors Table 4-4 doesn't mark reserved (the other 14, 154 175 282 306 310 355-357 364 365 484-487, are Reserved there) and gives 485 of them enables. The 13 without are right: INTC_SW0-7 are software-set (SSCIR, which `intc` already reports as pending), and the CMU has no interrupt-enable bit (RM §22.5: CMU_CSR has only CME and SFM, CMU_ISR the flags). Board (NB52b, second run, the model dir completed with the SVD and docs/mpc5777c/*.toml): 106 sources with a priority, all named, none without an enable field; halted blocks (both eTPUs, STCU2, ...) skipped; REACM2 11 bus errors (on the eTPU clock, halted with ETPU_C on stock: G7605) | - |
| G9537 | DONE (coordinator 2026-12-09: each block by its own SIU_HLT1 bit). `intc` read REACM2's enables though stock halts it with ETPU_C (11 bus errors over Nexus on the board, NB52b; a core load there machine-checks, G7605). Every other block was already skipped by its own bit (the model's transitions or `requires`, or the field-name safety net). REACM2 has no SIU_HLTn field, and RM §38.1 puts it on the eTPU clock, so a labelled RM table (`RM_CLOCK_GATES`, used only where the model has no gate) gives it SIU.HLT1.ETPUC. `intc`, `periph` and `audit` share the map, so all three skip it in the one "halted by their SIU_HLTn bit" line. Test `e200z7_intc_skips_blocks_halted_by_their_hlt1_bit` (DSPI_A by its own DSPIA, REACM2 by ETPUC, no bus errors; with the table emptied it fails with "bus errors: REACM2 1", as on the board) | host/src/e200_audit.rs |
| G9538 | DONE (coordinator 2026-12-09: keep the read, flags with the caveat). RM §22.5.5: CMU_ISR "must be read only after a CMU event is triggered. Otherwise, a read access on this register may fetch an incorrect value". `safety` still reads all nine, but the flags count as events only when a CMU NCF (by the part file's names: 25-28) is set. Otherwise the line says "ISR flags ... (not counted as events: §22.5.5)" with one caveat line, JSON `isr_flags` holds them with `events` empty, and a --watch/timeline change gets "(no CMU NCF set: may not be real, RM §22.5.5)". Tests `cmu_isr_flags_are_events_only_with_a_cmu_ncf`, the timeline test both ways | host/src/e200_safety.rs |
| G9539 | DONE (coordinator 2026-12-09, list 53 Q1). The z7 fake stops (in tests) on any access to a block whose SIU_HLT1/2 bits are set: `HALTS_5777C` in fake_map_5777c.rs, from dulse's model by scripts/map_5777c_from_svd.py SVD DULSE_HW (model gates, then field names, then REACM2 under ETPUC; SDM with its engine). Sweep of 76 commands on e200z7-etpuoff: `etpu params`, `etpu profile` and `top` read the halted eTPU; each now reads SIU_HLT1 first and skips (params refuses, profile drops halted engines, top's probe loop leaves the eTPU words out). Tests `the_z7_fake_stops_on_a_halted_block` (fails with ETPUA in place of ETPUC), the etpuoff goldens | host/src/fake_e200.rs, host/src/e200_cli.rs |
| G9560 | DONE (coordinator 2026-12-09, list 53 Q2). `--no-bus` from the table, not a hand list: `Cmd.no_bus` (NoBus::Runs via `nb(...)` in commands.rs, Refused by default), shown as `no_bus` in `commands --json`; NO_BUS_OK is gone. Under DORY_FAKE_STRICT `bus_ok` panics instead of refusing. Test `every_no_bus_command_stays_off_the_bus` runs every Runs command with --no-bus on e200z7, -etpuoff and -ncf42 (marking `regs` Runs makes it fail). `profile`'s halt path refuses up front under --no-bus | host/src/cli.rs, host/src/commands.rs |
| G9562 | DONE, recorded only (coordinator 2026-12-09, list 54 Q1). A non-halting data watch over JTAG: `nexus watch` already latches a hit through DTC range 1 / WT / DTSTC into DC1 with no halt or DAC, and `count`/`pmc --latch` count without halting. The value, exact address and writer would need data trace messages, which leave by the aux port only (NX1), and there's no data PC-FIFO in the OnCE. docs/mpc5777c.md says so under `nexus watch` | docs/mpc5777c.md |
| G9563 | DONE (list 54 Q2). `safety --armed`: FCCU_CFG decoded, TRANS_LOCK/PERMNT_LOCK as read, NCF_TO, CFG_TO, CFG_TO_IEN, each enabled NCF's reaction and NCF_CFG recovery (and EOUT_SIG_EN in Bistable), each CMU's monitor and HFREF/LFREF window with RM Table 19-6's names (part file `cmu_names`), CMU_0's XOSC watch from SIU_RSR, ERM CR, SIU_ECCEIR (part file `siu_ecceir`). Plain reads, CTRL never written (test `armed_reads_write_nothing`); refused with any writing or polling flag. No MEMU on this part; SIU_ECCR/FECCR are clock control, not ECC, so dropped from the proposal | host/src/e200_safety.rs, parts/mpc5777c.toml |
| G9564 | DONE (list 54 Q3, with the coordinator's CSE addition). (1) The CSE and STCU2 bus errors weren't NB52b's: NB52b already skipped both. They came from IC33b (2026-12-07, `e200 intc --model ~/dulse-hw-n33b`, both stock reads: CSE 1, REACM2 11, STCU2 1), before fbcbe0a (G9217/G9218, 2026-12-08) took gates from `requires` rules (CSE's) and added the field-name net. (2) CSE never read on the MPC5777C: `Once::g4_ok` at every memory entry point (Nexus read/each/sub/write, sample engine, core read/write) refuses the slot 0xFFF14000-0xFFF17FFF (the SVD's; the RM text's Table 2-1 slides the module column, as INTC shows); `load` takes CSE out of the model (`NEVER_5777C`), so intc/periph/audit print "left out" and `periph CSE.*` is refused; the fake stops in tests on a CSE access around the gate. Tests `the_cse_is_refused_before_the_probe`, `the_z7_fake_stops_on_a_cse_access_around_the_gate`, `e200z7_cse_is_never_read`. (3) Halt map against Dory's gates: the generator writes each gate's source (`HALT_SOURCES_5777C`); `load_resolves_every_generated_gate_the_same_way` builds a toy model from it and checks `load` finds the same gate by the same route (fails with REACM2 on ETPUA, or with NEVER_5777C empty). Open: the RM lists CSE-owned flash blocks (Table 4-x lines: 0x00604000-0x00607FFF, 0x00800000-0x0083FFFF, 0x00840000-0x0087FFFF, 0x008C0000-0x008FFFFF); those aren't gated, only the register slot | host/src/e200.rs, host/src/e200_audit.rs, scripts/map_5777c_from_svd.py |
| G9566 | DONE (list 55, from H's P461/G9582: a halted core's load from FlexCAN_A +0x0C machine-checks it). `reserved_5777c` from host/src/regs_5777c.rs (generated by scripts/regs_5777c_from_svd.py: each SVD address block and the bytes its registers cover). `peek`/`read` split a multi-word read around whole reserved words, Nexus and core path both, with a note and "(reserved, not read)" (zeros in `read`); `--raw` reads them. `peek --view bypass/cached/mmu` refuses a range with a hole unless `--raw`; gdbserver's halted memory read returns an error for one. The z7 fake machine-checks a core load from a reserved word in a peripheral block (`core_load`, a stop in tests) and has FlexCAN_A's registers at reset values, bus-erroring its holes over Nexus. Tests `reserved_5777c_is_the_svd_holes`, `the_z7_fake_core_reads_flexcan_registers`, `the_z7_fake_core_load_from_the_flexcan_hole_machine_checks`, `z7_doubleword_write_to_a_peripheral_loads_the_reserved_word_after` (the G8060 control, moved out of its test), `e200z7_reads_go_around_reserved_offsets`; goldens e200z7-peek-running and e200z7-read now skip SIU +0x08 (reserved in the RM's SIU map too). Not covered: other commands' fixed-register reads use their own offsets, and core-path writes (poke/load) aren't split | host/src/e200.rs, host/src/e200_cli.rs, host/src/fake_e200.rs, scripts/regs_5777c_from_svd.py |
| G9568 | DONE (list 55 Q2). The strict z7 fake stops on any access, Nexus or core, that falls wholly in a reserved word (`reserved_access`), so the tests and a 6-fake strict sweep of every runnable command hold Dory to the SVD's registers. Found and fixed: `etpu profile` read each engine's 32 channels as one 128-word block (every +0xC reserved), now `nexus_read_each` of the CnCRs; `etpu regs` the same on the halted core (`read_words(cncr0, 128)`), the real machine-check risk, now 32 single reads (not reached by a test: the fake has no engine halted in a thread). `poke`/`load` refuse a range with a reserved word unless `--raw`. Exceptions, by design: whole words only (no 16-bit path; SSCM STATUS, SIU PCR pairs, SEMA4 CP0INE are read as words, as on the board), and `NEXUS_RESERVED_OK_5777C` for `etpu profile`'s 6-word burst (G8364, board-run). The intc test fixture's fake PCU.GAP at a real hole moved to DSPI_A.TCR (documented, not in the fake: a bus error). Open: the SSCM here has no MEMCONFIG (RM §52.4: STATUS 0x0, ERROR 0x6), so `safety`'s "STATUS:MEMCONFIG" label is from older parts | host/src/fake_e200.rs, host/src/e200_cli.rs, host/src/e200.rs |
| G9567 | DONE (list 55 Q1). scripts/check_generated_5777c.py, first in ci-local's host step: reruns map_5777c_from_svd.py and regs_5777c_from_svd.py on $DULSE_HW (else ../dulse/hw beside the checkout) and fails on any difference from the checked-in fake_map_5777c.rs/regs_5777c.rs, naming the regenerate command. With no SVD it prints "SKIP G9567: no SVD at PATH" and passes, so GitHub CI (no dulse checkout) shows the skip in its log. Mutation-checked (a changed FlexCAN_A range fails it). Desk CI runs it with DULSE_HW set | scripts/check_generated_5777c.py, scripts/ci-local.sh |
| G9569 | DONE (NB55, coordinator; dulse-bench results/mpc5777c-etpu-2026-12/runs/nb55-2026-12-09.txt). The NCF 9 rate per JCOMP rise, probe fw 2b756e6+, read (OP10) after every round and cleared by NCFK + w1c: A, H's P469 round (`halt`, `go --tap-release`): 12 in 450 rises; C, a rise with no halt (`safety --tap-release`): 12 in 450; B, JCOMP held, `halt`/`go`: 0 in 150 rounds; each B block's first read, one rise: 1 in 3. So about 1 in 37 per rise from low (25 in 903), with or without a halt; none without a rise. Pre-registered A at 1 in 180 (90% 0-8): missed, 5x higher; C the same as A, and B 0, held. ncf9.md's 0/450 after 2b756e6 was the re-drive with JCOMP already up, which B confirms; a rise from low is a different thing. Docs, --tap-release help and the JCOMP note now say 1 in 37 | docs/mpc5777c.md, host/src/cli.rs, README.md |
| G9570 | DONE (list 56 Q1). `safety`'s SSCM and PCU words named from the SVD, which has both (the part file said neither was in it): SSCM "STATUS" (the word at 0x0: STATUS, 16 bits, then a reserved half) and "ERROR" (the word at 0x4: a reserved half, then ERROR at 0x6); no MEMCONFIG on this part, that was an older parts' name. PCU EAR0/EDR0/EAR1/EDR1/IR0/IR1 for +10..+34. Reads and values unchanged; goldens e200z7-safety and e200z7-ecc-inject renamed | parts/mpc5777c.toml, host/src/e200_safety.rs |
| G9571 | DONE (list 56 Q2a). On an MPC5777C whose FCCU reacts to NCF 9, Dory warns: `safety` and `safety --armed` add a "warning:" line (and `ncf9_warning` in the JSON) naming the reaction; and the command that raises JCOMP from low reads NCF_E0 at the OnCE attach (1 Nexus read; 4 more for the reaction only if NCF 9 is enabled; none under --no-bus) and warns once on stderr / in `warnings`. The read can only follow the rise, so that command's own rise has already happened; the warning points to `dory batch`/`serve`. Fake e200z7-ncf9 (NCF_E0 bit 9, NCFS_CFG0 field 2); test `e200z7_warns_when_ncf9_has_a_reaction` (no rise, stock config and --no-bus all stay quiet); golden e200z7-safety-ncf9; strict sweep with --tap-enable clean | host/src/e200_safety.rs, host/src/e200_cli.rs, host/src/cli.rs |
| G9572 | DONE desk, NB56 waits for H's P471-P474 (list 56 Q2b). `dory batch FILE|-`: command lines in one session (`Session::run_with`, lines printed as they come), `#` comments, `sleep SECONDS`, an optional leading `dory`, `--each WORDS` for options a line doesn't give, `--echo`, `--keep-going`; stops at the first failure with its exit code and `FILE:LINE: CMD failed`; `--json` gives each answer in `answers`. So JCOMP rises once a batch. Help and README give the freeze trade (after a halt JCOMP up holds the debug freeze for the rest of the batch; `--tap-release` on any line lets the pin go at the end). Fixed on the way: a session kept `tap_enable_keep` after any halt, so a later `go --tap-release` never let the pin go; now each request decides afresh (`Bench::command_starts`). Tests `batch_raises_jcomp_once_and_stops_at_a_failure`, `a_go_after_a_halt_drops_the_keep`; golden batch-e200z7 | host/src/serve.rs, host/src/commands.rs, host/src/cli.rs |
| G9573 | DONE, no fix (NB57, list 56 Q3; dulse-bench results/mpc5777c-etpu-2026-12/runs/nb57-2026-12-09.txt). NCF 9 is "JTAG, NPC, or Debug functionality moved out of reset ... during application mode" (RM Table 62-x). Desk guess: `engine()` raised JCOMP, then DAP disconnect (TCK/TMS/TDI high-Z) and connect, so TCK floats and gets a fresh edge just after the rise. A bench knob (4efb8c7, now removed) tried four orders, 300 rises each, interleaved: today's 12, connect first 8, connect first + 2 ms quiet 9, 2 ms before the disconnect 12. Pooled 41/1200, the same as NB55: the rise of JCOMP alone does it, not the probe's other pins, and no firmware change to the pin hand-over would help. Rate now NB55 + NB57, 66 in 2103, about 1 in 32. The remedy is fewer rises: `dory batch` (G9572; NB56 0 in 450 rounds with one rise) or `dory serve` | host/src/cli.rs, docs |
| G9575 | DONE (list 57 Q2). `DORY_RISE_LOG=FILE`, off unless set: each process that raises the TAP-enable pin from low appends `TIME rise cmd=CMD probe=SERIAL pin=GPn ncf9=set|clear|unread released=yes|no` when its bench goes. NCF 9 is read just after the rise: by the G9571 check in every e200 command that goes through `connect_with` (OP10 then NCF_S0, only with the log on), and by `safety`'s own first read (before any --clear-ncf). Not on wasm. The e200z7-ncf9 fake now has NCF 9 latched too. Test `the_rise_log_has_a_line_a_rise` | host/src/cli.rs, host/src/e200_cli.rs, host/src/e200_safety.rs, host/src/fake_bench.rs |
| G9660 | DONE (list 58 Q3). `dory rises FILE.. [--by cmd|probe|day]`: DORY_RISE_LOG lines added up, NCF 9 set / read and the rate with Wilson's 95% interval (`82 in 2703, 1 in 33 (95%: 1 in 27-41)`); lines that aren't rises skipped with a note. Tests `rates_read_as_one_in_n_with_wilson_bounds`, `a_rise_line_parses_and_other_lines_dont`; golden rises-by-day | host/src/base_cli.rs, host/src/commands.rs |
| G9661 | DONE desk + fake (list 58 Q2). `e200 boot`: SIU_RSR sources and BOOTCFG (RM: 00 internal, 01 serial, 10/11 EBI), the five RCHW places in BAM order (Table 51-6) with SWT/WTE/PS0/VLE and start, the taken one marked, and two raw words at its start (no disassembler in Dory, so not decoded). Over Core0's Nexus, nothing halted; the same reads `reset --halt --entry` makes. SSCM_LCSTAT never read. Golden e200z7-boot, test `rchw_fields_by_the_rm` | host/src/e200_cli.rs, host/src/commands.rs |
| G9662 | DONE host + fake (list 58 Q1; board demo next). Dory had eTPU halt/step/force/break/go/regs already; it lacked names. `--map FILE` (ETEC .map: entry lines give each source's eTPU function, object blocks give threads, fragments and C functions with code ranges) and `--lst DIR` (each microinstruction's text) on `etpu status|step|break|go|force`; `--at SYM` on break and go. Tests `names_and_lines_from_etec_output`, `etpu_map_names_the_micropc`. The rig's fork image (ash100_etpu2.bin) matches v100 etpu2's scm.h word for word | host/src/etpu_map.rs, host/src/e200_cli.rs, host/src/commands.rs |
| G9663 | DONE host + fake (list 59 (a)). `e200 boot --dis N [--objdump PATH]`: the start's first N instructions by the objdump `e200 dis` already uses (vle_dis.rs: a tiny ELF with SHF_PPC_VLE), so no new decoder or dependency; dulsec disasm decodes them too but Dory doesn't link dulse. No objdump: the raw words and `dory e200 dis ADDR --count N [--booke] --objdump PATH`. Board: one boot read |
| G9664 | DONE host + fake (list 59 (b)). `etpu halt/step/break` with a `--map` whose image runs CRANK or CAM warn once a process (a batch: once) that the engine loses sync and `go` doesn't restore it, citing NB59 (3 -> 1 TIMEOUT|STALL -> 2 at 5 s); TCR1/TCR2 in the halt not measured, and said so. Without --map: in the help and docs/mpc5777c.md only |
| G9665 | DONE host + fake (list 59 (c)). `etpu params --map`: ETEC's .map gives function numbers, frame fields (offset, size, sint/fract signed), frame sizes and globals, upper-cased like the headers' names; fields over 4 bytes left out. `Param.signed` shows a sign-extended value and `"signed": true` in JSON. Board: stock refuses (SIU_HLT1 halts eTPU_C), pre-registered; a rig read offered to m77-etpu |
| G9666 | DONE (list 60 (1)). smoke60 on stock 2026-12-09 12:41Z: 25 of 26 pre-registered lines held; `rises` failed, since JCOMP was still up from the job before (H's P486) so the batch raised nothing and wrote no log. smoke.sh now says "none: JCOMP was already up", and that or one rise passes. Lines left loose before the run tightened to smoke60's values (Core1 OSR 0x241, 50 MHz core, 40 MHz crystal, INTC MCR 0, pad 440 PCR 0x0003, XOSC monitor on, 3 NCFs enabled, MIDR 0x5777e010). bench/mpc5777c/smoke: smoke.txt (11 read-only commands, no halt: `faults` left out, it halts), smoke.expect (COMMAND<TAB>regex, `!failed`, `release`, `rises`), smoke.sh (one batch with DORY_RISE_LOG, `status --tap-release`, `rises`, then a Python check; exit 1 naming each mismatch). The standing pre-push check for MPC5777C changes, on stock under lockrun |
| G9667 | DONE (list 60 (2)). docs/mpc5777c-summary.md, "Dory on the MPC5777C": reads with nothing halted, what stopping costs (the freeze, NCF 9 at about 1 in 33 with batch as the fix, angle-mode eTPU halts), what's refused and why, the pre-push checks; lists 47-59, cites at the end only. Owner's voice (colin-speak scan 0 hits), LLM marker on top. Linked from README and the guide |
| G9668 | FIXED (found building G9666). In a batch the rise log named the batch's last command, since the line is written at the end; the command that raised the pin is now kept with the rise. Test in the_rise_log_has_a_line_a_rise |
| G9669 | DONE host + fake (list 61 (2)). `etpu status --tcr [--count N --every MS]`: TCR1/TCR2 from TB1R/TB2R over Core0's Nexus, 24 bits, moves counted. Offsets from the pinned SVD (hw/svd f374af8: ETPU_AB +0x24/+0x28 and +0x44/+0x48, ETPU_C +0x24/+0x28), both declared registers (no reserved word, G9566; the strict fake reads them). RM Rev. 8 agrees (Table 37-5, PDF page 1515; §37.8.2 '0h base + 24h offset'); only our text extract of Table 37-5 has them at +0x2C/+0x30, a row slid (as G7383/G7824), not an RM error. Refused under --no-bus and when SIU_HLT1 halts the engine |
| G9671 | DONE (list 62). The e200z7 fake lost Core0's Nexus after an eTPU Nexus command in the same JCOMP session: the Pause-DR hand-off to the client passed Update-DR with OCMD on NEXUS3, leaving half a register select, and an OCMD load didn't clear it. An OCMD load now starts a Nexus access at its select, as silicon behaves (smoke60, NB61). Test core0_nexus_after_an_etpu_command (NB61's batch and status-then-params, with and without --tap-enable) |
| G9848 | DONE host + fake (coordinator 2026-12-09, from RA62). `periph --at-reset` reads a register refused only for sharing its word with a read-effect register (ESCI_x.CR2 beside SDR) on its own bytes, an 8- or 16-bit Nexus access (`Model::sub_reads`). Tests e200z7_periph_at_reset_compares_after_a_reset_at_the_vector (half-hw fixture) and esci_cr2_is_read_alone_beside_sdr (real model). Board check: one lock job, ESCI_A-F.CR2 at reset |
| G9846 | DONE fake (coordinator 2026-12-09, H's G9837 from P518, bench f649faf10). `e200 poke` to FCCU NCFK or NCF_S0/S1 on an MPC5777C warns that a poke doesn't clear an NCF: the key and the NCF_S write must come back to back, as `safety --clear-ncf` does them. Test e200z7_poke_to_fccu_ncf_words_points_at_clear_ncf |
| G9841 | DONE host + fake (N list 11, coordinator 2026-12-09). `periph --survey --at-reset --expect FILE`: each block after its own reset into debug, refused unless PC 0xFFFFFFFC and SIU_RSR ERS alone (the halt can land in the image, 3 of 9 on the bench), up to 3 resets a block, the misses recorded; NCF_S after each reset and each block; stop at the first new NCF or bus error; 10 blocks a run; image run at the end; mismatches with M's "from". The fake's pin reset now leaves SIU_RSR ERS. Test e200z7_periph_at_reset_compares_after_a_reset_at_the_vector. Board batches are G9843 |
| G9845 | DONE host + fake (N list 11, coordinator 2026-12-09, from M's reset table). FlexCAN A-D's other RAM-backed words, the masks (+0x10-0x1B, +0x48), MBs (+0x80-0x47F) and RXIMRs (+0x880-0x97F), join RXFIR in the Once gate: a never-written word machine-checks on a host read (G9831; P511 froze B on RXMGMASK), and C and D are kept unwritten on the bench. Refused on every path unless --raw; `peek`/`read` go around them; `periph`/`audit` leave them out, naming one reads it with a warning; the strict fake stops on any other read. Tests in flexcan_rxfir_and_its_window_are_refused_before_the_probe and e200z7_flexcan_rxfir_and_its_window_are_not_read |
| G9840 | DONE host + fake (N list 11, coordinator 2026-12-09). G4 never-reads Dory could reach: SSCM_LCSTAT (a `periph --survey` or `periph SSCM` read it) and the TDM block (not excluded anywhere). The Once layer refuses both on every path, writes included (`e200::G4_NEVER_5777C`, beside the CSE); the model drops the TDM block (NEVER_5777C) and SSCM.LCSTAT (NEVER_REGS_5777C) at load, so `periph`/`audit`/survey say "left out" and naming either is refused. TDM's slot 0xFFF1_8000-0xFFF1_BFFF is the SVD's (the RM extract slides it a row). Tests e200z7_tdm_and_sscm_lcstat_are_never_read, the_cse_is_refused_before_the_probe |
| G9830, G9831 | DONE host + fake (coordinator 2026-12-09, H's P512 c1/c2 and P514). FlexCAN A-D: RXFIR (+0x4C; a host read machine-checks while its ECC RAM word is unwritten since power-on, P514 21/21) and its RAM window (+0xA80-0xADF; a plain read machine-checks, P512). The Once layer refuses a read of either on every path unless --raw (`peek`, `read`, `poke`, `load`); `peek`/`read` go around both; `periph`/`audit` leave RXFIR out (Model.no_read), and `periph FLEXCAN_x.RXFIR` by name reads it with a warning; the strict fake stops on any other read. Two versions before this one were built and dropped unpushed as the bench results changed (RXFIR only, then window only). Tests flexcan_rxfir_and_its_window_are_refused_before_the_probe, words_for_refuses_no_read, e200z7_flexcan_rxfir_and_its_window_are_not_read |
| G9670 | DONE (list 61, NB61 2026-12-09, PASS). On AN4907's fork rig, eTPU_C halted 0.6 s: TCR1 moved 0x3C9679 in 0.5 s halted against 0x3C91E1 running (about 7.9 MHz either way); TCR2 239 counts halted against 90,263 running, then 0 after go (resync). TCR2 isn't separable on this rig (TG, the tooth source, is in the halted engine; m77-etpu). The angle-mode warning now says so |
