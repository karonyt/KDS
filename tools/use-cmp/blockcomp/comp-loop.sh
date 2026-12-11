#!/bin/bash
# BDS が落ちたら、落ちた種類を飛ばして次から続ける
P=/srv/bulk/work/s4pd; J=$P/bds/development_behavior_packs/BlockCompProbe/scripts/main.js; S=/srv/claude-ops/workspace/repos/karo-server/tools/use-cmp/blockcomp/BlockCompProbe/scripts/main.js
start="mc:placed_veg_shungiku_ohitashi"; crashed="$start"; n=3
grep -a "CPR " $P/out/comp2-bds/bds.log | sed 's/.*CPR //' > $P/out/comp-bds.lines
while :; do
  sed "s/^const START = .*/const START = \"$start\";/" $S > $J
  (cd $P && WBP=$P/wbp4c.json BOOT_WAIT=40 ./pd-bds.sh comp$n Pdb:420:- >/dev/null 2>&1)
  L=$P/out/comp$n-bds/bds.log
  grep -a "CPR " $L | sed 's/.*CPR //' >> $P/out/comp-bds.lines
  if grep -aq "CPROBE end" $L; then echo "end crashed=$crashed"; break; fi
  last=$(grep -a "CPTRY" $L | tail -1 | sed 's/.*CPTRY //')
  [ -z "$last" ] && { echo "no progress"; break; }
  crashed="$crashed $last"; start="$last"; n=$((n+1))
  [ $n -gt 12 ] && { echo "too many"; break; }
done
