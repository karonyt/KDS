#!/bin/bash
# run.sh <サーバーの URL> <印> <サーバーのログ> [bot 数=6] [名前...]
# bot を並べて流し、ブロックごとの結果を <印>.tsv に出す（作業場所は KARO_EW_OUT、既定 /srv/bulk/work/fix-farmoff-run/ew）
URL=$1; TAG=$2; SLOG=$3; N=${4:-6}; shift $(( $# < 4 ? $# : 4 ))
D=$(cd "$(dirname "$0")" && pwd); OUT=${KARO_EW_OUT:-/srv/bulk/work/fix-farmoff-run/ew}; GTJ=${KARO_GTJ:-/srv/bulk/work/fix-farmoff-run/gtj/gtjoin}
mkdir -p $OUT; L0=$(wc -l < "$SLOG")
logs=()
for b in $(seq 0 $((N-1))); do
  P="$(python3 $D/eyewater.py gen $b $N "$@")"
  cnt=$(echo "$P" | tr '|' '\n' | grep -c '^!say B ')
  KARO_PROBE="$P" KARO_DIAL_SECS=60 timeout $((cnt*6+120)) $GTJ $URL Ew$b $((cnt*5+60)) probe > $OUT/$TAG-$b.log 2>&1 &
  logs+=($OUT/$TAG-$b.log)
  sleep 2
done
wait
tail -n +$L0 "$SLOG" > $OUT/$TAG-server.log
python3 $D/eyewater.py sum "${logs[@]}" --server $OUT/$TAG-server.log > $OUT/$TAG.tsv
echo "$OUT/$TAG.tsv $(($(wc -l < $OUT/$TAG.tsv)-1)) 件"
