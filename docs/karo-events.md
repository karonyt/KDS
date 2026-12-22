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

### 能力の印（karo.abilities）

```js
karo.abilities.set(player, { build: false, mine: false, doors: false, containers: false }); // false の印を外す
karo.abilities.reset(player);   // 全部戻す
karo.abilities.get(player);     // { build, mine, doors, containers, attackPlayers, attackMobs }（外していれば false）
```

- UpdateAbilities の基本の層の値から外すだけ（層・速さ・権限は BDS と同じ形のまま）。ゲームモード・op・飛行の値はそのままで、reset で元に戻る。
- ゲームモードを変えても残る（送り直すたびに外す）。入り直すと全部戻る（アドオンが入ったときに付け直す）。
- 実機は印の無い操作を予測しない（扉が一瞬開く・ブロックが一瞬消える、が起きない）。サーバーも同じ印で断る（壊す・置く・扉/スイッチ・入れ物・人/モブを殴る）。
- 変わらない set は何も送らない。

### コマンドの補完（karo.commands）

```js
// startup で registerEnum("my:homes", ["default"]) と、その列挙を使う引数を登録しておく
karo.commands.setEnum(player, "my:homes", ["default", "farm"]); // その人だけの候補
karo.commands.resetEnum(player, "my:homes");                    // 全員と同じに戻す
karo.commands.setEnumForAll("my:countries", names);             // 全員の候補（あとから入る人にも）
karo.commands.setHidden(player, ["my:admin"]);                  // その人の一覧に出さない（[] で全部出す）
```

- 候補は UpdateSoftEnum、一覧は AvailableCommands で送る。変わらなければ送らない。
- 見た目だけ。候補に無い値も打てるし、隠したコマンドも打てば動くので、受けた側で確かめる。
- setEnum・setHidden は入り直すと消える（アドオンが入ったときに付け直す）。空・128 字を超える値は除き、同じ値は 1 つにする。4096 個まで。
- 登録していない列挙・コマンドは TypeError。Java 版の人の候補は変わらない。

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
| `itemFrameItemRemove`（before・after） | 額縁から物を取る（叩いて落とす・入った額縁を壊そうとして物だけ落とす・クリエイティブで消す。統合版・Java とも） | `player`・`block`（額縁）・`dimension`・`itemStack`（入っていた物の写し）・`frameType`（`minecraft:frame`・`minecraft:glow_frame`） | before: 物を残す（落とさない・消さない。額縁も壊れない） |
| `fishCast`（after） | 竿を投げて浮きが出た（戦いの担当） | `player`・`hook`（浮き）・`dimension`・`location`（浮きの位置）・`isInWater`（浮きが水に浮いているか） | — |
| `fishBite`（after） | 浮きが沈んだ（ActorEvent 13 と同じ時） | 同じ | — |
| `fishCatch`（before・after） | かかっている間に巻いて獲物が決まった所・生き物を引っかけて巻いた所 | 同じに `itemStack`（写し。生き物のときは無し）・`hookedEntity`・`lootTable`（`fish`・`junk`・`treasure`）・`experience` | before: 物も経験値も渡さない（生き物は引かない。竿は減る）。`itemStack`・`experience` を書き換えるとその物・量を渡す。使い方は `docs/karo-events-fish.md` |

<!-- ==== A: ブロックの変化（kev-blocks） ここから ==== -->
### ブロックの変化（原因つき）

| 名前 | いつ | 欄 | 取消 |
|---|---|---|---|
| `blockChange` | 流れ・火・葉・溶ける・育つ・モブ・ディスペンサー・ピストン・爆発でブロックが変わる | `block`（変わる位置。before は今のブロック、after は変わったあと）・`dimension`・`previousPermutation`・`newPermutation`（before でも変わったあとの姿）・`cause`・`source?`（実体かブロック）・`isLiquidLayer`（水を含むブロックの水の層）・`regionIds`（その位置の `karo.regions`）・`blocks?`（爆発・ピストンの before だけ: 全部の `{block, previousPermutation, newPermutation, regionIds}`）。options `{ causes, regionIds }` | before: 変えない（下） |

プレイヤー・コマンド・スクリプトが変えたものは出さない（正式の `playerBreakBlock`・`playerPlaceBlock` などを使う）。統合版・Java のどちらの人がいても同じに出る（サーバーの中の変化なので）。

| cause | 出る時 | source |
|---|---|---|
| `Fluid` | 水・溶岩が流れ込む・引く・物を流す、固まる（丸石・黒曜石・石・玄武岩。lava cast もここ）、水を含むブロックの水の層 | なし |
| `Fire` | 燃え広がる・燃え尽きる・火が消える、溶岩が周りに火をつける、雷の火 | なし |
| `LeafDecay` | 葉が枯れて消える | なし |
| `Melt` | 氷が溶けて水になる・積もった雪が消える | なし |
| `Grow` | 作物・茎（スイカ・カボチャの実も）・サトウキビ・サボテン・竹・昆布・ネザーウォート・ココア・スイートベリー・苗木（木）・草・菌糸・つたの成長（ランダム tick）、骨粉 | 骨粉はプレイヤー（ディスペンサーの骨粉は `Dispenser`） |
| `Mob` | エンダーマンが持ち上げる・置く、羊が草を食べる、ラヴェジャーが作物などを壊す、ウィザーがまわりを壊す・ウィザーローズ、ゾンビなどが扉を壊す、ウサギがニンジンを食べる、キツネがベリーを取る、シルバーフィッシュが石に潜る・出てくる、スノーゴーレムの雪の跡、村人の畑（取る・植える）、カエルの卵、アドオンのモブの eat_block | そのモブ（出てくるシルバーフィッシュ・eat_block はなし） |
| `Dispenser` | ディスペンサーが水・溶岩を置く・汲む、骨粉、火打石（火・TNT）、シュルカーボックスを置く | ディスペンサーのブロック |
| `Piston` | ピストンが押す・引く・壊す（動き始めに 1 回。実際の置き換えは 2〜3 tick 後） | ピストンのブロック |
| `Explosion` | 爆発で壊れる（正式の `world.beforeEvents.explosion` のあと） | 爆発させたモブ（TNT などはなし） |

- 取消: 1 つの変化は `cancel = true` で変えない（燃え広がらない・流れ込まない・育たない・持ち上げない…）。
  爆発の before は 1 回の爆発で 1 回（`blocks` に全部）。`cancel` で全部を残す。`blocks` から外した物だけを残すこともできる。
  ピストンの before も 1 回の動きで 1 回。`cancel`（か `blocks` から 1 つでも外す）で伸びない。縮むときは引かずに縮む。
- 出ない物（karo に作りが無い）: 水が凍る・雪が積もる・コンクリートパウダーが固まる（`Fluid` に入れない）・銅の錆び・スカルク・耕地が乾く・落ちる砂・支えが無くなって壊れる・ドラゴン・トライアルスポナー・卵がかえる・巣のはちみつ。
  ディスペンサーで耕す・カボチャなどを置くは、karo のディスペンサーに無い。
- 同じ種類の中の変化は出さない: 火の年齢・葉の印・流れの深さ（`Fire`・`LeafDecay`・`Fluid`。毎 tick 大量で、見た目も変わらないため）。作物の育ちは出す。
- 費用: 購読が無ければビットを 1 つ見るだけ。購読の options（`causes`・`regionIds`）は全部の購読の和を Rust が持ち（どれか 1 つでも絞り無しなら絞らない）、当たらない変化は JSON も作らない。
  before は 1 回ごとに JS を呼ぶので、流れ・火・成長を見るときは `regionIds` で範囲に絞る（国の保護など）。範囲は `karo.regions.add` で登録する。
  ```js
  karo.regions.add("country:12", { dimension: "minecraft:overworld", min: {x: 0, y: -64, z: 0}, max: {x: 160, y: 320, z: 160} });
  karo.beforeEvents.blockChange.subscribe((ev) => { ev.cancel = true; }, { causes: ["Fire", "Explosion", "Piston", "Mob"], regionIds: ["country:12"] });
  ```
  爆発・ピストンは範囲に入る分だけが `blocks` に入る（範囲の外は止めない）。ほかの購読の絞りの和なので、届いた `blocks` に別の範囲の物が入ることがある（`regionIds` で見分ける）。

正式にある物（karo の独自ではない）: `world.beforeEvents.explosion`・`world.afterEvents.explosion`・`blockExplode`・`pistonActivate`。
karo で出ている（src/script/events.rs の explosion_before・exploded、host/world1.rs の pistonActivate。`pistonActivate` は伸び切った・縮み切ったときで、BDS の動き始めとは時刻が少し違う）。
<!-- ==== A ここまで ==== -->

<!-- ==== B: 容器・ホッパー（kev-cont） ここから ==== -->
### 容器・ホッパー（担当 B。`src/script/kevents_cont.rs`）

| 名前 | いつ | 欄 | 取消 | Java | 費用の絞り方 |
|---|---|---|---|---|---|
| `containerOpen` | 入れ物・作業ブロックの画面を開く（チェスト・樽・シュルカー・かまど類・醸造台・ホッパー・ドロッパー・ディスペンサー・クラフター・エンダーチェスト・作業台・金床・エンチャント台・砥石・鍛冶台・石切台・機織り機・地図製作台・ビーコン・パックの作業台）、モブの持ち物（馬・ロバ・ラバ・ラマ・チェスト付きトロッコ・ホッパー付きトロッコ・チェスト付きボート）を開く | `player`・`block`（ブロックのとき）・`entity`（モブのとき）・`dimension`・`containerType`（ブロックかモブの typeId）。options `{ containerTypes }` | before: 開かない（画面を出さない。ふたも開かない） | 出る（同じ道） | 購読が無ければビットを見るだけ |
| `containerItemMove` | 画面の中で物を動かした（どこから・どこへ・何を何個） | `player`・`itemStack`（動いた数）・`amount`・`from {type, slot}`・`to {type, slot}`・`containerType`・`block`/`entity`（開いている入れ物）・`dimension`。options `{ containerTypes, includePlayerInventory }` | before: 動かさない（統合版は要求を丸ごと断って持ち物を送り直す。Java はクリックの前へ戻して送り直す） | 出る（クリックの前後の差から） | 購読が無ければビットを見るだけ。持ち物の中だけの動きは `includePlayerInventory` の購読があるときだけ JSON を作る |
| `hopperItemMove` | ホッパーが物を渡した・取った・吸った、ドロッパーが前の入れ物へ入れた・前へ落とした、ディスペンサーが前へ落とした（ふつうの物） | `block`（ホッパー・ドロッパー・ディスペンサー）・`dimension`・`itemStack`・`from`・`to`（`{ type, block?, entity?, slot? }`）・`regionIds`（そのブロックが入っている範囲）。options `{ regionIds, toBlockTypes }` | before: その動きをしない（ドロッパー・ディスペンサーは失敗の音） | ワールドの動きなので人に関係なく出る | **範囲で絞る**: どの購読も `regionIds` を付けていれば、Rust がその範囲の中のブロックだけ JSON を作って JS を呼ぶ。付けない購読が 1 つでもあれば全部のホッパー（重い）。**行き先の種類で絞る**: `toBlockTypes`（`*` は何文字でも）を付けると、行き先（to）がその種類のブロックの動きだけ。どの購読も付けていれば、Rust が当たらない動きの JSON を作らず JS も呼ばない（自分も前のブロックも当たらないホッパーは何も用意しない）。toBlockTypes を知らない古い KDS では、オプションが無視されて全部来る（購読の中でも種類を確かめること） |

- `from.type`・`to.type`（containerItemMove）: `container`（開いている入れ物の場所。エンダーチェスト・モブの持ち物も）・`ui`（作業台・金床などの入れる場所と、持ち物の 2×2 のクラフト。統合版の UI の窓）・
  `inventory`（持ち物 0〜35。0〜8 がホットバー）・`armor`（0 頭〜3 足）・`offhand`・`cursor`（手で掴んでいる物）・`bundle`（バンドルの中）・`drop`（捨てた）・`destroy`（クリエイティブで消した）。
  - 既定は `container` か `ui` に触れる動きだけ。持ち物の中だけの動き（ホットバーの並べ替え・カーソル → 持ち物など）も欲しいときは `includePlayerInventory: true`。
  - 統合版はチェストから持ち物へ移すとき、クライアントが「チェスト → カーソル」と「カーソル → 持ち物」の 2 つに分けることがある（後のほうは持ち物の中だけの動き）。シフトクリックは 1 つ（`container` → `inventory`）。
  - 統合版の 1 つの要求（ItemStackRequest）の中に動きがいくつかあるときは、それぞれ出す。1 つでも止めたら要求を丸ごと断る。
    同じ束の中でほかの要求が失敗した（持ち物のずれ）ときは、どれが通ったか分からないので after は出さない。
  - Java はクリックの前後の差を「減った所 → 増えた所（同じ物どうし）」で組にする。引きずって配る・ダブルクリックで集めるも、組ごとに 1 つ出る。
  - クラフトの結果を取る・作業ブロックの出来上がり・取引・クリエイティブの取り出しは出さない（作業台・取引の担当のイベント）。
- `from`・`to`（hopperItemMove）の `type`: `block`（入れ物のブロック。`slot` はその入れ物の場所。堆肥箱は `slot` 無し）・`entity`（チェスト付き・ホッパー付きトロッコ）・`item`（ホッパーが吸った落ちている物。`entity` が落ちている物）・`world`（前へ落とした）。
- hopperItemMove の before の中で入れ物の中身を読むと、その tick のホッパーの動きの前のことがある（書き込みは tick の終わりにまとめる）。before の中で入れ物を書き換えない（`system.run` で）。
- **正式の `playerInventoryItemChange`（after）との違い**: 正式は持ち物（Hotbar・Inventory）の枠の中身が変わった「結果」を枠ごとに出す（取消なし・どこから来たかは無い）。
  karo の `containerItemMove` は「どこから・どこへ・何を何個」の 1 つの動きで出し、before で止められる。開いている入れ物の場所・カーソル・防具・左手も入る。
- 閉じる: 正式の `blockContainerClosed`・`entityContainerClosed`（after）で足りるので karo では作らない（閉じるのは取り消しても意味が薄い）。
  karo の `containerOpen` の after は、正式の `blockContainerOpened`（入れ物だけ）に無い作業台・作業ブロックも出る。
<!-- ==== B ここまで ==== -->

<!-- ==== C: 傷・飛び道具・ワープ・湧き・チャンク（kev-dmg） ここから ==== -->
### 傷・飛び道具・ワープ・湧き・チャンク

| 名前 | いつ | 欄 | 取消 | Java の人 | 費用 |
|---|---|---|---|---|---|
| `entityDamage`（before） | 防具・耐性・防護（モブは防具・`damage_sensor`）で減らした後、体力を減らす直前。正式の `entityHurt`（before）の後 | `entity`・`damage`（減らした後。**書き換え可**、0 以下は取消と同じ）・`rawDamage`（減らす前＝正式の entityHurt を通った量）・`cause`（EntityDamageCause）・`damagingEntity`・`damagingProjectile`・`weapon`（殴った手の物。素手・飛び道具・モブの近接は undefined）・`isCritical`（落ちながらの一撃・会心の矢）。options `{ entityTypes, causes }`（JS で絞る） | 傷を受けない（無敵時間・防具の耐久・トーテムも動かない） | 出る（同じ survival::hurt） | 購読が無ければビットを見るだけ |
| `projectileHit`（before） | 飛び道具が当たる直前。矢・トライデント・火の玉・シュルカーの弾・ラマの唾・ウィザーの頭蓋骨（arrows.rs）、雪玉・卵・パール・経験値瓶・ポーション・ウィンドチャージ（thrown.rs） | `projectile`・`source`・`dimension`・`location`・`hitVector`・`hitEntity` か `hitBlock`＋`blockFace` | **その場で消える**（すり抜けではない）。傷・刺さる・効果・パールのワープ・卵のヒヨコ・正式の projectileHit（after）は無い | 出る（飛び道具はサーバーが動かす） | 同上 |
| `playerWarp`（before・after） | エンダーパールが落ちた・コーラスフルーツを食べた（行き先が決まった後） | `player`・`dimension`・`fromLocation`・`toLocation`（足の位置。**before で書き換え可**）・`cause`（`EnderPearl`・`ChorusFruit`）。options `{ causes }` | 飛ばない（パールの 5 の傷も無い。パールは消える） | 出る | 同上 |
| `playerPortal`（before） | ネザーゲート（中にいる時間が満ちた時）・エンドポータル・エンドゲートウェイで移る直前 | `player`・`fromDimension`・`toDimension`・`portal`（`Nether`・`End`・`EndGateway`。ゲートウェイは toDimension もエンド） | 移らない。一度ポータルから出るまで、また呼ばれない | 出る（同じ dimension::tick） | 同上 |
| `entitySpawn`（before） | モブを出す直前 | `typeId`・`location`・`dimension`・`cause`（`Natural`・`Spawner`・`SpawnEgg`・`Born`・`Command`）。options `{ entityTypes, causes }`（JS で絞る） | 出さない（スポーンエッグは減らない・/summon は失敗・繁殖は子だけ出ない） | 出る | 同上（自然湧きも購読が無ければ JSON を作らない） |
| `chunkLoad`・`chunkUnload` | サーバーがチャンクを読み込んだ・手放した（モブの tick が「読み込み済み」にした・外した。プレイヤーの tick 距離・tickingarea。1 秒に 1 回まとめて） | `dimension`・`x`・`z`（チャンク座標） | | 出る | 同上 |

- `cause` の決まり: `Natural`＝自然湧き（地上・洞窟・スライム・ネザー・ファントム）、`Spawner`＝スポナー・試練のスポナー、`SpawnEgg`＝スポーンエッグ（手・ディスペンサー）、`Born`＝繁殖（動物・村人）、`Command`＝/summon・/ride の summon_rider。
- **出ない物**: スクリプトの `spawnEntity`・`runCommand("summon …")` はスクリプトの中（入れ子）なので before を呼べない（取消できない）。正式の `entitySpawn`（after）で見る。
  ほか、襲撃・構造物・投げた卵のヒヨコ・エンダーマイト・変身・独自モブの子・行動パックの `spawn_entity` などは今は出さない。
- `entityDamage` の `damagingEntity`・`damagingProjectile` は正式の `entityHurt` と同じ（殴った者が分からない傷は undefined）。
- チャンクの読み込みは「ワールドの写し（メモリの cache）」ではなく、モブ・ブロックの tick の範囲（BDS の「読み込まれたチャンク」に近い物）。地形がまだ出来ていないチャンクは出来てから。
- コーラスフルーツのワープは 12/8 に足した（前は食べても飛ばなかった）。横・縦 ±8 を 16 回試し、足の下が固く体が空いた所へ。食べた後の待ち時間（クールダウン）はまだ無い。
<!-- ==== C ここまで ==== -->

<!-- ==== D: 文字・コマンド（kev-text） ここから ==== -->
### 文字・コマンド（担当 D）

| 名前 | いつ | 欄 | 取消 | Java |
|---|---|---|---|---|
| `signChange` | 看板（吊り看板も）の文字を書いた。文字が変わった面だけ（ふつう 1 つ） | `player`・`block`・`dimension`・`side`（`"Front"`・`"Back"`）・`text`（before で書き換え可。256 バイトまで）・`previousText` | before: 書かない（今の看板をその人へ送り直すので、元の文字のまま） | 出る（SIGN_UPDATE は統合版と同じ所を通る） |
| `bookEdit` | 本と羽ペンに書いた・署名した | `player`・`slot`（持ち物の場所）・`pages`（書いたあとの全ページ。before で書き換え可。50 ページまで）・`previousPages`・`isSigning`・`title`・`author`（署名の時だけ。before で `title` も書き換え可） | before: 書かない（本をその人へ送り直す） | 出る（EDIT_BOOK。Java は全ページを 1 度に送るので 1 回にまとまる） |
| `commandRun` | コマンドを打つ前・打ったあと（バニラ・独自コマンド・`/scriptevent` も） | `sourceType`・`source`（プレイヤー・エンティティ。無ければ undefined）・`sourceBlock`（コマンドブロックの時）・`dimension`・`commandLine`（先頭の `/` なし。before で書き換え可）。after は＋`successCount`・`outputs`（`{ translate, with, success }` の配列。RawMessage にそのまま渡せる） | before: 打たない（プレイヤーには何も返らない。成功 0） | 出る（Java のコマンドは統合版の CommandRequest と同じ所を通る。`sourceType` は `Player`） |

- `sourceType`:
  - `Player`: プレイヤーが打った（統合版の CommandRequest・Java のコマンド）。
  - `CommandBlock`: コマンドブロック（`sourceBlock` にそのブロック）。
  - `Function`: function の 1 行ずつ（`/function`・tick.json・`/schedule`。`/function` の行そのものは打った人の種類で別に出る）。
  - `Entity`: 行動パックのアニメーション・`queue_command` が打った（`source` にそのモブ・プレイヤー）。
  - `Script`: スクリプトの `Entity.runCommand`・`Dimension.runCommand`。**JS の中から来るので before は呼ばれない**（入れ子では呼ばない仕組み。before の中から runCommand は読むだけなので例外）。after は届く。
  - `Server`: それ以外で一番外から打った物。
- 出ない物: `execute … run` の中のコマンド（`execute` の行で 1 回だけ出る）・スクリプトの API が中で打つコマンド（`scoreboard.setObjectiveAtDisplaySlot`・`world.setAbsoluteTime`・`playAnimation` などの実装）。
- before の中は読むだけ（`runCommand` は例外になる）。打ち直したいときは `commandLine` を書き換える（例: `say a` → `say b`）。
- 正式のイベントとの関係:
  - `world.beforeEvents.chatSend`: `/` で始まる物は届かない（統合版はクライアントが CommandRequest にして送る。Java もコマンドの包みで来る）。コマンドを見るのは `commandRun`。
  - `system.afterEvents.scriptEventReceive`: `/scriptevent` も `commandRun` を通る。before で止めると `scriptEventReceive` は出ない。書き換えた行の id・中身で届く。
  - 独自コマンド（`customCommandRegistry`）も `commandRun` を通ってから、登録した関数が呼ばれる。
- 費用: 購読が無ければ、看板・本・コマンドの所で見るのはビットだけ（本は今までどおりその場で書く。購読がある時だけ players.rs へ回して before を呼ぶ）。
  `commandRun` は購読があると、打つたびに送り主の JSON を作る（コマンドブロックの多いワールドでは after だけ・before だけにする）。

<!-- ==== D ここまで ==== -->

<!-- ==== E: 作業台・取引・寝る・落とす（kev-work） ここから ==== -->
### 作業台・取引・寝る・落とす（担当 E）

`result` が書き換えられる before は、`ev.result` に別の ItemStack を入れる（`ev.result.nameTag = …` のように直接変えてもよい）。
`ev.result = undefined` は `cancel` と同じ。書き換えたら、持ち物を丸ごと送り直す（統合版の ItemStackResponse は物の種類を運ばない）。
クライアントが見込んだ数・置き先に入らない時は、出来上がりを持ち物へ入れる（入らなければ足もと）。
止めた要求は断る（持ち物は元に戻り、送り直す）。

| 名前 | いつ | 欄 | 取消・書き換え | Java |
|---|---|---|---|---|
| `villagerTrade` | 村人・行商人と取引した | `player`・`entity`（相手。種類・位置は `entity` から）・`inputs`（払う物。回数を掛けた数）・`result`（もらう物） | before: 取引しない（回数も減らない）・`result` | 出る（窓の取引を統合版の要求にして通す） |
| `itemEnchant` | エンチャントテーブルで付けた | `player`・`block`・`dimension`・`itemStack`（前）・`result`（後）・`enchantments`（`{type, level}`）・`levelCost`（使うレベル＝ラピスの数）・`requiredLevel` | before: 付けない・`result` | 出る |
| `anvilUse` | 金床で直した・合わせた・名前を付けた | `player`・`block`・`dimension`・`left`・`right`（無ければ undefined）・`result`・`name`（名前付けの新しい名前）・`levelCost` | before: しない・`result`・`name`（変えると結果の名前を付け直す。undefined・空で消す） | 出る |
| `grindstoneUse` | 砥石でエンチャントを外した | `player`・`block`・`dimension`・`inputs`・`result`・`experience` | before: しない・`result`・`experience` | 出る |
| `furnaceTake` | かまど・溶鉱炉・燻製器の出来上がりを取った | `player`・`block`・`dimension`・`itemStack`（取った数）・`experience`（今は 0。karo はかまどの経験値をまだ渡していない） | before: 取らせない | 出る（クリックで出来上がりが減った時。押す前に戻す） |
| `brewComplete`（after） | 醸造台で出来上がった | `block`・`dimension`・`items`（できた瓶） | | 出る（ブロックの動き） |
| `playerCraft`（before） | 作業台・持ち物の 2×2・石切台で作る | `player`・`block`（持ち物の 2×2 なら undefined）・`dimension`・`recipeId`・`result`（回数を掛けた数） | 作らない・`result`。after は正式の `world.afterEvents.playerCraftRecipe` | 出る（Java のシフトは 1 回目だけ聞き、書き換えた物を続けて作る） |
| `playerSleep` | ベッドで眠った | `player`・`block`（頭のほう）・`dimension` | before: 眠らない（出現地点は先に決まる。統合版と同じ） | 出る |
| `playerWake`（after） | 起きた | `player`・`block`・`dimension`・`reason`（`Morning` 朝にした・雨が止んだ／`Left` 自分で起きた・抜けた・次元を移った／`Died`／`BedBroken`） | | 出る |
| `playerItemDrop`（before） | 物を落とす前 | `player`・`itemStack`（落とす数）・`slot`（持ち物の場所。画面の外・手の物・入れ物の中なら undefined） | 落とさない（持ち物に戻して送り直す） | 出る（Q・Ctrl+Q・画面の中の Q・画面の外へクリック・クリエイティブの捨て） |

- 統合版: 取引・エンチャント・金床・砥石・作業台・かまど・Q は ItemStackRequest（PlayerAuthInput の中も）。昔の InventoryTransaction の Drop も見る。
- 費用: 購読が無ければ持ち物の要求では何も作らない（E のどれかを購読しているときだけ、要求ごとにプレイヤーと開いているブロックを JSON にする）。醸造・寝るは出来事のたびに 1 回。
- 出ない物: 鍛冶台・機織り機・地図製作台・作業台の特別なレシピ（盾に旗の模様など `crafting_multi`）・出来上がりが 2 つ以上のレシピ（`playerCraft` は出ない）。
  クラフター（ブロック）は人がいないので出さない。Java のかまどの出来上がりを Q で落とすのは `playerItemDrop` だけ（`furnaceTake` は出ない）。
- 正式の `playerCraftRecipe`（after）は今までどおりレシピの出来上がり（`playerCraft` で書き換える前）を出す。
- 正式: 落とした後は `world.afterEvents.entityItemDrop`、拾う前は `world.beforeEvents.entityItemPickup`（どちらも karo で出ている）。
<!-- ==== E ここまで ==== -->

<!-- ==== F: 地図（jfx） ここから ==== -->
### 壊したブロックのドロップ（`src/script/kevents_drops.rs`）
| 名前 | いつ | 欄 | before で cancel |
|---|---|---|---|
| `blockDrops`（before・after） | サバイバルのプレイヤーがブロックを壊し、そのブロック自身のドロップ（道具・幸運・シルクタッチを当てた後）が決まった時。物を出す前 | `player`・`block`（壊した位置）・`dimension`・`brokenBlockPermutation`・`itemStack`（壊した道具。素手は undefined）・`drops`（ItemStack の配列。**before で書き換え可**、空で物なし、64 個まで）・`experience`（**書き換え可**） | 物も経験値も出さない（ブロックは壊れる） |

- チェストなどの中身・上に乗っていた物（支えを失った物）は `drops` に入らない。爆発・ピストン・コマンド（`setblock … destroy`・`loot`）では出ない。
- `entitySpawn` と違い、壊した物のドロップだけを確実に見分けられる（近くで捨てた物と混ざらない）。
- 例（2 倍）: `karo.beforeEvents.blockDrops.subscribe((ev) => { ev.drops = ev.drops.flatMap((d) => [d, d.clone()]); });`

### 地図を写す・マップアートの守り方（担当 F。`src/script/kevents_maps.rs`・`src/game/maps.rs` の F の節）

| 名前 | いつ | 欄 | 取消 | Java |
|---|---|---|---|---|
| `mapCopy` | 作業台（描いた地図 + 白紙の地図）・製図台（描いた地図 + 白紙の地図）で地図を写す | `player`・`mapId`（地図の番号）・`blockType`（`crafting_table`・`cartography_table`）・`count`（できる枚数）・`blockedBy`（before だけ。写せない理由 `server`・`mark`。写せるなら undefined） | before: 写さない（`blockedBy` があるときは、もう止まっているので意味が無い）。after は写せたときだけ | 出る（作業台・製図台の出来上がりを取った時。見本では出ない） |

**karo.maps**（地図は番号か、描いた地図の ItemStack）

| 関数 | 中身 |
|---|---|
| `setCopyLocked(map, locked, { owner? })` | 写せない印を付ける・外す（`karo-map-copy-lock=true` なら付けるときに地図を固定）。`owner`（Player か Player.id）を付けると持ち主だけ写せる。地図が無ければ false。印は地図のファイル（`maps/map_<番号>.dat` の `karoNoCopy`・`karoNoCopyOwner`）に残る |
| `isCopyLocked(map)` | 印があるか |
| `getCopyOwner(map)` | 持ち主の Player.id（無ければ undefined） |
| `getMapId(itemStack)` | 描いた地図の番号（地図でなければ undefined） |

**server.properties**（karo だけ）

| 鍵 | 既定 | 中身 |
|---|---|---|
| `karo-map-copy` | `true` | `false` でどの地図も写せない（作業台・製図台の両方。統合版・Java とも） |
| `karo-map-copy-lock` | `false` | `true` で、印を付けるときにその地図を固定する（固定しないと、元の場所を描き直して同じ絵の地図をもう一度作れる。便利な設定として既定はオフ） |

**マップアートの守り方**（止めた道・止めない道。12/8 運営の決め: 止めるのはサバイバルの道だけ）

| 道 | 印のある地図 / `karo-map-copy=false` | 見た目 |
|---|---|---|
| 作業台で写す（描いた地図 + 白紙の地図 1〜8 枚） | 止める（持ち主は写せる） | 統合版: クライアントの見込みの出来上がりは要求を断って戻す。Java: 出来上がりの見本を出さない |
| 製図台で写す（描いた地図 + 白紙の地図） | 止める（持ち主は写せる） | 同上 |
| 元の場所を描き直して同じ絵を作る | `karo-map-copy-lock=true` のときだけ、印を付けたときに固定する（既定はオフ） | |
| 製図台の拡大・固定・位置の表示、名前付け | 止めない | |
| クリエイティブの複製（ピックブロック・Java の中クリック・SetCreativeModeSlot の map_id 指定） | 止めない | |
| コマンド（`/give`・`/replaceitem`・`/clone`・ストラクチャー） | 止めない | |
| 鯖移動で運ぶ（`karo:carry`） | 止めない（同じ地図の札を運ぶ。写しは増えない） | |
<!-- ==== F ここまで ==== -->

## 正式な API にある物（karo の独自は作らない）

ディスク上の `@minecraft/server` の index.d.ts（2.8.0-beta.1.26.20 と 2.12.0-beta.1.26.66）にある物。karo で出ているかを確かめた（試験は gt-join の kevents）。
1.26.66 で増えた `entityStartSneaking`・`entityStopSneaking`・`playerStartBreakingBlock`・`playerCancelBreakingBlock`・`beforeEvents.entityTamed` は ScriptAPI の担当（sapi2）が正式の形で作る。
karo の `playerSneak`・`playerBlockDig` はそれと重なるが、Java の人でも出る・`Stop`（壊し終えた）と `Continue` も出る、の違いがあるので残す。BDS と同じ書き方にしたいアドオンは正式の方を使う。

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
| 傷の前（量・取消） | `world.beforeEvents.entityHurt`（`damage` は防具で減らす前） | 出ている。防具の後の量・殴った物・クリティカルは karo の `entityDamage` |
| 飛び道具が当たった | `projectileHitEntity`・`projectileHitBlock`（after） | 矢などは出ていた。12/8 直した: 雪玉・卵・パール・ポーション・経験値瓶・ウィンドチャージでも出す。当たる前は karo の `projectileHit` |
| 次元を移った | `playerDimensionChange`（after） | 出ている。移る前は karo の `playerPortal` |
| モブが出た | `entitySpawn`（after・cause は Spawned か Loaded） | 出ている。出る前は karo の `entitySpawn`（before） |
