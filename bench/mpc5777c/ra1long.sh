#!/bin/bash
# read-audit.md RA1, the hour: one block counted for 15 min on its own boot (a lock per block, so other sessions'
# probes can go between). Usage: ra1long.sh DORY OUTDIR NAME LO HI
D=$1
O=$2
n=$3; lo=$4; hi=$5
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
q e200 reset > "$O/long-$n-reset.txt" 2>&1
sleep 5
echo "long $n ctl-word $(q e200 count --dac 0x0081D528 --read --seconds 30 --json 2>> "$O/long.err" | jq -c '.result | {count, seconds}')" | tee -a "$O/ra1.txt"
q e200 count --dac $lo --end $hi --read --seconds 900 --every 60 --json > "$O/long-$n.json" 2>> "$O/long.err"
echo "long $n $(jq -c '.result | {count, seconds}' "$O/long-$n.json")" | tee -a "$O/ra1.txt"
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
