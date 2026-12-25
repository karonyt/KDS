#!/bin/bash
# 小さい掃除（vendor/rquickjs-sys/KDS.md）の確かめ: でたらめな物のつながりを作って壊す台本を、元の QuickJS と直した物で流し、
# 残った物の数・片づけの知らせの数・届く物の番号の和が同じかを見る。最後に ASan でも流す
# run.sh <元の rquickjs-sys の quickjs フォルダ（~/.cargo/registry/src/…/rquickjs-sys-0.15.0/quickjs）> [種の数] [出す先]
set -e
cd "$(dirname "$0")"
UP=$1; N=${2:-10}; O=${3:-$(mktemp -d)}; Q=../../vendor/rquickjs-sys/quickjs
[ -f "$UP/quickjs.c" ] || { sed -n 2,4p "$(basename "$0")"; exit 2; }
mkdir -p "$O"
mk() { # mk <quickjs のフォルダ> <名前> <引数…>
    local s=$1 n=$2; shift 2
    gcc -D_GNU_SOURCE -funsigned-char -w -I"$s" "$@" gcstress.c "$s"/{quickjs,libregexp,libunicode,dtoa}.c -o "$O/$n" -lm -lpthread
}
mk "$UP" up -O2
mk "$Q" kds -O2 -DHAVE_YOUNG
mk "$Q" asan -O1 -g -fsanitize=address -fno-omit-frame-pointer -DHAVE_YOUNG -DGC_YOUNG_CHECK
bad=0
for s in $(seq 1 "$N"); do
    a=$("$O/up" graph.js 0 "$s" | grep -v '^#')
    for y in 0 1 3000 20000 150000 1000000; do
        [ "$a" = "$("$O/kds" graph.js $y "$s" | grep -v '^#')" ] || { echo "× 種 $s・小さい掃除 $y バイトごと: 元と違う"; bad=1; }
    done
    "$O/asan" graph.js 4000 "$s" 200 8000 > "$O/asan.out" 2>&1 || { echo "× 種 $s: ASan"; grep -m2 "ERROR\|SUMMARY" "$O/asan.out"; bad=1; }
done
echo "$a" | tail -2
"$O/kds" big.js $((4 << 20))
"$O/kds" shrink.js $((4 << 20))
[ $bad = 0 ] && echo "全部同じ" || exit 1
