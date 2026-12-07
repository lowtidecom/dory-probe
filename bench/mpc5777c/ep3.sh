#!/bin/bash
# etpu-nexus.md EP3: `etpu profile` on m77-etpu's P210 (all of Set 2 on ETPU_C, left running at `done`), 3 boots
D=~/dory-n46/host/target/release/dory
H=~/h-probe/dory-819cd22
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/dory-n46/bench/mpc5777c/nexus-runs/ep3
N=~/dory-n46/bench/mpc5777c/set2_names.h
mkdir -p $O
cd ~
sha256sum etpu-probe/p210.vle.pre.bin | tee $O/00-sha.txt
for b in 1 2 3; do
  $H e200 reset --halt --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > /dev/null; echo "b$b reset-halt rc=$?"
  $H e200 run-ram etpu-probe/p210.vle.pre.bin --at 0x4007b000 --entry 0x4007e000 --stop 0x4007e6ee --seconds 30 --swt-off --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > $O/b$b-run-ram.json; echo "b$b run-ram rc=$? $(jq -c '.result.stop // .result.stopped // .ok' $O/b$b-run-ram.json 2>/dev/null)"
  sleep 1
  $D e200 etpu profile --engine c --samples 5000 --names $N $P > $O/b$b-profile.txt 2>&1; echo "b$b profile rc=$?"; cat $O/b$b-profile.txt
  $D e200 etpu profile --samples 1000 --names $N $P --json > $O/b$b-all.json 2>&1; echo "b$b all-engines rc=$? $(jq -r '[.result.engines[] | "\(.engine) \(.busy)/\(.reads)"] | join(", ")' $O/b$b-all.json)"
  $D e200 status $P | tee $O/b$b-status.txt
  $H e200 reset --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > /dev/null; echo "b$b reset rc=$?"
done
sleep 2
$D e200 status $P | tee $O/end-status.txt
$D e200 safety $P | head -4 | tee $O/end-safety.txt
