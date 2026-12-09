#!/bin/bash
# KDS の data/ を、Mojang などの配布物から作って、ビルドまで通す（1 本のコマンド）。
#
#   tools/build-all.sh --bds <BDS 1.26.66.1 の Linux 版のフォルダか zip> [options]
#   tools/build-all.sh --accept-eula [options]        … BDS を公式の URL から取る（EULA に同意した人だけ）
#
# なぜ要るか: data/ の 146 ファイル（bp/ は 82 個・あとは vanilla/1.26.66 の表・bds/*.bin・java/・block_upgrade/ など）は cargo build のときに include_bytes! で埋め込む。公開版 (karonyt/KDS) の git には data/ を入れていない
# （Mojang の配布物から作るもので、再配布しないため）。このスクリプトが、決まった版・決まった commit の入力から data/ を作る。
#
# options:
#   --bds <path>        手元の BDS（フォルダか zip）。1.26.66.1 の Linux 版（bedrock_server・behavior_packs・resource_packs が入ったもの）
#   --accept-eula       --bds が無いとき、公式 URL から BDS を取る。Minecraft の EULA（https://minecraft.net/eula）とプライバシーポリシー
#                       （https://go.microsoft.com/fwlink/?LinkId=521839）に同意したときだけ付ける
#   --out <dir>         data/ を作る場所（既定: このリポジトリの data）
#   --cache <dir>       ダウンロード・作業用（既定: $KDS_BUILD_CACHE か ~/.cache/kds-build-all）。2 回目からはダウンロードを省く。約 1.5GB
#   --port <n>          撮影用 BDS の待ち受け番号（既定 39400。n と n+1 を使う。起こすのは数十秒で、終わったら stop で止める）
#   --static <dir>      Mojang 由来でないもの（KaroEarth のアドオン向けの Java 表など）を置いた所（既定: tools/build-all/static）
#   --scan-pick         選ぶ（ピック）の表 pick.tsv を、BDS で全ブロックを置いて選んで作り直す（約 20〜30 分）。付けなければ static/pick.tsv（同じやり方で撮った物）を使う
#   --no-build          data/ を作るだけで cargo build はしない
#   --jobs <n>          cargo の並列数（既定 4）。CARGO_TARGET_DIR を環境で与えれば出力先を変えられる
#   -h, --help
#
# 要るもの: bash・git・curl・tar・unzip・python3 (3.9+)・cargo。Go と JDK 25 は無ければキャッシュへ取ってくる（どちらも公式の配布。版と sha256 を固定）。
# 目安（このリポジトリを作っている機・8 コア・初回）: data の生成だけで約 4 分（BDS の撮影 1 分弱・Go のビルド 1 分・Java の生成 1 分）+ cargo build --release。
#   ディスクはキャッシュ約 1.5GB（BDS の zip を取るときは +0.4GB）。メモリは BDS が 3G まで・Java の生成が 1G まで・Go のビルドが 3G まで。
# 重い処理は 1 本ずつ流す（並べない）。BDS には SIGKILL を送らない（stop で止める）。トークン類は使わない・出さない。
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)       # tools/
REPO=$(dirname "$HERE")
B="$HERE/build-all"
BDS_ARG=""; EULA=0; OUT="$REPO/data"; CACHE="${KDS_BUILD_CACHE:-$HOME/.cache/kds-build-all}"; PORT=39400; STATIC="$B/static"; DOBUILD=1; JOBS=4; SCANPICK=0
while [ $# -gt 0 ]; do
  case "$1" in
    --bds) BDS_ARG=$2; shift 2;;
    --accept-eula) EULA=1; shift;;
    --out) OUT=$2; shift 2;;
    --cache) CACHE=$2; shift 2;;
    --port) PORT=$2; shift 2;;
    --static) STATIC=$2; shift 2;;
    --scan-pick) SCANPICK=1; shift;;
    --no-build) DOBUILD=0; shift;;
    --jobs) JOBS=$2; shift 2;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0;;
    *) echo "知らない引数: $1（--help を見て）" >&2; exit 2;;
  esac
done

# ---------------------------------------------------------------- 固定した入力（版・commit・sha）
BDS_VERSION=1.26.70.3
BDS_URL="https://www.minecraft.net/bedrockdedicatedserver/bin-linux/bedrock-server-$BDS_VERSION.zip"
DRAGONFLY_COMMIT=0f9a3a5736267db60bf46e92d408f81be1de9a64                  # df-mc/dragonfly（MIT）
SCHEMA_COMMIT=1077ee640ed39f60266f7a7c8ab331ef76d7931e                     # pmmp/BedrockBlockUpgradeSchema（CC0-1.0）
GEYSER_MAPPINGS_COMMIT=6e7d6c55736f8363535434d02b0391f202e9b399            # GeyserMC/mappings（MIT）
GEYSER_VANILLA_ENTITIES_COMMIT=07e7ecc42945e660d9654b01ad93b8656f490ef2    # GeyserMC/Geyser（MIT）VanillaEntities.java
GEYSER_BEDROCK_DEFS_COMMIT=8f6a9d20b05c302282f9496314b7c18cf6d4cc53        # 同 BedrockEntityDefinitions.java
MCDATA_BEDROCK_COMMIT=b43925ca90babfd63745de4bbcd84feb35c1b40c             # PrismarineJS/minecraft-data（MIT）data/bedrock/1.26.60
MCDATA_PC_COMMIT=312f3cada17a7d9e2e1a1834fe26f17296163096                  # 同 data/pc/26.3（PR #1345 の先頭）
BEDROCK_SAMPLES_TAG=v1.26.70.3                                             # Mojang/bedrock-samples（resource_pack の JSON だけ読む）
GOPHERTUNNEL_COMMIT=50defa730ee5f2e77ad2bf3973d3bdc9a3ac05ba                      # Sandertv/gophertunnel（MIT）1.26.70（protocol 2259）対応。撮影の道具が使う
GOPHERTUNNEL_TAG=v1.63.0                                                   # Sandertv/gophertunnel（MIT）skin_geometry.json
JAVA_SERVER_26_3_SHA1=33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c             # Mojang の Java 版 server.jar 26.3（データとして読むだけ）
JAVA_SERVER_26_4_SHA1=61082a6d523bb729ae1e775a0c3c74bdee576c27             # 同 26.4（地形だけ。統合版 1.26.70 と同じ「氷の洞窟」が入っている。入口 src/java の表は 26.3 のまま）
JAVA_SERVER_1_21_11_SHA1=64bb6d763bed0a9f1d632ec347938594144943ed          # 同 1.21.11
JDK_URL="https://github.com/adoptium/temurin25-binaries/releases/download/jdk-25.0.5.1%2B2/OpenJDK25U-jdk_x64_linux_hotspot_25.0.5.1_2.tar.gz"
JDK_SHA256=760f91b22c3efc9bd1b64ff950598231be82928cc807e30691a0e7a2995a62c0
GO_URL="https://go.dev/dl/go1.27.4.linux-amd64.tar.gz"
GO_SHA256=7226736c2339719cda28fbf3a54d71aa63bcefe376e98cef00034268dab24840
VANILLA=vanilla/1.26.66

# ---------------------------------------------------------------- 道具
T0=$(date +%s); STEP_T=$T0
say() { local n; n=$(date +%s); printf '\n[%3ds] == %s\n' "$((n-T0))" "$*"; }
die() { echo "NG: $*" >&2; exit 1; }
[ -d "$HOME/.cargo/bin" ] && case ":$PATH:" in *":$HOME/.cargo/bin:"*) ;; *) PATH="$HOME/.cargo/bin:$PATH";; esac
need() { command -v "$1" >/dev/null 2>&1 || die "$1 が無い（$2）"; }
for c in git:git curl:curl tar:tar unzip:unzip python3:python3 sha1sum:coreutils sha256sum:coreutils; do need "${c%%:*}" "${c##*:} を入れる"; done
[ "$DOBUILD" = 0 ] || need cargo "Rust: https://rustup.rs"
python3 -c 'import sys; sys.exit(0 if sys.version_info >= (3, 9) else 1)' || die "python3 は 3.9 以上"
mkdir -p "$CACHE"/{dl,src,work,run,bin,stage}; CACHE=$(readlink -f "$CACHE"); OUT=$(mkdir -p "$OUT" && readlink -f "$OUT")
STAGE="$CACHE/stage/data"; rm -rf "$STAGE"; mkdir -p "$STAGE/$VANILLA" "$STAGE/java/26.3" "$STAGE/block_upgrade"
V="$STAGE/$VANILLA"
UA="Mozilla/5.0 (X11; Linux x86_64) kds-build-all"

dl() { # dl <url> <出力> [sha1:... | sha256:...]
  local url=$1 out=$2 sum=${3:-}
  if [ ! -f "$out" ]; then curl -fL --retry 3 -sS -A "$UA" -o "$out.part" "$url" && mv "$out.part" "$out"; fi
  case "$sum" in
    sha1:*) [ "$(sha1sum "$out" | cut -d' ' -f1)" = "${sum#sha1:}" ] || { rm -f "$out"; die "sha1 が合わない: $url"; };;
    sha256:*) [ "$(sha256sum "$out" | cut -d' ' -f1)" = "${sum#sha256:}" ] || { rm -f "$out"; die "sha256 が合わない: $url"; };;
  esac
}
gh_archive() { # gh_archive <owner/repo> <commit> <展開先> ... commit 固定の tarball を展開（既にあれば省く）
  local dest="$CACHE/src/$3"
  if [ ! -d "$dest" ]; then
    dl "https://github.com/$1/archive/$2.tar.gz" "$CACHE/dl/$3-$2.tar.gz"
    mkdir -p "$dest.tmp"; tar -xzf "$CACHE/dl/$3-$2.tar.gz" -C "$dest.tmp" --strip-components=1; mv "$dest.tmp" "$dest"
  fi
}
capped() { # メモリ上限つき（user の systemd → sudo -n → 上限なし）。使い方: capped 2G コマンド...（環境変数は env で渡し直す）
  local m=$1; shift
  local E=(env PATH="$PATH" HOME="$HOME" GOPATH="${GOPATH:-}" GOFLAGS="${GOFLAGS:-}" GOTOOLCHAIN="${GOTOOLCHAIN:-}" GOTELEMETRY=off CGO_ENABLED="${CGO_ENABLED:-}")
  if systemd-run --user --scope --quiet -p MemoryMax="$m" -p MemorySwapMax=0 true 2>/dev/null; then
    systemd-run --user --scope --quiet -p MemoryMax="$m" -p MemorySwapMax=0 "${E[@]}" "$@"
  elif sudo -n systemd-run --scope --quiet --uid="$(id -u)" --gid="$(id -g)" -p MemoryMax="$m" -p MemorySwapMax=0 true 2>/dev/null; then
    sudo -n systemd-run --scope --quiet --uid="$(id -u)" --gid="$(id -g)" -p MemoryMax="$m" -p MemorySwapMax=0 "${E[@]}" "$@"
  else
    echo "警告: systemd-run の scope が使えず、メモリ上限なしで動かす: $*" >&2; "${E[@]}" "$@"
  fi
}

# ---------------------------------------------------------------- 1. BDS
say "1. BDS $BDS_VERSION"
BDS=""
if [ -n "$BDS_ARG" ]; then
  if [ -d "$BDS_ARG" ]; then BDS=$(readlink -f "$BDS_ARG")
  elif [ -f "$BDS_ARG" ]; then
    BDS="$CACHE/src/bds-from-zip"; if [ ! -f "$BDS/bedrock_server" ]; then rm -rf "$BDS"; mkdir -p "$BDS"; unzip -q "$BDS_ARG" -d "$BDS"; fi
  else die "--bds の $BDS_ARG が無い"; fi
elif [ "$EULA" = 1 ]; then
  BDS="$CACHE/src/bds-$BDS_VERSION"
  if [ ! -f "$BDS/bedrock_server" ]; then
    echo "EULA に同意済みとして、公式 URL から BDS を取る: $BDS_URL"
    dl "$BDS_URL" "$CACHE/dl/bedrock-server-$BDS_VERSION.zip"; rm -rf "$BDS"; mkdir -p "$BDS"; unzip -q "$CACHE/dl/bedrock-server-$BDS_VERSION.zip" -d "$BDS"
  fi
else
  die "BDS が要る。手元のものは --bds <フォルダか zip>。公式から取るなら EULA を読んで --accept-eula（--help）"
fi
for f in bedrock_server behavior_packs/vanilla resource_packs/vanilla/texts/en_US.lang; do [ -e "$BDS/$f" ] || die "BDS のフォルダに $f が無い（Linux 版の BDS $BDS_VERSION を指す）: $BDS"; done
echo "BDS: $BDS"

# ---------------------------------------------------------------- 2. 入力のダウンロード（commit 固定）
say "2. 外から取る入力（MIT・CC0 の物と、データとして読む Mojang の配布物）"
gh_archive df-mc/dragonfly "$DRAGONFLY_COMMIT" dragonfly
gh_archive pmmp/BedrockBlockUpgradeSchema "$SCHEMA_COMMIT" block-upgrade-schema
gh_archive Sandertv/gophertunnel "$GOPHERTUNNEL_COMMIT" "gophertunnel-$GOPHERTUNNEL_COMMIT"
gh_archive GeyserMC/mappings "$GEYSER_MAPPINGS_COMMIT" geyser-mappings
mkdir -p "$CACHE/src/gsrc"
dl "https://raw.githubusercontent.com/GeyserMC/Geyser/$GEYSER_VANILLA_ENTITIES_COMMIT/core/src/main/java/org/geysermc/geyser/entity/VanillaEntities.java" "$CACHE/src/gsrc/VanillaEntities.java"
dl "https://raw.githubusercontent.com/GeyserMC/Geyser/$GEYSER_BEDROCK_DEFS_COMMIT/core/src/main/java/org/geysermc/geyser/entity/BedrockEntityDefinitions.java" "$CACHE/src/gsrc/BedrockEntityDefinitions.java"
MCD_BE="$CACHE/src/mcdata-bedrock"; MCD_PC="$CACHE/src/mcdata-pc"
if [ ! -d "$MCD_BE" ] || [ ! -d "$MCD_PC" ]; then
  [ -d "$CACHE/src/minecraft-data.git" ] || git clone -q --filter=blob:none --no-checkout https://github.com/PrismarineJS/minecraft-data.git "$CACHE/src/minecraft-data.git"
  rm -rf "$MCD_BE" "$MCD_PC"; mkdir -p "$MCD_BE" "$MCD_PC"
  git -C "$CACHE/src/minecraft-data.git" archive "$MCDATA_BEDROCK_COMMIT" data/bedrock/1.26.60 | tar -x -C "$MCD_BE"
  git -C "$CACHE/src/minecraft-data.git" archive "$MCDATA_PC_COMMIT" data/pc/26.3 | tar -x -C "$MCD_PC"
fi
SAMPLES="$CACHE/src/bedrock-samples-$BEDROCK_SAMPLES_TAG"
if [ ! -d "$SAMPLES" ]; then
  git clone -q --depth 1 --branch "$BEDROCK_SAMPLES_TAG" --filter=blob:none --sparse https://github.com/Mojang/bedrock-samples.git "$SAMPLES" 2>/dev/null
  git -C "$SAMPLES" sparse-checkout set --no-cone /resource_pack/sounds.json /resource_pack/blocks.json /resource_pack/sounds/sound_definitions.json
fi
dl "https://raw.githubusercontent.com/Sandertv/gophertunnel/$GOPHERTUNNEL_TAG/minecraft/skin_geometry.json" "$CACHE/dl/skin_geometry-$GOPHERTUNNEL_TAG.json"
dl "https://piston-data.mojang.com/v1/objects/$JAVA_SERVER_26_3_SHA1/server.jar" "$CACHE/dl/server-26.3.jar" "sha1:$JAVA_SERVER_26_3_SHA1"
dl "https://piston-data.mojang.com/v1/objects/$JAVA_SERVER_26_4_SHA1/server.jar" "$CACHE/dl/server-26.4.jar" "sha1:$JAVA_SERVER_26_4_SHA1"
dl "https://piston-data.mojang.com/v1/objects/$JAVA_SERVER_1_21_11_SHA1/server.jar" "$CACHE/dl/server-1.21.11.jar" "sha1:$JAVA_SERVER_1_21_11_SHA1"

# ---------------------------------------------------------------- 3. 道具（Go・JDK 25）
say "3. Go と JDK 25"
if command -v go >/dev/null 2>&1 && go version | grep -qE 'go1\.(2[6-9]|[3-9][0-9])'; then GO=$(command -v go)
else
  if [ ! -x "$CACHE/tools/go/bin/go" ]; then dl "$GO_URL" "$CACHE/dl/go.tar.gz" "sha256:$GO_SHA256"; mkdir -p "$CACHE/tools"; tar -xzf "$CACHE/dl/go.tar.gz" -C "$CACHE/tools"; fi
  GO="$CACHE/tools/go/bin/go"
fi
if [ ! -x "$CACHE/tools/jdk25/bin/javap" ]; then
  dl "$JDK_URL" "$CACHE/dl/jdk25.tar.gz" "sha256:$JDK_SHA256"; rm -rf "$CACHE/tools/jdk25"; mkdir -p "$CACHE/tools/jdk25"; tar -xzf "$CACHE/dl/jdk25.tar.gz" -C "$CACHE/tools/jdk25" --strip-components=1
fi
JDK="$CACHE/tools/jdk25"
export GOPATH="$CACHE/gopath" GOFLAGS="-mod=mod -modcacherw" GOTOOLCHAIN=local GOTELEMETRY=off CGO_ENABLED=0
echo "go: $($GO version)"

# ---------------------------------------------------------------- 4. バニラの行動パック（BDS の brarchive を展開）と、そこから切り出す表
say "4. behavior_packs → bp・biomes・foods・furnace・mobs・spawn_groups・features・ambient_sounds・en_US.lang"
python3 -I "$HERE/vanilla-pack.py" "$BDS" "$V/bp" | tail -1
# furnace.json は dragonfly.json（アイテム名）を読むので、先に dragonfly.json を作る
say "5. dragonfly（commit $DRAGONFLY_COMMIT）→ dragonfly.json・block_states.nbt・data_driven_blocks.nbt"
DFX="$CACHE/work/df-export"; rm -rf "$DFX"; cp -r "$HERE/df-export" "$DFX"
sed -i "s|^replace github.com/df-mc/dragonfly => .*|replace github.com/df-mc/dragonfly => $CACHE/src/dragonfly|" "$DFX/go.mod"
( cd "$DFX" && capped 3G nice "$GO" run . "$STAGE/dragonfly-raw.json" ) | tail -1
cp "$STAGE/dragonfly-raw.json" "$V/dragonfly.json"
python3 -I "$HERE/fix-block-props.py" "$V/dragonfly.json" "$MCD_BE/data/bedrock/1.26.60" | head -1
rm -f "$STAGE/dragonfly-raw.json"
cp "$CACHE/src/dragonfly/server/world/block_states.nbt" "$CACHE/src/dragonfly/server/world/data_driven_blocks.nbt" "$V/"
cp "$CACHE/src/dragonfly/LICENSE" "$V/LICENSE"
python3 -I "$HERE/biomes-from-bp.py" "$V/bp/biomes" "$V/biomes.json" | tail -1
python3 -I "$HERE/foods-from-bp.py" "$V" | tail -1
python3 -I "$HERE/furnace-recipes.py" "$V" | tail -1
python3 -I "$HERE/mobs-from-bp.py" "$V" | tail -1
python3 -I "$HERE/spawn-groups-from-bp.py" "$V" | tail -1
python3 -I "$B/ambient-sounds.py" "$V/bp" "$V/ambient_sounds.json"
python3 -I "$B/pack-misc.py" features "$V/bp" "$V/features.json.gz"
python3 -I "$B/pack-misc.py" lang "$BDS/resource_packs/vanilla/texts/en_US.lang" "$V/en_US.lang.gz"

# ---------------------------------------------------------------- 6. BDS を一時的に起こして撮る
say "6. BDS を ポート $PORT で一時的に起こして撮る（タグ・消えた状態・localizationKey・BlockStates・硫黄の archetype・入室のパケット）"
CAPX="$CACHE/work/capture-bds"; rm -rf "$CAPX"; cp -r "$HERE/capture-bds" "$CAPX"
# 撮影の道具は、この版の BDS の protocol を話す gophertunnel で作る
echo "replace github.com/sandertv/gophertunnel => $CACHE/src/gophertunnel-$GOPHERTUNNEL_COMMIT" >> "$CAPX/go.mod"
( cd "$CAPX" && nice "$GO" mod tidy >/dev/null 2>&1; nice "$GO" build -o "$CACHE/bin/capture-bds" . )
# 1.26.70 の BDS は、起動によって合図の口（TCP）が開かないことがある。そのときは起こし直す（4 回まで）
for try in 1 2 3 4; do
  rm -rf "$CACHE/run/bds"
  if bash "$B/bds-session.sh" "$BDS" "$CACHE/work/bds" "$CACHE/bin/capture-bds" "$CACHE/run/bds" "$PORT"; then break; fi
  [ "$try" = 4 ] && die "BDS の撮影が 4 回とも失敗"
  echo "撮影をやり直す（$try 回目が失敗）"; sleep 5
done
grep -q "Version: $BDS_VERSION\$" "$CACHE/run/bds/bds.log" || die "この BDS は $BDS_VERSION ではない（$(grep -m1 'Version:' "$CACHE/run/bds/bds.log")）。データは $BDS_VERSION 用"
rm -rf "$CACHE/run/capture-work"; cp -r "$CACHE/run/bds/capture" "$CACHE/run/capture-work"   # 前の実行の写しを残さない（残ると古い版のパケットが混ざる）
"$CACHE/bin/capture-bds" decode "$CACHE/run/capture-work" | tail -1
"$CACHE/bin/capture-bds" commands "$CACHE/run/capture-work" | tail -1
cp "$CACHE/run/capture-work/recipes.json" "$CACHE/run/capture-work/commands.json" "$V/"
python3 -I "$B/probe-convert.py" "$CACHE/run/bds/bds.log" "$CACHE/run/capture-work" "$V" "$STAGE"
# dragonfly がまだ知らないブロック: 状態は BDS の一覧から足し、データで定義されたブロックの表は BDS の StartGame から作る
python3 -I "$B/add-bds-blocks.py" "$CACHE/run/bds/bds.log" "$V/block_states.nbt"
# 26.70 で既存のブロックに増えた状態（リピーターの locked・足場の bottom）
python3 -I "$B/patch-states-2670.py" "$V/block_states.nbt"
"$CACHE/bin/capture-bds" ddblocks "$CACHE/run/capture-work" "$V/data_driven_blocks.nbt" | tail -1
python3 -I "$B/add-bds-block-props.py" "$V/dragonfly.json" "$V/block_states.nbt" "$V/bp/blocks"
python3 -I "$HERE/block-alias/make.py" "$STAGE/ad-lines.txt" "$V/block_states.nbt" > "$STAGE/block_alias.json"
rm -f "$STAGE/ad-lines.txt"

# ---------------------------------------------------------------- 7. そのほか（commit 固定の MIT・CC0 の物）
say "7. block_upgrade（pmmp・CC0）・skin_geometry（gophertunnel・MIT）・Java 版の表の置き場"
python3 -I "$B/block-upgrade.py" "$CACHE/src/block-upgrade-schema" "$STAGE/block_upgrade"
python3 -I -c 'import json,sys; json.dump(json.load(open(sys.argv[1])), open(sys.argv[2], "w"), separators=(",", ":"))' "$CACHE/dl/skin_geometry-$GOPHERTUNNEL_TAG.json" "$STAGE/skin_geometry.json"
cp "$STATIC"/java/*.tsv "$STAGE/java/"
if [ "$SCANPICK" = 1 ]; then
  say "7b. 選ぶ（ピック）の走査（平らなワールドの BDS で全ブロックを置いて選ぶ。20〜30 分）"
  GTX="$CACHE/work/gt-join"; rm -rf "$GTX"; cp -r "$HERE/gt-join" "$GTX"
  ( cd "$GTX" && nice "$GO" build -o "$CACHE/bin/gt-join" . )
  rm -rf "$CACHE/run/bds-pick"
  bash "$B/bds-session.sh" "$BDS" "$CACHE/work/bds" "$CACHE/bin/capture-bds" "$CACHE/run/bds-pick" "$PORT" "$CACHE/bin/gt-join"
  python3 -I "$B/pick-table.py" "$CACHE/run/bds-pick/pick.log" "$V/pick.tsv"
else
  cp "$STATIC/pick.tsv" "$V/pick.tsv"
fi

# ---------------------------------------------------------------- 8. Java 版 26.3（入口 src/java 用の表）・地形・構造物
say "8. Java 版 server.jar 26.4 / 26.3 / 1.21.11（データとして読む）→ java/26.3・worldgen.json.gz（26.4）・structures.json.gz"
JW="$CACHE/work/java"; rm -rf "$JW"; mkdir -p "$JW"
for v in 26.4 26.3 1.21.11; do
  mkdir -p "$JW/$v/b" "$JW/$v/x"
  unzip -q -o "$CACHE/dl/server-$v.jar" 'META-INF/versions/*' 'META-INF/libraries/*' version.json -d "$JW/$v/b"
  cp "$JW/$v/b/META-INF/versions/$v/server-$v.jar" "$JW/$v/inner.jar"
  unzip -q -o "$JW/$v/inner.jar" 'data/*' -d "$JW/$v/x"
done
mkdir -p "$JW/gen"
( cd "$JW/gen" && capped 3G "$JDK/bin/java" -Xmx1g -DbundlerMainClass=net.minecraft.data.Main -jar "$CACHE/dl/server-26.3.jar" --reports --output out >/dev/null 2>&1 ) || die "Java 版の --reports が失敗"
# 地形は 26.4（統合版 1.26.70 と同じ氷の洞窟）。バイオームの気候の表も 26.4 の --reports から
mkdir -p "$JW/gen264"
( cd "$JW/gen264" && capped 3G "$JDK/bin/java" -Xmx1g -DbundlerMainClass=net.minecraft.data.Main -jar "$CACHE/dl/server-26.4.jar" --reports --output out >/dev/null 2>&1 ) || die "Java 版 26.4 の --reports が失敗"
python3 -I "$HERE/structure-data.py" "$JW/1.21.11/inner.jar" "$JW/26.3/inner.jar" "$V/structures.json.gz" | tail -1
python3 -I "$HERE/worldgen-data.py" "$JW/1.21.11/x/data/minecraft/worldgen" "$JW/26.4/x/data/minecraft/worldgen" "$JW/gen264/out/reports/biome_parameters/minecraft" \
  "$V/worldgen.json.gz" "$JW/1.21.11/x/data/minecraft/tags/block" "$JW/26.4/x/data/minecraft/tags/block" | cut -c1-120
( cd "$JW" && PATH="$JDK/bin:$PATH" python3 -I "$HERE/java-data.py" "$CACHE/dl/server-26.3.jar" "$CACHE/src/geyser-mappings" "$CACHE/src/gsrc" "$MCD_PC/data/pc/26.3" "$STAGE/java/26.3" )
mkdir -p "$JW/reg"
( cd "$JW" && capped 2G env JAVA_HOME="$JDK" SERVER_JAR="$JW/26.3/inner.jar" LIBS="$JW/26.3/b/META-INF/libraries" OUT="$JW/chk" sh "$HERE/java-check/registries.sh" "$JW/reg" >/dev/null 2>&1 )
( cd "$JW" && python3 -I "$HERE/java-fx-data.py" "$SAMPLES/resource_pack" "$CACHE/src/geyser-mappings" "$JW/reg" "$STAGE/java/26.3" | tail -1 )
python3 -I "$HERE/java-lang.py" "$BDS/resource_packs/vanilla/texts" "$STAGE/java/26.3/bedrock_lang.tsv.gz" | tail -1
rm -rf "$JW"

# ---------------------------------------------------------------- 9. 出どころの記録
say "9. version.json・SOURCE"
python3 -I "$B/write-meta.py" "$STAGE" "$VANILLA" "$BDS_VERSION" "$DRAGONFLY_COMMIT" "$SCHEMA_COMMIT" "$GEYSER_MAPPINGS_COMMIT" "$MCDATA_BEDROCK_COMMIT" "$MCDATA_PC_COMMIT" \
  "$BEDROCK_SAMPLES_TAG" "$GOPHERTUNNEL_TAG" "$GOPATH/pkg/mod/github.com/sandertv/gophertunnel@$GOPHERTUNNEL_TAG"

# ---------------------------------------------------------------- 10. data/ へ置く
say "10. $OUT へ置く"
mkdir -p "$OUT"; cp -a "$STAGE/." "$OUT/"
echo "data: $(find "$OUT" -type f | wc -l) ファイル・$(du -sh "$OUT" | cut -f1)"

# ---------------------------------------------------------------- 11. ビルド
if [ "$DOBUILD" = 1 ]; then
  say "11. cargo build --release（並列 $JOBS）"
  ( cd "$REPO" && CARGO_BUILD_JOBS="$JOBS" nice cargo build --release )
  echo "できた: ${CARGO_TARGET_DIR:-$REPO/target}/release/karo-server"
fi
say "おわり（$(( $(date +%s) - T0 )) 秒）"
