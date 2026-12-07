#!/bin/bash
# CORE1W (N, list 28 item 2): watch a running Core1 with no Core1 halt ever. devb_dual_long (Core1 counts STEPS1 at
# 0x40040008) loaded by `run-ram` (a Core0 halt only), NCF 42 cleared, then reads through Core1's own OnCE/Nexus
# (`--cpu 1`: ACCESS_AUX_ONCE_1; attach_core never halts, nexus reads never do) and `status --both` (OSRs over
# ACCESS_AUX_PAR). The witness that Core1 never halted: NCF 42 (Core1 into debug in lockstep latches it, G7398).
# Pre-registered: every command rc 0; Core1's OSR 0x201 (no DEBUG) every time; STEPS1 read through Core1's Nexus
# moves between reads 0.2 s apart (Core1 running) in every round, and Core0's view of the same word agrees in
# direction; the auto-clock read (no --khz: the z7 check is Nexus reads, no halt) the same; NCF 42 still clear at the
# end; stock back after.
# Usage: core1w.sh DORY OUTDIR
D=$1; O=$2
B="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
P="$B --khz 6000"
H=$(dirname "$0")
mkdir -p "$O"
ex() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" 2>&1; echo "(rc $?)"; } | tee "$O/$n.txt"; }
ex 00-rh e200 reset --halt $P
ex 01-load e200 run-ram "$H/devb_dual_long.bin" --at 0x40000000 --swt-off $P
sleep 0.5
ex 02-clear e200 safety --clear-ncf 42 $P
ex 03-safety e200 safety $P
for r in 1 2 3; do
  ex 1$r-a-st1 e200 status --cpu 1 $P
  ex 1$r-b-rd1 e200 nexus read 0x40040000 16 --cpu 1 $P
  sleep 0.2
  ex 1$r-c-rd1 e200 nexus read 0x40040000 16 --cpu 1 $P
  ex 1$r-d-rd0 e200 nexus read 0x40040000 16 $P
  ex 1$r-e-both e200 status --both $P
  ex 1$r-f-rwa1 e200 nexus reg 9 --cpu 1 $P
done
ex 20-auto-rd1 e200 nexus read 0x40040000 16 --cpu 1 $B
sleep 0.2
ex 21-auto-rd1 e200 nexus read 0x40040000 16 --cpu 1 $B
ex 22-auto-st1 e200 status --cpu 1 $B
ex 30-safety e200 safety $P
ex 31-reset e200 reset $P
sleep 1
ex 32-status e200 status $P
