#!/bin/bash
# Run 2 of nexus-cache.md (V5, V6). Usage: nexus-cache2.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
BIN=$(dirname "$0")/cache-view.bin
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  echo "$n $name rc=$?"
}
for b in K1 K2 K3; do
  run $b-reset e200 reset --halt
  run $b-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off
  sleep 0.5
  run $b-halt e200 halt
  run $b-regs0 e200 regs
  run $b-x-l1csr0 e200 exec 0x7FF2FAA6
  run $b-l1csr0 e200 regs
  run $b-x-lis e200 exec 0x73E2E007
  run $b-x-mas0 e200 exec 0x7FF09BA6
  run $b-x-tlbre e200 exec 0x7C000764
  run $b-x-mas1 e200 exec 0x7FF19AA6
  run $b-mas1 e200 regs
  run $b-x-mas2 e200 exec 0x7FF29AA6
  run $b-mas2 e200 regs
  run $b-x-mas3 e200 exec 0x7FF39AA6
  run $b-mas3 e200 regs
  for a in 0x40010800 0x40010880; do
    run $b-w-$a e200 nexus write $a 0x12345678 --no-readback
    run $b-nexus-$a e200 peek $a --view nexus
    run $b-cached-$a e200 peek $a --view cached
    run $b-bypass-$a e200 peek $a --view bypass
  done
done
run stock-reset e200 reset
sleep 1
run stock-pcfifo e200 pcfifo
