# armor-wear: プレイヤーが傷を受けたときの防具の傷みを BDS と比べる（#1595）

`packs/KaroArmorTest` のスクリプトが、入った人に防具を着せて applyDamage・/damage を当て、着ている物の Damage を
`ARMOR <場面> ...` としてログへ出す。BDS 1.26.70.3 と KDS で同じ場面を流して見比べる。

- `runb.sh <印>`: BDS（/srv/bulk/work/armor-1595/bds。Beta API の実験は `mkexp.py` で入れた level.dat を使う）。
- `runk.sh <印> <KDS の実行ファイル>`: KDS（release で動かす。dev は地形生成の桁あふれで止まる）。
- 偽クライアントは gt-join-2670 の cmd モード（`!respawn` で生き返る）。

BDS 1.26.70.3 で分かったこと（12/19）:
- 傷み = 書き換え前の量 ÷ 4 の切り捨て・最低 1。上限は無い（耐性 V で 0 にした 800 でダイヤが 200 傷む・独自防具 10000 は 4 点とも壊れる）。
- 死ぬ傷では傷まない（80・800・10000・/damage とも 0）。トーテムで助かったときは傷む（800 → 200）。
- beforeEvents.entityHurt で damage を書き換えても、傷みは元の量で数える（40→2 でも 10、12→15 でも 3）。取り消せば傷まない。
- magic は傷まない。0.01 でも 1 傷む（ハンターの振り替えの 1 回 = 各防具 1）。
- BDS の before の damage は防具で減らした後の量（KDS は減らす前の量を渡している。別件）。
