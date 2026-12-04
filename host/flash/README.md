# Flash routines

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

The routines `dory flash` (dulse-design docs/147 §147.6) and `dory bus` (docs/152 W10) load into target RAM.

* `stm32f4_flm.c` is an FLM for the STM32F40x/41x/42x/43x. `build.sh` builds it twice (WSL `arm-none-eabi-gcc`): `parts/flash/stm32f4.flm` is x32 for VDD 2.7-3.6 V, and `stm32f4-x8.flm` is x8 for any VDD from 1.8 V.
* `mpc56_prog.s` is the e200 routine for the MPC5606B, in VLE (CodeWarrior's `mwasmeppc`). `mpc56_extract.py` turns its object file into `parts/flash/mpc56.json`.
* `stm32f4_bus.c` is the bus routine for the STM32F4s (docs/152 W10): `dory bus uart/i2c/i2c-scan/spi` with the default `--via core` loads it into the `[bus] ram` window and runs one entry per transfer. It drives the chip's own USART, I2C or SPI when `busrun` gave it a base, else it bit-bangs the pins on the DWT cycle counter. The job block layout (status, where, base, spin, the pins, the data) is `struct job` at the top of the file and has to match `Job` in `host/src/busrun.rs`. `build.sh` builds it to `parts/flash/stm32f4-bus.elf` and refuses it if gcc put in a memset/memcpy call or a 32-bit instruction other than BL (armv6-m instructions, though the bit-bang needs the DWT cycle counter, so an M0 would need another timer).
* `flm.ld` is the linker script for an FLM: PrgCode at 0, PrgData, DevDscr.

The built files are committed, so you only need a cross compiler if you change one.

## Before you write a routine or a [flash] section

Most of this list comes from the first STM32F4 routine, which passed every test we had and still had three holes in it (G7206-G7209, below). The common thread was that each check was made from our own work, so it could only agree with it.

1. Get the vendor's own routine for the part (its FLM from the CMSIS pack, or whatever their IDE loads). Disassemble it and diff what it does against yours, register by register: what it writes in `Init` that you don't, what it does inside its busy waits, what PSIZE (or the part's equivalent) it uses. Each difference is either a bug of yours or a reason you can write down.
2. Run the vendor's routine through `dory flash --routine FILE` on the fake and on a board, same sectors as yours, and compare times. A big time difference has a cause, so find it.
3. Read the flash chapter's 'must' and 'note' sentences, not just the program and erase sequences: supply range vs parallelism, caches, anything about watchdogs. Then the errata sheet's flash section.
4. Ask what else is running while the routine runs. The core is running your code, so debug freezes (DBG_IWDG_STOP and friends) don't apply. A watchdog the application started, or one on from reset by option byte, still counts.
5. Ask what the board brings that the part file can't know: supply voltage mostly. If the routine depends on it, put the range in `[flash] vdd_mv` and let dory pick or refuse.
6. Build for something the fake runs. The fake bench runs the routine's real bytes (`host/src/fake_thumb.rs`, Thumb-1 + BL), so build for armv6-m. `build.sh` fails if anything else gets in. Don't model the routine in Rust; model the peripheral and let the routine's code drive it.
7. Write each test so it fails without the fix, and check that it does: build the routine with the fix taken out (`sed` on a copy works) and watch the test go red.
8. For the FLM format itself, test the reader against at least one vendor FLM, not only ours.

## How G7206-G7209 got in

G7206: dory refused every Keil FLM. The table section is `DevDscr` and both our reader and our own routine said `DevDsc`.
* Why: the reader was written from our own FLM rather than from ARM's spec or a vendor file, so our own mistake was the only test input.
* What would have caught it: loading any one vendor FLM (item 8). It's now found by the `FlashDevice` symbol, and a test renames the section.

G7207: our routine didn't feed the IWDG, and `Init` didn't give a hardware watchdog its longest timeout. A 128 KB erase takes about 1 s against the IWDG's 0.5 s reset timeout. dory also didn't stop the IWDG while the core sat halted between calls.
* Why: the routine was written from RM0090's program and erase sequences (the happy path), with no look at ST's routine. Worse, the fake ran a Rust copy of what we meant the routine to do, so it had no way to notice something left out. It also had no watchdog, and no notion of time.
* What would have caught it: the vendor diff (item 1), or a fake that runs the real bytes against a watchdog (item 6).
* Now: the routine feeds KR in every busy wait, and `Init` sets PR 6/RLR 0xFFF when WDG_SW is 0. `[flash] setup` sets DBG_IWDG_STOP for the run and puts it back after. Two tests (software watchdog, hardware watchdog) each fail with their half of the fix taken out.

G7208: we erased and programmed x32, which RM0090 Table 13 allows only from 2.7 V, and nothing knew the board's supply.
* Why: the same happy path. The x32 sequence is the one the RM walks through, and both bench boards are 3.3 V, so nothing on the bench could disagree.
* What would have caught it: item 3 (the PSIZE note in §3.6.2 says out-of-range parallelism 'may not be retained'), or item 2 (ST's erase is x8 and twice as slow, which needs explaining).
* Now: two routines, each with its supply range in the part file. `supply_mv` holds the board's supply, `--vdd` overrides it, and a supply nothing covers is refused. The fake counts out-of-spec operations at its own `vdd_mv`.

G7209: the routine didn't touch the ART caches. ST's `Init` turns them off. RM0090 doesn't say a programmed line can be read stale through the D-cache, and the bench never showed it, but nothing rules it out either.
* Why and what would have caught it: as G7207 (item 1).
* Now: after each erase and program, any cache that's on is reset and left on.

One more from the same root: the old fake checked that r9 pointed at PrgData. Our routine has no static data, so silicon doesn't care. The fake had a rule the chip doesn't, and a test that leaned on it. With the real bytes running, that test is gone (a return that misses the BKPT replaces it).

## The fake's clock

`host/src/fake_f4flash.rs` counts time in the routine's instructions, at 1/256 of a 16 MHz core:
* The IWDG's default timeout (0.51 s) is 32768 instructions.
* A 128 KB erase is about 64k instructions (about 1 s; the F429 measured 0.92 s).
* A 16 KB erase is about 0.2 s.

So an unfed 16 KB erase survives the default watchdog and an unfed 128 KB one doesn't, as on silicon. The program loop's own instructions aren't scaled, so programming looks slower on the fake than it is. That only makes the watchdog test stricter.
