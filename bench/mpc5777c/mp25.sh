#!/bin/bash
# MP25 (G8765, coordinator 2026-12-07): Dory's auto clock under an MPU table that refuses the clock check's PLLDIG
# read (m77-etpu's devb_etpu_safe held the DEVB off auto-clock commands 12:45-13:05; G8082 on devb_blink before it).
# The ask: `reset` and `status` should fall back to 1000 kHz with a notice rather than fail.
# What the code says before this run (host 56455be): `reset` and `status` connect with no clock check at all
# (connect_with(ctx, false), since 2026-12-06), so no PLLDIG read; every other command's check, if it fails, warns
# "TCK check failed (...); going on at 1000 kHz unchecked" and goes on.
# Image: dulse dev's devb_crc (W9341: no SIU_SYSDIV, SIU_PCSIFR or PLLDIG in its table), loaded at a fixed 6000 kHz.
# Pre-registered, every command after the load with no --khz (auto):
#  - status: rc 0, OSR 0x201, no warning;
#  - nexus read 0x40000000 8 (checks the clock): the TCK-check warning naming a bus error, then the read, rc 0;
#  - pcfifo (checks too): the same warning, then the PCs, rc 0;
#  - reset: rc 0, "reset, running", stock back (status OSR 0x201).
# If status or reset fails, the coordinator's report holds against this host and the fallback gets built.
# Usage: mp25.sh DORY OUTDIR CRC.bin
D=$1; O=$2; BIN=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
mkdir -p "$O"
ex() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" $P 2>&1; echo "(rc $?)"; } | tee "$O/$n.txt"; }
ex 0-rh e200 reset --halt --khz 6000
ex 1-load e200 run-ram "$BIN" --at 0x40000000 --khz 6000
sleep 1
ex 2-status e200 status
ex 3-read e200 nexus read 0x40000000 8
ex 4-pcfifo e200 pcfifo
ex 5-status e200 status
ex 6-reset e200 reset
sleep 1
ex 7-status e200 status
ex 8-audit e200 audit --model "$HOME/dulse-hw-n25" --block FCCU
