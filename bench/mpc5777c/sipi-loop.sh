#!/bin/bash
# The pre-registered checks in sipi-loop.md, on bench-d9. Usage: sipi-loop.sh DORY OUTDIR
# Everything is Nexus reads and writes with Core0 halted at its reset entry (no program).
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
SIU=0xC3F90000
X=0x40010300
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  local t0=$(date +%s.%N)
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  local t1=$(date +%s.%N)
  echo "$n $name rc=$rc t0=$t0 t1=$t1" >> "$O/times.txt"
  echo "$n $name rc=$rc $(jq -c '.error.message // empty' "$f" 2>/dev/null)"
  LAST=$f
}
h() { printf "0x%08X" $(($1 + $2)); }
word() { jq -r '.result.words[0] // "none"' "$LAST" | tr 'A-F' 'a-f'; }
rd() { run "$1" e200 nexus read $(h $2 $3) 4; }
wr() { run "$1" e200 nexus write $(h $2 $3) $4 --no-readback; }
wrb() { run "$1" e200 nexus write $(h $2 $3) $4; }

# fingerprints after a reset (the stock image halts SIPI/LFAST in SIU_HLT2): the printed bases and a row either side
run fp-reset e200 reset --halt
rd fp-hlt2 $SIU 0x9BC
SB=""; LB=""
for c in 0xFFE6C000 0xFFE70000 0xFFE74000; do
  rd fp-sipi-$c-ctor0 $c 0x10; a=$(word)
  rd fp-sipi-$c-maxcr $c 0xA4; b=$(word)
  [ -z "$SB" ] && [ "$a" = "0x000000ff" ] && [ "$b" = "0xfffffffc" ] && SB=$c
done
for c in 0xFFFD4000 0xFFFD8000 0xFFFDC000; do
  rd fp-lfast-$c-slcr $c 0x18; a=$(word)
  rd fp-lfast-$c-pllcr $c 0x3C; b=$(word)
  [ -z "$LB" ] && [ "$a" = "0x12015f02" ] && [ "$b" = "0x0000005c" ] && LB=$c
done
echo "SIPI $SB LFAST $LB" | tee "$O/bases.txt"
if [ -z "$SB" ] || [ -z "$LB" ]; then echo "no base: stop"; run stock-reset e200 reset; exit 1; fi

for b in B1 B2 B3; do
  run $b-reset e200 reset --halt
  rd $b-hlt2 $SIU 0x9BC
  rd $b-lfclk $SIU 0x9C8
  wrb $b-lfclk-w $SIU 0x9C8 0x00000001            # XOSC / 2 = 20 MHz
  run $b-x0 e200 nexus write $X 0x11111111        # target word (ECC initialised)
  # LFAST master, low speed, data frames, Tx loopback without frame generation (LPON later)
  rd $b-lmcr0 $LB 0
  wr $b-lmcr1 $LB 0 0x80000011                     # MSEN, TXARBD, DATAEN
  wr $b-lmcr2 $LB 0 0x80008011                     # + DRFEN
  wr $b-lmcr3 $LB 0 0x8000E011                     # + RXEN, TXEN
  wrb $b-tmcr0 $LB 0xC 0x00020000                  # LPMOD 010, LPON 0
  wr $b-lmcr4 $LB 0 0x8000E001                     # TXARBD 0
  rd $b-lmcr $LB 0
  rd $b-gsr0 $LB 0x80
  # SIPI: enable, init, channels 0 and 3 on at 32 bits, target on, normal mode
  rd $b-smcr0 $SB 0x9C
  m=$(word); m=$((m & 0xFFFFFFF0))
  wr $b-smcr1 $SB 0x9C $(printf 0x%08X $((m | 0x2)))
  wr $b-smcr2 $SB 0x9C $(printf 0x%08X $((m | 0x6)))
  wrb $b-ccr0 $SB 0x00 0x000000A0
  wrb $b-ccr3 $SB 0x7C 0x000000A0
  wr $b-smcr3 $SB 0x9C $(printf 0x%08X $((m | 0xA)))
  rd $b-smcr $SB 0x9C
  rd $b-csr3-0 $SB 0x80
  rd $b-err0 $SB 0xB0
  # C1: ID request on channel 3 with the loopback off
  wrb $b-c1-ccr3 $SB 0x7C 0x000000A8
  wr $b-c1-car3 $SB 0x94 $X
  sleep 0.3
  rd $b-c1-csr3 $SB 0x80
  rd $b-c1-cdr3 $SB 0x98
  rd $b-c1-err $SB 0xB0
  rd $b-c1-ssr $SB 0xA0
  rd $b-c1-gsr $LB 0x80
  wr $b-c1-errclr $SB 0xB0 0xFFFFFFFF
  rd $b-c1-err2 $SB 0xB0
  rd $b-c1-csr3b $SB 0x80
  # loopback on
  wrb $b-tmcr1 $LB 0xC 0x01020000
  # T1: ID request on channel 3
  wrb $b-t1-ccr3a $SB 0x7C 0x000000A0
  wrb $b-t1-ccr3 $SB 0x7C 0x000000A8
  wr $b-t1-car3 $SB 0x94 $X
  sleep 0.3
  rd $b-t1-csr3 $SB 0x80
  rd $b-t1-cdr3 $SB 0x98
  rd $b-t1-err $SB 0xB0
  rd $b-t1-gsr $LB 0x80
  rd $b-t1-dfsr $LB 0x94
  wr $b-t1-w1 $SB 0x80 0x00000080                  # RAR
  rd $b-t1-csr3w $SB 0x80
  # T2: write request on channel 3
  wrb $b-t2-ccr3a $SB 0x7C 0x000000A0
  wrb $b-t2-ccr3 $SB 0x7C 0x000000A2
  wrb $b-t2-cdr3 $SB 0x98 0xC0DE0003
  wr $b-t2-car3 $SB 0x94 $X
  sleep 0.3
  rd $b-t2-csr3 $SB 0x80
  rd $b-t2-err $SB 0xB0
  run $b-t2-x e200 nexus read $X 4
  wr $b-t2-w1 $SB 0x80 0x00000008                  # ACKR
  rd $b-t2-csr3w $SB 0x80
  # T3: read request on channel 3 (the word T2 wrote)
  wrb $b-t3-ccr3a $SB 0x7C 0x000000A0
  wrb $b-t3-ccr3 $SB 0x7C 0x000000A4
  wrb $b-t3-cdr3 $SB 0x98 0x00000000
  wr $b-t3-car3 $SB 0x94 $X
  sleep 0.3
  rd $b-t3-csr3 $SB 0x80
  rd $b-t3-cdr3 $SB 0x98
  rd $b-t3-err $SB 0xB0
  wr $b-t3-w1 $SB 0x80 0x00000088                  # RAR and ACKR together
  rd $b-t3-csr3w $SB 0x80
  # control: channel 0, whose figure says w1c (ID request, then a write request)
  wrb $b-k-ccr0 $SB 0x00 0x000000A8
  wr $b-k-car0 $SB 0x18 $X
  sleep 0.3
  rd $b-k-csr0 $SB 0x04
  rd $b-k-cdr0 $SB 0x1C
  wr $b-k-w1 $SB 0x04 0x00000080
  rd $b-k-csr0w $SB 0x04
  wrb $b-k2-ccr0a $SB 0x00 0x000000A0
  wrb $b-k2-ccr0 $SB 0x00 0x000000A2
  wrb $b-k2-cdr0 $SB 0x1C 0xC0DE0000
  wr $b-k2-car0 $SB 0x18 $X
  sleep 0.3
  rd $b-k2-csr0 $SB 0x04
  run $b-k2-x e200 nexus read $X 4
  wr $b-k2-w1 $SB 0x04 0x00000008
  rd $b-k2-csr0w $SB 0x04
  rd $b-end-err $SB 0xB0
  wrb $b-tmcr-off $LB 0xC 0x00020000
done
# the stock image back
run stock-reset e200 reset
sleep 1
run stock-status e200 status
