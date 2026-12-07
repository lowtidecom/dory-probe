#!/bin/bash
# errata-debug.md PK4 (G8061): after a faulted debugger load, is an SRAM store hit too, what do XBIC's registers say,
# and does running the program clear it? Usage: pk4.sh DORY_NEW DORY_FAULT OUTDIR
N=$1
F=$2
O=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
xb() { "$N" e200 nexus read 0xFFF08000 32 --json $P 2>> "$O/b$b.err" | jq -c '.result.words'; }
st() { # $1 tag: an SRAM pair and a PIT word, each with its exit code
  "$N" e200 poke 0x4007F000 0x$2 0x$2 $P > "$O/b$b-$1-sram.txt" 2>&1; a=$?
  "$N" e200 poke 0xC3FF00F0 0x$2 $P > "$O/b$b-$1-pit.txt" 2>&1; c=$?
  echo "b$b $1 sram rc=$a pit rc=$c mcsr=$("$N" e200 spr mcsr --json $P 2>> "$O/b$b.err" | jq -r .result.value) xbic=$(xb)" >> "$O/pk4.txt"
}
for b in 1 2 3; do
  "$N" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 1
  "$N" e200 halt $P > /dev/null 2>> "$O/b$b.err"
  st clean 11111111
  "$F" e200 poke 0xC3FF0000 0x1 $P > "$O/b$b-fault.txt" 2>&1
  echo "b$b fault rc=$?" >> "$O/pk4.txt"
  st after 22222222
  "$N" e200 go $P > /dev/null 2>> "$O/b$b.err"
  sleep 2
  "$N" e200 halt $P > /dev/null 2>> "$O/b$b.err"
  st ran 33333333
  "$N" e200 nexus write 0xC3FF00F0 0x0 --no-readback $P >> "$O/b$b.err" 2>&1
done
"$N" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 2
"$N" e200 status $P > "$O/end-status.txt" 2>&1
cat "$O/pk4.txt" "$O/end-status.txt"
