#!/bin/bash
# After the G7207/G7208 fixes: ours (x32), ours at --vdd 2000 (the x8 routine) and ST's FLM (Keil.STM32F4xx_DFP 3.1.1,
# ref_docs, not committed) on one board, the same sectors, one hold.
# usage: bench_stflm.sh f429|f407
# Never option bytes (no _OPT FLM is used or even extracted). Backs up the whole flash and puts it back at the end.
set -u
D=C:/dwt/dory-flash-parts/host/target/release/dory.exe
ST=C:/dev/dulselang/ref_docs/keil-stm32f4xx-dfp-3.1.1/flm
case $1 in
  f429) P=D63AAE3CF3F431C4; LOCK=C:/h/locks/nucleo-f429.lock; SIZE=0x200000; STFLM=$ST/STM32F4xx_2048.FLM
        REGIONS="0x08008000:32768 0x080E0000:131072 0x08100000:16384"; USUAL="" ;;
  f407) P=D862B9E03D302176; LOCK=C:/h/locks/stm32f407-custom.lock; SIZE=0x100000; STFLM=$ST/STM32F4xx_1024.FLM
        REGIONS="0x08010000:65536 0x080E0000:131072"; USUAL=C:/dev/dulselang/dulse-bench/results/f407-errata-2026-12/probe/blink.bin ;;
  *) echo "f429 or f407"; exit 2 ;;
esac
OUT=C:/dwt/dory-flash-parts/bench/flm-fixes-2026-12-02/$1
mkdir -p $OUT/json
cd $OUT
if ! ( set -C; echo "dory-flash-parts session $(date -Iseconds): G7207/G7208 fixes: ours x32, ours x8, ST, backup/restore, ~6 min" > $LOCK ) 2>/dev/null; then
  echo "LOCK HELD: $(cat $LOCK)"; exit 1
fi
trap 'rm -f $LOCK' EXIT
n=0
run() { echo "\$ dory $*" | tee -a log.txt; ( time $D "$@" --probe $P ) >> log.txt 2>&1; local rc=$?; echo "exit $rc" >> log.txt; return $rc; }
# j TAG args..: the same, with --json kept in json/NN-TAG.json
j() { local tag=$1; shift; n=$((n+1)); local f=json/$(printf %02d $n)-$tag.json; echo "\$ dory $* --json  > $f" | tee -a log.txt; $D "$@" --probe $P --json > $f 2>> log.txt; local rc=$?; echo "exit $rc" >> log.txt; return $rc; }
date -Iseconds | tee -a log.txt
run check --samples 0
run read 0x08000000 $SIZE --out backup.bin
run read 0x08000000 $SIZE --out backup2.bin
sha256sum backup.bin backup2.bin | tee -a log.txt
if ! cmp backup.bin backup2.bin; then echo "BACKUP READS DIFFER: stopping, nothing written" | tee -a log.txt; exit 1; fi
[ -n "$USUAL" ] && run flash verify $USUAL 0x08000000
abort=0
for who in ours oursx8 st; do
  case $who in st) R="--routine $STFLM" ;; oursx8) R="--vdd 2000" ;; *) R="" ;; esac
  for reg in $REGIONS; do
    a=${reg%%:*}; len=${reg##*:}
    python -c "import random; random.seed(1+$len); open('a-$len.bin','wb').write(bytes(random.randrange(256) for _ in range($len)))"
    python -c "import random; random.seed(2+$len); open('b-$len.bin','wb').write(bytes(random.randrange(256) for _ in range($len)))"
    python -c "open('ff-$len.bin','wb').write(b'\xff'*$len)"
    # erase the region's sectors (their first addresses come from a plan)
    $D flash plan ff-$len.bin $a --probe $P --json $R > plan.json 2>>log.txt || { echo "PLAN FAILED $who $a" | tee -a log.txt; abort=1; break 2; }
    sects=$(python -c "import json; print(' '.join(s['addr'] for s in json.load(open('plan.json'))['result']['plan']['sectors']))")
    j $who-$a-erase flash erase $sects $R || { echo "FAILED: $who erase $a" | tee -a log.txt; abort=1; break 2; }
    j $who-$a-prog flash a-$len.bin $a $R || { echo "FAILED: $who program $a" | tee -a log.txt; abort=1; break 2; }
    j $who-$a-same flash a-$len.bin $a $R || { abort=1; break 2; }
    j $who-$a-change flash b-$len.bin $a $R || { abort=1; break 2; }
    j $who-$a-verify flash verify b-$len.bin $a $R || { abort=1; break 2; }
    run read $a $len --out back-$who-$a.bin
    cmp b-$len.bin back-$who-$a.bin && echo "$who $a: read back equal" | tee -a log.txt || echo "$who $a: READ BACK DIFFERS" | tee -a log.txt
    j $who-$a-blank flash ff-$len.bin $a $R || { abort=1; break 2; }
    run read $a $len --out blank-$who-$a.bin
    cmp ff-$len.bin blank-$who-$a.bin && echo "$who $a: blank" | tee -a log.txt || echo "$who $a: NOT BLANK" | tee -a log.txt
  done
done
[ $abort = 1 ] && echo "ABORTED the comparison; restoring" | tee -a log.txt
# put it back with our routine, then compare the whole flash
run flash backup.bin 0x08000000
run read 0x08000000 $SIZE --out after.bin
sha256sum backup.bin after.bin | tee -a log.txt
cmp backup.bin after.bin && echo "RESTORED: after.bin == backup.bin" | tee -a log.txt || echo "NOT RESTORED: after.bin differs" | tee -a log.txt
[ -n "$USUAL" ] && run flash verify $USUAL 0x08000000
run reset
run check --samples 0
date -Iseconds | tee -a log.txt
