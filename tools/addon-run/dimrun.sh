#!/bin/bash
# dimrun.sh <出力名> [秒] [new]: karo-server に CustomDim + DimProbe を入れて起こし、gt-join で入って 180/61 を撮る。
# パックの置き場 PK に CustomDim（samples-build.py の custom_dimensions）と DimProbe（tools/addon-run/dim-probe）を置く
# new のときワールドを作り直す（再起動の確かめは new なしでもう 1 回）
N=$1; SECS=${2:-40}
PK=/srv/bulk/work/sapi2-dimcap/packs
O=/srv/bulk/work/sapi2-dimcap/out; mkdir -p $O
W=/srv/bulk/work/sapi2-dimcap/world; R=/srv/bulk/work/sapi2-samples/root
BIN=${BIN:-/srv/bulk/work/sapi2-server-dim}
while pgrep -f "^$BIN" >/dev/null; do sleep 1; done
if [ "$3" = new ]; then rm -rf $W && cp -r /srv/bulk/work/kwf-test $W; rm -f $W/dims.json; fi
echo '[{"pack_id":"942979ee-53e8-4488-a830-93b8da3431d4","version":[1,0,0]},{"pack_id":"5d0c8c38-7a39-4c51-9d55-2b0f7d0a1001","version":[1,0,0]}]' > $W/world_behavior_packs.json
cd $R
env KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW= KARO_ROOT=$R KARO_BP_DIRS=$PK KARO_SCRIPT_MISSING_DUMP=$O/$N.missing \
  KARO_PORT=39471 KARO_UDP_PORT=39472 KARO_ALLOW_ANON=1 KARO_WORLD=$W nice -n 15 $BIN > $O/$N.server.log 2>&1 &
SP=$!
for i in $(seq 1 600); do ss -ltn | grep -q ":39471 " && break; kill -0 $SP 2>/dev/null || break; sleep 0.2; done
sleep 1
KARO_PKDUMP=180,61 nice -n 15 /srv/bulk/work/sapi2-gt-join http://127.0.0.1:39471 Prober $SECS idle > $O/$N.gt.log 2>&1
sleep 2
kill $SP; wait $SP 2>/dev/null
grep -E 'S2P|独自の次元|panicked|^script: .*(Error|error)' $O/$N.server.log | cut -c1-220
grep -E '^RAW|次元の変更|チャンク dim' $O/$N.gt.log | cut -c1-400
cat $O/$N.missing 2>/dev/null
