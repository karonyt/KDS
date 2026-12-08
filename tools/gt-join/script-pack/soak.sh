#!/bin/bash
# 使い方: soak.sh <分> [1 回の入室の秒=300]
#   Earth のパックを入れたワールドで、サーバーを <分> だけ動かし続ける（メモリの漏れ・エラーを見る）。
#   Tester が「入る → earth の試験（/money・/menu・チャット）→ 居続ける → 抜ける」を繰り返す。
#   1 分ごとにサーバーの RSS を soak-rss.csv へ書く。止めるのは自分で起こした PID だけ。
MIN=$1; STAY=${2:-300}
W=${W:-/srv/bulk/work/agent-script-world}
R=${R:-/srv/bulk/work/agent-script-run}
SRC=${SRC:-/srv/bulk/work/agent-script-src}
cd /srv/bulk/work
rm -rf $W && cp -r kwf-test $W
cp /srv/bulk/work/earth-bp/world_behavior_packs.json $W/world_behavior_packs.json
cd $R
cp /srv/bulk/work/agent-script-target/release/karo-server /srv/bulk/work/agent-script-server
nice -n 15 python3 $SRC/tools/gt-join/script-pack/fake-core.py 39329 2> core-soak.log &
CP=$!
env KARO_SCRIPT_STATS=1 KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW=127.0.0.1:39329 KARO_ROOT=$R KARO_BP_DIRS=$SRC/tools/gt-join/script-pack KARO_SCRIPT_HTTP_TO=http://127.0.0.1:39329 KARO_SCRIPT_MISSING_DUMP=$R/missing-soak.txt \
  KARO_PORT=39321 KARO_UDP_PORT=39322 KARO_ALLOW_ANON=1 KARO_WORLD=$W nice -n 15 /srv/bulk/work/agent-script-server > server-soak.log 2>&1 &
SP=$!; echo $SP > server.pid
for i in $(seq 1 1500); do
  if ss -ltn | grep -q ":39321 "; then break; fi
  if ! kill -0 $SP 2>/dev/null; then break; fi
  sleep 0.2
done
echo "min,rss_mb,joins" > soak-rss.csv
END=$(( $(date +%s) + MIN * 60 ))
START=$(date +%s)
( while kill -0 $SP 2>/dev/null; do
    echo "$(( ($(date +%s) - START) / 60 )),$(( $(awk '/VmRSS/{print $2}' /proc/$SP/status) / 1024 )),$(cat soak-joins 2>/dev/null || echo 0)" >> soak-rss.csv
    sleep 60
  done ) &
MP=$!
N=0; : > gt-soak.log
while [ $(date +%s) -lt $END ] && kill -0 $SP 2>/dev/null; do
  LEFT=$(( END - $(date +%s) )); [ $LEFT -lt $STAY ] && S=$LEFT || S=$STAY
  [ $S -lt 20 ] && break
  N=$((N + 1)); echo $N > soak-joins
  echo "=== 入室 $N（$S 秒）" >> gt-soak.log
  env KARO_EARTH_FORMS=/menu nice -n 15 /srv/bulk/work/agent-script-gt-join http://127.0.0.1:39321 Tester $S earth >> gt-soak.log 2>&1
  sleep 3
done
kill $SP; wait $SP 2>/dev/null
kill $MP 2>/dev/null; wait $MP 2>/dev/null
kill $CP; wait $CP 2>/dev/null
rm -f server.pid soak-joins
echo "入室 $N 回  OK=$(grep -c 確認OK gt-soak.log) NG=$(grep -c 確認NG gt-soak.log) panic=$(grep -c panic server-soak.log)"
cat soak-rss.csv | tr '\n' ' '; echo
