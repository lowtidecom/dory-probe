#!/bin/bash
# Run 1 of etpu-nexus.md. Usage: etpu1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  local t0=$(date +%s.%N)
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  echo "$n $name rc=$rc t0=$t0 t1=$(date +%s.%N)" >> "$O/times.txt"
  echo "$n $name rc=$rc $(jq -c '.error.message // empty' "$f" 2>/dev/null)"
}
run id e200 etpu id
for p in p101:0x4007e530 p104:0x4007e472; do
  IFS=: read name stop <<< "$p"
  for k in 1 2 3; do
    b=$name-$k
    run $b-rh e200 reset --halt
    run $b-run e200 run-ram ~/etpu-probe/$name.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop $stop --seconds 5.0 --swt-off
    run $b-s0 e200 etpu status
    run $b-h e200 etpu halt
    run $b-s1 e200 etpu status
    run $b-st e200 etpu step 3
    run $b-g e200 etpu go
    run $b-s2 e200 etpu status
    run $b-sb e200 etpu status --engine b
    run $b-sc e200 etpu status --engine c
  done
done
run stock-reset e200 reset
sleep 1
run stock-status e200 status
