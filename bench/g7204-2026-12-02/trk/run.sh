#!/bin/bash
# G7204 on the TRK-MPC560xB (1C3EB85637B5D9F5): dory flash from parts/mpc5606b.toml's [flash].
# Backup with master's dory (ece8324) read twice and checked against the 2026-11 sha256s, DFlash sector 1
# (0x00804000) written and erased with the branch's dory flash, everything read back equal, the e200 reset running.
# Never the shadow sector, TestFlash, censorship, passwords or the BAM. Stops if the chain shows only the OnCE TAP.
cd "$(dirname "$0")"
L=/c/h/locks/trk-mpc5606b.lock
P=1C3EB85637B5D9F5
M=./dory-master.exe
B=./dory-branch.exe
CF=2bbe3733779daae022663dacc2285b0355501ca375a0d5d7208c10da50ee9723
DF=899f5a0e730f7d603f9d24cab46e9bf6357746cd877f6113d1f4810d77c13544
LOG=log.txt

# wait for the lock (W9/W10 may hold it), up to 40 minutes, then take it with set -C
for k in $(seq 1 80); do
  [ -e "$L" ] || break
  [ "$k" = 1 ] && echo "$(date -Iseconds) lock held: $(cat $L 2>/dev/null); waiting" | tee -a $LOG
  sleep 30
done
if ! ( set -C; echo "dory-g7204 $(date -Iseconds) pid $$" > "$L" ) 2>/dev/null; then
  echo "LOCK FAILED: $(cat $L 2>/dev/null)" | tee -a $LOG; exit 1
fi
trap 'rm -f "$L"' EXIT
date -Iseconds >> $LOG

run() { echo "\$ $*" >> $LOG; "$@" --probe $P >> $LOG 2>&1; local r=$?; echo "exit $r" >> $LOG; return $r; }
stop() { echo "STOPPED: $*" | tee -a $LOG; exit 2; }

run $M scan --jtag-only
grep -q '0x06a4401d' $LOG || stop "the chain doesn't show the JTAGC 0x06a4401d (only the OnCE TAP?): nothing written"

run $M e200 read 0x0 0x100000 --out cflash.1.bin || stop "backup read"
run $M e200 read 0x0 0x100000 --out cflash.2.bin || stop "backup read"
run $M e200 read 0x800000 0x10000 --out dflash.1.bin || stop "backup read"
run $M e200 read 0x800000 0x10000 --out dflash.2.bin || stop "backup read"
sha256sum cflash.1.bin cflash.2.bin dflash.1.bin dflash.2.bin >> $LOG
for f in cflash.1.bin cflash.2.bin; do [ "$(sha256sum < $f | cut -c1-64)" = "$CF" ] || stop "$f isn't the 2026-11 backup"; done
for f in dflash.1.bin dflash.2.bin; do [ "$(sha256sum < $f | cut -c1-64)" = "$DF" ] || stop "$f isn't the 2026-11 backup"; done
echo "backup: both reads equal, and equal to the 2026-11 sha256s" >> $LOG

# sector 1 as it is now (blank in the backup: then it is erased back with dory flash erase)
dd if=dflash.1.bin of=dflash-s1.bin bs=16384 skip=1 count=1 2>/dev/null
blank=$(python -c "import sys; print(int(all(b == 0xFF for b in open('dflash-s1.bin','rb').read())))")
echo "sector 1 blank before: $blank" >> $LOG

run $B flash test16k.bin 0x00804000 || stop "write"
run $B flash verify test16k.bin 0x00804000 || stop "verify"
run $B flash crc 16384 --at 0x00804000 --file test16k.bin || stop "crc"
run $B flash test16k.bin 0x00804000 || stop "write again"
if [ "$blank" = 1 ]; then
  run $B flash erase 0x00804000 || stop "erase"
else
  run $B flash dflash-s1.bin 0x00804000 || stop "restore"
fi
run $B flash verify dflash-s1.bin 0x00804000 || stop "verify the old contents"

run $M e200 read 0x0 0x100000 --out cflash.after.bin
run $M e200 read 0x800000 0x10000 --out dflash.after.bin
sha256sum cflash.after.bin dflash.after.bin >> $LOG
[ "$(sha256sum < cflash.after.bin | cut -c1-64)" = "$CF" ] && [ "$(sha256sum < dflash.after.bin | cut -c1-64)" = "$DF" ] && echo "after: both equal to the backup" >> $LOG || echo "AFTER: NOT EQUAL TO THE BACKUP" | tee -a $LOG

# the part's reads through dory check (one halt for the reads, resumed), then the part reset running
run $B check
run $M e200 reset
run $M scan --jtag-only
date -Iseconds >> $LOG
echo done | tee -a $LOG
