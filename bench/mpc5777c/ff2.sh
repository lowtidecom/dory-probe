#!/bin/bash
# fccu-fake.md FF2: when does NCF 12's reset come, with no clear; and NCF 6 again. Usage: ff2.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P 2>> "$O/err.txt"; }
look() { q e200 safety --json | jq -c "{state: .result.fccu.state, stat: .result.fccu.stat, ncf_s0: .result.fccu.ncf_s[0], rsr: .result.siu_rsr}"; }
for b in 1 2 3; do
  q e200 reset > /dev/null; sleep 1
  t0=$(date +%s.%N)
  q e200 nexus write 0xC3F800DC 0x0000000C --no-readback > /dev/null
  for i in $(seq 1 12); do
    echo "b$b n12 t+$(echo "$(date +%s.%N) - $t0" | bc | cut -c1-5) $(look)" | tee -a "$O/score.txt"
    sleep 0.3
  done
  q e200 reset > /dev/null; sleep 1
  echo "b$b n6 NCFF before $(q e200 nexus read 0xC3F800DC 4 --json | jq -r '.result.words[0]')" | tee -a "$O/score.txt"
  q e200 nexus write 0xC3F800DC 0x00000006 > "$O/b$b-n6-write.txt" 2>&1
  echo "b$b n6 write: $(paste -sd' ' "$O/b$b-n6-write.txt")" | tee -a "$O/score.txt"
  sleep 0.5
  echo "b$b n6 after $(look) NCFF $(q e200 nexus read 0xC3F800DC 4 --json | jq -r '.result.words[0]')" | tee -a "$O/score.txt"
done
q e200 reset > /dev/null; sleep 1
q e200 status | tee "$O/end-status.txt"
