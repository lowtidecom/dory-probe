# Dory

Dory is the Dulse bring-up probe: one Raspberry Pi Pico or Pico 2 that does the debug port and
the serial ports, so a new board needs one tool. The design is dulse-design docs/141.

Dory only does wires. It knows SWD, JTAG, the UARTs and so on, and nothing about any CPU. The
debug architectures (ADIv5/v6, the RISC-V debug module) and discovery are in the host crate here.
What a particular part needs (its debug topology, register names, which reads change state, flash
algorithms) comes from the Dulse chip models, through `dulsec`, which depends on this repository.

| Directory | What's in it |
|---|---|
| `firmware/` | The probe firmware, forked from Raspberry Pi's [debugprobe](https://github.com/raspberrypi/debugprobe) |
| `host/` | The `dory` Rust crate and the `dory` command |
| `board/` | The carrier board (not started) |

State and what's next: [DORY-NEXT.md](DORY-NEXT.md).

## Building the firmware

It needs pico-sdk 2.3.0 or newer and arm-none-eabi-gcc. Get the submodules first (FreeRTOS has its own nested one, with the RP2350 port):

```bash
git submodule update --init --recursive
cmake -S firmware -B build-pico2 -DPICO_SDK_PATH=/path/to/pico-sdk -DPICO_BOARD=pico2
cmake --build build-pico2
cmake -S firmware -B build-pico -DPICO_SDK_PATH=/path/to/pico-sdk -DPICO_BOARD=pico
cmake --build build-pico
```

Copy the `.uf2` to the board while it's in BOOTSEL mode.

## Licence

New code is Apache-2.0 ([LICENSE](LICENSE)). The forked firmware keeps its own MIT, Apache-2.0
and BSD-3-Clause headers file by file: see [NOTICE](NOTICE).
