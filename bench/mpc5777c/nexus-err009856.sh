#!/bin/bash
# T6 of nexus-two-core.md: ERR009856 with the SWTs turned on while both cores run. Usage: nexus-err009856.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
BIN=$(dirname "$0")/dual-loop.bin
SWTA=0xFFF38000
SWTB=0xFFF34000
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  local t0=$(date +%s.%N)
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  local t1=$(date +%s.%N)
  echo "$n $name rc=$rc t0=$t0 t1=$t1" >> "$O/times.txt"
  echo "$n $name rc=$rc $(jq -c '.json.error.message // empty' "$f" 2>/dev/null)"
}
h() { printf "0x%X" $(($1 + $2)); }
boot() { run "$1-reset" e200 reset --halt; run "$1-runram" e200 run-ram "$BIN" --at 0x40010000 --swt-off; sleep 0.5; }
variant() { # variant NAME halt|nohalt ACTION...: both running, SWTs on, halt --both, the action, 3 s, SWTs off, CO
  local name=$1 halt=$2; shift 2
  for s in $SWTA $SWTB; do
    run "$name-unlock1" e200 nexus write $(h $s 0x10) 0xC520 --no-readback
    run "$name-unlock2" e200 nexus write $(h $s 0x10) 0xD928 --no-readback
    run "$name-to" e200 nexus write $(h $s 8) 0xFFFFFFFF
  done
  run "$name-on-$SWTA" e200 nexus write $SWTA 0xFF00004B
  run "$name-on-$SWTB" e200 nexus write $SWTB 0xFF00004B
  if [ "$halt" = halt ]; then run "$name-halt" e200 halt --both; fi
  if [ $# -gt 0 ]; then run "$name-act" "$@"; fi
  sleep 3
  run "$name-off-$SWTA" e200 nexus write $SWTA 0xFF00004A
  run "$name-off-$SWTB" e200 nexus write $SWTB 0xFF00004A
  for s in $SWTA $SWTB; do run "$name-co-$s" e200 nexus read $(h $s 0x14) 4; done
  if [ "$halt" = halt ]; then run "$name-go" e200 go --both; fi
}
for b in V1 V2 V3; do
  boot $b
  variant $b-none halt
  variant $b-stepboth halt e200 step --both
  variant $b-step0 halt e200 step
  variant $b-step0x10 halt e200 step 10
  variant $b-step1 halt e200 step --cpu 1
  variant $b-running nohalt
done
run stock-reset e200 reset
sleep 1
run stock-status e200 status
