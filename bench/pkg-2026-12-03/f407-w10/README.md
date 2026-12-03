# F407 board, docs/152 W10 bus routines

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

The owner's STM32F407VGT6 board on Dory D862B9E03D302176, 2026-12-03, its lock taken with `set -C` and removed
after. PD5 (USART2 TX, AF7) goes to Dory GP5 (UART0 RX), so `uart_w10_check.py` sends a line with `dory bus uart
PD5` and Dory's own tap says what it heard, all in one `dory serve` session.

- `01-uart.*`: the first pass. The 9600 run on USART2 timed out with the core at 0x08000338, which is the
  firmware's HardFault handler (`b .`). The rest 'worked' only because the core was still inside HardFault, where
  the MPU is off.
- `02-why-after-uart.log`, `03-fault-record.log`: the firmware's own fault log at 0x2001FFC0 says HardFault,
  CFSR 0x00000001 (IACCVIOL), HFSR 0x40000000, stacked PC 0x200005D2 = the routine's `uart_tx` entry. MPU_CTRL is 5:
  the firmware runs the MPU with SRAM execute-never. busrun now turns the MPU off for the run (MPU_CTRL saved,
  written 0, put back) and sets DEMCR's fault vector catches, so a fault halts before the firmware's handler runs.
- `04-reset.log`: SYSRESETREQ to get the firmware out of its handler. Its fault log keeps the count of 1 from
  that run (it lives across resets, the word at +4 went 6 --> 7 with the reset).
- `05-uart.*`, `14-uart-final.*`: with the MPU fix. 9600 and 115200 right on USART2 and on the bit-bang (`--bang`),
  460800 right on USART2. 1200 loses the tail (below). core-direct (W9's probe-side bit-bang) at 9600 is still
  garbage, as in W9.
- `07`-`09` `uart-slow`: 1200 and 2400/4800 with a longer line. 2400 and 4800 right. At 1200 the last 1-4 bytes
  never reach the tap, though the routine's CYCCNT count says it took the full 125 ms for 15 bytes. A 2 ms gap
  between the host's DHCSR polls changed nothing (08). Holding off the put-back by 60 ms let the bit-bang's line
  through whole and one more byte of USART2's (09). After the put-back fix (15) there's no low after the line at
  all and 1200 still loses the tail, so it's Dory's receiver (docs/153 Q10), not the break. Not fixed (DORY-NEXT).
- `10-float-check.log`: weak pull up then down on the pins with I2C/SPI AFs. PB6/PB7 float (I2C1), PB8/PB9 are
  held low, PB12/PB13/PB15 float and PB14 is held high (fine for MISO, which is only read).
- `11-i2c-spi.log`: I2C1 on PB6/PB7 at 100 kHz and 400 kHz (380952 Hz real, CCR 0x800e) with no device: scans find
  nothing, a read NACKs at the address. PE12/PE13 (no I2C AF) run the bit-bang and say why. SPI refused MISO for
  want of `--allow`, which was wrong (fixed: an input only gets the part file's rules).
- `12-spi.log`: SPI2's pins went to the bit-bang because the part file had no SCK/MOSI for SPI2: the data sheet table
  runs names together ("SPI2_SCKI2S2_CK") and `scripts/part_bus_from_af.py` missed them. Fixed, F40x 30 --> 37 AF
  rows (F42x unchanged; its "UART7_Tx" needed the match to ignore case).
- `15-uart-letgo.*`: the trailing 0x00 on every line in 05/14 was the put-back: AFR and ODR reached PD5 (an input
  as found, `pkg get` before and after) before MODER did. With the pins let go to inputs first it's gone.
- `13-spi2.log`: SPI2 on its own peripheral at 1 MHz (/16) and 250 kHz (/64 for 400k asked), all ones with nothing on
  MISO.

Each set ends with `dory why` (core running) and CFSR 0. The firmware runs as found.

Later the same day, for the pins.rs put-back fix and the Dory reflash (docs/153's DELAY fix, a1b0759):

- `17-glitch-before.*`, `18-glitch-after.*` (`putback_glitch.py`): `pkg set PD5=high` then its put-back, 5 times each
  at 921600 and 115200 with Dory's tap listening. Before (dory at cb79d9c, ODR back before MODER) every put-back
  gave the tap one byte: 0x00 at 921600, so the low lasts more than ~9 bit times (10 us), and a byte with its top bit
  set at 115200, so less than ~8 bit times (70 us). That fits docs/153's 47 us. After (MODER let go first): 0 bytes
  in all 10.
- `19-dory-before.log`, `20-reflash.log`, `21-doctor.log`, `22-uart-reflashed.*`: the F407's Dory (level full)
  reflashed with `out/dory_on_pico2.master-a1b0759.uf2`, doctor clean to 18.75 MHz, the W10 UART check 5 of 7 as before
  (the 1200 tail and core-direct at 9600). `reflash.ps1` said it timed out waiting for the Dory to come back, but
  that was the script: it read `dory list --json` as a bare list, and the answer is `{result: {probes}}` now (fixed).
- `23-check-flash.log`: an attempt to compare the flash with the image through the boot ROM's CURRENT.UF2, which the
  RP2350's boot ROM doesn't have. The firmware gives no build ID either, so what says it's the new image is the copy
  (the drive went away, the boot ROM took it) and `28` below. Copied again on the way out of BOOTSEL.
- `28-coredirect-reflashed.*` (`uart_w10_coredirect.py`): core-direct at 1200, 2400, 4800 now gets the byte values
  right (W9 had them wrong at 4800 and 9600), but still loses the tail: the tap misses bytes while an engine script
  busy-waits (W9, docs/153 Q10). 9600 still has wrong bits.
- `24-f429-before.log`: the F429's Dory (D63AAE3CF3F431C4) was open in another program (Access denied, no dory
  process), so not reflashed from here.
