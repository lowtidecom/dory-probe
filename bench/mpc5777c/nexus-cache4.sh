#!/bin/bash
# Run 4 of nexus-cache.md: which step stops cache-view-cb after go. Usage: nexus-cache4.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
BIN=$(dirname "$0")/cache-view-cb.bin
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  echo "$n $name rc=$?"
}
boot() { run $1-reset e200 reset --halt; run $1-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off; sleep 0.5; }
step() { # step NAME CMD...: halt, the command, go, U twice, then where it is
  local s=$1; shift
  run $s-halt e200 halt
  if [ $# -gt 0 ]; then run $s-do "$@"; fi
  run $s-go e200 go
  run $s-u0 e200 peek 0x40010880 --view nexus
  sleep 0.3
  run $s-u1 e200 peek 0x40010880 --view nexus
  run $s-halt2 e200 halt
  run $s-faults e200 faults
  run $s-regs e200 regs
  run $s-pcfifo e200 pcfifo
  run $s-go2 e200 go
}
for b in K1 K2 K3; do
  boot $b-a
  step $b-none
  step $b-none2
  boot $b-b
  step $b-bypassC e200 peek 0x40010800 --view bypass
  boot $b-c
  step $b-cachedC e200 peek 0x40010800 --view cached
  boot $b-d
  step $b-mmuC e200 peek 0x50010800 --view mmu
  boot $b-e
  step $b-bypassU e200 peek 0x40010880 --view bypass
  boot $b-f
  step $b-regs e200 regs
done
run stock-reset e200 reset
sleep 1
run stock-pcfifo e200 pcfifo
