#!/bin/bash
# run-kds.sh <tag> <bin> <cmdsfile> [secs]  KDS（ポート 40663）を新しい平らなワールドで起こし、偽クライアントで流す
K=/srv/bulk/work/fence1573-cmp; TAG=$1; BIN=$2; CMDS=$3; SECS=${4:-600}; ROOT=$K/root-$TAG
W=$K/w-$TAG; rm -rf $W $ROOT; mkdir -p $W $ROOT
printf "allow-cheats=true\ndefault-player-permission-level=operator\ngamemode=survival\ndifficulty=easy\n" > $ROOT/server.properties
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops --unit=fence1573-kds-$TAG env KARO_LOG_STYLE=karo KARO_LOG_REPEAT=0 KARO_ROOT=$ROOT KARO_PORT=40663 KARO_UDP_PORT=40664 KARO_ALLOW_ANON=1 KARO_OFFLINE=1 KARO_WORLDGEN=0 KARO_WORLD=$W timeout -s INT $((SECS+120)) $BIN > $K/kds-$TAG.srv.log 2>&1 &
SP=$!
for i in $(seq 1 900); do ss -ltn | grep -q ":40663 " && break; kill -0 $SP 2>/dev/null || break; sleep 0.5; done
sleep 3
KARO_CMDS_FILE=$CMDS KARO_CMD_GAP=${GAP:-250} KARO_SND_DATA=1 timeout $((SECS+60)) /srv/bulk/work/gt-join-2670/gt-join-2670 http://127.0.0.1:40663 Alice $SECS cmd > $K/out-kds-$TAG.log 2>&1
sudo systemctl stop fence1573-kds-$TAG.scope 2>/dev/null; wait $SP 2>/dev/null
echo done
