# F429 session outbox: OpenOCD through Dory, pyOCD write-up (branch f429-openocd)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-11-30, after the owner's answers to Q1-Q3. Session E's outbox, which this file replaces, is in git at master
ecf5e74.

Tip: `f429-openocd` in dory-probe (worktree C:\dwt\dory-f429), one commit on master ecf5e74 (the commit with this
file), nothing pushed. `cargo test` in host: 147 pass.

Bench: Dory D63AAE3CF3F431C4 on the NUCLEO-F429ZI, every run under C:/h/locks/nucleo-f429.lock, taken with
`set -C` just for the run. The other Dory wasn't touched, nothing was flashed to either Dory, and the option bytes
were only read. The F429's bank 1 is as it was; 0x08100000-0x0811FFFF (bank 2, sectors 12-16) now holds a 128 KB
random pattern from the OpenOCD flash test.

## What changed

- `upstream/pyocd-jtag-one-tap.md` (new, Q3): the pyOCD bug written up to submit, with the 🤖WARNING🤖 line. Version,
  probe, target, exact command, the error, the cause with file/function/line numbers from the installed 0.45.1
  and from main's files on GitHub, the chain, the workaround script, and a 7-line patch adding a
  `cmsis_dap.jtag_irlen` probe option, tested on the bench (below).
- README: the OpenOCD results and command, a pointer to the pyOCD write-up, and the `dory reboot` row corrected.
- `host/src/usb.rs` `reboot()`: a stall is no longer read as "refused". It goes on to watch for the probe
  restarting, and only mentions the stall if it never does. The doc comment says why (G6815).
- DORY-NEXT: two bullets in the 2026-11-29/30 Cortex-M section (OpenOCD, the pyOCD write-up) and the "Not done" line.

Nothing else in host/, nothing in the firmware, `e200.rs` or `bscan/`.

## OpenOCD (Q1)

xPack OpenOCD 0.12.0-7 (`0.12.0+dev-02228-ge5888bda3`), `xpack-openocd-0.12.0-7-win32-x64.zip` from the
xpack-dev-tools/openocd-xpack GitHub release v0.12.0-7. SHA-256
6bfd3c97135aafef8affc9af1acf34fd0e2b9ca26044506f6abd7f95b7630052, the same as the release's `.sha` file and GitHub's
asset digest. It's in C:\h\openocd-xpack-0.12.0-7 (zip + `x\`), outside the repo, not committed.

Stock `interface/cmsis-dap.cfg` + `target/stm32f4x.cfg`, nothing Dory-specific:

```
openocd -f interface/cmsis-dap.cfg -c "adapter serial D63AAE3CF3F431C4" -c "transport select jtag" -f target/stm32f4x.cfg -c "adapter speed 4000"
```

OpenOCD sees CMSIS-DAPv2, FW 2.0.0, SWD + JTAG, atomic commands and the test domain timer.

| What | SWD | JTAG |
|---|---|---|
| IDCODE | DPIDR 0x2BA01477 | both TAPs: 0x4BA00477 (DP), 0x06419041 (boundary scan), as stm32f4x.cfg expects |
| examine | Cortex-M4 r0p1, 6 breakpoints, 4 watchpoints | same |
| `dap info` | ROM table, all six parts named | same |
| halt, `reg pc`, resume, halt | fine | fine |
| `mdw 0xE0042000` / `0x1FFFC000` | 0x20036419 / 0x5510AAEF | same |
| read 256 KB flash at 4 MHz | 179 KiB/s | 17.4 KiB/s, identical bytes |
| read 64 KB at 1/4/10/20 MHz | 62/179/289/363 KiB/s | 14.1/17.4/17.6/17.7 KiB/s |
| `flash info` | dual bank 2 MB, sectors 0-23 as RM0090 | same |
| `flash write_image erase`, 128 KB at 0x08100000 | 3.7 s (34 KiB/s) | 10.0 s (12.8 KiB/s) |
| `verify_image` | 135 KiB/s, match | 127 KiB/s, match |
| read back vs the file | identical | identical |
| `reset run`, shutdown | fine | fine |

## pyOCD (Q3)

Still there in pyOCD main (0ce0fbd, 2026-11-02) and so in v0.46.1: the same default in `jtag_configure()`, one
line lower. It's already known: pyocd/pyOCD#593 (open since 2019) lists "user options to adjust the JTAG device count
and IR length" as to do, and #592 (closed) hit the same wall. So the write-up suggests sending it as a comment
or PR on #593 rather than a new issue. Nothing posted.

The patch, applied to a scratch copy of 0.45.1 and run through Dory over JTAG: without the option, still "Unexpected
ACK '0'"; with `-O cmsis_dap.jtag_irlen=4,5`, `read32 0xE0042000` = 0x20036419, halt, `reg pc`, go all fine.

## Findings (G6813-G6816)

- G6813 OpenOCD 0.12.0 (xPack 0.12.0-7) works through Dory with its stock CMSIS-DAP and STM32F4 configs on SWD
  and JTAG: both TAPs, examine, halt/resume, reads, and the stm32f2x driver's flash write + verify. Numbers above.
- G6814 OpenOCD's JTAG reads through Dory stay at 17.4-17.7 KiB/s from 4 to 20 MHz (SWD goes 179-363 KiB/s), so
  something per scan limits them, not TCK: about 220 us per 32-bit word. I think OpenOCD's CMSIS-DAP driver does JTAG
  through DAP_JTAG_Sequence rather than DAP_Transfer, so this is the sequence path's per-command cost (G6804
  measured 5.6 us between sequences in one command, about 200 us between commands); not checked in OpenOCD's
  source. That makes it a direct test for session E's PIO / TCK-cache image: same command, same 64 KB read.
- G6815 Correction to G6810: the flashed image (sha256 856df6fa..., ~/dory/build/pico2/dory_on_pico2.elf built
  2026-11-29 07:37 with pico-sdk 2.3.1) does handle RESET_REQUEST_FLASH. Its
  `usb_reset_interface_control_xfer_cb` checks wIndex against the reset interface, compares bRequest with 2 and
  calls `watchdog_reboot(0, 0, 100)`, and PICO_USB_RESET_SUPPORT_RESET_TO_FLASH_BOOT defaults to 1 in 2.3.1. Yet on
  2026-11-29 the request to interface 7 came back with a stall (bootsel's request 1 on the same interface works).
  Not settled: the handler returns true with no status stage and the watchdog fires 100 ms later, so the stall
  might just be WinUSB reporting that, and last night's code stopped at the stall without watching for the
  probe to go. Testing it means rebooting the probe, which Q2 says to hold off on.
- G6816 pyOCD's one-TAP default (G6800) is unchanged in main 0ce0fbd and v0.46.1, and already tracked as a to-do
  in pyocd/pyOCD#593. A 7-line probe option fixes it (tested).

## Questions

Q1 OpenOCD on more targets
Proposed: nothing more now. OpenOCD goes into the same DORY-NEXT item 1 check as pyOCD when the new Picos are flashed
as Dory, using the stm32f4x.cfg command above.
Detail: G6814's JTAG number is worth re-running on session E's image; it's one command.
Example: `openocd ... -c "transport select jtag" -f target/stm32f4x.cfg -c "adapter speed 10000" -c init -c halt -c "dump_image x.bin 0x08000000 0x10000" -c shutdown`

Q2 Details for session E's image (from me; not built)
Proposed: (a) and (c) as before; for (b), first check whether the current image's reboot already works (see
Detail) before changing any build flag.
Detail:
- (a) `DAP_Delay()` in firmware/CMSIS_DAP/CMSIS/DAP/Firmware/Source/DAP.c, lines 159-170: `PIN_DELAY_SLOW(delay)`
  with delay 0 counts down from 0, about 2^32 loops. An `if (delay != 0U)` around it is enough.
- (b) The image already has the reset-to-flash handler (G6815), so no flag is missing. When someone's at the
  bench with the BOOTSEL button handy: `DORY_DEBUG=1 dory reboot --probe SERIAL` with this branch's host,
  which now watches for the probe going even after a stall. If it comes back, (b) needs nothing. If it never goes,
  the stall is real and the next place to look is TinyUSB's routing of class requests on interface 7.
- (c) G6814: OpenOCD over JTAG is a second test besides pyOCD's, since it uses the sequence path heavily (I think).
Example: (a) `if (delay != 0U) { PIN_DELAY_SLOW(delay); }`

Q3 pyOCD submission
Proposed: post it as a comment on pyocd/pyOCD#593 with the patch, or as a PR referencing it; the write-up works
for either.
Detail: `upstream/pyocd-jtag-one-tap.md`. Yours to send.

## DORY-NEXT

Already edited on this branch (the Cortex-M 2026-11-29/30 section):

```
- OpenOCD (xPack 0.12.0-7, stock stm32f4x.cfg, 2026-11-30, branch f429-openocd): IDCODE, halt/resume, reads, and
  stm32f2x flash write + verify all work on SWD and JTAG. JTAG reads are flat at about 17.5 KiB/s from 4 to 20 MHz
  (SWD 179-363 KiB/s), so per-scan overhead rather than the clock; numbers in the README.
- pyOCD's one-TAP bug written up for upstream, with a tested patch: `upstream/pyocd-jtag-one-tap.md` (owner to
  submit; it's still in pyOCD main and v0.46.1, and pyocd/pyOCD#593 already lists the missing option).
```

Not added there, maybe worth a line when session E's image lands: `dory reboot` per G6815.
