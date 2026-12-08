#!/bin/bash
# N, thirty-fifth list item 2 (TL35, pre-registered 2026-12-07): `e200 safety --timeline` on the DEVB's stock image,
# reads only except T3's OPs (OP10, OP3, OP17 to FCCU_CTRL, which `safety` itself sends every time). Predictions:
#   T1 --count 2000: samples under 1 ms apart; NCF_S 0 / 0xc00 (as `safety` gives on stock), no change lines;
#      if STM_CR TEN is 1, the STM counts rise every sample
#   T2 --count 2000 --cmu: the same, slower; CMU ISRs all 0
#   T3 --count 500 --ops: STAT NORMAL, XTMR read, no change lines
#   T4 --until-ncf 42 --seconds 2: "set already", didn't latch
#   NCF_S and RSR the same at the start and the end. Usage: tl35.sh DORY OUTDIR
# Run 1 (nexus-runs/tl35-n35, word by word): T1 4373 us apart, so the first prediction failed; STM_CR 0 on stock
# (TEN 0, no counts); T3's 304 changes were STAT[5:4] (PhysicErrorPin) flipping 0x10/0x20.
# Run 2 (tl35b-n35, after 83a92c9 put a sample's words in one batch of scans), predicted: T1 under 1 ms apart,
# T2 under 2 ms, the rest as above (T3 with its PhysicErrorPin lines). Got T1 2755 us, T2 6762 us: failed again;
# scans() sends the batch as many small DAP packets, about 400 us a word.
# Run 3 (tl35c-n35, the batch through Dory's engine as one or two commands), predicted: T1 under 1 ms, T2 under 1.5 ms.
# Got T1 1615 us, T2 3319 us: failed; still ~190 us a word. Suspect: RWCS read back before the access was done, each
# such word read again the slow way.
# Run 4 (tl35d-n35: the count of words read again printed, a wait before RWCS doubled after a batch with one),
# predicted: words read again > 0 at the start, then few; T1 under 1 ms. Got no word read again, T1 1553 us, T2
# 3321 us: the suspect was wrong, the time is the engine's cost per JTAG sequence (about 190 us a word), and sub-ms
# isn't reached with these seven words. The T3 lines are STAT[5:4] flipping 1/2 at 454 of 500 samples.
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
  echo "$name $(tail -1 "$f.txt") | $(grep -h "samples in\|STM_CR\|latch" "$f.txt" | tr '\n' ' ')" | tee -a "$O/score.txt"
}
"$D" e200 safety --json $P > "$O/start-safety.json" 2>/dev/null
run t1 e200 safety --timeline --count 2000
run t2 e200 safety --timeline --count 2000 --cmu
run t3 e200 safety --timeline --count 500 --ops
run t4 e200 safety --timeline --until-ncf 42 --seconds 2
run t1j e200 safety --timeline --count 200 --json
"$D" e200 safety --json $P > "$O/end-safety.json" 2>/dev/null
for f in start end; do jq -c "[.result.fccu.ncf_s, .result.rsr]" "$O/$f-safety.json"; done | tee -a "$O/score.txt"
