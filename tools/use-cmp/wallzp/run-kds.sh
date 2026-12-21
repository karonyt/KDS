#!/bin/bash
# runk.sh <tag> <bin> <cmdsfile> [secs]  KDS を新しいワールドで起こし cmd モードで流す。出力 out-<tag>.log
K=/srv/bulk/work/wallzp-kds; TAG=$1; BIN=$2; CMDS=$3; SECS=${4:-600}; ROOT=$K/root
W=$K/w-$TAG; mkdir -p $W
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops --unit=wz-kds-$TAG env KARO_LOG_STYLE=karo KARO_LOG_REPEAT=0 KARO_ROOT=$ROOT KARO_PORT=40263 KARO_UDP_PORT=40264 KARO_ALLOW_ANON=1 KARO_OFFLINE=1 KARO_WORLDGEN=0 KARO_WORLD=$W timeout -s INT $((SECS+120)) $BIN > $K/$TAG.srv.log 2>&1 &
SP=$!
for i in $(seq 1 900); do ss -ltn | grep -q ":40263 " && break; kill -0 $SP 2>/dev/null || break; sleep 0.5; done
sleep 3
KARO_CMDS_FILE=$CMDS KARO_CMD_GAP=${GAP:-250} KARO_SND_DATA=1 timeout $((SECS+60)) /srv/bulk/work/gt-join-2670/gt-join-2670 http://127.0.0.1:40263 Alice $SECS cmd > $K/out-$TAG.log 2>&1
sudo systemctl stop wz-kds-$TAG.scope 2>/dev/null; wait $SP 2>/dev/null
echo done
