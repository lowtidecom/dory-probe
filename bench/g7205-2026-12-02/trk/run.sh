#!/bin/bash
# G7205 on the TRK-MPC560xB (1C3EB85637B5D9F5): dory flash crc from a core an earlier command left halted, then from
# a running one; both must give the CRC dory flash checked (the file's CRC-32). Backup read twice first, DFlash sector 1
# (0x00804000, blank) written and erased back, everything read back equal, the e200 reset running at the end.
# Never the shadow sector, TestFlash, censorship, passwords or the BAM. Stops if the chain shows only the OnCE TAP.
cd "$(dirname "$0")"
L=/c/h/locks/trk-mpc5606b.lock
P=1C3EB85637B5D9F5
B=./dory-branch.exe
CF=2bbe3733779daae022663dacc2285b0355501ca375a0d5d7208c10da50ee9723
DF=899f5a0e730f7d603f9d24cab46e9bf6357746cd877f6113d1f4810d77c13544
LOG=log.txt

for k in $(seq 1 80); do
  [ -e "$L" ] || break
  [ "$k" = 1 ] && echo "$(date -Iseconds) lock held: $(cat $L 2>/dev/null); waiting" | tee -a $LOG
  sleep 30
done
if ! ( set -C; echo "dory-g7205 $(date -Iseconds) pid $$" > "$L" ) 2>/dev/null; then
  echo "LOCK FAILED: $(cat $L 2>/dev/null)" | tee -a $LOG; exit 1
fi
trap 'rm -f "$L"' EXIT
date -Iseconds >> $LOG

run() { echo "\$ $*" >> $LOG; "$@" --probe $P >> $LOG 2>&1; local r=$?; echo "exit $r" >> $LOG; return $r; }
stop() { echo "STOPPED: $*" | tee -a $LOG; exit 2; }
# put sector 1 back (blank) and reset running, whatever stopped the run
putback() { run $B flash erase 0x00804000; run $B flash verify blank16k.bin 0x00804000; run $B e200 reset; }

run $B scan --jtag-only
grep -q '0x06a4401d' $LOG || stop "the chain doesn't show the JTAGC 0x06a4401d (only the OnCE TAP?): nothing written"

run $B e200 read 0x0 0x100000 --out cflash.1.bin || stop "backup read"
run $B e200 read 0x0 0x100000 --out cflash.2.bin || stop "backup read"
run $B e200 read 0x800000 0x10000 --out dflash.1.bin || stop "backup read"
run $B e200 read 0x800000 0x10000 --out dflash.2.bin || stop "backup read"
sha256sum cflash.1.bin cflash.2.bin dflash.1.bin dflash.2.bin >> $LOG
for f in cflash.1.bin cflash.2.bin; do [ "$(sha256sum < $f | cut -c1-64)" = "$CF" ] || stop "$f isn't the 2026-11 backup"; done
for f in dflash.1.bin dflash.2.bin; do [ "$(sha256sum < $f | cut -c1-64)" = "$DF" ] || stop "$f isn't the 2026-11 backup"; done
echo "backup: both reads equal, and equal to the 2026-11 sha256s" >> $LOG
dd if=dflash.1.bin of=blank16k.bin bs=16384 skip=1 count=1 2>/dev/null
python -c "import sys; sys.exit(0 if all(b == 0xFF for b in open('blank16k.bin','rb').read()) else 1)" || stop "sector 1 isn't blank"
echo "test16k.bin CRC-32 (what dory flash checks the sector against): $(python -c "import zlib; print(hex(zlib.crc32(open('test16k.bin','rb').read())))")" >> $LOG

run $B flash test16k.bin 0x00804000 || { putback; stop "write"; }
run $B e200 status
echo "== crc on the core the write left halted" >> $LOG
run $B flash crc 16384 --at 0x00804000 --file test16k.bin --json || { putback; stop "crc, halted"; }
run $B e200 reset
run $B e200 status
echo "== crc on a running core" >> $LOG
run $B flash crc 16384 --at 0x00804000 --file test16k.bin --json --reset-after || { putback; stop "crc, running"; }
run $B e200 status

putback
run $B e200 read 0x0 0x100000 --out cflash.after.bin
run $B e200 read 0x800000 0x10000 --out dflash.after.bin
sha256sum cflash.after.bin dflash.after.bin >> $LOG
[ "$(sha256sum < cflash.after.bin | cut -c1-64)" = "$CF" ] && [ "$(sha256sum < dflash.after.bin | cut -c1-64)" = "$DF" ] && echo "after: both equal to the backup" >> $LOG || echo "AFTER: NOT EQUAL TO THE BACKUP" | tee -a $LOG
run $B e200 reset
run $B e200 status
run $B scan --jtag-only
date -Iseconds >> $LOG
echo done | tee -a $LOG
