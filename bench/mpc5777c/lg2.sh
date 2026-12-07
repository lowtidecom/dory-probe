#!/bin/bash
# lockstep-guard.md run 2. Usage: lg2.sh DORY OUTDIR
D=$1
O=$2
B=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  timeout 60 "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  echo "$n $name rc=$rc $(jq -c '.result.words // .error.kind // empty' "$f" 2>/dev/null)"
}
fccu() {
  run $1-op10 e200 poke 0xc3f80000 0xa
  run $1-ncf e200 peek 0xc3f80080 2
  run $1-irq e200 peek 0xc3f800e0
}
for c in s n h b c; do
  for k in 1 2 3; do
    t=$c$k
    run $t-rh e200 reset --halt
    run $t-run e200 run-ram $B/lg-p46.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e388 --seconds 5 --swt-off
    run $t-blk e200 peek 0x4007e800 20
    fccu $t-pre
    case $c in
      s) run $t-X e200 status --cpu 1 ;;
      n) for a in 0xC3F909D4 0xC3F80054 0xC3F80098 0xC3F800A8 0xC3F80100 0xC3F80110; do run $t-X e200 nexus read $a 4; done ;;
      h) run $t-X e200 halt --cpu 1 ;;
      b) run $t-X e200 halt --both ;;
      c) run $t-X e200 clear --cpu 1 ;;
    esac
    fccu $t-post
    run $t-c1 e200 peek 0x4007fc00
    run $t-c2 e200 peek 0x4007fc00
    run $t-rst e200 reset
  done
done
sleep 1
run stock e200 status
