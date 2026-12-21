#!/bin/bash
# runkds.sh <tag> <mode> <秒> <bin> [env...]: KDS を平らなワールドで起こし、gtb の場面を流す
R=/srv/bulk/work/boat-1218; TAG=$1; M=$2; T=$3; BIN=$4; shift 4; P=39795
K=$R/kroot-$TAG; rm -rf $K; mkdir -p $K; cd $K
printf "allow-cheats=true\ndefault-player-permission-level=operator\ngamemode=survival\n" > $K/server.properties
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops --unit=boat18-kds-$TAG \
  env KARO_DEBUG=1 KARO_ROOT=$K KARO_PORT=$P KARO_UDP_PORT=$((P+1)) KARO_ALLOW_ANON=1 KARO_OFFLINE=1 timeout -s INT $((T+200)) $BIN > $R/$TAG.srv.log 2>&1 < /dev/null &
SP=$!
for i in $(seq 1 600); do ss -ltn | grep -q ":$P " && break; kill -0 $SP 2>/dev/null || break; sleep 0.5; done
sleep 2
env "$@" KARO_FIXED_IDENTITY=1 KARO_NO_PACKS=1 timeout $((T+30)) $R/gtb http://127.0.0.1:$P Alice $T $M > $R/$TAG.log 2>&1
sudo systemctl stop boat18-kds-$TAG.scope 2>/dev/null; wait $SP 2>/dev/null; echo done $TAG
