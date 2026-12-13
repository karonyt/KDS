#!/bin/bash
# karo:carry の試験: 送り元の karo（A）で品をアドオンと同じ形で偽の Core へ保存し、行き先の karo（B）で戻して見比べる。
# 使い方: run.sh <karo-server> <on|off> [作業場所]
# ポート: A 39481・B 39483・偽の Core 39489（127.0.0.1。本番の Core にはつながない）
# 止めるのは自分で起こした PID だけ。gt-join は KARO_GT_JOIN（既定 tools/gt-join を go build したもの）
BIN=$1; CARRY=${2:-on}; R=${3:-/srv/bulk/work/agent-jfx-run/carry}
HERE=$(cd $(dirname $0) && pwd)
GT=${KARO_GT_JOIN:-/srv/bulk/work/agent-jfx-gt-join-early}
CORE=39489
rm -rf $R && mkdir -p $R/bp $R/rootA $R/rootB
for r in rootA rootB; do printf 'allow-cheats=true\nonline-mode=false\ndefault-player-permission-level=operator\n' > $R/$r/server.properties; done
cp -r $HERE/bp $R/bp/KaroCarryTest
for w in wA wB; do
  mkdir -p $R/$w && cp -r /srv/bulk/work/kwf-test/. $R/$w/
  echo '[{"pack_id": "c4a1e7d0-6b2f-4f1a-9e3d-7a5b8c9d0e11", "version": [1, 0, 0]}]' > $R/$w/world_behavior_packs.json
done
python3 $HERE/mkitems.py $R/bp/KaroCarryTest $R/wA > /dev/null
python3 /srv/bulk/work/agent-earthplay/fake-earth-core.py $CORE 2> $R/core.log &
CP=$!
start() { # 名前 ポート（記録は <名前>.log に足していく）。地図の絵は互いの口（KARO_PEER_URL）から取る
  ( cd $R/root$1 && exec env KARO_PEER_URL=http://127.0.0.1:$2 KARO_PEER_TOKEN=carrytest-token KARO_ITEM_CARRY=$CARRY KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW=127.0.0.1:$CORE KARO_SCRIPT_HTTP_TO=http://127.0.0.1:$CORE \
    KARO_ROOT=$R/root$1 KARO_BP_DIRS=$R/bp KARO_PORT=$2 KARO_ALLOW_ANON=1 KARO_WORLD=$R/w$1 nice -n 10 $BIN >> $R/$1.log 2>&1 ) &
  echo $!
}
wait_up() { for i in $(seq 1 1500); do grep -q "待ち受け中" $R/$1.log 2>/dev/null && break; sleep 0.2; done; sleep 20; }
# A と B は同時に起こしておく（行き先が送り元の口から地図の絵を取る）
PA=$(start A 39481); wait_up A
timeout 70 nice -n 10 $GT http://127.0.0.1:39481 CarryA 25 idle > $R/joinA.out 2>&1
PB=$(start B 39483); wait_up B
timeout 70 nice -n 10 $GT http://127.0.0.1:39483 CarryB 25 idle > $R/joinB.out 2>&1
# 戻り道: B のチェストを保存して A へ戻す（地図は元の番号 7・8 へ戻るはず）
timeout 70 nice -n 10 $GT http://127.0.0.1:39483 CarryB2 25 idle > $R/joinB2.out 2>&1
timeout 70 nice -n 10 $GT http://127.0.0.1:39481 CarryA2 25 idle > $R/joinA2.out 2>&1
kill $PB; wait $PB 2>/dev/null
kill $PA; wait $PA 2>/dev/null
cp $R/A.log $R/A.all.log
kill $CP; wait $CP 2>/dev/null
grep -ah "carrytest: \(NG\|. 保存\|. 済\|. .* 作れない\)" $R/A.all.log $R/B.log
echo "== 行き道（A → B）"
python3 $HERE/compare.py $R/A.all.log $R/B.log $R/wA/maps $R/wB/maps $CARRY A B
echo "== 戻り道（B → A）"
python3 $HERE/compare.py $R/A.all.log $R/A.all.log $R/wA/maps $R/wA/maps $CARRY A D
