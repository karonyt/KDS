#!/bin/bash
# runres2.sh <古い karo-server> <新しい karo-server> <karo-gate> <印>: 本番と同じ入れ替え。
# 入口 1 つ + 本体（古い版）を起こし、ボットが RESUME-READY を出したら実行ファイルを新しい版に置き換えて USR1（止めずに入れ替え）
SP=${LEGACY_WORK:-/srv/bulk/work/legacy-inv}
OLD=$1; NEW=$2; GATE=$3; TAG=$4
T=$SP/res-$TAG
rm -rf $T; mkdir -p $T/bin; cp -r $SP/kroot $T/root; cp -r $SP/w-k0 $T/wa
cp $OLD $T/bin/karo-server; cp $GATE $T/bin/karo-gate
mkfifo $T/ina; (sleep 200 > $T/ina &)
cd $T
KARO_PORT=39541 KARO_UDP_PORT=39542 KARO_ALLOW_ANON=1 KARO_GATE_SERVERS="a=$T/a.sock" $T/bin/karo-gate > $T/gate.log 2>&1 &
GP=$!
sleep 1
( cd $T/root && KARO_KDS_LOG=1 KARO_LOG_REPEAT=0 KARO_ROOT=$T/root KARO_WORLD=$T/wa KARO_OFFLINE=1 KARO_ALLOW_ANON=1 KARO_GATE=$T/a.sock KARO_GATE_SERVER_COMMAND=all exec $T/bin/karo-server < $T/ina > $T/server-a.log 2>&1 ) &
echo $! > $T/pid-a
timeout 90 bash -c "until [ \$(grep -c '本体がつないだ' '$T/gate.log') -ge 1 ]; do sleep 0.5; done"
(sleep 6; echo "op Alice" > $T/ina) &
( timeout 120 bash -c "until grep -aq 'RESUME-READY' '$T/bot.log' 2>/dev/null; do sleep 0.3; done"; sleep 2
  cp $NEW $T/bin/karo-server.new && chmod +x $T/bin/karo-server.new && mv $T/bin/karo-server.new $T/bin/karo-server
  echo "実行ファイルを置き換えて USR1 を送る $(date +%T) $(sha256sum $T/bin/karo-server | cut -c1-12)" >> $T/note.log; kill -USR1 "$(cat $T/pid-a)" ) &
KARO_LEGACY=resume KARO_LEGACY_NOTP=1 timeout 150 $SP/gtj-legacy http://127.0.0.1:39541 Alice 90 legacy > $T/bot.log 2>&1
timeout 2 bash -c "echo stop > '$T/ina'"; sleep 3
kill "$(cat $T/pid-a)" 2>/dev/null; pkill -f "$T/bin/karo-server" 2>/dev/null; sleep 1; kill $GP 2>/dev/null
grep -a "^LG " $T/bot.log
echo "panic: a=$(grep -aci panic $T/server-a.log) gate=$(grep -aci panic $T/gate.log)"
cat $T/note.log
