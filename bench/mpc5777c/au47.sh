#!/bin/bash
# AU47 (N list 47, coordinator): Dory's audit on M's dulse dev 474c4fee model (CSE/EBI halt gates and the two-bit
# IGF gate in the model). ~/dulse-hw-n47 is 474c4fee's hw/docs/mpc5777c and hw/mpc5777c.protocols.toml with the SVD
# at its pin (f374af8, as n45). Read-only on stock, Core0 running, no reset; one attach a command.
# Pre-registered 2026-12-08, before the run:
#  - H: with n47, `name_gates_used` is [] in all 3 attaches (every halted block's gate is from the model, none from
#    the SIU field's name).
#  - recorded, not judged: the same audit with n45 (dev 2a231523) once, for its name_gates_used and halted list.
#  - every command rc 0 or 1 (1: rules failed on stock, as the audit does on stock).
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/au47-n47; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.json" "$O" $n); { timeout 300 $D "$@" $P --json 2>&1; echo "(rc $?)"; } > $f; }
for a in 1 2 3; do
  ex e200 audit --model ~/dulse-hw-n47
done
ex e200 audit --model ~/dulse-hw-n45
for f in $O/*.json; do echo "== $f"; grep -o '"name_gates_used":[^]]*]' $f; tail -1 $f; done
