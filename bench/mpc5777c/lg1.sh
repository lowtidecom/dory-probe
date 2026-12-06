#!/bin/bash
# lockstep-guard.md run 1. Usage: lg1.sh DORY OUTDIR
D=$1
O=$2
B=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  timeout 60 "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  echo "$n $name rc=$rc $(jq -c '[.error.kind // empty, .error.message // empty, .result.ncf42.enabled // empty, (.warnings // [] | length)]' "$f" 2>/dev/null)"
}
for k in 1 2 3; do
  run A$k-rh e200 reset --halt
  run A$k-run e200 run-ram $B/dual-loop.bin --at 0x40010000 --swt-off
  sleep 0.5
  run A$k-x1a e200 peek 0x40010208
  run A$k-op10a e200 poke 0xc3f80000 0xa
  run A$k-ncfa e200 peek 0xc3f80080 2
  run A$k-h1 e200 halt --cpu 1
  run A$k-op10b e200 poke 0xc3f80000 0xa
  run A$k-ncfb e200 peek 0xc3f80080 2
  run A$k-g1 e200 go --cpu 1
  run A$k-hb e200 halt --both
  run A$k-gb e200 go --both
  run A$k-h1b e200 halt --cpu 1
  run A$k-h1c e200 halt --cpu 1
  run A$k-g1c e200 go --cpu 1
  run A$k-x1b e200 peek 0x40010208

  run B$k-rh e200 reset --halt
  run B$k-run e200 run-ram $B/lg-p46.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e388 --seconds 5 --swt-off
  run B$k-blk e200 peek 0x4007e800 20
  run B$k-c1a e200 peek 0x4007fc00
  run B$k-h1 e200 halt --cpu 1
  run B$k-hb e200 halt --both
  run B$k-st e200 step --cpu 1
  run B$k-br e200 break 0x4007e000 --cpu 1
  run B$k-gdb e200 gdbserver --port 0
  run B$k-clr e200 clear --cpu 1
  run B$k-c1b e200 peek 0x4007fc00
  run B$k-op10a e200 poke 0xc3f80000 0xa
  run B$k-ncfa e200 peek 0xc3f80080 2
  run B$k-op3a e200 poke 0xc3f80000 0x3
  run B$k-stata e200 peek 0xc3f800c0
  run B$k-irqa e200 peek 0xc3f800e0
  run B$k-hf e200 halt --cpu 1 --force
  run B$k-op10b e200 poke 0xc3f80000 0xa
  run B$k-ncfb e200 peek 0xc3f80080 2
  run B$k-op3b e200 poke 0xc3f80000 0x3
  run B$k-statb e200 peek 0xc3f800c0
  run B$k-irqb e200 peek 0xc3f800e0
  run B$k-gf e200 go --cpu 1
  run B$k-rst e200 reset
done
sleep 1
run stock e200 status
