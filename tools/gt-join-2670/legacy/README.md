# 防具・左手が外せない件（12/17）の試験

gt-join-2670 の `legacy` モード（`../legacy.go`・`../legacy-main.go.patch`）で、本物のクライアントと同じ
LegacyRequestID・LegacySetItemSlots つきの取引を送り、サーバー（BDS 1.26.70.3・KDS）の返事を比べる。

- 作業フォルダ（既定 `/srv/bulk/work/legacy-inv`。`LEGACY_WORK` で変える）: `kroot`（KARO_ROOT）・`w-k0`（ワールド）・
  `packs/InvSync`（下の `InvSync` の写し）・`gtj-legacy`（ボット）・`karo-gate`（入口）・`bds/`（BDS の写し。`BDS` で指す）。
- ボットの作り方: `/srv/bulk/work/gt-join-2670` を写し、`legacy.go` を置き、`legacy-main.go.patch` を当てて `go build -o gtj-legacy .`
- `runb.sh <印> [秒]`: BDS で流す。`runk.sh <karo-server> <印> [秒]`: KDS で流す（スクリプトなし）。
- `runks.sh <karo-server> <印> [秒]`: KDS を `InvSync`（アドオンと同じ書き換えをするスクリプト）つきで起こして流す。
- `runres2.sh <古い karo-server> <新しい karo-server> <karo-gate> <印>`: 入口つきで、古い版から新しい版へ止めずに入れ替える。
- 場面は `KARO_LEGACY=`（, 区切り）で選ぶ。`KARO_LEGACY_NOTP=1` を付ける（付けないと /tp して埋まる）。
  - BDS と比べる: `wf30,wfauth,wfnoslots,wfother,wfswap,wfreset,equipL,swapL,resetsame,resetvar,eqtake,snow,fail`
  - クライアントの模型（同じ物では番号を書き換えない・左手の InventorySlot を無視する）での通し: `cm`（runks.sh で）。
    「判定」の行が ○（1 回で通った）・△（何回目かで通った）・×（ずっと断られる = 外せない）。
  - `mismatch`（InventoryMismatch）・`resume`（runres2.sh が使う）

例: `KARO_LEGACY=cm,mismatch ./runks.sh /srv/bulk/work/kds-batch/karo-server-6838f9e3 t1 215 | grep 判定`
