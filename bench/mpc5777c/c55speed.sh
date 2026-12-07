#!/bin/bash
# N, DORY-NEXT item 3: where the C55 erased check's 2.18 s for 256 KB goes, before anything drops the DV guard.
# Pre-registered (2026-12-07): a 64-bit access by the engine is RWCS + 2 RWD captures, about 156 TCK, so 32768
# accesses are ~0.85 s of clock at 6 MHz. If the read is clock-bound, 3000 kHz takes ~2x and 1500 kHz ~4x the
# 6000 kHz time; if it's paced by the probe (item 9's 256 us), the time barely moves with the clock. 32 KB against
# 256 KB splits the fixed cost from the per-byte one. Reads only (stock running). Then a pin reset back to stock.
# Usage: c55speed.sh DORY OUTDIR
D=$1
O=$2
SER=1C3EB85637B5D9F5
H=$(dirname "$0")
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; local t0=$(date +%s.%N); timeout 180 "$D" "$@" --probe $SER --tap-enable GP8 2>&1; local rc=$?; local t1=$(date +%s.%N); echo "(rc $rc, $(echo "$t1 - $t0" | bc) s)"; } > "$f"
  cat "$f"; echo
}
cd "$H"
ex e200 status --khz 6000
for k in 6000 3000 1500; do
  for i in 1 2 3; do
    ex e200 read 0x00840000 262144 --out /tmp/c55s-$k-$i.bin --khz $k
  done
done
for i in 1 2 3; do
  ex e200 read 0x00840000 32768 --out /tmp/c55s-32k-$i.bin --khz 6000
done
md5sum /tmp/c55s-*.bin | awk '{print $1}' | sort | uniq -c > "$O/md5.txt"
cat "$O/md5.txt"
head -c 32768 /tmp/c55s-6000-1.bin | md5sum >> "$O/md5.txt"
ex e200 reset --khz 6000
ex e200 status --khz 6000
grep -h "^(rc" "$O"/*.txt | sed 's/,.*//' | sort | uniq -c
