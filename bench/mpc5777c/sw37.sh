#!/bin/bash
# N, thirty-seventh list (SW37, pre-registered 2026-12-08, G9167): where does the MPC5777C's Nexus put an 8- or
# 16-bit access in RWD? `e200 nexus sub` (Dory, this commit) does one RWCS SZ 0/1 access and shows RWD raw with the
# word around it. Scratch doubleword 0x40010800 in SRAM (nothing of the BAM or the stock image there), given its ECC
# by a 64-bit write first, core halted by `reset --halt`, Core1 never started. Two guesses:
#   H1 (the fake's): RWD holds the value right-justified, a halfword's two bytes swapped as a word's four are
#      (RWD bits 7:0 the lower address), so a byte read gives 0x11/0x22/0x33/0x44 and a halfword 0x2211/0x4433
#   H2: RWD holds the whole word's lanes as a 32-bit read gives them (0x44332211), the access only selecting bytes
# Predictions (H1):
#   B1 bytes at +0..+3 of 0x11223344: RWD 0x11, 0x22, 0x33, 0x44
#   B2 halfwords at +0, +2: RWD 0x2211, 0x4433
#   B3 `--write 0xAA` at +1: the word 0x11aa3344, the rest of the doubleword (0x55667788) unchanged
#   B4 `--size 16 --write 0xccbb` at +6: the word at +4 0x5566bbcc
#   B5 every command rc 0, no RWCS ERR (the SRAM's ECC read-modify-write on a sub-word write is fine once the
#      doubleword was written)
# If H2 shows instead, the fake and `etpu set`'s 8/16-bit path follow the board. Three rounds. Usage: sw37.sh DORY OUTDIR
# Run 2026-12-08 (nexus-runs/sw37-n37, dory 4d4c157): H1, B1-B5 all as predicted 3 of 3, every command rc 0, no ERR.
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  echo "$* | $(grep -h "bit:\|0x4001080\|ERR\|(rc" "$f" | tr '\n' ' ')" | tee -a "$O/score.txt"
}
for i in 1 2 3; do
  ex e200 reset --halt
  ex e200 nexus write 0x40010800 0x11223344 0x55667788 --double
  for a in 0x40010800 0x40010801 0x40010802 0x40010803; do ex e200 nexus sub $a; done
  for a in 0x40010800 0x40010802; do ex e200 nexus sub $a --size 16; done
  ex e200 nexus sub 0x40010801 --write 0xAA
  ex e200 nexus sub 0x40010806 --size 16 --write 0xccbb
  ex e200 nexus read 0x40010800 8 --double
  ex e200 reset
  echo >> "$O/score.txt"
done
