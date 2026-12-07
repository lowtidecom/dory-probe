#!/bin/bash
# freeze.md FZ10: TB2R (TCR2) on A and B with CBI+DBE on, E's P168 image. Usage: fz10.sh DORY OUTDIR
D=$1; O=$2; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
rw() { "$D" e200 nexus read $1 4 --json $P 2>> "$O/err.txt" | jq -r '.result.words[0]'; }
look() { # A/B prm2, TB1R, TB2R twice, 2 s apart
  local a1=$(rw 0xC3FC8308) b1=$(rw 0xC3FC8348) t1=$(rw 0xC3FC0024) u1=$(rw 0xC3FC0044) v1=$(rw 0xC3FC0028) w1=$(rw 0xC3FC0048)
  sleep 2
  local a2=$(rw 0xC3FC8308) b2=$(rw 0xC3FC8348) t2=$(rw 0xC3FC0024) u2=$(rw 0xC3FC0044) v2=$(rw 0xC3FC0028) w2=$(rw 0xC3FC0048)
  echo "$1 | prm2 A $(( (a2 - a1) & 0xFFFFFF )) B $(( (b2 - b1) & 0xFFFFFF )) | TB1R A $(( (t2 - t1) & 0xFFFFFF )) B $(( (u2 - u1) & 0xFFFFFF )) | TB2R A $v1->$v2 ($(( (v2 - v1) & 0xFFFFFF ))) B $w1->$w2 ($(( (w2 - w1) & 0xFFFFFF )))" | tee -a "$O/score.txt"
}
run() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" $P; echo "(rc $?)"; } > "$O/$n.txt" 2>&1; }
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$H/p168.vle.bin" --at 0x4007E000 --entry 0x4007E000 --stop 0x4007E3CA --seconds 5 --swt-off
  look "b$b K0 CBI off"
  run b$b-cbi-a e200 etpu cbi on --dbe; run b$b-cbi-b e200 etpu cbi on --dbe --engine b
  grep -h "CBI" "$O/b$b-cbi-a.txt" "$O/b$b-cbi-b.txt" | sed "s/^/b$b /" | tee -a "$O/score.txt"
  look "b$b K1 CBI+DBE on"
  run b$b-off-a e200 etpu cbi off --dbe; run b$b-off-b e200 etpu cbi off --dbe --engine b
  look "b$b K2 CBI+DBE off"
  echo >> "$O/score.txt"
done
"$D" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 1
"$D" e200 status $P | tee "$O/end-status.txt"
