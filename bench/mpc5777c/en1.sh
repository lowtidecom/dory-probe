#!/bin/bash
# endurance.md run 1, one kind. Usage: en1.sh DORY OUTDIR KIND (c0 | c1 | both | gdb) [CYCLES] [BATCH]
D=$1
O=$2/$3
K=$3
N=${4:-1000}
BS=${5:-100}
B=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
# one command: rc and seconds in cycles.tsv; its output kept only when it failed
one() {
  local tag=$1; shift
  local t0=$(date +%s.%N)
  timeout 60 "$D" "$@" $P --json > "$O/last.json" 2> "$O/last.err"
  local rc=$?
  echo -e "$tag\t$rc\t$t0\t$(date +%s.%N)" >> "$O/cycles.tsv"
  if [ $rc != 0 ]; then cp "$O/last.json" "$O/fail-$tag.json"; cp "$O/last.err" "$O/fail-$tag.err"; fi
}
# the batch log: both cores' state, the FCCU's latched faults and state, the ERM, the image's counters
log() {
  local d="$O/batch-$1"
  mkdir -p "$d"
  "$D" e200 status --both $P --json > "$d/status.json" 2>&1
  "$D" e200 nexus write 0xC3F80000 0xA --no-readback $P --json > "$d/op10.json" 2>&1
  "$D" e200 nexus read 0xC3F80080 16 $P --json > "$d/ncf.json" 2>&1
  "$D" e200 nexus write 0xC3F80000 0x3 --no-readback $P --json > "$d/op3.json" 2>&1
  "$D" e200 nexus read 0xC3F800C0 4 $P --json > "$d/stat.json" 2>&1
  "$D" e200 nexus read 0xC3F800E0 4 $P --json > "$d/irqstat.json" 2>&1
  "$D" e200 nexus read 0xFFF60010 4 $P --json > "$d/erm-sr0.json" 2>&1
  "$D" e200 nexus read 0xFFF60014 4 $P --json > "$d/erm-sr1.json" 2>&1
  "$D" e200 nexus read 0x40010200 16 $P --json > "$d/x.json" 2>&1
  sleep 0.3
  "$D" e200 nexus read 0x40010200 16 $P --json > "$d/x2.json" 2>&1
  echo "batch $1 $(date +%s) $(jq -c '.result.words // .result' "$d/ncf.json" 2>/dev/null | head -c 120) erm $(jq -c '.result.words // .result' "$d/erm-sr0.json" 2>/dev/null | head -c 40)"
}
"$D" e200 reset --halt $P --json > "$O/reset.json" 2>&1
if [ "$K" = c0 ]; then
  # the stock image
  "$D" e200 reset $P --json > "$O/reset2.json" 2>&1
  sleep 1
else
  "$D" e200 run-ram $B/dual-loop.bin --at 0x40010000 --swt-off $P --json > "$O/runram.json" 2>&1
  sleep 0.5
fi
log 0000
for c in $(seq 1 $N); do
  case $K in
    c0) one h$c e200 halt; one g$c e200 go ;;
    c1) one h$c e200 halt --cpu 1; one g$c e200 go --cpu 1 ;;
    both) one h$c e200 halt --both; one g$c e200 go --both ;;
    gdb)
      t0=$(date +%s.%N)
      "$D" e200 gdbserver --port 3341 $P --json > "$O/last.json" 2> "$O/last.err" &
      pid=$!
      for i in $(seq 1 200); do grep -q "gdbserver on" "$O/last.err" && break; sleep 0.05; done
      timeout 60 gdb-multiarch -batch -nx -ex 'set pagination off' -ex 'set endian big' -ex 'target remote :3341' -ex 'info threads' -ex detach > "$O/last.gdb" 2>&1
      grc=$?
      wait $pid
      src=$?
      echo -e "a$c\t$src\t$t0\t$(date +%s.%N)\t$grc\t$(grep -c '^\*\? *[12] *Thread' "$O/last.gdb")" >> "$O/cycles.tsv"
      if [ $src != 0 ] || [ $grc != 0 ]; then cp "$O/last.json" "$O/fail-a$c.json"; cp "$O/last.err" "$O/fail-a$c.err"; cp "$O/last.gdb" "$O/fail-a$c.gdb"; fi
      ;;
  esac
  [ $((c % BS)) = 0 ] && log $(printf %04d $c)
done
"$D" e200 reset $P --json > "$O/reset-end.json" 2>&1
sleep 1
"$D" e200 status $P --json > "$O/stock.json" 2>&1
echo "fails: $(awk -F'\t' '$2 != 0 || ($5 != "" && $5 != 0)' "$O/cycles.tsv" | wc -l) of $(wc -l < "$O/cycles.tsv")"
