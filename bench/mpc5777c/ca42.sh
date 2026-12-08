#!/bin/bash
# CA42 (N list 42, G9209): `reset --catch` on a software system reset (coordinator: SIU_SRCR SSR, deterministic, as
# H's set S in P295-P326; no SWT/FCCU change). The write is made from inside the catch's own probe script.
# Pre-registered 2026-12-08, either outcome recorded:
# (a) the OSR shows RESET during the SSR reset: "caught a reset at the vector", SIU_RSR with SSRS (software system),
#     the CPUSCR at the vector (pc 0xfffffffc or as `reset --halt` shows it, ctl with PCINV), rc 0; or
# (b) the OSR never shows RESET (OnCE reset with the part, or the reset too short for the poll): `timeout`, rc 3,
#     "SIU_RSR changed" (SSRS after, ERS before from the pin reset), the core running stock again.
# Then `e200 reset` (pin) leaves stock running; every other command rc 0.
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/ca42-n42; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 status
ex e200 reset --catch --write 0xC3F90010=0x80000000 --seconds 10
ex e200 status
ex e200 safety
ex e200 reset
ex e200 status
for f in $O/*.txt; do echo "== $f"; cut -c1-260 $f | grep -v "^FLEXCAN\|^ETPU_\|^PCU\|^XBIC\|^SSCM\|^CMU\|^ERM\|^PMC " | head -20; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/ca42-n42, dory 4278ce1): outcome (a), 6 commands rc 0. "caught a reset at the vector
# (nothing pulsed); SIU_RSR 0x00028080 (SSRS (software system))" from ERS before, pc 0xfffffffc ctl 0 (no PCINV, as
# `reset --halt` shows it now); status OSR 0x209 DEBUG at the vector; safety there read STCU2 (stock hadn't run, so
# not halted): every word 0, no self-test after the SSR either. `e200 reset` left stock running.
