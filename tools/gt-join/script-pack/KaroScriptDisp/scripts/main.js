// karo-server の karo.display の試験（gt-join kdisp）。/scriptevent kd:<段> で 1 段ずつ動かし、「KD:…」で全員へ返す。
import { world, system, DisplaySlotId, ObjectiveSortOrder } from "@minecraft/server";
import { ModalFormData } from "@minecraft/server-ui";

const say = (s) => world.sendMessage("KD:" + s);
const k = globalThis.karo;
const tryIt = (name, f) => { try { const r = f(); say(`${name} ${JSON.stringify(r ?? null)}`); } catch (e) { say(`${name} err ${e?.name}:${e?.message}`); } };

if (!k?.display) {
    system.run(() => say("nodisplay"));
} else {
    const d = k.display;
    k.afterEvents.npcDialogueResponse.subscribe((e) => say(`npcres ${e.player.name} id=${e.id} canceled=${e.canceled} sel=${e.selection}`));
    k.afterEvents.serverSettingsResponse.subscribe((e) => say(`ssres ${e.player.name} id=${e.id} canceled=${e.canceled} values=${JSON.stringify(e.formValues)}`));
    system.afterEvents.scriptEventReceive.subscribe((e) => {
        const p = e.sourceEntity ?? world.getPlayers()[0];
        if (!p) return;
        switch (e.id) {
            case "kd:text":
                tryIt("popup", () => d.popup(p, "P1"));
                tryIt("popupT", () => d.popup(p, { translate: "k.p", with: ["a", "b"] }));
                tryIt("juke", () => d.jukeboxPopup(p, { rawtext: [{ text: "J" }, { text: "1" }] }));
                tryIt("tip", () => d.tip(p, "T1"));
                tryIt("system", () => d.system(p, "S1"));
                tryIt("systemT", () => d.system(p, { translate: "k.s" }));
                tryIt("tipBad", () => d.tip(p, { translate: "k.t", with: ["x"] }));
                tryIt("popupMany", () => d.popup(p, { translate: "k.m", with: ["1", "2", "3", "4", "5"] }));
                tryIt("empty", () => d.popup(p, ""));
                break;
            case "kd:toast":
                tryIt("toast", () => d.toast(p, "題", "本文"));
                break;
            case "kd:bar1":
                tryIt("barA", () => d.bossBar.set(p, "a", { title: "A", percent: 0.5, color: "Red", style: "Notched10" }));
                tryIt("barB", () => d.bossBar.set(p, "b", { title: "B" }));
                break;
            case "kd:bar2":
                tryIt("barA2", () => d.bossBar.setPercent(p, "a", 0.25));
                tryIt("barA3", () => d.bossBar.setTitle(p, "a", "A2"));
                tryIt("barB-", () => d.bossBar.remove(p, "b"));
                tryIt("barAll", () => d.bossBar.getAll(p));
                break;
            case "kd:bar3":
                tryIt("barClear", () => d.bossBar.clear(p));
                tryIt("barAll2", () => d.bossBar.getAll(p));
                break;
            case "kd:sb1": {
                const o = world.scoreboard.getObjective("common") ?? world.scoreboard.addObjective("common", "Common");
                o.setScore("x", 1);
                world.scoreboard.setObjectiveAtDisplaySlot(DisplaySlotId.Sidebar, { objective: o, sortOrder: ObjectiveSortOrder.Descending });
                say("sb common");
                break;
            }
            case "kd:sb2":
                tryIt("sbSet", () => d.scoreboard.setSlot(p, DisplaySlotId.Sidebar, { displayName: "Mine", sortOrder: ObjectiveSortOrder.Ascending, scores: [["行1", 3], [p, 5]] }));
                tryIt("sbBelow", () => d.scoreboard.setSlot(p, "BelowName", { displayName: "HP", scores: { 名前: 9 } }));
                break;
            case "kd:sb3": {
                // 上書き中の枠に、全員共通の表示を出し直す（この人には届かないはず）
                const o = world.scoreboard.getObjective("common");
                world.scoreboard.setObjectiveAtDisplaySlot(DisplaySlotId.Sidebar, { objective: o, sortOrder: ObjectiveSortOrder.Ascending });
                tryIt("sbAdd", () => d.scoreboard.setScore(p, "Sidebar", "行2", 7));
                tryIt("sbDel", () => d.scoreboard.removeScore(p, "Sidebar", "行1"));
                tryIt("sbGet", () => { const s = d.scoreboard.getSlot(p, "Sidebar"); return { ...s, scores: s.scores.map((x) => [typeof x.participant === "string" ? x.participant : x.participant.name, x.score]) }; });
                tryIt("sbNo", () => d.scoreboard.setScore(p, "List", "z", 1));
                break;
            }
            case "kd:sb4":
                tryIt("sbClear", () => d.scoreboard.clearSlot(p, "Sidebar"));
                tryIt("sbClearAll", () => d.scoreboard.clearSlot(p));
                tryIt("sbGet2", () => d.scoreboard.getSlot(p, "Sidebar"));
                break;
            case "kd:title":
                tryIt("tclear", () => d.title.clear(p));
                tryIt("treset", () => d.title.reset(p));
                tryIt("ttimes", () => d.title.setTimes(p, { fadeInDuration: 1, stayDuration: 2, fadeOutDuration: 3 }));
                break;
            case "kd:npc1":
                tryIt("npc1", () => d.npcDialogue.open(p, { id: "q1", npcName: "案内", text: "どれ？", buttons: ["はい", "いいえ"] }));
                break;
            case "kd:npc2":
                tryIt("npc2", () => d.npcDialogue.open(p, { id: "q2", npcName: "案内2", text: "閉じて", buttons: ["OK"] }));
                break;
            case "kd:npc3":
                tryIt("npc3", () => d.npcDialogue.open(p, { id: "q3", npcName: "案内3", text: "サーバーが閉じる", buttons: [] }));
                system.runTimeout(() => tryIt("npcClose", () => d.npcDialogue.close(p)), 10);
                break;
            case "kd:ss":
                tryIt("ss", () => d.serverSettings.set(p, "s1", new ModalFormData().title("設定").toggle("音", { defaultValue: true }).label("説明").slider("量", 0, 10), { icon: "textures/items/apple" }));
                break;
            case "kd:dur":
                tryIt("popD", () => d.popup(p, "PD", { duration: 50 }));
                tryIt("tipD", () => d.tip(p, "TD", { duration: 30 }));
                tryIt("sysD", () => d.system(p, "SD", { duration: 60 }));
                tryIt("barT", () => d.bossBar.set(p, "t", { title: "T", duration: 40 }));
                tryIt("sbT", () => d.scoreboard.setSlot(p, "List", { displayName: "L", scores: [["a", 1]], duration: 40 }));
                tryIt("npcT", () => d.npcDialogue.open(p, { id: "qd", text: "x", buttons: ["a"], duration: 40 }));
                tryIt("durBad", () => d.popup(p, "x", { duration: -1 }));
                break;
            case "kd:dim":
                tryIt("barD", () => d.bossBar.set(p, "d", { title: "D", percent: 1 }));
                break;
        }
    });
    system.run(() => say("ready"));
}
