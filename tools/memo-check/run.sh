#!/bin/bash
# run.sh <karo-server> <印> [env...]: 新しいワールドに KaroMemoCheck だけを入れて起こし、gt-join chesttake で人がチェスト（10,101,8）から取る・置く。
# 「MEMO」の行を <印>.memo に出す。KARO_BLOCK_READ_MEMO=0 と 1 で比べる（diff が空なら、写しで中身が変わっていない）。
BIN=$1; TAG=$2; shift 2
D=${D:-/srv/bulk/work/earth60-run/memo}; H=$(cd "$(dirname "$0")" && pwd)
GTJ=${GTJ:-/srv/bulk/work/fix-chest-take-run/gtjoin}; PT=${PT:-39611}
mkdir -p $D/root; rm -rf $D/w-$TAG $D/bp-$TAG; mkdir -p $D/bp-$TAG; cp -r $H/pack $D/bp-$TAG/KaroMemoCheck
cp /srv/bulk/work/earth60-run/root/server.properties /srv/bulk/work/earth60-run/root/permissions.json /srv/bulk/work/earth60-run/root/allowlist.json $D/root/ 2>/dev/null
cp -a ${W0:-/srv/bulk/work/pbb-kds/world} $D/w-$TAG; echo '[{"pack_id":"7e3b9a20-5c41-4d2e-8f10-3a6b2c9d4e01","version":[1,0,0]}]' > $D/w-$TAG/world_behavior_packs.json
cd $D/root
env KARO_SCRIPTS=1 KARO_ROOT=$D/root KARO_PORT=$PT KARO_UDP_PORT=$((PT+1)) KARO_ALLOW_ANON=1 KARO_BP_DIRS=$D/bp-$TAG KARO_WORLD=$D/w-$TAG KARO_KDS_LOG=1 "$@" timeout 200 $BIN > $D/$TAG.srv.log 2>&1 &
SP=$!
for i in $(seq 1 600); do grep -q "待ち受け中" $D/$TAG.srv.log 2>/dev/null && break; kill -0 $SP 2>/dev/null || break; sleep 0.3; done
sleep 1
CHEST_WAIT=6 CHEST_AT=10,101,8 CHEST_STAND=10,102,8 timeout 90 $GTJ http://127.0.0.1:$PT MemoBot 60 chesttake > $D/$TAG.bot.log 2>&1
sleep 3
kill $SP 2>/dev/null; wait $SP 2>/dev/null
grep -o "MEMO.*" $D/$TAG.srv.log > $D/$TAG.memo
grep -E "結果|OK|NG|✓|✗" $D/$TAG.bot.log | head -20
wc -l < $D/$TAG.memo
