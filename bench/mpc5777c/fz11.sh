#!/bin/bash
# freeze.md FZ11 (DORY-NEXT item 10): does CBI + DBE stop the eTPU threads on its own, or only with the MCU's debug
# request? FZ8 couldn't split them, as JCOMP was up after a halt the whole time, and TR1 (G8468) found that request
# latches at a core halt and lasts while JCOMP is up. So: load P168 (a halt), `go --tap-release` (request gone),
# then with JCOMP up again and no halt:
#   K0 control, CBI off: engines run
#   K1 CBI + DBE on A and B, Core0 running, never halted since the release
#   K2 `e200 halt` (Core0)
#   K3 `e200 go` (JCOMP kept up)
#   K4 `e200 status --tap-release`, ~3 s low, then a look (FZ9: the fall resets the NDEDI)
# Pre-registered: CBI is "core break in", so the engines halt on the request, not on CBI + DBE alone. K1 runs, K2
# stops, K3 stays stopped (the request latched), K4 runs with DC 0. If K1 stops, CBI + DBE halts by itself and the
# FZ8 halt didn't need the request. Timing to better than a look (~2 s) isn't measurable over JTAG here: a halt and
# the first read after it are ms apart, ~1000s of rounds. 3 boots; stock, FCCU and NCF 9 checked at the end.
# Usage: fz11.sh DORY OUTDIR
D=$1; O=$2; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
rw() { "$D" e200 nexus read $1 4 --json $P 2>> "$O/err.txt" | jq -r '.result.words[0]'; }
look() {
  local a1=$(rw 0xC3FC8308) b1=$(rw 0xC3FC8348) t1=$(rw 0xC3FC0024)
  sleep 2
  local a2=$(rw 0xC3FC8308) b2=$(rw 0xC3FC8348) t2=$(rw 0xC3FC0024)
  local st=$("$D" e200 status $P 2>&1 | grep -v "^(JCOMP" | head -1)
  local dc=$("$D" e200 etpu status $P 2>&1 | grep "^DC" | head -1)
  echo "$1 | A prm2 $(( (a2 - a1) & 0xFFFFFF )) B prm2 $(( (b2 - b1) & 0xFFFFFF )) | A TB1R $(( (t2 - t1) & 0xFFFFFF )) | A $dc | $st" | tee -a "$O/score.txt"
}
run() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" $P; echo "(rc $?)"; } > "$O/$n.txt" 2>&1; }
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$H/p168.vle.bin" --at 0x4007E000 --entry 0x4007E000 --stop 0x4007E3CA --seconds 5 --swt-off
  run b$b-rel e200 go --tap-release
  sleep 1
  look "b$b K0 released, JCOMP up again, CBI off"
  run b$b-cbi-a e200 etpu cbi on --dbe; run b$b-cbi-b e200 etpu cbi on --dbe --engine b
  look "b$b K1 CBI+DBE on, Core0 never halted since"
  run b$b-halt e200 halt
  look "b$b K2 Core0 halted"
  run b$b-go e200 go
  look "b$b K3 Core0 running, JCOMP kept"
  run b$b-rel2 e200 status --tap-release
  sleep 3
  look "b$b K4 after a JCOMP fall"
  run b$b-safety e200 safety
  grep -h "FCCU:\|NCF 9 " "$O/b$b-safety.txt" | sed "s/^/b$b /" | tee -a "$O/score.txt"
  echo >> "$O/score.txt"
done
run end-reset e200 reset
sleep 1
run end-status e200 status
run end-safety e200 safety
cat "$O/end-status.txt" "$O/end-safety.txt" | tee -a "$O/score.txt"
