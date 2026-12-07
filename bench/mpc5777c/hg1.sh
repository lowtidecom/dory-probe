#!/bin/bash
# hang-reset.md HG1: H's P217 hang (EIM channel 1, two bits, code in PRAMC_1), then the old Dory's reset (H's
# dory-819cd22, the control) and today's plain `e200 reset`. Usage: hg1.sh DORY OUTDIR
D=$1
O=$2
OLD=~/h-probe/dory-819cd22
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
mkdir -p "$O"
cp ~/h-probe/p217.vle.bin "$O/p217.vle.bin"
n=0
run() { # run NAME BIN ARGS..
  local name=$1 bin=$2; shift 2
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ $(basename $bin) $* $P"; timeout 120 "$bin" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
  echo "$name: $(grep -h '(rc' $f.txt) $(grep -h -i -m1 'warn\|error\|fail\|OSR' $f.txt | cut -c1-160)"
}
for b in 1 2 3; do
  run b$b-rh "$D" e200 reset --halt --khz 6000
  run b$b-hang "$D" e200 run-ram "$O/p217.vle.bin" --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e68e --seconds 15 --swt-off --khz 6000
  run b$b-status-auto "$D" e200 status
  run b$b-peek-auto "$D" e200 peek 0x40000000 1
  run b$b-old-reset "$OLD" e200 reset
  run b$b-reset "$D" e200 reset
  sleep 1
  run b$b-after "$D" e200 status
  run b$b-safety "$D" e200 safety
done
