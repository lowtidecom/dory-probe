#!/bin/bash
# Run 3 of nexus-cache.md (cache-view-cb.bin, DCWM set), on bench-d9. Usage: nexus-cache.sh DORY OUTDIR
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
  local t0=$(date +%s.%N)
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  local t1=$(date +%s.%N)
  echo "$n $name rc=$rc t0=$t0 t1=$t1" >> "$O/times.txt"
  echo "$n $name rc=$rc"
}
for b in K1 K2 K3; do
  run $b-reset e200 reset --halt
  run $b-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off
  sleep 0.5
  run $b-c0 e200 peek 0x40010800 --view nexus
  run $b-fu0 e200 nexus read 0x40010840 0x48
  sleep 1
  run $b-c1 e200 peek 0x40010800 --view nexus
  run $b-fu1 e200 nexus read 0x40010840 0x48
  run $b-halt e200 halt
  run $b-regs e200 regs
  run $b-bypass e200 peek 0x40010800 --view bypass
  run $b-cached e200 peek 0x40010800 --view cached
  run $b-mmu e200 peek 0x50010800 --view mmu
  run $b-nexus e200 peek 0x40010800 --view nexus
  run $b-u e200 peek 0x40010880 --view bypass
  run $b-go e200 go
  sleep 0.5
  run $b-c2 e200 peek 0x40010800 --view nexus
  run $b-fu2 e200 nexus read 0x40010840 0x48
  sleep 0.5
  run $b-fu3 e200 nexus read 0x40010840 0x48
done
run stock-reset e200 reset
sleep 1
run stock-status e200 status
run stock-pcfifo e200 pcfifo
