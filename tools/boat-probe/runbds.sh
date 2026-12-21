#!/bin/bash
# runbds.sh <tag> <mode> <秒> [env...]: BDS 1.26.70.3 を新しい平らなワールドで起こし、gtb の場面を流す
R=/srv/bulk/work/boat-1218; B=/srv/bulk/work/bds-1.26.70.3; TAG=$1; M=$2; T=$3; shift 3
D=$R/bds-$TAG; rm -rf $D; mkdir -p $D; cd $D
for n in data definitions resource_packs behavior_packs; do ln -s $B/$n $n; done
cp $B/permissions.json $B/allowlist.json .
printf 'server-name=boat\nonline-mode=false\nallow-cheats=true\ngamemode=survival\nlevel-name=w\nlevel-type=FLAT\nserver-port=39791\nserver-portv6=39792\nenable-lan-visibility=false\nview-distance=6\ntick-distance=4\nmax-players=4\ndefault-player-permission-level=operator\ncontent-log-console-output-enabled=true\n' > server.properties
mkfifo in
sudo systemd-run --scope -q -p MemoryMax=3G --uid=1001 --gid=1001 --unit=boat18-bds-$TAG env -C $D LD_LIBRARY_PATH=$B nice -n 10 $B/bedrock_server < in > $D/bds.log 2>&1 &
exec 3>in
for i in $(seq 1 240); do grep -q "Server started" bds.log && break; sleep 0.5; done
sleep 2
env "$@" KARO_NO_PACKS=1 timeout $((T+30)) $R/gtb http://127.0.0.1:39791 Alice $T $M > $R/$TAG.log 2>&1
echo stop >&3; sleep 8; exec 3>&-
sudo systemctl stop boat18-bds-$TAG.scope 2>/dev/null; true
echo done $TAG
