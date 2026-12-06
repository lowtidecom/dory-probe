#!/bin/bash
# fccu-fake.md FF1: each NCF the stock image leaves enabled, faked through FCCU_NCFF, plus NCF 30 (not enabled) as
# the control. Usage: ff1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
F=0xC3F80000
mkdir -p "$O"
q() { "$D" "$@" $P 2>> "$O/err.txt"; }
saf() { q e200 safety --json > "$O/$1.json"; jq -c "{state: .result.fccu.state, stat: .result.fccu.stat, ncf_s: .result.fccu.ncf_s, irq_stat: .result.fccu.irq_stat, n2af: .result.fccu.n2af, set: [.result.fccu.set[] | {ncf, name, reaction}], rsr: .result.siu_rsr, reset: .result.reset_sources}" "$O/$1.json"; }
h() { printf '0x%08X' $(( $1 )); }
ein() { q e200 nexus read $(h "F + 0xBC") 4 --json | jq -r '.result.words[0]'; }
q e200 reset > "$O/start-reset.txt"; sleep 1
saf stock-safety > "$O/stock.txt"
EN=$(jq -r '[.result.fccu.enabled[].ncf] | join(" ")' "$O/stock-safety.json")
echo "stock enables NCFs: $EN; ncfs_cfg $(jq -c .result.fccu.ncfs_cfg "$O/stock-safety.json") ncf_toe $(jq -c .result.fccu.ncf_toe "$O/stock-safety.json")" | tee -a "$O/score.txt"
for n in $EN 30; do
  for b in 1 2 3; do
    t=n$n-b$b
    q e200 reset > "$O/$t-reset.txt"; sleep 1
    echo "$t pre  $(saf $t-pre) EINOUT $(ein)" | tee -a "$O/score.txt"
    q e200 nexus write $(h "F + 0xDC") $(h $n) --no-readback > "$O/$t-fake.txt" 2>&1
    sleep 0.5
    echo "$t fake: $(tr '
' ' ' < "$O/$t-fake.txt") err: $(tail -1 "$O/err.txt" 2>/dev/null)" | tee -a "$O/score.txt"
    echo "$t post $(saf $t-post) EINOUT $(ein) $(q e200 status | head -1)" | tee -a "$O/score.txt"
    q e200 nexus write $(h "F + 0x90") 0xAB3498FE --no-readback > "$O/$t-clr.txt" 2>&1
    q e200 nexus write $(h "F + 0x80 + 4 * (n / 32)") $(h "1 << (n % 32)") --no-readback >> "$O/$t-clr.txt" 2>&1
    sleep 0.2
    echo "$t clr  $(saf $t-clr)" | tee -a "$O/score.txt"
  done
done
q e200 reset > "$O/end-reset.txt"; sleep 1
q e200 status | tee "$O/end-status.txt"
