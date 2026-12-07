#!/bin/bash
# The pre-registered checks in sipi-loop.md, on bench-d9. Usage: sipi-w1c.sh DORY OUTDIR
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

SB=0xFFE6C000
LB=0xFFFD8000
# a read request on channel CH (0 or 3) at ADDR, CDR preset first: rq NAME CH ADDR PRESET
rq() {
  local ccr=0x7C csr=0x80 car=0x94 cdr=0x98
  if [ $2 = 0 ]; then ccr=0x00; csr=0x04; car=0x18; cdr=0x1C; fi
  wrb $1-ccra $SB $ccr 0x000000A0
  wrb $1-ccr $SB $ccr 0x000000A4
  wrb $1-pre $SB $cdr $4
  wr $1-car $SB $car $3
  sleep 0.3
  rd $1-csr $SB $csr
  rd $1-cdr $SB $cdr
  rd $1-err $SB 0xB0
  wr $1-w1 $SB $csr 0x000000F8
}
# a write request on channel 3: wq NAME ADDR VALUE
wq() {
  wrb $1-ccra $SB 0x7C 0x000000A0
  wrb $1-ccr $SB 0x7C 0x000000A2
  wrb $1-cdr $SB 0x98 $3
  wr $1-car $SB 0x94 $2
  sleep 0.3
  rd $1-csr $SB 0x80
  rd $1-err $SB 0xB0
  wr $1-w1 $SB 0x80 0x000000F8
}
# an ID request on channel 3: iq NAME
iq() {
  wrb $1-ccra $SB 0x7C 0x000000A0
  wrb $1-ccr $SB 0x7C 0x000000A8
  wr $1-car $SB 0x94 $X
  sleep 0.3
  rd $1-csr $SB 0x80
  rd $1-cdr $SB 0x98
  wr $1-w1 $SB 0x80 0x000000F8
}
# Run 7 of sipi-loop.md: run 5's P order with one change an arm, then a second read (T4)
# a read on channel CH, both CDRs preset (own 0xDEADBEEF, other 0xFEEDFACE), both read after: rq2 NAME CH
rq2() {
  local ccr=0x7C csr=0x80 car=0x94 cdr=0x98 ocdr=0x1C
  if [ $2 = 0 ]; then ccr=0x00; csr=0x04; car=0x18; cdr=0x1C; ocdr=0x98; fi
  wrb $1-ccra $SB $ccr 0x000000A0
  wrb $1-ccr $SB $ccr 0x000000A4
  wrb $1-pre $SB $cdr 0xDEADBEEF
  wrb $1-opre $SB $ocdr 0xFEEDFACE
  wr $1-car $SB $car $X
  sleep 0.3
  rd $1-csr $SB $csr
  rd $1-cdr $SB $cdr
  rd $1-ocdr $SB $ocdr
  rd $1-err $SB 0xB0
  rd $1-csr0 $SB 0x04
  rd $1-csr3 $SB 0x80
  wr $1-w1 $SB $csr 0x000000F8
}
reinit() {  # SIPI INIT and back to normal mode, channels as set-up: reinit NAME
  rd $1-smcr0 $SB 0x9C
  local m=$(word); m=$((m & 0xFFFFFFF0))
  wr $1-smcr2 $SB 0x9C $(printf 0x%08X $((m | 0x6)))
  wrb $1-ccr0 $SB 0x00 0x000000A0
  wrb $1-ccr3 $SB 0x7C 0x000000A0
  wr $1-smcr3 $SB 0x9C $(printf 0x%08X $((m | 0xA)))
  rd $1-smcr $SB 0x9C
}
# a read on channel 3 with MID between the CDR3 preset and the CAR write: ro NAME MID (none, sleep, csr, nopre)
ro() {
  wrb $1-ccra $SB 0x7C 0x000000A0
  wrb $1-ccr $SB 0x7C 0x000000A4
  [ $2 != nopre ] && wrb $1-pre $SB 0x98 0xDEADBEEF
  [ $2 = sleep ] && sleep 0.3
  [ $2 = csr ] && rd $1-mid $SB 0x80
  wr $1-car $SB 0x94 $X
  sleep 0.3
  rd $1-csr $SB 0x80
  rd $1-cdr $SB 0x98
  rd $1-err $SB 0xB0
  wr $1-w1 $SB 0x80 0x000000F8
}
# iq with RAR cleared alone (0x80), as run 2's T1: iq80 NAME
iq80() {
  wrb $1-ccra $SB 0x7C 0x000000A0
  wrb $1-ccr $SB 0x7C 0x000000A8
  wr $1-car $SB 0x94 $X
  sleep 0.3
  rd $1-csr $SB 0x80
  rd $1-cdr $SB 0x98
  wr $1-w1 $SB 0x80 0x00000080
}
# Run 13 of sipi-loop.md: the CSR3 w1c value
for b in P1a P1b P1c; do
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
  # C1 (timed out) and the loopback on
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
  iq80 $b-id
  ro $b-r1 none
  ro $b-r2 none
  wrb $b-tmcr-off $LB 0xC 0x00020000
done
for b in P2a P2b P2c; do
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
  # C1 (timed out) and the loopback on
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
  iq $b-id
  ro $b-r1 none
  ro $b-r2 none
  wrb $b-tmcr-off $LB 0xC 0x00020000
done
for b in P3a P3b P3c; do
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
  # no C1, loopback on
  wrb $b-tmcr1 $LB 0xC 0x01020000
  iq80 $b-id
  ro $b-r1 none
  ro $b-r2 none
  wrb $b-tmcr-off $LB 0xC 0x00020000
done
for b in P4a P4b P4c; do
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
  # C1 (timed out) and the loopback on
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
  wr $b-w80 $SB 0x80 0x00000080                 # CSR3 RAR w1c, nothing pending
  rd $b-w80r $SB 0x80
  ro $b-r1 none
  ro $b-r2 none
  wrb $b-tmcr-off $LB 0xC 0x00020000
done
for b in P5a P5b P5c; do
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
  # no C1, loopback on
  wrb $b-tmcr1 $LB 0xC 0x01020000
  wr $b-w80 $SB 0x80 0x00000080                 # CSR3 RAR w1c, nothing pending
  rd $b-w80r $SB 0x80
  ro $b-r1 none
  ro $b-r2 none
  wrb $b-tmcr-off $LB 0xC 0x00020000
done
run stock-reset e200 reset
sleep 1
run stock-status e200 status
