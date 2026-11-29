# Dory: state and what's next

Design: dulse-design docs/141 (Q1-Q9 decided 2026-11-25; Q3's build question and Q10 open).
On GitHub: lowtidecom/dulse-dory (private), pushed 2026-11-28. Wiring: WIRING.md.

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

## Next

1. Bench: needs hardware. A Pico 2 and a classic Pico to flash as Dory, separate from the Pico
   that is bench-d9f801's RP2350 debugprobe. Then, on a 3.3 V target:
   - both CDC ports enumerate (Windows and Linux), carry data both ways, and BREAK works on each;
   - `dory list`, then `dory scan` over SWD gives the same DPIDR and AP IDR that pyocd reads;
   - `dory scan` over JTAG on an F4 gives two TAPs, and the IR split against the model (docs/141
     §141.5 example);
   - pyocd and OpenOCD still work through Dory's CMSIS-DAP (SWD and JTAG);
   - the JTAG clock really is at or below what was asked (scope on TCK).
2. Host: timeouts on the USB bulk calls; CMSIS-DAP v1 (HID) transport if older probes are
   wanted; the ROM table walk after the AP scan; RISC-V debug module discovery (DTM over JTAG,
   `dmstatus`); multi-drop SWD (RP2040 and RP2350 need the dormant wake, not the JTAG-to-SWD switch).
3. dulse side (Q8): built on dulse branch `dory-debug` (worktree C:/dwt/dulse-dory, not merged):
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
4. Firmware: JTAG on PIO; cJTAG; how the classic Pico's restriction is built (Q3).
5. Q10, the USB VID/PID (docs/141 §141.9): proposed 1209:0001 on the bench, NewAE 0x2B3E later.

## Things found on the way

- In the TinyUSB that pico-sdk 2.3 brings, `TUD_CDC_DESCRIPTOR` already sets bmCapabilities 0x06,
  so debugprobe's run-time CAP_BREAK patch is now a no-op. The patch is kept, at a computed offset
  per port, in case an older TinyUSB is used.
- debugprobe's DAP v1 `CONFIG_TOTAL_LEN` left out the reset interface; Dory counts it for every
  protocol and checks the size at compile time.
- FreeRTOS's RP2350 port is in a nested submodule: `--recursive` is needed, or the Pico 2 build
  fails with "does not contain a 'rp2350-arm-s' port".
