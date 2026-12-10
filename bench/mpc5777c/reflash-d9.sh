# The MPC Dory's reflash as run on bench-d9 2026-12-07 (dory-n7, firmware 2b756e6); paths and builds are from then.
# Swap in the current host build and .uf2 (scripts/reflash.ps1 is the Windows way).
set -x
D=~/dory-n7/host/target/release/dory
PT=~/rp2350/bin/picotool
$D info --probe 1C3EB85637B5D9F5 --json | head -c 600; echo
$D bootsel --probe 1C3EB85637B5D9F5 --json; echo
for i in $(seq 1 20); do $PT info --ser 1C3EB85637B5D9F5 >/dev/null 2>&1 && break; sleep 0.5; done
$PT info --ser 1C3EB85637B5D9F5
$PT load -v -x ~/dory-n7/dory_on_pico2.2b756e6.uf2 --ser 1C3EB85637B5D9F5
for i in $(seq 1 20); do $D info --probe 1C3EB85637B5D9F5 --json > /tmp/n7-info.json 2>&1 && break; sleep 0.5; done
cat /tmp/n7-info.json | head -c 600; echo
$D e200 status --probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000 --json | head -c 400; echo
