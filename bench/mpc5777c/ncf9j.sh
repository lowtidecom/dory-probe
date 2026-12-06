#!/bin/bash
# ncf9.md run 10: per-process steps with the core running, the watcher counting. Usage: ncf9j.sh DORY OUTDIR [N]
D=$1
O=$2
N=${3:-700}
S="--probe 1C3EB85637B5D9F5"
PF="$S --tap-enable GP8 --khz 5000"
H=$(dirname "$0")
mkdir -p "$O"
"$D" info $S --json > "$O/info.json" 2>&1
"$D" e200 reset --halt $PF --json > "$O/rh.json" 2>&1
"$D" e200 run-ram "$H/ncf9-mon.bin" --at 0x40010000 --swt-off $PF --json > "$O/run.json" 2>&1
sleep 0.5
cnt() { "$D" e200 nexus read 0x40010400 12 $PF --json 2>/dev/null | jq -r '.result.words | join(" ")'; }
step() {
  local name=$1; shift
  local a=$(cnt) t0=$(date +%s.%N) fails=0
  for i in $(seq 1 $N); do "$D" "$@" > /dev/null 2>&1 || fails=$((fails + 1)); done
  local t1=$(date +%s.%N) b=$(cnt)
  echo -e "$name\t$N\t$fails\t$t0\t$t1\t$a\t$b" | tee -a "$O/steps.tsv"
}
for pass in 1 2; do
  if [ $pass = 1 ]; then order="P0 P1 P2 P3"; else order="P3 P2 P1 P0"; fi
  for s in $order; do
    case $s in
      P0) step P0-$pass info $S ;;
      P1) step P1-$pass info $S --tap-enable GP8 ;;
      P2) step P2-$pass scan --jtag-only $S --tap-enable GP8 --khz 5000 ;;
      P3) step P3-$pass e200 status $PF ;;
    esac
  done
done
"$D" e200 nexus read 0x40010400 528 $PF --json > "$O/log.json" 2>&1
"$D" e200 reset $PF --json > "$O/r.json" 2>&1
sleep 1
"$D" e200 status $PF --json > "$O/stock-status.json" 2>&1
