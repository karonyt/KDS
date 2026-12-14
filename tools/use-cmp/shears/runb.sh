#!/bin/bash
D=/srv/bulk/work/shears-bds; TAG=$1
sed -i "s/^level-name=.*/level-name=sh-$TAG/" $D/server.properties
: > $D/bds.log
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops -- python3 $D/bdsrun.py $D &
BP=$!
for i in $(seq 1 600); do grep -q "Server started" $D/bds.log 2>/dev/null && break; sleep 0.5; done
sleep 2
KARO_CMDS="$(cat ${CMDS:-/srv/bulk/work/shears-cmp/cmds.txt})" KARO_CMD_GAP=300 timeout 700 ${GTJ:-/srv/bulk/work/elytra-dur/gtj} http://127.0.0.1:40041 Alice 600 cmd > /srv/bulk/work/shears-cmp/bds-$TAG.log 2>&1
echo stop >> $D/cmd.txt
for i in $(seq 1 60); do kill -0 $BP 2>/dev/null || break; sleep 1; done
