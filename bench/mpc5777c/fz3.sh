#!/bin/bash
# freeze.md FZ3: SWT_A and STM with FRZ 1 and 0, both cores running (dual-loop), no halt, on T6's dory build and
# today's. Usage: fz3.sh OLD-DORY NEW-DORY OUTDIR
OLD=$1; NEW=$2; O=$3; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
SW=0xFFF38000; ST=0xFFF3C000
mkdir -p "$O"
w() { "$D" e200 nexus write $1 $2 $P > /dev/null 2>> "$O/err.txt"; }
r() { "$D" e200 nexus read $1 4 --json $P 2>> "$O/err.txt" | jq -r '.result.words[0]'; }
one() { # one TAG FRZ
  local tag=$1 frz=$2
  "$D" e200 reset --halt $P > "$O/$tag-rh.txt" 2>&1
  "$D" e200 run-ram "$H/dual-loop.bin" --at 0x40010000 --swt-off $P > "$O/$tag-load.txt" 2>&1
  sleep 0.5
  w $SW 0xFF00004A; w $(printf 0x%X $((SW + 8))) 0xFFFFFFFF
  if [ $frz = 1 ]; then w $SW 0xFF00004B; else w $SW 0xFF000049; fi
  sleep 1
  w $SW 0xFF00004A
  local co=$(r $(printf 0x%X $((SW + 0x14))))
  w $ST 0; w $(printf 0x%X $((ST + 4))) 0
  if [ $frz = 1 ]; then w $ST 3; else w $ST 1; fi
  local a=$(r $(printf 0x%X $((ST + 4)))); sleep 0.5; local b=$(r $(printf 0x%X $((ST + 4))))
  w $ST 0
  local st=$("$D" e200 status --both $P 2>&1 | tr '\n' ' ')
  echo "$tag FRZ $frz SWT_A ticks $((0xFFFFFFFF - co)) STM $a -> $b | $st" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  for v in old new; do
    if [ $v = old ]; then D=$OLD; else D=$NEW; fi
    one b$b-$v-frz1 1
    one b$b-$v-frz0 0
  done
done
D=$NEW
"$D" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 1
"$D" e200 status $P | tee "$O/end-status.txt"
