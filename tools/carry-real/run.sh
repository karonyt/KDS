#!/bin/bash
# carry-real（12/13）: 本物の MakeCountry（ビルド済みの作業ツリー）で、Earth(A) → hunterdungeon(B) → Earth(A) と鯖移動して品を運ぶ。
# 移動は MakeCountry の本物の道（scriptevent karo:transfer → savePlayerData → 行き先のログインで loadPlayerData）。偽の Core が PlayerDB とログイン鯖の代わり。
# 使い方: run.sh <on|off> <karo-server> [印] [ポートの足し数]   見比べ: compare.py <作業場所>/run-<印> <on|off>
# 外へは偽の Core（127.0.0.1:39569+足し数）だけ。止めるのは自分で起こした PID だけ。
# 地図の絵は行き先が送り元の口（KARO_PEER_URL）から取るので、A は B の間も動かしたままにする（本番も同じく両方動いている）。
# ITEMS=many: 地図だけを多く（持ち物 23 枚＋シュルカーに 27 枚）。PRELOAD=<前の run の core/save-2.json> と WA_FROM=<前の run の wA>:
#   A の段を飛ばし、前の保存（前の形の karo:carry）から B・D を通す
# KARO_CARRY_ADDON: アドオンの作業場所（repo/MakeCountry をビルド済み・bin/gtjoin・run/root・run/w0 がある所）
MODE=$1; BIN=$2; TAG=${3:-$1}; OFF=${4:-0}
HERE=$(cd $(dirname $0) && pwd)
W=${KARO_CARRY_WORK:-/srv/bulk/work/carry-real}; R=$W/run-$TAG; SHM=/dev/shm/carry-real-$TAG
SRC=${KARO_CARRY_ADDON:-/srv/bulk/work/kds-api-offload-20261213}; GT=$SRC/bin/gtjoin
CORE=$((39569+OFF))
rm -rf $R $SHM; mkdir -p $R/core $SHM/A $SHM/B
# MakeCountry を A・B に写す（HDD だと読み込みが遅い）。B は config.world を hunterdungeon に（本番の鯖ごとの設定と同じ）
for s in A B; do rsync -a --exclude node_modules --exclude src --exclude test --exclude tools --exclude docs --exclude index.js.map $SRC/repo/MakeCountry $SHM/$s/; done
sed -i 's/^\tworld: "karoearth",$/\tworld: "hunterdungeon",/' $SHM/B/MakeCountry/scripts/index.js
grep -c 'world: "hunterdungeon"' $SHM/B/MakeCountry/scripts/index.js
cp -r $HERE/packs $R/packs
WBP='[{"pack_id":"ff99eb7b-f87b-4d0e-8a24-521771a3eab3","version":[1,21,36]},{"pack_id":"5d0c1f7e-3a41-4b6e-9c55-6b1d2e8f7a11","version":[1,0,0]},{"pack_id":"6a1e3c2d-7b44-4f0a-8d61-2c9e5f7a3b01","version":[1,0,0]}]'
for s in A B; do
  mkdir -p $R/root$s; cp $SRC/run/root/server.properties $SRC/run/root/allowlist.json $SRC/run/root/permissions.json $R/root$s/; cp -r $SRC/run/root/config $R/root$s/
  ln -s $SHM/$s $R/root$s/development_behavior_packs
  cp -r $SRC/run/w0 $R/w$s; rm -rf $R/w$s/maps; echo "$WBP" > $R/w$s/world_behavior_packs.json
done
python3 $HERE/mkitems.py $R/packs/KaroCarryReal $R/wA ${ITEMS:-} > /dev/null
if [ -n "$WA_FROM" ]; then rm -rf $R/wA; cp -r $WA_FROM $R/wA; fi
python3 $HERE/fake-core.py $CORE $R/core 2> $R/core.log &
CP=$!
start() { # 鯖 TCP UDP 記録の名前
  ( cd $R/root$1 && exec env KARO_PEER_URL=http://127.0.0.1:$2 KARO_PEER_TOKEN=carryreal-test KARO_ITEM_CARRY=$MODE KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW=127.0.0.1:$CORE KARO_SCRIPT_HTTP_TO=http://127.0.0.1:$CORE \
    KARO_ROOT=$R/root$1 KARO_BP_DIRS=$R/packs KARO_PORT=$2 KARO_UDP_PORT=$3 KARO_ALLOW_ANON=1 KARO_WORLD=$R/w$1 nice -n 10 $BIN > $R/$1.log 2>&1 ) &
  SP=$!; eval "SP_$1=$SP"
  for i in $(seq 1 1500); do grep -q "待ち受け中" $R/$1.log 2>/dev/null && break; kill -0 $SP 2>/dev/null || break; sleep 0.4; done
  sleep 3
}
stopbot() { kill $GP 2>/dev/null; wait $GP 2>/dev/null; }
leg() { # 段階 鯖 待つ印 TCP UDP（移動の保存が済む＝偽の Core の moved か、D 済）。鯖が動いていなければ起こす（A は動かしたまま）
  echo $1 > $R/core/phase; rm -f $R/core/moved
  echo "== $1 ($2) $(date +%T)"
  eval "P=\${SP_$2:-}"; if [ -z "$P" ] || ! kill -0 $P 2>/dev/null; then start $2 $4 $5 $1; else SP=$P; cp $R/$2.log $R/$1.log.pre 2>/dev/null; fi
  timeout 240 nice -n 10 $GT http://127.0.0.1:$4 CarryBot 200 stay > $R/bot-$1.log 2>&1 &
  GP=$!
  for i in $(seq 1 450); do
    if [ "$3" = moved ]; then [ -s $R/core/moved ] && break; else grep -q "carryreal: D 済" $R/A.log && break; fi
    kill -0 $SP 2>/dev/null || break; sleep 0.5
  done
  sleep 3; stopbot
}
if [ -z "$PRELOAD" ]; then leg A A moved $((39561+OFF)) $((39562+OFF)); else start A $((39561+OFF)) $((39562+OFF)) A; fi
leg B B moved $((39563+OFF)) $((39564+OFF))
leg D A done $((39561+OFF)) $((39562+OFF))
for s in $SP_A $SP_B; do kill $s 2>/dev/null; wait $s 2>/dev/null; done
grep -a "carryreal: D " $R/A.log > $R/D.log
kill $CP; wait $CP 2>/dev/null
grep -ah "carryreal: \(NG\|段階\|読み込み\|. 移動へ\|D 済\)\|地図: " $R/A.log $R/B.log
grep -ah "fake-core: \(save\|load\|update\|getserver\)" $R/core.log
rm -rf $SHM
