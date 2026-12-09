#!/bin/bash
# BDS を空いている番号で一時的に起こし、撮影用のパックを入れて、capture-bds で入って、全部撮れたら stop で止める。
#
#   bds-session.sh <BDS のフォルダ> <作業フォルダ> <capture-bds の実行ファイル> <出力フォルダ> [ポート（既定 39400）] [gt-join の実行ファイル]
#
# gt-join を渡すと、同じ BDS のまま「選ぶ（ピック）」の走査（全ブロックを /setblock して BlockPickRequest を送る）もする（pick.log。数分〜十数分）。
# 出力フォルダに入るもの:
#   bds.log               … BDS のコンソール（content-log を含む。TAGS / AD / LK / BSV / PERM / ARCH の行がここに出る）
#   capture/              … capture-bds が写した入室時のパケット（*.bin・index.txt・game_data.json）
# 決まり: BDS に SIGKILL は送らない（止めるのは stop コマンド。終わらなければ待ち続けず、失敗として知らせる）。
#         メモリは systemd-run の scope で上限 3G（user の systemd が無ければ sudo -n。どちらも無ければ上限なしで、警告を出す）。
set -euo pipefail
BDS=$(readlink -f "$1"); W=$2; CAP=$(readlink -f "$3"); OUT=$4; PORT=${5:-39400}; GTJOIN=${6:-}
HERE=$(cd "$(dirname "$0")" && pwd); TOOLS=$(dirname "$HERE")
mkdir -p "$OUT"; OUT=$(readlink -f "$OUT")
if ss -ltnuH 2>/dev/null | grep -qE "[:.]($PORT|$((PORT+1)))\b"; then echo "NG: ポート $PORT/$((PORT+1)) は使われている" >&2; exit 1; fi

capped() { # メモリ上限つきで実行
  if systemd-run --user --scope --quiet -p MemoryMax=3G -p MemorySwapMax=0 true 2>/dev/null; then
    systemd-run --user --scope --quiet -p MemoryMax=3G -p MemorySwapMax=0 "$@"
  elif sudo -n systemd-run --scope --quiet --uid="$(id -u)" --gid="$(id -g)" -p MemoryMax=3G -p MemorySwapMax=0 true 2>/dev/null; then
    sudo -n systemd-run --scope --quiet --uid="$(id -u)" --gid="$(id -g)" -p MemoryMax=3G -p MemorySwapMax=0 "$@"
  else
    echo "警告: メモリ上限（systemd-run）が使えない。上限なしで動かす" >&2; "$@"
  fi
}

# --- 作業用の写し（元の BDS は書き換えない。ワールドや前の実行の跡は写さない）
rm -rf "$W"; mkdir -p "$W"
tar -C "$BDS" --exclude=./worlds --exclude=./development_behavior_packs --exclude=./development_resource_packs --exclude=./bds.lock \
    --exclude=./allowlist.json --exclude=./bds.log -cf - . | tar -C "$W" -xf -
mkdir -p "$W/development_behavior_packs" "$W/worlds/kdsbuild"
chmod +x "$W/bedrock_server"
[ -f "$W/server.properties" ] || : > "$W/server.properties"
prop() { if grep -q "^$1=" "$W/server.properties"; then sed -i "s|^$1=.*|$1=$2|" "$W/server.properties"; else echo "$1=$2" >> "$W/server.properties"; fi; }
prop server-port "$PORT"; prop server-portv6 "$((PORT+1))"; prop transport nethernet   # 1.26.70 の BDS は RakNet で待ち受けない。撮影の道具は NetherNet（TCP の server-port で合図）でつなぐ
sed -i '/^server-udp-ports=/d' "$W/server.properties"
prop online-mode false; prop allow-list false; prop level-name kdsbuild; prop level-seed 1; prop gamemode creative; prop difficulty normal
prop allow-cheats true; prop default-player-permission-level operator; prop content-log-console-output-enabled true; prop content-log-file-enabled false
[ -n "$GTJOIN" ] && { prop level-type FLAT; prop difficulty peaceful; }   # ピックの走査は、敵の湧かない平らなワールドで
prop max-players 4; prop view-distance 8; prop tick-distance 4; prop max-threads 4

# --- 撮影用のパック（どれも script）。world_behavior_packs.json に書く
PACKS=("$TOOLS/bds-block-tags/pack" "$TOOLS/addon-run/alias-dump" "$TOOLS/addon-run/lk-probe" "$HERE/probe")
J="["
for p in "${PACKS[@]}"; do
  n=$(basename "$p"); [ "$n" = pack ] && n=bds-block-tags
  cp -r "$p" "$W/development_behavior_packs/$n"
  u=$(python3 -I -c 'import json,sys;print(json.load(open(sys.argv[1]))["header"]["uuid"])' "$p/manifest.json")
  J="$J{\"pack_id\":\"$u\",\"version\":[1,0,0]},"
done
echo "${J%,}]" > "$W/worlds/kdsbuild/world_behavior_packs.json"

# --- 起こす（stdin は FIFO。stop はここへ書く）
mkfifo "$W/in.fifo"
exec 7<>"$W/in.fifo"
: > "$OUT/bds.log"
( cd "$W" && capped env LD_LIBRARY_PATH=. ./bedrock_server < "$W/in.fifo" > "$OUT/bds.log" 2>&1 ) &
SP=$!
stop_bds() { echo stop >&7 2>/dev/null || true; for _ in $(seq 1 120); do kill -0 "$SP" 2>/dev/null || return 0; sleep 1; done; echo "NG: BDS が stop のあと 120 秒たっても終わらない（SIGKILL は使わない。手で確かめる: $W）" >&2; return 1; }
trap 'stop_bds || true' EXIT
for _ in $(seq 1 180); do grep -q "Server started" "$OUT/bds.log" && break; kill -0 "$SP" 2>/dev/null || { echo "NG: BDS が起動中に終わった" >&2; tail -20 "$OUT/bds.log" >&2; exit 1; }; sleep 1; done
grep -q "Server started" "$OUT/bds.log" || { echo "NG: 起動しない" >&2; exit 1; }
echo "BDS 起動（ポート $PORT）"

# --- 入室（パケットを写す。入ると lk-probe・probe が動く）
# 合図の口（TCP）は起動のすぐあとには開いていないことがあるので、何度か試す
ok=0
for _ in $(seq 1 3); do
  rm -rf "$OUT/capture"
  if CAPTURE_ALL=165 "$CAP" "http://127.0.0.1:$PORT" "$OUT/capture" 12 > "$OUT/capture.log" 2>&1; then ok=1; break; fi
  sleep 5
done
[ "$ok" = 1 ] || { echo "NG: capture-bds が入れなかった" >&2; tail -5 "$OUT/capture.log" >&2; exit 1; }
for m in "TAGS-END" "AD END" "LK DONE" "BSV END" "PERM END" "ARCH END"; do
  for _ in $(seq 1 240); do grep -q "$m" "$OUT/bds.log" && break; sleep 1; done
  grep -q "$m" "$OUT/bds.log" || { echo "NG: BDS のログに '$m' が出ない（パックが読まれていない？）" >&2; exit 1; }
done
if [ -n "$GTJOIN" ]; then
  # 全ブロックの名前は TAGS 行（BlockTypes.getAll）から。置いて選ぶのを 1 つずつ
  sed -n 's/.*\] TAGS minecraft:\([^ ]*\).*/\1/p' "$OUT/bds.log" | grep -vx -e water -e flowing_water -e lava -e flowing_lava -e bubble_column | sort -u > "$OUT/pick-list.txt"   # 流れる物は置くと足場ごと流れるので走査しない（pick-table.py が "-" にする）
  [ -n "${PICK_LIMIT:-}" ] && { head -n "$PICK_LIMIT" "$OUT/pick-list.txt" > "$OUT/pick-list.part" && mv "$OUT/pick-list.part" "$OUT/pick-list.txt"; }
  { echo stone; cat "$OUT/pick-list.txt"; } > "$OUT/pick-list.part" && mv "$OUT/pick-list.part" "$OUT/pick-list.txt"   # 先頭の 1 つは読み込み待ちで空振りするので捨て石
  echo "ピックの走査: $(wc -l < "$OUT/pick-list.txt") ブロック"
  ( KARO_RAKNET=1 KARO_PICK_LIST="$OUT/pick-list.txt" KARO_PICK_WAIT=600 KARO_PICK_DEBUG=${PICK_DEBUG:-} KARO_PKDUMP=${PICK_PKDUMP:-} KARO_PICK_AIR_FIRST=1 KARO_PICK_NO_CLEAR=${PICK_NO_CLEAR:-} KARO_PICK_BASE="${PICK_BASE:-0,100,0}" "$GTJOIN" "127.0.0.1:$PORT" Picker 3300 pick > "$OUT/pick.log" 2>&1 ) &
  GP=$!
  for _ in $(seq 1 3300); do grep -q "PICK 終わり" "$OUT/pick.log" && break; kill -0 "$GP" 2>/dev/null || break; sleep 1; done
  grep -q "PICK 終わり" "$OUT/pick.log" || { echo "NG: ピックの走査が終わらない" >&2; kill "$GP" 2>/dev/null || true; exit 1; }
  kill "$GP" 2>/dev/null || true; wait "$GP" 2>/dev/null || true
fi
echo "撮影おわり。stop で止める"
stop_bds
trap - EXIT
exec 7>&-
echo "BDS 停止"
