#!/bin/bash
# gdb-flash.md run F4. Usage: gf1.sh DORY OUTDIR (gf4.gdb beside this)
D=$1
O=$2
F=~/forN/forN/blinkflash/out/devb_blink.bin
S=~/forN/stock-large.bin
G=$(dirname "$0")/gf4.gdb
P5="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
P6="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
run() {
  local name=$1 p=$2; shift 2
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  timeout 300 "$D" "$@" $p --json > "$f" 2> "$f.err"
  echo "$n $name rc=$? $(jq -c '[.result.pc // .result.cores // .result.data // .result.match // .result.verified // empty, .error.message // empty]' "$f" 2>/dev/null | head -c 300)"
}
for k in 1 2 3; do
  run b$k-rst "$P5" e200 reset
  sleep 1
  run b$k-st0 "$P5" e200 status
  run b$k-x0 "$P5" e200 nexus read 0x40000000 16
  n=$((n + 1))
  s=$(printf "%s/%03d-b%d-server" "$O" $n $k)
  "$D" e200 gdbserver --port 3342 --log $P5 --json > "$s.json" 2> "$s.err" &
  pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  t0=$(date +%s.%N)
  timeout 300 gdb-multiarch -batch -nx -x "$G" > "$O/b$k-gdb.txt" 2>&1
  echo "$n b$k-gdb rc=$? $(echo "$(date +%s.%N) - $t0" | bc) s"
  wait $pid
  echo "$n b$k-server rc=$?"
  run b$k-vb "$P6" flash verify "$F" 0x00800000
  run b$k-rb "$P6" e200 reset
  sleep 1
  run b$k-x1 "$P6" e200 nexus read 0x40000000 4
  sleep 1
  run b$k-x2 "$P6" e200 nexus read 0x40000000 4
  run b$k-st1 "$P6" e200 status
  run b$k-fs "$P6" flash "$S" 0x00800000 --reset-after
  run b$k-vs "$P6" flash verify "$S" 0x00800000
  sleep 1
  run b$k-st2 "$P6" e200 status
  if ! jq -e '.ok' "$(printf "%s/%03d-b%d-vs.json" "$O" $((n-1)) $k)" > /dev/null; then echo "RESTORE FAILED b$k"; exit 1; fi
done
