#!/bin/bash
# N, twenty-first list: reflash the MPC Dory with PINDRIVE's 'mode before' (G8376), then `e200 top` on the probe loop
# against the host loop (G8375) on stock and on devb_dual_long, and the freeze notice (Q13) once and only once.
# Usage: top-probe.sh DORY OUTDIR UF2
D=$1
O=$2
U=$3
SER=1C3EB85637B5D9F5
P="--probe $SER --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  cat "$f"; echo
}
cd "$H"
if [ -n "$U" ]; then
  "$D" bootsel --probe $SER; echo "(bootsel rc $?)"
  sleep 3
  ~/rp2350/bin/picotool load -x "$U" --ser $SER; echo "(picotool rc $?)"
  sleep 4
  "$D" info --probe $SER | head -6
fi
# the pin is an input after the reflash: the first command raises it and says so, the second finds it up
ex e200 status
ex e200 status
ex e200 status --json
ex e200 safety
ex e200 top --samples 100
ex e200 top --samples 100 --host-loop
ex e200 top --samples 500 --gap-ms 0
# the C55's erased-block check is a whole-block Nexus read: how long one 256 KB read takes now (DORY-NEXT item 3)
for i in 1 2; do
  t0=$(date +%s.%N); ex e200 read 0x00840000 262144 --out /tmp/large1.bin; t1=$(date +%s.%N)
  echo "read Large 1: $(echo "$t1 - $t0" | bc) s" | tee -a "$O/read-times.txt"
done
ex e200 reset --halt
ex e200 run-ram devb_dual_long.bin --at 0x40000000 --swt-off
sleep 0.5
ex e200 status --both
ex e200 safety --clear-ncf 42
ex e200 top --samples 100
ex e200 top --samples 100 --host-loop
ex e200 top --samples 100 --json
ex e200 reset
sleep 1
ex e200 status
ex e200 safety
grep -h "(rc" "$O"/*.txt | sort | uniq -c
