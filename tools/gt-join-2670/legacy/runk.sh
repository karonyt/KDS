#!/bin/bash
# runk.sh <bin> <印> [秒]: KDS を起こし、gtj-legacy の legacy モードを流す
SP=${LEGACY_WORK:-/srv/bulk/work/legacy-inv}
BIN=$1; TAG=$2; SECS=${3:-60}
R=$SP/run-$TAG
rm -rf $R; mkdir -p $R; cp -r $SP/kroot $R/root; cp -r $SP/w-k0 $R/w
( cd $R/root && exec env KARO_KDS_LOG=1 KARO_LOG_REPEAT=0 KARO_ROOT=$R/root KARO_PORT=39681 KARO_UDP_PORT=39682 KARO_ALLOW_ANON=1 KARO_WORLD=$R/w ${EXTRA_ENV} nice -n 10 $BIN > $R/k.log 2>&1 ) &
SP_PID=$!
for i in $(seq 1 1200); do grep -q "待ち受け中" $R/k.log 2>/dev/null && break; kill -0 $SP_PID 2>/dev/null || break; sleep 0.5; done
sleep 2
KARO_LEGACY_NOTP=${KARO_LEGACY_NOTP-} timeout $((SECS+40)) $SP/gtj-legacy http://127.0.0.1:39681 Alice $SECS legacy > $R/bot.log 2>&1
kill $SP_PID; wait $SP_PID 2>/dev/null
grep -a "^LG " $R/bot.log
