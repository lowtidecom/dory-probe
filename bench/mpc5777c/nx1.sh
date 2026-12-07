#!/bin/bash
# read-audit.md NX1: logging the stock image's stores to an SRAM range over JTAG alone (no aux port). Usage:
# nx1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 120 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
}
runj() { # runj NAME ARGS..: JSON only, kept
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { timeout 120 "$D" "$@" --json $P; echo; echo "(rc $?)"; } > "$f.json" 2>&1
  echo "$f.json"
}
for b in 1 2 3; do
  timeout 60 "$D" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 5
  f=$(runj b$b-regs e200 regs)
  r1=$(head -1 "$f" | jq -r '.result.regs.gpr[1]')
  lo=$(( (r1 - 0x200) & ~0xF )); hi=$(( (r1 + 0x100) & ~0xF ))
  LO=$(printf "0x%08X" $lo); HI=$(printf "0x%08X" $hi)
  echo "b$b r1 $(printf 0x%08X $r1) range $LO-$HI" | tee -a "$O/score.txt"
  f=$(runj b$b-count e200 count --dac $LO --end $HI --write --seconds 2)
  echo "b$b count: $(head -1 "$f" | jq -c '{ok, r: .result}' | cut -c1-400)" | tee -a "$O/score.txt"
  f=$(runj b$b-watch e200 nexus watch $LO --end $(printf "0x%08X" $((hi - 1))) --write --seconds 2 --every-ms 1)
  echo "b$b watch: $(head -1 "$f" | jq -c '{ok, r: .result}' | cut -c1-300)" | tee -a "$O/score.txt"
  t0=$(date +%s.%N)
  f=$(runj b$b-capture e200 capture $LO --end $HI --count 50 --seconds 10)
  t1=$(date +%s.%N)
  echo "b$b capture: $(head -1 "$f" | jq -c '{ok, n: (.result.hits | length), err: .error.message}') in $(echo "$t1 - $t0" | bc) s" | tee -a "$O/score.txt"
  echo "b$b   t_s first/last: $(head -1 "$f" | jq -c '[.result.hits[0].t_s, .result.hits[-1].t_s]')" | tee -a "$O/score.txt"
  head -1 "$f" | jq -r '.result.hits[]? | .pc' 2>/dev/null | sort | uniq -c | sort -rn | head -12 | sed "s/^/b$b   /" | tee -a "$O/score.txt"
  f=$(runj b$b-status e200 status)
  echo "b$b status: $(head -1 "$f" | jq -c '.result.osr // .result')" | cut -c1-200 | tee -a "$O/score.txt"
  f=$(runj b$b-pcfifo e200 pcfifo)
  echo "b$b pcfifo: $(head -1 "$f" | jq -c '.result.targets // .result' | cut -c1-200)" | tee -a "$O/score.txt"
  f=$(runj b$b-safety e200 safety)
  echo "b$b safety: $(head -1 "$f" | jq -c '{state: .result.fccu.state, ncf_s: .result.fccu.ncf_s, irq: .result.fccu.irq_stat}')" | tee -a "$O/score.txt"
  echo >> "$O/score.txt"
done
timeout 60 "$D" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 2
timeout 60 "$D" e200 status $P > "$O/end-status.txt" 2>&1
cat "$O/end-status.txt"
