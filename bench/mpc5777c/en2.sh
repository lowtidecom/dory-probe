#!/bin/bash
# endurance.md E7 (run 2): NCF 9 read and cleared after every command. Usage: en2.sh DORY OUTDIR [CYCLES]
D=$1
O=$2
N=${3:-300}
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
ncf() {
  "$D" e200 nexus write 0xC3F80000 0xA --no-readback $P --json > /dev/null 2>&1
  local w=$("$D" e200 nexus read 0xC3F80080 4 $P --json 2>/dev/null | jq -r '.result.words[0] // "err"')
  echo "$w"
  if [ "$w" != "0x00000000" ] && [ "$w" != "err" ]; then
    "$D" e200 nexus write 0xC3F80090 0xAB3498FE --no-readback $P --json > /dev/null 2>&1
    "$D" e200 nexus write 0xC3F80080 $w --no-readback $P --json > /dev/null 2>&1
  fi
}
"$D" e200 reset $P --json > "$O/reset.json" 2>&1
sleep 1
echo -e "start\t-\t$(ncf)" >> "$O/log.tsv"
for c in $(seq 1 $N); do
  "$D" e200 halt $P --json > /dev/null 2> "$O/last.err"; r1=$?
  echo -e "h$c\t$r1\t$(ncf)" >> "$O/log.tsv"
  "$D" e200 go $P --json > /dev/null 2> "$O/last.err"; r2=$?
  echo -e "g$c\t$r2\t$(ncf)" >> "$O/log.tsv"
done
# control: the same number of running-core commands that neither halt nor resume
for c in $(seq 1 $N); do
  "$D" e200 status $P --json > /dev/null 2>&1; r=$?
  echo -e "s$c\t$r\t$(ncf)" >> "$O/log.tsv"
done
"$D" e200 reset $P --json > /dev/null 2>&1
echo "events: $(awk -F'\t' '$3 != "0x00000000"' "$O/log.tsv" | tr '\n' ' ')"
