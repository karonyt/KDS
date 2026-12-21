#!/bin/bash
# runb.sh <tag> <world> <cmdsfile> [secs]  BDS（pigtrap-layer/bds）をそのワールドで起こし、cmd モードで流す。out-b-<tag>.log
D=/srv/bulk/work/pigtrap-layer/bds; P=/srv/bulk/work/pigtrap-layer; TAG=$1; WN=$2; CMDS=$3; SECS=${4:-120}
cd $D
sed -i "s/^level-name=.*/level-name=$WN/" server.properties
: > bds.log
for i in $(seq 1 90); do ss -tan | grep -q ":40331 " || break; sleep 1; done
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops -- python3 $P/bdsrun.py $D &
BP=$!
for i in $(seq 1 600); do grep -q "Server started" bds.log 2>/dev/null && break; sleep 0.5; done
for i in $(seq 1 120); do ss -ltn | grep -q ":40331 " && break; sleep 1; done; sleep 2
KARO_CMDS_FILE=$CMDS KARO_CMD_GAP=${GAP:-1000} KARO_SND_DATA=1 KARO_ENT_FINE=${FINE:-} timeout $((SECS+60)) /srv/bulk/work/pigtrap-layer/bin/gtj http://127.0.0.1:40331 Alice $SECS cmd > $P/out-b-$TAG.log 2>&1
echo stop >> $D/cmd.txt
for i in $(seq 1 60); do kill -0 $BP 2>/dev/null || break; sleep 1; done
kill -0 $BP 2>/dev/null && echo "BDS まだ" || echo "BDS 停止"
cp bds.log $P/bds-$TAG.log
