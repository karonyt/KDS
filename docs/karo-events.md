# karo だけのスクリプトのイベント

BDS に無い、karo-server だけのイベント。`@minecraft/server` には足さず、`globalThis.karo` から使う。
BDS では `globalThis.karo` が無いので、アドオンは有るかどうかで karo か見分けられる。型は `docs/karo-events.d.ts`。

```js
const k = globalThis.karo;
if (k) {
    // karo: しゃがんだ瞬間だけ呼ばれる（毎 tick 全員を見なくてよい）
    k.afterEvents.playerSneak.subscribe((ev) => { if (ev.isSneaking) 居合を溜める(ev.player); });
    // 範囲: 入った・出た瞬間だけ
    k.regions.add("core:12", { dimension: "minecraft:overworld", center: { x: 100, y: -64, z: 200 }, radius: 250, height: 400 });
    k.beforeEvents.regionEnter.subscribe((ev) => { if (禁止(ev.player)) ev.cancel = true; }, { regionIds: ["core:12"] });
} else {
    // BDS: 今までどおり system.runInterval で見る
}
```

## 決まり

- 入口: `karo.afterEvents.<名前>`・`karo.beforeEvents.<名前>`。中は ScriptAPI と同じ Signal（`subscribe(cb, options?)`・`unsubscribe(cb)`）。
  `world.afterEvents` などの BDS の入口と、BDS のイベントの動きは変えない。
- 名前: lowerCamel で「物＋動き」（BDS と同じ並び）。取り消せる物は before と after に同じ名前。Rust と JS の中のキーは `KaroBeforeEvents.<名前>`・`KaroAfterEvents.<名前>`。
- 欄: BDS と同じ書き方（`player` か `entity`・`block`・`dimension`・`itemStack`）に、そのイベントだけの値を足す。
- before: `cancel`（既定 false）を true にすると、その動きをしない。ハンドラの中は、ほかの before と同じく読むだけ（ワールドを変えたいときは `system.run`）。
- after: tick の終わりにまとめて届く（BDS の after と同じ）。
- 費用: 購読が無ければ Rust は何もしない（ビットを 1 つ見るだけ）。全員の状態の比べ（しゃがむ・手の物など）は Rust が毎 tick 行い、変わった時だけ JS を呼ぶ。
  全部の購読を `unsubscribe` すると、比べもやめる。
- 統合版の人と Java の人の両方で出る（Java で出ない物は表に書く）。

## 一覧（karo の独自）

### 体の状態（変わった時だけ）

| 名前 | いつ | 欄 | 取消 |
|---|---|---|---|
| `playerSneak` | しゃがんだ・立った | `player`・`isSneaking` | |
| `playerSprint` | 走り始め・終わり | `player`・`isSprinting` | |
| `playerSwim` | 泳ぎ始め・終わり | `player`・`isSwimming` | |
| `playerGlide` | エリトラの滑空の始め・終わり | `player`・`isGliding` | before（始める時だけ）: 滑空させない |
| `playerFly` | クリエイティブの飛行の始め・終わり | `player`・`isFlying` | |
| `playerShield` | 盾を構えた・下ろした | `player`・`isBlocking` | |
| `playerJump` | 跳んだ | `player` | |
| `playerFallStart` | 落ち始めた（足が離れて下がり始めた） | `player` | |
| `playerLand` | 着地した | `player`・`fallDistance`・`block`（足の下）・`dimension`・`wasGliding`。options `{ minFallDistance }` | |
| `playerHeldItemChange` | 手の物が変わった（持ち替え・同じ枠の中身が変わった） | `player`・`slot`・`previousSlot`・`beforeItemStack`・`itemStack` | |
| `playerEquipmentChange` | 頭・胴・脚・足・左手が変わった | `player`・`slot`（`Head`〜`Offhand`）・`beforeItemStack`・`itemStack`。options `{ slots }` | |
| `entityMount` | 乗った | `rider`（プレイヤー）・`mount` | before: 乗らない |
| `entityDismount` | 降りた | `rider`・`mount` | |
| `playerXpChange` | 経験値・レベルが変わった | `player`・`previousXp`・`xp`・`previousLevel`・`level` | |
| `playerFoodChange` | 空腹度が変わった | `player`・`previousFood`・`food`・`saturation` | |
| `playerChunkChange` | 別のチャンクへ入った | `player`・`dimension`・`previousDimension`・`from {x,z}`・`to {x,z}` | |
| `playerBlockEnter` | 足のブロックの種類が変わった（ポータル・水・草など） | `player`・`block`・`dimension`・`previousTypeId` | |
| `playerPingChange` | 通信の遅延が 10 ms 以上変わった | `player`・`previousPing`・`ping`（ms） | |

### 範囲・近く

| 名前 | いつ | 欄 | 取消 |
|---|---|---|---|
| `regionEnter` | `karo.regions` の範囲に入った | `player`・`regionId`・`dimension`。options `{ regionIds }` | before: 前の位置へ戻す |
| `regionLeave` | 範囲から出た（範囲を消した時も） | 同じ | |
| `entityNear` | `karo.nearby` の種類が半径に入った | `player`・`entity`・`watchId`・`distance`。options `{ watchIds }` | |
| `entityFar` | 離れた（`leaveRadius` より遠く・消えた） | `player`・`entity`・`watchId` | |

```js
karo.regions.add(id, { dimension, min: {x,y,z}, max: {x,y,z} });            // 箱（max は含まない）
karo.regions.add(id, { dimension, center: {x,y,z}, radius });               // 球
karo.regions.add(id, { dimension, center: {x,y,z}, radius, height });       // 円柱（center.y から上へ height）
karo.regions.remove(id); karo.regions.has(id); karo.regions.getIds(); karo.regions.clear();
karo.regions.getRegionsAt(dimension, location); karo.regions.getPlayerRegions(player);
karo.nearby.add(id, { types: ["minecraft:zombie", "minecraft:player"], radius: 10, leaveRadius: 12 });
karo.nearby.remove(id);
```

- 範囲は足の位置で決める。調べるのは足のブロックが変わった時と範囲を足した・消した時だけ（チャンクごとの表で引く。256 チャンクより広い範囲は毎回調べる）。
- 近くは、見張る種類のモブ（とプレイヤー）だけを毎 tick 比べる（見張りの数 × その種類の数 × 人数）。

### 入力（押した・離した）

| 名前 | いつ | 欄 |
|---|---|---|
| `playerInput` | 入力の印が変わった | `player`・`pressed`・`released`・`held`（印の名前の配列）・`moveVector`・`inputMode`。options `{ buttons: [...] }`（Rust の側でも絞る） |
| `playerMoveVector` | 動かす向き（WASD・スティック）が変わった | `player`・`previousMoveVector`・`moveVector` |
| `playerBlockDig` | ブロックを掘り始めた・やめた・終えた | `player`・`block`・`dimension`・`blockFace`・`action`（`Start`・`Abort`・`Stop`・`Continue`） |

- 印の名前は統合版の PlayerAuthInput の InputData（gophertunnel の `InputFlag…` から `InputFlag` を除いた名前。`karo.inputButtons` に全部）。
  - 押し続ける印（`JumpDown`・`SneakDown`・`SprintDown`・`Up`・`Down`・`Left`・`Right`・`Sneaking`・`Sprinting`・`Jumping` など）は押した時に `pressed`、離した時に `released`。
  - その時だけの印（`StartJumping`・`StartSneaking`・`StartSprinting`・`StartGliding`・`StartSwimming`・`StartFlying`・`StartCrawling`・`StartUsingItem`・
    `MissedSwing`（空振り＝左クリック）・`PerformItemInteraction`（使う＝右クリック）・`PerformBlockActions`・`JumpPressedRaw` など）は `pressed` にだけ入る。
  - 入力方式（タッチ・キーボード・ゲームパッド・VR）は `inputMode`（正式の `playerInputModeChange` でも取れる）。
- **取れない物**: キーボードの任意のキー（R・F・数字など）・マウスのボタンそのもの・視点の切り替え（F5）は、クライアントがサーバーへ送らないので取れない。
  持ち替え（ホットバー）は正式の `playerHotbarSelectedSlotChange`、エモートは正式の `playerEmote` で取る。
- **Java の人**: 届く分を同じ名前に当てる。`Up`・`Down`・`Left`・`Right`・`JumpDown`・`SneakDown`・`SprintDown`（ServerboundPlayerInput のキー）、
  `Sneaking`・`Sprinting`・`Jumping`・`StartJumping`・`StartSwimming`・`StopSwimming`・`StartGliding`・`VerticalCollision`・`HorizontalCollision`（動きから）、
  `MissedSwing`（腕を振った。Java は当たった時も振る）、`PerformItemInteraction`（使う）。ほかの印は Java では出ない。`moveVector` は -1・0・1 だけ。
  `playerBlockDig` は Java の PLAYER_ACTION（始め・やめた・終えた）から出す（`Continue` は無い）。

### サーバー

| 名前 | いつ | 欄 |
|---|---|---|
| `tickEnd` | tick の終わり（次の tick のスクリプトで届く） | `currentTick`・`durationMs`（本体がその tick に使った時間）・`tps`（最後の 20 tick） |

### ほかの担当

| 名前 | いつ | 欄 | 取消 |
|---|---|---|---|
| `farmlandTrample`（before） | 畑に落ちて土に変わる直前（落ちた高さ − 0.5 の確率。Java と同じ） | `entity`（今はプレイヤーだけ）・`block`・`dimension`・`fallDistance` | 畑を残す（落下ダメージは受ける） |
| `itemFrameItemRemove` | 額縁から物を取る（コマンドの担当） | `player`・`block`・`dimension`・`itemStack`・`frameType` | before: 取らせない |
| `fishCast`（after） | 竿を投げて浮きが出た（戦いの担当） | `player`・`hook`（浮き）・`dimension`・`location`（浮きの位置） | — |
| `fishBite`（after） | 浮きが沈んだ（ActorEvent 13 と同じ時） | 同じ | — |
| `fishCatch`（before・after） | かかっている間に巻いて獲物が決まった所・生き物を引っかけて巻いた所 | 同じに `itemStack`（写し。生き物のときは無し）・`hookedEntity`・`lootTable`（`fish`・`junk`・`treasure`）・`experience` | before: 物も経験値も渡さない（生き物は引かない。竿は減る）。`itemStack`・`experience` を書き換えるとその物・量を渡す。使い方は `docs/karo-events-fish.md` |

## 正式な API にある物（karo の独自は作らない）

ディスク上の `@minecraft/server` 2.8.0-beta（1.26.20）の index.d.ts にある物。karo で出ているかを確かめた（試験は gt-join の kevents）。

| 欲しいこと | 正式のイベント | karo での状態 |
|---|---|---|
| ジャンプ・しゃがむのボタン | `world.afterEvents.playerButtonInput`・`player.inputInfo.getButtonState` | 12/8 直した: 前は Jump の「押した」だけで「離した」が出ず、Sneak はしゃがみの状態で見ていた。今はボタンの印（JumpDown・SneakDown。Java はキー）の変わり目 |
| 動かす向き | `player.inputInfo.getMovementVector()` | 統合版は MoveVector、Java はキー（-1・0・1） |
| 入力方式 | `playerInputModeChange`・`inputInfo.lastInputModeUsed` | 12/8 直した: lastInputModeUsed が端末の種類から決めていたのを、PlayerAuthInput の InputMode に |
| 持ち替え | `playerHotbarSelectedSlotChange` | 出ている |
| 持ち物の枠の中身 | `playerInventoryItemChange`（Hotbar・Inventory。防具・左手は入らない＝karo の `playerEquipmentChange`） | 出ている |
| HP | `entityHealthChanged` | 出ている |
| 弓・クロスボウを引く・放す、食べ始め・食べ終わり | `itemStartUse`・`itemReleaseUse`・`itemStopUse`・`itemCompleteUse` | 出ている |
| 落下ダメージの前（量・取消） | `world.beforeEvents.entityHurt`（`damageSource.cause === "fall"`・`damage` を書き換え可） | 出ている |
| 拾う前（取消） | `world.beforeEvents.entityItemPickup` | 出ている |
| エモート | `playerEmote` | 出ている |
