#!/bin/bash
# runb.sh <印>: BDS 1.26.70.3 を新しいワールド armor-<印> で起こし、KaroArmorTest の場面を流す（印は毎回新しくする）
D=/srv/bulk/work/armor-1595; B=$D/bds; TAG=$1
mkdir -p $B/development_behavior_packs/KaroArmorTest
rsync -a --delete $D/packs/KaroArmorTest/ $B/development_behavior_packs/KaroArmorTest/
sed -i "s/^level-name=.*/level-name=armor-$TAG/" $B/server.properties
mkdir -p $B/worlds/armor-$TAG
# Beta API の実験（gametest）を入れた level.dat（mkexp.py で作った）
cp $D/level-exp.dat $B/worlds/armor-$TAG/level.dat
echo '[{"pack_id":"8a1c2e3f-1595-4c2d-9e00-00000000a001","version":[1,0,0]}]' > $B/worlds/armor-$TAG/world_behavior_packs.json
: > $B/bds.log
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops --unit=armor1595-bds-$TAG python3 $B/bdsrun.py $B &
for i in $(seq 1 600); do grep -q "Server started" $B/bds.log 2>/dev/null && break; sleep 0.5; done
sleep 2
KARO_CMDS="$(python3 -c 'print("|".join(["say w","say w","say w","!respawn"]*80))')" KARO_CMD_GAP=400 timeout 200 $D/gtj http://127.0.0.1:41001 Alice ${SECS:-130} cmd > $D/bds-bot-$TAG.log 2>&1
echo stop >> $B/cmd.txt
for i in $(seq 1 60); do systemctl is-active -q armor1595-bds-$TAG.scope || break; sleep 1; done
grep -a "ARMOR\|rror" $B/bds.log | head -150
