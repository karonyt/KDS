#!/bin/bash
# flow-run.sh <URL> <印> <サーバーのログ> <名前の一覧ファイル...>  1 ファイル 100 種まで。結果は <印>-flow.tsv
URL=$1; TAG=$2; SLOG=$3; shift 3
D=$(cd "$(dirname "$0")" && pwd); OUT=${KARO_EW_OUT:-/srv/bulk/work/fix-farmoff-run/ew}; GTJ=${KARO_GTJ:-/srv/bulk/work/fix-farmoff-run/gtj/gtjoin}
: > $OUT/$TAG-flow.tsv
for f in "$@"; do
  N=$(cat $f | tr '\n' ' ')
  L0=$(wc -l < "$SLOG")
  KARO_PROBE="$(python3 $D/flow.py gen $N)" KARO_DIAL_SECS=60 timeout 300 $GTJ $URL Flo 200 probe > $OUT/$TAG-flow-$(basename $f).log 2>&1
  tail -n +$L0 "$SLOG" > $OUT/$TAG-flow-$(basename $f)-server.log
  python3 $D/flow.py sum $OUT/$TAG-flow-$(basename $f)-server.log $N | grep -v '^block' >> $OUT/$TAG-flow.tsv
done
echo "$OUT/$TAG-flow.tsv $(wc -l < $OUT/$TAG-flow.tsv) 件"
