#!/bin/bash
# run.sh <tag> <bin>
P=/srv/bulk/work/cancel-phase-test; TAG=$1; BIN=$2; W=$P/w-$TAG
if [ ! -f $W/world_behavior_packs.json ]; then
  mkdir -p $W
  sudo systemd-run --scope -q -p MemoryMax=4G --uid=claudeops --gid=claudeops --unit=cph-mk-$TAG env KARO_ROOT=$P/root KARO_PORT=40047 KARO_UDP_PORT=40048 KARO_WORLD=$W timeout 300 $BIN > $P/$TAG.mk.log 2>&1 &
  for i in $(seq 1 600); do ss -ltn | grep -q ":40047 " && break; sleep 0.5; done
  sleep 3; sudo systemctl kill -s INT cph-mk-$TAG.scope; for i in $(seq 1 120); do systemctl is-active -q cph-mk-$TAG.scope || break; sleep 1; done
  cp $P/world_behavior_packs.json $W/
fi
sudo systemd-run --scope -q -p MemoryMax=4G --uid=claudeops --gid=claudeops --unit=cph-kds-$TAG \
  env KARO_LOG_STYLE=karo KARO_LOG_REPEAT=0 KARO_DEBUG=1 KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW= KARO_BP_DIRS=$P/packs KARO_ROOT=$P/root \
  KARO_PORT=40047 KARO_UDP_PORT=40048 KARO_ALLOW_ANON=1 KARO_WORLD=$W timeout 600 $BIN > $P/$TAG.srv.log 2>&1 &
for i in $(seq 1 1200); do ss -ltn | grep -q ":40047 " && break; sleep 0.5; done
sleep 10
KARO_DIAL_SECS=60 KARO_CMDS="$(python3 $P/gen.py)" KARO_CMD_GAP=300 timeout 400 /srv/bulk/work/gt-join-2670/gtj-walk http://127.0.0.1:40047 Alice 200 cmd > $P/kds-$TAG.log 2>&1
sudo systemctl stop cph-kds-$TAG.scope
