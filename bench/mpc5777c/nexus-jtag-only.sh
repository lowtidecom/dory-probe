#!/bin/bash
# The pre-registered checks in nexus-jtag-only.md, on bench-d9. Usage: nexus-jtag-only.sh DORY OUTDIR
# Every command's --json goes to OUTDIR/NN-name.json; times (host clock) to OUTDIR/times.txt.
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
BIN=$(dirname "$0")/nexus-loop.bin
VAR=0x40010100
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%02d-%s.json" "$O" $n "$name")
  local t0=$(date +%s.%N)
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  local t1=$(date +%s.%N)
  echo "$n $name rc=$rc t0=$t0 t1=$t1" >> "$O/times.txt"
  echo "$n $name rc=$rc $(jq -c '.json.error.message // empty' "$f" 2>/dev/null)"
}
var() { # VAR over Nexus, with the host time after it
  run "var-$1" e200 nexus read $VAR 4
}

run status e200 status
run reset-halt e200 reset --halt
run run-ram e200 run-ram "$BIN" --at 0x40010000 --swt-off
var free0
sleep 2
var free1
# C1
run c1-pcfifo-a e200 pcfifo
run c1-pcfifo-b e200 pcfifo
run c1-pcfifo-c e200 pcfifo
run c1-halt e200 halt
run c1-pcfifo-halted-a e200 pcfifo
run c1-pcfifo-halted-b e200 pcfifo
run c1-go e200 go
# C2, C3
var fifo0
run c2-profile-fifo e200 profile --samples 2000
var fifo1
var halt0
run c2-profile-halt e200 profile --halt --samples 200
var halt1
var free2
sleep 2
var free3
# C4-C7
run c4-dac-var-write e200 count --dac $VAR --write --word $VAR --seconds 1
run c4-ctl-dac-104-write e200 count --dac 0x40010104 --write --word $VAR --seconds 1
run c4-ctl-dac-104-read e200 count --dac 0x40010104 --read --word $VAR --seconds 1
run c5-insns e200 count --insns --word $VAR --seconds 1
run c6-iac-loop e200 count --iac 0x4001000C --word $VAR --seconds 1
run c6-ctl-iac-blr e200 count --iac 0x40010020 --word $VAR --seconds 1
run c6-ctl-iac-never e200 count --iac 0x40010024 --word $VAR --seconds 1
run c7-irqs-loop e200 count --irqs --word $VAR --seconds 1
# C8
var watch0
run c8-watch-var-write e200 nexus watch $VAR --write --seconds 2
run c8-ctl-watch-140-write e200 nexus watch 0x40010140 --write --seconds 2
run c8-ctl-watch-var-read e200 nexus watch $VAR --read --seconds 2
run c8-ctl-watch-104-read e200 nexus watch 0x40010104 --read --seconds 2
var watch1
run c8-status e200 status
# the stock image
run stock-reset e200 reset
sleep 1
run stock-pcfifo-a e200 pcfifo
run stock-pcfifo-b e200 pcfifo
run stock-profile-fifo e200 profile --samples 2000
run stock-profile-halt e200 profile --halt --samples 200
run stock-irqs e200 count --irqs --seconds 1
run stock-insns e200 count --insns --seconds 1
run stock-status e200 status
