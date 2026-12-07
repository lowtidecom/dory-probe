# F429 Dory to d245dbb, 2026-12-04

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

D63AAE3CF3F431C4 on the NUCLEO-F429ZI, from 4ec331b's firmware to master d245dbb's (the op table check),
`out/dory_on_pico2.master-d245dbb.uf2`, sha256 723d4e92cb4f8d518cfae50a30184b70f428e1c05e792df98a6328eb52717333,
under `nucleo-f429.lock`.

- `01-info-before.log`, `02-peek-before.log`: the new `dory` against the old firmware. `info` says "a build from
  before the ops byte, op table 0" and `peek` is refused with "reflash this Dory" before anything goes to the target.
- `03-reflash.log`: `reflash.ps1` now ends with the `dory info` line: "firmware: d245dbb, op table 1".
- `04-doctor.log`: clean, fastest clean clock 18.75 MHz, as before.
- `05-la.log`: `la capture` on GP8 answers.
- `06-uart-pd8-*.log`: W10's routine on USART3/PD8 at 115200 and 9600 (`--allow PD8`), the routine's own numbers
  only, as nothing listens to PD8 on this PC.

The F407's Dory (D862B9E03D302176) wasn't on this PC's USB any more (it's on the uaEFI f2 at bench-33), so it
wasn't reflashed.
