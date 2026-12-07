#!/bin/bash
# ncf9.md run 12: JCOMP held across processes (DORY_TAP_KEEP=1) vs released, e200 status. Usage: ncf9l.sh DORY OUTDIR [N]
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
# each count read leaves the pin as the arm it closes left it: K reads keep it up, R reads release it
cnt() { DORY_TAP_KEEP=$1 "$D" e200 nexus read 0x40010400 12 $PF --json 2>/dev/null | jq -r '.result.words | join(" ")'; }
step() {
  local name=$1 keep=$2; shift 2
  local a=$(cnt $keep) t0=$(date +%s.%N) fails=0
  for i in $(seq 1 $N); do DORY_TAP_KEEP=$keep "$D" "$@" > /dev/null 2>&1 || fails=$((fails + 1)); done
  local t1=$(date +%s.%N) b=$(cnt $keep)
  echo -e "$name\t$N\t$fails\t$t0\t$t1\t$a\t$b" | tee -a "$O/steps.tsv"
}
for blk in 1 2; do
  if [ $blk = 1 ]; then order="K R"; else order="R K"; fi
  for a in $order; do
    if [ $a = K ]; then step K-$blk 1 e200 status $PF; else step R-$blk 0 e200 status $PF; fi
  done
done
"$D" e200 nexus read 0x40010400 528 $PF --json > "$O/log.json" 2>&1
"$D" e200 reset $PF --json > "$O/r.json" 2>&1
sleep 1
"$D" e200 status $PF --json > "$O/stock-status.json" 2>&1
