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

メモリが少ない機では `CARGO_BUILD_JOBS=2` などで、同時に動くコンパイルの数を絞ってください。試験は `cargo test --release` です。

## 動かす

### 1. ワールドを KWF にする

KDS はワールドを独自の KWF 形式で持ちます。BDS のワールドから取り込みます。

```sh
karo-world import "worlds/Bedrock level/db" worlds/main-kwf
```

`level.dat` も一緒に写されます。アドオンやリソースパックを使うときは、BDS のワールドの `world_behavior_packs.json`・`world_resource_packs.json` を KWF のフォルダへ写してください。
BDS へ戻すときは `karo-world export worlds/main-kwf "worlds/戻し先/db"` で、新しいフォルダに LevelDB を作ります。

### 2. 起動する

BDS と同じフォルダの形で動きます（`server.properties`・`permissions.json`・`allowlist.json`・`behavior_packs/`・`resource_packs/`）。

```sh
KARO_WORLD=worlds/main-kwf ./karo-server
```

`KARO_WORLD` が無いときは、平らな地面で起きます。まだ無いチャンクは、地上・ネザー・エンドとも KDS が地形を生成します。
コンソールでは BDS と同じコマンド（`stop`・`save hold`・`allowlist`・`serveridentity` など）が使えます。くわしくは `docs/console.md` です。
止めるときは `stop` を打ってください（ワールドを書き終えてから終わります）。

## 設定

### server.properties

BDS と同じファイルを読みます。主に効くもの:

| 項目 | 意味 |
|---|---|
| `server-name`・`level-name` | 名前（`level-name` は表示だけ。ワールドの場所は `KARO_WORLD`） |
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
| `KARO_WORLD` | なし | KWF のワールドのフォルダ。無ければ平らな地面 |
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
