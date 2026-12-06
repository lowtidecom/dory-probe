#!/bin/bash
# The pre-registered checks in nexus-two-core.md, on bench-d9. Usage: nexus-two-core.sh DORY OUTDIR
# Every command's --json goes to OUTDIR/NNN-name.json; host times to OUTDIR/times.txt (t0 before, t1 after).
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
BIN=$(dirname "$0")/dual-loop.bin
FC=0xC3F80000
SWTA=0xFFF38000
SWTB=0xFFF34000
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  local t0=$(date +%s.%N)
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  local t1=$(date +%s.%N)
  echo "$n $name rc=$rc t0=$t0 t1=$t1" >> "$O/times.txt"
  echo "$n $name rc=$rc $(jq -c '.json.error.message // empty' "$f" 2>/dev/null)"
}
boot() { run "$1-reset" e200 reset --halt; run "$1-runram" e200 run-ram "$BIN" --at 0x40010000 --swt-off; sleep 0.5; }
x() { run "$1-x" e200 nexus read 0x40010200 16; }
ncf() { run "$1-op10" e200 nexus write $FC 0xA --no-readback; run "$1-ncf" e200 nexus read 0xC3F80080 8; }
h() { printf "0x%X" $(($1 + $2)); }
swt_on() {
  for s in $SWTA $SWTB; do
    run "$1-unlock1" e200 nexus write $(h $s 0x10) 0xC520 --no-readback
    run "$1-unlock2" e200 nexus write $(h $s 0x10) 0xD928 --no-readback
    run "$1-to" e200 nexus write $(h $s 8) 0xFFFFFFFF
    run "$1-on-$s" e200 nexus write $s 0xFF00004B
  done
}
swt_off() {
  for s in $SWTA $SWTB; do run "$1-off-$s" e200 nexus write $s 0xFF00004A; done
  for s in $SWTA $SWTB; do run "$1-co-$s" e200 nexus read $(h $s 0x14) 4; done
}
phase() { # phase NAME ACTION...: SWTs on, the action, 3 s, SWTs off and read
  local name=$1; shift
  swt_on "$name"
  if [ $# -gt 0 ]; then run "$name-act" "$@"; fi
  sleep 3
  swt_off "$name"
}

# T1, T2, T3 order A: three boots
for b in A1 A2 A3; do
  boot $b
  x $b-a; x $b-b
  ncf $b-pre
  run $b-statusboth e200 status --both
  ncf $b-att
  run $b-h1 e200 halt --both --tb
  x $b-c; x $b-d
  ncf $b-mid
  sleep 1
  run $b-h1b e200 status --both --tb
  run $b-go1 e200 go --both
  x $b-e; x $b-f
  ncf $b-post
  sleep 1
  run $b-h2 e200 halt --both --tb
  run $b-go2 e200 go --both
  sleep 1
  run $b-seqhalt0 e200 halt
  run $b-seqhalt1 e200 halt --cpu 1
  run $b-h3 e200 status --both --tb
  run $b-go3 e200 go --both
  sleep 1
  run $b-h4 e200 halt --both --tb
  run $b-seqgo0 e200 go
  run $b-seqgo1 e200 go --cpu 1
  sleep 1
  run $b-h5 e200 halt --both --tb
  run $b-go5 e200 go --both
done
# T3 order B: Core0, then Core1
for b in B1 B2 B3; do
  boot $b
  x $b-a; x $b-b
  ncf $b-pre
  run $b-halt0 e200 halt
  ncf $b-mid0
  run $b-halt1 e200 halt --cpu 1
  ncf $b-mid
  run $b-go e200 go --both
  x $b-e; x $b-f
  ncf $b-post
done
# T3 order C: Core1 alone (session H's P44)
for b in C1 C2 C3; do
  boot $b
  x $b-a; x $b-b
  ncf $b-pre
  run $b-halt1 e200 halt --cpu 1
  ncf $b-mid
  run $b-go1 e200 go --cpu 1
  x $b-e; x $b-f
  ncf $b-post
done
# T5: Core1's tools
b=E1
boot $b
x $b-free0; sleep 1; x $b-free1
run $b-pcfifo0 e200 pcfifo
run $b-pcfifo1 e200 pcfifo --cpu 1
x $b-p0
run $b-profile1 e200 profile --cpu 1 --samples 1000
x $b-p1
run $b-count-dac1 e200 count --cpu 1 --dac 0x40010208 --write --word 0x40010208 --seconds 1
run $b-count-dac1-x0 e200 count --cpu 1 --dac 0x40010200 --write --word 0x40010200 --seconds 1
run $b-count-insns1 e200 count --cpu 1 --insns --word 0x40010208 --seconds 1
# T4: the SWTs, two boot kinds
for b in S1a S1b S1c; do
  boot $b
  run $b-haltboth e200 halt --both
  phase $b-nothing
  phase $b-stepboth e200 step --both
  phase $b-nothing2
  phase $b-step0 e200 step
  phase $b-after-step0
  run $b-goboth e200 go --both
  run $b-haltboth2 e200 halt --both
  phase $b-after-gohalt
  run $b-goboth2 e200 go --both
  phase $b-running
done
for b in S2a S2b S2c; do
  boot $b
  run $b-haltboth e200 halt --both
  phase $b-nothing
  phase $b-stuff0 e200 peek 0x40010200
  phase $b-after-stuff0
  phase $b-step1 e200 step --cpu 1
  run $b-goboth e200 go --both
  phase $b-running
done
# the stock image back
run stock-reset e200 reset
sleep 1
run stock-status e200 status
run stock-pcfifo e200 pcfifo
