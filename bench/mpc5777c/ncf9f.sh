#!/bin/bash
# Run 6 of ncf9.md: halted peeks, stuffed vs Nexus. Usage: ncf9f.sh DORY OUTDIR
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
clr() {  # clear NCF 9 if the last read had it (key, then w1c)
  if jq -r '.result.words[0]' "$(ls "$O"/*-$1-ncf.json)" | grep -qi '0x.*[2367abef]..$'; then
    runp $1-key "$D" "$P5" e200 nexus write 0xC3F80090 0xAB3498FE --no-readback
    runp $1-w1c "$D" "$P5" e200 nexus write 0xC3F80080 0x200 --no-readback
  fi
}
# per boot: reset --halt, optional m60 run, then 15 x (peek 391 words, NCF read, clear if set)
for blk in S-1 N-1 MS-1 S-2 N-2 MS-2; do
  IFS=- read kind k <<< "$blk"
  b=$kind$k
  runp $b-rh "$D" "$P6" e200 reset --halt
  ncf $b-a
  if [ $kind = MS ]; then
    runp $b-run "$D" "$P6" e200 run-ram ~/m-probe/m60.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e646 --seconds 5.0 --swt-off
    ncf $b-b
  fi
  view=""
  [ $kind = N ] && view="--view nexus"
  for j in $(seq 1 15); do
    runp $b-p$j "$D" "$P6" e200 peek 0x4007e800 391 $view
    ncf $b-p$j
    clr $b-p$j
  done
  runp $b-r "$D" "$P6" e200 reset
  sleep 1
  ncf $b-d
done
runp stock-reset "$D" "$P5" e200 reset
sleep 1
runp stock-status "$D" "$P5" e200 status
