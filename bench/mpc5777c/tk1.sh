#!/bin/bash
# errata-debug.md TK1 (ERR007545): IDCODE and a Nexus flash read at 6, 18.75 and 37.5 MHz, 50 each.
# Usage: tk1.sh DORY OUTDIR
D=$1
O=$2
mkdir -p "$O"
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
for b in 1 2 3; do
  "$D" e200 reset $P --khz 6000 > "$O/b$b-reset.txt" 2>&1
  sleep 1
  ref=$("$D" e200 nexus read 0x00800000 8 $P --khz 6000 --json 2>> "$O/b$b.err" | jq -c '.result.words')
  for k in 6000 20000 40000; do
    okid=0; okrd=0
    for i in $(seq 1 50); do
      id=$("$D" e200 status $P --khz $k 2>> "$O/b$b-$k.err" | grep -o 'IDCODE 0x[0-9a-f]*')
      [ "$id" = "IDCODE 0x1837701d" ] && okid=$((okid+1)) || echo "$i id '$id'" >> "$O/b$b-$k.bad"
      w=$("$D" e200 nexus read 0x00800000 8 $P --khz $k --json 2>> "$O/b$b-$k.err" | jq -c '.result.words')
      [ "$w" = "$ref" ] && okrd=$((okrd+1)) || echo "$i read '$w'" >> "$O/b$b-$k.bad"
    done
    echo "b$b $k kHz: IDCODE $okid/50, read $okrd/50 (ref $ref)" | tee -a "$O/tk1.txt"
  done
done
"$D" e200 reset $P --khz 6000 > "$O/end-reset.txt" 2>&1
sleep 1
"$D" e200 status $P --khz 6000 | tee "$O/end-status.txt"
