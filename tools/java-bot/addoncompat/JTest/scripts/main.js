// java-addon-compat の試験: /scriptevent jt:<何> で表示の部品を 1 つずつ出し、何が起きたかを console に書く
import { world, system } from "@minecraft/server";
import { ActionFormData, ModalFormData, MessageFormData } from "@minecraft/server-ui";
const log = (m) => { console.error("[JT] " + m); try { world.getDimension("overworld").runCommand(`tellraw @a {"rawtext":[{"text":"[JTLOG] ${String(m).replace(/["\\]/g, "")}"}]}`); } catch {} };
const K = () => globalThis.karo;
system.afterEvents.scriptEventReceive.subscribe((ev) => {
  const p = ev.sourceEntity; if (!p || p.typeId !== "minecraft:player") return;
  const id = ev.id.replace(/^jt:/, ""); const msg = ev.message;
  try {
    switch (id) {
      case "action": new ActionFormData().title("JTアクション").body("本文").button("ボタン1").button("ボタン2").show(p).then((r) => log(`action ${p.name} sel=${r.selection} canceled=${r.canceled} reason=${r.cancelationReason}`)); break;
      case "modal": new ModalFormData().title("JTモーダル").textField("名前", "ここ", { defaultValue: "abc" }).toggle("スイッチ", { defaultValue: true }).slider("数", 0, 10, { valueStep: 1, defaultValue: 3 }).dropdown("選ぶ", ["あ", "い", "う"], { defaultValueIndex: 1 }).show(p).then((r) => log(`modal ${p.name} values=${JSON.stringify(r.formValues)} canceled=${r.canceled}`)); break;
      case "message": new MessageFormData().title("JTメッセージ").body("はい？").button1("はい").button2("いいえ").show(p).then((r) => log(`message ${p.name} sel=${r.selection} canceled=${r.canceled}`)); break;
      case "title": p.onScreenDisplay.setTitle("JTタイトル", { subtitle: "JTサブ", fadeInDuration: 5, stayDuration: 60, fadeOutDuration: 5 }); log("title"); break;
      case "actionbar": p.onScreenDisplay.setActionBar("JTアクションバー"); log("actionbar"); break;
      case "bossbar": log("bossbar " + K()?.display?.bossBar?.set(p, "jt", { title: "JTボスバー", percent: 0.4, color: "Red", duration: 200 })); break;
      case "bossbar2": log("bossbar2 " + K()?.display?.bossBar?.setPercent(p, "jt", 0.8) + K()?.display?.bossBar?.setTitle(p, "jt", "JTボスバー2")); break;
      case "bossbar0": log("bossbar0 " + K()?.display?.bossBar?.remove(p, "jt")); break;
      case "tip": log("tip " + K()?.display?.tip(p, "JTチップ")); break;
      case "popup": log("popup " + K()?.display?.popup(p, "JTポップアップ")); break;
      case "jukebox": log("jukebox " + K()?.display?.jukeboxPopup(p, "JTジュークボックス")); break;
      case "toast": log("toast " + K()?.display?.toast(p, "JTトースト題", "JTトースト本文")); break;
      case "sidebar": log("sidebar " + K()?.display?.scoreboard?.setSlot(p, "Sidebar", { displayName: "JTサイドバー", scores: { "行あ": 3, "行い": 1 } })); break;
      case "belowname": log("belowname " + K()?.display?.scoreboard?.setSlot(p, "BelowName", { displayName: "HP", scores: [[p, 20]] })); break;
      case "npc": log("npc " + K()?.display?.npcDialogue?.open(p, { id: "jtnpc", npcName: "JTのNPC", text: "JTのNPCの話", buttons: ["はい", "いいえ"] })); break;
      case "settings": { const f = new ModalFormData().title("JT設定").toggle("JT切替", { defaultValue: false }); log("settings " + K()?.display?.serverSettings?.set(p, "jtset", f)); break; }
      case "fade": p.camera.fade({ fadeTime: { fadeInTime: 0.5, holdTime: 1, fadeOutTime: 0.5 }, fadeColor: { red: 0, green: 0, blue: 0 } }); log("fade"); break;
      case "camera": p.camera.setCamera("minecraft:free", { location: { x: p.location.x, y: p.location.y + 10, z: p.location.z }, rotation: { x: 90, y: 0 } }); log("camera set"); break;
      case "camera0": p.camera.clear(); log("camera clear"); break;
      case "sound": p.playSound("random.levelup", { volume: 1, pitch: 1 }); try { world.playSound("note.pling", p.location); } catch (e) { log("world.playSound " + e); } p.dimension.playSound?.("note.harp", p.location); log("sound"); break;
      case "particle": p.dimension.spawnParticle("minecraft:villager_happy", p.location); p.dimension.spawnParticle("minecraft:heart_particle", p.location); log("particle"); break;
      case "nametag": { const e = p.dimension.spawnEntity("minecraft:pig", p.location); e.nameTag = "JT名前§c赤"; log("nametag pig " + e.id); break; }
      case "mynametag": p.nameTag = "§6[JT]§r" + p.name; log("mynametag"); break;
      case "inputperm": p.inputPermissions.setPermissionCategory(2, false); system.runTimeout(() => p.inputPermissions.setPermissionCategory(2, true), 60); log("inputperm movement off 3s"); break;
      case "knock": p.applyKnockback({ x: 1, z: 0 }, 0.6); log("knock"); break;
      case "impulse": p.applyImpulse({ x: 0, y: 1, z: 0 }); log("impulse"); break;
      case "effect": p.addEffect("speed", 200, { amplifier: 1 }); log("effect"); break;
      case "locale": log(`locale ${p.name} ${p.clientSystemInfo.locale} platform=${p.clientSystemInfo.platformType} input=${p.inputInfo?.lastInputModeUsed}`); break;
      case "hud": p.onScreenDisplay.setHudVisibility(0, [1]); system.runTimeout(() => p.onScreenDisplay.resetHudElementsVisibility(), 60); log("hud hide"); break;
      case "chat": p.sendMessage({ rawtext: [{ text: "JT生 " }, { translate: "item.diamond.name" }] }); log("chat"); break;
      case "fog": p.runCommand("fog @s push minecraft:fog_crimson_forest jt"); log("fog"); break;
    }
  } catch (e) { log(`${id} エラー ${e}`); }
});
for (const n of ["itemUse", "itemStartUse", "itemStopUse", "itemReleaseUse", "itemCompleteUse", "playerInteractWithBlock", "playerInteractWithEntity", "playerPlaceBlock", "playerBreakBlock", "entityHitBlock", "entityHitEntity", "playerButtonInput", "playerHotbarSelectedSlotChange", "itemStartUseOn", "playerEmote", "playerGameModeChange", "entityHurt"]) {
  try { world.afterEvents[n]?.subscribe((ev) => { const who = ev.source ?? ev.player ?? ev.damagingEntity ?? ev.hurtEntity; log(`ev ${n} ${who?.name ?? who?.typeId ?? ""} item=${ev.itemStack?.typeId ?? ev.beforeItemStack?.typeId ?? ""} block=${ev.block?.typeId ?? ev.brokenBlockPermutation?.type?.id ?? ""} target=${ev.target?.typeId ?? ev.hitEntity?.typeId ?? ""} btn=${ev.button ?? ""}/${ev.newButtonState ?? ""}`); }); } catch (e) { log("sub " + n + " " + e); }
}
try { K()?.afterEvents?.npcDialogueResponse?.subscribe((e) => log(`npc response ${e.player?.name} ${e.id} sel=${e.selection} canceled=${e.canceled}`)); } catch (e) { log("npc sub " + e); }
try { K()?.afterEvents?.serverSettingsResponse?.subscribe((e) => log(`settings response ${e.player?.name} ${e.id} ${JSON.stringify(e.formValues)}`)); } catch (e) {}
world.beforeEvents.chatSend?.subscribe((e) => log(`chat ${e.sender.name}: ${e.message}`));
