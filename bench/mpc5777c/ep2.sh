#!/bin/bash
# etpu-nexus.md EP2: `etpu profile` on P191's image (Set 2 CRANK on ETPU_C ch0, the tooth from Core0 on pad 445)
D=~/dory-n46/host/target/release/dory
H=~/h-probe/dory-819cd22
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/dory-n46/bench/mpc5777c/nexus-runs/ep2
N=~/dory-n46/bench/mpc5777c/set2_names.h
mkdir -p $O
cd ~
$H e200 reset --halt --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > $O/01-reset-halt.json; echo "reset-halt rc=$?"
$H e200 run-ram etpu-probe/p191.vle.pre.bin --at 0x4007b000 --entry 0x4007e000 --swt-off --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > $O/02-run-ram.json; echo "run-ram rc=$?"
sleep 3
$D e200 status $P | tee $O/03-status.txt
$D e200 etpu profile --samples 2000 --no-burst --names $N $P > $O/10-noburst.txt 2>&1; echo "no-burst rc=$?"; cat $O/10-noburst.txt
for k in 1 2 3; do
  $D e200 etpu profile --samples 2000 --names $N $P --json > $O/1$k-burst.json 2>&1; echo "burst $k rc=$?"
  jq -r '"burst \(.result.burst) \(.result.seconds) s; " + ([.result.engines[] | "\(.engine) busy \(.busy)/\(.reads) \([.channels[] | "ch\(.channel) \(.function) \(.count)"] | join(","))"] | join("; "))' $O/1$k-burst.json
done
$D e200 etpu profile --samples 2000 --engine c --names $N $P > $O/14-c-only.txt 2>&1; echo "c only rc=$?"; head -3 $O/14-c-only.txt
$D e200 top --samples 200 $P > $O/21-top.txt 2>&1; echo "top rc=$?"
$D e200 status $P | tee $O/22-status.txt
$H e200 reset --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > $O/30-reset.json; echo "reset rc=$?"
sleep 2
$D e200 status $P | tee $O/31-status.txt
$D e200 safety $P | head -4 | tee $O/32-safety.txt
