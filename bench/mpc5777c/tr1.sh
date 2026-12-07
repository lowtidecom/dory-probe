#!/bin/bash
# TR1 (coordinator 2026-12-07, for m77-etpu's P244/G8410): is the MCU debug request that keeps a FREN eMIOS channel
# frozen after `e200 go` held by JCOMP (Q13), or by the halt itself until a reset?
# Set-up as P244 (dulse-bench results/mpc5777c-etpu-2026-12/probe/p244_host.py), on devb_dual_long instead of
# m77-etpu's image (an SRAM loop that never touches the eMIOS): EMIOS_0 (0xFFE6_4000) MCR 0x3400_0000 (FRZ, GTBE,
# GPREN); channel 20 MC up with FREN (C 0x8200_0610), channel 21 the same without (C 0x0200_0610), CNT 1, A 0xFFFFFF.
# A count is the two CNTs (+8) read twice 0.3 s apart; a channel moves if they differ.
# Pre-registered, every boot:
#   K  before any halt: both move
#   H  `e200 halt`: 20 frozen, 21 moves
#   G  `e200 go` (JCOMP kept up): 20 still frozen, 21 moves (P244's finding)
#   R  `e200 halt`, `e200 go --tap-release` (JCOMP let go), 1 s, then a count (which raises JCOMP again, no halt):
#      guess: 20 moves, so JCOMP held the request. If 20 stays frozen, the halt holds it until a reset, not JCOMP.
#   F  control: MCR FRZ cleared: 20 moves
#   end: channels and MCR back to 0, `e200 reset`; `safety`; NCF 9 cleared if set (G7399), `safety` again: Normal.
# Usage: tr1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
EM=0xFFE64000
CH20=0xFFE642A0
CH21=0xFFE642C0
mkdir -p "$O"
w() { "$D" e200 nexus write $1 $2 --no-readback $P >> "$O/b$b.log" 2>&1; }
cnt() {
  local a1 b1 a2 b2
  a1=$("$D" e200 nexus read 0xFFE642A8 4 $P 2>&1 | awk '/^0x/{print $2}')
  b1=$("$D" e200 nexus read 0xFFE642C8 4 $P 2>&1 | awk '/^0x/{print $2}')
  sleep 0.3
  a2=$("$D" e200 nexus read 0xFFE642A8 4 $P 2>&1 | awk '/^0x/{print $2}')
  b2=$("$D" e200 nexus read 0xFFE642C8 4 $P 2>&1 | awk '/^0x/{print $2}')
  local m20=frozen m21=frozen
  [ -n "$a1" ] && [ "$a1" != "$a2" ] && m20=moves
  [ -n "$b1" ] && [ "$b1" != "$b2" ] && m21=moves
  echo "b$b $1: ch20 $m20 ($a1 $a2), ch21 $m21 ($b1 $b2)" | tee -a "$O/tr1.txt"
}
ex() { echo "\$ dory $*" >> "$O/b$b.log"; "$D" "$@" $P >> "$O/b$b.log" 2>&1; echo "(rc $?)" >> "$O/b$b.log"; }
for b in 1 2 3; do
  ex e200 reset --halt
  ex e200 run-ram devb_dual_long.bin --at 0x40000000 --swt-off
  sleep 0.5
  w $EM 0x34000000
  for c in "$CH20 0x82000610" "$CH21 0x02000610"; do
    set -- $c
    w $(printf 0x%X $(($1 + 0xC))) 0x0
    w $(printf 0x%X $(($1 + 0x8))) 0x1
    w $1 0xFFFFFF
    w $(printf 0x%X $(($1 + 0xC))) $(printf 0x%08X $(($2 & ~0x02000000)))
    w $(printf 0x%X $(($1 + 0xC))) $2
  done
  cnt K
  ex e200 halt
  cnt H
  ex e200 go
  sleep 1
  cnt G
  ex e200 halt
  echo "\$ dory e200 go --tap-release" >> "$O/b$b.log"; "$D" e200 go --probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000 --tap-release >> "$O/b$b.log" 2>&1; echo "(rc $?)" >> "$O/b$b.log"
  sleep 1
  cnt R
  w $EM 0x14000000
  cnt F
  w $(printf 0x%X $((CH20 + 0xC))) 0x0
  w $(printf 0x%X $((CH21 + 0xC))) 0x0
  w $EM 0x0
  ex e200 reset
  sleep 1
  ex e200 safety
  grep -h "NCF  9\|NCF 9 " "$O/b$b.log" | tail -1 | tee -a "$O/tr1.txt"
  if tail -12 "$O/b$b.log" | grep -q "NCF  9 "; then ex e200 safety --clear-ncf 9; ex e200 safety; fi
  tail -12 "$O/b$b.log" | grep "^FCCU" | sed "s/^/b$b end: /" | tee -a "$O/tr1.txt"
done
ex e200 status
tail -2 "$O/b$b.log"
