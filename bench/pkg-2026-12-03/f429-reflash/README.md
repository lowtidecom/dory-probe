# F429 Dory reflash, 2026-12-03

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

D63AAE3CF3F431C4 on the NUCLEO-F429ZI, from e5-final-04fb946 to master 4ec331b's firmware
(`out/dory_on_pico2.master-4ec331b.uf2`, sha256 a73466a5c888...d112, built by `scripts/build-firmware.sh`), under
`nucleo-f429.lock`, with `scripts\reflash.ps1 -Probe D63AAE3CF3F431C4` (came back first try, no timeout now).

- `01-doctor.log`: clean, fastest clean clock 18.75 MHz, 37.5 MHz clean with the sample point moved.
- `02-uart-pd8-*.log`: W10's routine on USART3 (PD8, the ST-LINK VCP's RX, `--allow PD8`) at 115200 and 9600. No
  listener on this PC (the VCP isn't here and GP5 isn't wired), so only the routine's own numbers: the BRR, and the
  cycle counter's 0.62 ms and 7.40 ms for 7 bytes. The core was halted as found.
- `03-info.log`: engine v2. No build ID in the firmware, so the image's hash above is the record.
- `04-la-capture.log`: `la capture` on GP8 answers (the LA ops are in).
- `05-f407-dory-la.log`: the same on the F407's Dory D862B9E03D302176 (GP5 idles high), under
  `stm32f407-custom.lock`. Not reflashed: the d153 session left it on `d153-logic/out/dory_on_pico2.d153-build.uf2`,
  which is byte for byte the image above.
