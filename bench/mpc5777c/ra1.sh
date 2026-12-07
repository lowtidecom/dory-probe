#!/bin/bash
# read-audit.md RA1: the stock image's loads from the safety blocks once it's in its loop. Per boot: sites
# (capture --read, 20 s a block) and rates (count --dac --end --read, 60 s a block), a control on the loop's own
# object; then with LONG=1 the hour, 15 min a block, on the last boot. Usage: ra1.sh DORY OUTDIR [LONG]
D=$1
O=$2
LONG=${3:-1}
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
BLOCKS="FCCU:0xC3F80000:0xC3F84000 ERM:0xFFF60000:0xFFF64000 SWT:0xFFF34000:0xFFF3C000 CMU:0xC3E6C200:0xC3E6C440"
for b in 1 2 3; do
  q e200 reset > "$O/b$b-reset.txt" 2>&1
  sleep 5
  echo "b$b PIT_MCR $(q e200 nexus read 0xC3FF0000 4 --json | jq -r '.result.words[0]') STM_CR $(q e200 nexus read 0xFFF3C000 4 --json | jq -r '.result.words[0]')" >> "$O/ra1.txt"
  # control: f_0081a87c loads the object's type word at 0x0081_D528 every pass of the command loop
  echo "b$b ctl-word $(q e200 count --dac 0x0081D528 --read --seconds 30 --json 2>> "$O/b$b.err" | jq -c '.result | {count, seconds}')" >> "$O/ra1.txt"
  echo "b$b ctl-range $(q e200 count --dac 0x0081D520 --end 0x0081D530 --read --seconds 30 --json 2>> "$O/b$b.err" | jq -c '.result | {count, seconds}')" >> "$O/ra1.txt"
  for blk in $BLOCKS; do
    IFS=: read n lo hi <<< "$blk"
    q e200 capture $lo --end $hi --read --count 20 --seconds 20 --quiet --json > "$O/b$b-$n-capture.json" 2>> "$O/b$b.err"
    echo "b$b $n capture $(jq -c '[.result.hits[]? | {pc, lr}] | group_by(.pc) | map({pc: .[0].pc, n: length})' "$O/b$b-$n-capture.json")" >> "$O/ra1.txt"
    echo "b$b $n count60 $(q e200 count --dac $lo --end $hi --read --seconds 60 --every 10 --json 2>> "$O/b$b.err" | jq -c '.result | {count, seconds}')" >> "$O/ra1.txt"
  done
  q e200 status >> "$O/ra1.txt" 2>&1
  tail -12 "$O/ra1.txt"
done
if [ "$LONG" = 1 ]; then
  for blk in $BLOCKS; do
    IFS=: read n lo hi <<< "$blk"
    q e200 count --dac $lo --end $hi --read --seconds 900 --every 60 --json > "$O/long-$n.json" 2>> "$O/long.err"
    echo "long $n $(jq -c '.result | {count, seconds}' "$O/long-$n.json")" | tee -a "$O/ra1.txt"
  done
  echo "long ctl-word $(q e200 count --dac 0x0081D528 --read --seconds 30 --json 2>> "$O/long.err" | jq -c '.result | {count, seconds}')" | tee -a "$O/ra1.txt"
fi
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
