#!/bin/bash
# bds-run.sh <秒> <手順のファイル>: 比べ用の BDS（agent-earthplay-bds・ポート 39405）を起こし、gt-join earthplay で同じ手順を流す。
# 止めるのは stop を送って「Quit correctly」を見届ける。
SECS=$1; STEPS=$2
D=/srv/bulk/work/agent-earthplay-bds
A=/srv/bulk/work/agent-earthplay
cd $D
: > bds.log
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops env HOME=/home/claudeops python3 $D/bdsrun.py $D > /dev/null 2>&1 &
SP=$!
for i in $(seq 1 2400); do grep -q "Server started" bds.log && break; [ -e /proc/$SP ] || break; sleep 0.5; done
sleep 2
( for i in $(seq 1 120); do grep -q "Player Spawned: ${NAME:-Tester}\|Player connected: ${NAME:-Tester}" $D/bds.log && break; sleep 1; done; echo "op ${NAME:-Tester}" >> $D/cmd.txt ) &
KARO_RAKNET=1 KARO_EP_STEPS=$STEPS nice -n 10 $A/gt-join 127.0.0.1:39405 ${NAME:-Tester} $SECS earthplay > $A/run/gt-bds.log 2>&1
echo stop >> $D/cmd.txt
for i in $(seq 1 120); do grep -q "Quit correctly" bds.log && break; sleep 0.5; done
grep -q "Quit correctly" bds.log && echo "BDS: Quit correctly" || echo "BDS: まだ止まっていない（見て）"
wait $SP 2>/dev/null
