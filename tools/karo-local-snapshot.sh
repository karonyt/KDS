#!/bin/bash
# karo（KWF）のワールドの手元控えを、止まっている間に取る（bds-local-snapshot.sh の KWF 版。2026-12-08）
#
#   karo-local-snapshot.sh <名前> <ワールドのディレクトリ> [残す数]
#
# 置き場所・使い方は bds-local-snapshot.sh と同じ（~/backup/world-local/<名前>/<日時>、latest、ExecStartPre=- で呼ぶ）。
# - KWF のリージョン（.kwr）は保存のたびに同じファイルの中を書き換える（頭の表を上書き）。
#   なので本番のファイルへのハードリンクは使わず、必ず実体を写す。
#   ただし前の控えと同じ中身のファイルは、前の控えへのハードリンクにする（rsync --link-dest。控え同士なので後から変わらない）。
# - karo / BDS が動いていたら何もしない（稼働中の写しは使わない）。
# - 書きかけの保存が残っていたら（*.pending・save-journal.json）控えない。起動して karo が片付けてから次の回に取る。
# - 頭の形（KWR1・KWG2）と大きさだけ確かめる（中身の CRC まで読むのは karo-world check。全体を読むので起動前にはやらない）。
# - 失敗しても起動は止めない（ExecStartPre=- で呼ぶ）。
set -euo pipefail
NAME="${1:?name}"; WORLD="${2:?world dir}"; KEEP="${3:-4}"
WORLD="$(readlink -f "$WORLD")"
ROOT="${KARO_SNAP_ROOT:-$HOME/backup/world-local}/$NAME"
log() { echo "[$(date -Iseconds)] karo-local-snapshot[$NAME]: $*" >&2; }
[ -f "$WORLD/kwf.json" ] || { log "KWF のワールドではありません（kwf.json が無い）: $WORLD"; exit 1; }
# 動いているか: cwd がワールドの 1 つ上・2 つ上（BDS の置き方 worlds/<名前>）で、karo か BDS の実行ファイル
for proc in /proc/[0-9]*; do
  cwd=$(readlink -f "$proc/cwd" 2>/dev/null || true)
  [ "$cwd" = "$(dirname "$WORLD")" ] || [ "$cwd" = "$(dirname "$(dirname "$WORLD")")" ] || continue
  exe=$(basename "$(readlink "$proc/exe" 2>/dev/null || true)"); exe=${exe% (deleted)}
  case "$exe" in bedrock_server|bedrock_server.*|karo-server|karo-server.*) log "サーバーが動いています (PID ${proc##*/} $exe)。控えません"; exit 1 ;; esac
done
if [ -e "$WORLD/save-journal.json" ] || [ -n "$(find "$WORLD" -name '*.pending' -print -quit)" ]; then
  log "書きかけの保存が残っています。控えません（起動後に karo が片付ける）"; exit 1
fi
bad=0
while IFS= read -r -d '' f; do
  if [ "$(stat -c %s "$f")" -lt 16408 ] || [ "$(head -c4 "$f")" != KWR1 ]; then log "リージョンの頭がおかしい: $f"; bad=$((bad+1)); fi
done < <(find "$WORLD/region" -name '*.kwr' -print0 2>/dev/null)
if [ -f "$WORLD/globals.kwg" ] && [ "$(head -c4 "$WORLD/globals.kwg")" != KWG2 ]; then log "globals.kwg の頭がおかしい"; bad=$((bad+1)); fi
[ "$bad" -eq 0 ] || { log "壊れている可能性があるので控えません（$bad 件）"; exit 1; }
stamp=$(date +%Y%m%d-%H%M%S); dest="$ROOT/$stamp"; tmp="$ROOT/.incoming-$stamp"
mkdir -p "$ROOT"
rm -rf "$ROOT"/.incoming-*
link=(); [ -d "$ROOT/latest/" ] && link=(--link-dest="$ROOT/latest/")
sync -f "$WORLD"
rsync -a "${link[@]}" "$WORLD/" "$tmp/"
sync -f "$tmp"
mv "$tmp" "$dest"; ln -sfn "$stamp" "$ROOT/latest"
log "控えました: $dest ($(find "$dest" -type f | wc -l) ファイル・新しく写した分 $(find "$dest" -type f -links 1 | wc -l) 個)"
ls -1d "$ROOT"/2* 2>/dev/null | sort | head -n -"$KEEP" | while read -r old; do rm -rf "$old"; log "古い控えを消しました: $old"; done
