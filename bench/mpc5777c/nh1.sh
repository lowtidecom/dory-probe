#!/bin/bash
# errata-debug.md NH1: a halted module (SIU_HLT1/2) read over Nexus and by a core load. Core0 halted at the reset
# vector the whole time. Usage: nh1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 60 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
}
nr() { # nr ADDR: the word over Nexus, or ERR:<message>
  local j
  j=$("$D" e200 nexus read $1 4 --json $P 2>/dev/null)
  if [ "$(echo "$j" | jq -r '.ok')" = "true" ]; then echo "$j" | jq -r '.result.words[0]'
  else echo "ERR:$(echo "$j" | jq -r '.error.message' | tr ' ' '_')"; fi
}
nw() { "$D" e200 nexus write $1 $2 --no-readback $P > /dev/null 2>&1; echo $?; }
cr() { # cr ADDR: the word by a core load (halted core), or ERR:<message>
  local j
  j=$("$D" e200 peek $1 --json $P 2>/dev/null)
  if [ "$(echo "$j" | jq -r '.ok')" = "true" ]; then echo "$j" | jq -r '.result.words[0] // .result.values[0] // .result'
  else echo "ERR:$(echo "$j" | jq -r '.error.message' | tr ' ' '_')"; fi
}
SIU=0xC3F90000
# name HLT-offset bit module-address
E="PIT 0x9A4 18 0xC3FF0000
DSPIA 0x9A4 8 0xFFF90000
EMIOS0 0x9A4 21 0xFFE64000
ESCIA 0x9A4 0 0xFFFB0000
CRC 0x9BC 14 0xFFE68000"
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  echo "$E" | while read name off bit addr; do
    hlt=$(printf "0x%08X" $((SIU + off))); ack=$(printf "0x%08X" $((SIU + off + 4))); m=$((1 << bit))
    pre_n=$(nr $addr); pre_c=$(cr $addr)
    h0=$(nr $hlt)
    w1=$(nw $hlt $(printf "0x%08X" $(( h0 | m ))))
    a=""; for i in 1 2 3 4 5; do a=$(nr $ack); [ $(( a & m )) -ne 0 ] && break; done
    hn=$(nr $addr); hc=$(cr $addr); hn2=$(nr $addr)
    w2=$(nw $hlt $h0)
    a2=""; for i in 1 2 3 4 5; do a2=$(nr $ack); [ $(( a2 & m )) -eq 0 ] && break; done
    af_n=$(nr $addr); af_c=$(cr $addr)
    echo "b$b $name HLT $h0 set-rc $w1 ack $a | pre N $pre_n C $pre_c | halted N $hn C $hc N-again $hn2 | unhalt-rc $w2 ack $a2 | after N $af_n C $af_c" | tee -a "$O/score.txt"
  done
  run b$b-status e200 status
  run b$b-step e200 step
  echo >> "$O/score.txt"
done
run end-reset e200 reset
sleep 2
run end-status e200 status
grep -h "(rc" "$O"/*.txt | sort | uniq -c
