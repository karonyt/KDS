#!/bin/bash
# runk.sh <印> <KDS の実行ファイル>: KDS を新しいワールド w-<印> で起こし、KaroArmorTest の場面を流す（印は毎回新しくする）
D=/srv/bulk/work/armor-1595; TAG=$1; BIN=$2; W=$D/w-$TAG; P=41011
if [ ! -f $W/kwf.json ]; then
  mkdir -p $W
  sudo systemd-run --scope -q -p MemoryMax=4G --uid=claudeops --gid=claudeops --unit=armor1595-mk-$TAG env KARO_ROOT=$D/kroot KARO_PORT=$P KARO_UDP_PORT=$((P+1)) KARO_WORLD=$W timeout 300 $BIN > $D/$TAG.mk.log 2>&1 &
  for i in $(seq 1 600); do ss -ltn | grep -q ":$P " && break; sleep 0.5; done
  sleep 3; sudo systemctl kill -s INT armor1595-mk-$TAG.scope; for i in $(seq 1 120); do systemctl is-active -q armor1595-mk-$TAG.scope || break; sleep 1; done
fi
echo '[{"pack_id":"8a1c2e3f-1595-4c2d-9e00-00000000a001","version":[1,0,0]}]' > $W/world_behavior_packs.json
sudo systemd-run --scope -q -p MemoryMax=4G --uid=claudeops --gid=claudeops --unit=armor1595-kds-$TAG \
  env KARO_LOG_REPEAT=0 KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW= KARO_BP_DIRS=$D/packs KARO_ROOT=$D/kroot \
  KARO_PORT=$P KARO_UDP_PORT=$((P+1)) KARO_ALLOW_ANON=1 KARO_WORLD=$W timeout 400 $BIN > $D/$TAG.srv.log 2>&1 &
for i in $(seq 1 1200); do ss -ltn | grep -q ":$P " && break; sleep 0.5; done
sleep 3
KARO_CMDS="$(python3 -c 'print("|".join(["say w","say w","say w","!respawn"]*80))')" KARO_CMD_GAP=400 timeout 200 $D/gtj http://127.0.0.1:$P Alice ${SECS:-130} cmd > $D/kds-bot-$TAG.log 2>&1
sudo systemctl stop armor1595-kds-$TAG.scope
grep -a "ARMOR" $D/$TAG.srv.log | head -200
