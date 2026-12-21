# karo.view — 見る人ごとの見え方（karo-server だけ）

見る人（`viewer: Player`）1 人にだけ、ほかの人と違う物を見せる API。型は `docs/karo-view.d.ts`。
BDS には無いので、`globalThis.karo?.view` で見分ける。

| 種類 | 関数 | 送るもの（その人にだけ） |
|---|---|---|
| 頭の上の名前 | `setNameTag(viewer, entity, text)`・`resetNameTag(viewer, entity?)`・`getNameTag` | SetActorData（4 番 Name） |
| 隠す | `hideEntity(viewer, entity)`・`showEntity(viewer, entity?)`・`isEntityHidden` | RemoveActor・（戻すとき）AddActor / AddPlayer |
| 偽ブロック | `setBlockType(viewer, dim, loc, type)`・`setBlockPermutation(…, perm)`・`getBlockPermutation`・`resetBlock`・`resetBlocks`・`getBlockCount` | UpdateBlock |
| 時刻 | `setTimeOfDay(viewer, t, { frozen? })`・`getTimeOfDay`・`isTimeFrozen`・`resetTime` | SetTime（止めるときは GameRulesChanged doDayLightCycle=false も） |
| 天気 | `setWeather(viewer, "Clear" \| "Rain" \| "Thunder")`・`getWeather`・`resetWeather` | LevelEvent 3001〜3004 |
| ゲームルール | `setGameRule(viewer, rule, value)`・`getGameRule`・`resetGameRule(viewer, rule?)`・`setShowCoordinates(viewer, show)` | GameRulesChanged |
| まとめて | `reset(viewer)` | 上のどれも本当の値で |

```js
const v = globalThis.karo?.view;
if (v) {
    v.setNameTag(alice, bob, "§c敵国の人");          // alice にだけ bob の名前が赤く
    v.hideEntity(alice, ghost);                       // alice にだけ ghost が見えない
    v.setBlockType(alice, alice.dimension, { x: 10, y: 64, z: 5 }, "minecraft:gold_block");
    v.setTimeOfDay(alice, 18000);                     // alice だけ夜（止める）
    v.setWeather(alice, "Rain");
    v.setShowCoordinates(alice, true);                // alice だけ座標を出す
    v.reset(alice);                                   // 全部戻す
}
```

## 仕組み（src/game/view.rs）
- 上書きは「見る人の runtime id → 上書き」の表に覚え、その人あてに送る直前（main.rs の送る所・`Session::take_batch`）に、
  送るパケットを 1 つずつ見て書き換える・捨てる・すぐ後ろに足す。ゲームのほかの所は何も知らなくてよい。
  - 名前: AddActor・AddPlayer・AddItemActor・SetActorData の直後に、上書きの名前だけの SetActorData を足す（本体の名前が変わっても・近づき直しても上書きが勝つ）。
  - 隠す: AddActor・AddPlayer・AddItemActor・AddPainting・SetActorData と、先頭が runtime id のもの（MoveActorAbsolute/Delta・MovePlayer・ActorEvent・MobEffect・UpdateAttributes・MobEquipment・MobArmorEquipment・SetActorMotion）を捨てる。
  - 偽ブロック: UpdateBlock・UpdateBlockSynced（0 層）はブロックを差し替える。UpdateSubChunkBlocks は後ろに UpdateBlock を足す。
    LevelChunk・SubChunk のあと、そのチャンクの偽ブロックを UpdateBlock で足し、1 秒後（20 tick）にもう 1 回送る（クライアントがチャンクを読み終える前の UpdateBlock を捨てるかもしれないので、念のため）。
  - 時刻: SetTime の値を差し替える（止める: 決めた値・進める: 全体の時刻＋ずれ）。
  - 天気: 3001・3003 は雨の、3002・3004 は雷の上書きで差し替える。
  - ゲームルール: GameRulesChanged の中の上書きした名前の値を差し替える。
- 上書きが 1 つも無いとき、送る所は原子の印を 1 回読むだけで戻る（費用なし）。
- 上書きはこの鯖の中だけ（保存しない）。見る人が抜ける・別の鯖へ移る（Session が消える）と消す（script の抜けた処理と、10 秒ごとの掃除）。
  相手（名前・隠す）がいなくなったときも 10 秒ごとの掃除で消す。

## 注意
- 見た目だけ。当たり判定・壊す・置く・レッドストーン・時刻で決まること（モブの湧き・寝られるか）・天気で決まること（火が消える・雷）・
  ゲームルールの働き（keepInventory・pvp など）はサーバーの本当の値のまま。
- 偽ブロックはクライアントとサーバーでブロックがずれる。空気に固いブロックを見せると、その人は乗ろうとしてサーバーに戻される（引き戻し）。
  固いブロックを空気に見せると、その人には穴に見えるが落ちない。壊そうとすると本当のブロックが壊れる（偽ブロックは残る）。
- 隠したプレイヤーはプレイヤー一覧（Tab）には残る。隠した相手に乗っている・乗られているときの見え方は確かめていない。
- 飛び道具などモブ・プレイヤー・落ちている物以外は、showEntity ですぐには出し直さない（次にゲームが出すときから見える）。
- Java 版の人（src/java）には、天気・時刻を別の道で送っているので効かないものがある（確かめていない）。
