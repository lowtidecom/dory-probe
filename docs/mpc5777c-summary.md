# Dory on the MPC5777C

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that
real-life touch and typos.*

What Dory does on NXP's MPC5777C as of 2026-12-09, tried on an MPC5777C-DEVB running the stock image. This is the
short version. [mpc5777c.md](mpc5777c.md) has every command with a pasted example, and the wiring.

Everything here is JTAG. The MPC5777C has no SWD, so every command wants `--tap-enable GP8` (the pin wired to
JCOMP) on the end, plus your `--probe` and `--khz 6000`. Reads go through the Nexus port of Core0, so most of them
work with the core running and nothing halted.

## Looking without stopping it

These read with the core running and don't halt anything:

- `e200 status` and `e200 id`: IDCODE, the OnCE status, the SIU's MIDR decoded (on this board an MPC5777 in the
  516-pin package, mask 3N45H) and the flash controller's PFCR1.
- `e200 cores`: both cores at once, from the PC FIFO. On stock Core1 sits in reset and Core0 is in its idle loop.
- `e200 boot`: how the part booted. SIU_RSR's reset sources and BOOTCFG, then the five places the BAM looks for a
  boot header, in its search order, with which one it took. `--dis 4` decodes the first few instructions at the
  start (stock starts at 0x0080_0400 with `wrteei 0`, `e_li r3,0`). Dory has no PowerPC disassembler of its own,
  so this and `e200 dis` use a binutils `powerpc-linux-gnu-objdump`. Without one you get the raw words and the
  `dory e200 dis` line to run somewhere that has it.
- `e200 safety`: the FCCU and the safety blocks around it, with every NCF named from the SVD. `--armed` says which
  NCFs would actually do something. On stock FCCU_CFG is 0 (EOUT inactive), and NCFs 6, 12 and 14 are the only
  ones enabled. `--watch`, `--timeline` and `--panel` are there for watching it change.
- `e200 intc`, `e200 clocks`, `e200 pins PAD`, `e200 periph --survey`, `e200 results`: the interrupt controller
  (IACKR is never read, since a read acknowledges), the clock tree with the core clock measured off the STM, a pad's
  PCR and levels, a walk over the peripheral blocks, and a probe's results block.
- `e200 etpu status`, `params`, `profile`, `top`: the eTPU engines over their Nexus. `params CH` reads a channel's
  parameter frame. Give it NXP's `*_auto.h` with `--names`, or the ETEC `.map` with `--map`, and the fields come out
  named (signed ones with their sign).

Note that 'not halted' doesn't mean 'not felt'. On m77-etpu's AN4907 rig, one or two one-shot reads moved the
eTPU's output edges in 3 of 4 boots, and so did reads of SIU registers with no eTPU memory touched at all. It seems
to be the bus read itself, and there's no priority knob to stop it, so Dory warns whenever you read eTPU
parameters.

## Stopping it

`e200 halt`, `step`, `go`, `faults`, the breakpoints and watchpoints, `capture`, `gdbserver` (Core0 to gdb, Core1
as a read-only thread), and on the eTPU `etpu halt`, `step`, `break`, `force` and `regs`. They work, but stopping
the MPC5777C costs more than it does on a Cortex-M. Core1 is never halted (gdb gets it read-only, and `cores`
reads it from the PC FIFO). Past that, three things to know.

The freeze. Once a core has halted (`reset --halt` counts), the debug freeze holds for as long as JCOMP stays up,
through any `go`. SWT_A, PIT, STM, the eMIOS channels with FREN and the other freezable blocks stay stopped. Dory
says so the first time. `--tap-release` lets the pin go at the end, which ends the freeze.

NCF 9. Raising JCOMP from low sets FCCU NCF 9 (SPURIOUS_DEBUG_SSCM_ACTIVATION) about 1 time in 33: 82 in 2703 rises
(95%: 1 in 27 to 1 in 41). It doesn't matter what order the pins come up in or how long JCOMP was low. It's the rise
itself. On stock NCF 9 isn't enabled, so nothing happens, but on an image that reacts to it you'd see a fault. Dory
warns if the FCCU is set to react. The fix is fewer rises: `dory batch FILE` runs a whole file of commands in one
session, so JCOMP comes up once. 450 rounds of `safety`, `halt` and `go` in one batch (1350 commands, 31 s) never
set NCF 9. The catch is the freeze, held for the rest of the batch after any halt. To count rises yourself, set
`DORY_RISE_LOG=FILE` and run `dory rises FILE` for the rate.

Angle-mode eTPU code. Halting an engine that runs CRANK or CAM costs the engine its sync, and `go` doesn't bring it
back. On the AN4907 rig CRANK was in full sync before a halt of under a second, dropped to SEEK two seconds after
`go` (TIMEOUT and STALL set), and was only at PRE_FULL_SYNC five seconds on. TCR1 keeps counting through the halt at
its normal rate (NB61), so the time-based channels see the halt as lost time: a match that came due during it gets
served late, after `go`. TCR2 is untested, as on that rig the crank teeth come from the halted engine itself. With a `--map` that has CRANK or CAM in it, Dory says this once. Also note that `etpu
regs` writes a nonce into the serviced channel's frame to find it, so it isn't read-only.

## What it won't do, and why

- eTPU reads on stock. Stock sets SIU_HLT1's ETPUA and ETPUC bits, which halt all three engines, and a read there
  bus-errors. So `etpu params` stops and says so rather than read. Run it on an image that leaves them running.
- An eTPU data word with bad ECC (never written since power-on) raises NCF 20 when read, and it won't clear until
  MESR is cleared first. Dory checks MESR and tells you the order.
- Reserved offsets. Some reserved words in the SVD machine-check a halted core when read (FlexCAN_A +0x0C did), so
  multi-word reads go around them and say so. `--raw` reads them anyway.
- The CSE is never read, and neither is SSCM_LCSTAT. If no valid boot header is found, `boot` says the life cycle
  decides and stops there.
- Blocks a SIU_HLT1 bit has halted are skipped (`periph` shows the gate), REACM2 included under the eTPU_C halt.
- `--no-bus` refuses every command that reads over the bus, so you can poke at JTAG and OnCE without touching the
  SoC. `profile` on a core with no PC FIFO, which would halt it for every sample, is refused there too.

## Before pushing a change

Run `scripts/ci-local.sh host wasm`, and on the board, with stock flashed and the lock held,
`bench/mpc5777c/smoke/smoke.sh`. It runs the read-only commands above as one batch (one rise, nothing halted)
and holds each output to the lines in `smoke.expect`. A mismatch names the command.

## Cites

The numbers and claims above, by GAPS/DORY-NEXT row: MIDR and PFCR1 G9529; `cores` G9535; `boot` G9661, `--dis`
G9663; safety names G9570, `--armed` and stock's FCCU G9563, G9565; reads moving the eTPU G9406, G9410, G9415,
G9416, no bus-priority knob G9418; freeze TR1, G8376; NCF 9 G9569, G9573, G9574, rate G9660, warning G9571;
`batch` G9572 (NB56); rise log G9575, G9668; angle-mode halts G9662 (NB59), G9664, G9670 (NB61); `params --map` G9665; the `etpu regs` nonce is
in its help; SIU_HLT1 and the eTPU G9525, G9539; NCF 20 G9526; reserved offsets G9566, G9568; CSE G9564;
REACM2 G9537; `--no-bus` G9521, G9532, G9560; smoke check G9666.
