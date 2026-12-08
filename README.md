# KDS — Karon Dedicated Server

Minecraft 統合版（Bedrock Edition）の互換サーバーを Rust で書いたものです。KaroEarth のサーバー群で、公式の Bedrock Dedicated Server（BDS）の置き換えとして作っています。
Mojang・Microsoft とは関係のない、非公式のソフトウェアです。

## できること（2026-12 時点）

- 統合版 1.26.66 の接続（NetherNet / WebRTC・RakNet）、Xbox の認証
- ワールドの読み書き（独自の KWF 形式。BDS の LevelDB から取り込み・書き戻し）
- サバイバルの遊び（ブロック・モブ・戦闘・レッドストーン・地形生成など。BDS と動きを突き合わせて合わせている）
- アドオン（behavior pack）と ScriptAPI（`@minecraft/server` ほか。QuickJS で動かす）
- Java 版の人が同じワールドに入る入口
- 本体を止めずに入れ替える入口（karo-gate）

KaroEarth では、ロビーのサーバーが KDS で動いています。

## Windows でいちばん簡単に使う

1. このページの「Code」→「Download ZIP」でソースを落として、好きな場所に展開する。
2. **`start.bat` をダブルクリック**。

初回は、ビルドに要るソフトを自動で取ってきて、ビルドしてから起動します（30 分〜1 時間ほど）。
- Rust・C コンパイラ（MinGW-w64）・Python・Go・Java（JDK）は、全部フォルダの中の `.kds-cache` に入れます。管理者の権限は要らず、PC の設定（PATH など）も変えません。
- ビルドに使うデータは、公式の Bedrock Dedicated Server から取り出します。取ってくる前に、Minecraft の使用許諾契約（EULA）への同意を聞きます。
- BDS を一度だけ起こすので、Windows のファイアウォールの許可を聞かれたら「許可」を押してください。

2 回目からは、すぐに起動します。サーバーの物（`server.properties`・`worlds`・`allowlist.json` など）は `server` フォルダにあります。BDS の `worlds` フォルダの中のワールドを `server\worlds` に置けば、初回の起動で KDS の形式に変えて開きます。

**アップデート**: `update.bat` をダブルクリック。GitHub から最新のソースを取ってきて、ビルドし直します（`server` フォルダの中は変えません）。

## BDS と比べて

### 測った数字

同じロビーのワールドとアドオンで、BDS 1.26.66.1 と KDS を 1 本ずつ起こして測りました（2026-12-08、x86_64 の Linux。CPU 時間は 1 コアに対する割合）。

| | BDS | KDS |
|---|---|---|
| 起動直後のメモリ（RSS） | 498 MB | **115 MB** |
| 何もしないときの CPU | 1 コアの 20% | **1 コアの 0.9%** |
| 試験の客が入って動いているときの CPU（40 秒） | 1 コアの 82%（7 人） | **1 コアの 19%（10 人）** |
| そのときの最大メモリ | 674 MB | **157 MB** |
| 起動まで | 4 秒 | 3 秒 |

本番（KaroEarth のロビー）では、約 40 人が一度に入ったときも、1 コアの 30〜43%・メモリ 約 300 MB・TPS 20.0 でした。
BDS の 10 人のうち 3 人は、接続の時間切れで入れませんでした（同じ IP から 0.5 秒おきに入れたため）。そのため BDS は 7 人の数字です。

### KDS にあって BDS に無いもの

| | BDS | KDS |
|---|---|---|
| 本体の入れ替え・再起動 | 全員が切れる | 入口（karo-gate）が接続を持つので、本体を入れ替えても人が切れない |
| Java 版の人 | 入れない（別に Geyser などが要る） | 同じワールドに入れる（`KARO_JAVA_PORT`） |
| チート対策 | 動きの確かめ（server-authoritative）だけ | 動き・飛行・すり抜け・CPS・キルオーラ・持ち物・パケット数・鉱石隠し（anti-xray）。記録だけにもできる |
| スクリプトのイベント | ScriptAPI のものだけ。しゃがむ・範囲に入った などは毎 tick 全員を見て判定する | `globalThis.karo` の独自イベント（しゃがむ・走る・着地・持ち替え・範囲に入った/出た・近くに来た・釣り など 30 種）。変わった時だけ呼ばれるので軽い |
| リソースパックの配り方 | サーバーが送る | URL（CDN など）から取ってもらえる（`KARO_PACK_URL`） |
| ワールドの保存 | LevelDB | 独自の KWF（KaroEarth の 22 GB のワールドが 19 GB に。BDS の LevelDB へいつでも戻せる） |
| ソース | 非公開 | 公開（AGPL-3.0）。不具合を自分で直せる |

### BDS のほうがよいところ

- 公式なので、統合版のすべての機能がそのまま動き、新しい版にもすぐ対応する。KDS は 1.26.66 だけで、BDS と動きを突き合わせながら合わせている途中（足りない所は `PLAN.md`・`docs/scriptapi-missing.md`）。
- Windows でも Linux と同じ機能が使える（KDS の Windows 版は、入れ替えなど一部の機能が無い）。
- KDS のビルドには、BDS から作るデータが要る。

## 対応 OS

| | |
|---|---|
| Linux x86_64（glibc） | 対応。Ubuntu 24.04（glibc 2.39）で本番を動かしています |
| Windows x86_64 | 対応（下の「Windows 版でできないこと」を参照）。Linux から作った版を wine で起動・入室・保存まで確かめました。本物の Windows ではまだ試していません |
| Linux arm64（glibc） | CPU の種類に頼るコードは無いのでビルドできるはずですが、試していません |
| macOS | 対応していません |
| 遊ぶ側 | 統合版 1.26.66 のすべての機種（Windows・Android・iOS・Switch・Xbox・PlayStation）と、Java 版 26.3 |

### Windows 版でできないこと

- 入口（`karo-gate`）と、本体を止めずに入れ替えること。`KARO_GATE` を付けると「Windows では使えない」と出て止まります
- CPU・メモリの計測のログ（0 になります）
- 止め方: コンソールで `stop`、または Ctrl-C・Ctrl-Break・ウィンドウを閉じる（どれも保存してから終わります）

## 独自の ScriptAPI

`@minecraft/server` には手を加えず、KDS だけの機能を `globalThis.karo` に置いています。BDS では `globalThis.karo` が無いので、同じアドオンを BDS と KDS の両方で動かせます。

```js
const k = globalThis.karo;
if (k) {
    k.afterEvents.playerSneak.subscribe((ev) => { if (ev.isSneaking) ev.player.sendMessage("しゃがんだ"); });
    k.regions.add("spawn", { dimension: "minecraft:overworld", center: { x: 0, y: 64, z: 0 }, radius: 50 });
    k.beforeEvents.regionEnter.subscribe((ev) => { ev.cancel = true; }, { regionIds: ["spawn"] });
}
```

- 説明: `docs/karo-events.md`（決まりと全イベントの一覧）、`docs/karo-events-fish.md`（釣り）
- 型の定義（TypeScript）: `docs/karo-events.d.ts`。アドオンにそのまま置いて `import "./karo-events";` で使えます。`@minecraft/server` 2.11.0 と TypeScript 5（strict）で検査しています

## このリポジトリに入っていないもの

- `data/`: バニラのデータ（BDS の behavior_packs・BDS から撮ったパケット・Java 版のデータなど）。Mojang の配布物から作るため、ここには置いていません。ビルドに要ります（下の「data/ を用意する」）。
- KaroEarth のアドオン・リソースパック。

## ビルド

### 要るもの

- Rust（stable。edition 2024 なので 1.85 以上。KaroEarth では 1.100 で作っています）
- C コンパイラ（gcc か clang。mimalloc・QuickJS を一緒にビルドします）
- `data/`（ビルドのときに中身を実行ファイルへ埋め込みます。無いとビルドが止まります）
- 道具を動かすとき: Python 3、Go（`tools/capture-bds`・`tools/df-export`・`tools/gt-join`）、Node.js（`tools/java-bot`）

### data/ を用意する

リポジトリの一番上に `data/` を作り、次の形にします。

```
data/
  block_alias.json            統合版のブロックの別名（tools/block-alias/make.py）
  block_states_list.json
  skin_geometry.json          Java の人の肌を統合版へ送るときの形
  block_upgrade/              古いワールドのブロックを今の形へ直す表
                              （pmmp/BedrockBlockUpgradeSchema、CC0）
  java/26.3/                  Java 版の表（tools/java-data.py が server.jar・GeyserMC/mappings から作る）
  java/*.tsv                  Java の人に見せる独自モブの対応（空でも動く）
  vanilla/1.26.66/
    version.json              版（game_version・protocol）
    bds/*.bin                 BDS 1.26.66.1 が入室のときに送るパケット（tools/capture-bds で撮る）
    bp/                       BDS の behavior_packs/vanilla* をまとめたもの（tools/vanilla-pack.py）
    block_states.nbt          dragonfly の server/world/block_states.nbt
    data_driven_blocks.nbt    dragonfly の server/world/data_driven_blocks.nbt
    dragonfly.json            ブロックの性質（tools/df-export、tools/fix-block-props.py で補う）
    mobs.json・spawn_groups.json・foods.json・furnace.json・biomes.json
                              tools/mobs-from-bp.py・spawn-groups-from-bp.py・foods-from-bp.py・
                              furnace-recipes.py・biomes-from-bp.py（bp/ から作る）
    worldgen.json.gz・structures.json.gz・features.json.gz
                              tools/worldgen-data.py・structure-data.py（地形生成）
    block_tags.txt            tools/bds-block-tags（BDS の上でパックを動かして書き出す）
    en_US.lang.gz             BDS の resource_packs/vanilla/texts/en_US.lang（tools/java-lang.py）
```

BDS 1.26.66.1 を手元に置き、`tools/` の道具をそれぞれ動かして作ります。どのファイルがどの道具で作られるかは、ソースの `include_bytes!` と各道具の頭の説明を見てください。
別の版のデータを、ビルドし直さずに試すときは `KARO_VANILLA_DIR=<フォルダ>` で差し替えられます。

### ビルドの仕方

```sh
cargo build --release
```

できるもの（`target/release/`）:

| 実行ファイル | 役目 |
|---|---|
| `karo-server` | サーバー本体 |
| `karo-world` | ワールドの道具。BDS の LevelDB と KWF を行き来する（`import`・`export`・`stat`・`diff` など） |
| `karo-gate` | 入口。プレイヤーとの接続だけを持ち、本体を入れ替えても人を切らない |
| `karo-worldgen` | 地形生成を単体で試す道具 |

Windows 版は、Linux から作れます（mingw-w64 を使います）:

```sh
rustup target add x86_64-pc-windows-gnu
sudo apt-get install -y mingw-w64
cargo build --release --target x86_64-pc-windows-gnu
```

`target/x86_64-pc-windows-gnu/release/` に `karo-server.exe` などができます。Windows の上で直接ビルドするときも、`x86_64-pc-windows-gnu`（MSYS2 の mingw-w64）を使ってください（MSVC では試していません）。

メモリが少ない機では `CARGO_BUILD_JOBS=2` などで、同時に動くコンパイルの数を絞ってください。試験は `cargo test --release` です。

## 動かす

### ワールド

BDS と同じく、`server.properties` の `level-name` のワールドを `worlds/<level-name>` から開きます。

- **KDS のワールド**（`kwf.json` がある）なら、そのまま開きます。
- **BDS のワールド**（`db/` がある）なら、初回の起動で KDS の形式（KWF）に変えて、同じフォルダに置きます（`db/` は消さずに残します）。
- **無い・空**なら、新しいワールドを作ります。地形（オーバーワールド・ネザー・エンド）は KDS が生成します。シードは `level-seed`（空ならランダム）。

別の場所のワールドを開くときは `KARO_WORLD=<フォルダ>` を付けます。BDS へ戻すときは `karo-world export worlds/<名前> "<戻し先>/db"` で、新しいフォルダに LevelDB を作ります。

### 起動する

BDS と同じフォルダの形で動きます（`server.properties`・`permissions.json`・`allowlist.json`・`behavior_packs/`・`resource_packs/`・`worlds/`）。`server.properties` が無ければ、既定の内容で作ります。
`karo-server` と `karo-world` は同じフォルダに置いてください（BDS のワールドを変えるときに使います）。

- **Linux**: `./karo-server`
- **Windows**: `start.bat` をダブルクリック（下の「Windows でいちばん簡単に使う」）

コンソールでは BDS と同じコマンド（`stop`・`save hold`・`allowlist`・`serveridentity` など）が使えます。くわしくは `docs/console.md` です。
止めるときは `stop` を打ってください（ワールドを書き終えてから終わります）。

## アドオン（behavior pack）を入れる

BDS と同じ置き方です。

1. パックのフォルダ（`manifest.json` のあるもの）を、サーバーのフォルダの `behavior_packs/` か `development_behavior_packs/` に置く。
   ほかの場所も探させるときは `KARO_BP_DIRS=/path/a:/path/b`。
2. ワールドのフォルダ（`worlds/<level-name>`）の `world_behavior_packs.json` に、使うパックを書く（BDS と同じ形）。

   ```json
   [{ "pack_id": "<manifest.json の header.uuid>", "version": [1, 0, 0] }]
   ```

3. スクリプト（ScriptAPI）を使うパックがあるときは、`KARO_SCRIPTS=1` を付けて起動する（既定では動かしません）。
   スクリプトから HTTP・WebSocket でつなぐ先は、`KARO_SCRIPT_NET_ALLOW=host:port,host:port` に書いたものだけ通します（何も書かなければ全部止めます）。
   `@minecraft/server-admin` の `variables.json`・`secrets.json` も BDS と同じく、`config/<パックの uuid>/`（無ければ `config/default/`）から読みます。
4. 起動のログに、読み込んだパック・独自ブロック・アイテム・モブの数が出ます。足りない ScriptAPI は呼ばれた回数とともに `KARO_SCRIPT_MISSING_DUMP=<ファイル>` に書き出せます。

独自ブロック・独自アイテム・独自モブ（data-driven）・ドロップの表・レシピ・ループテーブルも、パックから読みます。

## リソースパックを配る（統合版）

1. パックのフォルダ（または `.zip`・`.mcpack`）を、サーバーのフォルダの `resource_packs/` か `development_resource_packs/` に置く（`KARO_PACK_DIRS=a:b` で場所を足せます）。
2. ワールドの `world_resource_packs.json` に、配るパックを書く（BDS と同じ形。上にあるものほど優先）。
3. 入らないと遊べないようにするなら、`server.properties` に `texturepack-required=true`。

フォルダのパックは、起動のときに一度だけ zip にして `pack-cache/` に置きます（中身が変わらなければ作り直しません）。
人が多いときは、サーバーから送らずに外から取ってもらえます。`pack-cache/` の zip（`<uuid>_<版>.zip`）を CDN などに置き、`KARO_PACK_URL=https://置き場所` を付けて起動します。

**パックを直したときは、`manifest.json` の版と `world_resource_packs.json` の版の両方を上げてください。** 版が同じだと、プレイヤーの端末は前に取ったものを使い続けます（BDS と同じ）。

## Java 版の人を入れる

KDS は、Java 版 26.3（protocol 777）のクライアントを直接受け付けます。Geyser などの中継は要りません。統合版の人と同じワールドで、同時に遊べます。

1. 待ち受ける番号を決めて、`KARO_JAVA_PORT` を付けて起動する（TCP。付けなければ Java の入口は起きません）。

   ```sh
   KARO_JAVA_PORT=25565 ./karo-server
   ```

2. その番号（TCP）を外から入れるように開ける。Java 版の「サーバーを追加」に `<サーバーのアドレス>:25565` を入れて参加します。
3. 認証: 既定では Mojang のセッションサーバーで、正規のアカウントか確かめます（Java の `online-mode=true` と同じ）。試験のときだけ `KARO_JAVA_OFFLINE=1` で確かめずに入れます。

- 名前: Java の人は、表示名の頭に `.` が付きます（統合版の人と名前がぶつからないように。`KARO_JAVA_PREFIX` で変えられます）。
- 権限・allowlist: Java の人の ID は `java-<UUID の 16 進>` です。`permissions.json`・`allowlist.json` にはこの ID で書きます。
- 肌（スキン）: 両方向に見せます。`KARO_SKINS=0` で止められます。
  - 統合版の人の肌を Java 版で見せるには、統合版の人の肌を GeyserMC Global API（外のサービス）へ上げて、Mojang の署名を付けてもらいます。上げたくないときは `KARO_SKIN_UPLOAD=0`（前にどこかの Geyser が上げた肌だけを使います）。
  - Java 版の人の肌は、Mojang の textures.minecraft.net から読んで、統合版の人に見せます。
  - ゲーム中に着せ替えた肌は、相手側には入り直すまで出ません（Geyser と同じ）。
- 統合版のアカウントとの紐づけは、まだできません。
- できること・できないことの一覧は `JAVA-PARITY.md` にあります。

## Java 版にリソースパックを配る

統合版のリソースパック・アドオンを、Java 版のリソースパックに作り直して配ります。独自アイテム・独自ブロック・音・パーティクル・フォームの画面の見た目が、Java 版でも出るようになります。

1. 作る（統合版のパックを直したら、作り直します）:

   ```sh
   python3 -I tools/java-rp/convert.py \
       --rp development_resource_packs --order "worlds/Bedrock level/world_resource_packs.json" \
       --bp development_behavior_packs \
       --vanilla-texts <BDS>/resource_packs/vanilla/texts \
       --java-lang <Java 版の assets の minecraft/lang/en_us.json> \
       --client-jar <Java 版 26.3 の client.jar> \
       --unifont <Java 版の assets の minecraft/font/unifont.zip> \
       --out java-rp
   ```

   `java-rp/karo-java-rp.zip`（パック）と `java-rp/karo-java-rp.map.json`（KDS が読む割り当て表）ができます。`--only items,blocks` のように、段階を絞っても作れます。

2. 配る: 何もしなくても、KDS が `java-rp/karo-java-rp.zip` を読み、Java の入口（`KARO_JAVA_PORT`）と同じ番号の HTTP で配ります。入るときに「このパックを使いますか」と聞かれ、断っても遊べます。
   - パックの場所を変える: `KARO_JAVA_RP=<zip のパス>`。配らない: `KARO_JAVA_RP=0`
   - 外の CDN などに置く: `KARO_JAVA_RP_URL=https://…/karo-java-rp.zip`（zip の URL そのもの）。番号やホスト名を変えるときは `KARO_JAVA_RP_URL=http://名前:番号`

## 設定

### server.properties

BDS と同じファイルを読みます。主に効くもの:

| 項目 | 意味 |
|---|---|
| `server-name`・`level-name` | 名前。`level-name` は開くワールド（`worlds/<level-name>`） |
| `server-port` | 待ち受ける番号（TCP。NetherNet の受付と、UDP の既定の番号） |
| `server-udp-ports` | `<公開 IP>:<外の範囲>:<中の範囲>`。VPS などを通して外から入れるとき |
| `gamemode`・`force-gamemode`・`difficulty`・`level-seed` | BDS と同じ |
| `max-players`・`online-mode`・`allow-list`・`default-player-permission-level`・`allow-cheats` | BDS と同じ |
| `view-distance`・`tick-distance` | BDS と同じ |
| `texturepack-required` | リソースパックを必須にするか |
| `server-authoritative-movement`・`server-authoritative-block-breaking` | 動き・ブロック壊しをサーバーで確かめるか |
| `karo-anticheat`・`karo-anticheat-*` | KDS のチート対策（動き・飛行・すり抜け・CPS・キルオーラ・持ち物・パケット数など）。`enforce`（既定。戻す・止める）・`observe`（記録だけ）・`off` |
| `karo-anti-xray`・`karo-anti-xray-blocks` | 鉱石を隠す（既定 true。隠すブロックを `,` 区切りで足せる） |

### 環境変数（KDS だけの設定）

よく使うもの:

| 変数 | 既定 | 意味 |
|---|---|---|
| `KARO_ROOT` | `.` | サーバーのフォルダ（`server.properties` などのある所） |
| `KARO_WORLD` | `worlds/<level-name>` | ワールドのフォルダ。`none` で平らな地面だけ（試験用） |
| `KARO_PORT`・`KARO_UDP_PORT`・`KARO_PUBLIC_IP` | `server.properties` | 待ち受け。`server.properties` より優先 |
| `KARO_IPV6` | 0 | 1 で IPv6 でも待ち受ける |
| `KARO_SCRIPTS` | 0 | 1 で ScriptAPI（アドオンのスクリプト）を動かす |
| `KARO_BP_DIRS` | なし | `behavior_packs` のほかに探すフォルダ（`:` 区切り） |
| `KARO_SCRIPT_NET_ALLOW` | 空（全部止める） | スクリプトの HTTP・WebSocket がつないでよい宛先（`host:port` を `,` 区切り） |
| `KARO_PACK_URL` | なし | リソースパックを、サーバーからでなく `<URL>/<uuid>_<版>.zip` から取ってもらう（重い配信を外す） |
| `KARO_GATE` | なし | `karo-gate` のソケット。あれば入口を通して動く |
| `KARO_SUBCHUNK` | 1 | 0 でチャンクを要求方式（SubChunk）でなく、まとめて送る |
| `KARO_CHUNK_CACHE_MB` | 128 | チャンクの読み込みの写しの上限 |
| `KARO_WORLDGEN` | 1 | 0 で地形生成を止める（無いチャンクは空） |
| `KARO_WORLDGEN_THREADS` | 2 | 地形生成のスレッドの数（1〜8） |
| `KARO_STRUCTURES` | 1 | 0 で構造物（村など）を作らない |
| `KARO_TRUSTED_PROXY` | なし | 本当の接続元を教えてくれる中継の IP（`,` 区切り） |
| `KARO_NET_PER_IP` | 有効 | 0 で IP ごとの接続の上限を使わない |
| `KARO_OFFLINE` | 0 | 1 で Xbox の認証を確かめない（試験用。`online-mode=false` と同じ） |
| `KARO_JAVA_PORT` | なし | Java 版の入口の番号。無ければ Java の入口は起こさない |
| `KARO_JAVA_RP` | `java-rp/karo-java-rp.zip` | Java の人に配るリソースパック |
| `KARO_LOG_STYLE` | BDS の形 | `karo` で KDS の昔の形のログ |
| `KARO_PERF_STATS` | 0 | 1 で 10 秒ごとに重さの内訳をログへ |
| `KARO_VANILLA_DIR` | 埋め込み | バニラのデータを別のフォルダから読む |

このほかに、試験・計測用の変数が約 80 あります（`grep -rn '"KARO_' src` で一覧が出ます。名前の近くに説明を書いています）。

### サーバーの身元の鍵

NetherNet の身元の鍵は、BDS と同じ `keys/server_identity_key.pem` に保存されます（コンソールの `serveridentity save`・`delete`・`status`）。BDS から KDS へ移すときは、このファイルを持ってくると、フレンドの一覧などから同じサーバーとして見えます。

## 文書

- `PLAN.md`: 作業の計画と、BDS と合わせた所の記録
- `JAVA-PARITY.md`: Java 版の入口の対応表
- `docs/console.md`: コンソールのコマンドとログ
- `docs/karo-events.md`・`docs/karo-events.d.ts`: KDS 独自のスクリプトイベント
- `docs/scriptapi-missing.md`: まだ無い ScriptAPI
- `docs/combat-parity.md`: 戦闘を BDS と合わせた記録

## ライセンス

GNU Affero General Public License v3.0（AGPL-3.0）。`LICENSE` を見てください。
手を加えた KDS でサーバーを動かして人に遊ばせるときは、その手を加えたソースを、遊ぶ人が手に入れられるようにしてください。
参考にしたソフトウェアと、その著作権の表示は `NOTICE` にあります。
