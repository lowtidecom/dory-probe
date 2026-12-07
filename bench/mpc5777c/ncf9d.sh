#!/bin/bash
# Run 4 of ncf9.md: the soak-gap suspects. Usage: ncf9d.sh DORY OUTDIR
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
# M's m60 and m81 boots as M's run.py runs them (--khz 6000), NCF read after each step
for p in m60:0x4007e646:391 m81:0x4007e3da:337; do
  IFS=: read name stop slots <<< "$p"
  for k in 1 2 3; do
    b=$name-$k
    runp $b-rh "$D" "$P6" e200 reset --halt
    ncf $b-a
    runp $b-run "$D" "$P6" e200 run-ram ~/m-probe/$name.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop $stop --seconds 5.0 --swt-off
    ncf $b-b
    runp $b-peek "$D" "$P6" e200 peek 0x4007e800 $slots
    ncf $b-c
    runp $b-r "$D" "$P6" e200 reset
    sleep 1
    ncf $b-d
  done
done
# bare resets: 10 at 6000 kHz, 10 with H's 819cd22 and no --khz
for k in 1 2 3 4 5 6 7 8 9 10; do
  runp R6-$k "$D" "$P6" e200 reset
  sleep 1
  ncf R6-$k
done
for k in 1 2 3 4 5 6 7 8 9 10; do
  runp RO-$k "$OLD" "$PN" e200 reset
  sleep 1
  ncf RO-$k
done
runp stock-reset "$D" "$P5" e200 reset
sleep 1
runp stock-status "$D" "$P5" e200 status
