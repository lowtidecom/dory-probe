#!/bin/bash
# N, thirty-sixth list (DB36, pre-registered 2026-12-08, G9160): which reset clears DBERC0? SD35 saw `run-ram
# --sw-dacs`'s DBERC0 (0x400a0000) read 0 after `e200 reset`, where the CRM (Rev. 2 §12.3.4, PDF p. 680-681) says
# "Unaffected by p_reset_b, cleared by m_por or while in the test-logic-reset OnCE controller state". Dory's reset
# pulses RESET_B and nothing else; the MPC5777C's JTAGC resets only on power-on, JCOMP or TMS high (RM Rev. 8
# §55.2.3.1, p. 2839). This run reads DBERC0 on both sides of the pulse in ONE attach (`e200 reset` now does), so no
# Test-Logic-Reset can come between. dv35.bin, Core1 never started. Predictions:
#   D1 `e200 breaks` after run-ram --sw-dacs: "DBERC0 0x400a0000", twice (a command boundary keeps it, as SD35 S2)
#   D2 `e200 reset`: "DBERC0 0x400a0000 before the reset, 0x00000000 after it" with a valid OSR, and the next
#      `breaks` has no DBERC0 line and no Test-Logic-Reset line. If so RESET_B alone clears it on this part, which
#      the CRM's reset line doesn't say (a doc question for NXP). If it reads 0x400a0000 after, the clear in SD35 came
#      from something later, and the next breaks says which (the Test-Logic-Reset line or not)
#   D3 `e200 reset --halt`: the same as D2
#   D4 control, `breaks --tlr` after run-ram --sw-dacs: no DBERC0 line (the CRM's TLR clear)
# Three rounds. Usage: db36.sh DORY OUTDIR
# Run 2026-12-08 (nexus-runs/db36-n36, dory c70d3aa), every command rc 0, the same in all 3 rounds:
#   D1 as predicted 3/3 (0x400a0000 on both breaks)
#   D2 failed in part 3/3: the OnCE didn't answer after the pulse in the same attach (OSR 0x000, the DBERC0 read gave
#      0xffffffff, which means nothing), so this one can't tell. The next breaks: no DBERC0 line, no Test-Logic-Reset
#      line (cleared, as SD35). `e200 reset` now says the OnCE stopped answering instead of printing that read
#   D3 as predicted 3/3: 0x400a0000 before, 0x00000000 after, in one attach with the OnCE answering (reset --halt
#      re-selects it with a Pause-DR pass, no TLR). So RESET_B clears DBERC0 here (G9161)
#   D4 the control FAILED 3/3: `breaks --tlr` still showed 0x400a0000, and so did the breaks after it; only `clear`
#      gave it back. Dory's --tlr is the JTAGC's Test-Logic-Reset, with the OnCE not selected, so the OnCE controller
#      never sees it (G9162). The CRM's TLR clear is still unchecked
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
  echo "$* | $(grep -h "DBERC0\|Test-Logic\|^none\|reset, running\|(rc" "$f" | tr '\n' ' ')" | tee -a "$O/score.txt"
}
set_dacs() {
  ex e200 reset --halt
  ex e200 run-ram "$H/dv35.bin" --at 0x40010000 --swt-off --sw-dacs --stop 0x40010084
}
for i in 1 2 3; do
  set_dacs
  ex e200 breaks
  ex e200 breaks
  ex e200 reset
  ex e200 breaks
  set_dacs
  ex e200 reset --halt
  ex e200 breaks
  set_dacs
  ex e200 breaks --tlr
  ex e200 breaks
  ex e200 clear
  ex e200 reset
  echo >> "$O/score.txt"
done
