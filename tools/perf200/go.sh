#!/bin/bash
# go.sh <D の中の本体の名前> <tag> <秒> [本体へ渡す env...]: run.sh を MemoryMax=4G の scope で 1 本だけ（前の本体が残っていれば待つ）。
# 例: ./go.sh karo-l2 l2r0 300 KARO_REGIONS=0
D=${D:-/srv/bulk/work/perf200c-run}; B=$1; TAG=$2; T=${3:-300}; shift 3
while pgrep -x "$(basename $B | cut -c1-15)" >/dev/null || pgrep -x karo-gate >/dev/null; do sleep 3; done
timeout 1800 sudo -E systemd-run --scope -q -p MemoryMax=4G --uid=claudeops --gid=claudeops env PERF=1 WDIR=${WDIR:-/dev/shm} SPREAD=${SPREAD:-3000} GAP=150 $(cd "$(dirname "$0")" && pwd)/run.sh $D/$B 200 $T $TAG "$@" > $D/$TAG.out 2>&1
cut -c1-500 $D/$TAG.out
