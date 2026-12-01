#!/bin/bash -l
# Build the Dory firmware for the Pico and the Pico 2.
# Usage: scripts/build-firmware.sh [build-root]   (default ~/dory/build)
# PICO_SDK_PATH defaults to ~/dory/pico-sdk (2.3.0 or newer).
set -e
here="$(cd "$(dirname "$0")/.." && pwd)"
root="${1:-$HOME/dory/build}"
sdk="${PICO_SDK_PATH:-$HOME/dory/pico-sdk}"
mkdir -p "$root"
for board in pico pico2; do
  out="$root/$board"
  cmake -S "$here/firmware" -B "$out" -G Ninja -DPICO_SDK_PATH="$sdk" -DPICO_BOARD="$board" \
    -DCMAKE_BUILD_TYPE=Release > "$out.cmake.log" 2>&1 || { tail -30 "$out.cmake.log"; exit 1; }
  cmake --build "$out" > "$out.build.log" 2>&1 || { grep -E "error|Error" "$out.build.log" | head -30; exit 1; }
  ls -l "$out"/*.uf2
  arm-none-eabi-size "$out"/*.elf | tail -1
done
