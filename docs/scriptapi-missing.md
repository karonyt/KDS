# ScriptAPI の作っていない名前（自動で作った一覧）

`node tools/scriptapi-survey/missing-list.mjs --md > docs/scriptapi-missing.md` で作り直す。サーバーは起こさず、js/api/*.js を node で動かして api.json と比べる（作っていない名前 = 90-modules.js が「未実装」の代わりを置くもの）。
型は @minecraft/server 2.8.0-beta.1.26.20-stable・@minecraft/server-ui 2.1.0-beta.1.26.20-stable・@minecraft/server-net 1.0.0-beta.1.26.20-stable・@minecraft/server-admin 1.0.0-beta.1.26.20-stable・@minecraft/server-gametest 1.0.0-beta.1.26.20-stable（ディスク上の index.d.ts）。
イベントの引数（…AfterEvent・…BeforeEvent）と Signal は素のオブジェクトで渡すのでクラスとしては数えない（イベントが出るかは「イベント」の欄）。
受け持ち: **1** = ワールド・ブロック・system・イベント（ブロック・ワールド寄り）・構造物・ルートテーブル・gametest・admin・net、**2** = エンティティ・プレイヤー・アイテム・カメラ・HUD・server-ui。

## 数

| | 全部 | 作っていない | うち 1 | うち 2 |
|---|---|---|---|---|
| クラスごと無い（イベントの入れ物・引数・Signal を除く） | 349 | 0 | 0 | 0 |
| メンバー（メソッド・プロパティ。クラスごと無いものの分も） | 1383 | 0 | 0 | 0 |
| イベント（World/System の After/Before） | 80 | 0 | 0 | 0 |
| コンポーネント（getComponent の id） | 105 | 0 | 0 | 0 |
| 手で作ったものの中の missing("…") | | 14 | 9 | 5 |

# 受け持ち 1

## コンポーネント

- Block（9/9）: 

## イベント


## 一部だけのもの（手で書いた missing）

- `LocatorBar（表示）`（10-entity.js:368）
- `${this.constructor.name}.setCurrentValue`（20-inventory.js:99）
- `Block.getComponent(${n})`（63-world1.js:223）
- `独自の次元（registerCustomDimension の中身）`（63-world1.js:349）
- `transferPlayer(netherNetId)`（82-admin.js:35）
- `SimulatedPlayer.interactWithEntity`（85-gametest.js:345）
- `NetworkBeforeEvents.packetReceive（${id}）`（99-hooks.js:192）
- `event:`（99-hooks.js:195）
- `NetworkBeforeEvents.packetSend（${n}）`（99-world1-ev.js:59）

# 受け持ち 2

## コンポーネント

- Entity（87/87）: 

- Item（9/9）: 

## イベント


## 一部だけのもの（手で書いた missing）

- `Player.setPropertyOverrideForEntity（送らない）`（10-entity.js:300）
- `Entity.getComponent(${n})`（20-inventory.js:72）
- `ItemStack.getComponent(${n})`（20-inventory.js:326）
- `Entity.getComponent(${n})`（21-entity-comp.js:407）
- `ItemCustomComponent.onBeforeDurabilityDamage`（63-item-more.js:99）
