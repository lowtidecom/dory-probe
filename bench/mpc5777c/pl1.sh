#!/bin/bash
# etpu-nexus.md PL1: the sample loop on the probe against the host loop, eTPU profile on P210 and PC FIFO on stock, 3 boots
D=~/dory-n47/host/target/release/dory
H=~/h-probe/dory-819cd22
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/dory-n47/bench/mpc5777c/nexus-runs/pl1
N=~/dory-n46/bench/mpc5777c/set2_names.h
mkdir -p $O
cd ~
sha256sum etpu-probe/p210.vle.pre.bin | tee $O/00-sha.txt
$D e200 safety $P | head -4 | tee $O/start-safety.txt
for b in 1 2 3; do
  $H e200 reset --halt --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > /dev/null; echo "b$b reset-halt rc=$?"
  $H e200 run-ram etpu-probe/p210.vle.pre.bin --at 0x4007b000 --entry 0x4007e000 --stop 0x4007e6ee --seconds 30 --swt-off --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > $O/b$b-run-ram.json; echo "b$b run-ram rc=$?"
  sleep 1
  for m in probe host; do
    x=""; [ $m = host ] && x="--host-loop"
    $D e200 etpu profile --engine c --samples 5000 --names $N $x $P --json > $O/b$b-c-$m.json 2>&1; echo "b$b c-$m rc=$? $(jq -r '.result | "loop \(.loop) stale \(.stale) elapsed \(.engines[0].busy)/\(.engines[0].reads)"' $O/b$b-c-$m.json) $(jq -r '.elapsed_ms' $O/b$b-c-$m.json) ms"
    jq -r '.result.engines[0].channels[] | "   ch\(.channel) \(.function) \(.count)"' $O/b$b-c-$m.json
  done
  $D e200 etpu profile --samples 5000 --names $N $P --json > $O/b$b-all.json 2>&1; echo "b$b all rc=$? $(jq -r '[.result.engines[] | "\(.engine) \(.busy)/\(.reads)"] | join(", ")' $O/b$b-all.json) loop $(jq -r .result.loop $O/b$b-all.json) $(jq -r .elapsed_ms $O/b$b-all.json) ms"
  $D e200 status $P | tee $O/b$b-status-p210.txt
  $H e200 reset --json --probe 1C3EB85637B5D9F5 --tap-enable GP8 > /dev/null; echo "b$b reset rc=$?"
  sleep 2
  for m in probe host; do
    x=""; [ $m = host ] && x="--host-loop"
    $D e200 profile --samples 2000 --gap-ms 0 $x $P --json > $O/b$b-pc-$m.json 2>&1; echo "b$b pc-$m rc=$? loop $(jq -r .result.loop $O/b$b-pc-$m.json) $(jq -r .result.seconds $O/b$b-pc-$m.json) s unchanged $(jq -r .result.unchanged $O/b$b-pc-$m.json) halted $(jq -r .result.halted_reads $O/b$b-pc-$m.json) top $(jq -r '.result.targets[0] | "\(.target) \(.count)"' $O/b$b-pc-$m.json)"
  done
  $D e200 status $P | tee $O/b$b-status-stock.txt
  $D e200 safety $P | head -4 | tee $O/b$b-safety.txt
done
$D e200 status $P | tee $O/end-status.txt
