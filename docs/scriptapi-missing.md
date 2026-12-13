# ScriptAPI の作っていない名前（自動で作った一覧）

`node tools/scriptapi-survey/missing-list.mjs --md > docs/scriptapi-missing.md` で作り直す。サーバーは起こさず、js/api/*.js を node で動かして api.json と比べる（作っていない名前 = 90-modules.js が「未実装」の代わりを置くもの）。
型は @minecraft/server 2.13.0-beta.1.26.70-stable・@minecraft/server-ui 2.5.0-beta.1.26.70-stable・@minecraft/server-net 1.0.0-beta.1.26.70-stable・@minecraft/server-admin 1.0.0-beta.1.26.70-stable・@minecraft/server-gametest 1.0.0-beta.1.26.70-stable（ディスク上の index.d.ts）。
イベントの引数（…AfterEvent・…BeforeEvent）と Signal は素のオブジェクトで渡すのでクラスとしては数えない（イベントが出るかは「イベント」の欄）。
受け持ち: **1** = ワールド・ブロック・system・イベント（ブロック・ワールド寄り）・構造物・ルートテーブル・gametest・admin・net、**2** = エンティティ・プレイヤー・アイテム・カメラ・HUD・server-ui。

## 数

| | 全部 | 作っていない | うち 1 | うち 2 |
|---|---|---|---|---|
| クラスごと無い（イベントの入れ物・引数・Signal を除く） | 398 | 0 | 0 | 0 |
| メンバー（メソッド・プロパティ。クラスごと無いものの分も） | 1543 | 0 | 0 | 0 |
| イベント（World/System の After/Before） | 99 | 0 | 0 | 0 |
| コンポーネント（getComponent の id） | 115 | 0 | 0 | 0 |
| 手で作ったものの中の missing("…") | | 1 | 1 | 0 |

# 受け持ち 1

## コンポーネント

- Block（17/17）: 

## イベント


## 一部だけのもの（手で書いた missing）

- `event:`（99-hooks.js:204）

# 受け持ち 2

## コンポーネント

- Entity（87/87）: 

- Item（11/11）: 

## イベント


## 一部だけのもの（手で書いた missing）

