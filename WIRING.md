# Wiring a Dory to a target

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

The same pins on the Pico and the Pico 2 (`firmware/include/board_pico_config.h`). Physical pin
numbers are the Pico / Pico 2 header (pin 1 is GP0, top left with the USB connector up).

| Dory GPIO | Pico pin | Signal | Target side |
|---|---|---|---|
| GP1 | 2 | nRESET (open drain, pulled up) | NRST |
| GND | 3 | ground | GND (always wire this) |
| GP2 | 4 | SWCLK / TCK | SWCLK, or TCK on JTAG |
| GP3 | 5 | SWDIO / TMS | SWDIO, or TMS on JTAG |
| GP4 | 6 | UART0 TX (USB port "Dory UART0") | target RX |
| GP5 | 7 | UART0 RX | target TX |
| GND | 8 | ground | |
| GP6 | 9 | TDI (JTAG only) | TDI |
| GP7 | 10 | TDO (JTAG only, pulled up) | TDO / SWO |
| GP12 | 16 | UART1 TX (USB port "Dory UART1") | target RX |
| GP13 | 17 | UART1 RX | target TX |
| GND | 18 | ground | the trigger's return: wire this one to the glitcher, not another GND |
| GP14 | 19 | trigger out (`dory trigger`, idle low) | a glitcher's trigger in |
| GP15 | 20 | trigger in (`dory trigger --on-pin`, an input) | a pin the target raises |

Limits today:

- 3.3 V only. The Pico's IO is not 5 V tolerant and Dory does not sense the target's voltage
  (no VTref), so a 1.8 V target needs a level shifter.
- Power the target from its own supply (its USB). Common ground is enough.
- No nTRST: leave it pulled up on the target (STM32 has an internal pull-up on PB4).
- The trigger (GP14) is two PIO state machines started on the same clock, so its delay from nRESET's
  release is exact in probe clocks. On a Pico 2 it uses pio2, which nothing else does; on a Pico it takes
  what is free beside SWD and JTAG and refuses the shot when there is none.
- The other two triggers count edges rather than probe clocks, and take one machine in the same block:
  `--at` counts SWCLK (or TCK) inside a transaction Dory sends, `--on-pin` counts from an edge the target
  raises on GP15. The rig this was built for has GP14 on a ChipWhisperer-Husky userio pin and GP15 on a
  CW308's GPIO3, which also goes to the target. GP15 is a plain 3.3 V input with no protection on it beyond
  the pad's, so do not hang it off anything that can swing outside the rail.
- SWD and JTAG both run on PIO (JTAG since the fold2 firmware, 4baca5d; ARM's DAP_Transfer over JTAG still takes the slow macro path). cJTAG is not built yet.
- The Pico 2 build drives GP25 as the LED. Do not flash it on a Pico 2 W, where GP25 belongs to
  the wireless chip; the plain Pico 2 is the board this was built for.

## Cortex 10-pin debug connector (0.05")

Many Cortex-M boards have this header (ARM's Cortex Debug connector):

| Pin | Signal | Dory |
|---|---|---|
| 1 | VTref | not connected (only check it is 3.3 V) |
| 2 | SWDIO / TMS | GP3 |
| 3, 5, 9 | GND | GND |
| 4 | SWCLK / TCK | GP2 |
| 6 | SWO / TDO | GP7 |
| 8 | TDI | GP6 |
| 10 | nRESET | GP1 |

## NUCLEO-F429ZI (the first target: its `[debug]` model is filled in)

The on-board ST-LINK shares the MCU's SWD lines. Take both CN4 jumpers off (UM1974 rev 11
§7.3.3-7.3.4) so the ST-LINK lets go, then wire Dory to the MCU pins on the ST morpho headers:
PA13 = SWDIO, PA14 = SWCLK, NRST, GND. For JTAG add PA15 = JTDI and PB3 = JTDO (TMS and TCK are
PA13 and PA14). The board keeps its power from its ST-LINK USB (CN1), which needs no host:
nothing answers while it is unpowered. Worked on the bench 2026-11-28 with exactly these wires:
SWD and JTAG both, and NRST resets the chip.

## Several probes at once

Each Dory has its own USB serial number (the RP2040/RP2350 flash unique ID), and each gives two
COM ports. `dory list` shows the serials; `dory scan --probe SERIAL` picks one. With more than one
CMSIS-DAP probe attached (this PC also has a Microchip EDBG), `--probe` is required. Probes are
independent, so one scan per probe can run at the same time.

## Flash

Hold BOOTSEL while plugging the Pico in, then copy the UF2 to the drive that appears:

- Pico 2 (RP2350): `out/dory_on_pico2.uf2`
- Pico (RP2040): `out/dory_on_pico.uf2`

`out/` is not in git: `scripts/build-firmware.sh` builds both, then copy from `~/dory/build`.

After the first flash, no button is needed (Windows, from the repository root):

```powershell
scripts\reflash.ps1 -Probe SERIAL            # running Dory -> BOOTSEL -> copy -> same serial back
scripts\reflash.ps1                          # the one Pico already in BOOTSEL mode
```

`-Probe` uses `dory bootsel`, the pico-sdk reset interface (a class-type request: TinyUSB sends
vendor-type ones elsewhere and stalls them). The script picks the UF2 by the boot ROM's chip,
refuses an image for the other chip, refuses when more than one Pico is in BOOTSEL mode, and
waits for the probe to come back. An image that never brings USB up still needs the button.
Checked 2026-11-28 on one RP2350 board (serial D63AAE3CF3F431C4): first flash, then the
round trip in 4 s, and the RP2040 image refused.
