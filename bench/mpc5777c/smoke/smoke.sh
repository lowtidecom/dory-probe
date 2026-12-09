#!/usr/bin/env bash
# The MPC5777C board smoke check: the read-only commands in smoke.txt as one `dory batch` (one JCOMP rise), the pin
# let go, `dory rises` on the rise log, and each output held to smoke.expect. A mismatch names the command; exit 1.
# Run it on stock before pushing an MPC5777C change to Dory, inside a lockrun job (dulse-bench
# results/mpc5777c-etpu-2026-12/probe/lockrun.sh):
#   bash lockrun.sh smoke 'bash ~/smoke/smoke.sh'
# DORY (the dory binary), DORY_P (--probe ...) and DORY_E (the --each options) as for dbatch.sh. With DORY_P
# "--fake e200z7" it runs on the fake (no lock needed), where the stock lines are expected to fail.
set -u
D=$(cd "$(dirname "$0")" && pwd)
N=${DORY:-~/dory-n50/host/target/release/dory}
P=${DORY_P:---probe 1C3EB85637B5D9F5}
E=${DORY_E:---tap-enable GP8 --khz 6000}
case "$P" in
  *--fake*) ;;
  *) case "${DEVB_LOCK:-}" in
       *" pid "[0-9]*) ;;
       *) echo "smoke: not inside a lockrun job (no DEVB_LOCK holder line)" >&2; exit 2 ;;
     esac ;;
esac
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
date -u +%FT%TZ
DORY_RISE_LOG=$W/rise.log $N batch "$D/smoke.txt" $P --each "$E" --echo --keep-going > "$W/out.txt" 2>&1
echo "\$ release" >> "$W/out.txt"
$N e200 status --tap-release $P $E >> "$W/out.txt" 2>&1
echo "\$ rises" >> "$W/out.txt"
# no log means no rise: the pin was already up from the job before (it keeps JCOMP up unless that let it go)
if [ -f "$W/rise.log" ]; then $N rises "$W/rise.log" >> "$W/out.txt" 2>&1; else echo "none: JCOMP was already up when the batch started" >> "$W/out.txt"; fi
cat "$W/out.txt"
date -u +%FT%TZ
python3 - "$W/out.txt" "$D/smoke.expect" <<'PY'
import re, sys
out = open(sys.argv[1], encoding="utf-8", errors="replace").read().splitlines()
sec, cur, failed = {}, None, set()
for l in out:
    if l.startswith("$ "):
        cur = l[2:].strip()
        sec.setdefault(cur, [])
        continue
    m = re.match(r"dory batch: .*:\d+: (.*) failed", l)
    if m:
        failed.add(m.group(1))
    if cur is not None:
        sec[cur].append(l)
bad, n = [], 0
want_fail = set()
for l in open(sys.argv[2], encoding="utf-8"):
    l = l.rstrip("\n")
    if not l.strip() or l.startswith("#"):
        continue
    cmd, rx = l.split("\t", 1)
    n += 1
    if rx == "!failed":
        want_fail.add(cmd)
        continue
    if cmd not in sec:
        bad.append(f"smoke: {cmd}: not run")
    elif not any(re.search(rx, x) for x in sec[cmd]):
        bad.append(f"smoke: {cmd}: no line matching {rx}")
# `dory batch` names a failed line by the command's words without its options ("e200 etpu params failed"), so a
# failure matches a smoke.txt line that starts with them
for f in sorted(failed):
    if not any(c.startswith(f) for c in want_fail):
        bad.append(f"smoke: {f}: failed")
for c in sorted(want_fail):
    if not any(c.startswith(f) for f in failed):
        bad.append(f"smoke: {c}: was meant to fail and didn't")
print("\n".join(bad))
print(f"smoke: {n - len(bad)} of {n} expectations held" if bad else f"smoke: all {n} expectations held")
sys.exit(1 if bad else 0)
PY
