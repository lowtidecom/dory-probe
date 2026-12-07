#!/bin/bash
# N, item 3 diagnosis after fccu-inject.sh's first run (the alarm read Fault, then CFG_TO_STAT): two alarm runs in
# JSON with CTRL after each op, the freeze registers and XTMR; reset at the end. Run b: the CONFIG batch follows the
# RM's steps with their reads (OPS after OP1 and OP2, STAT by OP3 inside and after CONFIG) and its time.
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  cat "$f"; echo
}
ex e200 reset --halt
ex e200 safety inject 0 --reaction alarm --json
ex e200 safety inject 0 --reaction alarm --json
ex e200 safety inject 0 --json
ex e200 safety
ex e200 reset --halt
ex e200 safety
ex e200 safety inject 0 --reaction alarm --json
ex e200 reset
sleep 1
ex e200 status
ex e200 safety
