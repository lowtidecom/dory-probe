#!/bin/bash
# GC27 (N, twenty-seventh list; DORY-NEXT MPC5777C open item 2): `continue &` and `interrupt` with gdb reading its
# commands from a pipe, not -batch and not a Python batch (GC2 found neither sends them, so its check read the server
# log). A pipe keeps gdb's event loop running between commands, as at a prompt, so a stop notification can land.
# devb_dual, non-stop, Core1 read-only (thread 2), three rounds.
# Pre-registered, each round:
#  - `continue &` sends vCont;c:1 (the server log), and `info threads` after it shows thread 1 (running);
#  - `interrupt` sends vCont;t:1, the server answers %Stop:T.., gdb prints that thread 1 stopped, and `info threads`
#    then shows thread 1 at an address with no "(running)"; `p/x $pc` reads (Core0 halted, `monitor status` says so);
#  - STEPS1 (0x40040008) moves while thread 1 is stopped (`maint flush dcache` between reads), thread 2 stays running;
#  - a second continue &/interrupt pair the same; detach, gdb and the server exit 0; NCF 42 clear before and after.
# If gdb never shows the stop: the gotcha is gdb's and not the batch mode only, and the doc says so.
# Run n27a (host and firmware de25ab9): held, but one point. Every pair 3/3: vCont;c:1, then vCont;t:1, %Stop:T00,
# vStopped; "Thread 1 stopped." and Core0's address in `info threads`, $pc read, Core0 OSR 0x209 DEBUG; detach, gdb
# and the server rc 0; NCF 42 cleared before and not set after; stock back (OSR 0x201). STEPS1 moved in 2 of 6 stops
# only: the other 4 had Core0 halted at 0x35a-0x386, inside devb_dual_long's SEMA4 gate 0 (taken at 0x348, freed
# by the store after the msync at 0x386), so Core1 waits on the gate. The image's doing, not the debugger's (G8770).
# Usage: gc27.sh DORY OUTDIR
D=$1; O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
L=$H/devb_dual_long.bin
mkdir -p "$O"
cmds() {
  local w=0.7
  for c in "set pagination off" "set confirm off" "set endian big" "set non-stop on" "target remote :3333"; do echo "$c"; done
  sleep 1
  echo "echo ==connect\n"; echo "info threads"; sleep $w
  for k in 1 2; do
    echo "echo ==pair $k continue\n"; echo "thread 1"; echo "continue &"; sleep 1
    echo "info threads"; sleep $w
    echo "echo ==pair $k interrupt\n"; echo "interrupt"; sleep 1.5
    echo "info threads"; sleep $w
    echo "p/x \$pc"; sleep $w
    echo "monitor status"; sleep 1.5
    echo "x/4wx 0x40040000"; sleep 0.5; echo "maint flush dcache"; echo "x/4wx 0x40040000"; sleep $w
  done
  echo "echo ==ncf\n"; echo "monitor safety"; sleep 2
  echo "echo ==detach\n"; echo "detach"; sleep 1; echo "quit"
}
for b in 1 2 3; do
  "$D" e200 reset --halt $P > "$O/b$b-rh.txt" 2>&1; echo "(rc $?)" >> "$O/b$b-rh.txt"
  "$D" e200 run-ram "$L" --at 0x40000000 --swt-off $P > "$O/b$b-load.txt" 2>&1; echo "(rc $?)" >> "$O/b$b-load.txt"
  sleep 0.5
  "$D" e200 safety --clear-ncf 42 $P > "$O/b$b-clear.txt" 2>&1
  "$D" e200 gdbserver --port 3333 --log $P --json > "$O/b$b-server.json" 2> "$O/b$b-server.err" &
  pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$O/b$b-server.err" && break; sleep 0.1; done
  cmds | timeout 120 gdb-multiarch -nx -q > "$O/b$b-gdb.txt" 2>&1
  echo "b$b gdb rc=$?" | tee -a "$O/score.txt"
  wait $pid
  echo "b$b server rc=$? $(jq -c '{ok, err: .error.message}' "$O/b$b-server.json")" | tee -a "$O/score.txt"
  grep -h "^==\|stopped\|Thread\|^\* \|^  [12] \|^\$1\|^0x4004\|running\|error\|halted\|NCF 42" "$O/b$b-gdb.txt" | sed "s/^/b$b   /" | tee -a "$O/score.txt"
  grep -a "<- vCont\|-> %Stop\|<- vStopped" "$O/b$b-server.err" | tr -d '\r' | sed "s/^/b$b   server /" | tee -a "$O/score.txt"
  "$D" e200 reset $P > "$O/b$b-end.txt" 2>&1; sleep 1
  "$D" e200 status $P > "$O/b$b-endst.txt" 2>&1
  echo >> "$O/score.txt"
done
