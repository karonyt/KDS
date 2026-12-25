# karo-server 計画（2026-12-06 開始）

目標: KaroEarth の Earth を BDS から置き換える、Rust 製の軽量な統合版サーバー。
決めたこと（12/6 かろん）:
- 最終目標は Earth の置き換え。
- アドオン（ScriptAPI）は使わない。MakeCountry 等の機能は Rust 側に直接書く。見た目のリソースパックは配る。
- ワールドは独自の軽くて安定した形式。BDS の LevelDB と相互に変換できるようにする。

通信（12/6 確認）: 1.26.60 の BDS は `transport=nethernet`。Earth は TCP 19134 で HTTP（TLS なし）の `/v1/join` に答え、UDP 19134 でも待つ。
クライアントは `host:port` に HTTPS→HTTP の順で `/v1/join` を問い合わせ、約 6 秒答えがなければ RakNet に落ちる（go-nethernet endpoint/doc.go）。
NetherNet ではゲームパケットの暗号化と 0xfe の見出しを使わない（暗号は DTLS が受け持つ）。WebRTC は Rust の str0m（MIT/Apache, sans-IO）を使う予定。

参考資料（ライセンスに注意）:
- go-nethernet（MIT, df-mc）: NetherNet の正本として読む。
- gophertunnel / go-raknet（MIT）: 通信の正本として読む。
- Dragonfly（MIT）: サーバー側の実装の参考。
- Pumpkin（GPLv3）: コードを写さない。

## 段階
| 段 | 中身 | 確かめ方 |
|---|---|---|
| M0 | RakNet 接続前（一覧 ping・接続を開く） | ✅ 12/6 Python で確認（RakNet は予備の入口） |
| M1 ✅12/6 | **NetherNet**: HTTP `GET /v1/join`（状態 JSON）・`POST /v1/join/{networkID}`（SDP offer→answer）・WebRTC（ICE-lite/DTLS/SCTP）・`ReliableDataChannel` の分割（先頭 1 バイト＝残りの分割数、1 片 10000 バイト） | ✅ tools/nn-echo で 1B〜3MB 往復（karonsub2→mc-01 Tailscale、RSS 12MB） |
| M2 ◐12/6 | ゲームの入口（圧縮・ログイン・Xbox 認証＝OIDC を JWKS で・client data を cpk で・NetherNet の a=identity と Login の鍵の突き合わせ） | ✅ gophertunnel で 0.3s でスポーン。未: 実機・リソースパック配布 |
| M3 ◐12/6 | ワールドに出る（StartGame・チャンク送信・移動に合わせて送る・PlayerList/スキン・AddPlayer・MovePlayer・チャット・出入り） | ✅ gt-join 2 人で見える・動く・話す。未: 実機 |
| M4 ✅12/6 | LevelDB ⇔ KWF（src/world、karo-world import/export/compare/hash/unknown）、KWF から地形を配る（KARO_WORLD） | ✅ 出現地点付近 9380 チャンク・109 万件で往復が元と同じ（goleveldb でも同じハッシュ）。Earth の写しに gt-join で入れる。12/7 BDS へ戻す（下の「BDS へ戻す」）: 書き出しを BDS 1.26.66 で開けて往復も同じ。未: 実機で見る・アドオン入りの BDS で開く |
| M5 | ブロックの置く・壊す・持ち物・チャット・保存 | 数人で建築 |
| M6 | エンティティ・モブ・戦闘・物理 | |
| M7〜 | MakeCountry（国・領土・お金）を Rust へ、Core との連携 | |
| 最後 | 地形生成・残りの挙動、独自形式→LevelDB の書き出し | 本番の写しで並走 |

## 守ること
- 作業・ビルドは karonsub2 だけ（mc-01 で動かさない）。`CARGO_BUILD_JOBS=4`。
- 試験の待ち受けは mc-01 の 39140（TCP+UDP）。19140 は資源5 の BDS が使っているので使わない。
- 本番に出すのは並走試験を経てから。
- **ScriptAPI（src/script）は本番の Core やほかの本番のサービスへまだ接続しない**（12/7 運営の決まり。許しが出るまで）。
  - スクリプトは既定で起こさない。`KARO_SCRIPTS=1` のときだけ動かす。
  - @minecraft/server-net の通信（http・WebSocket とも）は既定ですべて止める。`KARO_SCRIPT_NET_ALLOW`（許す宛先 `host:port` の一覧。例 `127.0.0.1:39325`）に書いたものだけ通し、ほかは失敗の応答を返して「止めた: 宛先」を記録する。
  - 203.0.113.10・mc-01・karoearth・karon.jp・28901 などの本番の宛先は、書けば通ってしまうが、運営の許しが出るまで書かない。
  - server-admin の secrets / variables（`<KARO_ROOT>/config/<uuid>/secrets.json`・`variables.json`）は、試験では偽の値だけを置いて読む。本番の config を写したり読んだりしない。
  - 試験の偽の Core は手元（127.0.0.1）に立てる（`tools/gt-join/script-pack/fake-core.py`）。

## KWF（12/6）
- `world/kwf.json`・`level.dat`・`globals.kwg`（チャンク以外、キー順に流す KWG2）・`region/<dim>/r.<rx>.<rz>.kwr`（32×32）。
- リージョン: 頭 16408 バイト（状態表とチャンク 1024 個の位置・長さ・CRC32）、チャンクごとに raw deflate。状態表はブロック状態の NBT をリージョンで重複なく。
- サブチャンクは words をそのまま、palette は状態表の番号。ネットワークへは palette をハッシュに替えるだけ（並べ直しなし）。
- 知らない記録はバイト列のまま → LevelDB へ戻すと元と同じ。書き戻しは全部をレベル 6 の重ならないファイルにする。
- バニラのブロックは名前と状態からハッシュを計算（表が古くても通る）。アドオンの `mc:` ブロックは行動パックを読んで表に足す（下の「アドオン」）。パックに定義の無いもの（Earth の写しでは mc:furniture_white_chair など 2 種）だけ石。

## BDS へ戻す（KWF → LevelDB、12/7 src/world/bds_export.rs・karo-world export）
いつでも BDS 1.26.66 へ戻せるように、karo-server が KWF の外や独自の形で持っているものも BDS の形に直して書く。形は BDS 1.26.66 が書いた LevelDB を読んで合わせた（`karo-world keys/dump/leveldat` で見られる）。
- そのまま戻すもの: チャンクの記録（ブロック全次元・Data3D・ブロックエンティティ 0x31・PendingTicks 0x33 など）と globals.kwg（元の BDS の記録。DynamicProperties・村・ポータルなど karo が触らないもの）。
- モブ（チャンクの 0x32、karo-server の置き場）→ `actorprefix<StorageKey 8 バイト>` と `digp<x,z[,dim]>`（元の digp に足す）。0x32 は書かない。UniqueID = -(a<<32)+b、StorageKey = a・b の BE（BDS と同じ）。a は level.dat の worldStartCount から次の数を取り、worldStartCount を進めて BDS と番号がぶつからないようにする。definitions が自分の名前だけのモブには、湧いたときの component_groups を足す（data/vanilla/1.26.66/spawn_groups.json、tools/spawn-groups-from-bp.py。子供・飼い慣らし・毛刈りを合わせる）。新しいエンティティは LevelDB のレベル 0 のファイルとして上に重ねる（チャンクを読みながら見つかるため）。
- 落ちている物・経験値: karo-server は止めるときに `<ワールド>/handoff-entities.nbt` へ書き（次に起きたときに読む）、export は minecraft:item / minecraft:xp_orb にする。
- プレイヤー `players/<xuid|name-名前>.dat` → `player_server_<uuid>`。元の記録があれば karo の欄（持ち物・防具・左手・位置・向き・次元・ゲームモード・体力などの Attributes の Current・効果・経験値・タグ・出現地点・abilities の flying）だけ上書きし、エンダーチェストなど karo に無い欄は残す。つなぎの `player_<id>` は、Xbox の人は MsaId = identity（XUID から決まる UUID v3。karo は KaroIdentity として保存）、オフラインは client data の SelfSignedId（KaroSelfSignedId）。どちらも無い古い保存（12/7 より前のオフラインの .dat）は書かない。
- 地図 `maps/map_<id>.dat` → `map_<id>`（中身は同じ NBT）。
- karo-state.json → level.dat（Time・rainLevel/rainTime・lightningLevel/lightningTime・Difficulty・SpawnX/Y/Z・小文字のゲームルール）・WorldClocks（地上の時計）・mobevents・tickingarea_<uuid>（同じ名前・次元は置き換え。Min/Max はチャンクの先頭のブロック座標）・scoreboard（元に重ね、karo の objective は同じ名前を置き換え。点の持ち主は偽プレイヤー＝BDS は本人が入ると本人に付け替える）・TheEnd の DragonFight（倒したか・開けたゲートウェイ。ドラゴンは BDS が出し直す）。
- スクリプトの動的プロパティ（`<ワールド>/script/dynamic_properties.json`）: 持ち主 "" は globals の `DynamicProperties`（パック uuid → キー → 値）に重ね、プレイヤーの分は player_server_ の `DynamicProperties` へ（player_ids の xuid / name: から players/ のファイルへ）。形は BDS 1.26.66 にスクリプトで書かせて確かめた: 真偽 Byte・数 Double・文字 String・ベクトル Float 3 つの List（エンティティも同じ形を NBT に持つ）。モブの分は karo の id が BDS のエンティティにつながらないので書かない（注意に数を出す）。
- 書かないもの: 続いている襲撃（raids。BDS の村の記録に合わせられない）・karo 独自の欄（KaroJobSite など。BDS は読まない）・飼い主（karo の runtime id なので BDS の人とつながらない）・redstone*.txt の続きの予約・エンダーチェスト（karo に無い。元の BDS の分は残る）。

### 戻す手順
1. 動いている karo-server で `/save hold`（全員・モブ・地図・状態・チャンクを書いてから保存を止める）→ KWF のフォルダを写す（`cp -a` か `rsync`。region・globals.kwg・players・maps・karo-state.json・level.dat・world_*_packs.json）→ `/save resume`。落ちている物は止めたときにだけ書くので、写しには入らない。止められるなら SIGTERM で止めてから写すのが確実。
2. `karo-world export <写した KWF> <新しいフォルダ>/<ワールド名>/db`（<db> が db で終わると、親に level.dat と world_*_packs.json も書く）。
3. `karo-world diff <新しいフォルダ>/<ワールド名>/db …`（必要なら）で中身を確かめる。
4. BDS の worlds/ に置き、server.properties の level-name をそのワールド名にして起こす。行動パック・リソースパックは BDS 側に置いておく。

### 試験（12/7、kwf-test から。/srv/bulk/work/agent-export/）
- karo-server で gt-join 4 人（チェスト・樽・旗・金ブロック、牛・羊・村人・防具立て・ゾンビ・名前つきの牛、ネザーのチェストと豚、落とした物、剣・33 個の肉・鉄のかぶと・効果・経験値・タグ、地図 3 枚、ticking area 2・スコア・ゲームルール・時刻・天気・mobevent・出現地点）→ SIGTERM → export（記録 1,102,258 件＋重ね 14・エンティティ 10・プレイヤー 4・地図 3）。
- BDS 1.26.66 で開いた: 落ちずに起動・保存・停止。Alice は karo の位置・サバイバル・持ち物・かぶと・タグのまま入れた（SelfSignedId でつながる）。ブロック（地上とネザーのチェスト）・名前つきの牛と豚・羊・ゾンビ・村人・防具立て・落ちた物・スコア・ticking area・時刻・keepinventory/randomtickspeed は BDS のコマンドで見えた。
- `karo-world diff 書き出し BDS が保存したもの`: 空気でないサブチャンク 59,794 同じ・25 違う（BDS が草→土・階段に minecraft:corner を足す・柵のつながり＝BDS が直したもの）、ブロックエンティティ 27,858 同じ・違いはコマンドブロックの実行時刻・Findable の既定など、地図 3 枚とも同じ色、プレイヤー全員同じ（エンダーチェストが空で足されるだけ）、TheEnd・mobevents・ticking area 同じ、スコアは Alice が偽プレイヤー→本人に付け替わった。村人が 1 → 0 だったのは夜にゾンビの近くだったため（別に開き直すと村人は居た。推測）。
- アドオンの物（mc:jingo_jewel_stones・DataDriven のブロックエンティティ）は、試験の BDS に KaroEarth の行動パックを入れていないので BDS が消した。本番の BDS（パックあり）で開くのは確かめていない。
- 往復: BDS が保存したもの → import → export → compare で 1,102,271 件すべて同じ。
- /save hold の間の写し（cp -a 36 秒・47MB）から export: モブ・プレイヤー・地図・状態は止めてからの書き出しと同じ（落ちている物だけ無い）。
- 動的プロパティ: ワールド 4 件（真偽・数・文字・ベクトル）とプレイヤー 2 件を入れた写しを export → BDS で試験用の行動パックのスクリプトが全部同じ値で読めた（world.getDynamicProperty・player.getDynamicProperty）。
- 回帰（master を取り込んだあと）: gt-join surv・mob・hopper すべて OK。
- 重さ: 出現地点付近（110 万件）は書き出し 10〜75 秒・50MB（ほかの担当とぶつかると遅い）。準備（globals を 1 回なめる）は Earth 全体の KWF で 2.3 秒・14MB。チャンクを流す部分は 12/6 と同じなので、Earth 全体は約 6,540 秒（1 時間 50 分）・最大 270MB＋karo のモブの数ぶんと見込む（全体では試していない）。出る LevelDB は約 22GB。

## BDS と同じにするための残り（12/6 運営「足りないの全て時間かけていいから余すことなく入れて」）
データの出どころ: 公式 BDS（tools/capture-bds で入室時のパケット・tools/vanilla-pack.py で behavior_packs）と dragonfly（MIT）。

1. [済] 入室の順・バイオーム・エンティティ一覧・レシピ表・クリエイティブ・カメラ・霧（BDS から写す）
2. [済] server.properties・permissions.json・allowlist.json・オペレーター/メンバー/ビジター・コマンドの権限・満員
3. 持ち物をサーバーで持つ（ItemStackRequest: 取る/置く/入れ替え/捨てる/消す/クリエイティブ/クラフト）・保存・手に持つ物
4. 壊したときのドロップ（dragonfly から表を書き出す）・落ちている物・拾う
5. [◐12/6] 体力・空腹・落下/奈落/溺れ・死亡とリスポーン・攻撃（PvP）・食べる・効果・経験値（survival.rs・effects.rs・combat.rs・xp.rs・food.rs。食べ物の値は BDS の bp/items から foods.json）。済: 弓・トーテム・ポーション（飲む・スプラッシュ・残留の雲）・投げる物（雪玉・卵・パール・経験値の瓶）・モブへの効果（12/6）。エンチャントの効果（鋭さ/聖なる/虫・ノックバック・火・ドロップ増加・ダメージ軽減の 5 種・とげ・耐久・弓の力/衝撃/火矢/無限）・クロスボウ（込める・拡散・貫通・高速装填・花火）・トライデント（投げる・忠誠・召雷・串刺し）・花火（打ち上げ・爆発の傷・エリトラ付き）・雷（/summon lightning_bolt）・作業ブロック（金床・エンチャントテーブル・砥石・鍛冶台・機織り機・石切台・醸造台）（12/6 gt-join station）。12/6 夜（gt-join elytra・riptide・fx・station carto/beacon）: エリトラ（着ていなければ断る・1 秒に耐久 1・残り 1 で止まる・殴られても傷まない・ゆっくり落ちる間は落下を数えない・壁にぶつかると 速さ×10−3・着地で止まる・花火は着て飛んでいる時だけ、付いた花火に 18 と 141 で持ち主）・激流（水か雨の空の下だけ・放したらサーバーが速さを送る／クライアントの START_SPIN_ATTACK なら送らない・耐久 1・音・印 56・1 秒の回転で近くのモブに 8）・体力増強（最大 +4/段・切れたら削る）・落下低速/浮遊で落下を数えない・海の力は採掘速度に効く・1.21 の効果（凶兆・村の英雄・試練の予感・風の力・機織り・滲み出し・虫食い・襲撃の予感・オウムガイの息 37）とポーション 43〜46。死んだときの風の力/機織り/滲み出し・虫食いのシルバーフィッシュ（mobs/effect_fx.rs）・地図製作台（紙→地図などのふつうのレシピ・multi の写す/広げる/位置/固定。地図の中身はまだ無いので NBT だけ）・ビーコン（beacon.rs: 画面・支払い・段・空・80 tick ごとに効果。地上だけ）。コマンドブロックはレッドストーンで動く（インパルスは立ち上がり・リピートは信号の間・チェーンも続く。12/6 確認。試験のワールドは commandblocksenabled が false なので、試すときは true にする）。未: 巻き戻し判定・モブの体力増強・エリトラの実機での確認。12/7: プレイヤー同士の激流の当たり（pvp のとき・横 1.6 以内で 8・ノックバック。effect_fx.rs）。
  12/7（gt-join map・banner）: 地図（maps.rs）: 白紙の地図（meta 2 は位置つき）→ 描いた地図（map_uuid・バニラの升目の中心）・MapInfoRequest に 128×128・持っている人の近くを 16×16 の区画で 1 人 1 tick 1 つ（全体 4 つ、同じ区画は 5 秒に 1 回）描いて変わった区画だけ送る・色はブロックの名前からバニラの 62 色・高さと水の深さの陰（Java の式）・ネザーはまだら・位置の印（10 tick ごと）・地図製作台の広げる/固定は持ったときに新しい地図へ付け替え・保存は <ワールド>/maps/map_<id>.dat（BDS の map_<id> と同じ NBT）。旗: 置くと tag の Patterns・Type をブロックエンティティへ、壊すと tag に戻す・機織り機は模様の物が要る模様（cre・sku・flo・moj・bri・cbo・glb・pig・flw・gus）を確かめる・作業台の multi で盾 + 旗（Base・Patterns）と旗の模様の写し（UUID は確かめていないので並べた物で決める）。
  未: 実機で地図の画素の形（gophertunnel v1.63 の BE ARGB）を確かめる。12/7: 縮尺 1 以上は升の中のいちばん多い色（高さ・水の深さは平均、升の中は最大 4×4 列。gt-join map で縮尺 1 にも色。バニラとの画素の一致は未確認）
6. 置くときの向き（階段・半ブロック・ドア・たいまつ・丸太など）・ドア/トラップドア/門/ボタン/レバー
7. 入れ物（チェスト・樽・かまど・シュルカー）とブロックエンティティ・かまどの精錬
8. level.dat の時刻・ゲームルール・天気を読み書き・/gamerule /weather
9. ほかの人の見た目（腕振り・持ち物・防具・しゃがみ・走り）・音
10. 水と溶岩・砂や砂利の落下・作物の成長（ランダム tick）・火
11. [◐12/6] モブ（mobs.json 94 種の表・AI 7 型・10 種で確認・自然湧き・保存 0x32）。12/6 夜: 繁殖・子供・誘う・取引・騎乗（下の「動物・取引・乗る」）。12/7: 光とバイオーム（下の「光とバイオーム」）
12. [◐12/6] ネザー・エンド（dim.rs・dimension.rs・terrain_gen.rs）。済: 次元ごとのワールド（同じ写しを次元別に見る・保存も一緒）・データの無いチャンクは地形を作って編集と同じに保存・ChangeDimension（DimensionChangeDone/読み込み画面で解除）・人/物/経験値/モブ/投げ物を次元で分ける・保存に DimensionId・ネザーゲート（80 tick/クリエイティブ 1 tick・÷8/×8・既存ゲートを探す→無ければ黒曜石で建てる）・エンドポータル（目 12 個で 3×3）・エンドの足場 100,49,0・/execute in・次元をまたぐ /tp。12/6 夜: エンダードラゴン戦（mobs/dragon.rs: エンドに人が来たら出す・回る/突っ込む/降りる/止まる/飛び立つ・体に触れると 10・水晶の回復と光線・水晶が壊れると爆発 6・ボスバー・死ぬ絵 37 → 経験値 12000/500・出口ゲート・卵・ゲートウェイ 20 まで・外の島へ行き来。karo-state.json の end_fight に残す。gt-join dragon）・ネザーの自然湧き（mobs/nether_spawn.rs: spawn_rules とバイオームのタグ・バイオームは 64 区画ごとの割り当て・ネザーレンガの上で要塞の湧き。ガスト/ブレイズの火の玉。gt-join nspawn）。12/7（gt-join dragon2・dragonfb・g2dim）: ドラゴンの息（止まって吐く雲・火の玉 dragon_fireball → 雲。粒 47 は BDS で未確認）・体で触れたブロックを壊す（mobgriefing・エンドの石などは壊さない）・部位の当たり（頭は前 4 より先で満額、体は 1/4+1）・出口ゲートの縁に水晶 4 つで呼び直す（光線 → 13 秒で柱の水晶とドラゴン）・コマンドブロックと /tickingarea は次元ごと（誰もいないネザーでも tickingarea の中は動く）・セレクタは実行者の次元（@e/@p/@r と位置の引数付きは同じ次元、位置の無い @a は全部。BDS では未確認）。未: 外の島の地形・要塞の生成・ネザーのバイオームの地形・エンドの自然湧き（エンダーマン）・ネザーの要塞やバイオーム
13. レッドストーン
14. [◐12/6] リソースパックの配布（済 ba576c3）・独自ブロック/アイテム（下の「アドオン」）。未: スクリプト
15. 海外からの参加: 戦闘の巻き戻し判定（rewind）・チャンクを近い順に絞って送る・途切れへの粘り・サーバーの返事を相手の言語で（ClientData の LanguageCode、Earth の 6 言語）・必要なら海外の中継（入口だけ）
16. [◐] マルチスレッド（圧縮を人ごとに並べる 済）: 通信と圧縮を別スレッド・地域ごとに tick を分ける（Folia 型、1 プロセスの中。サーバー移動はしない）

## 軽さの決まり（12/6 運営「あらゆる動作を軽く」）
- 毎 tick 全部を見ない。変わった所だけ（予約・印）を処理する。
- 起動時に一度作り、使い回す（コマンドの形・表）。読み込んだ JSON の生の値は捨てる。
- 探すのは近くのチャンクの中だけ（セレクタ・拾う・当たり判定）。
- 大きい処理（fill・clone・ワールド変換・保存）は tick を分けるか別スレッド。上限はバニラと同じ（fill 32768）。
- コマンドブロックは信号か繰り返しのときだけ。1 tick あたりの上限つき。
- 区切りごとに、メモリ・CPU を mc-01 で測って PLAN に書く。

### 200 人の測り方と数（12/7、karonsub2）
- 入口（karo-gate）＋本体（KARO_GATE）で、tools/gt-load の 200 人（GAP 50ms で順に入る・y=80 で円を歩く）＋モブ約 200 体（summon をコマンドで撒く）。kwf-test の写し。
- 本体に `KARO_PERF_STATS=1` で 10 秒ごとに「重さ: 人・モブ・TPS・tick 平均/最大・パケット・送る・本体スレッド%・CPU・RSS」と tick の内訳（ms/tick）を出す。重い tick（50ms 超え）は内訳つきで出る。
- 前（cd2e176）: 200 人で本体スレッド 100%・送る（まとめの圧縮）27 ms/tick・tick 21 ms・回った 10〜24/秒（返事が詰まる）。100 人でも本体 82〜89%。
- 後（345520c）: 200 人で本体スレッド 30〜43%・送る 4〜6 ms/tick・tick 平均 9〜13 ms（落ち着いてから最大 30〜50 ms）・TPS 20.0・RSS 約 250 MB・送る量 17 MB/秒（圧縮前 33 MB/秒）。
- 残り: 入ってくる途中の自然湧き（湧く 20〜35 ms・10 tick ごと）と、モブの AI（経路 path::find・move_box・think で本体の約 2 割）。
- 重い tick の行に、本体スレッドが使った CPU の時間と、その回に進めた tick の数（遅れを取り戻すと 2〜5）を出す（12/7）。
  karonsub2（load 15 前後・nice 15）では、50 ms を超える tick の 9 割は CPU 3〜14 ms で、残りは順番待ち（本体が CPU をもらえない）。
- 本当に CPU を使って跳ねていたのは自然湧き: 10 tick に 1 回、全員をまとめて試し、明るさの計算（1 回 2〜3 ms）が重なって 100 人で CPU 19 ms（最大 44 ms）。
  12/7 から人を接続の番号で 10 組に分け、毎 tick 1 組ずつ試す（1 人が試す間隔・試し方・数は前と同じ）。100 人でモブの重い tick の CPU は最大 44 → 11 ms。

### 200 人・地域ごとの tick の設計（12/7 夜、ブランチ perf200。まだ入れていない。運営の判断待ち）
今の数（入口あり・gt-load KARO_ACT=1・半径 150 に 200 人・モブ 150 体・kwf-test）: TPS 20.0・tick 平均 14〜16 ms・本体スレッドの CPU 10.4〜11.0 ms/tick（d917f68 まで）。
人が近くに固まっているので、この試験では地域に分けても 1 地域になり速くならない。分けて効くのは、人が散っているとき（Earth の国々）。

今の作りで「全体で 1 つ」のもの（分けるときに全部さわる）:
- ワールド: KwfWorld の中身は Mutex 1 つ（source.rs で lock 33 か所）。チャンクの写し・変えたチャンク・変化の控えが同じ錠。
- 人: `&mut HashMap<ConnId, Session>` を受ける関数 140（mobs/ の 26 ファイルを含む）。配る箱 Outbox を受ける関数 250。
- static の Mutex・thread_local 38（dim::enter は thread_local なのでスレッドごとに持てる）。
- スクリプト（QuickJS）は 1 スレッドだけ。before イベント（取り消せる）はその場で呼ぶので、地域のスレッドから直接は呼べない。

設計（Folia 型・1 プロセス）:
1. 地域 = 人とモブのまとまり。チャンク 32×32 の区画を単位に、人の見える距離（tick-distance＋余白）で重なる区画をつないだもの。毎 tick の初めに作り直す（重なりの判定は区画の数だけ）。
2. 1 tick を 3 つに分ける。
   - A（1 スレッド）: 届いたパケット・コマンド・スクリプト・次元の移動・地域をまたいだ移動・全体へのもの（時刻・天気・チャット・スコア）。
   - B（地域ごとに並べて）: その地域の人の体・出来事（動いた・壊す・置く）・モブ・ランダム tick と予約 tick・ホッパーとレッドストーン。
   - C（1 スレッド）: 地域ごとの配る箱をまとめて圧縮へ。
3. B では、関数の形（`&mut HashMap<ConnId, Session>`・`&mut Entities`・`&mut Outbox`）を変えずに、その地域の人とモブだけを入れた HashMap・Entities・Outbox を渡す。「全員へ配る」は地域の中の全員になるが、地域の外の人には見えない距離なので同じ結果になる。こうすると mobs/ などの中身はほとんど変えずに済む見込み。
4. ワールドの錠は、リージョン（32×32 チャンク）ごとに分ける（地域の区画とそろえる）。変化の控え・チャンクの写しもリージョンごと。
5. 地域をまたぐもの（乗る・つなぐ・飼い主・追う相手・投げ物・爆発・ピストン・水の流れ）は、つながったものを同じ地域に入れる。それでも外へ出るものは A に回す。
6. スクリプトが動いているとき（KARO_SCRIPTS=1）は、B を 1 スレッドで回す（今と同じ）。before イベントを地域のスレッドから呼べないため。

ほかの担当とぶつかる所:
- src/java/*: 変えない（Java の人も Session と同じく地域に入る。java::poll・tick は A に置く）。
- src/game/mobs/*: 地域の Entities を渡すだけなら中身は変えない見込み。ただし mobs/ に static の Mutex・thread_local が 9 個（sculk・custom・path・slime・vdoor・bell・newmob・golem）あり、地域を並べて回すならそれぞれ地域ごとにするか錠の扱いを確かめる必要がある（mobs の担当と相談）。
- src/worldgen/*: 変えない（作るスレッドは今のまま）。
- 大きく変えるのは main.rs・players.rs・entities.rs・world/source.rs・ticking/。

先にやれる軽い手（地域に分けずに 200 人の余裕を増やす）: 本体の CPU の内訳（200 人・perf）は、プレイヤー 22%（うち見える人への位置の配りと wants_chunk_in が約 15%）・モブ 17%・ランダム tick など 12%・配る箱の写し 13%（直した）。

### 散らばった 200 人（12/12、ブランチ perf200c）
測り方: `tools/perf200/go.sh <本体> <名前> 300 [env]`（run.sh を MemoryMax=4G の scope で 1 本ずつ）。入口＋本体・新しいワールド（シード 12345・/dev/shm）・
gt-load KARO_ACT=1 の 200 人を半径 3000 に散らす（Earth の国々の形。1 人ずつ足場・石を置いて壊す・60 秒ごとに 48 ブロック先へ・モブ 1 体）・
view-distance 8・tick-distance 4（tools/perf200/server.properties）。中盤 25 秒の本体スレッドを perf、後半 75 秒の本体スレッドの CPU を /proc から。
KARO_LOCK_STATS=1 でワールドの錠の待ち・持ちを呼んだ所ごとに 10 秒ごと出す（重さの行。数える費用で 1 割ほど重くなる）。
karonsub2 はほかの担当のビルドで load 10〜25 のまま測ったので、tick の時間（壁時計）は ±20% ほどぶれる。比べるのは本体スレッドの CPU ms/tick を主にする。

前（master 184370d）:
- 保存先が HDD（/srv/bulk）だと、入ってくる途中で本体が 20 秒以上止まり（回った 0/秒）、入っていた 189 人が全員切れた。
  入る人の load_data が「全員分の保存の書き終わり」を待っていて、1 分ごとの 200 人の保存（1 人ずつ fsync）と重なると止まる（gdb で player_io::wait）。
- /dev/shm にして: 本体スレッドの CPU 12.3 ms/tick・tick 平均 37 ms（壁時計）・TPS 20.0。内訳（壁時計）ブロックの更新 19 ms・エンティティ 11〜14 ms。
  perf（本体）: ランダム tick（sample_random 15%・チャンクの写し/リージョンを引く 13%）・毎 tick 1 万チャンクを集めて並べる（ticking と redstone で約 5%）・
  モブの読み込み待ちのチャンクを毎 tick 数万回ワールドの錠を取って調べる（has_chunk 1 tick 7〜10 万回）・プレイヤーの位置の配り（全員×全員）。
  ワールドの錠の待ちは本体で 1 tick 1〜2 ms（錠よりも CPU の量と、混んだ機械で順番が回ってこないことが大きい）。

入れたもの（12/12）:
- プレイヤーのデータを読むとき、まだ書いていない保存があればその中身を使い、全員分の書き終わりを待たない（session.rs player_io）。
- ticking の近くのチャンク・redstone/ホッパーの active_chunks を、人がチャンクをまたいだ分だけ足し引きする（regions.rs NearIndex）。
- モブ: 生成待ちのチャンクは 20 tick 調べ直さない・読み込んだチャンクの集まりを速いハッシュに（mobs/mod.rs の読み込みの所だけ）。
- 動いた人の位置の配り・遠くの人への 1 秒ごとの配りは、相手の持っているチャンクの四角で先に絞る（players.rs Viewer・Session::view_box）。
- ランダム tick: 錠を 256 チャンクごとに取る（sample_random_many）・生成待ちのチャンクは 20 区切り読みに行かない・チャンクの写しの数の上限 8192 → 32768
  （大きさは KARO_CHUNK_CACHE_MB。Earth の地上で 200 人が散らばると約 210MB 要る見込み・未確認）。
- 地域ごとの並べ: KARO_REGIONS=<n>（無ければ CPU の数・2〜4。0 で今までどおり 1 スレッド）。ランダム tick の抽選を、リージョン（32×32 チャンク）の組に分けて
  n スレッドで引く（錠の中で写しの Arc を集め、錠の外で引く。当たったブロックを進めるのは本体のまま。組ごとに乱数の種を分けるので、引かれる位置は 1 本のときと変わる）。
  スクリプトを呼ぶ段は並べていない（threads_scripted はスクリプトが動いていれば 1）。

後（/dev/shm・同じ試験。l3/l4 = 上を全部入れたもの）:
| | 本体の CPU ms/tick | tick 平均（壁時計） | ブロックの更新（壁時計） | エンティティ（壁時計） |
|---|---|---|---|---|
| 前 master | 12.3 | 37 ms | 19 ms | 11〜14 ms |
| 後 KARO_REGIONS=0 | 10.1〜10.8 | 27〜34 ms | 16〜21 ms | 6〜7 ms |
| 後 KARO_REGIONS=4 | 10.8〜11.0 | 23〜36 ms | 13〜22 ms | 5〜10 ms |
- HDD の保存先（/srv/bulk・WDIR で指定）でも測り直した（l4・KARO_REGIONS 既定）: 200 人とも入り・失敗 0・本体の CPU 10.6 ms/tick・tick 平均 26〜40 ms。前の 20 秒以上の止まりと全員切断は起きなかった。
- KARO_REGIONS=4 で本体の perf のうち抽選（SampleJob::sample）は 10% → 2.5% に減ったが、本体の CPU の合計は測りのぶれ（±1 ms）に埋もれて差が出ていない。
  残る本体の重さ: 抽選の前の写し集め（sample_prep・cached・region で約 17%。1 万チャンクを毎 tick 引く）・モブ（mobs::tick・move_box で約 8%）・
  ブロックの更新の残り（Ticker::step 4.5%）・プレイヤー（process・reshow_entering・anticheat で約 7%）。
- 回帰: cargo test --release --lib 226 件 OK。reg.sh の写し（tools/perf200 の外・/srv/bulk/work/perf200c-run/reg.sh、新しいワールド）で surv・mob とも master と同じく OK・パニックなし。

12/13 追記（写し集めを錠の外へ）: ランダム tick の写しを、近くのチャンクの並びと同じ並びの控え（source.rs SampleMemo）に持ち、
書き換えた位置（Edited.1。set_block などで edited を触るたびに印）だけ捨てる。錠の中では印を受け取るのと、控えに無いチャンクを集めるだけ。
KARO_REGIONS>1 なら控えを本数に分けて、錠の外で別のスレッドで引く（前の sample_random_par は消した）。変えたチャンクはその tick だけ持つ。
| | 本体の CPU ms/tick | tick 平均（壁時計） |
|---|---|---|
| l4（12/12 の後）REGIONS=0 / 4 | 10.8 / 11.0 | 32〜35 ms |
| l6（控え）REGIONS=0 / 4 | 10.0 / 9.2 | 28〜33 ms |
perf（l6・REGIONS=4）: 写し集め（前の sample_prep・cached・region 約 17%）は sample_random_memo 6.7% に。引く本体（SampleJob::sample）は別スレッドへ。
cargo test 226 件・reg.sh surv/mob OK。ワールドの錠そのものを分ける（設計 4）のはまだ（ランダム tick では要らなくなった。ほかの読み書きが錠を待つかは KARO_LOCK_STATS で見る）。

残り（地域に分けて並べる本体の続き）:
- モブ・落ちている物・ブロックの更新（予約 tick・隣の変化）を地域ごとの Entities・Outbox で回す（設計 3・5）。Mobs は地形の覚え・読み込んだチャンク・
  湧きの数えを 1 つで持っているので、地域ごとに分けるには mobs の担当との相談が要る（static・thread_local 99 個のうち mobs/ に 30 個ほど）。
- 届いたパケットの処理（handle_batch）を接続ごとに並べる: スクリプトが止まっていれば Session と Shared しか触らない作り（events::* は wants で早く返る）なので候補。

## 止めずに反映する（12/6 27ace69）
- 入口 `karo-gate`（NetherNet・RakNet の ping・接続を持つ）と本体 `karo-server`（KARO_GATE=<ソケット>）に分けた。
- 本体へ SIGUSR1 → 入っている人の引き継ぎ（圧縮の状態・番号・UUID・Login）を入口に預け、ほかの人と物をクライアントから消し、全部保存し、落ちている物を handoff-entities.nbt に書き、ディスク上の新しい本体へ exec（PID は同じ）。
- 新しい本体は入口から Resume を受け、StartGame 以外（ゲームモード・権限・難しさ・時刻・天気・体の値・持ち物・コマンド・位置・チャンク）を送り直す。
- 設定（server.properties・permissions など）も exec で読み直される。
- できないこと: アイテムの一覧（ItemRegistry）・ブロックの一覧（独自ブロック）は StartGame でしか送れないので、変わったら入り直しが要る（Transfer で同じサーバーへ送り直すのを今後足す）。入口そのものを変えると切れる。
- mc-01: karo-gate-test（19147/31150）と karo-server-test。入れ替えは karonsub2 から `tools/deploy-test.sh`。

## コマンド（12/6 夕）
- BDS の 82 個のうち 65 個（camera・inputpermission・playanimation・transfer・reloadconfig・reload・tickingarea・structure を追加）。
- structure は保存先が <ワールド>/structures/<名前空間>/<名前>.mcstructure。karo-world export で structuretemplate_ に混ぜる（往復で読めることを確認）。
- 12/7（gt-join g2cmd）: ride（モブがモブに乗る・人は乗れるモブだけ。乗っている形は保存しない）・event entity（独自モブの出来事・バニラは on_tame だけ）・changesetting（allow-cheats は動いている間だけ）・scriptevent（受け口 cmd_extra::take_script_events だけ。何も送らない）。返事の言葉の鍵は BDS の表に無く未確認。loot・mobevent は前から有り。
- 12/7（BDS を gt-join miscprobe cam/cam2/dialogue/cmds で撮った）: aimassist（set は値を確かめたあと、どのカメラでも成功扱いの unsupportedCameraType・何も送らない／clear は CameraAimAssist {"" [30 45] 5.7 0 clear}）・controlscheme（カメラなし・first/third_person は locked だけ、free・fixed_boom は 5 つ全部、follow_orbit は camera_relative・player_relative も。clear はいつでも 0 を送る。カメラを変えて使えなくなると 0）・dialogue（NPC・minecraft:npc を足した。open は NPCDialogue {NPC の uid, 0, 空}・scene は読まないので指定すると invalidScene）・sendshowstoreoffer（UUID だけ通る・ShowStoreOffer）・packstack（BDS と同じ 3 つ＋行動パック）。
- 12/7 銅のチェスト（8 種）はブロックエンティティ Chest としてチェストと同じに開く・組になる（同じ名前どうし）・比較器。ゴーレムの像は置くと CopperGolemStatue {Actor {minecraft:copper_golem<>}, Pose 0}（BDS の setblock で撮った）。未: 像のポーズを変える・錆びる（ticking/copper.rs は飛ばしたまま）・斧/ハニカム。BDS で手で置くのは gt-join から通らず撮れていない。
- 未: place（段 2。BDS でも平地では多くが「Feature could not be placed」。統合版の feature の JSON を読む仕組みが要る）・serveridentity・wsserver・script/gametest/editor-allowlist（スクリプトは使わない方針）。NPC の画面の操作（NPCRequest）・会話の場面（dialogue/）。

- 12/6 Earth 全体（LevelDB 22GB・85,182,506 件・2,673,273 チャンク）: 取り込み 4828s/385MB → KWF 19GB → 書き出し 6534s/263MB → 比較ですべて同じ。

## アドオン（行動パックの独自ブロック・アイテム、12/6 src/game/addon*.rs）
BDS と同じ置き方: `<KARO_ROOT>/behavior_packs`・`development_behavior_packs`（`KARO_BP_DIRS=a:b` で足せる）から、`<KARO_WORLD>/world_behavior_packs.json` の順に読む（KWF のフォルダにも置く）。
起動時に一度だけ別スレッドで読み、JSON は捨てる。スクリプト（ScriptAPI）は読まない。

- 送るもの: StartGame の BlockProperties（blocks/*.json → NBT）・ItemRegistry（items/*.json → component_based の NBT）・CreativeContent（作り直し）・CraftingData（バニラの番号を付け替え）。
- サーバーの表: ブロックの全部の状態（KWF の mc: パレットが引ける）・壊す時間・明るさ・光を通す量・当たり判定（transformation の y 回転も）・置き換え可・loot_tables のドロップ・アイテムの最大数/耐久/攻撃/防具・置くブロック。
- BDS と同じにした付け方（BDS 1.26.66 に Earth のパックと試験用パック 44 個を入れて撮って確かめた）:
  - 番号: ファイルは readdir の順（ソートしない・深さ優先）。ブロックは 10000 から、パックは優先順・中は readdir の逆順、アイテムは 255 - block_id。
    アイテムはバニラの固定の番号（853）から、パックの順 → 上書きされなかったバニラのデータ定義アイテム（りんご・槍など 32 個は番号が変わる）→ スポーンエッグ。
  - molangVersion は min_engine_version、geometry・material_instances・tags・food・use_modifiers・creative_category は format_version で変わる（表は addon.rs・addon_items.rs のコメント）。
  - collision_box の X は逆向き（minX = 8 - origin.x - size.x）。耐久のあるアイテムは max_stack_size を書かなければ 1。components の無いアイテムは版 0・中身なし。
- 撮って比べた結果（Earth の 5 パック。`tools/capture-bds/compare.py <BDS> <karo>`、dump は `capture-bds dump`）:
  - ブロック 4682 個（独自 4584 + バニラのデータ定義 98）: NBT まで全部同じ。
  - アイテム 15643 個: 15136 個は番号・NBT まで同じ。違うのはスポーンエッグ 507 個の番号だけ（BDS はハッシュの順で再現できない。保存は名前なので困らない）。
  - クリエイティブ 141 グループ・3237 個: 139 グループは順まで同じ。違い: mobEgg のエッグの順、最後の名前なしグループ 2 つ（category 1 と 4）の順が逆（BDS の中の並びはハッシュの順に見える）。
  - レシピ: バニラのものは出来上がりの名前まで同じ。パックのレシピ（recipes/ の形あり・形なし・かまど）も BDS と同じ形で足す（12/6 a8e35b2。CraftingData 形あり 1409・形なし 2545、addon_recipes.rs）。
    同じ identifier のバニラは置き換え（minecraft:furnace_beef/porkchop は tags "delete" で上書き → かまど・燻製器・焚き火で生の牛肉/豚肉は焼けない）。1.20 以降で unlock の無いもの 96 件・無いアイテムを使うもの 36 件は送らない（BDS と同じ）。
  - レシピのサーバー側（12/7）: CraftRecipe・CraftRecipeAuto（回数つき）で、使った材料がレシピの材料か（名前・meta）と数（材料の合計 × 回数）を確かめる（バニラ・パック共通、クリエイティブは見ない。inventory.rs check_ingredients）。
    item_tag（minecraft:planks など）はタグの中身の表を持たないので何でも通す。かまどのレシピを作業台で作る要求は断る。
    かまど・燻製器・溶鉱炉はパックの recipe_furnace を先に見る（Tables.smelt_pack）。バニラの表 furnace.json に identifier を足し、パックが上書きしたものは使わない。
    試験: gt-join recipe（Earth の 5 パック＋タグの材料の試験用パック。形あり mixer・形なし ×2 safe_tnt・パックの物が材料 sl_relic・タグ planks→emerald・違う材料/足りない数は断る・牛乳バケツ→チーズ・生の牛肉は焼けない、8 件すべて OK）。
    未: 焚き火で焼く（バニラも未）・パックの醸造/鍛冶台のレシピ（Earth に無い）・タグの中身での判定・実機での確認。
  - KWF（Earth の出現地点付近 9378 チャンク）: パレットの独自ブロック 404 件・173 状態がそのままのハッシュで送られる。石になるのはパックに無い 2 種だけ。
- 重さ（karonsub2、Earth の 5 パック）: 読み込み 0.8〜1.7 秒（キャッシュが冷えていると 17 秒）。起動後の RSS 116MB（パックなし 67MB、+48MB）、起動中の最大 365MB（パックなし 245MB）。
  入室 1 回のあと 170MB（パックなし 110MB）。入室は 0.9 秒（パックなし 0.5 秒。StartGame 4.4MB・ItemRegistry 6.4MB を毎回作って送るため）。
  内訳の多く: StartGame 用の NBT（Compound のまま 24MB 相当）・ブロックの性質の表・アイテム表のバイト列 6.4MB。StartGame を前もってバイト列にすれば 20MB ほど減り入室も速くなる（session.rs・packets.rs の共通部分なので未）。
- 未: スクリプトの独自コンポーネントの動き（BDS も送るのは印だけ）（独自ブロックの道具ごとの掘る速さは 12/7 からサーバーの壊す時間にも使う: アイテム名と道具の種類のタグ。gt-join g2dig）・実機での見た目。

## 独自モブ（行動パックの entities/、12/6 src/game/addon_entities.rs・mobs/custom.rs）
コンポーネントを 1 つずつ動かす仕組みは作らず、よく使う値だけを型にして、今の AI の型（mobs/defs.rs の Brain）へ当てはめる。スクリプトは動かさない。

- BDS で撮って確かめたこと（自分用の BDS `/srv/bulk/work/agent-ent-bds` に Earth の 5 パック。`tools/capture-bds` に CAPTURE_ALL=165,13 を足して、同じ番号のパケットを全部残せるようにした）:
  - AvailableActorIdentifiers: バニラ 138 + 独自 558 = 696。独自は {bid "minecraft:", hasspawnegg = is_spawnable, id, rid, summonable = is_summonable}。
    rid は 257 から（パックが minecraft:player を上書きすると player も付け直し 564 になる）。並びと rid の割り振りはハッシュの順で再現できない（集合と値は同じ）。
  - SyncActorProperty: StartGame と ItemRegistry の間に、client_sync の property を持つ種類ごとに 1 つ（Earth 532 = バニラ 13 + パック 519）。
    {properties: [名前の順に int {max,min,name,type 0}・float {max,min(Float),name,type 1}・bool {name,type 2}・enum {enum,name,type 3}], type}。
    バニラの 13 個は data/vanilla/1.26.66/bds/165_SyncActorProperty.bin（並べたもの。バニラの copper_golem などは bp に無いので撮ったものを使う）。
    これまでバニラでも送っていなかった。
  - AddActor の entity properties: 番号は上の並びの位置。int・bool・enum は Integer、float は Float。値は default。
  - 見た目の値: scale(38)・幅高さ(53/54 = collision_box、scale は掛けない)・variant(2)・mark_variant(43)・skin_id(104)・custom_hit_test は 118 に {Hitboxes:[{MaxX..PivotZ}]}。
    flags: 当たり判定 48・重力 49 は physics から、fire_immune 50、can_climb 19。
  - 保存（BDS の actor の NBT）: definitions に "+<id>" と "+<足した component_group>"、properties に {名前: int は Int・bool は Byte・float は Float}。karo も同じ形で 0x32 に書く（enum は値の名前の文字列）。
- 読む値と AI の型の当てはめ（表は addon_entities.rs の先頭）: explode→Exploder・ranged_attack→Ranged・プレイヤーを狙う＋近接→Melee・hurt_by_target＋attack→仕返しだけの Melee・panic/random_stroll→Animal・どれも無い→Still（動かない）。
  can_fly か重力なしは「飛ぶ」（道を探さず 3 次元でまっすぐ）。当たり判定なしは壁を抜ける。
- 出来事: entity_spawned（/summon の出来事を渡すとその代わり）・timer・damage_sensor の on_damage・近接の on_attack。add/remove・set_property（定数と「q.property('x') < N ? q.property('x') + 1 : 0」）・sequence・randomize・trigger・filters（property）。
  Earth のパックの set_property は全部この 2 形、filters は bool_property だけだった。
- damage_sensor: 全部を止めて on_damage に出来事か filters を持つもの（Earth のハンターのモブ 460 種・gobelin など。体力はスクリプトが扱う）は、
  スクリプトを動かさないのでダメージを通す（倒せる・出来事で被弾の絵の property が進む）。on_damage の無い・空の「止める」だけのもの（ペット・ゲートなど）は止める（/kill では消える）。
  cause・damage_multiplier は見る。/damage はモブにも効くようにした（cause を渡す）。
- 組み合わせの表は def_for で 1 度だけ作って使い回す（component_groups の番号の順に重ねる）。
- スポーンエッグは mobs/ride.rs の place_item（master）が出す。独自モブも spawn で entity_spawned が起きる。
- 確かめた（12/6、Earth の 5 パック・gt-join と capture-bds）: 一覧 696 件は id・bid・hasspawnegg・summonable・rid の集合が BDS と同じ（並びと id ごとの rid だけ違う）。
  SyncActorProperty 532 個はバイトまで BDS と同じ。summon した sl_mob_218・krampus・gobelin・pet_dog・bd_gatling が出る（property・scale・幅高さ・当たりの箱）、
  近づいて殴る（sl_mob は on_attack で攻撃の property が進む → SetActorData）、プレイヤーに殴られて死にドロップ（gobelin の魔法石）、ペットは /damage で減らない、
  止めて起こし直すと property（攻撃の数え上げ）ごと戻る、スポーンエッグ（独自・バニラ）。読み込み 561 種で +1 秒ほど。
- 自然に湧く（12/6 夜）: 行動パックの spawn_rules/ を読み（上のパックが勝つ）、バニラと同じ自然湧きで湧かせる（mobs/spawn.rs の Rules::from_bp）。
  見る条件: spawns_on_surface/underground/underwater・brightness_filter・difficulty_filter・weight・herd・spawns_on_block_filter/prevented・height_filter・
  biome_filter（has_biome_tag の all_of/any_of/none_of の木）・density_limit（同じ種類を 9×9 チャンクで地上/洞窟に分けて数える）・distance_filter。population_control で上限（monster 8/16・animal 4・water_animal 5・ambient 洞窟 2）。
  Earth の 5 パックには spawn_rules が無い（試験用パックで確かめた）。
- 未: スクリプトだけで動くもの（中身は出る・見える・倒せるだけ）・move_towards_target/avoid_mob_type などそのほかの振る舞い・プレイヤーの property（minecraft:player の上書き。AddPlayer は 0 個のまま）・実機での見た目。


## 行動パックを BDS と同じに動かす（12/7〜、src/game/bp/・mobs/custom.rs・mobs/custom_ai.rs）
目標: スクリプト以外（JSON の行動パック）を BDS 1.26.66 と同じに動かす。スクリプト（ScriptAPI）は別の人。地形（feature_rules・features）は src/worldgen の人で、ここは口だけ。
軽さの決まり: JSON は起動時に Rust の型にして捨てる。filters と Molang は木にしておく（bp/filter.rs・bp/molang.rs）。毎 tick に文字列や JSON を引かない。

### 一覧（12/7 調べ。Earth の 5 パック・Mojang/bedrock-samples 1.26.60.5・microsoft/minecraft-samples と見比べ）
使われている数（Earth）: モブの部品 collision_box 1021・physics・type_family・health・damage_sensor・look_at_player 483・nearest_attackable_target 481・melee_box_attack 318・avoid_mob_type 157・move_towards_target 156・variant 90・interact 59・random_hover 40・boss 8・hurt_on_condition 11・despawn 10・rideable 3・environment_sensor 1。
filters: bool_property 1380・is_family 708・has_tag 55・has_damage 20・in_lava 11。Molang: q.property・q.last_hit_by_player・q.equipment_count・q.player_level。
ブロック: placement_direction 154・placement_filter 98・custom_components 98・tick 65・crafting_table 63・light_emission 18・friction 1。アイテム: food 4191・durability 2517・shooter 240・block_placer 81・fuel 7。
サンプル（バニラの BP）は rideable 90・environment_sensor 81・on_target_acquired 47・angry 47・transformation 21・projectile 25・spawn_entity 10・addrider 23、filters 79 種、出来事に queue_command・emit_vibration・first_valid・play_sound。

| 分類 | 12/7 より前 | 12/7 から |
|---|---|---|
| filters | property の test だけ（ほかは false） | 79 種を木に（is_family・has_tag・has_damage・in_water/lava・is_daytime・is_biome・has_equipment・distance_to_nearest_player・is_owner・is_target・actor_health・random_chance・weather・moon_phase ほか）。subject は self/other/player/target/parent/damager |
| Molang | 上の 2 形だけ | 式を全部（演算・?:・??・変数 v./t.・math.*・ループ・return）。q.* は 80 個ほど（property・is_baby・variant・health・is_on_ground・is_in_water・last_hit_by_player・time_of_day・position・all_tags・had_component_group ほか）。知らない q は 0 で、起動時に 1 度だけ名前を出す |
| 出来事 | add/remove・set_property（2 形）・sequence・randomize・trigger | + first_valid・trigger の相手（other・target・parent）・queue_command（次の tick にそのモブのコマンドとして）・emit_vibration・reset_target・set_property の Molang |
| 振る舞い | 決まった Brain に当てはめ（近接・遠隔・爆発・歩き回る・逃げる） | 優先の順に動かす（custom_ai.rs）: nearest_attackable_target（モブも狙う・filters・must_see・scan_interval）・hurt_by_target（alert_same_type）・melee(_box)_attack・ranged_attack・move_towards_target・leap_at_target・avoid_mob_type・avoid_block・panic・random_stroll/hover/fly・tempt・follow_owner/parent/mob・breed・stay_sitting・random_sit・look_at_player/target・random_look_around・flee_sun・move_to_water/land/lava・go_home・move_towards_home_restriction・move_to_block・eat_block・summon_entity・timer_flag_1〜3 |
| センサー・時間 | damage_sensor（cause・倍率）・timer | + damage_sensor の filters・environment_sensor・hurt_on_condition・target_nearby_sensor・entity_sensor・block_sensor・despawn・ageable（育つ・餌）・breathable・damage_over_time・drying_out_timer・angry・attack_cooldown・explode の fuse_lit・on_hurt/on_hurt_by_player/on_target_acquired/on_target_escape/on_death/on_friendly_anger |
| 世界とのやり取り | 人を殴る・撃つ | + モブがモブを殴る（効果も）・spawn_entity・summon_entity・addrider・transformation・projectile（独自の飛び道具が飛んで当たる・刺さる・爆発・効果）・boss（ボスバー）・area_attack・mob_effect・繁殖（breedable）・eat_block |
| 触る | なし（スポーンエッグだけ） | interact（filters・use_item・spawn_items・cooldown）・tameable・healable・ageable の餌・breedable・座る |
| アニメーション | 読まない | 行動パックの animation_controllers と animations の timeline（/コマンド・@s 出来事・Molang）。scripts.animate・initialize・pre_animation |
| function | <ワールド>/behavior_packs と設定の functions | + 使っている行動パック（KARO_BP_DIRS 側）の functions・tick.json（毎 tick） |
| ブロック | 壊す時間・明るさ・当たり・loot・置き換え・炎 ほか | + placement_filter（置けるか・支えが合わなくなると壊れる）・trait の状態を全部（cardinal・corner_and_cardinal・block_face・vertical_half）・y_rotation_offset（bp/block.rs）・friction（モブの体の動きに滑り。人はクライアント側）・redstone_conductivity・古い形（geometry の無いブロック）・destroy_time |
| アイテム | 最大数・耐久・攻撃・防具・食べ物・置くブロック | + throwable/projectile（独自の飛び道具を投げる）・shooter（引いた長さで強さ・弾を探して 1 つ使う）・cooldown（category ごと）・entity_placer（use_on）・fuel・digger（バニラのブロックのタグの表で判定。壊す時間とチート対策の見積もり）・enchantable（slot・value）・repairable（金床の材料）（bp/item.rs） |
| そのほか | レシピ（形あり・形なし・かまど）・spawn_rules・loot_tables・trading | + 醸造（brewing_mix は 3 種類の瓶に広げる・brewing_container）・鍛冶台（smithing_transform・smithing_trim）を CraftingData と醸造台・鍛冶台の表へ。+ dialogue（/dialogue・npc を触ると開く・ボタンのコマンド）・cameras のプリセット（CameraPresets と /camera set）。feature_rules は worldgen の人 |

試験（12/7）:
- gt-join bpx（試験用パック tools/gt-join/testdata/bppack。14 件すべて OK）: is_family で別のモブを狙って殴り倒す・on_target_acquired の queue_command・timer → sequence の has_tag・
  set_property の Molang → アニメーションコントローラーの移り変わり → on_entry の /say・interact・spawn_entity・tick.json・transformation・独自の飛び道具を撃って当てる（damage_sensor の has_damage projectile）。
- Mojang のサンプル（microsoft/minecraft-samples の行動パック 19 個、/srv/bulk/work/addon-samples）: 読み込みで止まらない・独自モブ 49 種すべて summon で出る（gt-join bpsamples）。動かさない部品は minecraft:attack_damage・is_dyeable の 2 つ。
  ブロック 5 個（custom_features の example:*）は geometry と material_instances の無い古い形で、今の読み込みが飛ばす（BDS は読む。未）。
- 回帰: reg.sh の写し（ポート 39751）で surv・mob とも master と同じ（パニックなし）。
- 12/7 夜 ブロック・アイテム・醸造/鍛冶台（gt-join bpx に 18 件足して 32 件すべて OK）: 投げる・cooldown の間は投げられない・shooter を引いて放す（弾が減る）・
  entity_placer（use_on に無い土には置かない）・placement_filter（石には置けない・土に置ける・支えの土を壊すと壊れる）・y_rotation_offset 180・fuel でかまどが点く・
  CraftingData に醸造 3（瓶 3 種類）+1・鍛冶台 1、バニラの醸造 210 件はそのまま。ポーションの種類の番号は BDS のバニラの行動パック 70 件と CraftingData 210 件で照らした（大文字の "Thick" もある）。
  digger の tags（minecraft:is_pickaxe_item_destructible など）は、12/7 時点では効く道具で代用していた（12/8 に BDS のタグの表へ）。
- Earth の 5 パック: 読み込み・summon（sl_mob_218・gobelin・krampus・pet_dog・bd_gatling を 8 体ずつ）・動かさない部品なし。
- 重さ（KARO_MOB_STATS、Earth のモブ 40 体、同じ機で続けて測った）: 前（master）1 tick 平均 284〜578µs（5 回の平均 469µs・1 体 11.7µs）、後 293〜495µs（平均 385µs・1 体 9.6µs）。damage_sensor を直したあとの版でもう一度: 246〜316µs（平均 280µs・1 体 7.0µs）。
  機の負荷（load 20 超・HDD が混む）で揺れが大きく、差は揺れの中。perf では custom_ai の think・world_tick はそれぞれ 1.3〜1.5%（多いのは体の動き move_box と地形の読み）。
  軽くするためにしたこと: filters の is_family（other）から「相手の family」を読み込みのときに抜き出し、相手を探す前に絞る（人だけを狙うモブはモブを見ない）。ボスバーは近くに人がいなければ作らない。

- 12/8 タグ・古い形・friction・回路・乗り物・dialogue・cameras（gt-join bpx に 16 件足して 48 件すべて OK）:
  - タグの表: BDS 1.26.66 に @minecraft/server で BlockPermutation.getTags() を全ブロックぶん出させるパック（tools/bds-block-tags/pack）を入れて取った data/vanilla/1.26.66/block_tags.txt（1049 行）。digger と placement_filter の tags は include_str! の表で引く（起動時に rid の表へ）。
  - 古い形: 手元の BDS（wt-addon-bds、MemoryMax 3G・stop で止めた）に古い形のブロックを入れて確かめた。geometry・material_instances の無いブロックは読む。
    format_version < 1.21.30 でどちらも無いと redstone_conductivity {redstoneConductor:1, allowsWireToStepDown:1} を足す。geometry/unit_cube は 1.19.40 未満、collision_box/entity_collision は 1.19.50 未満だと BDS は読まない（karo も読まない）。destroy_time は destructible_by_mining として送る。
  - friction: 滑りは 1−friction（氷 0.02・青氷 0.011・スライム 0.2・ふつう 0.4）。モブは地面の上で 滑り×0.91 の減り方と、歩く力に (0.546/滑り)^3（bp/block.rs slip の rid の表、起動後 1 度だけ作る）。試験では殴って飛ばした距離が石 2.92・friction 0.02 で 4.10（ノックバックの多くは宙なので差は 1.4 倍。閾値は 1.25 倍。BDS の距離とは比べていない）。
  - redstone_conductivity: 独自ブロックの redstoneConductor で回路の通す/通さないを決める（redstone/kind.rs）。
  - 乗り物: 独自モブは乗っても振り落とさない・input_ground_controlled は鞍や手なずけなしで前へ進める（mobs/ride.rs）。
  - dialogue: 行動パックの dialogue/*.json を読む。/dialogue open|change・npc（minecraft:npc）を触ると NpcDialogue を送り、ボタン（NpcRequest）でコマンドをその NPC として流す（@initiator は押した人）。action の JSON の形は BDS と照らしていない。
  - cameras: cameras/presets/*.json を BDS と同じバイト列（BDS から撮った CameraPresets と単体試験で比べる、bp/camera.rs）でバニラの 6 個のあとに足す。知らないキー・horizontal/vertical_rotation_limit があると BDS はそのプリセットを捨てるので karo も捨てる。

- 12/8 夜 BDS を撮って合わせた（手元の BDS 1.26.66 wt-addon-bds・MemoryMax 3G・stop。gt-join bpcap で BDS と karo に同じ手順を流して CAP 行を比べる。試験のワールドは wt-addon-bds/worlds/bpcap1。gt-join bpx に 12 件足して 60 件すべて OK・bpgear は 19〜22 だけ）:
  - dialogue の action の JSON: ボタン（mode 0）→ 開いたとき（mode 2）→ 閉じたとき（mode 1）の順。text はコマンドごとに "\n" を付けてつなぐ・cmd_ver 42・type 1（BDS と同じ文字列を単体試験で比べる）。クリエイティブの人が触っても開かない（BDS は送らなかった）。画面を開いていない人の NpcRequest も、その NPC の今の場面なら通す。
  - friction の飛んだ距離（/damage … entity_attack entity <人> で 1 回殴る）: BDS 石 2.06・friction 0.02 で 4.10・氷 4.10 → karo 石 2.92 だったのを、摩擦を「動く前に地面にいたか」で決める（Java の travel と同じ。殴られた最初の tick は地面の摩擦）ように直した。/damage に殴った相手の位置からのノックバックを付けた（BDS にはある）。
  - 乗り物: AddActor の属性を BDS の順・値で（health・movement・underwater_movement 0.02・lava_movement 0.02・absorption・luck・horse.jump_strength（ある時だけ）・friction_modifier・bounciness・air_drag_modifier）。印 CanWalk（22）・KeyboardControlled（44）・PowerJump（45）・ContainerPrivate（54）。乗っている間の動きはクライアントがこの属性で決める（BDS は乗った試験のクライアントを動かさなかったので、速さとジャンプの値は属性で合わせた）。can_power_jump の無い独自モブは溜めずにすぐ跳ぶ。
  - navigation の値（mobs/path.rs の Opts）: avoid_damage_blocks・avoid_sun（昼）・avoid_water・can_path_over_water・can_swim/is_amphibious・can_jump（false なら段を登らない）・can_path_over_lava/can_walk_in_lava・avoid_portals・blocks_to_avoid・can_open_doors（村人と同じく通る前に開ける）・can_break_doors（mobs/door_break.rs のゾンビと同じ: むずかしい・240 tick・ひびと音）。BDS では試験のモブが歩かなかったので、BDS とは比べていない。
  - equipment: 表の物を手と防具へ（gear.rs）。死んだとき slot_drop_chance の割合（1.0 以上は殺した相手を問わない。BDS の /kill でも落ちた）、書いていない所は人に倒されたとき 8.5%。
  - shareables・pickup_items（mobs/bp_gear.rs。防具の置き場・見せ方・防御点・湧いたときの表はバニラのモブと同じ mobs/gear.rs）: BDS と同じく、持ち物のあるモブは拾った物を持ち物へ（良い剣でも手は替えない）・shareables に無い物は拾わない・private の持ち物は死んでも落とさない。持ち物の無いモブは priority の良い物を手/防具へ付け替え、外した物を落とす。
  - 取引: trade_table・economy_trade_table の独自モブに触ると UpdateTrade（表の段の need も使う）。BDS は試験のクライアントには取引の画面を送らなかったので、形は村人と同じものを使っている。
  - /loot spawn … loot "<名前>" で、どのモブも使っていないパックの loot_tables も引ける（BDS と同じ）。

- 12/8 夜 数えた（tools/bp-inventory.py。バニラの行動パック data/vanilla/1.26.66/bp・資源パック bedrock-samples v1.26.60.5、Earth の行動/資源パック）:
  karo が読むか・効くかは src のマッチの腕から取る（モブの部品は bp/entity.rs の READ_ONLY が「読むだけ＝効かない」）。資源パックの Molang はクライアントが計算するので数えるだけ。
  入れる前: モブの部品 203 種のうち効く 100（読むだけ 85 はほぼクライアントのもの）・振る舞い 170 種のうち 74・出来事の応答 17 のうち 13・filter 88 のうち 84・
  行動パックの query 20 のうち 17・ブロックの部品 31 のうち 22・アイテムの部品 40 のうち 26。
  Earth で使っていて効かないもの: ブロックの movable（4217）・map_color（250）・redstone_consumer（1）、アイテムの damage_absorption（4）、モブの spell_effects（2）ほか。
  バニラだけのもの: 出来事 set_home_position・drop_item・execute_event_on_home_block・stop_movement、filter was_last_hurt_by・has_damaged_equipment・home_distance・
  is_bound_to_creaking_heart、query noise・max_durability・remaining_durability、アイテム storage_item（バンドル）・kinetic_weapon・piercing_weapon ほか。

- 12/12 読むだけだったモブの部品（Earth で使うもの）を効かせた（bp/entity.rs の X、gt-join bpx 23・単体試験 parse_move_spell_player）:
  - movement.*（basic・amphibious・hover・fly・generic・skip・sway・glide・jump・dolphin）の max_turn: 歩く・飛ぶときの 1 tick に回る度（ai.rs。無いモブは今まで通り 90 度）。値の無いときの 30・「1 tick あたり」は推測（ディスクに BDS の説明が無い）。start_speed・speed_when_turning は読まない。
  - spell_effects: 部品が付いた（変わった）ときに 1 度、remove_effects を消して add_effects を足す（duration は秒。バニラ player.json の raid_omen 30＝襲撃の予感 30 秒から）。heal は即時回復。読み込み直しでもう 1 度効く（未）。
  - annotation.open_door: can_open_doors が無くても扉を開けて通る（vdoor.rs。意味は推測）。equip_item: excluded_items の物を拾わない・can_wear_armor false なら防具の置き場に付けない（bp_gear.rs。tags の Molang は読まない）。
  - minecraft:player の exhaustion_values（heal・jump・sprint_jump・mine・attack・walk・sprint・swim）と insomnia（days_until_insomnia × 24000 でファントム）をパックの値で（bp::entity::player_vals）。damage は BDS で測って疲れないので使わない（survival.rs）。
  - custom_hit_test は前から Comps で効いていた（READ_ONLY から外しただけ）。
  - 12/12 追加（運営の指示で Earth で使わないものも）:
    raid_trigger（行動パックのモブが村＝鐘の村か、ベッドと仕事場のあるチャンクに入ったら triggered_event。raid.rs）・
    player の spell_effects（村に入ったとき player.json の組の spell_effects で消す/足す。無ければ前と同じ不吉な予感→襲撃の予感 30 秒）・
    celebrate_hunt（celebration_targets に合う相手を殴り倒したら duration 秒祝う・sound_interval ごとに celebrate_sound・broadcast で半径の中の同じ種類も・終わりに on_celebration_end_event。gt-join bpx 1b）・
    group_size（20 tick ごとに半径の中で filters に合う数を数える。St.group_count。使う側は BDS の組み込みの判断で、ディスクに無いので未）・
    game_event_movement_tracking（1 ブロック動くごとに振動。地上 emit_move・水 emit_swim・宙 emit_flap。既定 true/true/false と距離 1 は推測。部品の無いモブは今まで通り出さない）。
  - 読むだけのまま: conditional_bandwidth_optimization・is_hidden_when_invisible（送る量・見た目でクライアントが決める）・item_slot_to_bone_name（資源パックの geo の Molang）・
    block_climber・player.*（人の動きと属性の既定はクライアントと survival.rs。値はバニラと同じ）・
    push_through（バニラに使う例が無く、意味がディスクで確かめられない。推測で作ると Earth の bd_* の当たりが変わるので入れない）。
    minecraft:piglin などバニラの上書きは karo の組み込みで動くので、その上書きの celebrate_hunt・group_size は効かない（組み込みのピグリンの祝いは未）。
- 12/12 残りの振る舞い・出来事・filter（mobs/custom_ai/extra.rs）:
  bp-inventory.py が goal_of の腕しか見ず、先に渡す entity_move.rs（MoveKind）・entity/life.rs（Life）の腕を「読むだけ」と数えていたのを直した（fight は goal_of の腕）。直したあと振る舞い 170 種のうち効かないのは 23 → 下で 6 つ減らして 17。
  足したもの: charge_held_item（クロスボウを持ち相手がいると止まって溜める。CHARGING 43 → CHARGED 27・quick_charge を見る。ranged_attack は溜まっているときだけ撃つ。Earth の piglin）・
  send_event（event_choices・filters・weight・cast_duration・sequence の base_delay で相手へ出来事・cooldown_time）・scared（雷雨で止まる・SCARED 68）・take_block（chance・xz/y_range・blocks・mobGriefing。裏で動く）・
  move_indoors/outdoors（空が見えない所/見える所へ。timeout_cooldown）。出来事 set_home_position・stop_movement（stop_horizontal/vertical_movement は推測）・drop_item（slot）。
  filter was_last_hurt_by・has_damaged_equipment（domain hand/armor/any）・home_distance・is_bound_to_creaking_heart（独自モブは常に false）。
  12/12 夜 運営「Earth で使わない物も動くように」で残りも入れた（mobs/custom_ai/extra2.rs・ride.rs・vdoor.rs・mod.rs）: run_around_like_crazy（乗ると暴れる・temper）・
  use_kinetic_weapon（槍の kinetic_weapon の数は data/vanilla/1.26.66/bp/items/*_spear.json）・jump_to_block・hide（鐘）・open_door/restrict_open_door（夜は開けない）・
  pet_sleep_with_owner・random_search_and_dig・skeleton_horse_trap・wither_random_attack_pos_goal・dragon* 7 つ、出来事 execute_event_on_home_block（家のブロックへ送るだけ。
  心臓の音・粒は未確認で出さない）、query noise（種 2345 の Simplex。推測）。charge_held_item は shooter の charge_on_draw の独自アイテムも溜め、items と弾が合うかを見る。
  JSON に無い数（ドラゴンの回る速さ・確率・時間、槍の傷の式、骨の馬の罠の中身、ウィザーの撃つ間隔）は推測。振る舞い 170 種のうち効かないものは 0。
  BDS と動きを比べていない（gt-join の試験は足していない。cargo test の読み込みの試験だけ）。
- 12/12 バニラの BP にあって効かなかったモブの部品を独自モブにも（bp/entity.rs の X・mobs/more.rs・ambient.rs・mod.rs・custom_ai.rs・addon_entities.rs。単体試験 parse_vanilla_parts）:
  mob_effect_immunity・freezing_immune（効果を受けない）・freezing_vulnerable（凍えの傷 5 倍。バニラはブレイズ・マグマキューブ・ストライダー）・transient（保存しない）・
  ambient_sound_interval（metadata 108〜110。event_names は q.is_baby・q.head_is_in_water だけ）・attack_damage（attack が無いときの傷）・
  friction_modifier・bounciness・air_drag_modifier・lava_movement（AddActor の属性の値）・water_movement の drag_factor（水の中の横の減り）・
  scheduler（最短〜最長の秒ごとに filters の通る最初の出来事。くり返しは推測）・teleport（エンダーマンの跳び方を ai::random_tp に共通化。水・遠い相手・決まった間・
  light/dark の確率は明るさの代わりに昼夜で＝推測）・pushable_by_entity（重なったモブ・人から 0.05 で押される。presets の filters は読まない）。
  12/13: equippable（interact の equip_item_slot で手の物を着ける。鞍は Saddled、ほかは体の物 decor。on_equip を起こす。外すとき on_unequip は未）・
  can_stand_on_powder_snow（粉雪に落ちたら上に乗せる）・offspring と breedable の baby_type（独自モブの子の種類。前は親と同じ種類だった）・
  rail_movement（トロッコと同じにレールを走る。max_speed は読まない）・rail_sensor（アクティベーターレールで on_activate/on_deactivate）。
  12/13 続き: dash_action（乗って跳ぶキーで飛び出す。オウムガイと同じ式 横×速さ/20）・boostable（乗っている間に手の物を使うと duration の間 speed_multiplier 倍・耐久を damage 減らし壊れたら replace_item）・
  rail_movement の max_speed（cart.rs の 1 tick の上限）・trade_resupply（付いたときに取引を補充）・giveable（物を渡すと on_give・cooldown）・
  bribeable（物を受け取って覚えるだけ。イルカの宝の案内が無いので使い道なし・ハートは推測）・
  genetics（main・hidden の 2 値。湧いたとき範囲から選び、子は親 a/b から 1 つずつ・mutation_rate。main/hidden/both_allele に合う最初の birth_event。KaroGenes で保存。
  受け継ぎ方の細部は推測）。on_unequip は未（karo に鞍・体の物を外す操作が無い。ハサミで鞍を外すのはバニラも未実装）。
  12/13 その 3: trust（繁殖させた人・trusting で懐いた人を信じて defend_trusted_target で守る。KaroTrusted で保存）・trusting（trust_items を probability で）・
  anger_level（人ごと。vibration_listener のモブは 16 以内の振動で default_annoyingness/投げ物は projectile の値・殴られたら threshold+boost（ウォーデンの 100 に合わせた推測）・
  interval ごとに 1 下がる・threshold 以上を狙う・下がったら外す・on_increase_sounds は「>= N」の条件だけ読む・nuisance_filter は人には通るとして見ない・q.anger_level）・
  heartbeat（interval の Molang 秒ごとに heartbeat の音）・is_collidable（ほかのモブがこの上に立ち横はぶつかる: physics.rs の SOLIDS。人はクライアントが決めるので未）。
  12/13 その 4: pushable_by_block = ピストンがエンティティ（バニラ・独自モブ・落ちている物・人）を押す（redstone/mod.rs の shove）。BDS 1.26.70.3 で測った:
  動き始めの tick に進み 0.5・次の tick に 1.0 のところへ体の箱の後ろの端をそろえる（牛 1.5→1.95→2.45・物 →1.625→2.125・人 →1.8→2.3・上向きも同じ）。
  村人（pushable だけ）・NPC（どちらも無い）も押された → 止めるのは is_pushable_by_piston: false だけ（推測）。縮むとき頭の前の物は戻らない。
  人には本人へ自分の MoveActorAbsolute（BDS と同じ）。引かれるブロックの先の物を押す・スライムで跳ねる・押されて壁に挟まる時は BDS と比べていない。
  KDS で同じ並びを流して牛・人・NPC・上向き・粘着は BDS と同じ数字。ずれ: 村人は BDS 1.745→2.245（幅 0.49 相当）・KDS は幅 0.6 で 1.8→2.3（理由は未調査）。
  ピストンの頭（piston_arm_collision）に当たりの箱が無く、上に乗った牛が頭を抜けて落ちていたので板と棒の箱を足した（items.rs arm_boxes。形は推測）。
  friction_modifier・bounciness の体の動きは硫黄キューブ（more2.rs）と同じ式で、BDS とは比べていない（推測）。air_drag はサーバーの動きに入れていない。
  12/13 その 5（運営「名前だけで済ませず Earth で使っていなくても実装」）: READ_ONLY の残り 45 個を bp/entity/parts.rs へ移して動かした
  （mobs/bp_parts.rs = metadata・体の動き・傷、custom_ai/parts.rs = tick で動くもの、単体試験 parse_readonly_parts）。
  - BDS 1.26.70.3 で全モブを summon して AddActor を撮った（mobmeta.py。/srv/bulk/work/bdsro/meta-bds.log）。クライアントのものに見えた部品の多くは
    BDS が印・値を送っていた: is_hidden_when_invisible → FlagsTwo 89・renders_when_invisible → 119・body_rotation_blocked → 118・
    body_rotation_always_follows_head → 124・rotation_axis_aligned → 120・rotation_locked_to_vehicle → 126・uses_legacy_friction → 127・
    out_of_control → 96、movement_sound_distance_offset → 124 番（ストライダー 0.6・ウォーデン 0.55）、strength → 75/76（ラマ 2/5）、
    fall_damage → 111、interact_text → 100。独自モブは部品から、バニラのモブは撮った表（bp_parts.rs の VANILLA。127 は部品の無い牛などにも立つ）で送る。
    annotation.open_door → DoorOpener 81・annotation.break_door → DoorBreaker 79（難しさが足りる時）・is_collidable → 121 も足した。
  - 体の動き: push_through（押される強さ×(1−値)。Java Beta の entityCollisionReduction と同じ扱い＝推測。Earth の bd_* 10 個は値 1 で押されなくなる）・
    variable_max_auto_step（段差。乗られている時 controlled・can_jump false の時 jump_prevented）・uses_uniform_air_drag（宙の横の減りを 0.98＝推測）・
    block_climber（はしご・ツタ・足場で登る・落ちる速さ 0.15 まで＝人の値）・クモの巣/粉雪/スイートベリーで遅くなる（Java の makeStuckInBlock の値。
    前は KDS のモブは遅くならなかった）と block_movement_slowdown_immunity（バニラはクモ・洞窟グモ=巣・フロストバイト=粉雪・キツネ/ハチ=ベリー）。
    body_rotation_* は体の向きそのものも止める・頭に合わせる・90 度にそろえる。
  - 傷・戦い: fall_damage（落ちる傷の倍）・apply_knockback_rules（このモブが殴った人の飛び方。filter の無い組か最初の組＝推測。モブ→モブは未）・
    is_hidden_when_invisible（透明化した相手を見つける距離 ×0.7×防具の割合・最低 0.1。Java の getVisibilityPercent。人は player.json の部品）。
  - 道: preferred_path（ブロックごとの費用・jump_cost・max_fall_blocks を A* に足す。単位は推測）・annotation.break_door（break_time・min_difficulty で扉を壊す）。
  - tick: on_wake（SLEEPING が消えた時）・default_look_angle・grows_crop（Java のハチと同じ 1/30≒0.03・10 回。作物の growth を 1 段）・
    peek（Java のシュルカー: 1/40 で 20〜60 tick 開く・相手がいれば開いたまま）・trail（雪だるまの雪・硫黄キューブの凍った氷。circle・offset・
    placement_conditions・place_only_on_block_position_change）・flocking（まとまる・離れる・同じ向き。力の大きさは推測）・
    suspect_tracking（振動の所へ見に行く）・rotation_locked_to_vehicle（乗り物と同じ向き）・item_hopper（ホッパー付きトロッコと同じ hopper_tick）・
    hide（behavior.hide は minecraft:hide がある時だけ＝推測）。
  - 触る: sittable（座る/立つで sit_event・stand_event）・spawn_egg_interaction（同じ種類の卵で子供）・not_pickable_from_inside（体の中の人からは触れない）。
  - そのほか: can_join_raid（襲撃の中心から 96 以内の、襲撃に属さないモブが加わる。Java の Raider.aiStep。バニラの襲撃者 5 種も）・
    can_stand_on_brittle_ice（もろい氷を割らない）・underwater_mount_breathing（乗った人が溺れない。バニラのオウムガイも）・
    dimension_bound（別の次元への /tp で次元を移らない＝推測。KDS のモブはもともとゲートを通らない）・luck（AddActor の属性の値）・
    strength（inventory の additional_slots_per_strength × 強さを持ち物に足す）・conditional_bandwidth_optimization（default_values の距離より
    遠い間は max_dropped_ticks まで動きを送らない。既定 0 = 今まで通り。conditional_values は読まない）・
    entity_armor_equipment_slot_mapping（その防具の場所への /replaceitem を体の防具として着せる＝推測）・
    player.saturation/level/experience（はじめの値と上限。exhaustion は上限を今まで通り 5、はじめの値だけ）。
  - 残したもの（READ_ONLY・理由はコードに 1 行）: free_camera_controlled（乗った人のクライアントが動かす）・balloonable（風船のアイテムが無い）。
  - BDS と動きを比べたのは AddActor の印と値だけ。体の動き・道・作物・群れ・襲撃への参加は BDS と比べていない。
  - 確かめた: このブランチの KDS で同じ summon を流し（/srv/bulk/work/bdsro/meta-kds.log）、FlagsTwo の 89・118・119・124・126・127 と 124 番は
    比べた 92 種すべてで BDS と同じ。違いはバニラのラマ・行商人のラマの Strength（BDS は 1〜3 の乱数・上限 5 を送る。KDS のバニラのラマは強さを持たない＝未）。
    独自モブ（行動パック）の印は単体試験だけで、独自モブを BDS で撮ってはいない。

まだ（BDS と違うところ）: 乗り物・navigation・取引は BDS の動きと直接は比べていない（上の通り BDS が試験のクライアントに動きを見せなかった）。


## 動物・取引・乗る（12/6 夜、src/game/mobs/life.rs・trade.rs・ride.rs）
表は BDS の entities/*.json と trading/economy_trades/*.json から（tools/mobs-from-bp.py が mobs.json の breed・baby・tempt・ride・tame・trades と trade_tables に入れる）。
butcher・cleric・stone_mason の表は BDS では MCB という二進の形で読めないので、Wiki の Bedrock の値で代えた。

- 繁殖: 大人に breed_items → 恋（フラグ 7・ハートの ActorEvent 21、30 秒）→ 8 ブロック以内の相手へ歩き、2 ブロックで子（親は 5 分休み・経験値 1〜7）。馬×ロバ→ラバ。
  飼い慣らしが要るもの（馬・オオカミ・猫・ラマ）は飼い慣らしてから。
- 子供: フラグ 11・scale（38）・幅と高さも小さく。ageable の duration 秒で大人（ActorEvent 76）。feed_items で残りの growth（既定 10%）早まる。親に付いて行く。保存 IsBaby・Age。
- 誘う: tempt の物を持った人（10 ブロック）へ付いて行く（フラグ 6）。
- 触る: ハサミ（毛・刈った羊は草で戻る）・バケツ（牛・ムーシュルーム・ヤギ → 牛乳）・ボウル（ムーシュルーム → きのこシチュー）・染料（羊の色）・名札（名前・消えない）・リード（付いて来る・10 ブロックで切れる。柵は未）・鞍・骨（オオカミを飼い慣らす）。
- 取引: 村人は湧いたとき職業をひとつ（Variant）。触ると表から段ごとに選んで Offers を作り（保存）、UpdateTrade（窓の種類 15）。
  ItemStackRequest の CraftRecipe（番号 = netId = 1000000+番号）＋ Consume（取引の入れ物 47/48 = UI の 4/5）で通す。使った回数・村人の経験（段 0/10/70/150/250）・経験値 3〜6・閉じたら材料を戻す。
  12/6 夜（mobs/villager.rs）: 職業は BDS の出来事どおり（/summon は 13 職業＋ニート、spawn_from_village は無職 90%/ニート 10%、spawn_farmer・become_<職業> など）。
  無職は半径 12・高さ ±4 の、ほかの村人が使っていない仕事場のブロックで職業に就く（堆肥箱→農民・書見台→司書など 13 種）。仕事場が壊れると、取引していなければ無職へ。
  補充: 仕事場があり働く時間（2000〜9000）に 5 分ごと。補充で需要が変わり値段が上下（Java と同じ式）。村の英雄・治療（ゾンビ村人に弱体化＋金のリンゴ → 80〜200 秒で村人）で値段が下がる。
  クライアントへは値段を付けた数（demand 0）を送り、確かめも同じ数で。保存は元の値段と demand（BDS の Offers の形）と KaroJobSite・KaroCured。
  12/7（mobs/vlife.rs・gt-join vlife）: 村人の暮らし。予定は BDS の scheduler（職業あり 0〜8000 働く・8000〜10000 鐘に集まる・11000〜12000 家・12000〜 眠る、無職は 2000〜13000 歩き回る）。
  家のベッドと仕事場は spots.rs（palette で見つけた POI の一覧）から 48 ブロック以内の空いた物を選ぶ（毎 tick 世界を読まない）。夜はベッドへ歩いて横になる（FlagsTwo の 76・BedPosition 28）・朝・殴られたら起きる。
  農民は仕事場のまわり ±8 を 10 秒に 1 回だけ read_box で見て、育ちきった作物を取って植え直す・空いた耕地に植える（mobgriefing のとき）。小麦 3 つでパン。
  落ちている食べ物（パン・ニンジン・ジャガイモ・ビートルート、農民は種と小麦も）を 8 ブロック以内なら取りに行く。食べ物 12 点と空いたベッドで、8 以内の相手と恋 → 子供（entity_born）。
  噂（Java の重み）: 殴る −25（小さい悪評）・村人を倒すと見ていた村人に大きい悪評・取引で良い評判。値段 = 元 − 評判×倍率。鐘のまわりで噂と余った食べ物を分ける。20 分ごとに薄れる。
  逃げている村人が 10 以内に 3 体以上で、16 以内にいなければアイアンゴーレム（30 秒に 1 回まで）。保存は KaroHome・KaroFood・KaroGossip。
  取引の品: BDS の trading 表の enchant_with_levels（enchant.rs）・enchant_book_for_trading（宝のエンチャントは値段 2 倍・64 まで）・exploration_map（maps.rs。印の種類の品から 1 つ）。
  未: 探検家の地図の行き先（構造物の場所が分からないので村人を中心にした地図）。12/7（gt-join g2mob）: 村人が木の扉を開けて通り、離れたら閉める（mobs/vdoor.rs）・アイアンゴーレムが近くの敵（クリーパー以外）と襲撃者を殴る・村人を殴った人を 30 秒狙う・村人のそばで花を差し出す（ActorEvent 19/20。mobs/golem.rs）。（旗の取引・鐘ごとの村は下の「小さな差を埋めた」）
- 乗る: SetActorLink（1 = 操る人）・乗った人のフラグ 2 と席（56。席 = rideable の seat + 1.22）・ボートは向きの固定（57/58）。降りる = しゃがむ / Interact 3。
  クライアントが乗り物の MoveActorAbsolute を送るか自分の位置を動かせばそれに合わせ（実機）、送らなければ MoveVector でサーバーが動かす（試験）。
  ブタ・ストライダーは鞍＋棒、馬は飼い慣らして鞍（野生は乗ると暴れて、気性の確率で懐く）。ボート（水を前へ 0.3/tick）・トロッコ（レールの向きにまっすぐ）・スポーンエッグ。
  12/6 夜: 馬の跳ぶ（AddActor に minecraft:horse.jump_strength。サーバーが動かすときは跳ぶキーをためた tick で Java の式）・ボートの 2 人目（後ろの席・SetActorLink 2・操る人が降りると繰り上がる）・
  持ち物（しゃがんで触る: チェスト付きボート 27 = 窓 34、馬 2・チェスト付きロバ/ラバ/ラマ 16 = 窓 12。HorseEquip の 0 番が鞍。ChestItems・Chested で保存。死ぬと落とす）・/summon の minecraft:on_tame。
  12/7: トロッコ（src/game/mobs/cart.rs）: レールの形 0〜9（まっすぐ・坂・曲がり角）の線に乗せて Java の moveAlongTrack と同じ速さの式で動かす
  （坂は下りへ 1/128・高さの差 ×0.05、空 0.96/乗っている 0.997 で遅くなる、1 tick 0.4 まで）。パワードレール（電気あり +0.06・止まっていれば壁と反対へ押す／なし 半分にして止める）・
  ディテクターレール（トロッコが乗っている間 rail_data_bit = 信号 15。redstone の感圧板の仕組みにトロッコだけを数える Plate::Detector）・
  アクティベーターレール（乗っている人を降ろす・ホッパー付きを止める・TNT 付きに火 80 tick）。途切れたら外れてふつうの体の動き、壁なら止まる。
  トロッコどうしは速さを入れ替える・速いトロッコはモブを押しのける・人が当たると押される。
  付き: チェスト（27・窓 10）・ホッパー（5・窓 11。上の入れ物/落ちている物を吸い、レールの下のホッパーへ渡す）・TNT（爆発・火・落下・雷・アクティベーター）・コマンドブロック（置けるだけ）。
  置く: 各トロッコのアイテムをレールに（坂は高さを合わせる）。壊すとそのアイテムと中身。表は mobs.json に 4 種を足した（tools/mobs-from-bp.py も）。
  動かすのは動いている・乗っている・近くに人・導火線・ホッパーの番のものだけ（止まっているものは 20 tick に 1 度見る）。
  馬の鎧（持ち物の 1 番か、持って触る。MobArmorEquipment の体・防御点でダメージを減らす）・ラマのじゅうたん（持って触る・KaroDecor）。
  確かめた（gt-join cart・cart2・harmor）: 壁から押し出されて走る→坂を上る→曲がる→ディテクターの上で止まりランプが点く、チェスト付きの出し入れ・壊すと落ちる・起こし直しても中身が残る、
  ホッパー付きがチェストから吸ってホッパーへ渡す、TNT 付きがアクティベーターで火がつき爆発、馬の鎧・ラマのじゅうたんが見える。
  未（実機で確かめていない）: 実機での乗り心地・実機のトロッコの見た目（高さのずれ・坂の傾き）・実機の馬の画面の並び・ラマの強さ・ラマのじゅうたんの画面・コマンドブロック付きのコマンド・ホッパーのブロックがトロッコから吸う。

## 釣り・額縁・銅の錆び（12/7）
- 釣り（mobs/fishing.rs）: 釣り竿で浮き minecraft:fishing_hook（メタデータ 5 = 持ち主）を投げる（速さ 0.6・重さ 0.03・空気 0.92 倍）。水で浮かび、地面で止まり、生き物に当たると付く。
  待ち 100〜600 tick（入れ食い 1 段 −100、雨の空の下 1/4 で 2 倍・空が見えないと 1/2 で止まる）→ 寄る 20〜80 → かかる 20〜40 tick（ActorEvent 13・11・14、浮きが沈む・しぶき）。Java の FishingHook と同じ流れ。
  かかっている間に巻くと gameplay/fishing（ジャングルは jungle_fishing）を宝釣りの幸運で振る（entry の quality × 幸運で重みを変える）→ 物が持ち主へ飛ぶ・経験値 1〜6・耐久 1。生き物に付いていれば引き寄せて耐久 5、地面なら 2。
  持ち替え・竿が無い・32 ブロックより離れる・死ぬ・次元が変わると消える。浮きがある間だけ動かす。
  ドロップ表に set_damage・enchant_with_levels（enchant.rs の enchant_with_levels）・古い名前の読み替え（fish→cod・clownfish→tropical_fish・waterlily→lily_pad・dye 0/3→ink_sac/cocoa_beans）を足した。
- 額縁（blocks/mod.rs の frame_*）: frame・glow_frame。ブロックエンティティは BDS と同じ ItemFrame/GlowItemFrame・Item・ItemRotation（度の Float）・ItemDropChance（Earth の写しで確かめた形）。
  右クリックで 1 つ入れる・入っていれば 45 度回す。叩く（壊し始め 0・クリエイティブの 13）と物を落とす（クリエイティブは消すだけ）、物が無ければふつうに壊れる。支えが無くなると額縁と中身が落ちる。地図なら item_frame_map_bit。
- 銅（ticking/copper.rs）: ランダム tick で 64/1125 → まわり（マンハッタン 4）の錆びの数で 1 段（Java/dragonfly と同じ式）。ブロック・切り込み・階段・ハーフ・ドア（上下そろえる）・トラップドア・電球・格子・模様・鎖・鉄格子・ランタン・避雷針（1064 状態）。
  斧で 1 段削る（2032）・蝋を取る（2031）、ハニカムで蝋（2030）。斧の耐久 1・ハニカム 1 個。雷で当たった銅は錆びていない段へ、まわりを 3〜5 回歩いて 1 段ずつ削る。
- 試験（gt-join）: fish 5/5（かかって釣れる×3・かかる前は何も無し・持ち替え・32 離れる・ブタを引いて耐久 5）、frame 8/8（置く・入れる・回す・叩く・壊す・輝く額縁の支え・クリエイティブ・保存）、copper 6/6。単体試験 fishing_loot・copper names。
- 未: 実機での見た目（浮きの糸・かかる絵・額縁の回り方）・開けた水の判定（統合版には無い）・幸運の効果（統合版には無い）。

## ベッド・襲撃・角笛（12/7、src/game/sleep.rs・mobs/raid.rs）
- ベッド: 地上で触ると出現地点（tile.bed.respawnSet・SetSpawnPosition。保存は BDS と同じ SpawnBlockPositionX/Y/Z・SpawnDimension、/spawnpoint とは新しいほうが効く）。
  夜（晴れ 12542〜23459・雨 12010〜23991・雷はいつでも）で横 8・縦 5 に敵がいなければ眠る（tile.bed.noSleep / notSafe / occupied / tooFar）。
  眠る姿は PlayerFlags（26）= 2・BedPosition（28）、occupied_bit。playerssleepingpercentage（Earth の写しは 70）% 以上が 5 秒眠ると時刻を次の 0 へ・雨をやめる。
  起きる: StopSleeping（PlayerAction 6）・殴られた・朝・ベッドが壊れた → Animate 3。ネザー・エンドでは爆発（強さ 5、respawnblocksexplode。Earth の写しは false）。
  生き返る: ベッドのまわりの立てる所（無ければ上）→ 無い・ふさがれていれば世界の出現地点と tile.bed.notValid。
- リスポーンアンカー: グロウストーンで充填（4 まで・サバイバルは 1 つ使う）、ネザーで触ると出現地点、ほかの次元で触ると爆発。生き返るたびに 1 減る。
- 爆発はブロックの錠の外（sleep::tick）で mobs::explode。毎 tick 見るのは眠っている人だけ。
- 襲撃（raid.rs）: 不吉な予感の人が新しいチャンクへ入ったときだけ、5×5 チャンクの palette にベッドと仕事場のブロックがあるか（chunk_has_any）で村を見る。
  → 襲撃の予感 30 秒 → 波（難しさで 3/5/7、強さ 2 以上は +1。Java の表）・ボスバー（BossEvent・赤・96 ブロック。uid は見る人自身）・raid.horn。
  襲撃者はプレイヤーを狙い（今の AI）、いなければ近くの村人へ歩いて殴る。勝ち: 村の英雄（強さ-1・40 分）。負け: 始めにいた村人が全員死ぬ・40 分。
  パトロール: 10〜11 分に 1 回・夜・1/5 で 24〜48 ブロック先に 2〜5 体。隊長を倒すと不吉な瓶（強さ 0〜4）。不吉な瓶を飲むと不吉な予感（100 分）。KARO_PATROL_TICKS は試験用。
  型の手直し（defs.rs）: ラヴェジャー・ヴェックス（飛ぶ・壁を抜ける・30〜119 秒で消える）は近接、ウィッチはポーション（鈍化/毒/負傷）、エヴォーカーは牙（6）かヴェックス 3 体。
- ヤギの角笛: horn_call0〜7（meta か NBT の instrument）・7 秒待ち（ClientStartItemCooldown 176）。
- 直した前からの不具合: survival.rs の /kill（とても大きな傷）でプレイヤーが死なず体力 0 のまま残っていた（トーテムの条件の向き）。/damage … entity <プレイヤー> はモブにもプレイヤーが倒した扱い。
- 試験: gt-join bed（KARO_BED_WATCH=1 のもう一人と同時に 19 件 OK）・raid（KARO_PATROL_TICKS=100 KARO_RAID_CASTERS=1 で 11 件・KARO_RAID_DEFEAT=1 で負け 4 件）。
- 12/7: 襲撃の保存（karo-state.json の "raids"。5 秒ごと・止めるとき。起こし直したら襲撃者を raid_id でつなぎ直し、人が来るまで待つ）・隊長の頭に不吉な旗（MobArmorEquipment・banner の Type 1）。gt-join raidsave → 止める → raidback。
- 未: 実機で眠る姿・ボスバー（自分の uid に付けたもの）・角笛の待ちの表示を見る。12/7: ラヴェジャーに乗る（波 5 はピリジャー・7 以上はエヴォーカー/ヴィンディケーター。/ride でも。gt-join g2cmd）・お祝い（勝つと村人が跳ねて花火・負けると襲撃者が跳ねる。gt-join raid）・ベッド/アンカーの爆発の火（gt-join g2mob）・ファントム（眠らない 3 日で頭の上に湧く・TimeSinceRest。mobs/phantom.rs。gt-join g2mob）。（鐘は下の「小さな差を埋めた」）

## 物流（ホッパー・ドロッパー・ディスペンサー・クラフター、12/7 src/game/blocks/hopper.rs・dispense.rs・crafter.rs）
- ホッパー: 8 tick に 1 回、上の入れ物（チェスト・ラージチェスト・樽・かまどの出口・醸造台・シュルカー・ホッパー/チェスト付きトロッコ・コンポスターの骨粉）から 1 個吸い、向いた先へ 1 個渡す。
  入れ物が無ければ上 1 マスの落ちた物を拾う。かまど類は上=材料・横=燃料。赤石で toggle_bit が立つと止まる。開いている画面にも届く。
- 軽さ: 全体を見ない。ホッパーの表（チャンクごと）は置く・壊す・チャンク読み込み（palette に hopper があるサブチャンクだけ）で作る。
  動けなかったホッパーは眠り、隣のブロック・ブロックエンティティが変わるか、上に物・トロッコが来たら起きる。近くに人のいるチャンクだけ。
  ブロックエンティティはチャンクの生の並びを区切るだけ（index_block_entities）で、要る 1 つだけ読む。書くのは tick の最後に 1 回。
  測った（gt-join hopperf・KARO_HOP_STATS=1）: 2000 個が何も無いとき 0.06〜0.14 ms/tick、1000 個が流れているとき平均 1.5〜2.2 ms/tick（最大 7 ms）。
- ドロッパー: 信号の立ち上がりで中身の場所を 1 つ選び、前が入れ物なら入れ、無ければ落とす。
- ディスペンサー: 矢（効能付き）・雪玉・卵・ポーション・経験値瓶・花火・ファイヤーチャージ・水/溶岩バケツ・空バケツ（汲む）・瓶・骨粉・火打石・TNT・
  シュルカーボックス・トロッコ・ボート・防具立て・スポーンエッグ・防具（前の人・防具立て）。ほかは落とす。音・煙は LevelEvent（1000/1001/1002/2000）。
- クラフター: 信号で 3×3 の作業台レシピを 1 回作り前へ。止めた場所（disabled_slots）にはホッパーも入れない。PlayerToggleCrafterSlotRequest（306）。
- コンパレーター: 入れ物・大釜・コンポスター・ケーキ・ジュークボックス・額縁・クラフターを読む。/replaceitem block も入れた。
- 確かめた（gt-join hopper 30 項目 OK）: チェスト→ホッパー 3 段→溶鉱炉（上=材料・横=燃料）→ホッパー→チェストに鉄 3、コンパレーターでランプ、
  ドロッパーが落とした土を吸う、赤石で止まる・外すと動く、ドロッパーが前のチェストへ、ディスペンサーの各動作、空のとき 1001、クラフターで鉄塊 9。
- 12/7: ネザー・エンドでも動く（下の「次元ごとのレッドストーン・物流」）。
- 12/7: ディスペンサーのハサミ・鞍・馬の鎧（下の「小さな差を埋めた」）。
- 12/7: 光の矢は BDS 1.26.66 に無い（本体・パックとも 0 件、発光の効果も無い）。かわりに効能付きの矢（arrow_effect）: AddActor の 18（byte）に矢の aux、当たると効果の 1/8 の長さ（BDS と同じ。ストレイ 19・ボグド 26・パーチド 35 の矢も）。
  殴って跳ね返す（BDS の reflect_on_hurt: 火の玉・小さい火の玉・ドラゴンの火の玉・ラマの唾・ウィンドチャージ。stop_on_hurt: トライデント。destroy_on_hurt: シュルカーの弾。矢は何もしない）。BDS は gt-join の攻撃を火の玉に受け付けず、跳ね返りそのものは撮れていない。
  投げ物・矢・火の玉が鐘に当たると鳴る（BDS: bell.hit と BlockActorData {Ringing 1, Direction 当たった向き}。雪玉のときだけ toggle_bit が 1 になったのはまねていない）。
  ラマ: 飼われていないオオカミを 10 以内で狙い唾（40 tick ごと）・モブに唾/攻撃されたら撃ち返す（mobs/llama.rs）。
- 未: 実機での見た目と音。

## TNT の見た目・爆発の送り方（12/7、BDS 1.26.66 を gt-join tntcap で撮って合わせた）
- 実機の報告: 火をつけると一度白くなるだけで点滅・膨らみが無い、爆発の音・煙が出ない。
- BDS の形: AddActor は火なし（フラグ 48・49、導火線 55 = −1、大きさ 38 = 1、幅 0.98、92 に 127 UsesLegacyFriction）→ 同じ tick に SetActorData で火あり（フラグ 10）＋導火線 79 → 毎 tick SetActorData で 55 だけ。
  火をつけたとき LevelEvent 1005（ブロックの x+.5・y・z+.5。爆発の連鎖・/summon では無し）。
  爆発: LevelEvent 2025（data = 強さ。TNT 4・クリーパー 3）＋ LevelEventGeneric 2026（NBT: originX/Y/Z・pos{i}x/y/z・radius・size。pos は壊したブロックの 1〜3 割ほど）
  ＋ LevelSoundEvent explode（actor なし・uid −1）。壊れたブロックは UpdateSubChunkBlocks（サブチャンクごと・flags 3）。
- karo は前は AddActor に火と導火線を入れて終わり（更新なし）・LevelEvent 2026（中身なし）・音はクリーパーの explode だった。全部 BDS の形に直した（mobs/tnt.rs・mobs/mod.rs の explode）。
- gamerule（BDS で確かめた）: mobgriefing は TNT の地形破壊に効かない（false でも壊れる）。tntexplodes が false なら赤石で火がつかない（ブロックのまま）、
  爆発に巻き込まれた TNT は壊れるだけ（火がつかず落とさない）、横の火で 20 秒たっても燃えない、/summon の TNT は導火線が尽きると爆発せずに消える。
  karo は false のとき火打石・ファイヤーチャージ・火の延焼・ディスペンサー（TNT・火打石）・赤石（エンジンがブロックを消す前）・矢・連鎖のどれでも火をつけない。
  火打石と BDS のディスペンサーは BDS で撮れなかった（gt-join の使う操作を BDS が受け付けない）ので、運営の指示どおり「火がつかない」にした。
- 試験: gt-join tnt（BDS と同じ metadata・LevelEvent か、D で tntexplodes false なら赤石・火打石で火がつかないか）・hopper（false のディスペンサーは TNT を出さずに残す）。
- 大量の TNT（12/7）: 爆発の光線（1352 本）を、HashSet<[i32;3]> の代わりに箱の中の番号の表・libm の floorf の代わりに整数の切り捨て・
  ブロックの性質は直前の 1 つを覚える、に変えた（照合: 2468 回の爆発で壊すブロックの並びと乱数の状態がすべて同じ）。
  同じ tick の TNT の爆発で壊したブロックは、tick の終わりに次元・サブチャンクごとに 1 回で送る（send_boom_blocks）。
  煙と音（LevelEvent 2025・2026・explode）は同じ tick・同じチャンクで 3 個まで（乱数は送らないときも同じだけ引く）。
  手元（karonsub2、地中に 20×5×20 = 2000 個）: 本体の CPU 3.86 → 3.51 秒、1 回の処理の CPU 最大 229 ms（3 tick ぶん）→ 61 ms（3 tick ぶん）。
  BDS 1.26.66 と同じ置き方（空中の石の床に 100・500 個、赤石で着火）で受け取ったパケット（チャンク等を除く）:
  BDS 100 個 8,506 個 457 KB・500 個 35,998 個 1,772 KB／karo 100 個 4,368 個 117 KB・500 個 25,211 個 610 KB。
  BDS は MoveActorDelta・SetActorData（導火線）・AddItemActor が多い。karo の落ちた物は BDS より少ない（BDS 500 個で 706、karo 約 100）。
  試験の道具: /srv/bulk/work/agent-perf-tnt/cmp.sh・tnt.sh（gt-join の KARO_CMDS に「#mark」でそこから数え直し、KARO_PKBYTES=1 で量も出す）。
- 爆発の落とし物（12/7、BDS で確かめた）: TNT（ブロック・トロッコ）の爆発は壊したブロックが全部落ちる（離した TNT 6 個で石 73 個 → 丸石 68 個）。
  前の karo は 1/4 で、しかも drops_for を道具なしで呼んでいたので石・鉱石は何も落とさなかった（items.rs drops_explosion で道具を問わない）。
  ほかの爆発（クリーパーなど）は 1/強さ のまま（BDS のクリーパー 6 体で 23 個 → 2 個。数が少なく確かめきれていない）。
  落ちている物は爆発の傷で体力 5 が尽きると消える（ネザースターは消えない）。
- /summon tnt: BDS と同じく着火済み（導火線 80・横 0.02 のでたらめ＋上 0.2・音なし）で出る。
- 壊れるブロックの数（12/7、gt-join KARO_BLKLOG=1 で変わった位置を全部出して比べた）: 石の床の中だけを数えると BDS と karo はほぼ同じ。
  TNT 1 個: BDS 9〜10 個・karo 9〜10 個（どちらも深さ 1 の円）。100 個（5×4×5）: BDS 970・karo 921（深さごとも近い。いちばん上の段だけ BDS 400・karo 304）。
  数が違って見えたのは、BDS がもともと空気の所にも「空気にする」更新を送る（100 個で約 2,200 件）のと、床の外（ワールドが違う）の変化を数えていたため。
  空気→空気の更新は見た目が変わらないので合わせない。
- 爆発の落とし物は、1 回の爆発で同じ物を 1 つにまとめて出す（スタックの上限まで・最初に壊したブロックの所。Java の Explosion と同じ形）。
  100 個で AddItemActor 1,416 → 106（BDS は 288。BDS は床の外の土なども落としている）・全パケット 11,581 → 5,505。

## 次元ごとのレッドストーン・物流・ブロックの更新（12/7）
- world/watch.rs のレッドストーン・ホッパーの見張り（変化・読んだチャンク・日照センサー）を次元ごとに分けた（コマンドブロックは地上だけのまま。ビーコンは 12/25 に、どの次元でも見るようにした）。
- redstone/mod.rs: エンジン・読んだ写し・続きの予約（redstone.txt・redstone_nether.txt・redstone_the_end.txt）を次元ごと、部品の表は共通。
  感圧板はその次元の人・モブ・物だけ、コマンドブロックへの信号は地上だけ。ネザー・エンドの日照センサーは夜中として扱う。
- blocks/hopper.rs: ホッパーの表を次元ごと（ドロッパー・ディスペンサー・クラフターはレッドストーンから dim::enter したまま動く）。
- ネザー・エンドは、その次元に人がいなくて変化も届いていない tick は何もしない（重さ 0）。
- ブロックの更新（ticking）はもとから次元ごと。足したのは: ネザーの溶岩は 10 tick ごと・1 マスで 1 減る（遠くへ流れる）、ネザーで水を置くと蒸発（バケツ・ディスペンサー）。
- 確かめた（gt-join rsnether 13 項目 OK）: ネザーとエンドで、赤石ブロックでランプが点く/消える・赤石の粉 3 マス・チェスト→ホッパー→チェスト・信号でホッパーが止まる、地上の同じ位置のランプは点かない。
- 未: 実機・ネザーの溶岩と水の実機での見た目。

## 光とバイオーム（自然湧き、12/7 mobs/light.rs）
- ブロックの光: ブロックの表の light（たいまつ 14・溶岩/グロウストーン 15 など）から、入るブロックの diffuse（最低 1）ずつ減らして広げる。不透明は通らない（壁で遮る）。
- 空の光（地上だけ）: 列ごとに diffuse > 0 のいちばん上のブロックより上は 15、そこから横・下へ同じ規則で広がる（洞窟の入口・張り出しの下が 14, 13…）。
  時刻と雨は spawn::sky_level（夜は −11）で引く。敵はブロックの光 0・明るさ（空とブロックの大きいほう）が spawn_rules の brightness_filter（0〜7）。
- 計算するのは湧かせようとした所のサブチャンクだけ（まわり 14 マスを read_box で 1 回読む）、4096 個を覚える（2048 個まで）。
  列のいちばん上はチャンクごとに 256 列（KwfWorld::column_tops、palette で飛ばす）。ワールドの変化（edits_since）で、まわりのサブチャンク（空の光は下も全部）を捨てる。
- バイオーム: チャンクの Data3D をチャンクごとに覚えて引く（地上・ネザー）。ネザーは Data3D の無いチャンク（このサーバーの地形生成）だけ 64×64 の区画の割り当て。
- 自然湧きにハスク（砂漠）・ストレイ（凍った所）・ウィッチを足した。karo-world biomes <world> [y] でバイオームを数えられる（KARO_BIOME=番号 で場所の一覧）。
- 確かめた（gt-join light）: 夜の空中の床で、グロウストーンで明るくした側には 0 体、暗い側に 9 体（ゾンビ・クリーパー・クモ）。KARO_LIGHT_AT=-56,-1950（砂漠 Data3D 2）の床でハスクが湧く（サーバーのログ）。
  明るさの計算は 1 サブチャンク 0.6〜1.8 ms、200 tick に 1〜4 回（ほかは覚えから）。
- 12/7（mobs/slime.rs・nether_spawn.rs の end_spawn）: スライム・マグマキューブの大きさ 1/2/4（Variant・幅と高さ・体力/攻撃/ドロップ/経験値）・死ぬと 2〜4 体に分かれる・跳ぶ間隔。
  湧き: スライムチャンク（統合版の MT19937、y<40・明るさを問わない）と夜の沼（y 51〜69・月の満ち欠け）。エンドのエンダーマン（4 体ずつ・敵 16 まで）。
  エンダーマンが足の高さから上の土・草・花などを持ち上げて（CarryBlockRuntimeID 23）、ときどき置く（mobgriefing）。倒すと落とす。gt-join slime。
- 未: 実機・雷雨の明るさ・ネザーの地形生成のバイオーム・スライムチャンクの湧きを実際の洞窟で数えていない。

## 新しいモブ・スカルク・トライアルチャンバー（12/7、src/game/mobs/newmob.rs・sculk.rs・spots.rs・trial.rs）
- 値は BDS の entities/*.json・loot_tables から（ウォーデン anger 80/35/10/150、ソニックブーム 10・横 2.5 縦 0.5、ブリーズの風のチャージ 1.2/1.22・3.0/0.6 など）。
- 軽さ: 目印のブロック（センサー・シュリーカー・触媒・スポナー・保管庫・カエルの卵・スニッファーの卵・巣）は spots.rs に一覧。
  初めて近くなったチャンクだけ palette を見て（chunk_has_any → find_blocks）、あとは world/watch.rs の vib_* で置く/壊すを知る。毎 tick ワールドを探さない。
  振動（ブロックの変化・足音・投げ物・音符ブロック）はセンサーかウォーデンがいる間だけ集める。モブごとの見回りは 4〜10 tick おき。
- スカルク: センサー（8/調整済み 16、強さ 15−距離、phase 1 を 30 tick → 2 → 0、レッドストーン K::Sculk）・シュリーカー（人ごとの警告、10 秒に 1 段、
  can_summon なら暗闇 13 秒、4 段で叫び終わりにウォーデンを spawn_emerging で出す。48 以内にいれば出さない。10 分で 1 段下がる）・
  触媒（8 以内でプレイヤーが倒したモブの経験値ぶん、足元をスカルクに・bloom 1 秒）。
- ウォーデン: 出てくる 7 秒・嗅ぐ・振動/殴られたで怒る・吠える・殴る 30・ソニックブーム（壁を抜ける）・60 秒騒がれなければ潜って消える。
- ブリーズ: 相手から 4〜8 へ跳ぶ・風のチャージ（ためるフラグ 43）。落下と投げ物（風のチャージ以外）を受けない。
  風のチャージ（thrown.rs Kind::WindCharge）: プレイヤーも投げられる。破裂で押す・ドア/トラップドア/ゲート/レバーを切り替える・ブロックは壊さない。
- カエル（スライム→スライムボール・マグマキューブ→種類のフロッグライト・繁殖で水面に卵・卵→オタマジャクシ→カエル、種類はバイオーム）・
  アルマジロ（丸まる armadillo_state・ブラシで甲羅）・アレイ（同じ物を拾って好きな人か音符ブロックへ）・スニッファー（嗅いで掘る sniffer_seeds・卵）・
  ミツバチ（花→巣・honey_level・ハサミ/瓶・怒って刺す・毒）・ラクダ（飼い慣らさず鞍・2 人目は後ろの席・跳ぶキーでダッシュ 2.75 秒おき）。
- トライアルスポナー（14 以内・6＋2×(人−1) 体・同時 2＋(人−1)・片付けたら人ごとに鍵 3 : 消耗品 7・休み 30 分・不吉な予感→試練の予感で不吉）・
  保管庫（4 以内で active・鍵/不吉の鍵で 1 人 1 回、開けた人はブロックエンティティ karo_rewarded に残す・20 tick おきに出す）。
  出すモブはブロックエンティティの中のモブ名（無ければゾンビ）。
- 試験: gt-join warden（10 件）・breeze（7 件）・trial（10 件）・newmob。サーバーは KARO_NEWMOB_FAST=1（待ちを短く）。
- 未: 実機で見た目（出てくる/潜る/ソニックブームの絵・アルマジロとミツバチの property・ラクダの 2 人乗り）。
  （12/7 カエルは小さいスライム・マグマキューブだけ食べる）・ラクダの 2 人目は 2 人で試していない・オタマジャクシをバケツで・ミツバチが作物を育てる・
  トライアルスポナーの BE の設定（spawn_range など）は読まず Java の既定・不吉の波の ominous アイテム投下・保管庫の表示アイテムの回転。

## モブの歩き方（12/7、mobs/path.rs・ai.rs・mod.rs の delta_packet。運営「歩き方が変」= 通る道）
BDS 1.26.66 を手元（/srv/bulk/work/agent-mobmove-bds・平らな世界・39468）で起こし、同じ囲い（41×41・段差の列・柵の列・水たまり）に同じモブを置いて
`gt-join <addr> Cap <秒> mobcap`（MOBCAP_SCEN=wander/chase/swim・MOBCAP_BASE/LIFT）で動きのパケットを全部記録し、`tools/gt-join/mobcap-analyze.py` で軌跡を比べた。
- 違っていたこと（karo の前 → BDS）: 道が 4 方向の格子（進む向きが軸に沿う 85〜90% → 20〜40%・まっすぐさ 0.6〜0.8 → 0.9〜0.97）、
  速さが約半分（牛 0.047 → 0.086 ブロック/tick。BDS は 0.98×s²/(1−0.546) = 2.16×s²、s = movement×倍率）、うろつきの間隔と行き先、
  柵の上を道にする・壁にぶつかると跳ぶ、頭と体が同じ向き、MoveActorAbsolute を 2 tick に 1 回。
- 道（path.rs）: Java の WalkNodeEvaluator に合わせた A*（8 方向・斜めは両隣が通れて高くない時だけ・1 段登る（1.125 まで）・3 段まで落ちる・ハーフ/カーペットの上・
  柵や塀の上は通らない・費用は 3 次元の距離＋水 8・火/溶岩/サボテン/ベリーのそば 8・見込みは距離×1.5・調べる数は follow×16 を 64〜400）。
- 道の歩き方（ai.rs steer）: 点に着いたとみなす幅は体の幅から（Java の maxDistanceToWaypoint）・通り過ぎたら角を切る（扉や危ない所のそばは切らない）・
  道の終わりで止まる・向きは 1 tick 90 度まで回して向いた方へ加速（地面 0.98s²・空中/水中 0.98s×0.02）・次の点が高くすぐ近くなら跳ぶ・100 tick で s²×25 動けなければやめる。
- うろつき: 止まっている間 1 tick に 1/120・横 10 縦 7 の 10 候補（固い所は上へ出す・下が立てる所・水/柵の上を除く・動物は草の上を好む）。逃げる: 着いたら次（横 5 縦 4）。
  追いかけ: 4〜10 tick（16/32 より遠いと +5/+10）ごとに道を探し直す・2 ブロック以内で同じ高さならまっすぐ。goal だけ決めるもの（繁殖・親・ゴーレム）も道を探す。
- 向き: 体（yaw）は進む向き、頭（head_yaw）は見る所へ 1 tick 10 度（上下 40 度）・体から ±75 度まで、止まると頭が落ち着いて 10 tick 後に体がそろう（Java の LookControl/BodyRotationControl）。
  見回し: 1/50 で近く（動物 6・ほか 8）の人を 2〜4 秒、止まっている時だけ適当な向きを 1〜2 秒。
- 水の生き物は swim.rs・飛ぶモブ（ハチ・アレイ・オウム・コウモリ・ハッピーガスト）は fly.rs・心臓から出たクリーキングは heart.rs（式と根拠は各ファイルの頭）。
- 送り方: MoveActorDelta（111・BDS と同じ形: 変わった位置/向きだけ・地面の印・補う tick 数。向きだけなら 0）を毎 tick。32 ブロックより遠いモブは 2 tick に 1 回。
  テレポート・乗り物は今までどおり MoveActorAbsolute。帯域は 9 体の囲いで BDS 1.5 KB/s・karo 前 0.86 → 後 BDS と同程度（約 2 倍）。
- 泳ぐ: 水を嫌うモブも水の中にいる間は水の中を通る道で岸へ向かい、水の中で岸にぶつかると 0.3 で上がる（前は道が無く水たまりから出られなかった。BDS は 10〜20 秒で岸へ上がる）。
- gt-join は MoveActorDelta をそれまでの位置に重ねて MoveActorAbsolute に直してから各試験へ渡す。
- 結果（囲い・180 秒）: 速さは BDS と同じ（牛/羊 0.086・豚/鶏 0.135・村人 0.19・ゾンビ 0.114）・格子沿い 15〜30%・まっすぐさ 0.9〜0.97・1 回 6〜11 ブロック。
  BDS で決まらなかったこと: 囲いの BDS のゾンビは柵越し 18 ブロックの人を狙わなかった（耐性の効果を付けた人を狙わない？未確認）ので、追いかけの道は karo だけで見た（段差を跳び、柵の列の端を回る）。
  未: 村人の vlife の予定の歩き方・泳ぎ方の細かい差・クモの壁登り・実機での見た目。
- 12/7 続き（mobcap に spider・village・chaseopen を足し、死んだら生き返る・効果なしでも撮れるようにした。モブのパケットの大きさを場面ごとに記録）:
  - クモ（ai.rs steer・defs.rs・mod.rs）: Java の WallClimberNavigation のように、道が行き先まで届かなくても道の終わりからまっすぐ向かって壁を登る
    （前は穴から出られなかった）。洞窟グモ（family cavespider）もクモと同じに。登る速さを 1 tick 0.2（4 m/s。BDS と同じ。前は重力を引いて 2.4 m/s）。
    深さ 3 の穴から出るまで: BDS 1.6〜18 秒・karo 2〜6 秒。
  - 泳ぐ（mod.rs・ai.rs・path.rs）: 浮くのは足から水面まで 0.6 より深い間だけ（体の下 0.6 を沈めて浮く。BDS 0.4〜0.7・前の karo は体ごと水の上）。
    水面に浮いている時は下の水のブロックから道を探す。水面の上は立つ所にしない（Java と同じく水の点へ落とす。前は岸に上がってから水面の上を戻る道になり、岸で行ったり来たりした）。
    岸に上がるまで（12 回ずつ）: BDS 5.7〜31 秒（中央 15.5）・karo 7.8〜37.7 秒（中央 23.5。直す前は 4.8〜47）。
    残る差: 水に入ってすぐ動き出すまでが BDS より長い（BDS 豚・鶏 0.3〜0.6 秒・牛・羊 5〜9 秒、karo 3〜29 秒）。理由は確かめていない（モブどうしの押し合いが無い？・うろつきの選び直し？）。
  - 村人（villager.rs）: 仕事場を探す広さを 12 → 48（高さ ±16。Java の AcquirePoi と同じ。BDS は 20 ブロック先の堆肥箱を取った）。
    結果（2 体・ベッド 2・堆肥箱・鐘、時刻を止めて 2000/4000/8500/11200/12500 を 40 秒ずつ）: 仕事場を取って仕事の時間はそばにいる・集まる時間は鐘・寝る時間はベッドで寝る、は BDS と同じ。
    違い: 家へ帰る時間（11200）に karo はすぐベッドの横へ行くが、BDS は鐘のあたりをうろついたまま寝る時間に帰る。集まる時の鐘からの距離が karo 1.7〜2.4・BDS 3〜12（karo は寄りすぎ）。農民の仕事場からの距離 karo 8・BDS 1〜6。直していない。
    setblock bed は BDS では頭まで 2 マス置くが、karo は足の 1 マスだけ（ベッドの POI にならない）。直していない（試験は頭も置く）。
  - 帯域（囲いに 9 体・90 秒、MoveActorDelta など見え方のパケットの圧縮前の大きさ）: BDS 1.85 KB/s・karo 1.79 KB/s（Delta 1 個 約 21 バイト、1 体 毎秒 BDS 7.8・karo 8.6 個）。
    1 体あたり約 200 バイト/秒。200 人が各 50 体見えるとすると 200×50×200 = 約 2 MB/秒（16 Mbps）の圧縮前。圧縮後は測っていない。
  - 追いかけの道（BDS、耐性なし）: BDS のゾンビは gt-join の人をほとんど狙わなかった（12 体中 1 体だけ）。その 1 体は 45 度の格子の道を進み、5 ブロックほどからまっすぐ向かった。karo と並べるには足りない。

## 小さな差を埋めた（12/7、dispense.rs・blocks/mod.rs の額縁・maps.rs・mobs/bell.rs・trade.rs・villager.rs）
- ディスペンサー: ハサミ（前のブロックに体が重なる羊などを刈る・耐久 1。刈れる物がいなければ失敗の音 1001 で耐久はそのまま）・
  鞍（ブタ・ストライダー・飼い慣らした馬など。付けられなければ落とす）・馬の鎧（飼い慣らした馬だけ。野生なら落とす）。
  触ったときと同じ処理を life.rs の shear・saddle、ride.rs の put_body にまとめて使う。モブを探すのは信号が入ったときだけ。
- 額縁の地図: 回すと 90 度ずつ（ほかの物は 45 度ずつのまま）。クライアントが額縁の地図を MapInfoRequest で頼めば、手に持っていなくても全体を返す（前から）。
  BDS から来たワールドの地図（globals.kwg の map_<id>）は、知らない番号を頼まれたときに 1 度だけ別スレッドで maps/ へ写し、頼んだ人へ送り直す。
  BDS の回り方は確かめられなかった（自分の BDS に gt-join で入ったが、物を使う操作を BDS が受け付けず額縁に入れられなかった）。
- 鐘（mobs/bell.rs）: 触る・赤石の信号で鳴る（bell.hit・BlockActorData の Bell {Ringing 1, Direction, Ticks 0}）。
  32 以内の村人は 30 秒、家のベッド（無ければ近くのベッド）へ逃げ込む（BDS の behavior.hide duration 30・poi bed）。
  鳴らしたときに 48 以内に襲撃者がいれば、40 tick 後に 48 以内の襲撃者を 60 tick 光らせる（Java の数）。統合版には発光が無いので、5 tick ごとに minecraft:glow_particle を体のまわりに出す。
  鳴った鐘はキューにためてモブの tick で 1 度だけ見る（鳴っていない間は何もしない）。
- 鐘ごとの村（bell.rs の village_at）: ベッドと仕事場は 48（高さ ±16）以内のいちばん近い鐘の村。範囲は鐘と POI の箱を横 32・縦 12 広げたもの（この広げ幅は BDS で確かめていない）。
  襲撃はこの村の中で始まり、中心は鐘。鐘の無い村は前と同じ palette の見方。
- 村人の種類（MarkVariant）: 湧いた所のバイオームのタグで決める（villager_v2.json の並び: 砂漠/メサ 1・ジャングル 2・サバンナ 3・寒い（海以外）/凍った 4・沼/マングローブ 5・タイガ/山（寒くない）6）。
  メタデータ 43 で送り（服）、保存は MarkVariant。治したゾンビ村人は種類を引き継ぐ。
- 旗の取引: 地図製作者の 4 段目の旗は choice の is_mark_variant で色が決まる。合わない品は飛ばして select 個そろえる（前は飛ばした分だけ取引が減っていた）。
- 試験（gt-join）: dispx 12/12・framemap 7/7・mapimport 1/1（globals に map_-77 を足した写し）・bell 8/8（サーバーのログに「鐘 … の村」・襲撃の中心が鐘）・bannertrade 5/5（KARO_TRADE_EXP=150）。
  単体試験: bell village_per_bell・trade cartographer_banners_by_mark・villager mark_by_biome_tags。
- ホッパーの試験（gt-join hopper）が、まれに「空のバケツ → 水を汲む」で落ちていた: 汲んだ所へ、まわりへ流れ出ていた水が引く途中でいったん流れ込み、
  300 ms 後の 1 回の testforblock air と重なると落ちる（サーバーの水はそのあと引いて空気になる）。試験を「水バケツに戻る」と「空気になるまで待つ」に分けた。
- 襲撃の試験（gt-join raid）も時々落ちていた（試験の待ち方）: ① ウィッチ・エヴォーカーの 9 秒で試験の人が死ぬと、あとの /effect bad_omen が効かず襲撃の確認が全部落ちる → 耐性 IV を付ける。
  ② パトロールは村の 5×5 チャンク内に湧かないので、試験の村のそばでは半分ほど見送られる。15 秒（3 回）では全部見送られることがあった → 30 秒待つ。
  回帰の村人（villager）は KARO_CURE_TICKS=40 KARO_RESTOCK_TICKS=100・90 秒で回す（補充の確認に要る）。
- 未: 実機で見る（鐘の揺れ・光の粒・村人の服・額縁の地図の向き）・投げ物で鐘を鳴らす・鐘の村の範囲を BDS で確かめる。（maps/ の地図の書き戻しは 12/7「BDS へ戻す」で済み）

## Java 版の入口（12/7、src/java・data/java/26.3・tools/java-data.py・tools/java-bot）
- 版: Java 版 26.3（protocol 777・データ版 5023）。server.jar（26.3、sha1 33680f5f…）の中のクラス（難読化なし）を javap でデータとして読み、パケットの番号と並びを決めた。minecraft-data の 26.3 PR（#1345）の protocol.json とも突き合わせた（違い: LoginFinished の sessionId を足した・Login/Respawn のゲームモードは varint と OPTIONAL_VAR_INT・看板の書き換えは 4 行のあとに SignTextSlot（varint）。光のマスクは ByteBufCodecs.BIT_SET＝BitSet.toByteArray を長さつきで＝PR の ByteArray が正しい）。
- 確かめ方: `tools/java-check`（server.jar 26.3 の本物の StreamCodec で、`KARO_JAVA_DUMP=<ファイル>` に書き出した clientbound のパケットを 1 つずつ decode し、読み残し・例外を出す。クライアントと同じ道でレジストリ・タグ・物の部品を作る）。新しく送る種類は必ずこれに通す。
- 仕組み: 統合版のパケットを変換しない。Java の人も `Session`（接続番号は 1<<62 から）としてゲームに入り、入力は Session の値と出来事（Event）へ、出力はゲームの状態（位置・体・持ち物・ワールドの変化 edits_since・モブ・落ちている物・ほかの人）から Java の形で作る。Java の人の箱に積まれた統合版のパケットは、表示に要るもの（Text・CommandOutput・SetTitle・BossEvent・スコアボード・MobEffect・ContainerSetData・BlockActorData・OpenSign・ModalFormRequest・CloseForm）だけ読んで Java の形にし、ほかは捨てる。
- 起こし方: `KARO_JAVA_PORT=<TCP>` のときだけ（無ければ何も起こさない・スレッドも作らない）。`KARO_JAVA_OFFLINE=1` で認証なし（試験用）。既定は Mojang の hasJoined で確かめる（暗号化 AES-128-CFB8・RSA 1024）。`KARO_JAVA_SESSION_URL` で確かめる先を変えられる（試験用）。
- 表: `tools/java-data.py <server.jar> <GeyserMC/mappings> <Geyser の VanillaEntities.java のある所> <minecraft-data pc/26.3> data/java/26.3`。ブロック（Java の状態 35723 → 統合版の状態。GeyserMC/mappings の blocks.nbt、MIT）・アイテム・エンティティ・バイオーム・レジストリ・タグ・パケット番号。Geyser の表の名前は "minecraft:" を省いていることがあるので付けて引く（3,824 状態）。表で当たらない統合版の状態は規則で当てる（水・溶岩の深さ 8〜15・同じ名前の候補のうち性質の一致の多いもの・deny/allow/border_block/frame）。`KARO_JAVA_AUDIT=1` で起動時にワールド全体を数えて、石に落ちる状態を多い順に出す（kwf-test: 直す前 1,159,783 → 4,916。残りは表に無い番号＝アドオンの独自ブロック）。
- 名前（12/7 運営）: ゲームの中では人を ID で持つ（統合版 XUID・Java は `java-<UUID の 16 進>`。保存・権限・allowlist はこの ID）。名前で探す所（コマンドの対象・/tell・name=）は表示名。紐づけていない Java の人の表示名は頭に印（`KARO_JAVA_PREFIX`、既定 "."）+ Java の名前（例 `.Steve`）。同じ表示名か同じ ID の人がもう入っていたら、後から来た人を「同じ名前（…）の人がもう入っています」で断る。
  - "." を既定にした根拠: Xbox の gamertag の文字の表（Microsoft Learn「UTF-8 character ranges for modern gamertags」）で U+0028–002F は「予約: プレイヤーは gamertag に使えない（システムが入れることはある）」。統合版の人が "." で始まる名前を自分で付けることはない。
- 接続: 1 人 1 スレッドで読む（ハンドシェイク・状態・ログイン・設定まではそのスレッド）＋ 書き出し 1 スレッド（まとめて圧縮・暗号化）。チャンクは 2 本のスレッドで Java の形に作り、圧縮済みを使い回す（同じチャンクを何人に送っても作るのは 1 回。ワールドが変わったら捨てる）。
- 統合版でできること・Java でできるか（12/7。確かめ方: tools/java-bot/test.js の試験名・java-check。「未確認」は試していない）

| 分類 | 項目 | Java | 確かめ |
|---|---|---|---|
| 入る | ping・ログイン・設定・ワールドに入る・オンライン認証 | できる | ping/join・online.sh・java-check |
| 入る | 自分とほかの Java の人の肌（hasJoined の textures） | できる | online.sh（value・signature が player_info に入る）・実機は未確認 |
| 入る | 統合版の人の肌を Java へ・Java の肌を統合版へ | 作ってある（src/java/skins.rs: 統合版→Java は GeyserMC Global API で署名つき textures・Java→統合版は hasJoined の PNG を 64x64 に。KARO_SKINS=0 で止める）・実機は未確認 | — |
| 世界 | チャンク・光・バイオーム | できる | chunks・java-check |
| 世界 | バニラのブロックの見た目（石に落ちない） | できる（アドオンの独自ブロックを除く） | blocks・KARO_JAVA_AUDIT |
| 世界 | アドオンの独自ブロック・アイテム | できる（Java の RP: 独自ブロックは rpack.rs apply_blocks・独自アイテムは近いバニラ＋item_model。JAVA-PARITY.md の B1・I1） | — |
| 世界 | 時間 | できる | java-check（set_time） |
| 世界 | 天気 | できる（12/9 mineflayer: /weather thunder で雨・雷の強さ 1.0） | wxbed.js |
| 動く | 歩く・走る・跳ぶ・泳ぐ・落ちる | 歩く・走る・走り跳び・跳ぶ・泳ぐはできる（12/9 mineflayer: 2 秒で 8.6/11.5/14.7 マス・水の中で前と上・チート対策に戻されない） | move・run.js |
| 動く | 次元の移動 | できる（12/9 mineflayer: /execute in nether run tp で the_nether に出る） | misc.js |
| ブロック | 壊す・置く | できる | break |
| ブロック | 看板の文字（見る・書く） | できる | win・java-check |
| ブロック | ドア・トラップドア・ボタン・レバーを使う | できる（ドア・レバー） | use |
| ブロック | ベッド | できる（12/9 mineflayer: 夜に眠る → 全員眠ると朝・起きる ANIMATE 0 を自分にも送る） | wxbed.js |
| 窓 | チェスト・ラージチェスト・樽・シュルカー・ホッパー | できる | （前の試験） |
| 窓 | かまど・溶鉱炉・燻製器（進みの矢印・炎） | できる | win・java-check |
| 窓 | 醸造台・発射装置・ドロッパー | 開く（12/9 mineflayer: brewing_stand・generic_3x3）・中身の操作は未確認 | — |
| 窓 | 作業台・持ち物の 2×2 のクラフト | できる | win |
| 窓 | 金床・砥石・機織り機・石切台・鍛冶台・エンチャント台・地図製作台・ビーコン | できる（金床・砥石・エンチャント台・鍛冶台・機織り機・石切台。石切台のレシピは UPDATE_RECIPES で 276 件）・地図製作台とビーコンは作った・未確認。統合版と同じ ItemStackRequest を作って Session::run_requests に通す（src/java/station.rs） | stations・java-check |
| 窓 | 村人との取引 | できる（merchant_offers・SELECT_TRADE で材料を入れる・取ると統合版の取引の要求を通す。紙 24→エメラルド 1 で確認） | trade・java-check |
| 持ち物 | 持ち物の操作（クリック・シフト・数字キー・ドラッグ・ダブルクリック・落とす） | できる | （前の試験） |
| 持ち物 | クリエイティブの持ち物 | できる | （前の試験） |
| 持ち物 | 物の部品（エンチャント・名前・傷み・本のエンチャント） | できる（26.3 の DataComponents の番号: damage 3・custom_name 6・enchantments 13・stored_enchantments 45。src/java/comp.rs） | stations・trade・java-check |
| 戦い | 殴る・殴られる・死ぬ・リスポーン | できる（殴られるは未確認）。12/7: 同じ次元で生き返っても RESPAWN を送る（Java は来るまで死んだ画面のまま）・死んだ画面に自分の death.* の文 | use |
| 戦い | 弓・クロスボウ・トライデント・投げ物 | 見える（矢・トライデント・火の玉・雪玉など・花火・TNT を ADD_ENTITY。向きは arrows.rs の arrow_rot の符号を返す。src/java/shot.rs）。撃つ・投げるは統合版と同じ処理。クロスボウの込めた見た目（charged_projectiles）・ポーションの色はまだ | shoot |
| 使う | 食べる・飲む・ポーション | できる（食べる。Java は食べ終わりの合図が無いので、サーバーが使う時間で食べさせる） | use |
| 使う | 乗る（馬・ボート・トロッコ・ブタ） | ブタ・ボートの乗る/降りるはできる。トロッコは乗る/降りる・前を押して動く（12/9 mineflayer で、見ている向きに沿ったレールを 1 秒に約 1.3 マス）もできる（触って乗る・SET_PASSENGERS・MOVE_VEHICLE → VehicleMove・しゃがんで降りる・前後左右 → MoveVector。乗っている間の MOVE_PLAYER の位置は使わない。src/java/ride.rs）。馬は未確認 | ride |
| 使う | 釣り | できる（12/9 mineflayer: 投げる→かかる→巻く→鱈を拾う。かかったら泡と釣りの粒 6 個ずつ＝Java のサーバーと同じ合図。投げた本人をいつも浮きの見ている人に入れる） | fish.js |
| 話す | チャット・コマンド（/tp・セレクター・名前） | できる | move・names |
| 話す | コマンドの補完 | できる（統合版の AvailableCommands → brigadier の木。対象・大きい列挙・動的な列挙は ask_server で人の名前・アイテムなど。独自コマンドも。src/java/cmds.rs） | complete・java-check |
| 話す | 統合版だけの翻訳キー（entity.x.name・commands.*・アドオンの独自キー） | できる（Java に無いキーはサーバーで文字に。言語は locale。src/java/lang.rs・data/java/26.3/bedrock_lang.tsv.gz） | lang |
| 入る | スペクテイター（壁を抜ける） | できる（自分の一覧のゲームモードも送る） | spectator |
| 表示 | タイトル・サブタイトル・アクションバー・時間 | できる | display・java-check |
| 表示 | スコアボード（サイドバー・一覧・名前の下） | できる | display・java-check |
| 表示 | 効果のアイコン | できる | display・java-check |
| 表示 | ボスバー | できる（12/9 mineflayer: ウィザーのボスバーを 1 回出して割合を更新。統合版が送り直す「出す」は Java では更新にする） | misc.js |
| 表示 | 音・粒 | できる（src/java/fx.rs。12/9 mineflayer: playsound・particle が届く） | wxbed.js |
| 見る | ほかの人・モブ・落ちている物・装備 | できる | see |
| 見る | モブの見た目（種類ごとの性質・赤ちゃん・色など） | 一部 | — |
| アドオン | フォーム（ActionForm・ModalForm・CustomForm） | できる（26.x の show_dialog: ボタン→multi_action・はい/いいえ→confirmation・入力→confirmation と inputs。返事は custom_click_action。src/java/form.rs） | forms（FORMS=1 で試験用パック）・java-check |
| 管理 | 本体の入れ替え（SIGUSR1）で切れる理由を出す | できる | usr1.sh |

- 未（後の段階）: 統合版のアカウントとの紐づけ（案: 統合版で `/link java` → 6 桁 → Java で `/link <数字>`。紐づけたら Java の人は統合版の XUID・表示名・持ち物を使う）・入口（karo-gate）での引き継ぎ（案: gate が Java の TCP も持ち、本体の入れ替え中は Java の接続を gate が保ち、新しい本体へ Session の写しと一緒に渡す。今は止めると Java の人は切れる）・肌（Java の肌を統合版へ・統合版の肌を Java へ）・看板やチェストの中身などブロックエンティティ・かまど等の窓・乗り物・投げ物・音・粒・天気・タイトル・ボスバー・スコアボード。

## ScriptAPI（12/7〜、src/script。ブランチ scriptapi-phase1）
JS は QuickJS（rquickjs 0.15）で動かし、API の中身は Rust。重いところは測ってから Rust へ寄せる。
**KARO_SCRIPTS=1 のときだけ動く**（「守ること」の通り、通信は既定ですべて止める）。パックが無ければ JS の仕組みは起こさない。

置き場:
- `src/script/mod.rs` — 仕組み（パックを探す・モジュールの読み込み・tick で system.run 系と Promise を進める・イベントを JS へ・保存・未実装の記録・止める見張り）。差し込みは main.rs・players.rs・session.rs（ModalFormResponse）・commands.rs（/scriptevent と独自コマンド）に数行だけ。
- `src/script/host/*.rs` — JS から呼ぶ Rust（`N.*`）。API ごとに 1 ファイル、登録の表は `host/mod.rs` の `PARTS`。
- `src/script/js/api/*.js` — API の形に合わせる JS の層。API ごとに 1 ファイル、つなぐ順の表は `mod.rs` の `JS_PARTS`（1 つの関数の中へつなぐので、ほかの部品の名前はそのまま見える）。`KARO_SCRIPT_JS_DIR=src/script/js/api` で作り直さずに試せる。
- `src/script/js/api.json` — ディスク上の index.d.ts から作った名前の表（`tools/scriptapi-survey/api-data.mjs`）。作っていない名前はここから「未実装」の代わりを置き、呼ばれたら「未実装: 名前」を 1 回だけ書いて回数を数える（`KARO_SCRIPT_MISSING_DUMP=<ファイル>` で終わるときに書き出す）。
- `src/script/store.rs`（動的プロパティ、ワールドの `script/dynamic_properties.json`）・`src/script/net.rs`（http。許した宛先だけ）。
- 作っていない名前の一覧: `docs/scriptapi-missing.md`（`node tools/scriptapi-survey/missing-list.mjs --md` で作り直す。1.26.70 で比べるときは d.ts の置き場（`/srv/bulk/work/sapi-dts` の展開を `server`・`server-ui`… の名前で並べたフォルダ）を引数に渡す。サーバーを起こさず js/api を node で動かして api.json と比べる。受け持ち 1/2 に分けてある）。
- 手で書いた missing（12/13、ブランチ sapi-missing）: 残りは `event:` の 1 つだけ（entityUpgrade・soundCompleted・virtualContainerClose/ItemChange・worldClockOnRestart。理由は 99-hooks.js の 1 行）。
  - SoundInstance の fade・seekTo・setPitch・setVolume・pause・resume・stop: playSound・playMusic が PlaySound に Handle（= SoundInstance.id）を付け、ClientboundUpdateSoundData（348、1.26.30 から。形は gophertunnel）で動かす。Player.playSound・playMusic・world.playMusic はコマンドを通さず PlaySound を直接送る。
  - server-net の packetSend は**送る直前に before で呼び、cancel で送らない**（main.rs の送る前 → script::packet_send → host/world1.rs の pk_filter。同じ中身の配りは 1 件にまとめ recipients に並べる。1 tick 512 件まで）。前の「tick の終わりに読むだけ」はやめた。入室の途中（InGame 前）の送りは呼ばない。
  - PacketId の表（host/world1.rs の PACKET_IDS）に 1.26.70 の d.ts の残り 22 個（89・176・348〜367）を足し、d.ts の PacketId は全部ある。
  - EntityAttributeComponent.setCurrentValue の親は属性の id で書く（子 7 つは前から自分の書き方）。Block.getComponent の知らない id は BDS と同じく undefined（未実装に数えない）。
- 受け持ち 1 のワールド側（12/7、`host/world1.rs`・`host/blockcomp.rs`・`js/api/63-world1.js`・`85-gametest.js`・`99-world1-ev.js`）: ブロックのタグ・光・水浸し・地図の色・ブロックのコンポーネント 9 種・BlockStates・構造物の編集と保存・ルートテーブル（Rust の表を振る。pools の中身は出さない）・GameRules・独自ブロックのコンポーネント（onTick・onRandomTick・踏む・触る・壊す・置く。onRedstoneUpdate・onBlockStateChange はまだ）・イベント 9 つ（gameRuleChange・weatherChange 前後・blockExplode・pistonActivate・pressurePlatePop・targetBlockHit・tripWireTrip・watchdogTerminate）・server-gametest（`/scriptevent gametest:run|runall|runset|list`。SimulatedPlayer は無い）・server-admin の dedicatedServer。試験は `gt-join … sw1`（`KaroScriptW1`、18 項目。run.sh の world は w1）。`KARO_SCRIPT_PROF=1` で N.* とイベントの時間を 1200 tick ごとに書く（`js/api/99-prof.js`）。
- 調べた表: `docs/scriptapi-usage.md`（748 種・25,380 回。作り直しは `tools/scriptapi-survey/`）。
- 試験: `gt-join … script`（試験用パック `tools/gt-join/script-pack/KaroScriptTest`、28 項目）・`script2`（起こし直して保存が残る）・`earth`（Earth の 5 パック）。偽の Core は `tools/gt-join/script-pack/fake-core.py`。
- A/B（イベント・エンティティ、src/script/events.rs）: after は JSON で積んで tick の終わりに、before は FRAME（players::process の頭で置く）を借りてその場で呼び「読むだけ」（書く関数は BDS と同じ例外、文字・フォームは次の tick）で cancel・damage・爆発のブロックを返す。購読の無いイベントは Rust が JSON も作らない（SUBS のビット）。JS の中から起きた傷・消すなど（入れ子）では before は呼ばない。モブの tick の中の before からはモブの一覧が空に見える。Entity の印（isOnGround など）は `N.ef(rid, 番号)` で数だけ返す（Earth の 1 tick 平均 1.3〜1.8 → 0.5〜1.0 ms）。試験は `gt-join … scriptab`（`KaroScriptAB`、33 項目。run.sh の world は ab）。
- 残りのイベント（events.rs の末尾、k::PLATE〜C_CLOSE）: buttonPush・leverAction（blocks/mod.rs）、pressurePlatePush（redstone/mod.rs。強さが上がった板と、その上の人・モブ・物）、entityHitBlock（session.rs の PlayerAction 0。クリエイティブは 13 だけのとき）、projectileHitEntity/Block（mobs/arrows.rs。矢・火の玉・トライデント。矢・投げた物・釣りの浮きは `Ent::Proj`（commands.rs）として Entity・@e・getEntities から触れる。mobs/arrows.rs の `ProjView`・`proj_*`。spawnEntity("minecraft:arrow") は止まった矢を出し、ProjectileComponent.owner の読み書き・shoot で飛ぶ。矢が当たる傷には damagingProjectile が付く。消えた飛び道具の動的プロパティは捨て、entityRemove を出す）、entityItemPickup の before（止められる）/after・entityItemDrop（entities.rs・players.rs）、playerInventoryItemChange（script::tick の初めに main の 36 枠を前の tick と比べる。購読しているときだけ。ignoreQuantityChange・allowedSlots・inventoryType で絞る）、playerCraftRecipe・entityTamed（d.ts に無いが MakeCountry が使う。StationCtx.crafted・mobs の life.rs/ride.rs）、blockContainerOpened/Closed（blocks/mod.rs）。Player.nameTag の書き込みはほかの人へ名札だけの SetActorData を送り、入り直し・出し直しの人へは送り直す（自分には見えない。BDS と同じ）。`world.primitiveShapesManager` は maxShapes 0 の空（浮かぶ文字はまだ描かない）。
- さらに itemStopUse（survival.rs の release）・playerCursorItemGrab/Release（inventory.rs の Take/Place/Swap でカーソルが絡むもの、StationCtx.cursor）・playerEmote（session.rs の Emote。ほかの人へ見せるのはまだ）・server-net の packetReceive（受けたその場で before。cancel でそのパケットを捨てる。名前の表は events.rs の PACKET_NAMES と host/world1.rs の PACKET_IDS）。
- JS の Entity の覚え（entCache）は 1 分ごとに、もういないもの（プレイヤー以外）を捨てる（拾われた物・消えた矢を覚え続けない）。
- 試験: `gt-join … scriptev`（`KaroScriptEV`、26 項目。run.sh の world は ev）。ボタン・レバー・叩く・入れ物の開閉・感圧板・拾う（before/after）・落とす・カーソル・クラフト・飼い慣らし・エモート・packetReceive・スクリプトの矢（owner・shoot・動的プロパティ・remove）・牛に当てる矢（projectileHitEntity・damagingProjectile）・弓（itemStopUse・projectileHitBlock）を実際に起こす。`KARO_SECOND=evwatch` で 2 人目（Watcher）を入れ、名札があとから入った人にも・書き直しても見えるかを見る（2 項目）。
  回し方: `tools/gt-join/script-pack/run.sh <秒> <script|script2|earth> <script|earth|keep>`（W・R・SRC で場所を変える。R に server.properties と偽の `config/default/variables.json`、earth は R/development_behavior_packs に Earth のパックのビルド済みの写し）。
  環境: `KARO_SCRIPTS=1 KARO_BP_DIRS=tools/gt-join/script-pack KARO_SCRIPT_NET_ALLOW=127.0.0.1:<偽の Core> KARO_SCRIPT_HTTP_TO=http://127.0.0.1:<偽の Core> KARO_SCRIPT_STATS=1`（`=full` で JS のヒープも数える。重い）。

分けて並べるとき（担当ごとに host/ と js/api/ の同じ名前のファイルを持つ。表 2 か所に 1 行ずつ足すだけでぶつからない）:
| 担当 | ファイル | 中身 |
|---|---|---|
| A イベント | mod.rs の `EMITTED`・`Ev`、js/api/99-hooks.js、差し込み先（blocks・combat・mobs など） | entityDie/Hurt/HitEntity・itemUse・playerInteractWith*・playerBreak/PlaceBlock・entitySpawn/Remove/Load・buttonPush など（Rust の出来事 → `__karo_emit`） |
| B エンティティ | host/entity.rs・js/api/10-entity.js | Entity/Player の残り（getComponent の種類・effects・velocity・applyDamage・kill・nameTag 書き・getViewDirection・camera・inputInfo など） |
| C 持ち物・アイテム | host/inventory.rs・js/api/20-inventory.js | ItemStack の残り（enchantable・durability・canPlaceOn・getComponent）・Container の残り・equippable |
| D 次元・ブロック | host/block.rs・js/api/40-dimension.js | Block/Permutation・BlockTypes・setBlockPermutation・getBlockFromRay・spawnParticle/playSound・structureManager |
| E 通信・管理 | host/net.rs・host/admin.rs・js/api/81-net.js・82-admin.js | WebSocket（websocket.connect、許した宛先だけ）・http の残り・asyncPlayerJoin・transferPlayer |
| F UI・コマンド | host/ui.rs・js/api/80-ui.js・70-commands.js | フォームの残り（divider・header・label の新しい形・closeAllForms）・独自コマンドの引数の型（位置・セレクター・列挙） |
仕組み（mod.rs・00-base.js・90-modules.js）は 1 人が持つ。ほかの担当は触らず、要る物は頼む。

ScriptAPI のメモリ（12/7 測った。Earth の 5 パック、`KARO_SCRIPT_STATS=full`）:
- プロセスの RSS は 666〜680MB。スクリプトなしだと 105MB。JS のヒープは 455MB（使用 328MB・オブジェクト 185 万個）。
- パックごとの JS: earthtp 60MB・MakeCountry 156MB・karoearth 146MB・KaroHallow 46MB・KaroCosmetics 47MB。
- 関数のバイトコードと元の文字列は合わせて 12MB しかない。元の文字列を除いたバイトコードで読む方法を試したが、減らなかった（取りやめた）。
- rquickjs の rust-alloc（mimalloc）も変わらなかった（取りやめた）。
- 大きいのは、アドオンが読み込みのときに作るデータ。5 つのバンドルすべてに `../localization/catalog/all.js`（3.9MB）と `primitive-text.js`（0.9MB）が同じものとして入っており、それぞれ createLocalizer で Map にする。KaroHallow と KaroCosmetics の 46MB はほとんどこれで、5 パックで約 180MB が重なっている。
- 12/7 運営の指示で案 1 を入れた（src/script/share.rs。パックごとの文脈は BDS どおり分けたまま）。
  - 読み込むとき、メモリの中だけで、`localization/catalog/` の region の大きなデータの宣言（64KB 以上・関数や呼び出しを含まない）を置き換える。中身のハッシュが同じなら、最初のパックが作った物を深く freeze して共有する。2 つ目からのパックは元の文字を読まない（行の数はそろえてある）。
  - そのパックのソースに、その名前を書き換える所（代入・push や sort など・delete・Object.assign）があれば、そのパックは共有せずに自分の写しを持ち、「共有をやめた: パック・region」と書く。見落とした書き換えは、freeze してあるので TypeError になり、ほかのパックの物は壊れない。`KARO_SCRIPT_SHARE=0` で止められる。
  - Earth の 5 パックでは 5 個を共有した（共有をやめたものは 0）。JS のヒープは 455MB から 408MB、RSS は 666MB から 614MB に下がった。
  - KaroHallow と KaroCosmetics は 46MB から 26MB になった。残りはパックごとに createLocalizer が作る Map などで、これはコード（関数）の結果なので共有していない。

## 掛かる物・飛び道具（12/7、ブランチ hanging-ents。src/game/mobs/hanging.rs・eye.rs・arrows.rs）
BDS 1.26.66 で確かめた（gt-join hangprobe。BDS は gt-join の物を使う操作を受け付けないので、置く操作は /structure load と Earth の絵画 245 枚で確かめた）:
- 絵画は AddPainting（22: unique id・runtime id・位置・Direction・Title）。位置は絵の箱の真ん中で壁から 1/32 手前。Direction 0 南・1 西・2 北・3 東。
  保存は {identifier, definitions:[], Pos, Rotation, Motion, Direction, Dir, Motif, Sitting, Tags, UniqueID}。Dir と Rotation は南北が逆（Direction 0 → Dir 2・180 度）。
- 壊れたとき: LevelEvent 1041（音）・2021（破片。data は oak_planks の hash 1921718966）・絵画を落とす。支えが無くなると 1〜2 秒で落ちる。/summon painting は無い。
- 首ひもの結び目は AddActor minecraft:leash_knot（柵の真ん中・足元 y）。柵が無いと LevelSoundEvent leashknot.break で消える。モブの保存は LeasherID。
入れたもの:
- 絵画: 壁の横の面に、置ける大きさのうちいちばん面積の大きいものからでたらめに選ぶ（Earth/Wind/Water/Fire は選ばない。PMMP・Java と同じ選び方。BDS の選び方そのものは未確認）。
  may_edit で保護を見る。殴る（クリエイティブは落とさない）・爆発・矢・/kill・支えが無くなる（100 tick ごと）で壊れて落とす。
- BDS のワールドに元からある絵画・結び目（globals の actorprefix + digp）は、チャンクを読むときに karo の物にし、StorageKey を <ワールド>/bds-actors-taken.txt に書く。
  karo-world export はその actorprefix を消し digp から外す（二重にならない）。結び目の UniqueID が変わるので、モブの LeasherID も付け替える。
- 首ひもの結び目: リードでつないだモブを連れて柵（門は除く）をクリック → 7 ブロック以内のモブを結ぶ。結び目を殴る → 消えてリードを落とす。触る → 自分につなぎ直す。
  4 より離れると引き寄せ、10 で切れる。モブがいなくなる・柵が無くなると消える。置く音 leashknot.place は未確認。
- エンダーアイ: <ワールド>/strongholds.json の近い要塞へ（Java の EyeOfEnder の飛び方・80 tick・80% 落とす・20% 割れる LevelEvent 2003）。表は `karo-world strongholds <ワールド>` がエンドポータルの枠を探して作る。表が無いと投げない。
- シュルカーの弾（追う・4・浮遊 200 tick。シュルカーは歩かない）・ラマの唾（殴られたラマ・行商人のラマが 4 秒怒って 2 秒ごと・1・重力 0.06）。
確かめ: gt-join hang（31 確認OK）・hang2（読み直し 4 確認OK）。BDS で置いた絵画 2 枚のワールドを import → karo で出る → export → BDS が同じ 2 枚だけを出す（元の actorprefix は消えた）。
未: BDS で物を使う操作（置く・結ぶ・投げる）のパケットの照合・弾を殴って壊す・唾をモブへ・オオカミに唾・要塞の生成。

### BDS にあって karo-server に無いエンティティ（12/7 data/vanilla/1.26.66 と src を比べた）
- 動きの無いもの: agent・npc・tripod_camera・balloon・cushion・ominous_item_spawner（試練の鍵の宝箱から物を降らせる）・elder_guardian_ghost・ice_bomb・villager_v1/zombie_villager_v1（古い形。読み込みで v2 にしていない）。
- 飛び道具: wither_skull・wither_skull_dangerous は 12/7 にウィザーと一緒に入れた（下の「ウィザー・ガーディアン」）。
- 行動パックの表（mobs.json）の汎用の AI だけで、固有の動きが無いモブ: wolf（なつく・座る・一緒に戦う）・cat・ocelot・parrot（肩に乗る・まね）・fox（物をくわえる・寝る）・panda・polar_bear・rabbit・bat・silverfish（石に潜る）・cave_spider（毒）・bogged・parched・snow_golem（雪玉・雪の道）・copper_golem・creaking・happy_ghast・nautilus・zombie_nautilus・camel_husk・piglin_brute・zoglin・sulfur_cube・wandering_trader（取引・ラマを連れる）。
- BDS のワールドのエンティティ（actorprefix）は、絵画と結び目のほかは読み込まない（モブ・防具立て・落ちている物などは globals に残ったまま、karo では出ない）。

### ウィザー・ガーディアン・エルダーガーディアン（12/7。src/game/mobs/wither.rs・guardian.rs・src/java/boss.rs）
- 値は BDS の entities/*.json・loot_tables。表に無い所は BDS 1.26.66 で撮った（gt-join bosscap）。撮って分かった統合版だけの動き:
  体力の最大はノーマル 450（JSON の 600 × 難しさ）・出てくる間は 48 を 200 から毎 tick 減らし体力を 1 から毎 tick 最大/150 ずつ・
  半分以下で AerialAttack（52）= 0・強さ 7 の爆発・ウィザースケルトン 3 体・Powered フラグは使わない（鎧は体力から client が描く）・
  死ぬと 200 tick 倒れて（48 をもう一度・death.min.volume → death → death.mid.volume）強さ 7 の爆発のあとネザースター・
  ボスバーは色 6 で 1 秒ごとに「出す」を送り直す・頭の相手が無いときは -1・青い頭蓋骨は actor data 16 = 1・ガーディアンの Moving はフラグ 34・エルダーは 33。
- ガーディアンのレーザーの溜め 80/60 tick・傷・トゲ・エルダーの呪いの間隔は Java 26.3（BDS では試験の人を狙わず撮れなかった）。呪いは LevelEvent 2006。
- 未: /setblock で頭を置いても BDS は出さない（karo も手で置いたときだけ）。手で置く形の照合（BDS で gt-join の置く操作が通らず撮れていない）・
  下の両隅の空気の決まり・頭が狙う相手の選び方とレーザーの細部は BDS で撮れていない。Java の人には青い頭蓋骨も普通の頭蓋骨に見える（dangerous を送っていない）。

### 長く動かす試験（soak.sh、2026-12-07）
- Earth の 5 パックで 60 分（ce9738c）。Tester が 5 分ごとに入り直し 12 回、earth の試験は OK 48・NG 0、panic 0、未実装 0 種 0 回。
- RSS: 起動 556MB → 30 分まで 590〜601MB → 30〜35 分に 660 前後へ上がり、そのあと 25 分は 656〜668MB で止まった（入り直しても伸びない）。続けて増える漏れは見えない。
- エラーは止めた通信（ws の宛先が許可に無い・Hunter Core につながらない・偽の variables に KAROEARTH_CORE_TOKEN が無い）の再試行だけ。各宛先がおよそ 5 秒ごと（1 時間で 700 回ずつ）。1 tick の最大は 187ms（1 回）。

## チート対策（12/7、src/game/anticheat/・src/world/xray.rs、ブランチ anticheat）
- 考え方: BDS の server-authoritative-movement と同じく、サーバーが動きの上限（地上・空中・重力・液体・氷・跳ねる・はしご等）を計算してクライアントの位置と比べる。
  ずれが distance-threshold を duration-threshold 続くと点が増え、score-threshold で正しい位置へ戻す（MovePlayer reset）。**正当な人を戻さないこと最優先**で、許しは広め。
  ノックバック・爆発・トライデント・ウィンドチャージ等はサーバーが送った SetActorMotion を許しに足す。クリエイティブ・観戦・死亡・乗っている・寝ている・次元移動中は見ない。
- 見るもの（ログは「不正: 名前 種類 値（N秒でn回目）」、karo-anticheat-report-count 回で「運営へ:」。Core・Discord へはまだつないでいない）:
  - 動き: 速すぎる・瞬間移動（1 tick 10 ブロック）・浮く（20 tick）・上がり続ける・壁抜け・乗り物の瞬間移動。テレポートの後は届くまで待つ（acceptance）。
  - ブロック: 届かない破壊/設置（5×pick-range-scalar、クリエイティブ 12）・壊す時間（道具・効率・急ぎ・水中・空中。入力ごとに数え、サーバーの tick+4 で頭打ち）・生存の「クリエイティブで壊す」・空気への設置・裏の面・壁越し。
  - 攻撃: 届かない（3+tolerance+1）・自分・別の次元・連打（karo-anticheat-cps）。キルオーラは点（後ろ・視線の外・腕を振らない・同じ tick に複数・1 秒に 4 体・急な照準・壁越し）で、既定は記録だけ（observe）。
  - 持ち物: 64 超・0 個・エンチャント上限超えを直す、持っていない物・生存のクリエイティブ取り出し・クラフトの材料の偽装は断る。
  - パケット: 1 秒の数・バイト（token bucket）、BDS の packetlimitconfig.json（あればそれ）で種類ごと。読めないまとめ・多すぎるまとめは切る。
  - X-ray: Paper の engine-mode 1。空気・水・溶岩・透けるブロックに面していない鉱石を周りの石・深層岩・ネザーラックとして送る（チャンクを作るスレッドで）。周りが変わったら本物を送る。
- server.properties: karo-anticheat（全体）、karo-anticheat-{movement,flight,phase,block,attack,killaura,inventory,packets} = off|observe|enforce、karo-anti-xray=true、karo-anti-xray-blocks（足す型、mc:*_ore など）、
  BDS と同じ player-position-acceptance-threshold・player-movement-*-threshold・server-authoritative-block-breaking-pick-range-scalar・server-authoritative-entity-attack-range-tolerance。
- 試験: tools/gt-join の cheat モード（確認OK/NG）。回帰の bot は本物のクライアントと同じ動き（地面に立つ・遠くへは /tp・叩いてから壊す）に直した。
- 未確認: 本物のクライアントでの誤検知（とくに氷・ハチミツ・泡の柱・エリトラ・リップタイド）、200 人での X-ray の重さ（1 チャンクの時間からの見積もりだけ）。

## 独自の次元（registerCustomDimension、12/8 設計。ブランチ sapi2。手を付ける前に調整役の確認待ち）

### BDS 1.26.66 で撮ったこと（12/8、custom_dimensions の見本＋調べるスクリプト、gt-join で入って tp。撮ったもの /srv/bulk/work/sapi2-dimcap）
- **DimensionData（180）を StartGame の前に 1 回**送る。登録が無ければ送らない。中身は 1 次元ごとに
  名前・MinimumY −64・HeightRange 384・Generator 5（void）・**DimensionType 1000〜**・PackID（登録したパックの UUID）・DefaultBiome `minecraft:ocean`・CloudHeight 128・RenderClouds false。
- **番号は名前の順**に 1000 から: endless_runner 1000・sky_lounge 1001・void_arena 1002（登録した順は void→sky→endless）。
  ワールドの `DimensionNameIdTable`（NBT `entries`: 名前→int）に残り、次の起動でも同じ番号。
- **StartGame の次元の表は無い**（Dimension は今いる次元の番号だけ。中に `custom_dim` の文字は無い）。
- **ChangeDimension（61）**はそのままの番号（varint 1002・1001）。LoadingScreenID は 0,1,2 と回るだけ。LevelChunk の dim も 1000〜。チャンクは中身 0 段の空（void）、足場だけ。
- LevelDB のキーは x,z,**dim=1000〜(int32)**,tag（今の key_prefix のままで書ける）。次元ごとの `custom_dim:void_arena` キーに `{data:{LimboEntities:[]}}`。
- スクリプトから見ると heightRange は −64〜320、空の光 15（地上と同じ）。生成は void だけ（index.d.ts 2.11: "created using the void generator"）。

### 方針: 中の番号は BDS と同じ 1000〜、配列だけ「詰めた番号（slot）」で引く
- 次元の番号（Session.dim・ChunkPos.dim・モブの dim・kwf の region/<dim>/・保存）は **そのまま 1000〜** を持つ。配るもの・保存するもの・LevelDB と全部が BDS と同じになり、変換が要らない。
- 次元ごとの固定配列（`[_; 3]`）だけ、`dim::idx(d)` で 0,1,2,3.. の slot に詰めて引く。`idx` は今の「0〜2、他は 0」から「0〜2・登録済み 1000+n → 3+n・他は 0」へ。
- slot の数は固定 `dim::SLOTS = 3 + 13`（独自 13 個まで。超えた登録は CustomDimensionNameError 相当で断る）。配列のまま増やすので、引くのは今と同じ速さ（Vec・HashMap にしない）。
  増える物は空の Mutex・HashSet などで 1 slot 数百バイト、全部で数 KB。
- 登録が 1 つも無いときは今とまったく同じ動き（slot は 0〜2 だけ使われる）。

### 変える所と量（見積もり。合わせて 25〜30 ファイル・+500〜700 行）
| 所 | 中身 | 量 |
|---|---|---|
| src/game/dim.rs | 登録の表（static RwLock: 名前↔番号・PackID）、`register`/`freeze`/`all()`（今ある次元の番号の一覧）、`idx` の詰め替え、`by_name`/`name` を表から（name は &'static を String/Cow へ）、`has_sky`。`enter` は slot ではなく**番号**をしまう（今は idx を入れている） | +120 |
| src/world/source.rs | `dim_idx` を dim::idx へ・`changes: [_;3]`→SLOTS、独自の次元は void（generate で空チャンク、touch もそれに合わせる）・`DimensionNameIdTable` 相当を `<world>/dims.json` に読み書き | +60 |
| 次元ごとの固定配列 | session.rs `bws`・world_state.rs `ticking_chunks`・watch.rs 5 本・hopper `HOP`・redstone `RS`（+82 行の match）・command_block `CBW`・java/mod.rs `seq` | 各 1〜3 行、計 ~25 |
| `for d in 0..3` の 9 か所 | players.rs:103・blocks/mod.rs:1371・hopper:478・redstone:195,538・command_block:566,595・mobs/mod.rs:1842・java/play.rs:351・java/mod.rs:303 → `dim::all()` | 各 1〜2 行、計 ~20 |
| モブの地形の写し | mobs `terrain_x: [Terrain; 2]` を SLOTS−1 本へ、`(dim).clamp(1,2)-1` の 8 か所（mod.rs 3・arrows・tnt・thrown・fishing・cart）を 1 つの関数に | ~30 |
| 地上だけの判定 | 空の光（light.rs:118,201）は has_sky（独自の次元も 15）。天気・襲撃・ファントムなど `dim == 0` の残り約 30 か所は**地上だけのまま**（BDS の独自の次元で雨・ファントムが出るかは確かめていない） | ~10 |
| 高さ・バイオーム | terrain_gen `y_range`/`default_biome`・worldgen/server `dim_height` は独自の次元を地上と同じ（−64〜320・海）に。script/host/block.rs:228・maps.rs:627 の y の決め打ちを y_range へ | ~15 |
| 通信 | proto/packets.rs に `dimension_data`（gophertunnel の DimensionDefinition と同じ並び）、session.rs の start_game の前に 1 行。change_dimension は今のまま（i32） | +30 |
| 入る・出る・保存 | 次元を変える（session.rs:1137〜）は番号が 1000〜でも通るか見る。保存した人の次元が次の起動で登録されていなければ地上の出現地点へ（BDS の動きは確かめていない） | ~20 |
| BDS ⇔ KWF | bds_export.rs で `DimensionNameIdTable` と次元ごとのキーを書く・bedrock.rs の取り込みで読む（チャンクのキーはそのまま） | +50 |
| コマンド | /tp・/execute in・/tickingarea などは by_name 経由なので表が引ければ通る。補完の enum（Dimension）に名前を足す | ~10 |
| スクリプト | 00-base.js `DIMS`/`dimIndex` を表から（独自は 1000〜を返す）、`DimensionTypes.getAll`、89-s2-late.js で `system._before.startup._fire` を包んで本物の `dimensionRegistry` を入れる（99-hooks の 32 行目は触らない）。エラー 4 種（AlreadyRegistered・InvalidRegistry＝startup 外・Name・ReloadNewDimension）。host に `N.dim_reg(name)`・`N.dims()` | JS +80・Rust +40 |
| Java 版 | 第 1 段では独自の次元へ入れない（tp を断ってメッセージ）。第 2 段で Login の次元名の一覧に足し、型は地上を使う | 第 1 段 ~10 |

### 起動の順番
- 今: `use_world`（main.rs:211、worlds を 0〜2 で作る）→ Shared を Arc に（218）→ `script::init`（223、startup が出る）→ 受付を開く（233）。
- worlds は Arc の後に足せないので、`use_world` で **SLOTS 本ぶんの KwfWorld の見方（in_dim、中身は共有の Arc で軽い）を先に作っておき**、`world_in(d)` は「登録済みの番号だけ」返す。
- startup の間だけ登録でき、startup が終わったら `freeze`（番号を決め、dims.json に書く）。受付を開くのはその後なので、入る人には必ず DimensionData が間に合う。
- 番号の決め方は BDS と同じ: dims.json にある名前は前の番号、新しい名前は名前の順に「今ある最大+1（最小 1000）」。

### 確かめ方
- gt-join に `dim` 系の試験: 見本 custom_dimensions を karo で流し、DimensionData の中身・ChangeDimension の番号・チャンクの dim が上の BDS の値と同じか、足場（ensurePlatformBuilt）が置けて tp で戻れるか、再起動しても番号が同じか。
- 回帰: 登録が無いワールドで scripts2・既存の回帰（次元・ネザー門・エンド）を流し、今と同じ結果。
- BDS へ書き出して BDS 1.26.66 で開き、独自の次元の足場が残っているか。

### 実装（12/8、ブランチ sapi2）
- 番号 → slot は計算（1000+n → 3+n、n は 0〜12）。登録済みかは錠なしのビット（dim.rs ACTIVE）。番号が 1012 を超える名前は作らない（ログに出す）。
- `Shared.worlds` は use_world で SLOTS 本（独自の次元の見方も先に）。登録の無い slot は `dim::all()`・`slot_used()` で回さない。
- 登録: `N.dim_reg`（host/dims.rs、パックの UUID は Pk から）→ startup の後に `dim::finish_startup`（script/mod.rs）が `<ワールド>/dims.json` を読んで番号を決め、書き直す。
  JS は 89-s2-late.js で startup の合図を包んで `dimensionRegistry` を入れている（受け持ち 1 の受け口ができたらそちらへつなぎ替える）。
- `DIMS`/`dims`（00-base.js・40-dimension.js）は番号の位置に足す飛び飛びの配列。worldLoad の最初と、知らない名前を引いたときに `N.dims()` で埋める。
- 独自の次元のチャンクは void（source.rs generate が空のチャンクを作る）・空の光 15・既定のバイオーム海・高さ −64〜320。
- BDS ⇔ KWF: import で `DimensionNameIdTable` → dims.json、export で dims.json → `DimensionNameIdTable`。
- Java 版: /tp・スクリプトの tp で独自の次元へは入れない（メッセージを出す。commands.rs）。

確かめ（12/8）:
- 見本 custom_dimensions ＋調べるパック: DimensionData（180）が BDS 1.26.66 の撮影と**1 バイトも違わない**。番号 endless 1000・sky 1001・void 1002、ChangeDimension の番号も同じ。
- 保存→再起動: void_arena にいた人はそのまま void_arena に出て、置いた金ブロックも残る。dims.json の番号も同じ。
- BDS と違う所（独自の次元の外の話・未対応）: ChangeDimension の位置を karo は目の高さ（+1.62）で送るが、BDS 1.26.66 は足の位置（tp {y:66} → 66.0）。
  見本の構造物 turn.mcstructure の古い名前 `minecraft:planks`（wood_type）を karo は読み替えられず石になる（BDS は birch_planks）。

## 古いブロックの名前の読み替え（12/8、src/world/upgrade.rs・data/block_upgrade/）
- 表は pmmp/BedrockBlockUpgradeSchema（CC0）の nbt_upgrade_schema 37 本（最後は 1.26.50→1.26.60）を 1 つの JSON にまとめて埋め込む。
  当て方は df-mc/worldupgrader（MIT）の blockupgrader と同じ（版の順・remappedStates→名前→状態の足し・消し・改名・値）。
- **読み替える所は `Blocks::resolve`（src/data.rs）だけ**。今の表に無い名前・状態のときだけ読み替えるので、今の版のブロックは速さが変わらない。
  - 構造物（structures.rs、.mcstructure の block_palette）: `resolve`（状態が合わなければ同じ名前でいちばん合う状態）。
  - ワールドのチャンク（source.rs の状態表）: `resolve_exact`（読み替えて状態までぴったり合うときだけ。合わなければ今までどおり「表より新しい版」として元のまま）。
  - コマンド（cmd_blocks.rs の setblock・fill・testforblock など）: 今の表に無い名前のとき `resolve`（例 `planks ["wood_type"="spruce"]` → spruce_planks、`grass` → grass_block）。
- 状態の足りない古い名前は 1.12 の既定（id_meta_to_nbt/1.12.0.bin の meta 0）で埋めてから読み替える（BDS: `planks` → oak_planks、`wool` → white_wool、
  `log` + old_log_type だけ → pillar_axis y、`stone_slab` → smooth_stone_slab）。型の合わない値は捨てる（`wool` + color 3 → white_wool）。
- 1.13 より前のワールド（12/8 追加）: サブチャンク version 0・2〜7（数字の ID 4096 バイト＋meta 4 ビット）と version 1（パレット 1 層）を、
  取り込み（kwf.rs entry_from_record）で version 8 にする（bedrock.rs decode_legacy_subchunk）。パレットは 1.12 の名前・状態（legacy_id_map.json・
  id_meta_1.12.0.bin）にして、読むときに今の版へ読み替える。古いパレットの {name, val} も同じ（source.rs hash_of_state_nbt）。
  1.0 より前の LegacyTerrain（記録 0x30）は読まない。**確かめは単体テストだけ**（BDS で古いワールドを開いて比べてはいない）。
- コマンドの数字の data 値（`setblock ~ ~ ~ wool 14`）・数字の ID（`setblock ~ ~ ~ 35`）は BDS 1.26.66 では構文エラー（撮って確かめた）。読み替えない。

### ScriptAPI の古い名前と「消えた状態」（12/8、BDS 1.26.66 で撮って合わせた。tools/addon-run/legacy-probe）
- `BlockPermutation.resolve`・`setBlockType`・`withState`・`matches` も古い名前を読み替える（`resolve("minecraft:planks",{wood_type:"birch"})` → birch_planks、
  `resolve("minecraft:grass")` → grass_block、`matches("minecraft:wool",{color:"red"})` は red_wool で true）。
- BDS は平らにされた状態を今も見せる: red_wool の getAllStates は `{"color":"red"}`、oak_log は old_log_type、brick_slab は top_slot_bit（minecraft:vertical_half の写し）
  と stone_slab_type。`withState("color","blue")` → blue_wool、`resolve("minecraft:birch_planks",{wood_type:"oak"})` → oak_planks。
  表は data/block_alias.json（527 個の名前。tools/addon-run/alias-dump を BDS に入れて撮り、tools/block-alias/make.py で作る）。
- 合わない値・型は捨てて既定のまま（`red_wool` + color "nope" → red_wool、`oak_log` + pillar_axis "q" → y）。無い状態の名前は
  `Failed to resolve block "X" with properties: {...}`、無い名前は `Failed to resolve block "X".`（BDS の文）。
- getAllStates の並びは BDS の登録順（block_alias.json の "o"。名前順と違う 511 個だけ。JSON を手で並べて書き、JSON.parse が並びを保つ）。
- BlockStates.getAll・get(…).validValues は BDS で撮った 161 個の表（data/block_states_list.json。並び・値の並び・消えた状態も同じ）。
  表に無い状態（アドオンのブロック）は後ろに足す。
- コマンドでも消えた状態を書ける（cmd_blocks.rs apply_spec）: `setblock … red_wool ["color"="blue"]` → blue_wool、`oak_log ["old_log_type"="birch"]` → birch_log、
  `brick_slab ["top_slot_bit"=true]` → 上付き、`fill … red_wool ["color"="lime"]` → lime_wool。合わない値・無い状態は失敗（成功 0、例外は出さない。
  ScriptAPI と違い捨てない）。testforblock は読み替えた先で比べる（red_wool に `blue_wool ["color"="red"]` は 1、`red_wool ["color"="blue"]` は 0）。
- 見本 tools/addon-run/legacy-probe の 87 行で BDS と違うのは置いた座標だけ（12/8 確かめ）。

## 通信の守り（12/8、ブランチ netsafe。試験は tools/net-attack・tools/java-bot/noread.js、127.0.0.1 の自分の karo と BDS の写しにだけ当てる）
- /v1/join: 1 行 8KB・見出し 64・要求全体 10 秒。同時 TCP 512 本（1 IP 32）、offer は 1 IP ため 20・毎秒 0.5、つながりかけ 256（1 IP 16）・20 秒。
  私用の番地・100.64/10・127.0.0.1・KARO_TRUSTED_PROXY は中継として IP ごとの上限の外、X-Real-IP / X-Forwarded-For があればその IP で数える。
  KARO_NET_PER_IP=0 で IP ごとの上限なし、=strict で 127.0.0.1 も数える（試験用）。KARO_IPV6=1 で IPv6 も待ち受け（既定は IPv4 だけ）
- 入るまで: まとめ 4MB・毎秒 60（ため 300）・ログインまで 16 個・放置 60 秒・全体 15 分。パックのかけらは 1 つ 2 回まで。読む途中の panic はその人だけ切る
- 送り待ち: 1 人 64MB、または 30 秒 1 片も減らなければ切る（読まない相手）。同じ人の二重ログインは前の接続を loggedinOtherLocation で切る
- 入口 karo-gate: 本体が切った人をすぐ本体へ CLOSED で返す。本体の入れ替え中に溜めるのは 1 人 2000 個・4MB まで
- Java の口: 全体 512 本・1 IP 16 本、名前まで 10 秒・入るまで 120 秒、login 前は 32KB、1MB を 60 秒で書けない相手は切る。
  Mojang の hasJoined は 10 秒で諦め、204 は認証失敗・5xx/時間切れは「認証サーバーにつながりません」。同じ Java アカウントの二重ログインは前を切る
- RakNet: 接続前（ping・OCR1/2）だけ答える。1 IP 毎秒 20 返事（ため 40）。つながったあとは状態を作らない（30 万個の壊れたデータグラムで RSS +1.4MB）
- player-idle-timeout は入れていない: BDS 1.26.66（手元の写し・RakNet・offline-mode・gophertunnel）を player-idle-timeout=1 で起こしても、
  運営・member とも、何も送らない・何も変えない・視点・歩く・壁押し・しゃがむ・ジャンプ・空振り・チャット・持ち替えのどれでも 200〜400 秒切らなかった
  （net-attack idlekick）。本番 Earth の 7 日分の journal にも放置の切断は 0 件（調整役が確認）。本物のクライアント・NetherNet・online-mode では未確認

## 版の幅（古い・新しい protocol の統合版を同時に受ける）の案（12/8 調べ。まだ作っていない。運営の判断待ち）
ねらい: 更新の日に、本体を新しい版へ上げても、まだ古い版の人（Switch・PS は配信が 1 日ほど遅れることがある）が入れる。
- 調べたこと（gophertunnel v1.62.0＝protocol 2193／1.26.50 と v1.63.0＝2225／1.26.60 の minecraft/protocol を比べた）:
  1 版の差は、中身が変わったパケットが約 10 個と、新しいパケットが 8 個。
  - 変わったもの: AddActor・AddPlayer（PassengerOfBlock が足された）、Animate（Hand）、InventoryTransaction の UseItem（Hand、
    クライアントから来る）、StartGame（EditorLevelMigrationVersion）、LevelChunk（ClientBiomeUpdate）、PlayerList（PlayFabID がスキンから人へ移った）、
    次元の定義（CloudHeight・RenderClouds）、ClientboundUpdateSoundData（形が変わった）、環境の属性（attribute_layer）、container の番号が足された
  - 変わらなかったもの: エンティティのメタデータの番号・ブロック（番号はハッシュ）・アイテム（一覧はサーバーが送る）
  - 版の番号の振り方: 1.26.40/44 が 2168、1.26.45 が 2169、1.26.50 が 2192/2193、1.26.60/66 が 2225（修正版は同じ番号のことが多い）
- 作り方の案: 本体は 1 つの版（最新）だけで話す。版の差は「訳す層」で埋める（ViaVersion・Geyser と同じ考え）。
  - 置き場所は入口 karo-gate（人ごとにまとめを開き、差のあるパケットだけ読み替えて閉じ直す。ほかは素通し）。本体の 211 か所のパケット作りに手を入れない。
    入口を使わない（直結の）ときも同じ層を main の送る所に挟める
  - 古い版の人へ送るとき: 足されたものを落とす（AddActor の PassengerOfBlock など）、新しいパケットは送らない、形の変わったものは古い形へ。
    古い版から来るもの: 足りない所を既定で埋めて新しい形へ（UseItem の Hand=0 など）
  - 新しいブロック・エンティティ・バイオーム・アイテムで古い版が知らないものは、近いものに置き換える（表は版ごとに data/vanilla/<版>/ から作る）
  - 入れるのは「いまの版と 1 つ前」まで（2 つ前からは差が積み重なって訳し損ねが増える）
- 「本体より新しい版の人」も入れるか: 新しい版の差は配信の日まで分からない（Mojang の bedrock-protocol-docs と gophertunnel の更新は配信の日〜翌日）。
  なので、ふつうは「新しい版へ本体を早く上げ（データは BDS を撮って作る）、前の版を訳す」の順にする
- 入れられないもの・気をつけること: 行動パック・リソースパックの min_engine_version が新しい版を求めると古い版は入れない（パックの側で下げる）。
  訳す分だけ入口の CPU を使う（古い版の人だけ。まとめを開いて閉じ直す）
- 量の見積もり: 訳す層の骨組み（版ごとの表・まとめを開いて閉じる・人ごとの版）＋ 2225↔2193 の約 10 パケットの読み替えで 1,500〜2,500 行。
  確かめ方: 古い gophertunnel（v1.62.0）で入る bot、古い版の BDS（1.26.50）を撮って見比べる

### 見る人ごとのプロパティ・耐久の前・移動の速さ（12/8、BDS 1.26.66 で撮った。tools/addon-run/dur-probe）
- `Player.setPropertyOverrideForEntity` ほか: BDS は SetActorData を作り直さず、**PlayerUpdateEntityOverrides（325）**をその人へだけ送る（unique id・net_index・種類 0 全部外す/1 外す/2 整数/3 小数・種類の名前の文字列・値 i32/f32 LE）。サーバーの getProperty は変わらない。全部外すは上書きが無くても送る。
  - 文言: 型・範囲 `Provided value does not match the expected type or range for property "k".`・無い `Property "k" does not exist on Entity of type "t".`・client_sync でない `To override property "k", it must have client sync enabled.`・プロパティを持たない実体 `Entity of type "t" does not have a PropertyComponent.`（どれも Error）
  - karo: モブの `prop_over`（人 → [(net_index, 値)]）に覚え、見え始めた人へ AddActor のあと送り直す（送り直しは推測。BDS の再表示は撮っていない）
- `ItemCustomComponent.onBeforeDurabilityDamage`: 殴ったときの耐久の処理（survival::wear_on_hit）からその場で JS を呼ぶ（events::item_durability_before → 63-item-more.js の __karo_item_dd）。返した durabilityDamage で減らす。
  - BDS で確かめたこと: `/damage … entity_attack entity @s` と `applyDamage({damagingEntity})` では呼ばれず、耐久も減らない。
  - gt-join から殴ったとき（ServerBoundLoadingScreen 1→2 を送ってから。KARO_HIT_SLOT）: 武器・道具でない独自アイテム（durability だけ）の初めの値は **2**。5 にすると 5 減り、0 にすると減らず、100 にすると壊れて消える。onHitEntity の itemStack は減ったあと。コールバックの中は restricted execution（`ItemStack.nameTag` の setter が ReferenceError）。damage_chance は見ていない
  - Earth（KaroEarthBehavior 55c29ab73）は上の 2 つを使っていない
- `EntityMovementComponent`: currentValue は f32 に丸めた値・effectiveMax は f32 の最大・min 0。setCurrentValue(-1) は ArgumentOutOfBoundsError。馬の既定は 1 頭ずつ違う（0.1926 など。karo は表の値のまま）。プレイヤーにも効き true を返す（karo はプレイヤーは覚えるだけ）。
  - Earth の馬のレベル（MakeCountry features/horse）が馬の setCurrentValue を使う → モブの `move_speed` に持ち、見ている人へ UpdateAttributes（movement）、乗って動かす速さにも使う
- `getComponent("minecraft:ender_inventory")`（Earth の持ち物の記録が使う）は BDS も EntityEnderInventoryComponent（27）を返す。ブロックの `minecraft:dynamic_properties` は BDS も undefined

## 持ち物・アイテムの API を BDS に合わせる・ブロックへの使用のイベント（12/8、tools/addon-run/inv-probe・lk-probe・use-probe で BDS 1.26.66 を撮った）
- Container.addItem は前から順に「空き」か「重ねられる所」の最初へ入れる（重ねる所を先に探さない）。moveItem は行き先を上書きする。自分への transferItem は元の場所を除いて入れる。
- エラーの名前と文は BDS のとおり（ArgumentOutOfBoundsError・PropertyOutOfBoundsError・InvalidContainerSlotError・UnsupportedFunctionalityError・EnchantmentLevelOutOfBoundsError・EnchantmentTypeNotCompatibleError など）。amount を書くと最大数で止まる。
- setLore の RawMessage は {"rawtext":[渡した物]} の JSON に改行を付けて持ち、getRawLore は渡した物を返す。
- localizationKey は BDS の全アイテムの表（data/vanilla/1.26.66/item_lockeys.json。ブロックは tile.…）。
- 胸・脚・足の setEquipment はその場所の防具だけ（土は false）。頭と左手は確かめていないので通す。
- ブロックへ右クリック（ClickBlock）では itemUse は出ない。何も起きなかったとき（触れないブロック・置けない物）は after の playerInteractWithBlock と itemStartUseOn も出ない。
- 食べ物でない use_modifiers の物は ClickAir で itemUse → itemStartUse → （use_duration のあと）itemCompleteUse。
- まだ: getDamageChanceRange は BDS では投げる（karo は {min:0,max:100}）。getCanDestroy の stone を石の仲間へ広げること。EquipmentSlot.Body は 2.8.0 には無い。
## ワールドの保存を安全に・BDS との往復（12/8、ブランチ worldsafe。src/world/kwf.rs・source.rs・bds_players.rs・bds_export.rs・mobs/mod.rs・hanging.rs）
- 試験: `/srv/bulk/work/agent-worldsafe/bin/rt.sh`（BDS で作ったワールド ws3-base → import → karo で Alice が 40 秒 → 止めて export → BDS で開いて行動パック WSFill が中身を書き出す → 元と diff。`WN=` で NBT も比べる）。
  中身: チェスト（名前・説明・エンチャント・耐久・動的プロパティつきの剣・本）・シュルカー・樽・かまど・看板（表裏・蝋）・独自ブロック・額縁（物と回転）・防具立て（防具）・名前つきの牛（タグ・動的プロパティ）・飼った狼と猫・馬（鞍と鎧）・チェスト付きのラバ・村人（石工の取引）・スコア・tickingarea・ワールドの動的プロパティ・プレイヤーの持ち物・防具・エンダーチェスト・XP・効果・スポーン・タグ。
- 直したもの（確かめた）:
  - BDS のプレイヤーの記録（player_server_*）を読んでいなかった → 全員が空で始まり、export で空を BDS へ戻していた。bds-players/ へ取り出して初めての人はそこから（e33f1d3）。
  - BDS の actorprefix のモブを読んでいなかった（絵画・結び目だけ）→ karo の中に名前つきの動物・ペット・村人が出なかった。全種類を取り込む。
  - karo が扱わない欄（村人の職業の definitions・馬の模様・Attributes の速さ・エンティティの動的プロパティなど）を捨てていた → bds_extra に取っておき保存で戻す。
  - BDS 1.26 は満タンのとき体力の Current を書かない → 既定の体力に戻っていた（狼 40→8・馬 23→10）。個体の最大も保つ。
  - 体の物（馬の鎧・ラマのじゅうたん・狼の鎧）は Armor の 5 番目にも書く／読む。
  - ワールドの動的プロパティ（globals の DynamicProperties）を取り込む。
- 落ちたとき（確かめた）: モブを読んだときにチャンクの記録から外していた（落ちると読み込み中のチャンクのモブが全部消える）→ 残す。モブの保存 5 分→1 分。
  リージョンをまたぐ保存は save-journal.json で全部か無しか（途中で落ちたら起動時に前へ進める）。壊れたチャンク 1 つでリージョン全体が書けなくなっていた → そのまま写す。
  書き込みは全部 一時ファイル→fsync→rename（次元の表・レッドストーン・取り込んだ絵画の一覧も）。ディスクが一杯のときは一時ファイルを消して前の保存のまま。
- save hold: tick の中で書かず、保存のスレッドで書いてから query が一覧を出す（BDS と同じく、書き終わるまでは「前の保存が終わっていない」）。
- karo-world check <world>: 全チャンクの CRC・globals・JSON・プレイヤーの NBT を確かめる。savebench: 保存の時間と錠を握る時間。
- 残り: エンティティの UniqueID は export で付け直す（つなぎ・乗っている物の参照は結び目以外は切れる）。プレイヤーのファイルとチャンクは同時の原子的な保存ではない（1 分ごとに続けて書いて近づけている）。karo の中で変えたエンティティの動的プロパティは BDS へ戻らない（取り込んだときの値が戻る）。

## 12/13 夜 Earth 60 人（perf-earth60）

測り方: 本番 Earth の写し（13:35 以降に書かれたリージョン 159 個・1.3GB＋globals・script・players。mc-01 から読むだけで取った）に、
本番の行動パック 5 つと KaroKdsKeep を入れた。gt-load の KARO_CENTERS で、書かれたリージョンの上位 60 個の中心に 1 人ずつ置き、y=100 で半径 20 の円を歩かせる。
ワールドは tmpfs に置く（karonsub2 の HDD は他の担当で 100% になり、本体が fsync と錠で数十秒止まった）。作業場は /srv/bulk/work/earth60-run（go2.sh・one2.sh）。
karonsub2 は 8 コアで、ほかの担当のビルドや試験と同時に動いているので、壁時計の値は揺れる。主に見るのは本体スレッドの CPU。

| 本体 | 条件 | 入った人 | 本体スレッドの CPU（ms/tick） | tick 平均（ms） | 最大（ms） |
|---|---|---|---|---|---|
| 61530b3 | 既定（写し 128MB） | 56（失敗 4） | 31.6 | 44〜57 | 4652 |
| 61530b3 | KARO_CHUNK_CACHE_MB=1024 | 60 | 18.6 | 39〜41 | 267 |
| 8e42ff3（e346e4f・ede9957・c7e0acd 入り） | KARO_CHUNK_CACHE_MB=1024 | 60 | 17〜20（最後の 60 秒は 24.8） | 21〜34 | 500〜924 |

- 既定の 61530b3: perf の 45% がチャンクの展開（inflate・decode_chunk）だった。写しの上限 128MB に、散らばった人のランダム tick の範囲（Earth のチャンクは 1 個約 50KB）が入りきらず、毎 tick 展開し直していた。1024MB にすると RSS は 0.9GB から 2.0GB になる。本番には 22:30 から drop-in（zz-kds-cache.conf）で入っている。
- 8e42ff3 で残っているもの: SampleJob::sample 13%、JS 5.5%、block_at・layers_many・read_box がそれぞれ 1〜2.5%。
- 入れ物の読みの写し（e346e4f）: tools/memo-check で、写しあり・なし・61530b3 の MEMO の行（38 行）が一致した（92a473b と 8e42ff3 の両方）。人の操作 8 項目も OK。
