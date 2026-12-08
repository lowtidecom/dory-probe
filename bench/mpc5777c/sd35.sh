#!/bin/bash
# N, thirty-fifth list (SD35, pre-registered 2026-12-08): `run-ram --sw-dacs` (G8876, H's PB31) on dv35.bin, Core1
# never started. DBERC0 = 0x400a0000 (IDM, DAC1, DAC2; H's reading of CRM §12.3.4). Predictions:
#   S1 run-ram --sw-dacs --stop 0x40010084: "DBERC0 0x400a0000" read back, and the stop still halts (EDM stays set,
#      IAC1 stays the debugger's)
#   S2 `e200 clear` right after: "DBERC0 was 0x400a0000 ... given back", then a plain run-ram says nothing of DBERC0
#   S3 run-ram --sw-dacs, `e200 reset`, then `e200 clear`: DBERC0 still 0x400a0000 after the reset (the CRM: p_reset_b
#      leaves it; only power-on or the OnCE TAP in Test-Logic-Reset clears it), so clear gives it back. If it reads 0,
#      something in a reset or an attach passes Test-Logic-Reset, and the flag's notice is wrong
# Three rounds, each ending with `e200 reset`. Usage: sd35.sh DORY OUTDIR
# Run 2026-12-08 (nexus-runs/sd35-n35): S1 and S2 as predicted 3 of 3; S3 failed 3 of 3, DBERC0 read 0 after the
# reset (`clear` said nothing of it), so `e200 reset` clears it here.
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  echo "$* | $(grep -h "DBERC0\|halted at the stop\|running from\|cleared\|(rc" "$f" | tr '\n' ' ')" | tee -a "$O/score.txt"
}
for i in 1 2 3; do
  ex e200 reset --halt
  ex e200 run-ram "$H/dv35.bin" --at 0x40010000 --swt-off --sw-dacs --stop 0x40010084
  ex e200 clear
  ex e200 reset --halt
  ex e200 run-ram "$H/dv35.bin" --at 0x40010000 --swt-off --stop 0x40010084
  ex e200 reset --halt
  ex e200 run-ram "$H/dv35.bin" --at 0x40010000 --swt-off --sw-dacs --stop 0x40010084
  ex e200 reset
  ex e200 clear
  ex e200 reset
  echo >> "$O/score.txt"
done
