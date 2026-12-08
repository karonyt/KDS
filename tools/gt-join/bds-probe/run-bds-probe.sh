#!/bin/bash
# 自分の BDS の写し（sapi2-bds, 39491）を起こし、gt-join の s2probe で入って比べる。止めるのは stop を打って見届ける。
# BDS の写し（/srv/bulk/work/sapi2-bds。development_behavior_packs に S2Probe・worlds/s2 の world_behavior_packs.json に入れる）を使う。
# 2026-12-07 に、これでカメラのスプラインの種類（u8・CatmullRom 0／Linear 1）と照準補助の既定値を確かめた。
# ブロックへの使用（itemStartUseOn の回数）は、BDS が gt-join の使用を受け付けず確かめられていない。
D=/srv/bulk/work/sapi2-bds
cd $D
rm -f fifo; mkfifo fifo
( LD_LIBRARY_PATH=. exec nice -n 15 ./bedrock_server < fifo > bds.log 2>&1 ) &
BP=$!
exec 3>fifo
for i in $(seq 1 600); do grep -q "Server started" bds.log && break; kill -0 $BP || break; sleep 1; done
grep -q "Server started" bds.log || echo "NG 起動せず"
( sleep 6; echo "op Prober" >&3 ) &
KARO_PKDUMP=${PKDUMP:-300} KARO_RAKNET=1 nice -n 15 /srv/bulk/work/sapi2-gt-join 127.0.0.1:39491 Prober ${SECS:-45} ${MODE:-s2probe} > gt.log 2>&1
echo stop >&3
for i in $(seq 1 60); do kill -0 $BP 2>/dev/null || break; sleep 1; done
kill -0 $BP 2>/dev/null && echo "まだ止まっていない" || echo "BDS 停止確認"
exec 3>&-
rm -f fifo
