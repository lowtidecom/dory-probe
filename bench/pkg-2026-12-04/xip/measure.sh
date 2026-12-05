#!/bin/bash
# The timing checks for the flash/RAM change, run the same way before and after the reflash.
# Usage: measure.sh OUTDIR WORDS   (WORDS: the probe's LA buffer, 63 K words before, 75 K after)
# DORY: the host; RDORY: a host with la.rs's MAX_RATE_8/16 at 150e6, so la_rates.py can go past the promise.
# Needs the F429 lock held by the caller. Only GP14 (trigger out, wired to nothing on this bench) and nRESET
# are driven beyond the debug port; the LA only reads.
out="$1"; words="$2"; P=D63AAE3CF3F431C4
mkdir -p "$out"
run() { local name="$1"; shift; local t0=$(date +%s.%N); "$DORY" "$@" --probe $P > "$out/$name.log" 2>&1; local rc=$?
        local t1=$(date +%s.%N); echo "rc=$rc wall=$(awk "BEGIN{printf \"%.3f\", $t1 - $t0}")s" >> "$out/$name.log"; echo "$name rc=$rc $(tail -2 "$out/$name.log" | head -1)"; }
run info info
run doctor doctor
for k in 1000 4000 10000 20000 37500; do for i in 1 2 3; do
  run read-$k-$i read 0x08000000 262144 --out "$out/flash-$k.bin" --khz $k --json; done; done
for k in 1000 37500; do for at in 46 47; do run trig-dp-$k-at$at trigger --dp 0 --at $at --khz $k --shots 3; done; done
addr=0x20010000
"$DORY" peek $addr --probe $P --khz 4000 > "$out/peek-value.log" 2>&1
val=$(grep -oE "0x[0-9a-fA-F]{8}" "$out/peek-value.log" | tail -1)
echo "poke value $val (what peek read)" | tee -a "$out/peek-value.log"
for at in 92 93; do run trig-peek-at$at trigger --peek $addr --at $at --khz 4000 --shots 3; done
for at in 105 106; do run trig-poke-at$at trigger --poke $addr=$val --at $at --khz 4000 --shots 3; done
for us in 1 1000 10000 100000; do run t1-$us trigger --after-reset $us --shots 3; done
for b in 115200 9600; do run uart-pd8-$b bus uart PD8 --text 'U\x55hello\n' --baud $b --allow PD8; done
PLAN="8:25e6,8:50e6,8:75e6,8:150e6,16:12.5e6,16:25e6,16:50e6,16:150e6" REPS=3 WORDS=$words \
  python3 "$(dirname "$0")/la_rates.py" "$RDORY" $P "$out/la-rates" > "$out/la-rates.log" 2>&1
echo "la-rates rc=$?"; tail -30 "$out/la-rates.log"
rm -f "$out"/flash-*.bin "$out"/la-rates/*.bin "$out"/la-rates/flash.bin
