#!/bin/bash
# etpu-nexus.md run 9. Usage: etpu9.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  timeout 60 "$D" "$@" $P --json > "$f" 2> "$f.err"
  echo "$n $name rc=$? $(jq -c '.result.regs // [.result.mpc, .result.ds] // .error.message // empty' "$f" 2>/dev/null | head -c 300)"
}
for k in 1 2 3; do
  run b$k-rh e200 reset --halt
  run b$k-run e200 run-ram ~/etpu-probe/p141.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e342 --swt-off
  run b$k-h e200 etpu halt
  run b$k-s0 e200 etpu status
  run b$k-ra e200 etpu regs
  run b$k-s1 e200 etpu status
  run b$k-st e200 etpu step 1
  run b$k-s2 e200 etpu status
  run b$k-rb e200 etpu regs
  run b$k-s3 e200 etpu status
  run b$k-g e200 etpu go
  run b$k-rst e200 reset
done
sleep 1
run stock e200 status
