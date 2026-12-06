#!/bin/bash
# Run 5 of ncf9.md: m60, time vs peek. Usage: ncf9e.sh DORY OUTDIR
D=$1
O=$2
P5="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
P6="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
PN="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
OLD=~/h-probe/dory-819cd22
mkdir -p "$O"
n=0
runp() {  # runp NAME BINARY PROBEFLAGS ARGS
  local name=$1 bin=$2 pf=$3; shift 3
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  local t0=$(date +%s.%N)
  "$bin" "$@" $pf --json > "$f" 2> "$f.err"
  local rc=$?
  local t1=$(date +%s.%N)
  echo "$n $name rc=$rc t0=$t0 t1=$t1" >> "$O/times.txt"
  echo "$n $name rc=$rc $(jq -c '.error.message // empty' "$f" 2>/dev/null)"
}
ncf() { runp "$1-op10" "$D" "$P5" e200 nexus write 0xC3F80000 0xA --no-readback; runp "$1-ncf" "$D" "$P5" e200 nexus read 0xC3F80080 8; }
# m60 6 boots at 6000 kHz, 3 at 5000, m81 3 at 6000 (control). NCF read right after run-ram, after 1 s idle, after
# the peek, after another 1 s, right after the reset and 1 s after it
for p in m60:0x4007e646:391:6:1-2-3-4-5-6 m60:0x4007e646:391:5:k1-k2-k3 m81:0x4007e3da:337:6:1-2-3; do
  IFS=: read name stop slots khz ks <<< "$p"
  PF="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz ${khz}000"
  for k in ${ks//-/ }; do
    b=$name-$k
    runp $b-rh "$D" "$PF" e200 reset --halt
    ncf $b-a
    runp $b-run "$D" "$PF" e200 run-ram ~/m-probe/$name.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop $stop --seconds 5.0 --swt-off
    ncf $b-b
    sleep 1
    ncf $b-b2
    runp $b-peek "$D" "$PF" e200 peek 0x4007e800 $slots
    ncf $b-c
    sleep 1
    ncf $b-c2
    runp $b-r "$D" "$PF" e200 reset
    ncf $b-d
    sleep 1
    ncf $b-d2
  done
done
runp stock-reset "$D" "$P5" e200 reset
sleep 1
runp stock-status "$D" "$P5" e200 status
