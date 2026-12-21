#!/bin/bash
# drive.sh <cmdfile> <trials>: 場を作り、シュルカーを出して下を外し、行き先を querytarget で聞く
C=$1; N=$2
s(){ echo "$1" >> $C; }
[ -n "$NOBUILD" ] || while read -r l; do s "$l"; sleep 0.3; done < build.txt
sleep 3
for i in $(seq 1 $N); do
  s "kill @e[type=shulker]"; sleep 0.5
  s "kill @e[type=item]"
  s "setblock 8 9 8 stone"; sleep 0.5
  s "summon shulker 8 10 8"; sleep 2
  s "querytarget @e[type=shulker]"; sleep 0.5
  s "setblock 8 9 8 glass"; sleep ${WAIT:-4}
  s "say TRIAL $i"
  s "querytarget @e[type=shulker]"; sleep 0.5
done
