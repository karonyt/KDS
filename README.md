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

- `data/`: バニラのデータ（BDS の behavior_packs・BDS から撮ったパケット・Java 版のデータなど）。Mojang の配布物から作るため、ここには置いていません。
  ビルドのときに埋め込むので、ビルドには `data/` が要ります。作り方は `tools/vanilla-pack.py`・`tools/*-from-bp.py`・`tools/java-data.py`・`tools/capture-bds/` などを見てください。
- KaroEarth のアドオン・リソースパック。

## ビルド

```sh
cargo build --release
```

本体は `target/release/karo-server`、ワールドの道具は `karo-world`、入口は `karo-gate` です。
設定は BDS と同じ `server.properties` を読みます。KDS だけの設定は `KARO_` で始まる環境変数です（`src/config.rs`）。

## 文書

- `PLAN.md`: 作業の計画と、BDS と合わせた所の記録
- `JAVA-PARITY.md`: Java 版の入口の対応表
- `docs/`: コンソール・独自のスクリプトイベントなど

## ライセンス

GNU Affero General Public License v3.0（AGPL-3.0）。`LICENSE` を見てください。
手を加えた KDS でサーバーを動かして人に遊ばせるときは、その手を加えたソースを、遊ぶ人が手に入れられるようにしてください。
参考にしたソフトウェアと、その著作権の表示は `NOTICE` にあります。
