#!/bin/bash
# 使い方: run-kev.sh <secs> <mode> [env...]
#   karo だけのイベントの試験（kev.go）。空のワールドを作り、script-pack/KaroScriptKEV だけを入れて起こし、gt-join を 1 つ走らせて止める。
#   置き場所は KEV_DIR（既定 /srv/bulk/work/karo-events-run）。本体は KEV_BIN、gt-join は KEV_GT。止めるのは自分で起こした PID だけ。
SECS=$1; MODE=$2; shift 2
D=${KEV_DIR:-/srv/bulk/work/karo-events-run}
BIN=${KEV_BIN:-/srv/bulk/work/karo-events-target/quick/karo-server}
GT=${KEV_GT:-/srv/bulk/work/karo-events-gtjoin}
SRC=$(cd "$(dirname "$0")/../../.." && pwd)
PORT=${KEV_PORT:-39521}
mkdir -p $D && cd $D
# 名前だけの人で入る・コマンドを打てる
printf 'allow-cheats=true\ngamemode=survival\nonline-mode=false\ndefault-player-permission-level=operator\nmax-players=20\n' > server.properties
W=$D/world-$MODE
rm -rf $W && cp -r $D/base-world $W   # base-world は空のディレクトリで 1 回起こして作る（空でないと新しいワールドを作らない）
# KEV_PACK: 入れるパックの uuid（既定は KaroScriptKEV。kevents は KE・kevblocks は KA・kevcont は KB・kevdmg は KC・kevtext は KD・kevwork は KW）
printf '[{"pack_id":"%s","version":[1,0,0]}]\n' "${KEV_PACK:-5f0c2a71-3b8e-4d6a-9e41-7c2d8b0a1e53}" > $W/world_behavior_packs.json
cp $BIN $D/karo-server-$MODE
env "$@" KARO_SCRIPTS=1 KARO_ROOT=$D KARO_BP_DIRS=$SRC/tools/gt-join/script-pack KARO_LOG_REPEAT=0 \
  KARO_PORT=$PORT KARO_UDP_PORT=$((PORT + 1)) KARO_ALLOW_ANON=1 KARO_WORLD=$W nice -n 15 $D/karo-server-$MODE > server-$MODE.log 2>&1 &
SP=$!
for i in $(seq 1 1500); do
  if ss -ltn | grep -q ":$PORT "; then break; fi
  if ! kill -0 $SP 2>/dev/null; then break; fi
  sleep 0.2
done
sleep ${KARO_SETTLE:-2}
env "$@" nice -n 15 $GT http://127.0.0.1:$PORT ${KARO_NAME:-Tester} $SECS $MODE > gt-$MODE.log 2>&1
kill $SP
for i in $(seq 1 60); do kill -0 $SP 2>/dev/null || break; sleep 0.5; done
kill -0 $SP 2>/dev/null && echo "本体 $SP が止まらない（ポート $PORT を使ったまま）"
rm -f $D/karo-server-$MODE
grep -ah "kev試験\|kev \|確認\|試験" gt-$MODE.log | tail -60
