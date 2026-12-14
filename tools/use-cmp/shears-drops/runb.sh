#!/bin/bash
# runb.sh <cmdsファイル> <出力ログ>
D=/srv/bulk/work/shears2/bds
sed -i "s/^level-name=.*/level-name=sh2$$/" $D/server.properties
: > $D/bds.log
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops -- python3 $D/bdsrun.py $D &
BP=$!
for i in $(seq 1 600); do grep -q "Server started" $D/bds.log 2>/dev/null && break; sleep 0.5; done
sleep 2
KARO_CMDS="$(cat $1)" KARO_CMD_GAP=${GAP:-250} /srv/bulk/work/gt-join-2670/gt-join-2670 http://127.0.0.1:40051 Alice 1500 cmd > $2 2>&1 &
GP=$!
for i in $(seq 1 1500); do grep -q "> say END" $2 2>/dev/null && break; kill -0 $GP 2>/dev/null || break; sleep 1; done
sleep 3; kill $GP 2>/dev/null
echo stop >> $D/cmd.txt
for i in $(seq 1 60); do kill -0 $BP 2>/dev/null || break; sleep 1; done
