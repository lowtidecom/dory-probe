#!/bin/bash
# gdb-flash.md FS1: a Dulse-built image (devb_crc) into the spare Large block 0x0084_0000 with `dory flash`, verify,
# read back, erase, the stock image left alone and running. Usage: fs1.sh DORY OUTDIR STOCK.bin IMAGE.bin
D=$1
O=$2
S=$3
I=$4
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
A=0x00840000
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 180 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
  echo "$name: $(grep -v '^\$ dory' "$f.txt" | tr '\n' ' ' | cut -c1-300)" >> "$O/score.txt"
}
blank() {
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.bin" "$O" $n "$1")
  timeout 120 "$D" e200 read $A 262144 --out "$f" $P > "$f.txt" 2>&1
  local rc=$?
  echo "$1: rc $rc, bytes not 0xFF: $(od -An -v -tx1 "$f" | tr ' ' '
' | grep -v '^$' | grep -vc '^ff$')" >> "$O/score.txt"
  rm -f "$f"
}
size=$(stat -c %s "$I")
echo "image $(sha256sum "$I" | cut -c1-16) $size bytes; stock $(sha256sum "$S" | cut -c1-16)" | tee "$O/score.txt"
for b in 1 2 3; do
  echo "== b$b" >> "$O/score.txt"
  run b$b-reset e200 reset
  sleep 2
  run b$b-status0 e200 status
  run b$b-sram0 e200 nexus read 0x40000000 16
  run b$b-stock0 flash verify "$S" 0x00800000
  blank b$b-blank0
  run b$b-plan flash plan "$I" $A
  run b$b-flash flash "$I" $A --reset-after
  run b$b-verify flash verify "$I" $A
  n=$((n + 1)); f=$(printf "%s/%03d-b%s-readback.bin" "$O" $n $b)
  timeout 120 "$D" e200 read $A $size --out "$f" $P > "$f.txt" 2>&1
  echo "b$b-readback: rc $? $(cmp -s "$f" "$I" && echo SAME || echo DIFFERENT) $(sha256sum "$f" | cut -c1-16)" >> "$O/score.txt"
  run b$b-after e200 nexus read $(printf 0x%08x $((A + size))) 16
  run b$b-status1 e200 status
  run b$b-sram1 e200 nexus read 0x40000000 16
  run b$b-erase flash erase $A --reset-after
  blank b$b-blank1
  run b$b-stock1 flash verify "$S" 0x00800000
  sleep 2
  run b$b-status2 e200 status
  run b$b-safety e200 safety
done
cat "$O/score.txt"
grep -h "(rc" "$O"/*.txt | sort | uniq -c
