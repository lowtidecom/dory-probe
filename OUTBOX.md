# Session E outbox, second round: the owner's Q1-Q4 (branch mpc-e-next, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-11-30, daytime. MPC5606BK 0N13E on the TRK-MPC560xB with Dory 1C3EB85637B5D9F5 (J17 at FAB, not moved);
NUCLEO-F429ZI with Dory D63AAE3CF3F431C4. The first round's outbox (mpc-e-flash) is in git at 2de9ab8.

## Tips (nothing pushed)

- dory-probe `mpc-e-next` (worktree C:\dwt\dory-mpc-e), from master ecf5e74; the commit with this file is the tip.
  `cargo test` in host: all pass (103 lib tests; the flash tests take about 30 s).
- dulse-bench `mpc-e-next` 3d8154800 (worktree C:\dwt\mpc-e-bench), from main: today's runs appended to
  `results/mpc5606bk-flash-2026-11/README.md`.
- Shared files touched: `host/src/lib.rs` (`pub mod tck`), `host/src/main.rs` (`mod tck_cli`, the usage line,
  the `tck-scan` dispatch, `--khz auto` in the SWD and Arm-JTAG connects), `host/src/dap.rs` (`Dap::hz`, the
  clock last asked), `host/src/fake.rs` (three test knobs: `hz`, `stuck_tdo`, `flip_tdo_above_hz`),
  `README.md`, and the firmware's `DAP.c`, `jtag_pio.c`, `jtag_gpio.h`.

## The boards and probes at the end

- MPC5606BK: CFlash CRC-32 0xCAC84817 and DFlash 0xA1BDACBA (the backup's), the shadow sector's sha256
  `0fbba07a...0dee` (the backup's, read twice after the round trip). Core reset, running in the BAM. RGM's
  sticky flags now include F_CHKSTOP from a test at 9.375 MHz (G6792). Lock released.
- NUCLEO-F429ZI: not written (the TCK meter runs from SRAM). Lock released.
- **Both Dorys run fold2** (dory-probe 4baca5d, UF2 sha256 3cb828bc..., below), since late morning; before that the PIO
  batch image (2f1759c, UF2 sha256 0BD66405...). Kept:
  `C:\dev\dulselang\dulse-dory\out\dory_on_pico2.batch-2f1759c.uf2`, `...master-ecf5e74.uf2` (master's
  firmware rebuilt today, 006AD9A0...), and `dory_on_pico2.uf2` (the 2026-11-29 image, 856DF6FA..., the last
  one known to have run before today). The same three are in `C:\dwt\dory-mpc-e\out\`. Going back:
  `scripts\reflash.ps1 -Probe SERIAL -Uf2 FILE`.

## Q1: `--reset-after` (built, run on silicon)

`dory flash-mpc56 write ... --reset-after` and `erase ... --reset-after`: a reset with the core running after the
write is verified. Without it, as before, the core stays halted at reset. On the board: S2 below ended
"reset, running (OSR 0x201 [MCLK])", and so did both DFlash restores.

## Q2: 1 MHz default, and a speed finder (built, run on both boards)

- 1 MHz is the default for every e200 command and for `flash-mpc56` (its 4 MHz default is gone); the Arm JTAG
  commands were 1 MHz already. SWD defaults are unchanged (Q1 below).
- `--khz auto` on the e200 commands, `flash-mpc56`, and the Arm SWD and JTAG connects; `dory tck-scan [--swd]`
  on its own; a `tck` row in `dory e200 doctor`. The sweep goes up from 250 kHz through 13 steps, each a
  different divider (250, 500, 987 kHz ... 7.5, 9.375, 12.5, 18.75, 37.5 MHz run), 3 repeats a step, stops at
  the first step with a failure, and picks the fastest step at or below half the highest clean one. It reports
  the clock asked and the clock run (`tck::jtag_actual_hz`: DAP.c's clock_delay and jtag_pio.c's divider;
  never above the clock asked, as the F429 timed).
- The checks, in the order the coordinator proposed: (a) BYPASS loopback, 8192 xorshift bits through DR with
  every IR filled with ones, TDO scored against TDI delayed by the TAP count found at 250 kHz; (b) the IDCODEs
  against 250 kHz's; (c) on an e200, 256 SRAM words at 0x4000_0000 read by the fast path against a slow read,
  then, only if that was clean, a pattern written and read back (saved first, put back after, the core halted
  for the sweep and resumed if it was running). SWD: the DPIDR and 16 patterns through the MEM-AP's TAR, RAM
  with `--ram`.

**Does (a) catch the 12 MHz loss? No.** On the MPC5606BK, at 9.375 MHz (what "12 MHz" runs at on this probe:
G6786) the BYPASS loopback and IDCODE are clean every time, and the OnCE's SRAM words come back wrong (215 of
256 on the read check). So on an e200 it is (c) that sets the limit. The sweep: clean to 7.5 MHz, picks 4 MHz
(3.75 MHz run), about 10 s. On the F429 (no target-side check) (a) does catch a real loss: clean to 18.75 MHz,
37.5 MHz fails with 4016 of 8192 bits wrong; picks 10 MHz (9.375 MHz run). SWD on the F429: clean to
18.75 MHz, 37.5 MHz fails on the ACK (the sweep leaves the input synchroniser on: G6794).

## Q3: every area, the dangerous ones behind flags (built, tested on the fake; user area round trip on silicon)

`flash_mpc56::AREAS` lists every flash-space area from RM rev 2 Tables 30-4, 30-5 and 30-6, with what it needs,
checked before any DAP command:

| Area | Needs |
|---|---|
| CFlash, DFlash user arrays | nothing |
| Shadow user area 0x0020_0000-0x0020_3DCF | `--shadow` |
| NVPWD0/1, NVSCC0/1, NVPFAPR, NVUSRO and the reserved words between (0x0020_3DD0-0x0020_3FFF) | `--shadow --i-understand-censorship` |
| Any shadow erase while those words hold anything but ones (the sector erases whole; a reset between the erase and the reprogram leaves them erased, Table 5-4's lockout) | `--i-understand-censorship` |
| New words that close JTAG (anything but NVSCC0 = NVSCC1 with CW 0x55AA) | `--i-accept-debug-lockout` as well |
| TestFlash user OTP and NVLML/NVHBL/NVSLL (0x40_0000.., 0xC0_0000..) | `--i-understand-otp`; programmed once a double word, never erased; a programmed double word that would change is refused |
| Reserved space, holes, a range across two spaces | refused whatever the flags |

Before a shadow write the CLI prints the censorship state now and after it in Table 5-4's words for both boot
modes (and notes when the RM's reading isn't in force, as on this board: G6791). Shadow writes that only fill
erased double words are programmed in place with no erase; otherwise the sector is erased and programmed whole,
its words with it, and read back. `dory flash-mpc56 erase cflash shadow` goes through the same checks. The
fake models PEAS, TSLK and the shadow erase, and now logs a second program of an ECC segment; six new tests,
and three mutants (the transient-erase check, the lockout check, the OTP check) each fail one.

On silicon, only the round trip the owner allowed (dulse-bench results README, S0-S3): the shadow read twice
(the backup's sha256), 256 bytes at 0x0020_0100 refused without `--shadow` and then programmed in place with it
(3.2 s, read back), the user area put back from the backup (the sector erased, 0.210 s, `--reset-after`), read
twice: `0fbba07a...0dee` both times. The censorship, password and option words were not written.

## Q4: PIO JTAG path (built; F429 Dory, then the MPC Dory)

The firmware already shifted JTAG_Sequence on pio1, but set the PIO up and handed the pins back to SIO around
every sequence. Now `DAP_JTAG_Sequence` opens a batch (`dory_jtag_batch_begin`) and the PIO keeps TCK and TDI
from one sequence to the next; the pins go back to SIO once, at the end of the command, at the levels the last
sequence left. DAP_Transfer's bit-banged JTAG and the engine's boundary-scan path are untouched.

F429 Dory first (`nucleo-f429.lock`): master's firmware rebuilt and flashed (to have a "before" from known
source), then the batch image. Checked on it: `dory scan` (both TAPs, the split, SWD's DPIDR and AP), the
TCK meter, `tck-scan` JTAG and SWD (the same results on both images), `dory bs ir` with the F42x BSDL (the
same output byte for byte on both images), `dory doctor`. The TCK meter (TIM2 on the F429 timing TDI; 20
commands of six 64-TCK sequences):

| Asked | PIO rate inside a sequence, before / after | Average over the bursts, before / after | Time between sequences, before / after |
|---|---|---|---|
| 1 MHz | 986.8 / 986.8 kHz | 852 / 898 kHz | |
| 4 MHz | 3744 / 3744 kHz | 2861 / 3329 kHz | |
| 10 MHz | 9333 / 9333 kHz | 9375 / 7481 kHz | 13.3 us / about 1.7 us |
| 20 MHz | 18667 / 18667 kHz | 18752 / 12421 kHz | 5.6 us / about 1.7 us |

The meter splits bursts at gaps over 4x the median capture interval. Before, every sequence boundary was such a
gap at 10 and 20 MHz (121 bursts), so the average is the PIO's rate; after, the boundaries inside a command are
too short to split on (41 bursts), so the average includes them: 64 TCK in 8.55 us at 10 MHz against 6.83 us of
shifting, 5.15 against 3.41 at 20 MHz, about 1.7 us a boundary both times.

Then the MPC Dory (`trk-mpc5606b.lock`). e200 block speeds on the MPC5606BK, 64 KB of CFlash read and 32 KB of
SRAM written (with read-back), before (the 2026-11-29 image) and after (batch firmware and the host dwell, below):

| TCK asked | Read before | Read after | Write before | Write after |
|---|---|---|---|---|
| 1 MHz (the default) | 11.2 KB/s | 12.1 KB/s | 10.3 KB/s | 11.0 KB/s |
| 4 MHz | 25.6 KB/s | 31.1 KB/s | 19.8 KB/s | 20.0 KB/s |
| 8 MHz | | 49.5 KB/s | | 25.5 KB/s |

The batch firmware alone, without the dwell, read 1 MB of CFlash at 4 MHz in 27.6 s (38 KB/s, the backup's
sha256), but the same path failed a 64 KB read and the sweep's SRAM check at 3.75 MHz: with the probe's
per-sequence cost gone, three TCKs between a Go and the next OSR capture weren't always enough for the core
(G6788). The fast path now waits in Run-Test/Idle for at least 2 us after each Go (4 us after an `e_stmw`),
counted in TCKs from the clock asked. The write path hardly gains (G6795). `flash-mpc56` on the new firmware:
16 KB into DFlash sector 1 in 2.0 s at 1 MHz and 1.2 s at 4 MHz, and back; the restores verified.

## Addition: cached `--khz auto`, and one folded firmware image (built, not flashed)

The owner's addition to Q2 (leave auto on at the bench) and the hold on flashing:

- `host/src/tck_cache.rs`: `--khz auto` keeps its pick with the target's ID (an e200: the JTAGC IDCODE and the
  OnCE JTAG ID; Arm JTAG: the chain's IDCODEs and IR total; SWD: DPIDR and the APs' IDRs). A later run with the
  same ID does one quick check at that clock (one sweep step: BYPASS 1024 bits and IDCODE, and on an e200 32
  SRAM words read then written) and uses it; a different ID, a failed check or `--rescan` sweeps again. Each use
  says what it did, e.g. `TCK 4000 kHz (cached in probe RAM, ID matched, check ok in 256 ms)`, or with `--json`
  a `{"tck": {...}}` line on stderr. `dory tck-cache` shows the record, `dory tck-cache clear` forgets it;
  `dory tck-scan` stores what it finds. Wired into the e200 commands, `flash-mpc56`, and the Arm SWD and JTAG
  connects (the shared probe layer, not only the e200).
- Where the record lives: the probe's RAM (new Dory op 0x0A, engine version 2), so unplugging forgets it. On
  today's firmware (version 1) it falls back to a host file per probe serial in the temp directory, ignored
  after 8 hours.
- The default is one constant, `tck::JTAG_DEFAULT`, still `Khz::Fixed(1000)` (Q7).
- Measured on the MPC5606BK with the host file (today's firmware): the first `dory e200 status --khz auto` swept
  in 18.8 s and picked 4 MHz (highest clean 7.5 MHz run); the next ones took the cached clock after a 256-257 ms
  check; `--rescan` swept again (19.4 s).
- Tests: the cache logic against a fake prober (scan once, reuse, ID change, kind change, failed check, `--rescan`,
  clear), the record format, the file's expiry, and the e200 prober on the fake e200 (scan, then cached).

The folded image (dory-probe 8c11ede, `out/dory_on_pico2.fold.uf2`, sha256 a9a9bade...), on top of the PIO batch:
- DAP_Transfer, DAP_TransferBlock, DAP_JTAG_IDCode and DAP_JTAG_WriteAbort over JTAG on the PIO (the F429
  session's G6809). The scans are in `firmware/src/jtag_scan.h`, ARM's JTAG_IR/Transfer/ReadIDCode/WriteAbort
  TCK for TCK, written against one shift primitive. `firmware/test/jtag_scan_test.c` runs that same header on
  the host against a model chain (plain TAPs and an Arm JTAG-DP with posted reads, WAIT and ABORT; the DP first,
  last, in the middle, alone): IDCODE, DP and AP writes and reads, WAIT, ABORT, and the TCK count of each scan
  against ARM's. Three mutants (the ACK value, the ACK bit order, one bypass TCK too many) each fail it. Writing
  it caught my own bug: I had compared the ACK with 0x02, where ARM's code compares with DAP_TRANSFER_OK (1).
- DAP_Delay(0) and Delayms(0) return at once (G6802: PIN_DELAY_SLOW(0) counted 2^32 with the wire held).
- `PICO_USB_RESET_SUPPORT_RESET_TO_FLASH_BOOT=1` set in CMake. Note: SDK 2.3 already defaults it to 1, and all
  three builds of today (master rebuilt, batch, folded) link the reboot handler (`watchdog_reboot` called), so the
  batch image on both Dorys may already take `dory reboot`; not tried (the F429 Dory is in use).
- Op 0x0A (the TCK cache) and INFO's engine version 2.
- Builds clean (one warning, in FreeRTOS's port, as before). Not on hardware.

Flashing it, and the way back: `scripts\reflash.ps1 -Probe SERIAL -Uf2 out\dory_on_pico2.fold.uf2` sends
`dory bootsel` (a USB control request to the pico-sdk reset interface, handled by TinyUSB, not by the DAP
thread), copies the UF2 to the boot ROM's drive and waits for the probe to come back: about 4 s. Today it ran 5
times with no button, once with the CMSIS-DAP side hung. Going back is the same with
`dory_on_pico2.batch-2f1759c.uf2` or `...master-ecf5e74.uf2`. If a new image doesn't enumerate, there is no USB
to send `bootsel` over, and only the BOOTSEL button (held while plugging in) gets the Pico back to its boot ROM.
The folded image changes no USB or start-up code (the new code runs only on JTAG DAP commands and op 0x0A), so I
expect it to enumerate, but that is the case that needs a person. On the F429 Dory after flashing: `dory scan`,
`bs ir` (the same output as master's), the TCK meter, `tck-scan` JTAG and SWD, Arm JTAG memory reads through
DAP_Transfer (speed against SWD, G6809), DAP_Delay 0, `dory reboot`, `tck-cache` across commands and after a
reboot.

### The folded image on the F429 Dory (cleared by the coordinator, 2026-11-30 about 10:40)

`out/dory_on_pico2.fold.uf2` (8c11ede, sha256 a9a9bade...) flashed on D63AAE3CF3F431C4 with `reflash.ps1`: back in
about 4 s, INFO says engine v2. Under `nucleo-f429.lock`, released between runs.

- Same as the batch image: `dory scan` (both TAPs, the IR split, SWD's DPIDR and AP), the TCK meter (the PIO's
  rate and the averages within the run-to-run spread of this morning's), `tck-scan` JTAG and SWD (clean to
  18.75 MHz, pick 10 MHz), `bs ir` (output byte for byte the master image's), `dory doctor`.
- pyOCD over JTAG with the user script: `read32 0xE0042000` gives 0x20036419 (DBGMCU_IDCODE).
- DAP_Transfer over JTAG on the PIO (G6809), 256 KB of flash through pyOCD; pyOCD's start-up and one read take
  about 2.4 s, taken off here:

| Clock | SWD | JTAG, batch image | JTAG, folded image |
|---|---|---|---|
| 1 MHz | 4.4 s | 14.8 s (3.4x SWD) | 4.6 s (1.04x) |
| 4 MHz | 1.6 s | 4.15 s (2.6x) | 2.05 s (1.3x) |

  All the reads, both images, both wires, the same bytes.
- `dory reboot`: the probe reboots and is back in 0.9 s. The control request answers with a stall all the same, so
  the host used to report "refused"; it now goes by the probe leaving the bus (dory-probe 62696cf). So the reboot
  handler was in the images before too (SDK 2.3's default), and the old message was the host's misreading.
- The TCK cache in probe RAM: `tck-scan` stores, `tck-cache` reads the same record in later commands, and after
  `dory reboot` it reads "nothing cached". The reboot is a watchdog reset: the firmware starts with its RAM
  zeroed as after a power cycle, so for the cache it is the same as unplugging; it doesn't cut the probe's power.
- DAP_Delay(0) answers in 0.3 ms (G6802; before, it held the probe for a minute or more).

### G6787 folded in: fold2 (`out/dory_on_pico2.fold2.uf2`, 4baca5d, sha256 3cb828bc...), now on both Dorys

The USB handler records each OUT packet's length. Before a command runs, `firmware/src/dap_len.h` works out from
the request itself how many bytes it needs (DAP_Transfer, TransferBlock, SWJ/JTAG/SWD sequences, Execute/Queue
Commands; anything it can't size runs as before). A command that needs more than its packet brought is answered
DAP_ERROR instead of being run, and when that packet was a full 64 bytes, the rest of the same USB transfer (full
packets, then the short or empty one that ends it) is dropped unanswered: the host sent one request and waits for
one answer. `firmware/test/dap_len_test.c` runs the same header on the host: typical requests (a 64-byte one
included) run; the 104-byte transfer of G6787, as 64 + 40, is refused then dropped, and the next request runs;
128 bytes as 64 + 64 + an end packet; a truncated short request. Two mutants (no dropping, the read/write bit
inverted) fail it.

fold2 on the F429 Dory (cleared, `nucleo-f429.lock`): back in about 4 s, engine v2. This morning's 104-byte
DAP_Transfer, sent through pyOCD as one USB transfer (64 + 40 bytes), is answered `05 FF` (DAP_ERROR) in 0.1 ms,
and the probe goes on answering (DAP_Info, DAP_Delay). Scan, both sweeps, `bs ir` (byte for byte), `dory reboot`
(0.9 s) as before; 256 KB through pyOCD at 1 MHz: SWD 7.08 s, JTAG 7.07 s (with pyOCD's start-up), the same bytes
as this morning's.

fold2 on the MPC Dory (cleared, `trk-mpc5606b.lock`, the same UF2 byte for byte, `dory bootsel` with the batch UF2
as the way back; no flash written): back in about 4 s, engine v2. `dory e200 doctor` all ok but the sticky RGM
flags (G6792); its `tck` row: clean to 7.5 MHz, 9.375 MHz fails the SRAM read, picks 4 MHz. 1 MB of CFlash at
4 MHz: sha256 `2bbe3733...ee9723`, the backup's. The TCK cache now in probe RAM: the first `e200 status --khz auto`
swept (18.8 s), the next two took the cached 4 MHz after a 255-258 ms check. Block speeds, the same as on the
batch image (the e200 path is DAP_JTAG_Sequence, which fold2 doesn't change):

| TCK asked | Read, batch / fold2 | Write, batch / fold2 |
|---|---|---|
| 1 MHz | 12.1 / 12.1 KB/s | 11.0 / 10.9 KB/s |
| 4 MHz | 31.1 / 31.1 KB/s | 20.0 / 20.0 KB/s |
| 8 MHz | 49.5 / 49.5 KB/s | 25.5 / 24.9 KB/s |

The core was left running in the BAM, as found.

## Found (G6785-G6795)

| # | What | State |
|---|---|---|
| G6785 | At 9.375 MHz TCK on the MPC5606BK (core on the 16 MHz FIRC) the BYPASS loopback and IDCODE are clean but the OnCE fast path's loads come back a word late and its `e_stmw` stores fail; the one-word path (Run-Test/Idle between scans) reads and writes right at the same clock; a 2 us dwell after each Go doesn't help. 9.375 MHz is above half the core clock; the data sheet's TCK limit is 15.6 MHz (64 ns). Not confirmed what the rule is | open (Q2) |
| G6786 | The clock run for a JTAG request: DAP.c's clock_delay then jtag_pio.c's divider. "12 MHz" runs at 9.375 MHz (divider 4, which also turns TDO's input synchroniser off), "8 MHz" at 7.5, "4 MHz" at 3.75. Session E's first-round figures are those clocks | record; `tck::jtag_actual_hz` |
| G6787 | A DAP_Transfer request of 104 bytes (against the 64-byte packet) is answered, then the probe's CMSIS-DAP side stops answering until a reflash (the Dory interface still answers). Reproduced on master's firmware. The host's sweep was the cause (now 32-byte transfers, and a test that every request fits) | fixed: host (32-byte transfers) and firmware (fold2, on both Dorys; checked on the F429 Dory) |
| G6788 | With the per-sequence cost gone (Q4), the e200 fast path needs a wait after each Go: the old cost between sequences had been doing it | done: 2 us dwell |
| G6789 | PIO batch: between sequences in one command 13.3 us to about 1.7 us at 10 MHz, 5.6 to 1.7 us at 20 MHz; the PIO's own rate unchanged; never above the clock asked | done |
| G6790 | The shadow sector's user area programmed in place on silicon (no erase) and the sector erased in 0.210 s | record (PFLASH model) |
| G6791 | RM Table 5-4 reads this board's erased NVSCC0/1 as "locked out" in both boot modes; JTAG and the BAM work (G6773). The decode says what the RM says and notes that it isn't in force here | record |
| G6792 | RGM F_CHKSTOP after the 9.375 MHz runs: injected instructions that go wrong can checkstop the core. The sweep now does a load-only check before any store at a new speed (at 9.375 MHz it stops there) | done |
| G6793 | The RM disagrees with itself on TestFlash: §30.4.3 says only its first 8 KB of OTP can be programmed by the user application, Tables 30-4/30-5 also label 0x..3D00-0x..3DE7 and 0x..3E00-0x..3EFF "User OTP", and the NVLML/NVSLL reset descriptions call those words user OTP. All of them are allowed behind `--i-understand-otp`; none tried on silicon | open (Q4) |
| G6794 | The SWD sweep doesn't turn SWDIO's input synchroniser off above 20 MHz as `dory read` does, so 37.5 MHz always fails it: the pick is at most 9.375 MHz, the safe side | open, minor |
| G6795 | e200 writes gain almost nothing from the batch firmware at 4 MHz (19.8 to 20.0 KB/s): 31 Go dwells of 2 us per 29 words and the `e_stmw` dwell. 2 us is a guess with margin, not a measurement | open (Q6) |

## Questions

Q1 summary: should the SWD defaults move to 1 MHz too?
Proposed: no; keep 18.75 MHz for SWD connects and 4 MHz for `dory read`, and 1 MHz for every JTAG and e200 command.
Detail: SWD carries an ACK on every transfer and parity on every data phase, so a speed that loses bits shows up as
an error; JTAG has neither, which is why the owner's concern bites there. `--khz auto` works on SWD as well.
Example: `dory read 20000000 1024 --khz auto` sweeps SWD first and reports the pick.

Q2 summary: find what limits the OnCE at 9.375 MHz (G6785)?
Proposed: yes, next session: switch the core to the PLL (64 MHz) through ME/CGM, sweep again; if 9.375 MHz is
clean then, give `--khz auto` on an e200 a ceiling of half the core clock read from CGM.
Detail: the wire is clean (BYPASS, IDCODE, the slow path), so the limit is in the OnCE or the core; the e200z0 RM
isn't in the vendor docs to check a stated ratio. Changing clocks wasn't on today's list.
Example: `dory e200 doctor` would then say what the core clock allows.

Q3 summary (DONE in fold2, the coordinator asked for it): make the firmware refuse a command that runs past its packet (G6787)?
Proposed: yes: DAP_ERROR when a command's parse needs bytes beyond the packet it arrived in.
Detail: today a host bug can hang the probe until a reflash, which needs `dory bootsel` or the button.
Example: the 104-byte transfer of this session's first SWD sweep.

Q4 summary: allow TestFlash beyond its first 8 KB (G6793)?
Proposed: keep it allowed behind `--i-understand-otp`; the controller refuses (PEG 0) where it won't program.
Detail: the RM text and its tables disagree; nothing is erasable there, so a wrong write is permanent either way.
Example: `dory flash-mpc56 write lock.bin --at 403de8 --i-understand-otp` (NVLML: the reset value of LML).

Q5 summary (overtaken: both Dorys run fold2, the coordinator's call): keep the PIO-batch firmware on both Dorys?
Proposed: yes; it is what this branch measured, and the 2026-11-29 and master images are kept to go back.
Detail: the F429 checks (scan, the TCK meter, both sweeps, `bs ir`, doctor) match the master image's.
Example: `scripts\reflash.ps1 -Probe D63AAE3CF3F431C4 -Uf2 ..\dulse-dory\out\dory_on_pico2.master-ecf5e74.uf2`.

Q6 summary: measure the least dwell after a Go instead of the 2 us guess (G6795)?
Proposed: yes: a sweep of the dwell at 4 and 8 MHz with the SRAM pattern, then twice the least clean one.
Detail: the dwell is most of the write time at 4 MHz now; the read path gained 21%, the write 1%.
Example: an `EXEC_NS` override for the measurement, then a fixed value.

Q7 summary: make the cached `--khz auto` the default for JTAG and e200 commands?
Proposed: yes; the folded firmware is now on both probes, so the record lives in probe RAM: flip `tck::JTAG_DEFAULT`
to `Khz::Auto`.
Detail: the cost is one full sweep per target per plug-in (18.8 s on the MPC5606BK, about 1 s on the F429's chain)
and a quick check on every later command (255-258 ms on the MPC5606BK, in probe RAM, which halts the core for it); a fixed `--khz N`
skips both.
Example: `dory e200 status` would print `TCK 4000 kHz (cached in probe RAM, ID matched, check ok in 256 ms)`.

## Not done

- No censorship, password, option or TestFlash word written on silicon (not OK'd); the OTP and censorship paths
  are tested on the fake only.
- G6785's cause not found; no core clock change tried.
- The firmware's oversize-command refusal (G6787) not built.
- Both Dorys run fold2 (4baca5d); the batch and master UF2s are kept to go back.
- OpenOCD, pyOCD and Arm JTAG memory transfers were not run on the batch firmware (DAP_Transfer's JTAG path
  isn't touched by it).

## DORY-NEXT section draft (after session E's paragraph)

> 2026-11-30 (session E, branch mpc-e-next): the owner's Q1-Q4. 1 MHz is the default for every JTAG and e200
> command; `--khz auto` and `dory tck-scan` find a clock instead (BYPASS loopback, IDCODE, and on an e200 SRAM
> through the OnCE; half the highest clean speed). On the MPC5606BK the loopback stays clean at 9.375 MHz where
> the OnCE's loads and stores fail (G6785), so the SRAM check sets the limit there; on the F429 the loopback
> catches the loss at 37.5 MHz. `flash-mpc56` reaches every flash area behind flags (`--shadow`,
> `--i-understand-censorship`, `--i-accept-debug-lockout`, `--i-understand-otp`) and prints the censorship state
> before a shadow write; the shadow user area did a round trip on silicon. Firmware: one PIO set-up per
> DAP_JTAG_Sequence command (13.3 to 1.7 us between sequences at 10 MHz); e200 reads 31 KB/s at 4 MHz and
> 49.5 KB/s at 8 MHz; both Dorys run it (UF2s in out/). A 104-byte DAP request hung the probe until a reflash
> (G6787). Open: Q1-Q6 in that branch's OUTBOX.md.
