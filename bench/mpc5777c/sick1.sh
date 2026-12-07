#!/bin/bash
# sick.md run K1: the core halted on SIU_SYSDIV /16 (1 MHz on the IRC), as P159 left it; the old build fails, the new
# one resets out of it with no --khz. Usage: sick1.sh NEW OLD OUTDIR
N=$1
D=$2
O=$3
S="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
SD=0xC3F909A0
mkdir -p "$O"
n=0
run() {
  local name=$1 bin=$2; shift 2
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  timeout 120 "$bin" "$@" $S > "$f.txt" 2> "$f.err"
  local rc=$?
  echo "$n $name rc=$rc"
  cat "$f.txt"
  tail -2 "$f.err"
}
sysdiv() { "$N" e200 nexus read $SD 4 $S --khz $1 --json 2>/dev/null | jq -r '.result.words[0] // .result.hex // empty'; }
for b in 1 2 3; do
  run b$b-rh "$N" e200 reset --halt --khz 6000
  v=$(sysdiv 6000); echo "SYSDIV at reset: $v"
  w=$(printf "0x%08x" $(( (v & ~0x1C) | 0x0C )))
  run b$b-slow "$N" e200 nexus write $SD $w --khz 6000
  echo "SYSDIV now: $(sysdiv 1000)"
  run b$b-old-regs "$D" e200 regs
  run b$b-old-reset "$D" e200 reset --halt
  run b$b-status "$N" e200 status
  run b$b-regs "$N" e200 regs --json
  run b$b-reset "$N" e200 reset --halt
  echo "SYSDIV after: $(sysdiv 6000)"
  run b$b-end "$N" e200 reset --khz 6000
  sleep 1
  run b$b-st "$N" e200 status --khz 6000
done
