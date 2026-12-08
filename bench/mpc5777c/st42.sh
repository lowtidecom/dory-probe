#!/bin/bash
# ST42 (N list 42, G9211 + G9212): `safety --unhalt-stcu` once on stock (coordinator, under G6: H's P251 sequence,
# no STCU2 register written), after a pin reset, for H's PB2 prerequisite (JCOMP held through a reset, no self-test).
# Pre-registered 2026-12-08:
# - the `e200 status` after `e200 reset` prints no "(JCOMP is up from here on" notice: the pin stayed driven through the
#   reset command (the notice comes only from a command that raises it from an input, G8376)
# - safety after the pin reset: SIU_RSR ERS (external pin), not STCURS/PORS; with --unhalt-stcu "SIU_HLT2 0x8000e333:
#   the STCU bit lifted", HLTACK2 cleared and back, HLT2 0x8000e333 after; STCU2 read without bus errors, ERR_STAT
#   0x00000000 (P245 read 0 after a pin reset), LBE and the MBIST end words 0: no self-test ran after the pin reset
# - a fresh attach (`periph SIU.HLT2,SIU.HLTACK2`): HLT2 0x8000e333 and HLTACK2 with STCU (bit 13) set again
# - every command rc 0; the board is left running stock (the last `e200 reset`)
D=~/dory-5777w/host/target/release/dory
HW=~/dulse-hw-n33b
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/st42-n42; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 status
ex e200 reset
ex e200 status
ex e200 safety --unhalt-stcu
ex e200 periph SIU.HLT2,SIU.HLTACK2 --model $HW
ex e200 safety --unhalt-stcu --json
ex e200 periph SIU.HLT2,SIU.HLTACK2 --model $HW
ex e200 reset
ex e200 status
for f in $O/*.txt; do echo "== $f"; cut -c1-260 $f | grep -v "^FLEXCAN\|^ETPU_\|^PCU\|^XBIC\|^SSCM\|^CMU\|^ERM\|^PMC " | head -30; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/st42-n42, dory 4278ce1): every prediction held, 9 commands rc 0. No JCOMP notice after
# `e200 reset`; SIU_RSR 0x40008080 ERS; "SIU_HLT2 0x8000e333: the STCU bit lifted for the read (HLTACK2 cleared after 1
# reads), then put back (acked after 1 reads, HLT2 0x8000e333)", twice; STCU2 every word 0 (ERR_STAT 0, LBE 0): no
# self-test after the pin reset; the fresh attach read HLT2 and HLTACK2 0x8000e333 both times.
