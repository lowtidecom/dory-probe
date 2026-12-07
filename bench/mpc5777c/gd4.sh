#!/bin/bash
# gdb-z7.md GD4: `gdbserver --cpu 1` on the stock image (Core1 in reset) gives gdb the reason. Usage: gd4.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
for b in 1 2 3; do
  timeout 60 "$D" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 3
  t0=$(date +%s.%N)
  (timeout -s KILL 60 "$D" e200 gdbserver --cpu 1 --port 3333 --log $P --json > "$O/b$b-server.json" 2> "$O/b$b-server.err"; echo "rc $?" >> "$O/b$b-server.err") &
  for i in $(seq 1 100); do grep -q "gdbserver on" "$O/b$b-server.err" 2>/dev/null && break; sleep 0.1; done
  timeout -s KILL 30 gdb-multiarch -batch -nx -ex 'set endian big' -ex 'target remote :3333' -ex 'echo AFTER\n' > "$O/b$b-gdb.txt" 2>&1
  echo "b$b gdb rc=$? in $(echo "$(date +%s.%N) - $t0" | bc | cut -c1-5) s" | tee -a "$O/score.txt"
  wait
  grep -h "Remote failure\|not running\|AFTER" "$O/b$b-gdb.txt" | sed "s/^/b$b   gdb: /" | tee -a "$O/score.txt"
  echo "b$b   server: $(tail -1 "$O/b$b-server.err") $(jq -c '{ok, err: .error.message}' "$O/b$b-server.json")" | tee -a "$O/score.txt"
  timeout 60 "$D" e200 status $P > "$O/b$b-status.txt" 2>&1
  echo "b$b   $(sed -n 1p "$O/b$b-status.txt")" | tee -a "$O/score.txt"
done
