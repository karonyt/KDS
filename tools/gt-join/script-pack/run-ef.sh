#!/bin/bash
# 使い方: run-ef.sh <secs> [gt-join の名前]   （gt-join scriptef。担当 E/F の試験）
#   ワールドを写し直し、偽の Core（39389）・偽の WS と見張り（39388・39387）・サーバー（39381/39382）を起こし、gt-join を 1 つ走らせて止める。
#   止めるのは自分で起こした PID だけ。宛先はすべて 127.0.0.1。
#   許す宛先: 偽の Core・偽の WS・誰も待たない 39384（届かないときの失敗を見る）。見張りの 39387 は許さない（来たら ws-ef.log に「見張り: 来た」）。
#   変える場所: W（ワールド）・R（KARO_ROOT。config/default/variables.json と secrets.json に偽の値を置く）・SRC・BIN（karo-server）・GT（gt-join）
SECS=${1:-40}; NAME=${2:-Tester}
W=${W:-/srv/bulk/work/agent-sef-world}
R=${R:-/srv/bulk/work/agent-sef-run}
SRC=${SRC:-$(cd "$(dirname "$0")/../../.." && pwd)}
BIN=${BIN:-/srv/bulk/work/agent-sef-target/release/karo-server}
GT=${GT:-/srv/bulk/work/agent-sef-gt-join}
if [ "$KEEP" != 1 ]; then
  rm -rf $W && cp -r /srv/bulk/work/kwf-test $W
  printf '[{"pack_id":"5c0e8f3a-2d41-4b6e-9f0a-7e1d2c3b4ef0","version":[1,0,0]}]\n' > $W/world_behavior_packs.json
fi
mkdir -p $R/config/default
[ -f $R/server.properties ] || cp /srv/bulk/work/agent-script-run/server.properties $R/ 2>/dev/null
printf '{"kt_value":{"a":1}}\n' > $R/config/default/variables.json
printf '{"kef_secret":"FAKE-SECRET-EF"}\n' > $R/config/default/secrets.json
cd $R
nice -n 15 python3 $SRC/tools/gt-join/script-pack/fake-core.py 39389 2> core-ef.log &
CP=$!
nice -n 15 python3 $SRC/tools/gt-join/script-pack/fake-ws.py 39388 39387 2> ws-ef.log &
WP=$!
env KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW=127.0.0.1:39389,127.0.0.1:39388,127.0.0.1:39384 KARO_ROOT=$R KARO_BP_DIRS=$SRC/tools/gt-join/script-pack \
  KARO_SCRIPT_MISSING_DUMP=$R/missing-ef.txt KARO_PORT=39381 KARO_UDP_PORT=39382 KARO_ALLOW_ANON=1 KARO_WORLD=$W "${@:3}" \
  nice -n 15 $BIN > server-ef.log 2>&1 &
SP=$!; echo $SP > server.pid
for i in $(seq 1 1500); do
  if ss -ltn | grep -q ":39381 "; then break; fi
  if ! kill -0 $SP 2>/dev/null; then break; fi
  sleep 0.2
done
sleep 1
nice -n 15 $GT http://127.0.0.1:39381 $NAME $SECS scriptef > gt-ef.log 2>&1
# 断られる人（asyncPlayerJoin の disallowJoin）
nice -n 15 $GT http://127.0.0.1:39381 KefBanned 3 scriptef > gt-ef-banned.log 2>&1
kill $SP; wait $SP 2>/dev/null
kill $CP $WP; wait $CP $WP 2>/dev/null
rm -f server.pid
grep -h "確認" gt-ef.log
grep -q "NG 接続\|NG スポーン" gt-ef-banned.log && grep -q "asyncPlayerJoin）が断った: kef banned" server-ef.log && echo "[KefBanned] 確認OK: disallowJoin で入れない（理由 kef banned）" || echo "[KefBanned] 確認NG: disallowJoin で入れない"
grep -q "見張り: 来た" ws-ef.log && echo "確認NG: 止めたはずの宛先（39387）に通信が来た" || echo "確認OK: 止めた宛先（39387）には何も来ていない（見張り）"
grep -h "止めた:" server-ef.log
