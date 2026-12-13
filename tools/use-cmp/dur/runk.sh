#!/bin/bash
# runk.sh <bin> <印> [BP dir]: KDS を起こし、gtj で cases.txt を流す
BIN=$1; TAG=$2; BP=$3
D=/srv/bulk/work/elytra-dur; R=$D/run-$TAG
rm -rf $R; mkdir -p $R; cp -r $D/kroot $R/root; cp -r $D/w-k0 $R/w
if [ -n "$BP" ]; then ln -s $BP $R/root/development_behavior_packs
  mkdir -p $R/core; python3 /srv/bulk/work/carry-real-20261213/src2/tools/carry-real/fake-core.py 39995 $R/core 2> $R/core.log & CP=$!
  EXTRA_ENV="$EXTRA_ENV KARO_SCRIPT_NET_ALLOW=127.0.0.1:39995 KARO_SCRIPT_HTTP_TO=http://127.0.0.1:39995"
  [ -n "$WBP" ] && echo "$WBP" > $R/w/world_behavior_packs.json || echo '[{"pack_id":"ff99eb7b-f87b-4d0e-8a24-521771a3eab3","version":[1,21,36]},{"pack_id":"22cf5293-baef-446e-b35d-7b69f8446213","version":[2,0,25]},{"pack_id":"5d0c1f7e-3a41-4b6e-9c55-6b1d2e8f7a11","version":[1,0,0]}]' > $R/w/world_behavior_packs.json; fi
( cd $R/root && exec env KARO_LOG_REPEAT=0 KARO_SCRIPTS=1 KARO_ROOT=$R/root KARO_PORT=39991 KARO_UDP_PORT=39992 KARO_ALLOW_ANON=1 KARO_WORLD=$R/w ${EXTRA_ENV} nice -n 10 $BIN > $R/k.log 2>&1 ) &
SP=$!
for i in $(seq 1 1200); do grep -q "待ち受け中" $R/k.log 2>/dev/null && break; kill -0 $SP 2>/dev/null || break; sleep 0.5; done
sleep 2
KARO_CMDS="$(cat ${CASES:-$D/cases.txt})" KARO_CMD_GAP=300 timeout ${TO:-120} $D/gtj http://127.0.0.1:39991 Alice ${SECS:-60} cmd > $R/bot.log 2>&1
kill $SP; wait $SP 2>/dev/null
[ -n "$CP" ] && kill $CP
grep -a "CASE_\|持ち物の返事\|ホットバー\|胸\|動かす" $R/bot.log | grep -v "^\s*$" | head -80
