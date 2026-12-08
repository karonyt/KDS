#!/bin/bash
# run.sh <秒> <モード> [env...]: Earth の 5 パックを入れた karo-server を起こし、gt-join <モード> で通しの流れを試す（earthplay 担当）。
# ポート 39401/39402（karo）・偽 Core 39409。止めるのは自分で起こした PID だけ。本番には一切つながない。
# 環境: BIN（既定 wt-earthplay-target/quick/karo-server。run.sh の前に BIN=... と書く）・KEEP=1 でワールドを前回のまま・NAME（bot の名前）
SECS=${1:-120}; MODE=${2:-earthplay}; shift 2 2>/dev/null || shift $#
A=/srv/bulk/work/agent-earthplay
R=${RUNDIR:-$A/run}; W=${WORLDDIR:-$A/world}
BIN=${BIN:-/srv/bulk/work/wt-earthplay-target/quick/karo-server}
[ -x "$BIN" ] || { echo "BIN が無い: $BIN"; exit 1; }
GTJ=${GTJ:-$A/gt-join}
CORE=39409; PORT=39401; UDP=39402
mkdir -p $R/config/default
cat > $R/config/default/variables.json <<'EOF'
{"KAROEARTH_CORE_TOKEN":"fake-earthplay-token","COSME_API_TOKEN":"fake-earthplay-cosme","KAROEARTH_CORE_WS_URL":"ws://127.0.0.1:39409/core"}
EOF
cp /srv/bulk/work/sapi1-run/server.properties $R/ 2>/dev/null
if [ -z "$KEEP" ]; then
  rm -rf $W && cp -r /srv/bulk/work/kwf-test $W
  cp ${WBP:-$A/wbp-probe.json} $W/world_behavior_packs.json
fi
cp "$BIN" $R/karo-server
cd $R
rm -f $R/karo.pid
python3 $A/fake-earth-core.py $CORE 2> core-$MODE.log &
CP=$!
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops env HOME=/home/claudeops "$@" KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW=127.0.0.1:$CORE KARO_SCRIPT_HTTP_TO=http://127.0.0.1:$CORE KARO_SCRIPT_WS_TO=ws://127.0.0.1:$CORE \
  KARO_ROOT=$R KARO_BP_DIRS=${BPD:-/tmp/claude-1001/s/692101488319/scratchpad/earthplay-bp:$A/probe} KARO_PORT=$PORT KARO_UDP_PORT=$UDP KARO_ALLOW_ANON=1 KARO_WORLD=$W \
  sh -c 'echo $$ > '"$R"'/karo.pid; exec nice -n 10 '"$R"'/karo-server' > server-$MODE.log 2>&1 &
SP=$!
stopkaro() { [ -s $R/karo.pid ] && kill -TERM $(cat $R/karo.pid) 2>/dev/null; }
trap 'stopkaro; kill $CP 2>/dev/null' EXIT
for i in $(seq 1 3000); do ss -ltn | grep -q ":$PORT " && break; kill -0 $SP 2>/dev/null || break; sleep 0.2; done
[ -n "$NOWAIT" ] || for i in $(seq 1 1200); do grep -q "パックを起こした\|スクリプトは動かさない" server-$MODE.log 2>/dev/null && break; kill -0 $SP 2>/dev/null || break; sleep 0.5; done
sleep ${BOOT_WAIT:-5}
# 2 人目（STEPS2 があれば、NAME2 で同時に入る。店の客など）
if [ -n "$STEPS2" ]; then
  ( sleep ${DELAY2:-3}; env "$@" KARO_EP_STEPS=$STEPS2 nice -n 10 $GTJ http://127.0.0.1:$PORT ${NAME2:-Buyer} $SECS $MODE > gt2-$MODE.log 2>&1 ) &
  G2=$!
fi
env "$@" nice -n 10 $GTJ http://127.0.0.1:$PORT ${NAME:-Tester} $SECS $MODE > gt-$MODE.log 2>&1
[ -n "$G2" ] && wait $G2
stopkaro; wait $SP 2>/dev/null
kill $CP; wait $CP 2>/dev/null
trap - EXIT
echo "$MODE: 確認OK $(cat gt-$MODE.log ${STEPS2:+gt2-$MODE.log} | grep -c '確認OK')/NG $(cat gt-$MODE.log ${STEPS2:+gt2-$MODE.log} | grep -c '確認NG')"
grep -h "確認NG" gt-$MODE.log ${STEPS2:+gt2-$MODE.log} | head -20
