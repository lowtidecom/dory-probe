#!/bin/bash
# CS43 (N list 43, G9213): reset --catch on SWT_A's time-out, P260's sequence written from the catch's own script
# (unlock 0xC520/0xD928, TO 0x4000, CR 0xFF000109: FRZ clear, ITR 0). No FCCU reaction changed. reset --halt first so
# stock never runs and can't service or reconfigure the SWT.
# Pre-registered 2026-12-08, either outcome recorded:
# (a) "caught a reset at the vector", SIU_RSR with FCCURS (0x00088080 as on the fake / P260), the core at the vector,
#     rc 0; safety then shows NCF 14 set (or cleared by the reset; both recorded as read); or
# (b) no reset within 10 s: timeout, rc 3 (SWT not running in debug freeze despite FRZ clear, or the writes not taken).
# Then e200 reset (pin) puts stock back; status rc 0, core running.
D=~/dory-5777w/host/target/release/dory
HW=~/dulse-hw-n33b
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/cs43-n43; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 status
ex e200 reset --halt
ex e200 reset --catch --write 0xFFF38010=0xC520,0xFFF38010=0xD928,0xFFF38008=0x4000,0xFFF38000=0xFF000109 --seconds 10
ex e200 status
ex e200 safety
ex e200 reset
ex e200 status
ex e200 safety
for f in $O/*.txt; do echo "== $f"; cut -c1-260 $f | grep -v "^FLEXCAN\|^ETPU_\|^PCU\|^XBIC\|^SSCM\|^CMU\|^PMC " | head -24; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/cs43-n43, dory ed817fc): outcome (a), 8 commands rc 0. After `reset --halt` the four
# SWT_A writes went from the catch's script and it "caught a reset at the vector (nothing pulsed); SIU_RSR 0x00088080
# (FCCURS (FCCU))" from ERS before, pc 0xfffffffc, OSR 0x209 DEBUG. safety there: FCCU FAULT, NCF 14 SWTRS0 set
# (reaction "FAULT at once, a reset in FAULT", stock's NCFS_CFG0), NCF 42/43 as always, STCU2 all 0. `e200 reset` put
# stock back: RSR ERS, FCCU NORMAL, NCF 14 clear, STCU2 halted again.
