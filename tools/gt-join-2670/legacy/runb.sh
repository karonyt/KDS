#!/bin/bash
# runb.sh <印> [秒]: BDS 1.26.70.3 を新しいワールドで起こし、gtj-legacy の legacy モードを流す
SP=${LEGACY_WORK:-/srv/bulk/work/legacy-inv}
B=${BDS:-$SP/bds}; TAG=$1; SECS=${2:-60}
sed -i "s/^level-name=.*/level-name=legacy-$TAG/" $B/server.properties
: > $B/bds.log
python3 $B/bdsrun.py $B &
BP=$!
for i in $(seq 1 600); do grep -q "Server started" $B/bds.log 2>/dev/null && break; sleep 0.5; done
sleep 2
timeout $((SECS+40)) $SP/gtj-legacy http://127.0.0.1:39671 Alice $SECS legacy > $SP/bds-$TAG.log 2>&1
echo stop >> $B/cmd.txt
for i in $(seq 1 60); do kill -0 $BP 2>/dev/null || break; sleep 1; done
grep -a "^LG " $SP/bds-$TAG.log
