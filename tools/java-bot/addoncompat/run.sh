#!/bin/bash
# run.sh <bin> <tag> [秒]  Earth の行動パックで試験 KDS を起こす（Bedrock 42601・Java 42651・偽 Core 42660）。止めるのは stop.sh
J=/srv/bulk/work/java-addon-compat; BIN=$1; TAG=$2; SECS=${3:-900}
W=$J/w-$TAG
if [ ! -d $W ]; then mkdir -p $W; sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops --unit=jaddon-mk-$TAG env KARO_ROOT=$J/root KARO_PORT=42601 KARO_UDP_PORT=42602 KARO_WORLD=$W timeout -s INT 40 $BIN > $J/$TAG.mk.log 2>&1 < /dev/null; fi
cp $J/world_behavior_packs.json $J/world_resource_packs.json $W/
(cd $J/root && exec python3 /srv/bulk/work/wt-jaddon/tools/carry-real/fake-core.py 42660 $J/core 2> $J/$TAG.core.log) &
sudo systemd-run --scope -q -p MemoryMax=4G --uid=claudeops --gid=claudeops --unit=jaddon-kds-$TAG \
  env KARO_LOG_STYLE=karo KARO_LOG_REPEAT=0 KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW=127.0.0.1:42660 KARO_SCRIPT_HTTP_TO=http://127.0.0.1:42660 KARO_BP_DIRS=$J/packs KARO_ROOT=$J/root \
  KARO_PORT=42601 KARO_UDP_PORT=42602 KARO_ALLOW_ANON=1 KARO_OFFLINE=1 KARO_JAVA_PORT=42651 KARO_JAVA_OFFLINE=1 KARO_JAVA_DEBUG=${JDEBUG:-1} KARO_WORLD=$W timeout -s INT $SECS $BIN > $J/$TAG.srv.log 2>&1 < /dev/null &
for i in $(seq 1 600); do ss -ltn | grep -q ":42651 " && break; sleep 1; [ $i -gt 5 ] && ! systemctl is-active -q jaddon-kds-$TAG.scope && { echo dead; break; }; done
echo "up $(date +%T)"
