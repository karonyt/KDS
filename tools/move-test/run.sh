#!/bin/bash
# ロード画面なしのサーバー移動の通し試験: 入口 1 つ + 本体 2 つ（a・b。別のワールド）を手元で起こし、
# gt-join-2670 の cmd モードで KARO_CMDS を流す。
#
# 使い方: run.sh <新しい作業フォルダ> <秒> <出力>
#   BIN    karo-gate・karo-server のあるフォルダ（既定 target/release）
#   WORLD  もとにするワールド（a・b それぞれに写す）
#   ROOT   KARO_ROOT（server.properties・パック。a・b で同じにする＝アイテム・ブロックの一覧が同じ）
#   GT     gt-join-2670 のフォルダ
#   KARO_CON_A / KARO_CON_B  それぞれのコンソールへ、入って 8 秒後から打つもの（; 区切り。@N は N 秒待つ・!usr1 は入れ替え）
#   KARO_BOB_CMDS  あれば 2 人目（Bob。a に居続ける）も入れる。記録は <出力>.bob
# 例: KARO_CMDS="say a|…|server b|say w|…|server a|say END" KARO_CON_A="execute at Alice run summon pig ~2 ~ ~" run.sh /tmp/mv1 42 /tmp/mv1.log
#     見るもの: 入口の「conn=1 を a → b へ渡す」・クライアントの「カメラ fade」「消えた」「出た」・切断と ChangeDimension が無いこと
T=$1; S=$2; OUT=$3
[ -e "$T" ] && { echo "もうある: $T"; exit 1; }
HERE=$(cd "$(dirname "$0")/../.." && pwd)
B=${BIN:-$HERE/target/release}; W=${WORLD:?WORLD}; R=${ROOT:?ROOT}; G=${GT:?GT}
mkdir -p "$T"; cp -r "$W" "$T/wa"; cp -r "$W" "$T/wb"
mkfifo "$T/ina" "$T/inb"; (sleep $((S+90)) > "$T/ina" &); (sleep $((S+90)) > "$T/inb" &)
cd "$T"
KARO_PORT=39541 KARO_UDP_PORT=39542 KARO_ALLOW_ANON=1 KARO_GATE_SERVERS="a=$T/a.sock,b=$T/b.sock" "$B/karo-gate" > "$T/gate.log" 2>&1 &
GP=$!
sleep 1
for n in a b; do
  KARO_ROOT=$R KARO_WORLD=$T/w$n KARO_OFFLINE=1 KARO_ALLOW_ANON=1 KARO_GATE=$T/$n.sock KARO_GATE_SERVER_COMMAND=all \
    "$B/karo-server" < "$T/in$n" > "$T/server-$n.log" 2>&1 &
  echo $! > "$T/pid-$n"
done
timeout 90 bash -c "until [ \$(grep -c '本体がつないだ' '$T/gate.log') -ge 2 ]; do sleep 0.5; done"
con() { local IFS=';'; for c in $2; do case "$c" in @*) sleep "${c#@}";; !usr1) kill -USR1 "$(cat "$3")";; *) echo "$c" > "$1";; esac; done; }
(sleep 8; echo "op Alice" > "$T/ina"; con "$T/ina" "$KARO_CON_A" "$T/pid-a") &
(sleep 8; echo "op Alice" > "$T/inb"; con "$T/inb" "$KARO_CON_B" "$T/pid-b") &
if [ -n "$KARO_BOB_CMDS" ]; then
  (cd "$G"; sleep 3; KARO_CMDS="$KARO_BOB_CMDS" KARO_MOVE_LOG=1 KARO_TS=1 KARO_NO_PACKS=1 timeout $((S+20)) ./gt-join-2670 http://127.0.0.1:39541 Bob $((S-8)) cmd > "$OUT.bob" 2>&1) &
fi
(cd "$G"; KARO_MOVE_LOG=1 KARO_SND_DATA=1 KARO_TS=1 KARO_NO_PACKS=1 timeout $((S+30)) ./gt-join-2670 http://127.0.0.1:39541 Alice "$S" cmd > "$OUT" 2>&1)
# 止まった本体の入力へ書くと待ち続けるので、時間を切る
timeout 2 bash -c "echo stop > '$T/ina'"; timeout 2 bash -c "echo stop > '$T/inb'"; sleep 3
for n in a b; do kill "$(cat "$T/pid-$n")" 2>/dev/null; done; sleep 1; kill $GP 2>/dev/null
echo "panic: a=$(grep -ci panic "$T/server-a.log") b=$(grep -ci panic "$T/server-b.log") gate=$(grep -ci panic "$T/gate.log")"
