#!/bin/bash
# ES38 dry run (N list 38, m77-etpu's target): P271 image, 20 s, then etpu set --dry-run and a raw params read; reads only on SDM
# ~/es38/etpu_inj_min.h on the bench is bench/mpc5777c/es38-etpu_inj_min.h here
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/es38-n38/dry; mkdir -p $O
cd ~
{ $D e200 reset --halt --json $P; echo "(rc $?)"; } > $O/01-reset.txt 2>&1
{ $D e200 run-ram etpu-probe/p271_an4907-cut.bin --at 0x40074000 --entry 0x4007e000 --swt-off --json $P; echo "(rc $?)"; } > $O/02-runram.txt 2>&1
sleep 20
for e in c a; do
  { $D e200 etpu set 2 injection_counter=0x5a --engine $e --names ~/es38/etpu_inj_min.h --dry-run $P; echo "(rc $?)"; } > $O/03-dry-$e.txt 2>&1
done
{ $D e200 etpu params 2 --engine c --names ~/es38/etpu_inj_min.h $P; echo "(rc $?)"; } > $O/04-params-c.txt 2>&1
{ $D e200 nexus read 0xFFE084A0 16 $P; echo "(rc $?)"; } > $O/05-word.txt 2>&1
{ $D e200 reset $P; echo "(rc $?)"; } > $O/06-reset.txt 2>&1
tail -n +1 $O/03-dry-c.txt $O/03-dry-a.txt $O/04-params-c.txt $O/05-word.txt $O/02-runram.txt | cut -c1-240
