#!/bin/bash
# freeze.md FZ9: CBI+DBE on, then JCOMP let go (go --tap-release) for 3 s, then raised again. Usage: fz9.sh DORY OUTDIR
D=$1; O=$2; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
rw() { "$D" e200 nexus read $1 4 --json $P 2>> "$O/err.txt" | jq -r '.result.words[0]'; }
look() { # look TAG: A prm2, B prm2, A TB1R, B TB1R twice, 2 s apart
  local a1=$(rw 0xC3FC8308) b1=$(rw 0xC3FC8348) t1=$(rw 0xC3FC0024) u1=$(rw 0xC3FC0044)
  sleep 2
  local a2=$(rw 0xC3FC8308) b2=$(rw 0xC3FC8348) t2=$(rw 0xC3FC0024) u2=$(rw 0xC3FC0044)
  LASTA=$a2; LASTB=$b2
  echo "$1 | A prm2 $a1->$a2 ($(( (a2 - a1) & 0xFFFFFF ))) B prm2 $b1->$b2 ($(( (b2 - b1) & 0xFFFFFF ))) | A TB1R $(( (t2 - t1) & 0xFFFFFF )) B TB1R $(( (u2 - u1) & 0xFFFFFF ))" | tee -a "$O/score.txt"
}
run() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" $P; echo "(rc $?)"; } > "$O/$n.txt" 2>&1; }
dcs() { # dcs TAG FILE-A FILE-B: the DC/DS lines of two etpu status runs
  echo "$1 $(grep -hE "^DC|^DS|: halted|: running" "$2" "$3" | tr '\n' ' ')" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$H/p168.vle.bin" --at 0x4007E000 --entry 0x4007E000 --stop 0x4007E3CA --seconds 5 --swt-off
  look "b$b K0 halted, CBI off"
  run b$b-cbi-a e200 etpu cbi on --dbe; run b$b-cbi-b e200 etpu cbi on --dbe --engine b
  grep -h "CBI" "$O/b$b-cbi-a.txt" "$O/b$b-cbi-b.txt" | head -2 | sed "s/^/b$b /" | tee -a "$O/score.txt"
  look "b$b K1 halted, CBI+DBE on"
  # control: Core0 running with JCOMP up (FZ8 K2)
  run b$b-go e200 go
  look "b$b K2 running, JCOMP up"
  PA=$LASTA; PB=$LASTB
  # the drop: a status with --tap-release lets JCOMP go at its end, Core0 still running
  { echo "\$ dory e200 status --tap-release"; "$D" e200 status $P --tap-release; echo "(rc $?)"; } > "$O/b$b-rel.txt" 2>&1
  sleep 3
  # first thing back with JCOMP up: DC/DS of both engines, then prm2
  run b$b-sa e200 etpu status; run b$b-sb e200 etpu status --engine b
  dcs "b$b K3 after the drop:" "$O/b$b-sa.txt" "$O/b$b-sb.txt"
  NA=$(rw 0xC3FC8308); NB=$(rw 0xC3FC8348)
  echo "b$b K3 across the drop (~3 s + reads) | A prm2 $PA->$NA ($(( (NA - PA) & 0xFFFFFF ))) B prm2 $PB->$NB ($(( (NB - PB) & 0xFFFFFF )))" | tee -a "$O/score.txt"
  look "b$b K4 JCOMP up again"
  run b$b-off-a e200 etpu cbi off --dbe; run b$b-off-b e200 etpu cbi off --dbe --engine b
  grep -h "CBI" "$O/b$b-off-a.txt" "$O/b$b-off-b.txt" | head -2 | sed "s/^/b$b K5 /" | tee -a "$O/score.txt"
  look "b$b K5 CBI+DBE off"
  echo >> "$O/score.txt"
done
"$D" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 1
"$D" e200 status $P | tee "$O/end-status.txt"
