# karo だけのスクリプトのイベント: 釣り

BDS に無い、karo-server だけのイベント。決まり（入口 `globalThis.karo`・名前・`cancel`・費用）と一覧は `docs/karo-events.md`。
BDS では `globalThis.karo` が無いので、`globalThis.karo?.beforeEvents.fishCatch` の有無で見分ける。統合版・Java 版のどちらの人が釣っても出る。

```js
import { ItemStack } from "@minecraft/server";
const k = globalThis.karo;
if (k) {
    k.beforeEvents.fishCatch.subscribe((ev) => {
        if (ev.lootTable === "treasure" && 宝を禁止(ev.player)) ev.cancel = true;     // 何も渡さない
        if (ev.lootTable === "fish") { ev.itemStack = new ItemStack("minecraft:salmon", 2); ev.experience = 10; }  // 書き換えた物を渡す
    });
    k.afterEvents.fishCatch.subscribe((ev) => { /* 渡した物・経験値（書き換えのあと） */ });
    k.afterEvents.fishCast.subscribe((ev) => { /* 投げた */ });
    k.afterEvents.fishBite.subscribe((ev) => { /* かかった（浮きが沈んだ） */ });
}
```

| 名前 | いつ | 欄 | cancel・書き換え |
|---|---|---|---|
| `karo.beforeEvents.fishCatch` | かかっている間に巻いて獲物が決まった所（物が飛ぶ前）。生き物を引っかけて巻いたときも | `player`・`hook`（浮き）・`dimension`・`location`（浮きの位置）・`isInWater`（浮きが水に浮いているか。物が釣れるときはいつも true）・`itemStack`（写し。生き物のときは無し）・`hookedEntity`（引き寄せる生き物）・`lootTable`（`"fish"`・`"junk"`・`"treasure"`。生き物のときは無し）・`experience`（1〜6） | `cancel`: 物も経験値も渡さない（生き物は引き寄せない）。竿の耐久はいつもどおり減る。`itemStack` を変えるとその物を渡す（`undefined` で物なし）、`experience` を変えるとその量（0 で無し） |
| `karo.afterEvents.fishCatch` | 上で取り消されなかったとき（次の区切りで届く） | 上と同じ（書き換えたあとの値） | — |
| `karo.afterEvents.fishCast` | 竿を投げて浮きが出た | `player`・`hook`・`dimension`・`location`（投げた所） | — |
| `karo.afterEvents.fishBite` | 浮きが沈んだ（ActorEvent 13 と同じ時） | `player`・`hook`・`dimension`・`location` | — |

- before のハンドラの中は読むだけ（ほかの before と同じ）。チャットを出すなどは `system.run` で後に回す。`new ItemStack(...)` を作って入れるのはよい。
- 費用: どれも購読が無ければ JS を呼ばず、JSON も作らない（`src/game/mobs/fishing.rs` の `script_*`・番号は `src/script/kevents.rs` の `K::FISH_*`）。
- どの表から出たかを渡すため、釣りの表の上の段（がらくた 10−2×宝釣り・宝 5+2×宝釣り・魚 85−宝釣り）は `fishing.rs` で選んでから下の表を振る。重みは `fishing.json` を丸ごと振るのと同じ。
- 試験: `gt-join fishev`（`tools/gt-join/fishev.go`・パック `tools/gt-join/script-pack/KaroScriptFish`）。そのまま・取り消し・ダイヤ×3 と経験値 0 への書き換え。
