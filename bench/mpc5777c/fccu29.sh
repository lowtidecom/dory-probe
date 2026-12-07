#!/bin/bash
# FCCU29 (N, list 29 item 1): which FCCU NCFs each Dory operation sets, stock running. The HW Safety Manual Rev 2.1
# (PB5, p42/p101) says the FCCU flags debug entry and JTAG/TMS activity. Each step: `e200 safety --json` (NCF_S0-S1
# by OP10, over Core0's Nexus, no halt), clear what's set but 42/43 (NCFK key + 1s: status only, no config, no lock bits),
# read again (what came straight back is "sticky"), do the operation, read. "New" = set after, clear before.
# The read itself is step 1, so its footprint can be taken off the others. --khz 6000 fixed: auto's check halts.
# Pre-registered (from G7398, G7399 and the errata README):
#  - stock (Core1 held in reset, lockstep on): 42 and 43 sticky, nothing else set after a plain reset;
#  - the safety read, IDCODE (`scan`, `e200 status`), Nexus reads, bscan SAMPLE: set nothing;
#  - a JCOMP drop and raise: NCF 9 at most once in 20 (G7399: 5 in 1400);
#  - a Core0 halt + go and `reset --halt`: nothing new (only Core1's debug entry is known to flag, NCF 42).
# Usage: fccu29.sh DORY OUTDIR BSDL
D=$1; O=$2; BSDL=$3
B="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
P="$B --khz 6000"
mkdir -p "$O"
LOG="$O/fccu29.txt"
say() { echo "$*" | tee -a "$LOG"; }
ncf() { # the set NCF numbers, space separated, from one safety read (NCF_S0.. as hex words)
  "$D" e200 safety $P --json 2>>"$O/stderr.txt" | python3 -c '
import json, sys
w = json.load(sys.stdin)["result"]["fccu"]["ncf_s"]
print(" ".join(str(32 * k + b) for k, v in enumerate(w) if v for b in range(32) if int(v, 16) >> b & 1))'
}
# 42 and 43 are never cleared: on stock both come straight back (Core1 in reset with lockstep on; the board's EIN),
# and M's ledger marks both clears unsafe. Everything else set is cleared before each step.
clear() { local s; s=$(ncf | tr ' ' '\n' | grep -v -x -e 42 -e 43 | paste -sd,); [ -n "$s" ] && "$D" e200 safety --clear-ncf "$s" $P >> "$O/clears.txt" 2>&1; ncf; }
new() { local a=" $1 " b=$2 r=""; for n in $b; do case "$a" in *" $n "*) ;; *) r="$r $n";; esac; done; echo "${r# }"; }
step() { # step NAME COMMAND...
  local name=$1; shift
  local s0 s1 rc
  s0=$(clear)
  "$@" >> "$O/$name.txt" 2>&1; rc=$?
  s1=$(ncf)
  say "$name | rc $rc | before (after clear): [$s0] | after: [$s1] | new: [$(new "$s0" "$s1")]"
}
op() { "$D" "$@" $P; }
say "FCCU29 $(date -Iseconds), $("$D" info --probe 1C3EB85637B5D9F5 2>&1 | grep firmware)"
op e200 reset >> "$O/00-reset.txt" 2>&1; sleep 1
say "stock after reset: [$(ncf)]"
say "after clearing all but 42/43: [$(clear)]"
for r in 1 2 3; do step 01-read-$r op e200 safety; done
for r in 1 2 3; do step 02-status-$r op e200 status; done
for r in 1 2 3; do step 03-scan-$r "$D" scan $B; done
for r in 1 2 3; do step 04-nexus-$r op e200 nexus read 0x40000000 16; done
for r in 1 2 3; do step 05-bscan-$r op bs sample ETPUC8 --bsdl "$BSDL"; done
for r in $(seq 1 20); do step 06-jcomp-$r op e200 status --tap-release; done
for r in 1 2 3; do step 07-halt-$r op e200 halt; step 07-go-$r op e200 go; done
for r in 1 2; do step 08-reset-$r op e200 reset; sleep 1; done
for r in 1 2; do step 09-resethalt-$r op e200 reset --halt; step 09-go-$r op e200 reset; sleep 1; done
step 10-id op e200 id
op e200 reset >> "$O/99-reset.txt" 2>&1; sleep 1
op e200 status | tee -a "$LOG"
say "stock at the end: [$(ncf)]"
