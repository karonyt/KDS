# KDS プラグイン

Endstone のプラグインの代わりに、KDS に JS のプラグインを入れる仕組み。本体は `src/plugins/mod.rs`。

- アドオンの ScriptAPI（`src/script`）とは別の QuickJS ランタイムで動く。アドオンの API（`@minecraft/server` など）は見えず、`kds` だけが渡される。
  アドオンの有無や `KARO_SCRIPTS` に左右されず、アドオンの文脈を汚さない。
- 動くのはゲームの main スレッド。受け取り手は短く済ませる（重い計算をしない）。ファイルの書き出しは KDS が別スレッドで行う。

## 置き方

```
<KARO_ROOT>/plugins/<名前>/plugin.json
<KARO_ROOT>/plugins/<名前>/main.js
```

`plugin.json`:

| 鍵 | 意味 |
|---|---|
| `main` | 読む JS（既定 `main.js`）。ふつうのスクリプトとして 1 回だけ評価する（モジュールではない） |
| `dataDirEnv` | 置き場に使う環境変数の名前（あれば） |
| `dataDir` | 置き場の既定（`~/` は HOME。相対なら KARO_ROOT から） |

## server.properties

| 鍵 | 既定 | 意味 |
|---|---|---|
| `plugins-enabled` | `false` | `true` で仕組みを起こす |
| `plugins-dir` | `plugins` | プラグインのフォルダ（相対なら KARO_ROOT から） |
| `plugin.<名前>.enabled` | `false` | `true` のプラグインだけ読む |
| `plugin.<名前>.data-dir` | （なし） | 置き場。`dataDirEnv` → `dataDir` → `plugins/<名前>/data` より先に使う |
| `plugin.<名前>.<鍵>` | | `kds.config("<鍵>")` で読める |

読み込みは起動のときだけ。変えたら再起動する。

## API（`kds`）

| 名前 | 説明 |
|---|---|
| `kds.name` / `kds.dataDir` | プラグインの名前・置き場の絶対の道 |
| `kds.log(msg)` | `[plugin <名前>] msg` をログへ |
| `kds.config(key)` | `plugin.<名前>.<key>` の値（無ければ undefined） |
| `kds.now()` | UNIX 時刻（秒・小数） |
| `kds.localTimeIso()` | 地方時 `2026-12-13T10:00:00+0900`（Python の `%Y-%m-%dT%H:%M:%S%z` と同じ） |
| `kds.sha1Hex(u8)` | Uint8Array の SHA-1（16 進） |
| `kds.on(event, fn)` | 受け取り手を置く（下の表） |
| `kds.spawnParticle(dim, name, x, y, z, player?)` | 粒を出す。dim は 0 地上・1 ネザー・2 エンド。player（名前）を渡すとその人だけ。次の tick に送る |
| `kds.watchParticles(prefix)` | 名前がこの頭で始まる粒を送る前に `particleSend` を呼ぶ |
| `kds.fs.readText(rel)` | 置き場の中のファイルを読む（無ければ undefined。すぐ読む） |
| `kds.fs.exists(rel)` | ある？ |
| `kds.fs.writeText(rel, text)` / `writeBytes(rel, u8)` | 書く（別スレッド・`.tmp` に書いて入れ替え・順番は守る） |
| `kds.fs.writePng(rel, w, h, rgbaU8)` | RGBA を PNG にして書く（別スレッド） |
| `kds.fs.remove(rel)` | 消す（別スレッド） |

`rel` は置き場からの相対の道だけ。`..` や絶対の道は断る（false / undefined）。

### 受け取り手

| event | 引数 | 返り値 |
|---|---|---|
| `playerJoin` | `{ player, skin }`（ワールドに入ったとき。Endstone の PlayerJoinEvent） | なし |
| `playerSkinChange` | `{ player, skin }`（ゲーム中の着せ替え） | なし |
| `particleSend` | `{ player, name }`（`watchParticles` した粒を、その人へ送る直前） | 文字列を返すと粒の名前をそれに替える |

- `player`: `{ name, xuid, locale }`（locale はクライアントの LanguageCode。例 `ja_JP`）
- `skin`: `{ id, width, height, persona, data }`（data は RGBA の Uint8Array。行は上から）

## 例

```js
// plugins/hello/main.js
kds.on("playerJoin", (ev) => {
  kds.log(`${ev.player.name} が入った（スキン ${ev.skin.width}x${ev.skin.height}）`);
  kds.fs.writeText(`last-join.txt`, `${ev.player.name} ${kds.localTimeIso()}\n`);
  kds.spawnParticle(0, "minecraft:heart_particle", 0, 80, 0, ev.player.name);
});
```

```properties
plugins-enabled=true
plugin.hello.enabled=true
```

