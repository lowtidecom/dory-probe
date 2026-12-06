#!/bin/bash
# ncf9.md run 11: the JCOMP release, floated (the board's pull-down) vs driven low first. Usage: ncf9k.sh DORY OUTDIR [N]
D=$1
O=$2
N=${3:-700}
S="--probe 1C3EB85637B5D9F5"
PF="$S --tap-enable GP8 --khz 5000"
H=$(dirname "$0")
mkdir -p "$O"
"$D" e200 reset --halt $PF --json > "$O/rh.json" 2>&1
"$D" e200 run-ram "$H/ncf9-mon.bin" --at 0x40010000 --swt-off $PF --json > "$O/run.json" 2>&1
sleep 0.5
cnt() { DORY_TAP_RELEASE=low "$D" e200 nexus read 0x40010400 12 $PF --json 2>/dev/null | jq -r '.result.words | join(" ")'; }
step() {
  local name=$1 rel=$2; shift 2
  local a=$(cnt) t0=$(date +%s.%N) fails=0
  for i in $(seq 1 $N); do DORY_TAP_RELEASE=$rel "$D" "$@" > /dev/null 2>&1 || fails=$((fails + 1)); done
  local t1=$(date +%s.%N) b=$(cnt)
  echo -e "$name\t$N\t$fails\t$t0\t$t1\t$a\t$b" | tee -a "$O/steps.tsv"
}
for blk in 1 2 3 4; do
  if [ $((blk % 2)) = 1 ]; then order="F L"; else order="L F"; fi
  for a in $order; do
    if [ $a = F ]; then step F-$blk float info $S --tap-enable GP8; else step L-$blk low info $S --tap-enable GP8; fi
  done
done
step S3-1 low e200 status $PF
step S3-2 low e200 status $PF
"$D" e200 nexus read 0x40010400 528 $PF --json > "$O/log.json" 2>&1
"$D" e200 reset $PF --json > "$O/r.json" 2>&1
sleep 1
"$D" e200 status $PF --json > "$O/stock-status.json" 2>&1
