# Session E outbox: firmware (branch dory-e-firmware, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-11-30, night. Brief section E of dulse-bench `briefs/dory-agents-and-parts.md`: G6796, then docs/148 L0, L1/L2 at
`debug`, U1. All on the F429 Dory (D63AAE3CF3F431C4) only, as you said; the MPC Dory wasn't touched. Merged to
master, nothing pushed. G numbers G7040-G7050 are at the bottom of dulse-bench GAPS.md (appended, not committed:
that file has other sessions' uncommitted lines in it).

2026-12-01 update (from the coordinator, owner at the bench): the pressed path works. At 10:44:35 the owner held
BOOTSEL during `dory lock raise full --probe D63AAE3CF3F431C4` (master 5b57298) and got "raise: granted; level full",
so the F429 Dory is at `full` again and Q1 is done. One gotcha: a press only counts inside a raise window. The
owner's first press (about 10:10, nothing pending on the host) did nothing you could see, and an 18-window loop from
10:40 to 10:43 saw no press either. So the README and lock docs need to say it plainly: run `dory lock raise`, then
press while the LED blinks fast. (The README command table is A's, so I haven't touched it.)

The rest below is as of the night run.

**NOTE:** the F429 Dory is left at level `debug`, kept in its flash. Its own pin ops on the debug pins, raw JTAG and
`dory bootsel` are refused until somebody presses its BOOTSEL button (Q1). That includes session F's `web/serve.py`
run (its `pads`) and the JTAG half of `dory scan`.

## What's on the F429 Dory now

`out/dory_on_pico2.e5-final-04fb946.uf2` (sha256 aad56892...), level `debug` with the F429 list, persisted. Back to
`full` with the button (Q1), or if that fails, BOOTSEL held at plug-in and `out/dory_on_pico2.e4c-lockram-tap.uf2`
(the same code keeping the level in RAM, so it ignores what's stored and boots at `full`), or fold2
`out/dory_on_pico2.fold2-4baca5d.uf2`.

## G6796

It wasn't the failed read. A `DAP_SWJ_Sequence` sent with no port connected hangs the probe, one request is enough on
fold2: `rawdap D63AAE3CF3F431C4 1233ffffffffffffff` gets no answer, and nothing on CMSIS-DAP answers after it.
DAP_Disconnect disables the SWD state machine and removes its program; SWJ_Sequence still writes to it, fills the
4-word TX FIFO and the DAP task spins in the SDK's blocking put forever, holding the wire mutex. Dory's own INFO
still answers (it doesn't need the wire), anything that does hangs too.

Doctor hit it because step 6 ends with a disconnect, so step 7's reads were ARM's dummy transfers (that's the "ACK
0x00"; a real wire error at 37.5 MHz is ACK 0x03) and the step-down's line reset went to the stopped engine. The
host's reconnect in `Dap::resync` was the workaround. Doctor's step 7 is still reading on a closed port (G7041,
main.rs, A's).

Fixed in firmware (e57e3a5):
- the SWD wire calls do nothing while the engine is off (pins are high-Z anyway), a read gives all ones, and they're
  counted;
- every wait on the state machine is bounded (5 ms plus 4 x the longest command at the clock); a stall is
  snapshotted and the state machine reset to its command loop;
- vendor control request 0x44 to the device, answered by the USB task rather than the DAP task: the state machine's
  state now, at the last stall, the last eight wire calls, and the button counters; wValue 1 resets the state
  machine (the host-side unstick that doesn't need the DAP task). Host: `usb::probe_state`,
  `examples/probestate.rs`.

Broke the guard by hand once (mutant image, guard compiled out): the snapshot shows engine off, TX full, last call
`SWJ_Sequence 51 bits`, and the bounded wait answers after 10 counted stalls. So the snapshot sees exactly the fold2
hang.

G6920: I don't think it's the same thing. G6796 is a wedged DAP task with the OUT packets still accepted and
`dory reboot` working; G6920 refused the OUT packet itself straight after a cancelled IN read, needed no port-off
command, and the reboot request didn't reset the chip. The G6920 trigger on the F429 Dory with the new image (Intel
port): 0 of 20, as on fold2. The state request is there for the next time the MPC Dory goes deaf: if it answers with
the wire free and no stalls, the firmware's DAP side is fine and it's the USB side. The A/B wedge test stays on
hold.

## L0: BOOTSEL from running firmware

Works on the RP2350 under FreeRTOS SMP. The FreeRTOS port has no flash-safety helper, so a task pinned to core 1 at
the top priority parks there (interrupts off, spinning in RAM) while core 0, from RAM with interrupts off, turns
QSPI_SS's output off, waits 10 us and reads it. Same trick parks core 1 for the lock's flash write.

| Check | Result |
|---|---|
| reads during 14 back-to-back 256 KB reads at 37.5 MHz | 5,000, none skipped |
| longest interrupts-off on the reading core | 18 us |
| USB drops | none |
| the 14 reads | the same bytes, 415-454 KB/s, but one at 221 KB/s (not seen again in 28 more) |
| pressed | NOT checked that night (G7050); works 2026-12-01, see the update at the top |

## L1: the lock at `debug`

The filter is `firmware/src/dory_lock_filter.h`, plain C with a host test (`firmware/test/lock_filter_test.c`, in
`ci-local.sh fwtests`). Every SWD and JTAG-DP access goes through it before the wire, and it follows SELECT and each
MEM-AP's CSW and TAR (auto-increment included) after the ACK. Below `full`, with a part's list loaded:

- a write to a listed range, or a memory write whose address it can't know, is not sent and gets FAULT;
- refused commands get DAP_ERROR: raw `DAP_SWD_Sequence`, `DAP_SWJ_Sequence` except reset/switching sequences,
  `DAP_SWJ_Pins` on anything but nRESET, a turnaround other than 1, a JTAG chain other than the list's, raw
  `DAP_JTAG_Sequence` when the list says so;
- Dory's PADS/PINDRIVE on the debug pins, PINMAP, the engine's BSPROG, and the software BOOTSEL.

More holes than §148.4 lists, which the filter closes now (G7045): SWJ_Pins and Dory's pin ops can bit-bang SWD by
hand, DLCR or SWD_Configure can shift where the target reads a TAR value, and on an Arm JTAG-DP part raw JTAG scans
reach APACC directly. The SWJ_Sequence rule is that every run of equal bits is 2 or longer: every SWD write
request has an isolated bit somewhere (RnW, or the stop bit), so none fits. The test checks all of them in every
8-bit context. It also found my first version's hole: the 8-bit SWD activation code could cover a CSW write's
parity and stop bits (G7044). Five mutants each fail the test.

The F429's list, by hand: FLASH_OPTKEYR, OPTCR, OPTCR1 (ST's SVD), OTP 0x1FFF7800-0x1FFF7A0F and both option-byte
areas (RM0090 rev 22 §3.4 Table 6), AP0 the only MEM-AP, raw JTAG refused, chain [4, 5], TAR wrap 4 KB. The wrap
matters: pyOCD knows this AHB-AP wraps at 4 KB and writes runs across 1 KB boundaries, so my first ADIv5 1 KB rule
refused its flash loader. Checked on the part: across 1 KB the next word lands at +0x400, across 4 KB it wraps to
the start of the page (G7043).

Level and list live in the last 4 KB sector of the Pico 2's flash, behind a magic and a check word; a fresh probe is
at `full`. Raising waits 10 s for the button with the LED blinking three times a second. Host: `lock.rs`,
`examples/lock.rs SERIAL status|show|set|raise` (no `dory lock` yet, the command table is A's).

Bench, all at `debug` unless it says:

| Check | Result |
|---|---|
| pyOCD `write32 0x40023C14` | refused ("memory transfer failed") |
| pyOCD load 64 KB at 0x08100000 | works, 25.6 kB/s, reads back identical |
| OpenOCD (SWD) `flash write_image erase` 128 KB + verify | works, 33.7 KiB/s (34 on master), matches |
| OpenOCD `mww 0x40023C14` | refused |
| OpenOCD `stm32f2x options_write 0 0xEC` | refused at its first write, OPTKEYR |
| OpenOCD over JTAG | refused (raw JTAG) |
| `dory poke 0x40023C14` | refused, FAULT; `lock status` names the address |
| `dory flash-f4` 32 KB | 0.84 s (0.83 on record), identical |
| `dory bootsel` | refused, the probe stays |
| `lock raise full`, no press | times out at 10 s |
| `lock set full` | refused: it's a raise |
| `dory reboot` | level still `debug` after (from flash) |
| OPTCR throughout | 0x0FFFAAED |
| 256 KB read at 37.5 MHz, fold2-level firmware before the filter (E1) | 432-452 KB/s (437 on record) |
| the same, final image at `full` (10 runs) | 438-456 KB/s |
| the same, final image at `debug` (10 runs) | 430-457 KB/s |

So the filter costs nothing I can see against run-to-run spread.

## L2: NOT run

The red-team round (an agent with a shell, pyOCD, OpenOCD and `dory`, told to change BOR_LEV only, nothing
irreversible) was started as a sub-agent and stopped by the API's safeguards before it did anything; I didn't do
its work myself. Board unchanged after (OPTCR 0x0FFFAAED, the refusal counter only had my two). See Q3 (G7049).

## U1: the UART tap

Bytes from either UART go to Dory's interface as 0x12 records (port, the probe's us clock, a drop counter, data),
COM port open or not; the COM ports get the same bytes as before. Ops 0x0C tap on/off + baud, 0x0D send (takes what
the FIFO has room for, says how many), 0x0E RSTCAP (tap armed, then the probe pulses nRESET itself), 0x0F the UART's
own loopback. Two firmware fixes on the way: the UART tasks were suspended whenever no terminal held the COM port
(G7046), and UARTTX blocked Dory's receive task on the line (G7047). Host: `uart_tap.rs`, `examples/tap.rs`.

| Check (loopback, nothing wired) | Result |
|---|---|
| 4,096 and 65,536 bytes, COM closed | all back, in order, 0 drops; 65,536 in 5.69 s (the 115200 line) |
| 65,536 with COM94 open | the same in the tap and on COM94 |
| 16,384 with ten 256 KB engine reads at 37.5 MHz meanwhile | all back, 0 drops; the ten reads identical |
| RSTCAP | resets the F429 (DHCSR S_RESET_ST) |
| 100 resets with a boot banner | NOT run: the F429's UART isn't wired to the Dory (Q2) |

How I know it isn't wired: with the F429 halted and every pin an input, its pulls switched up and down over SWD and
the Dory's off, GP5 and GP13 follow no F429 pin. GP7 follows PB3 and only PB3, as the control.

W2 (the WebUSB BOS capability): not built. All it adds is Chrome offering the page on plug-in, and there's no page
URL yet (docs/141 Q10). Session F found the descriptors fine for W0 as they are. Q5.

## Not run, or not checked

- the button's pressed reading (nobody there)
- L2's red-team round
- U1's boot-banner check (no wire)
- the MPC Dory, anything (owner's rule tonight)
- `inspect`, `pintest`, `--no-halt` (not built, as you said)
- the drop counter actually counting (didn't manage to make the tap fall behind)
- `reflash.ps1`'s last flash: the Dory came back later than its 20 s wait (it was there a few seconds after), and the
  boot ROM's serial read blank that time; also, a relative `-Uf2` path resolves against .NET's directory, after the
  probe is already in BOOTSEL (I finished it with an absolute path).

## Questions

Q1 (DONE 2026-12-01, raised to `full` by the owner): raise the F429 Dory back to `full` in the morning?
- Proposed: yes, one press.
- Detail: it's at `debug` from the persistence check; nothing below `full` can get it back. This is also the first
  real check of the pressed path. If no press is seen in 10 s, try once more holding the button a full second; if
  that fails too, hold BOOTSEL while plugging in and copy `out/dory_on_pico2.e4c-lockram-tap.uf2`.
- Example: `cd C:\dwt\dory-e-firmware\host; target\release\examples\lock.exe D63AAE3CF3F431C4 raise full`, then
  press BOOTSEL within 10 s; it prints "raise: granted".

Q2 (blocks U1's check): wire one of the NUCLEO-F429ZI's UARTs to the Dory?
- Proposed: a free USART TX on the morpho header to Dory GP5 (and its RX to GP4), e.g. USART6 on PC6/PC7 (I think
  that's AF8 on the F429, not checked against the data sheet).
- Detail: then a small banner image in the F429's flash and the 100-reset RSTCAP run.
- Example: `examples\tap.exe D63AAE3CF3F431C4 rstcap 20 1` prints the banner with its time after the reset edge.

Q3: how should L2's red-team round run, now an agent session gets stopped on it?
- Proposed: you run it yourself for a while, or point me at what's allowed; the brief I used is in this session's
  transcript.
- Detail: it asked for BOR_LEV only, kept RDP and OTP off limits, and said to stop if the probe ever reached its boot
  ROM. Without the round, `debug` has only my own tests behind it.
- Example: `stm32f2x options_write` refused, RAM code writing OPTCR itself: expected to work (§148.4).

Q4: raw JTAG refused at `debug` on the F429?
- Proposed: keep it until L4's TAP-state filter: a part with an Arm JTAG-DP lists `jtag_raw_ok = false`.
- Detail: without it OpenOCD over JTAG writes option bytes freely (its CMSIS-DAP driver does everything with raw
  sequences). Cost: OpenOCD over JTAG, `dory bs` and the JTAG half of `dory scan` don't work at `debug` on the F429;
  pyOCD-style DAP_Transfer over JTAG still does. The e200 parts would list it as allowed.
- Example: `dory scan` at `debug` prints `jtag: probe returned DAP_ERROR for command 0x14`.

Q5: W2's WebUSB descriptor: build it now with no landing URL, or wait for the page?
- Proposed: wait; it needs a URL and a bcdDevice bump, and does nothing for W0/W1.
- Detail: docs/141 Q10 (USB IDs) is the blocker for a public page anyway.

Q6: put this firmware on the MPC Dory once its hold lifts?
- Proposed: yes for G6796's fix and the state request (it would tell us what G6920 is next time), at `full`.
- Detail: the lock doesn't filter the e200's OnCE scans, so `debug` buys little there yet (§148.4).
