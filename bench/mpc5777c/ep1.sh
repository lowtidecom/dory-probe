#!/bin/bash
# etpu-nexus.md EP1: `etpu profile` on P191's image (Set 2 CRANK on ETPU_C ch0, the tooth from Core0 on pad 445)
D=~/dory-n45/host/target/release/dory
H=~/h-probe/dory-819cd22
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/dory-n45/bench/mpc5777c/nexus-runs/ep1
N=~/dory-n45/bench/mpc5777c/set2_names.h
mkdir -p $O
cd ~
$H e200 reset --halt --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > $O/01-reset-halt.json; echo "reset-halt rc=$?"
$H e200 run-ram etpu-probe/p191.vle.pre.bin --at 0x4007b000 --entry 0x4007e000 --swt-off --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > $O/02-run-ram.json; echo "run-ram rc=$?"
sleep 3
$D e200 status $P | tee $O/03-status.txt
for k in 1 2 3; do
  $D e200 etpu profile --samples 2000 --names $N $P > $O/1$k-profile.txt 2>&1; echo "profile $k rc=$?"; cat $O/1$k-profile.txt
done
$D e200 etpu profile --samples 2000 --names $N $P --json > $O/14-profile.json 2>&1; echo "profile json rc=$?"
for k in 1 2 3 4 5; do $D e200 etpu status --engine c $P; done > $O/20-etpu-status-c.txt 2>&1; echo "etpu status x5 rc=$?"; grep -h "running\|halted\|microPC\|MPC" $O/20-etpu-status-c.txt | sort | uniq -c
$D e200 top --samples 200 $P > $O/21-top.txt 2>&1; echo "top rc=$?"
$D e200 status $P | tee $O/22-status.txt
$H e200 reset --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > $O/30-reset.json; echo "reset rc=$?"
sleep 2
$D e200 status $P | tee $O/31-status.txt
$D e200 safety $P | head -4 | tee $O/32-safety.txt
