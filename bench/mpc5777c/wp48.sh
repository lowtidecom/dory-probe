#!/bin/bash
# WP48 (N list 45, G9402): does `safety --watch` now poll at --interval-ms? Stock, read-only (safety's usual OP3/OP10).
# Pre-registered: a DEVB poll reads in ~100-130 ms. At --interval-ms 300 a poll every 295-310 ms (the old pacing
# would give ~400-430, read + 300); at 100 the reads are longer than the interval, so back to back (~read ms) and
# the end line says so. 0 failed polls, no change lines on stock, rc 0.
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/wp48-n45; mkdir -p $O
for ms in 300 100; do
  { echo "\$ dory e200 safety --watch --interval-ms $ms --seconds 6"; timeout 60 $D e200 safety --watch --interval-ms $ms --seconds 6 $P 2>&1 | tail -4; echo "(rc ${PIPESTATUS[0]})"; } > $O/w$ms.txt
done
{ echo "\$ dory e200 status"; $D e200 status $P 2>&1; echo "(rc $?)"; } > $O/status.txt
cat $O/*.txt
