#!/bin/bash
# script-flow.sh <URL> <サーバーのログ> <出力> : 流れる水・溶岩の ScriptAPI の見え方（typeId・permutation・matches・getBlocks・
# setType・BlockTypes）を bot で流して「印 項目 値」を出力へ。試験パックは script_flow_pack.js（ohtest）
# 比べる: python3 script_flow_cmp.py <BDS の出力> <KDS の出力>
URL=$1; LOG=$2; OUT=$3; D=$(cd "$(dirname "$0")" && pwd); L0=$(wc -l < $LOG)
KARO_PROBE="$(python3 $D/script_flow_cmds.py probe)" KARO_GAP=120 KARO_DIAL_SECS=60 timeout 120 ${KARO_GTJ:-/srv/bulk/work/fix-farmoff-run/gtj/gtjoin} $URL Cat 100 probe > $OUT.bot 2>&1
sleep 1
tail -n +$L0 $LOG | grep -a " FL " | sed 's/.* FL //' > $OUT
wc -l < $OUT
