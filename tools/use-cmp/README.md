# use-cmp: 「物をブロックに使う」を BDS と突き合わせる

同じ操作の並びを本物の BDS と KDS に流し、起きたこと（変わったブロック・出来事・音・ブロックエンティティ・手の物・出た物）を
件ごとに比べる。大釜・看板・道具（皮はぎ・道・耕す・彫る・泥…）はこれで BDS 1.26.70.3 に合わせた。

- `cases*.txt`: 1 行 1 件。`名前 ; 準備のコマンド（| 区切り・{x} は列） ; 持つ物（replaceitem の引数。- は空の手） ; 的の高さ（120 からの差） ; 面`
- `gen.py <cases> <x0> <say a の数> <say w の数>`: gt-join の `KARO_CMDS` を作る。BDS はチャンクが読まれるまで待つので 30・14、KDS は 3・4 でよい。
- 流す: `KARO_CMDS="$(gen.py …)" KARO_CMD_GAP=400 KARO_SND_DATA=1 gt-join-2670 http://<サーバー> Alice <秒> cmd > 記録`
  （先に Alice を op にする）。
- `norm.py <記録>`: 件ごとに並べ替えて出す。`cmp.py <BDS> <KDS>`: BDS だけの行（B）・KDS だけの行（K）を出す。
- ブロックの番号は `karo-worldgen rid <番号>...` で名前と状態にできる。

gt-join-2670 の cmd モードの擬似コマンド（`tools/gt-join-2670/main.go.patch`。tools/gt-join の main.go に当てる）:
- `!at x y z`: 立つ位置（目の高さ）。`!use <ホットバー> x y z [面]`: その場所の物でブロックを右クリック。
  BDS は InventoryTransaction の形のクリックを無視する。通るのは PlayerAuthInput の中（PerformItemInteraction）で、
  BlockRuntimeID に UpdateBlock で見た番号・HeldItem にサーバーが送ってきたままの物を入れた形。届くのは 6 ブロックほど。
- `!inv`: 持ち物を出す。`!sign x y z front|back 文字`: 開いた看板に文字を書く。

気をつけること:
- BDS は、何も起きなかったクリックのあとにブロックを送り直す（norm.py は「変わった」ものだけ出す）。
- KDS は壁越しのクリックを止める。的の面が立ち位置から見える並べ方にする。
- 雨で大釜に水がたまる・拾った物で持ち物が変わる、などは件の順で結果が変わる。gen.py は天気と時刻を止める。

- `!track <番号>`: 位置の台帳（ロードストーンコンパス）を問い合わせる。返事は「位置の台帳: action=… id=… map[…]」。
- 同じ tick に 2 か所以上変わると BDS は UpdateSubChunkBlocks で送る。これも「ブロック:」として出し、`!use` のブロック番号に使う
  （追っていないと番号が合わず、BDS は黙って断る）。

## 表の点検（defaults.py）

KDS の表の全ブロックを BDS に setblock させ、返ってきた番号が表にあるかを見る（版が上がって状態が増えたブロックを見つける）。
使い方は `defaults.py` の先頭。12/10 の 26.70.3 では、リピーター 2 種（locked）と足場（bottom）の 3 つが表に無かった。
