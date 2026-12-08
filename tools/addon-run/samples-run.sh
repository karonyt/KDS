#!/bin/bash
# run.sh <パックのフォルダ名> [秒]: 見本のパック 1 つを karo-server で起こし、gt-join samples で遊んで止める。
# 通信は止める（KARO_SCRIPT_NET_ALLOW は空）。出力は /srv/bulk/work/sapi2-samples/out/<名前>.*
P=$1; SECS=${2:-40}
PK=/srv/bulk/work/sapi2-samples/packs
O=/srv/bulk/work/sapi2-samples/out; mkdir -p $O
W=/srv/bulk/work/sapi2-samples/world; R=/srv/bulk/work/sapi2-samples/root
BIN=/srv/bulk/work/sapi2-server
# 前の自分のサーバーが残っていれば終わるまで待つ
while pgrep -f "^$BIN" >/dev/null; do sleep 1; done
rm -rf $W && cp -r /srv/bulk/work/kwf-test $W
mkdir -p $R && cp /srv/bulk/work/sapi2-run/server.properties /srv/bulk/work/sapi2-run/permissions.json $R/ 2>/dev/null
python3 - "$PK/$P" "$W" > $O/$P.env <<'PY'
import json, sys, os, glob
pk, w = sys.argv[1], sys.argv[2]
h = json.load(open(pk + "/manifest.json"))["header"]
json.dump([{"pack_id": h["uuid"], "version": h["version"]}], open(w + "/world_behavior_packs.json", "w"))
def ids(sub, key):
    out = []
    for f in glob.glob(pk + "/" + sub + "/**/*.json", recursive=True):
        try:
            j = json.load(open(f))
        except Exception:
            continue
        for k, v in j.items():
            if isinstance(v, dict) and "description" in v and "identifier" in v["description"]:
                out.append(v["description"]["identifier"])
    return ",".join(sorted(set(out)))
print("KARO_SAMPLE_ITEMS=" + ids("items", "minecraft:item"))
print("KARO_SAMPLE_BLOCKS=" + ids("blocks", "minecraft:block"))
print("KARO_SAMPLE_ENTITIES=" + ids("entities", "minecraft:entity"))
PY
cd $R
env KARO_SCRIPTS=1 KARO_SCRIPT_NET_ALLOW= KARO_ROOT=$R KARO_BP_DIRS=$PK KARO_SCRIPT_MISSING_DUMP=$O/$P.missing \
  KARO_PORT=39471 KARO_UDP_PORT=39472 KARO_ALLOW_ANON=1 KARO_WORLD=$W nice -n 15 $BIN > $O/$P.server.log 2>&1 &
SP=$!
for i in $(seq 1 600); do ss -ltn | grep -q ":39471 " && break; kill -0 $SP 2>/dev/null || break; sleep 0.2; done
sleep 1
env $(cat $O/$P.env | tr '\n' ' ') nice -n 15 /srv/bulk/work/sapi2-gt-join http://127.0.0.1:39471 Tester $SECS samples > $O/$P.gt.log 2>&1
kill $SP; wait $SP 2>/dev/null
L=$O/$P.server.log
E=$(grep -cE '^script: .*(Error|error|エラー|失敗|例外|Promise)|\[Scripting\] エラー|panicked' $L)
M=$(awk -F'\t' '{s+=$1} END{print NR"種"s+0"回"}' $O/$P.missing 2>/dev/null)
echo "$P エラー=$E 未実装=$M 起動=$(grep -c 'パックを起こした' $L)"
