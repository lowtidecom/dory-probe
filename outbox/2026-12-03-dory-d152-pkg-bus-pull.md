# Pull-ups on the bus commands (W9 addition)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Session d152-pkg, 2026-12-03, from the owner's ask for pull-ups on I2C/SPI. Logs in `bench/pkg-2026-12-03/f407-pull/`.

## What changed

- `dory bus i2c`, `bus i2c-scan` and `bus spi` take `--pull up|none`, up by default. On the core, 'up' lets a
  released line go onto the GPIO's weak pull-up (what it always did), and 'none' makes it an input with no pull, so
  only the board's own pull-ups lift it. The UART has no released lines, so it doesn't take the option.
- The result says which pull it used (`pull: {asked, used}`, and a `pull:` line).
- On boundary scan `--pull up` isn't refused. The result says the BSDL has no pull cells, so only the board's own
  pull-ups lift a released line. That's a warning only when `--pull up` is given by name; with the default, the `pull`
  field says it, so the warning doesn't repeat on every boundary-scan run.
- `--pull none` on I2C warns that the board's pull-ups are needed. That's not idle: on the F407 an I2C scan with no pull
  'found' all 112 addresses (the floating SDA reads 0, so every ACK bit looks like an ACK), and a read with no device
  'ACKed' and read 00.
- The Bus panel has a pull-up on/off select next to the bus picker, greyed out for the UART.

## The rise check

With the pull-up on, I2C runs first drive each line low, let it go, and read it 200 times in one engine transfer. The
result says where it first read 1, and then:

> if the board has no pull-ups of its own, the GPIO's ~40 kOhm pull-up (30-50k) alone sets the rise: I2C's 1 us
> standard-mode rise then allows about 30 pF of bus, and 400 kHz's 300 ns about 9 pF, so fit 4.7 kOhm for a real
> device or a longer bus.

(30-70% rise is 0.8473 R C, so 1 us / (0.8473 x 40k) is about 30 pF.) It also says whether the pull-up is what limits
this bit-bang's speed, which it isn't.

**NOTE:** the probe can't actually time the rise. On the F407 (PE12/PE13, both floating by the pull test, nothing on
them) a read takes 34 us on the probe, even back to back in one transfer, and both lines read 1 on the very first
read every time (5 of 5 runs). So the measurement is "rose in under 34 us", and the result says it plainly, with "a
scope gives the real rise". ~40k into a few pF of pin and trace should be a fraction of a us, but that's a
calculation, not a measurement. Where a line takes longer than one read (a big bus, or something pulling against it),
it says how many reads, up to 200 (about 7 ms).

The bit-bang itself is at about 39 us an edge on the F407 (113 edges in 4.4 ms on the probe, about 6 kHz SCL), so the
internal pull-up is far from limiting it. It would only matter for a real I2C master at 100 kHz and up.

## On the bench

F407 (Dory D862B9E03D302176), `run.log`, `rise.log`, `float_scan.log`:

- PE2 refused: the floating test found it held low by the board (0 pulled up or down). I then ran a pull-only scan of
  20 more pins (no drives): PE4-6, PE9-11 and PC0-3 are held low too, PE8, PB10 and PB11 are held high, and PE7,
  PE12-15, PB12 and PB13 float. That's useful for the board file, which only knows PD5-PD7 (I haven't added these, as
  it's the owner's board).
- PE12/PE13 with the pull-up: no ACK at 0x76, read ff, scan "nothing answered". That's right, as nothing is on them.
- With `--pull none`: scan answers at all 112 addresses (and warns), a read 'ACKs' with 00. The output says to fit
  pull-ups.
- `dory why` after: running, the blink on.

Fakes: goldens for `--pull none`, a bad `--pull down` (usage), `--pull up` over boundary scan (the warning), and the
existing bus goldens with the pull and rise fields. Host tests, clippy, wasm and the page test (67 of 67) pass. On the
page (f4-bus fake), the panel's I2C read gave 58 with the pull-up and 00 with none, with the same lines as the CLI.

The F429 wasn't used: the coordinator's page server still holds it.
