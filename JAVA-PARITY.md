# Java 版と統合版の違い（洗い出し・12/7）

運営の指示「Java 版でも統合版と完全に同じことができる」に対して、今の master（b5e0dd4 ＋ 作業ツリー）で **統合版ではできるのに Java 版では違う・できない** ものを、コードを読んで並べた表。

- 調べ方: 統合版の入口（`src/game/session.rs` の `handle_packet`・`use_item`・`click_air_or_defer`）、出来事（`Event`）、プレイヤーへ送る統合版のパケット（`src/proto/packets*.rs` と `packet(NN, …)` を呼ぶ所すべて）を挙げ、Java 側（`src/java/`）で同じものを扱っているか見た。
- Java の仕組み: Java の人に積まれた統合版のパケットは **ほぼ捨てる**（`src/java/mod.rs` tick → `play::bedrock_message`）。読み替えるのは Text(9)・CommandOutput(79)・SetTitle(88)・BossEvent(74)・スコアボード(106/107/108)・MobEffect(28・自分だけ)・ContainerSetData(51)・BlockActorData(56・看板だけ)・OpenSign(303)・フォーム(100/310) だけ。ほかの見た目は `play::sync` がゲームの状態から作る（チャンク・ブロックの変化・体力/空腹/経験値・持ち物・窓・人/モブ/落ちている物の位置と手の物・乗っている人・時刻）。
- **実機・bot では試していない**（ビルド・起動はしていない）。「推測」と書いたものは、Java のクライアントの仕組みからの見立てで、コードだけでは決められないもの。
- 重さ: **遊べない**＝その遊びが Java ではできない・結果が変わる（死ぬ・当たらない・ずるができる）／**見た目**＝結果は同じだが見え方・聞こえ方が違う／**細かい**＝気づきにくい・代わりの手がある。
  ※印は「Java の人だけ不正の検査を通らない（ずるができる）」。
- 「担当中」＝今動いている担当（窓・取引・乗り物・弓 / 肌）の範囲と重なるもの。

触るファイルの略: `play`=src/java/play.rs、`disp`=src/java/display.rs、`chunk`=src/java/chunk.rs、`be`=src/java/blockent.rs、`comp`=src/java/comp.rs、`data`=src/java/data.rs と tools/java-data.py、`ride`=src/java/ride.rs、`station`=src/java/station.rs、`form`=src/java/form.rs、`net`=src/java/net.rs。

---

## 1. 動き・物理

| # | 項目 | 統合版での動き | Java での今の動き | 重さ | 直すときに触るファイル |
|---|---|---|---|---|---|
| M1 | エリトラで滑空 | PlayerAuthInput の START_GLIDING → `body.gliding`。滑空中は落下距離を 1 に保つ（session.rs update_fall）・着地で終わり・壁にぶつかると痛い | **済（input.rs fall_flying・java-bot input のエリトラ）**（前: `SERVERBOUND_PLAYER_COMMAND` の START_FALL_FLYING（6）を読んでいない（play.rs handle は 0/1/2 だけ）→ `gliding` が立たない → 落ちている間ずっと落下距離が溜まり、**着地で大ダメージ・死ぬ**。エリトラの耐久も減らない） | 遊べない | play（PLAYER_COMMAND）・survival.rs の on_input に渡す印 |
| M2 | エリトラ中の花火で加速 | click_air → `body.gliding` なら Event::Firework(None) | **済（input.rs rockets: 付いた花火で Java が自分で加速）**（前: gliding が立たないので **花火で加速できない**） | 遊べない | M1 と同じ |
| M3 | ノックバック・押し出される動き | SetActorMotion(40) をその人へ: 殴られた（combat.rs:98）・爆発（mobs/mod.rs:2584）・矢（arrows.rs:448）・釣り竿で引かれる（fishing.rs:162）・激流（survival.rs:1039）・アイアンゴーレム（golem.rs:82）・ウィンドチャージ/効果（effect_fx.rs:153）・ドラゴン（dragon.rs:778）・新モブ（newmob.rs:584）・ラバ等（mobs/mod.rs:2258） | **済（fx.rs: SetActorMotion → SET_ENTITY_MOTION。java-bot fx.js で爆発・殴られて飛ぶを確認 12/8）**（前: 捨てる（Java の SET_ENTITY_MOTION / EXPLODE を送っていない）。**Java の人は殴られても爆発しても飛ばない**（PvP で有利・爆発で落ちない）） | 遊べない | play（bedrock_message で 40 を読み替え、または sync で速度を送る）・新しく fx.rs |
| M4 | 泳ぐ | START/STOP_SWIMMING → `body.swimming`（疲れの量・ほかの人に泳ぐ姿） | **済（input.rs: 水の中で走ると START/STOP_SWIMMING）**（前: 印が来ない。`swimming` が立たない → 疲れ方が違う・統合版の人には立ったまま見える） | 細かい | play（Java の泳ぎは姿勢 SWIMMING＝走る＋水中で判断）・survival.rs |
| M5 | 飛ぶ（クリエイティブ） | START/STOP_FLYING → `body.flying`（疲れ・スクリプト isFlying） | **済（PLAYER_ABILITIES → body.flying。0f91b74）**（前: `SERVERBOUND_PLAYER_ABILITIES` を読んでいない → `flying` が立たない） | 細かい | play |
| M6 | 激流（トライデント） | START_SPIN_ATTACK → riptide()（落下を消す・ぶつかると攻撃）。サーバーの SetActorMotion | **済（USE_ITEM で構え、PLAYER_ACTION 6 で survival::release → riptide。耐久・回転攻撃・落下を消すのは統合版と同じ。動きは Java のクライアントがする）**（前: 印が来ない（Java のクライアントは自分で飛ぶ）→ サーバーは知らない。落下ダメージ・回転攻撃が統合版と違う） | 細かい | play・survival.rs riptide |
| M7 | 動きの不正の検査※ | anticheat::movement::on_input / after_input（飛ぶ・速さ・瞬間移動・すり抜け）。だめなら位置を戻す | **済（play.rs MOVE_PLAYER で anticheat::movement の on_input / after_input）**（前: Java の MOVE_PLAYER はそのまま位置にする（play.rs handle）。**検査が何も無い**） | 遊べない※ | play（anticheat::movement を通す）・anticheat/movement.rs（Java の物理の値） |
| M8 | 地面にいるか・跳んだ（スクリプト） | input_flags の VERTICAL_COLLISION/JUMPING → script の isOnGround・isJumping、playerButtonInput の Jump | **済（input.rs on_move が input_flags を作る・java-bot input）**（前: Java は input_flags を立てない（`jp.on_ground` だけ持つ）→ **Java の人はいつも isOnGround=false・跳ぶを取れない**） | 遊べない（アドオン次第） | play（input_flags を作る）・script/host/entity.rs |
| M9 | しゃがむ（スクリプト playerButtonInput Sneak） | on_input が前と比べて出す | **済（ride.rs input が playerButtonInput の Sneak を出す・java-bot input）**（前: ride::input が先に `sneaking` を変えるので、on_input で変化が見えず **出ない**） | 細かい | ride.rs input・survival.rs on_input |
| M10 | 乗り物（馬の跳ぶ・属性・ボートの漕ぐ） | 跳ぶキーをためる・ボートのパドル | 12/9: 馬の仲間の速さ（movement_speed 26）と跳ぶ力（jump_strength 19）を見せるときに送る（Java は乗った人のクライアントが馬を動かす）。未: PADDLE_BOAT（ほかの人から見た櫂の動き）・実機で跳ぶ高さ | 細かい | ride・ents |
| M11 | inputpermission（動き・カメラを止める） | クライアントが止まる | **済（input.rs: 属性 0・位置を戻す・java-bot input）**（前: 捨てる。Java は止まらない） | 遊べない（演出・イベントで止めたい所） | play（止めたいときは位置を戻す・能力で飛べなくする） |
| M12 | 寝る | ベッドを触る → `body.sleeping`、まわりの人に寝姿 | **済（自分の姿勢 SLEEPING・sleeping_pos は ents.rs / meta.rs。夜を飛ばすのは java-bot parity で確認）**（前: 寝たことにはなる（共通の処理）が、Java の画面は寝ない（姿勢 SLEEPING・sleeping_pos を送っていない）。夜を飛ばすのは未確認） | 見た目 | play（自分の entity data）|
| M13 | すぐ生き返る（doimmediaterespawn） | GameRulesChanged(72) でクライアントが待たない | **済（GAME_EVENT 11 を変わったら送る。0f91b74）**（前: 捨てる（GAME_EVENT 11 を送らない）。Java は死ぬ画面が出る） | 細かい | play |

## 2. ブロック

| # | 項目 | 統合版での動き | Java での今の動き | 重さ | 直すときに触るファイル |
|---|---|---|---|---|---|
| B1 | アドオンの独自ブロック | ブロックの定義をクライアントへ送る（addon_blocks.rs） | **済（master: rpack.rs apply_blocks が Java の RP の独自ブロック 5340 状態を空いている Java の状態へ当てる。java-bot addonlook.js（earth-bp＋RP）: mc:iron_board → calibrated_sculk_sensor の状態・mc:neon_light_cyan → note_block の状態（石でない）。絵は RP 側）**（前: **石**（data.rs state_of：表に無い状態は石）。Earth の独自鉱石 28 種・ダンジョンのブロック・独自の作物も石に見える） | 遊べない | data・tools/java-data.py・Java のリソースパック（下の A1） |
| B2 | チェスト・ベッド・旗・頭・シュルカー・ベル・飾り壺・エンダーチェスト・銅チェストの見た目 | 統合版はブロックとして描く | **済（be_look.rs: Java の状態がチェスト・銅のチェスト・トラップチェスト・エンダーチェスト・シュルカー・旗・頭・ベル・飾り壺なら、チャンクに BE を入れる（種類は 26.3 の BlockEntityTypes の順。Java のブロックで決める）。26.3 のベッドは BE ではない。java-bot belook）**（前: チャンクにブロックエンティティを入れるのは看板だけ（chunk.rs:396 → blockent.rs `java()` は Sign/HangingSign だけ）。**推測**: Java はこれらをブロックエンティティで描くので、チャンクを読んだときにあるものは **見えない**（その場で置いた物は BLOCK_UPDATE でクライアントが作るので見える）） | 遊べない（推測・要実機） | be・chunk |
| B3 | ベッド・旗の色、旗の模様、植木鉢の中身 | 統合版はブロックエンティティ（color・Patterns・PlantBlock） | **済（be_look.rs fix: ベッドの色・旗の地の色・チェストのつながり・床の頭の向き・植木鉢の中身を BE から状態に。旗の模様は BE で送る。チャンク・BLOCK_UPDATE・BE が届いたときの送り直し。java-bot belook。植木鉢は統合版の植える・取り出す・壊すと落ちる（game/blocks/flowerpot.rs）を作って java-bot belook・gt-join flowerpot で確認）**（前: ベッドは白・旗は白で模様なし・植木鉢は空（Java は別のブロック potted_xxx）） | 見た目 | be・chunk・data |
| B4 | 額縁・輝く額縁 | 統合版はブロック（frame）。中の物・回す・叩いて落とす（FramePunch） | **済（master: frames.rs が item_frame / glow_item_frame エンティティで見せる・触る・叩く。java-bot frame）**（前: **空気**（data.rs:125）。見えない・触れない・物を入れられない） | 遊べない | 新しく frame エンティティ（Java は item_frame エンティティ）・play（触る/叩くを BlockEv へ） |
| B5 | 壊す時間 | サーバーが時間を数え、時間が来たらサーバーが壊す（session.rs の breaking）。届く距離・壊す時間の検査（anticheat::blocks） | **済（input.rs: サーバーが時間で壊す・anticheat::blocks::may_break。独自の道具・ブロックもサーバーの時間で壊れる）**（前: Java の「壊し終えた（3）」を待つだけ。サーバーの時間の **7 割** を過ぎていれば通す・早すぎるとチャンクごと送り直し（play.rs player_action）。独自の道具・独自ブロックは Java のクライアントが石/素手の速さで数えるので **遅い・壊れない**。届く距離の検査も無い※） | 遊べない※ | play（サーバーが時間で壊す・BLOCK_DESTRUCTION）・anticheat/blocks.rs |
| B6 | 置く・触るの検査※ | anticheat::blocks::may_use_on（届く距離・空気への設置・壁越し）・手の物の照合 | **済（USE_ITEM_ON を統合版の UseItem にして s.use_item → anticheat::blocks::may_use_on）**（前: USE_ITEM_ON をそのまま BlockEv::UseOn へ（play.rs）。**検査なし**） | 遊べない※ | play |
| B7 | バケツで水・溶岩をすくう／ボートを水に置く／瓶に水／スイレン・カエルの卵 | 統合版は水の位置へ UseItem(ClickBlock) が来る → blocks の UseOn | **済（fluid_use.rs: USE_ITEM で目線の水・溶岩を探して UseOn。瓶で水を汲むのは統合版にも無かったので ticking/use_item.rs に足した。スイレンは水の上へ（place.rs）。java-bot parity）**（前: **推測**: Java は水を狙うと USE_ITEM（位置なし）で来る → click_air → 何もしない。**すくえない・置けない**） | 遊べない（推測・要実機） | play（USE_ITEM で目線の水を探して UseOn にする） |
| B8 | 花火をブロックから打ち上げる | session.rs use_item の特別扱い（Event::Firework(Some)） | **済（B6 と同じく s.use_item を通る）**（前: USE_ITEM_ON は BlockEv::UseOn へ直行 → **打ち上がらない**） | 細かい | play |
| B9 | 白紙の地図をブロックに向けて使う | use_item の maps::use_empty | **済（B6 と同じく s.use_item を通る）**（前: 同じく通らない（空へ使うは click_air で通る）） | 細かい | play |
| B10 | ブロックを選ぶ（中クリック） | BlockPickRequest(34) → Event::PickBlock | **済（pick.rs: PICK_ITEM_FROM_BLOCK / ENTITY）**（前: `SERVERBOUND_PICK_ITEM_FROM_BLOCK` を読まない（26.x はクリエイティブもサーバーが決める）→ **クリエイティブでも選べない**） | 細かい | play |
| B11 | 叩いた（スクリプト entityHitBlock）・額縁を叩く | PlayerAuthInput action 0 → script hit_block・FramePunch | **済（input.rs dig_start で script hit_block・書見台は FramePunch）**（前: Java の PLAYER_ACTION 0 は壊し始めだけ。スクリプトに出さない） | 遊べない（アドオン次第） | play player_action |
| B12 | ほかの人が壊しているひび | LevelEvent 3600/3601（players.rs:391） | **済（fx.rs: LevelEvent 3600/3601 → BLOCK_DESTRUCTION。java-bot fx2.js で A が掘るひびが B に届くのを確認 12/8）**（前: 捨てる（BLOCK_DESTRUCTION を送らない）） | 見た目 | fx（新） |
| B13 | チェストのふた・音符ブロック・ベル・ピストンの動き | BlockEvent(26)・LevelEvent | **済（fx.rs: チェストのふた BLOCK_EVENT・音符ブロックは音と粒・鐘は BlockActorData Bell → BLOCK_EVENT 1 で揺れる。fx2.js 12/8。ピストンの動く絵は無し）**（前: 捨てる（BLOCK_EVENT を送らない）。ふたが開かない・音符が鳴らない） | 見た目 | fx（新） |
| B14 | クラフターの場所を止める | PlayerToggleCrafterSlotRequest(306) | **済（12/9）**: crafter_3x3（MenuType 7）で開く・CONTAINER_SLOT_STATE_CHANGED を統合版と同じ処理へ・止めた場所は ContainerSetData 0〜8・止めた場所には置けない。mineflayer で確かめた（tools/java-bot/crafter.js）。結果の見本（45 番。並びから crafter.rs の find で引く・取れない）も送る（mineflayer で確かめた: test.js crafter）。信号の矢印（ContainerSetData 9 = triggered_bit）も送るが未確認 | 同じ | play |
| B15 | コマンドブロックの設定 | ContainerOpen 16 → CommandBlockUpdate | **済（cmdblock.rs: BE を command_block 23 で送る・SET_COMMAND_BLOCK → CommandBlockUpdate。java-bot parity）**（前: 窓が開かない（s.inv.opened が無い種類は開かない）・`SET_COMMAND_BLOCK` を読まない） | 細かい（運営だけ） | play |
| B16 | 看板 | BlockActorData・OpenSign | できる（看板・吊り看板） | 同じ | — |

## 3. 持ち物・窓

| # | 項目 | 統合版での動き | Java での今の動き | 重さ | 直すときに触るファイル |
|---|---|---|---|---|---|
| I1 | アドオンの独自アイテム | ItemRegistry に足す・RP の絵と名前 | **済（master: 独自アイテムは近いバニラ＋item_model（karo:item/…）と item_name の translate（RP の assets/karo/lang に各言語の名前）。addonlook.js: mc:osechi・mc:cooked_rice_vinegared）**（前: **石**（play.rs jitem）。名前も「石」・最大数・耐久も石。独自の道具・装備・料理が全部石に見える） | 遊べない | data・comp（item_model / custom_model_data）・Java のリソースパック（A1） |
| I2 | 物の説明（Lore） | NBT display.Lore | **済（master: comp.rs が display.Lore を lore 部品に。java-bot lore）**（前: 送らない（comp.rs は damage・custom_name・enchantments・stored_enchantments だけ）。Earth の装備の数値・料理の品質が見えない） | 見た目 | comp |
| I3 | ポーション・矢の種類、染めた革の色、花火、旗の模様、シュルカーの中身、地図の番号、書いた本の中身 | 統合版は meta と NBT | **済（comp_more.rs: ポーション/スプラッシュ/残留 → potion_contents・効能付きの矢 → tipped_arrow・染めた革 → dyed_color・花火/花火の星・旗の模様・シュルカーの中身 → container。地図番号・本は master の comp.rs。java-bot items（ポーション・矢・革）。花火・旗・シュルカーの部品は実物で未確認）**（前: 部品を送らない → ポーションは水入り瓶に・地図は空・本は読めない） | 見た目（本・地図は遊べない） | comp |
| I4 | 地図の中身 | MapInfoRequest(maps.rs) → ClientboundMapItemData | **済（master: maps.rs の map_id と MAP_ITEM_DATA。java-bot frame の地図）**（前: 地図の絵を送らない（MAP_ITEM_DATA なし）） | 遊べない | comp（map_id）・新しく play か maps 向けの送り |
| I5 | 動物・乗り物の持ち物（チェスト付きボート・ロバ・ラバ・ラマ・馬の鞍/鎧・チェスト付きトロッコ・ホッパー付きトロッコ） | ride.rs ContainerOpen（`entity_inv`） | **済（12/9）**: 箱つきの乗り物はふつうの箱の窓・馬の仲間は MOUNT_SCREEN_OPEN（0 鞍・1 鎧・2〜 箱）。出し入れ・閉じるで EntityInv を出す。mineflayer でトロッコ・馬・ロバを確かめた（tools/java-bot/entinv.js）。チェストを付けたロバの箱の欄（列 5・欄 53）と、乗っている間の持ち物キー（PLAYER_COMMAND 5 → Event::MountInv）も確かめた（test.js mountinv）。ラマは 0 番（鞍）なし・1 番にじゅうたんを見せるだけ（画面からの付け外しは未対応。手に持って触れば付く）。mineflayer でその場かぎりに確かめた（列 5・1 番にじゅうたん・鞍は 0 番に入らず箱へ）。本物の Java クライアントの画面は未確認 | 同じ | play・ride |
| I6 | クラフトの出来事（スクリプト itemCrafted 等）・持ち物の変化 | run_requests → script::events::crafted / cursor | **済（play.rs craft_take で script の playerCraftRecipe。窓のクリックで手の物が変わったら script の掴んだ/置いた（統合版の run_requests の cursor と同じ）。生存で SET_CREATIVE_MODE_SLOT が来たら anticheat の report_creative。結果はサーバーが自分の持ち物から決めるので、材料の偽装は起きない。java-bot parity）**（前: Java の作業台・2×2 は craft_take で直接動かす（play.rs）→ **スクリプトに出ない**。ItemStackRequest の検査も通らない） | 遊べない（アドオン次第） | play craft_take（station と同じく要求を作って run_requests へ） |
| I7 | 持ち物の手の場所を変えた（スクリプト playerHotbarSelectedSlotChange） | MobEquipment(31) → script slot_changed | **済（SET_CARRIED_ITEM で script slot_changed・java-bot input）**（前: SET_CARRIED_ITEM は Event::Equipment だけ） | 遊べない（アドオン次第） | play |
| I8 | バンドル | bundle.rs | **済（comp_more.rs で bundle_contents を見せる・bundle_click.rs で右クリックの出し入れ（重さは bundle.rs）・BUNDLE_ITEM_SELECTED。java-bot items）**（前: 中身の部品・BUNDLE_ITEM_SELECTED を扱わない → 普通の物として動く） | 細かい | play click・comp |
| I9 | レシピ本・レシピの解放 | CraftingData(52)・UnlockedRecipes(199) | **済（recipe_book.rs: 入ったときに作業台のレシピ全部を RECIPE_BOOK_ADD（番号 = craft.rs の並び）・PLACE_RECIPE で持ち物から並びへ移す・足りなければ PLACE_GHOST_RECIPE。java-bot recipebook）**（前: 石切台の 276 件だけ。レシピ本は空・PLACE_RECIPE を読まない） | 細かい | station・play |
| I10 | 物の使う待ち（パール・角笛など） | PlayerStartItemCooldown(176) | **済（fx.rs: PlayerStartItemCooldown → COOLDOWN。fx2.js でヤギの角笛 140 tick を確認 12/8。パールはクライアントが自分で待つ）**（前: 捨てる（COOLDOWN を送らない）。待ちは効くが表示が無い） | 細かい | fx（新） |
| I11 | クリエイティブで取り出す物 | 統合版のクリエイティブの一覧（アドオン入り） | **済（read_slot が部品を読む: comp.rs の recall / rpack。一覧に独自アイテムを出すのは I1・A1 の担当）**（前: Java の一覧（アドオンなし）。取り出した物の部品は読まない（play.rs read_slot）） | 細かい | play read_slot・comp |
| I12 | 窓（金床・砥石・エンチャント台・鍛冶台・機織り機・石切台・地図製作台・ビーコン・取引・かまど・醸造台・ホッパー・発射装置） | — | **済（master: station.rs・play.rs。金床・砥石・エンチャント台・石切台・鍛冶台・機織り機・地図製作台は java-bot stations、取引は trade、かまど・作業台は win、醸造台（水のビン→奇妙なポーション）・ビーコン（鉄で移動速度）・ホッパー（下のチェストへ送る）・発射装置（矢を撃つ）は stations2.js）**（前: 作ってある（station.rs・play.rs）。醸造台・地図製作台・ビーコンは未確認（PLAN.md）） | 同じ（担当中） | station |

## 4. 戦い

| # | 項目 | 統合版での動き | Java での今の動き | 重さ | 直すときに触るファイル |
|---|---|---|---|---|---|
| C1 | 盾で守る | しゃがむ＋盾を持つ → `body.blocking`（survival.rs on_input） | **済（master: input.rs が USE_ITEM で盾を構える・しゃがむでも body.blocking）**（前: Java は右クリック（USE_ITEM）で構える → click_air に盾の扱いが無い → **守れない**（しゃがむと守れるが Java の画面は構えない）） | 遊べない | play（USE_ITEM で盾なら blocking）・survival.rs |
| C2 | 殴られて飛ぶ | M3 | **済（M3 と同じ。fx.js で殴られて飛ぶを確認 12/8）**（前: M3 と同じ） | 遊べない | M3 |
| C3 | キルオーラ・届く距離の検査※ | check_attack（players.rs:357）に、note_swing・note_look（腕を振る・見回す）を足して点を付ける | **済（master: play.rs が向きで note_look・PUNCH で note_swing）**（前: check_attack は通るが、Java は note_swing/note_look を呼ばない → 「振らない」「瞬時に中心へ」が数えられず **甘い**） | 遊べない※ | play（PUNCH で note_swing、向きで note_look） |
| C4 | 腕を振った（スクリプト playerSwingStart） | Animate(44) → script swing | **済（master: PUNCH でスクリプトの playerSwingStart）**（前: PUNCH は統合版の人へ腕振りを見せるだけ） | 細かい | play |
| C5 | 攻撃の待ち（Java の攻撃クールダウン） | 統合版の決まり（待ちなし） | **済（ents.rs: 自分の attack_speed を 1024 にして Java の攻撃の待ちの目盛りがいつも満ちる。RESPAWN のあと送り直す。java-bot vmisc で確認）**（前: Java の画面にはクールダウンの目盛りが出るが、サーバーは統合版の決まりで通す（結果は同じ）） | 細かい | play（ATTRIBUTES で attack_speed を大きく） |
| C6 | 当たった所（エンダードラゴンの部位・防具立ての場所） | OnEntity の ClickedPosition | **済（dragon_parts.rs: Java の部位の番号（ドラゴン + 1〜8）をドラゴンへ直して ATTACK/INTERACT。実機・bot ではドラゴンを殴って確かめていない）**（前: Attack(target, None)・Interact(target, None)。**推測**: Java のドラゴンは部位ごとの番号（本体＋1〜8）で殴るので、サーバーが知らない番号になり **ドラゴンを殴れない**） | 遊べない（推測・要実機） | play（部位の番号を本体へ）・sync_entities |
| C7 | 弓・クロスボウ・トライデント・投げ物 | click_air / release | **済（comp_more.rs: tag の chargedItem → charged_projectiles。java-bot items のクロスボウ）**（前: 同じ処理へ渡している（USE_ITEM→click_air・PLAYER_ACTION 6→release）。込めたクロスボウの見た目（charged_projectiles）は送らない） | 細かい（担当中） | comp・play |
| C8 | 釣り | Event::Fish・浮きのモブ | **済（master: ents.rs が浮きの data に持ち主の番号）**（前: 浮きは ADD_ENTITY の data（持ち主）が 0 → **推測**: Java のクライアントは持ち主の無い浮きを消すので見えない。引かれる動き（M3）も無い） | 見た目 | play sync_entities |
| C9 | 不死のトーテム・ダメージの種類 | ActorEvent 65・死因 | **済（トーテム: entity_status 35 が自分・ほかの人に届く。fx2.js 12/8。ダメージの種類の向きの揺れは generic のまま）**（前: トーテムの演出なし。自分の赤は DAMAGE_EVENT の generic 固定（向きの揺れなし）） | 見た目 | fx（新）・play sync_body |

## 5. 生き物・エンティティの見た目

| # | 項目 | 統合版での動き | Java での今の動き | 重さ | 直すときに触るファイル |
|---|---|---|---|---|---|
| E1 | アドオンの独自モブ（ハンターのモブ・ボス・ゲート・ペット等） | AvailableActorIdentifiers に足して AddActor | **済（master: custom-entities.tsv と java-rp の item_model（552 体）。earth-bp＋Java の RP で ents3.js: karo:graveyard_zombie→zombie＋item_display・mc:sl_mob_016→cave_spider＋item_display・knw:pet_fox→fox＋item_display・mc:gate_b→interaction＋item_display）**（前: entity_of が無い → **送らない＝見えない**（play.rs sync_entities の `continue`）。見えない敵に殴られる・ゲートが見えない） | 遊べない | play sync_entities（代わりの種類で見せる）・A1 |
| E2 | NPC（minecraft:npc）・残留ポーション（lingering_potion） | AddActor | **済（NPC は mannequin（custom-entities.tsv）。残留ポーションの雲・ドラゴンの息は area_effect_cloud（半径・色つきの粒／dragon_breath）を出す（ents.rs・meta::cloud）。java-bot ents3.js で確認）**（前: Java の表に無い → 見えない） | 遊べない（NPC を使う所） | data（代わりの種類）・play |
| E3 | モブの性質（子供・羊の色/毛刈り・村人の職業・猫/狼/馬/ラマ/オウム/ウーパールーパー/キツネ等の種類・座る・なつく・燃える・クリーパーの膨らみ・スライム/マグマキューブ/ファントムの大きさ・エンダーマンの持つブロック・ゾンビ化） | SetActorData(39)・AddActor の metadata | **済（master: meta::mob。子供・羊の色/毛刈り・村人の職業・猫/狼/馬/オウム/ウーパールーパー/キツネ・スライムの大きさ・クリーパーの火。java-bot looks.js・ents.js で確認）**（前: ENTITY_DATA は落ちている物の中身と人の肌の重ねだけ。**全部ふつうの見た目**。スライムの大きさは Java の当たり判定にも効く（大きいスライムが小さい箱でしか殴れない）・クリーパーが光らない） | 見た目（大きさは遊べない） | 新しく meta.rs・play sync_entities |
| E4 | 名札（モブの名前・ペットの名前・スクリプトの nameTag・頭上の表示） | SetActorData の名前・常に見せる | **済（master: custom_name・常に見せる・ペットの名前、複数行は text_display。looks.js・ents.js で確認）**（前: 送らない（custom_name なし）。人の頭上は Java の名前（16 文字まで）だけ） | 見た目 | meta（新）・play |
| E5 | 透明化（効果・スクリプト） | SetActorData の flags（INVISIBLE） | **済（master: shared_flags 0x20。ents.js で確認）**（前: 送らない → **Java からは透明の人・モブが見える**） | 遊べない（PvP） | meta（新） |
| E6 | 姿勢（しゃがむ・泳ぐ・滑空・寝る・食べる/弓を引く・盾を構える） | ほかの人のフラグ | **済（master: meta::player の pose・flags（しゃがむ・泳ぐ・滑空・寝る・盾）。ents.js でしゃがむを確認）**（前: 送らない → 統合版の人は Java からいつも立って見える） | 見た目 | meta（新） |
| E7 | 腕を振る・モブの攻撃の動き | Animate(44)・ActorEvent(27) | **済（master: SWING_ANIMATION。ents.js で B の腕振りが A に見えた）**（前: 捨てる（Java→統合版は見せるが、統合版→Java・Java→Java は無い）） | 見た目 | fx（新） |
| E8 | 繁殖のハート・なつく・村人の喜び/怒り・羊が草を食べる等 | ActorEvent | **済（master: ENTITY_EVENT。ents2.js で繁殖のハート event 18）**（前: 捨てる） | 見た目 | fx（新） |
| E9 | モブ・防具立ての防具 | MobArmorEquipment | **済（master: mob_equip（ゾンビ・防具立て・馬鎧）。looks.js で湧いたゾンビの防具・replaceitem・拾った兜、ents.js で防具立ての頭）**（前: モブは手の物 1 つだけ（`Eq::Hand`）。**ゾンビの防具・防具立ての防具・馬鎧が見えない**） | 見た目 | play sync_entities |
| E10 | 防具立ての姿勢・小さい・腕・台なし | SetActorData | **済（master: armor_stand の client_flags（腕）・6 か所の姿勢。ents.js で腕の印）**（前: 送らない） | 見た目 | meta（新） |
| E11 | 経験値のオーブ | xp.rs AddActor | **済（master: experience_orb と量。looks.js・ents.js で確認）**（前: Entities.orbs を Java に出していない → **見えない**（拾うのは同じ）） | 見た目 | play sync_entities |
| E12 | 物を拾う動き | TakeItemActor(17) | **済（master: TAKE_ITEM_ENTITY。ents2.js で拾う動き）**（前: 捨てる（TAKE_ITEM_ENTITY なし）） | 見た目 | fx（新） |
| E13 | 落ちるブロック（砂・砂利・金床） | AddActor の metadata にブロック | **済（統合版側も落ちるブロックのエンティティを出さず、止まる所へ一気に移す（ticking/fall.rs）。Java にも移ったブロックが見え、同じ。ents3.js で砂を確認）**（前: ADD_ENTITY の data＝0（空気） → **推測**: 見えない） | 見た目 | play sync_entities（data に状態） |
| E14 | 絵画・リード（結び目と縄） | AddPainting(22)・SetActorLink | **済（master: 絵画の向き・絵柄（painting.js）、リードの SET_ENTITY_LINK（ents2.js））**（前: 絵画は向き・絵柄なし（既定の絵）。リードの縄は SET_ENTITY_LINK を送らない） | 見た目 | play・meta（新） |
| E15 | ボートの木の種類 | variant | **済（master: mob_sub が Variant から木ごとの種類。ents3.js で Java の人が置いたトウヒのボートが spruce_boat）**（前: 全部アカシアのボート（entities.tsv の最初の当たり）） | 見た目 | data（variant から種類）・play |
| E16 | モブがモブに乗る（ジョッキー・相棒の上） | SetActorLink | **済（master: add_mob_riders → SET_PASSENGERS。ents3.js で /ride のゾンビ→鶏）**（前: 乗っている人の一覧は人だけ（ride.rs riders）） | 見た目 | ride |
| E17 | ほかの人・モブの効果の粒 | MobEffect の粒・色 | **済（master: effect_particles（人・モブ）。ents3.js でほかの人とモブの粒）**（前: 自分のアイコンだけ（display.rs effect は own_rid のみ）） | 見た目 | disp・meta（新） |
| E18 | 取引・乗る・毛を刈る・ミルク・なつける・繁殖 | Interact | **済（master: Interact へ。ents3.js でミルク・毛刈り、trade で取引）**（前: 同じ処理へ（Interact(target, None)）。取引は作ってある） | 同じ（担当中） | — |

## 6. 見た目（画面・音・天気）

| # | 項目 | 統合版での動き | Java での今の動き | 重さ | 直すときに触るファイル |
|---|---|---|---|---|---|
| V1 | 音（全部）: モブの鳴き声・ブロックを置く/壊す（ほかの人）・扉・爆発・レベルアップ・角笛・音符ブロック・ジュークボックス・スクリプトの playSound・/playsound・/stopsound・/music | LevelSoundEvent(123)・PlaySound(86)・StopSound(87)・LevelEvent(25) | **済（fx.rs: LevelSoundEvent・PlaySound・StopSound → SOUND。独自の音は名前のまま。fx.js で確認 12/8）**（前: **全部捨てる**（SOUND / SOUND_ENTITY / STOP_SOUND を送らない）） | 見た目 | fx（新・統合版の音の名前 → Java の音の表） |
| V2 | パーティクル（全部）: スクリプトの spawnParticle・/particle・スキルの演出・ポーションのしぶき・爆発・ブロックの破片（ほかの人）・クリティカル・エンチャントの粒 | SpawnParticleEffect(118)・LevelEvent・Animate 4/5 | **済（fx.rs・custom.rs: バニラの粒は LEVEL_PARTICLES、アドオンの粒は item_display。fx.js で確認 12/8）**（前: **全部捨てる**（LEVEL_PARTICLES / LEVEL_EVENT / EXPLODE を送らない）） | 見た目 | fx（新・粒の名前の表） |
| V3 | 天気（雨・雪・雷雨） | LevelEvent 3001/3003（world_state.rs:95）・/weather | **済（fx.rs: ゲームの天気から GAME_EVENT 1/2/7/8。fx.js で雨・晴れを確認 12/8）**（前: 捨てる（GAME_EVENT 1/2/7/8 を送らない） → **Java ではいつも晴れ**） | 見た目 | fx（新）または play sync（ゲームの天気の状態から） |
| V4 | 爆発の見た目 | LevelEvent・音・SetActorMotion | **済（fx.rs: 粒・音・飛ばされる。fx.js で爆発で飛んだを確認 12/8）**（前: ブロックは消えるが、粒・音・飛ばされるが無い（M3）） | 見た目 | fx（新） |
| V5 | 霧・画面揺れ・カメラ（/camera・/camerashake・/fog・カメラの演出） | CameraInstruction・CameraShake(159)・PlayerFog(160) | **済（代わり無し: Java に霧・画面揺れ・カメラの仕組みが無い）**（前: 捨てる（Java に同じものは無い）） | 見た目 | （代わりが無い。せめて画面揺れは無視・カメラは場面ごとに tp） |
| V6 | HUD を隠す（/hud・スクリプト setHudVisibility） | SetHud(308) | **済（代わり無し: Java はサーバーから HUD を隠せない）**（前: 捨てる） | 細かい | （代わりが無い） |
| V7 | Earth の RP の画面（JSON UI で作った HUD・タイトル/アクションバーの文字を読んで出す独自表示） | RP が文字を解釈して描く | **済（代わり無し: Earth の RP の ui はフォームと箱の画面だけで、タイトル/アクションバーを読む HUD は無い。フォームは Java の箱の画面（f1748fb））**（前: **推測**: Java は文字をそのまま出す（印の文字列・数値がそのままタイトル/アクションバーに見える）） | 見た目（要実機） | disp（Earth の印を見て Java 向けに書き直す） |
| V8 | 最大体力・吸収のハート | UpdateAttributes(29)・health_attr | **済（master: sync_self が max_health（attribute 23）と player_absorption。vmisc.js で 28・吸収 8）**（前: 属性を送らない → Java の画面は最大 20 のまま・吸収の黄色いハートなし） | 見た目 | play sync_body（UPDATE_ATTRIBUTES・absorption） |
| V9 | 死ぬ画面の死因 | 統合版は自分で出す | **済（master: PLAYER_COMBAT_KILL に自分の死因。showdeathmessages=false のときは統合版・Java（バニラも空）とも出さない。vmisc.js で確認）**（前: PLAYER_COMBAT_KILL の文が空（死因は chat には出る）） | 細かい | play sync_body |
| V10 | ポップアップ・ヒント（Text type 3/5）、ジュークボックスの表示 | 画面の上・ホットバーの上に出る | **済（master: Text の popup(3)・jukebox_popup(4)・tip(5) はアクションバー。コマンドで出す道が無いので bot ではアクションバーだけ確認）**（前: チャットに出る（type 4 だけアクションバー）） | 細かい | play bedrock_message |
| V11 | rawtext の score・selector・with | 統合版が埋める | **済（score・selector は本体の commands.rs rawtext が文字に。キーでない translate（"%%s は %%s"）に with を差し込むのを textfmt.rs で足した。vmisc.js で確認）**（前: text と translate の文字だけ（play.rs / display.rs rawtext）） | 細かい | play・disp |
| V12 | 統合版だけの翻訳キー | 統合版の言語ファイル | **済（master: lang.rs が統合版だけのキーを bedrock_lang.tsv.gz で文字に）**（前: codec::translate に無いキーは **キーがそのまま** 見える（/give の結果など）） | 細かい | codec（統合版のキー → Java のキー/文の表） |
| V13 | スコアボードの並び順 | SetDisplayObjective の sort | **済（display.rs: 小さい順（sort 0）の目的は値を負にして並べ、見せる数は number_format fixed で本当の値。vmisc.js で確認）**（前: 送らない（Java はいつも大きい順）） | 細かい | disp |
| V14 | 人の一覧の ping・ゲームモード | PlayerList | **済（master: refresh_list が 5 秒ごとにピング・ゲームモード。vmisc.js で確認）**（前: 入ったときに 1 回だけ（更新しない）） | 細かい | play send_player_info |
| V15 | 難しさ・出現地点の変更 | SetDifficulty(60)・SetSpawnPosition(43) | **済（master: misc_sent が変わったら CHANGE_DIFFICULTY・SET_DEFAULT_SPAWN_POSITION。vmisc.js で確認）**（前: 入ったときに 1 回だけ（/difficulty・/setworldspawn・ベッドで変えても送り直さない）） | 細かい | play |
| V16 | タイトル・サブタイトル・アクションバー・ボスバー・スコアボード・時刻・経験値・自分の効果・体力/空腹 | — | 作ってある | 同じ | — |

## 7. チャット・コマンド

| # | 項目 | 統合版での動き | Java での今の動き | 重さ | 直すときに触るファイル |
|---|---|---|---|---|---|
| T1 | コマンドの引数の補完・形の確かめ | AvailableCommands（引数の型・候補・soft enum） | **済（master: cmds.rs の COMMAND_SUGGESTION）**（前: 名前＋「残り全部の文字」だけの木（play.rs send_commands）。`SERVERBOUND_COMMAND_SUGGESTION` を読まない → **Tab で人の名前・引数が出ない**） | 細かい | play send_commands（command_tree から引数の木）・新しく cmd.rs |
| T2 | /transfer・ロビーの転送 NPC | Transfer(85) | **済（fx.rs: Transfer → TRANSFER。行き先の Java の口は KARO_JAVA_TRANSFER / KARO_JAVA_TRANSFER_PORT。fx2.js 12/8）**（前: 捨てる → **Java の人は別の鯖へ移れない**） | 遊べない | play（CLIENTBOUND_TRANSFER。行き先に Java の口が要る） |
| T3 | 権限の変化（/op・/deop） | 送り直し | **済（master: 自分への ENTITY_EVENT 24〜28）**（前: 木は送り直す（perm_sent）。OP の段（ENTITY_EVENT 24〜28）は送らない → F3+F4 等が使えない） | 細かい | play |
| T4 | Java の書き方のコマンド（`[enchantments=…]` など） | — | **済（java_cmd.rs: 対象の distance=/limit=/level=/gamemode=/sort=/x_rotation= ・effect give/clear・xp add・give/clear/setblock/fill/summon の [部品]{NBT} を統合版の書き方に。java-bot javacmd）**（前: 統合版の書き方で解く（Java の書き方は通らない）） | 細かい | commands（Java 向けの読み替え） |
| T5 | チャット・/tell・/me・セレクター・名前 | — | **済（同じ処理へ。java-bot all の chat・command・names で確認）**（前: 同じ処理へ（Event::Chat・Event::Command）。結果は system_chat） | 同じ | — |

## 8. アドオン（KaroEarthBehavior・スクリプト）

| # | 項目 | 統合版での動き | Java での今の動き | 重さ | 直すときに触るファイル |
|---|---|---|---|---|---|
| A1 | Java 向けのリソースパック | 統合版の RP をそのまま配る | **済（master: rpack.rs が configuration で Java の RP（47.6MB・sha1）を配る。addonlook.js で配られたのを確認）**（前: **無い**（net.rs の configuration で RESOURCE_PACK_PUSH を送らない）。B1・I1・E1 の土台） | 遊べない | 新しく tools/（統合版 RP → Java の RP を作る）・net |
| A2 | スクリプトの itemUse（before/after） | click_air_or_defer → Event::UseAir → use_before / used | **済（master: USE_ITEM → click_air_or_defer）**（前: Java の USE_ITEM は **click_air を直に呼ぶ**（play.rs）→ **itemUse が出ない・止められない**。メニューの物・スキルの物が動かない） | 遊べない | play（click_air_or_defer と同じ道へ） |
| A3 | スクリプトの asyncPlayerJoin（入る前の判定・アドオンの BAN） | join_gate で待つ | **済（master: asyncPlayerJoin・allowlist。満員でも allowlist の ignoresPlayerLimit なら入れるのを足した）**（前: Java の join（play.rs join）は通らない → **アドオンで止めた人も Java から入れる**。allowlist の ignores_player_limit も見ない） | 遊べない※ | play join・script/host/admin.rs |
| A4 | スクリプトのフォーム（ActionForm・MessageForm・ModalForm） | ModalFormRequest(100) | **済（gui.rs: Java の RP を読み込めた人はチェストの画面・ボタンの絵は map の images/icon_paths/icon_ids。Earth のスクリプトに書かれた絵のパス 7207 個すべてが map にある。guilook.js で /shop の絵 51 個・引けない 0 を確認 12/8。/menu・/jobs は統合版でも絵なし）**（前: Java のダイアログにしてある（form.rs）。ボタンの絵は出ない） | 細かい | form |
| A5 | スクリプトの体の値（isOnGround・isJumping・isSwimming・isGliding・isFlying・inputInfo） | input_flags と body | **済（M1・M4・M5・M8 が済。java-bot input（FORMS=1 の試験パック）で isOnGround・isJumping・isGliding・しゃがむがスクリプトに立つ）**（前: M1・M4・M5・M8 のとおり Java では立たない） | 遊べない（アドオン次第） | play |
| A6 | スクリプトの出来事（entityHitBlock・playerSwingStart・playerHotbarSelectedSlotChange・playerButtonInput・itemCrafted 系） | session.rs から積む | **済（B11・C4・I7・M8/M9・I6 がそれぞれ済）**（前: B11・C4・I7・M8/M9・I6 のとおり Java からは出ない） | 遊べない（アドオン次第） | play |
| A7 | 独自の生物群系（Earth の 8 つ） | 統合版の番号 | **済（biome_reg.rs: 行動パックの独自バイオーム（src/game/bp/biome.rs）を worldgen/biome の後ろに中身つき（降水・気温・downfall・空/霧/水中の霧の色・水/草/葉の色）で足し、統合版の番号 → Java の番号を biome_from へ。java-bot biome.js（BDS で作ったワールドを取り込み）: 8 個が中身つきで届き、入れて、チャンクに mc:jade_foothills が見えた）**（前: biome_from に無い番号は plains 扱い（色・空・水の色が違う）） | 見た目 | data・chunk |
| A8 | clientSystemInfo（端末） | 本当の端末 | **済（スクリプトの clientSystemInfo.platformType は Java の人なら Desktop・maxRenderDistance は Java の描画距離。device_os は統合版の人に見せるため 1 のまま）**（前: Java の人は device_os=1（Android）として見える（play.rs join）） | 細かい | play join（スクリプトに Java と分かる値） |

## 9. 肌・人の見え方（担当中）

| # | 項目 | 統合版での動き | Java での今の動き | 重さ | 直すときに触るファイル |
|---|---|---|---|---|---|
| S1 | 統合版の人の肌を Java で | — | profile の textures が無い → Steve/Alex | 見た目（担当中） | skins.rs（新）・play send_player_info |
| S2 | Java の人の肌を統合版で | — | 仮の青い肌（play.rs java_skin） | 見た目（担当中） | skins.rs（新） |
| S3 | 名前 | 統合版の gamertag | Java の人は「.」＋Java の名前で、統合版の口座・国・持ち物とは別の人（紐づけは後の段階・PLAN.md） | 遊べない（同じ人として遊べない） | 紐づけ（PLAN.md の案） |

---

## 重い順の上位 30

1. **E1** 独自モブが Java で見えない（ハンターの敵・ボス・ゲート・ペット）
2. **B1/I1/A1** 独自ブロック・独自アイテムが石（Java の RP が無い）
3. **A2** スクリプトの itemUse が Java で出ない（メニュー・スキルの物が動かない）
4. **M1/M2** エリトラ: 滑空が伝わらず着地で大ダメージ・花火で加速できない
5. **B2** チェスト・ベッド等がチャンクを読んだとき見えない（推測・要実機）
6. **M3/C2** ノックバック・爆発・引っぱりで Java の人が飛ばない
7. **E5** 透明化が Java には効かない
8. **C1** 盾（右クリックで構える）が効かない
9. **M7/B5/B6/C3** Java の人だけ不正の検査（動き・届く距離・壊す時間・設置・キルオーラ）が甘い・無い
10. **A3** asyncPlayerJoin（アドオンの入室判定・BAN）を Java が通らない
11. **B4** 額縁が空気（見えない・使えない）
12. **B5** 壊す時間を Java の予測に任せている（独自の道具・ブロックが遅い・壊れない）
13. **B7** バケツで水をすくう・ボートを水に置く等（推測・要実機）
14. **I5** 動物・乗り物の持ち物が開かない（担当中）
15. **M8/A5/A6** スクリプトの isOnGround・跳ぶ・叩く・腕振り・持ち替え・クラフトが Java から出ない
16. **V1** 音が全部出ない
17. **V2** パーティクルが全部出ない（スキルの演出も）
18. **V3** 天気が出ない
19. **E3** モブの性質（子供・色・種類・大きさ・クリーパーの膨らみ）
20. **E4** 名札・頭上の表示・ペットの名前
21. **T2** /transfer（ロビーの転送）が効かない
22. **I4/I3** 地図の中身・書いた本の中身が無い
23. **I2** Lore（装備の数値・料理の品質）が見えない
24. **C6** エンダードラゴンを殴れない（推測・要実機）
25. **E6/E7** ほかの人の姿勢・腕振り・攻撃の動き
26. **E9** モブ・防具立ての防具が見えない
27. **E11** 経験値のオーブが見えない
28. **I6** Java のクラフトがスクリプト・要求の検査を通らない
29. **B14** クラフターが 9 マスの箱（担当中）
30. **M11** inputpermission が効かない

## 担当の分け方（ぶつからないファイル）

今の担当: ①窓・取引・乗り物・弓（play.rs の click/sync_inventory・station.rs・ride.rs・craft.rs）、②肌（skins.rs など新しいファイル・play.rs send_player_info の 1 か所）。

play.rs（2,100 行）に入力・持ち物・エンティティ・表示が全部入っているので、**先に 1 回だけ「ファイルを分けるだけ」の変更**（handle/player_action → `input.rs`、sync_entities と周り → `ents.rs`、bedrock_message → `msg.rs`）を入れると、下の組がぶつからない。分けないなら、同じ play.rs の中で触る関数を分ける（下の「関数」）。

| 組 | 中身（上の #） | 触るファイル |
|---|---|---|
| ③ 入力・動き・スクリプトの出来事・不正の検査 | M1〜M9・M11・M13・B5〜B11・C1・C3・C4・C6・I7・A2・A3・A5・A6 | `input.rs`（play.rs の handle・player_action・join の判定）・survival.rs（on_input の印）・anticheat/（Java の値）。**関数: handle・player_action・respawn・join** |
| ④ エンティティの見た目 | E1〜E6・E9〜E11・E13〜E17・C8・M12（自分の寝姿）・V8 | 新しく `meta.rs`・`ents.rs`（play.rs の sync_entities・sync_body）・data.rs のエンティティの表。**関数: sync_entities・sync_body** |
| ⑤ 音・粒・天気・動き・演出（統合版のパケットの読み替え） | M3・V1〜V4・B12・B13・E7・E8・E12・I10・C9・V9〜V15・T2 | 新しく `fx.rs`（LevelEvent・LevelSoundEvent・PlaySound・SpawnParticle・Animate・ActorEvent・SetActorMotion・BlockEvent・GameRulesChanged・Transfer）と display.rs。play.rs は bedrock_message の振り分けの 1 行だけ |
| ⑥ ブロックエンティティ・チャンク | B2〜B4・I4（地図の絵）・A7 | chunk.rs・blockent.rs（額縁はエンティティにするので④と相談：額縁の entity は⑥が作り、④の sync_entities に 1 行で足す） |
| ⑦ 物の部品 | I2・I3・I8・I11・C7（込めたクロスボウ） | comp.rs（弓の担当①とクロスボウだけ重なる → comp.rs は⑦が持つ） |
| ⑧ アドオンの資源（Java の RP を作る・独自の物/ブロック/モブの割り当て） | A1・B1・I1・E1 の見た目の元・E2 | 新しく tools/（RP の変換）・data.rs と tools/java-data.py・net.rs（configuration で RP を送る）。⑥と data.rs が重なるので、data.rs は⑧が持つ |
| ⑨ コマンド | T1・T3・T4・V12（翻訳キー） | 新しく `cmd.rs`（play.rs の send_commands を移す）・codec.rs の translate |

数: 新しく **7 組**（③〜⑨）。人手が少なければ、③（入力）と④（エンティティ）と⑤（読み替え）の 3 組が上位 30 の大半を持つ。⑧（RP）は大きく、ほかと独立して進められる。

## 確かめていないこと

- 実機・tools/java-bot・tools/java-check では何も試していない（ビルドもしていない）。
- 「推測」の B2（チェスト等が見えない）・B7（バケツ）・C6（ドラゴン）・C8（浮き）・E13（落ちるブロック）・V7（Earth の RP の画面）は、実機で 1 回見ると決まる。
- 作業ツリーに他の人の未コミットの変更（src/game/players.rs・session.rs）がある。表はそれを含めた今のファイルで読んだ。
