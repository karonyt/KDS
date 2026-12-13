#!/bin/bash
# 使い方: run.sh <secs> <mode> <world: script|scd|earth|plain|keep> [env...]
#   ワールドを写し直し（keep なら前のまま）、偽の Core とサーバーを起こし、gt-join を 1 つ走らせて止める（止めるのは自分で起こした PID だけ）
SECS=$1; MODE=$2; WORLD=$3; shift 3
W=${W:-/srv/bulk/work/agent-script-world}
R=${R:-/srv/bulk/work/agent-script-run}
SRC=${SRC:-/srv/bulk/work/agent-script-src}
cd /srv/bulk/work
if [ "$WORLD" != keep ]; then
  rm -rf $W && cp -r kwf-test $W
  case $WORLD in
    script) printf '[{"pack_id":"464da942-4e1b-4fa6-89d8-4585d99dd09f","version":[1,0,0]}]\n' > $W/world_behavior_packs.json;;
    scd) printf '[{"pack_id":"6b1f3c52-9e0d-4a7b-8c11-2f5d0e7a9c31","version":[1,0,0]}]\n' > $W/world_behavior_packs.json;;
    ev) printf '[{"pack_id":"d18f166d-8e83-407c-a3f3-e47ad49bb679","version":[1,0,0]}]\n' > $W/world_behavior_packs.json;;
    ab) printf '[{"pack_id":"6958b3ee-bc99-4dc7-99b4-6cd93719aa15","version":[1,0,0]}]\n' > $W/world_behavior_packs.json;;
    w1) printf '[{"pack_id":"b3606399-7686-4e89-ab7f-487c8c034dcd","version":[1,0,0]}]\n' > $W/world_behavior_packs.json;;
    pack:*) printf '[{"pack_id":"%s","version":[1,0,0]}]\n' "${WORLD#pack:}" > $W/world_behavior_packs.json;;
    earth) cp /srv/bulk/work/earth-bp/world_behavior_packs.json $W/world_behavior_packs.json;;
  esac
fi
cd $R
cp /srv/bulk/work/agent-script-target/release/karo-server /srv/bulk/work/agent-script-server
nice -n 15 python3 $SRC/tools/gt-join/script-pack/fake-core.py 39329 2> core-$MODE.log &
CP=$!
env "$@" KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW=${KARO_NET_ALLOW-127.0.0.1:39329} KARO_ROOT=$R KARO_BP_DIRS=$SRC/tools/gt-join/script-pack KARO_SCRIPT_HTTP_TO=http://127.0.0.1:39329 KARO_SCRIPT_MISSING_DUMP=$R/missing-$MODE.txt \
  KARO_PORT=39321 KARO_UDP_PORT=39322 KARO_ALLOW_ANON=1 KARO_WORLD=$W nice -n 15 /srv/bulk/work/agent-script-server > server-$MODE.log 2>&1 &
SP=$!; echo $SP > server.pid
for i in $(seq 1 1500); do
  if ss -ltn | grep -q ":39321 "; then break; fi
  if ! kill -0 $SP 2>/dev/null; then break; fi
  sleep 0.2
done
sleep ${KARO_SETTLE:-1}
# KARO_SECOND=<mode>: 2 人目（Watcher）を KARO_SECOND_DELAY 秒あとに入れる（名札などを見る）
WP=
if [ -n "$KARO_SECOND" ]; then
  ( sleep ${KARO_SECOND_DELAY:-8}; nice -n 15 /srv/bulk/work/agent-script-gt-join http://127.0.0.1:39321 Watcher $((SECS - ${KARO_SECOND_DELAY:-8})) $KARO_SECOND > gt-$KARO_SECOND.log 2>&1 ) &
  WP=$!
fi
env "$@" nice -n 15 /srv/bulk/work/agent-script-gt-join http://127.0.0.1:39321 ${KARO_NAME:-Tester} $SECS $MODE > gt-$MODE.log 2>&1
[ -n "$WP" ] && wait $WP
kill $SP; wait $SP 2>/dev/null
kill $CP; wait $CP 2>/dev/null
rm -f server.pid
grep -h "確認" gt-$MODE.log ${KARO_SECOND:+gt-$KARO_SECOND.log}
