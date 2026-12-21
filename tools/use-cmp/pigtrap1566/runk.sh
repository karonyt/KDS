#!/bin/bash
# runk.sh <tag> <bin> <元のワールド base-xx> <cmdsfile> [secs]  KDS をワールドの写しで起こし cmd モードで流す。出力 out-k-<tag>.log・k-<tag>.srv.log
P=/srv/bulk/work/pigtrap-layer; TAG=$1; BIN=$2; SRC=$3; CMDS=$4; SECS=${5:-150}
W=$P/w-k-$TAG; mkdir -p $W; cp -r $P/$SRC/. $W/
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops --unit=pl-kds-$TAG env KARO_LOG_STYLE=karo KARO_LOG_REPEAT=0 KARO_KDS_LOG=1 KARO_ROOT=$P/kroot KARO_PORT=40363 KARO_UDP_PORT=40364 KARO_ALLOW_ANON=1 KARO_OFFLINE=1 KARO_WORLDGEN=0 KARO_WORLD=$W ${EXTRA_ENV} timeout -s INT $((SECS+120)) $BIN > $P/k-$TAG.srv.log 2>&1 &
SP=$!
for i in $(seq 1 900); do ss -ltn | grep -q ":40363 " && break; kill -0 $SP 2>/dev/null || break; sleep 0.5; done
sleep 3
KARO_CMDS_FILE=$CMDS KARO_CMD_GAP=${GAP:-1000} KARO_SND_DATA=1 KARO_ENT_FINE=${FINE:-} timeout $((SECS+60)) /srv/bulk/work/pigtrap-layer/bin/gtj http://127.0.0.1:40363 Alice $SECS cmd > $P/out-k-$TAG.log 2>&1
sudo systemctl stop pl-kds-$TAG.scope 2>/dev/null; wait $SP 2>/dev/null
echo done
