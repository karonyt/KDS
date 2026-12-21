#!/bin/bash
# run.sh <tag> <cmdsfile> [secs]  BDS を新しい名前のワールドで起こし、cmd モードで流す。出力は out-<tag>.log
D=/srv/bulk/work/wallzp-bds; TAG=$1; CMDS=$2; SECS=${3:-600}
cd $D
sed -i "s/^level-name=.*/level-name=wz-$TAG/" server.properties
: > bds.log
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops -- python3 $D/bdsrun.py $D &
BP=$!
for i in $(seq 1 600); do grep -q "Server started" bds.log 2>/dev/null && break; sleep 0.5; done
sleep 2
KARO_CMDS_FILE=$CMDS KARO_CMD_GAP=${GAP:-250} KARO_SND_DATA=1 timeout $((SECS+60)) /srv/bulk/work/gt-join-2670/gt-join-2670 http://127.0.0.1:40231 Alice $SECS cmd > $D/out-$TAG.log 2>&1
echo stop >> $D/cmd.txt
for i in $(seq 1 60); do kill -0 $BP 2>/dev/null || break; sleep 1; done
kill -0 $BP 2>/dev/null && echo "BDS まだ" || echo "BDS 停止"
cp bds.log bds-$TAG.log
