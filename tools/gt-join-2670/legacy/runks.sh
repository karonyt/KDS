#!/bin/bash
# runks.sh <bin> <印> [秒]: KDS をスクリプトつき（packs/InvSync）で起こし、gtj-legacy の legacy モードを流す
SP=${LEGACY_WORK:-/srv/bulk/work/legacy-inv}
BIN=$1; TAG=$2; SECS=${3:-60}
R=$SP/run-$TAG
rm -rf $R; mkdir -p $R; cp -r $SP/kroot $R/root; cp -r $SP/w-k0 $R/w
echo '[{"pack_id":"6e1d9c40-8b4a-4d61-9e66-3c1f8e1b7001","version":[1,0,0]}]' > $R/w/world_behavior_packs.json
( cd $R/root && exec env KARO_KDS_LOG=1 KARO_LOG_REPEAT=0 KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW= KARO_BP_DIRS=$SP/packs KARO_ROOT=$R/root KARO_PORT=39681 KARO_UDP_PORT=39682 KARO_ALLOW_ANON=1 KARO_WORLD=$R/w ${EXTRA_ENV} nice -n 10 $BIN > $R/k.log 2>&1 ) &
SP_PID=$!
for i in $(seq 1 1200); do grep -q "待ち受け中" $R/k.log 2>/dev/null && break; kill -0 $SP_PID 2>/dev/null || break; sleep 0.5; done
sleep 2
KARO_LEGACY_NOTP=1 timeout $((SECS+60)) $SP/gtj-legacy http://127.0.0.1:39681 Alice $SECS legacy > $R/bot.log 2>&1
kill $SP_PID; wait $SP_PID 2>/dev/null
grep -a "^LG " $R/bot.log
