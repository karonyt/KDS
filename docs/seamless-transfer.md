# ロード画面なしのサーバー移動

入口（karo-gate）に本体（karo-server）を 2 つ以上つなぐと、プレイヤーを**切らずに**別の本体（別のワールド）へ渡せる。
クライアントから見ると接続はそのままで、Transfer パケットも StartGame のやり直しも無い。画面を 1 秒ほど暗くして、その間に
前のワールドの物を消し、次のワールドのチャンクを送る。「切断せずに更新」（本体の入れ替え）と同じ引き継ぎの仕組みを使う。

実装: `src/game/moving.rs`（本体の側）・`src/bin/karo-gate.rs`（入口）・`src/gate.rs`（やり取りの形）。

## 置き方

```
# 入口: 本体ごとのソケットを待つ。最初に書いたものが、新しく入った人の行き先
KARO_PORT=19132 KARO_GATE_SERVERS="lobby=/run/karo/lobby.sock,earth=/run/karo/earth.sock" karo-gate

# 本体: 今までどおり、自分のソケットへつなぐ
KARO_GATE=/run/karo/lobby.sock KARO_WORLD=... karo-server
KARO_GATE=/run/karo/earth.sock KARO_WORLD=... karo-server
```

入口の受け口（TCP と UDP の組）は `KARO_GATE_PORTS="lobby=19147/19147/31150,earth=19134/19134/30200"`（`本体の名前=TCP[/UDP[/外のUDP]]`）で増やせる。
その口から入った人の最初の行き先がその本体になる（無ければ `KARO_PORT` の 1 つ・行き先は最初の本体）。ほかの機の本体は
`KARO_GATE_SERVERS="shigen3=tcp:100.x.x.x:39137"`・本体側 `KARO_GATE=tcp:100.x.x.x:39137`（TCP には認証が無い。Tailscale のアドレスだけで待ち受ける）。
Java 版の中継（`KARO_GATE_JAVA`）は口を増やしても 1 つだけ。

`KARO_GATE_SERVERS` が無ければ今までどおり（本体は `KARO_GATE` の 1 つ）。本体ごとの入れ替え（SIGUSR1）もそのまま使える。

## 移し方

| だれが | 方法 |
|---|---|
| プレイヤー | `/server`（一覧）・`/server <名前>`。打てる人は `gate-server-command`（`all`・`op`＝既定・`off`） |
| コンソール・コマンドブロック | `transfer <プレイヤー> <名前>` |
| スクリプト | `transferPlayer(player, { hostname: "<名前>", port: 0 })`（@minecraft/server-admin） |

今までのアドレスで transfer しているスクリプトをそのまま使うこともできる。server.properties に
`gate-transfer-map=play.example.jp:19132=earth,res.example.jp=shigen1` と書くと、そのアドレスへの Transfer が
「移れるならロードなし、移れないならふつうの Transfer」になる。

## 条件

- **両方が KDS** で、同じ入口につながっている（BDS は引き継ぎを受けられない）。
- **アイテム・ブロックの一覧が同じ**（同じ行動パック・リソースパック）。これは StartGame でしか送れない。違う本体へは
  移れない（名前で指したときは理由を表示・アドレスで指したときはふつうの Transfer になる）。
- **同じ次元へ出る**ときだけロード画面なし。行き先で最後にいた次元が違えば ChangeDimension を使う（短い読み込み画面が出る）。
- 持ち物・位置・効果などはワールドごと（行き先のワールドに保存してあるものを読む）。持ち物を持ち越す仕組みは無い。

## 中でしていること

1. 元の本体: 条件を確かめる → 暗転（CameraInstruction の fade）→ 0.3 秒待つ。
2. 元の本体: クライアントに見せていたエンティティ・ボスバー（送ったパケットを見て覚えている）・プレイヤー一覧・
   スコアボードの表示・自分の効果・タイトル・音・霧・入力ロック・カメラを消すパケットを作り、保存して、入口へ Move。
   ほかの人には「抜けた」と同じ後始末（スクリプトには playerLeave）。
3. 入口: その最後のバッチを送り、接続の持ち主を行き先の本体へ変えて、引き継ぎ（Resume）を渡す。
   このあと元の本体から届いたものは捨てる。行き先が止まっていれば、戻るまで溜めて待つ（120 秒）。
4. 行き先の本体: 続きから（StartGame 以外を送る）。ゲームルール・出現地点・効果・持ち物・チャンクを送り、
   ほかの人には「入った」（スクリプトには playerJoin・playerSpawn）。

プレイヤーの番号（runtime id）はクライアントが StartGame で覚えていて変えられない。行き先のワールドのエンティティと
ぶつからないよう、入口が本体を 2 つ以上持つときは `2^40 + 入口の接続番号` を割り当てる。

## 試し方

`tools/move-test/run.sh`（入口 1 つ + 本体 2 つを手元で起こして gt-join-2670 で行き来する）。
