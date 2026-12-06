#!/bin/bash
# top.md T1r. Usage: top1r.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  timeout 120 "$D" "$@" $P --json > "$f" 2> "$f.err"
  echo "$n $name rc=$? $(jq -c '[.result.cores[]? | [.cpu, .reads, .reset_reads, (.targets[0].target // null)]]' "$f" 2>/dev/null | head -c 200)"
}
for k in 1 2 3; do
  run r$k-rst e200 reset
  sleep 1
  run r$k-top e200 top --samples 500
  run r$k-st e200 status
done
