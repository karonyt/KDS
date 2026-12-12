#!/bin/bash
# run.sh <bin> <人数> <秒> <tag> [env...]: 散らばった 200 人の負荷試験（12/12。PLAN.md「散らばった 200 人」）。
# 入口（karo-gate）＋本体（KARO_GATE）、新しいワールド（シード固定。D/w0 があれば写す・WDIR で置き場。/dev/shm なら保存の fsync で詰まらない）、
# gt-load KARO_ACT=1 を半径 SPREAD（既定 3000）に散らす。PERF=1 で中盤 25 秒の本体スレッドを perf で取る。1 本ずつ・go.sh から MemoryMax つきで。
# 置き場 D に root/server.properties（このフォルダの server.properties）・karo-gate・本体を置く。gt-load は tools/gt-join の cmd/gt-load を作ったもの
D=${D:-/srv/bulk/work/perf200c-run}
BIN=$1; N=$2; T=$3; TAG=$4; shift 4
GATE=${GATE:-$D/karo-gate}
W=${WDIR:-$D}/w-$TAG; rm -rf $W; [ -d $D/w0 ] && cp -r $D/w0 $W
rm -f $D/gate.sock
cd $D/root
env KARO_PORT=39191 KARO_ALLOW_ANON=1 KARO_GATE=$D/gate.sock timeout $((T+150)) $GATE > $D/$TAG.gate.log 2>&1 &
sleep 2
env KARO_GATE=$D/gate.sock KARO_ALLOW_ANON=1 KARO_WORLD=$W KARO_PERF_STATS=1 KARO_KDS_LOG=1 KARO_LOG_STYLE=karo "$@" timeout $((T+120)) $BIN > $D/$TAG.srv.log 2>&1 &
for i in $(seq 1 120); do grep -q '入口\|待ち受け\|gate' $D/$TAG.srv.log && [ $i -gt 5 ] && break; sleep 1; done
sleep 3
SP=$(pgrep -f "^$BIN" | head -1); GTP=$(pgrep -f "^$GATE" | head -1)
echo $SP > $D/$TAG.pid
KARO_ACT=1 KARO_GAP=${GAP:-100} KARO_SPREAD=${SPREAD:-3000} timeout $((T+60)) ${GTLOAD:-/srv/bulk/work/perf-run/gtload} http://127.0.0.1:39191 $N $T 0 0 > $D/$TAG.bot.log 2>&1 &
BP=$!
sleep 2; GP=$(pgrep -f "^${GTLOAD:-/srv/bulk/work/perf-run/gtload}" | head -1)
rss() { echo $(( $(awk '/VmRSS/{print $2}' /proc/$1/status 2>/dev/null || echo 0) / 1024 )); }
pt() { awk '{s+=$14+$15} END{print s}' /proc/$SP/task/*/stat 2>/dev/null; }
mt() { awk '{print $14+$15}' /proc/$SP/task/$SP/stat 2>/dev/null; }
( sleep $((T*2/3)); a=$(mt); pa=$(pt); t0=$(date +%s.%N); sleep $((T/4)); b=$(mt); pb=$(pt); t1=$(date +%s.%N); echo "本体スレッドの CPU（後半 $((T/4)) 秒）: $(python3 -c "print(f'{($b-$a)*10/(($t1-$t0)*20):.2f} ms/tick・{($b-$a)/($t1-$t0):.0f}%・プロセス全体 {($pb-$pa)/($t1-$t0):.0f}%')")" ) > $D/$TAG.cpu.log 2>&1 &
( while kill -0 $SP 2>/dev/null; do echo "$(date +%s) srv=$(rss $SP)M/$(ps -o pcpu= -p $SP)% bot=$(rss $GP)M"; sleep 10; done ) > $D/$TAG.mem.log 2>&1 &
if [ -n "$PERF" ]; then ( sleep $((T/2)); sudo nice -n 10 perf record -F 499 -t $SP -o $D/$TAG.perf.data -- sleep 25 >/dev/null 2>&1; sudo chown claudeops $D/$TAG.perf.data ) & fi
wait $BP
kill $SP 2>/dev/null; while kill -0 $SP 2>/dev/null; do sleep 1; done; kill $GTP 2>/dev/null; if [ -n "$KEEP" ]; then rm -rf $D/w0; mv $W $D/w0; else rm -rf $W; fi
grep -E '^重さ: [0-9]+ 人' $D/$TAG.srv.log | tail -4 | cut -c1-300
grep -E 'tick の内訳' $D/$TAG.srv.log | tail -2
cat $D/$TAG.cpu.log; tail -1 $D/$TAG.bot.log | cut -c1-120; tail -1 $D/$TAG.mem.log
