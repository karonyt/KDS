# karo.display（その人にだけ見せる表示）

karo-server だけの API。`globalThis.karo.display`（BDS には無い。`globalThis.karo?.display` で見分ける）。
どれも Player を 1 人指定して、その人の接続にだけパケットを送る。型は `docs/karo-display.d.ts`、
実装は `src/script/kdisplay.rs`（Rust）・`src/script/js/api/99-karo-display.js`（JS）。試験は `tools/gt-join/kdisp.go`（パック `script-pack/KaroScriptDisp`）。

`duration` は tick（20 tick = 1 秒）。書かない・0 はふつう。

| API | 送るもの | 例 |
|---|---|---|
| `popup(player, message, { duration? })` | Text 3（Popup） | `karo.display.popup(p, "残り 10 秒")` |
| `jukeboxPopup(player, message, { duration? })` | Text 4（JukeboxPopup） | `karo.display.jukeboxPopup(p, { translate: "record.nowPlaying", with: ["曲"] })` |
| `tip(player, message, { duration? })` | Text 5（Tip） | `karo.display.tip(p, "ヒント", { duration: 100 })` |
| `system(player, message)` | Text 6（System） | `karo.display.system(p, { translate: "k.s" })` |
| `toast(player, title, message)` | ToastRequest 186 | `karo.display.toast(p, "実績", "初めての建国")` |
| `bossBar.set(player, id, { title, percent, color, style, duration })` | 仮のエンティティ（AddActor）＋ BossEvent 0・4・5・6 | `karo.display.bossBar.set(p, "war", { title: "戦争", percent: 0.4, color: "Red" })` |
| `bossBar.setTitle/setPercent/setColor/remove/clear/getAll` | BossEvent 4・5・6・2 ＋ RemoveActor | `karo.display.bossBar.remove(p, "war")` |
| `scoreboard.setSlot(player, slot, { displayName, sortOrder, scores, duration })` | SetDisplayObjective（仮の目的 `karo:pp_<枠>`）＋ SetScore | `karo.display.scoreboard.setSlot(p, "Sidebar", { displayName: "所持金", scores: [["円", 1200]] })` |
| `scoreboard.setScore/setScores/removeScore/clearSlot/getSlot` | SetScore・RemoveObjective＋共通の表示 | `karo.display.scoreboard.clearSlot(p, "Sidebar")` |
| `title.clear/reset/setTimes` | SetTitle 0・1・5 | `karo.display.title.setTimes(p, { fadeInDuration: 5, stayDuration: 40, fadeOutDuration: 5 })` |
| `npcDialogue.open(player, { id, npcName, text, buttons, entity?, sceneName?, duration? })` | AddActor（仮の NPC）か SetActorData ＋ NPCDialogue | 返事は `karo.afterEvents.npcDialogueResponse` |
| `npcDialogue.close(player)` | NPCDialogue 1 | |
| `serverSettings.set(player, id, ModalFormData, { icon? })`・`setDefault`・`clear`・`clearDefault` | ServerSettingsRequest(102) に ServerSettingsResponse(103) | 返事は `karo.afterEvents.serverSettingsResponse` |

イベント（`karo.afterEvents`）:
- `npcDialogueResponse` `{ player, id, canceled, selection? }`（ボタンの番号。閉じた・サーバーが閉じた・duration は canceled）
- `serverSettingsResponse` `{ player, id, canceled, formValues? }`（ModalFormResponse.formValues と同じ並び）

決まり:
- 文字: RawMessage は `{text}` だけのもの（つないで 1 つの文字に）か `{translate, with: 文字[]}`。Tip・System は Text に引数の欄が無いので、引数は断る。引数は 4 つまで（gophertunnel の上限）。空の文字は断る。
- ボスバー: 1 本ごとに見えない仮のエンティティ（slime・透明・AI なし・音なし・大きさ 0）を作り、その人の足もとの 10 マス下へ動かす（足もとに置くと、客が「体がじゃま」と見て足元にブロックを置けない。#1630）。0（出す）を 1 秒ごとに送り直す。次元を移ったら 40 tick あとに作り直す。抜けたら忘れる。ロード画面なしの移動は moving.rs が消す。死んでも消さない（1 秒ごとの 0 で出し直す）。
- スコアの上書き: 上書き中の枠には、全員共通の setdisplay を送らない（cmd_score.rs）。外すと共通の表示を送り直す。行の名前は文字か Player（Player はいる間だけ changeplayer で出る）。
- NPC の画面: entity を書けばそのエンティティに、その人にだけ NPC の印（39 HasNPC・41 Actions）を付けて開き、終わったら印を外す。書かなければその人にだけ見える仮の NPC。
- 設定画面: クライアントが開いたとき（ServerSettingsRequest）に、その人の分か全員の既定のフォームを返す。どちらも無ければ何も返さない。
