#!/bin/bash
# runb.sh <印>: 手元の BDS 1.26.70.3 を新しいワールド dur-<印> で起こし、gtj で cases.txt を流す
D=/srv/bulk/work/elytra-dur; B=$D/bds; TAG=$1
sed -i "s/^level-name=.*/level-name=dur-$TAG/" $B/server.properties
: > $B/bds.log
if [ -n "$WBP" ]; then mkdir -p $B/worlds/dur-$TAG; echo "$WBP" > $B/worlds/dur-$TAG/world_behavior_packs.json; fi
python3 $B/bdsrun.py $B &
BP=$!
for i in $(seq 1 600); do grep -q "Server started" $B/bds.log 2>/dev/null && break; sleep 0.5; done
sleep 2
KARO_CMDS="$(cat ${CASES:-$D/cases.txt})" KARO_CMD_GAP=400 timeout ${TO:-150} $D/gtj http://127.0.0.1:39981 Alice ${SECS:-75} cmd > $D/bds-bot-$TAG.log 2>&1
echo stop >> $B/cmd.txt
for i in $(seq 1 60); do kill -0 $BP 2>/dev/null || break; sleep 1; done
grep -a "CASE_\|持ち物の返事\|ホットバー\|動かす" $D/bds-bot-$TAG.log | head -80
