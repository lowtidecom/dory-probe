#!/bin/bash
# XO47 (N list 47, G9411): do Dory's read-only commands give the same answers with SYSCLK straight from the XOSC as
# on PLL0? H's P446 (dulse-bench 4c23eca00, results/mpc5777c-errata-2026-12/probe/p446a_park_xosc.s and
# p446b_park_pll0.s, built from origin/main with its build.sh: p446a.vle.bin sha256 109f1f43..., p446b.vle.bin
# 26b7c725..., 1376 B each, `done` 0x4007e4de, state word psel 0x4007e070). Each parks SYSCLK (a: XOSC, SYSDIV
# 0x1010; b: PLL0, SYSDIV 0x3010, the PLL brought up as P435 did), CMU_0 off, and spins at `done`. 3 boots, a then
# b each boot. Each arm: reset --halt, run-ram to `done`, the results block, go --tap-release (so the core spins on
# the parked clock with the debug freeze off), then the read set, then a pin reset (puts SYSDIV, PLL0, CMU_0 back).
# Dory as built from this commit on the bench. Core1 never touched.
# Pre-registered 2026-12-08, before the run:
#  - set-up, each arm: run-ram rc 0, stopped at 0x4007e4de; results slot 2 0x446, 199 0, 6 1, 3 = 1 (a) or 2 (b);
#    every command rc 0.
#  - clocks: a says the core runs on the XOSC and measures 38.5-41.5 MHz (crystal 40 MHz); b says PLL0 and measures
#    48.5-51.5 MHz. After the pin reset: stock's 49.5-50.5 MHz on PLL0 (SIU_SYSDIV 0x04003110 as in the docs).
#  - periph SIU.SYSDIV: low half 0x1010 (a), 0x3010 (b).
#  - status: Core0 running in both arms.
#  - nexus read: psel reads 1 (a), 2 (b); 0x4007e4dc reads 0x04ace800 in both.
#  - profile --samples 300 --gap-ms 0: at least 99% of samples the spin's branch target 0x4007e4de, both arms.
#  - safety: the same lines in a and b except NCF 9 (JCOMP's rise, Q13), which may be set in either; no NCF 26-28
#    (CMU_0 off), FCCU not in FAULT.
#  - H cost: safety --watch --seconds 2 --interval-ms 100 end line: a's read_ms at least b's (a slower AHB, more DV
#    re-reads); a guess. Recorded: both read_ms and the polls per arm.
#  - the answers that should not depend on the clock (status, nexus words, profile's target, safety's names) are the
#    same in a and b; the ones that should (clocks, SYSDIV) differ as above.
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/xo47-n47; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%03d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
for boot in 1 2 3; do
  for arm in a b; do
    echo "# boot $boot arm $arm" > $(printf "%s/%03d-mark.txt" "$O" $n)
    n=$((n + 1)); f=$(printf "%s/%03d.txt" "$O" $n)
    { echo "\$ reset --halt && run-ram p446$arm"; timeout 180 $D e200 reset --halt $P 2>&1 && timeout 180 $D e200 run-ram ~/p446$arm.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e4de --seconds 30 --swt-off $P 2>&1; echo "(rc $?)"; } > $f
    ex e200 results --slots 40 --all
    ex e200 go --tap-release
    ex e200 status
    ex e200 clocks
    ex e200 periph SIU.SYSDIV
    ex e200 nexus read 0x4007e070 4
    ex e200 nexus read 0x4007e4dc 4
    ex e200 profile --samples 300 --gap-ms 0
    ex e200 safety
    ex e200 safety --watch --seconds 2 --interval-ms 100
    ex e200 reset
    ex e200 status
  done
done
ex e200 clocks
for f in $O/*.txt; do echo "== $f"; cut -c1-240 $f | head -24; done
grep -h "(rc" $O/*.txt | sort | uniq -c
