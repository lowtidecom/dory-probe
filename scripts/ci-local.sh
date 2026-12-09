#!/bin/bash
# The same steps GitHub Actions runs (.github/workflows/ci.yml calls this script), so CI can be checked without a push.
#
#   scripts/ci-local.sh [host] [wasm] [webtest] [fwtests] [fwbuild]      (no argument: all five)
#
#   host     cargo test, then cargo clippy with warnings as errors, in host/
#   wasm     the host lib and web/ (the page's crate) built for wasm32-unknown-unknown, clippy with warnings
#            as errors on both, and std's clock and sleep banned in the lib (they panic on wasm32)
#   webtest  web/serve.py --test: the page in headless Chrome against the native dory on the fake bench, line
#            for line, and on the fake WebUSB Dory (needs python3 and Chrome; a missing one is a failed step)
#   fwtests  the host tests in firmware/test/*.c, built with cc -Wall -Wextra -Werror
#   fwbuild  both firmware builds (scripts/build-firmware.sh), scripts/check_usb_desc.py on both ELFs,
#            the UF2s copied to $DORY_CI_OUT/uf2
#
# Needs a Linux shell (WSL on this PC) for fwtests and fwbuild: cc, cmake, ninja, arm-none-eabi-gcc, python3,
# the pico-sdk 2.3.x in $PICO_SDK_PATH (default ~/dory/pico-sdk), and the freertos submodule checked out
# (git submodule update --init --recursive). A missing tool is a failed step, not a skipped one.
# Every step runs; the exit code is 1 if any of them failed. Build output goes to $DORY_CI_OUT
# (default ~/dory/ci-out, outside the repository).
here="$(cd "$(dirname "$0")/.." && pwd)"
out="${DORY_CI_OUT:-$HOME/dory/ci-out}"
steps=("$@")
[ ${#steps[@]} -eq 0 ] && steps=(host wasm webtest fwtests fwbuild)
failed=()

step_host() {
  # the generated 5777C tables against the SVD (G9567): prints SKIP and the path when there's no dulse checkout
  python3 "$here/scripts/check_generated_5777c.py" || return 1
  cd "$here/host" || return 1
  cargo test || return 1
  cargo clippy --all-targets -- -D warnings
}

step_wasm() {
  cd "$here/host" || return 1
  # the std clock and sleep panic on wasm32: banned there (scripts/clippy-wasm/clippy.toml)
  CLIPPY_CONF_DIR="$here/scripts/clippy-wasm" cargo clippy --lib --target wasm32-unknown-unknown -- -D warnings || return 1
  cd "$here/web" || return 1
  cargo clippy --release --target wasm32-unknown-unknown -- -D warnings || return 1
  cargo build --release --target wasm32-unknown-unknown
}

step_webtest() {
  python3 "$here/web/serve.py" --test
}

step_fwtests() {
  local rc=0 t
  mkdir -p "$out/fwtests" || return 1
  for t in "$here"/firmware/test/*.c; do
    local exe="$out/fwtests/$(basename "$t" .c)"
    cc -O1 -Wall -Wextra -Werror -o "$exe" "$t" || { rc=1; continue; }
    "$exe" || rc=1
  done
  return $rc
}

step_fwbuild() {
  [ -f "$here/firmware/freertos/CMakeLists.txt" ] || { echo "firmware/freertos is empty: git submodule update --init --recursive"; return 1; }
  "$here/scripts/build-firmware.sh" "$out/build" || return 1
  local rc=0 b
  mkdir -p "$out/uf2" || return 1
  for b in pico pico2; do
    python3 "$here/scripts/check_usb_desc.py" "$out/build/$b/dory_on_$b.elf" || rc=1
    cp "$out/build/$b/dory_on_$b.uf2" "$out/uf2/" || rc=1
  done
  return $rc
}

for s in "${steps[@]}"; do
  case "$s" in host|wasm|webtest|fwtests|fwbuild) ;; *) echo "unknown step: $s"; exit 2 ;; esac
done
for s in "${steps[@]}"; do
  echo "=== $s"
  if ( set -o pipefail; "step_$s" ); then echo "=== $s: ok"; else echo "=== $s: FAILED"; failed+=("$s"); fi
done
if [ ${#failed[@]} -gt 0 ]; then echo "FAILED: ${failed[*]}"; exit 1; fi
echo "all steps passed: ${steps[*]}"
