#!/bin/bash
# local driver: one lockrun per chunk, the next --from read from the chunk's own last line
S=/c/Users/c_ofl/AppData/Local/Temp/claude/s/610306010739/scratchpad
from="${1:-}"
for c in $(seq ${2:-1} 8); do
  bash $S/lockrun.sh SV43-c$c "bash ~/sv43.sh $c $from" > $S/sv43-c$c.log 2>&1
  rc=$?
  [ $rc = 9 ] && { echo "chunk $c: lock busy"; exit 9; }
  grep -q "(rc 1)" $S/sv43-c$c.log && grep -q "kind\|stopped" $S/sv43-c$c.log && grep -q "Core0 stopped" $S/sv43-c$c.log && { echo "chunk $c: core stopped"; exit 1; }
  from=$(grep -o "next chunk: --from [A-Za-z0-9_]*" $S/sv43-c$c.log | tail -1 | awk '{print $4}')
  echo "chunk $c done rc $rc, next '$from'"
  [ -z "$from" ] && exit 0
done
