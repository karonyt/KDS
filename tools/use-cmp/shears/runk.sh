#!/bin/bash
# runk.sh <tag> <bin> [root]
K=/srv/bulk/work/shears-cmp; TAG=$1; BIN=$2; ROOT=${3:-$K/root}
W=$K/w-$TAG; rm -rf $W; mkdir -p $W
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops --unit=sh-kds-$TAG \
  env KARO_LOG_STYLE=karo KARO_LOG_REPEAT=0 KARO_DEBUG=1 KARO_ROOT=$ROOT KARO_PORT=40043 KARO_UDP_PORT=40044 KARO_ALLOW_ANON=1 KARO_WORLD=$W timeout 900 $BIN > $K/$TAG.srv.log 2>&1 &
SP=$!
for i in $(seq 1 900); do ss -ltn | grep -q ":40043 " && break; kill -0 $SP 2>/dev/null || break; sleep 0.5; done
sleep 3
KARO_CMDS="$(cat ${CMDS:-$K/cmds.txt})" KARO_CMD_GAP=300 timeout 700 ${GTJ:-/srv/bulk/work/elytra-dur/gtj} http://127.0.0.1:40043 Alice 600 cmd > $K/kds-$TAG.log 2>&1
sudo systemctl stop sh-kds-$TAG.scope 2>/dev/null; wait $SP 2>/dev/null
rm -rf $W
