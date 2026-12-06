#!/bin/bash
# fccu-fake.md FF3: NCF 12 with FF1b's sequence before the fake, then RSR, state and the PC FIFO polled. Usage: ff3.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P 2>> "$O/err.txt"; }
look() { q e200 safety --json | jq -c "{state: .result.fccu.state, ncf_s0: .result.fccu.ncf_s[0], rsr: .result.siu_rsr}"; }
fifo() { q e200 pcfifo --json | jq -r '.result.targets | join(" ")'; }
for b in 1 2 3; do
  q e200 reset > /dev/null; sleep 1
  echo "b$b pre $(look) fifo $(fifo)" | tee -a "$O/score.txt"
  q e200 nexus read 0xC3F800BC 4 > /dev/null
  t0=$(date +%s.%N)
  q e200 nexus write 0xC3F800DC 0x0000000C --no-readback > /dev/null
  sleep 0.5
  for i in $(seq 1 8); do
    echo "b$b t+$(echo "$(date +%s.%N) - $t0" | bc | cut -c1-5) $(look) fifo $(fifo)" | tee -a "$O/score.txt"
    sleep 0.5
  done
done
q e200 reset > /dev/null; sleep 1
q e200 status | tee "$O/end-status.txt"
