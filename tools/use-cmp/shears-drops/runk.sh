#!/bin/bash
# runk.sh <bin> <cmdsファイル> <出力ログ>
K=/srv/bulk/work/shears2; BIN=$1
W=$K/w-k$$; : > $K/k.srv.log
mkdir -p $W
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops --unit=sh2-kds$$ \
  env KARO_LOG_STYLE=karo KARO_LOG_REPEAT=0 KARO_DEBUG=1 KARO_ROOT=$K/root KARO_PORT=40053 KARO_UDP_PORT=40054 KARO_ALLOW_ANON=1 KARO_WORLD=$W timeout 2400 $BIN > $K/k.srv.log 2>&1 &
SP=$!
for i in $(seq 1 900); do ss -ltn | grep -q ":40053 " && break; kill -0 $SP 2>/dev/null || break; sleep 0.5; done
sleep 3
KARO_CMDS="$(cat $2)" KARO_CMD_GAP=${GAP:-250} /srv/bulk/work/gt-join-2670/gt-join-2670 http://127.0.0.1:40053 Alice 1500 cmd > $3 2>&1 &
GP=$!
for i in $(seq 1 1500); do grep -q "> say END" $3 2>/dev/null && break; kill -0 $GP 2>/dev/null || break; sleep 1; done
sleep 3; kill $GP 2>/dev/null
sudo systemctl stop sh2-kds$$.scope 2>/dev/null; kill $SP 2>/dev/null; wait $SP 2>/dev/null
