// karo-server の ScriptAPI の試験（gt-join scripts2）: 受け持ち 2 の残り。結果は「KT:s2 <名前> OK|NG <中身>」でプレイヤーへ返す。
//   !s2  … その場で確かめられるもの（実体の部品・アイテム・ポーション・カメラ・HUD・UI のクラス）
//   !s2b … イベント（効果の before・回復・体力・ゲームモードの before・入力の許可）。数 tick 待ってから返す
import { world, system, ItemStack, EntityTypes, EffectTypes, Potions, ItemComponentRegistry, EntityHealSource, AimAssistCategorySettings, AimAssistPresetSettings, LinearSpline } from "@minecraft/server";
import { CustomForm, MessageBox, Observable } from "@minecraft/server-ui";

const say = (p, s) => p.sendMessage("KT:s2 " + s);
const check = (p, name, ok, detail = "") => say(p, `${name} ${ok ? "OK" : "NG"} ${detail}`);
const tryv = (f) => { try { return f(); } catch (e) { return "ERR:" + e; } };
let reg;

system.beforeEvents.startup.subscribe((ev) => {
    reg = ev.itemComponentRegistry;
    reg.registerCustomComponent("kt:thing", { onUse() {} });
});

function s2(p) {
    check(p, "itemRegistry", reg instanceof ItemComponentRegistry);
    const l = p.location;
    const pig = p.dimension.spawnEntity("minecraft:pig", { x: l.x + 2, y: l.y, z: l.z });
    const mv = pig.getComponent("minecraft:movement");
    check(p, "movement", mv && mv.currentValue > 0 && mv.defaultValue > 0, `${mv?.currentValue}`);
    const nav = pig.getComponent("minecraft:navigation.walk");
    check(p, "navigation", !!nav && typeof nav.canPathOverWater === "boolean", `${nav?.canPathOverWater}`);
    const br = pig.getComponent("minecraft:breathable");
    check(p, "breathable", !!br && typeof br.totalSupply === "number", `${br?.totalSupply}`);
    const rd = pig.getComponent("minecraft:rideable");
    check(p, "rideable", !!rd && rd.seatCount >= 1, `${rd?.seatCount}`);
    check(p, "typeFamily", pig.getComponent("type_family")?.getTypeFamilies().includes("pig"));
    check(p, "components", pig.getComponents().length >= 5, `${pig.getComponents().length}`);
    const wolf = p.dimension.spawnEntity("minecraft:wolf", { x: l.x - 2, y: l.y, z: l.z });
    const tm = wolf.getComponent("minecraft:tameable");
    const tamed = tryv(() => tm.tame(p));
    check(p, "tame", tm && wolf.getComponent("minecraft:is_tamed") !== undefined || tm?.isTamed === true, `${tamed} ${tm?.isTamed} owner=${tm?.tamedToPlayerId === p.id}`);
    check(p, "entityTypes", EntityTypes.get("pig")?.id === "minecraft:pig" && EntityTypes.getAll().length > 50, `${EntityTypes.getAll().length}`);
    check(p, "effectTypes", EffectTypes.getAll().length > 20 && /^(minecraft:)?speed$/.test(EffectTypes.get("speed")?.getName()));
    const pick = new ItemStack("minecraft:diamond_pickaxe");
    check(p, "itemTags", pick.hasTag("minecraft:is_pickaxe") && pick.getTags().includes("minecraft:diamond_tier"), pick.getTags().join(","));
    const seeds = new ItemStack("minecraft:wheat_seeds");
    check(p, "compostable", seeds.getComponent("minecraft:compostable")?.compostingChance === 30, `${seeds.getComponent("minecraft:compostable")?.compostingChance}`);
    const pot = tryv(() => Potions.resolve("minecraft:strong_healing", "ThrownSplash"));
    check(p, "potions", pot?.typeId === "minecraft:splash_potion" && pot.getComponent("potion")?.potionEffectType.id === "minecraft:strong_healing", `${pot?.typeId}`);
    check(p, "healSource", new EntityHealSource("Heal").cause === "Heal");
    p.startItemCooldown("ender_pearl", 40);
    check(p, "cooldown", p.getItemCooldown("ender_pearl") > 0, `${p.getItemCooldown("ender_pearl")}`);
    check(p, "camera", tryv(() => { p.camera.setFov({ fov: 50, easeOptions: { easeTime: 0.5, easeType: "InOutQuad" } }); p.camera.clear(); return "ok"; }) === "ok");
    p.onScreenDisplay.setHudVisibility(0, [3]);
    const hid = p.onScreenDisplay.getHiddenHudElements();
    p.onScreenDisplay.resetHudElementsVisibility();
    check(p, "hud", hid.includes(3) && p.onScreenDisplay.getHiddenHudElements().length === 0, JSON.stringify(hid));
    const o = Observable.create(1);
    let got = 0;
    o.subscribe((v) => (got = v));
    o.setData(5);
    check(p, "observable", got === 5 && o.getData() === 5);
    check(p, "uiClasses", typeof CustomForm.create(p, "t").button === "function" && typeof MessageBox.create(p, "t").show === "function");
    p.chatNamePrefix = "[KT]";
    check(p, "chatPrefix", p.chatNamePrefix === "[KT]");
    p.chatNamePrefix = "";
    // エンダーチェストの中身（サーバーが持つ 27 か所）
    const ender = p.getComponent("minecraft:ender_inventory")?.container;
    if (ender) { ender.setItem(3, new ItemStack("minecraft:diamond", 7)); }
    check(p, "enderInventory", ender?.size === 27 && ender.getItem(3)?.amount === 7, `${ender?.size} ${ender?.getItem(3)?.amount}`);
    ender?.setItem(3, undefined);
    // バンドル・シュルカーボックスの中（ItemInventoryComponent）
    const bundle = new ItemStack("minecraft:bundle");
    const bc = bundle.getComponent("minecraft:inventory")?.container;
    bc?.addItem(new ItemStack("minecraft:stone", 16));
    const bundleOk = bc && bc.size === 64 && bc.getItem(0)?.typeId === "minecraft:stone" && bc.weight === 16;
    const tooHeavy = tryv(() => { bc.addItem(new ItemStack("minecraft:diamond_sword")); return "no"; });
    check(p, "bundleInventory", bundleOk && String(tooHeavy).startsWith("ERR"), `${bc?.size} ${bc?.getItem(0)?.typeId} w=${bc?.weight} ${tooHeavy}`);
    const box = new ItemStack("minecraft:red_shulker_box");
    const sc = box.getComponent("inventory")?.container;
    sc?.setItem(5, new ItemStack("minecraft:apple", 3));
    const back = tryv(() => box.getComponent("inventory").container.getItem(5)?.amount);
    check(p, "shulkerInventory", sc?.size === 27 && back === 3 && box.hasComponent("minecraft:inventory") && !pick.hasComponent("minecraft:inventory"), `${sc?.size} ${back}`);
    // 照準補助（独自の分類と設定を足して、プレイヤーに付ける）
    const aimOk = tryv(() => {
        const r = world.getAimAssist();
        const c = new AimAssistCategorySettings("kt:cat");
        c.defaultEntityPriority = 7;
        r.addCategory(c);
        const pr = new AimAssistPresetSettings("kt:pre");
        pr.defaultItemSettings = "kt:cat";
        r.addPreset(pr);
        p.getAimAssist().set({ presetId: "kt:pre" });
        const ok = p.getAimAssist().settings?.presetId === "kt:pre" && r.getPreset("kt:pre")?.identifier === "kt:pre" && r.getCategory("kt:cat")?.defaultEntityPriority === 7;
        p.getAimAssist().set(undefined);
        return ok;
    });
    check(p, "aimAssist", aimOk === true, `${aimOk}`);
    const csi = p.clientSystemInfo;
    check(p, "clientSystemInfo", !!csi && typeof csi.maxRenderDistance === "number" && typeof csi.platformType === "string", `${csi?.maxRenderDistance} ${csi?.platformType}`);
    const badSpline = tryv(() => { const s = new LinearSpline(); s.controlPoints = [{ x: 0, y: 0, z: 0 }]; p.camera.playAnimation(s, { totalTimeSeconds: 1, animation: { progressKeyFrames: [], rotationKeyFrames: [{ rotation: { x: 0, y: 0, z: 0 }, timeSeconds: 1 }] } }); return "no"; });
    check(p, "splineCheck", String(badSpline).includes("First rotation key frame"), `${badSpline}`);
    pig.remove();
    wolf.remove();
    say(p, "end");
}

// ---- イベント ----
const seen = {};
const mark = (k, v) => (seen[k] = v ?? true);
world.beforeEvents.effectAdd.subscribe((e) => { if (e.effectType === "haste") e.cancel = true; else if (e.effectType === "slowness") e.duration = 400; });
world.beforeEvents.entityHeal.subscribe((e) => { mark("healB", `${e.healSource.cause}:${e.healing}`); });
world.afterEvents.entityHeal.subscribe((e) => { if (e.healedEntity.typeId === "minecraft:player") mark("heal", `${e.healSource.cause}:${e.healing}`); });
world.afterEvents.entityHealthChanged.subscribe((e) => { if (e.entity.typeId === "minecraft:player") mark("health", `${e.oldValue}->${e.newValue}`); });
world.beforeEvents.playerGameModeChange.subscribe((e) => { if (e.player.hasTag("s2gm")) { e.cancel = true; mark("gmB", `${e.fromGameMode}->${e.toGameMode}`); } });
world.afterEvents.playerInputPermissionCategoryChange.subscribe((e) => mark("perm", `${e.category}:${e.enabled}`));

// before は JS の中（入れ子）からは呼ばないので、効果とゲームモードの before はクライアントのコマンド（gt-join の /effect・/gamemode）で起こし、!s2c で確かめる
function s2b(p) {
    p.runCommand("gamemode survival @s");
    p.inputPermissions.setPermissionCategory(6, false);
    p.inputPermissions.setPermissionCategory(6, true);
    p.applyDamage(6);
    system.runTimeout(() => {
        p.addEffect("instant_health", 1, { amplifier: 0 });
        system.runTimeout(() => {
            check(p, "inputPerm", seen.perm === "6:true", `${seen.perm}`);
            check(p, "entityHealB", !!seen.healB, `${seen.healB}`);
            check(p, "entityHeal", !!seen.heal, `${seen.heal}`);
            check(p, "healthChanged", !!seen.health, `${seen.health}`);
            p.addTag("s2gm");
            say(p, "endb");
        }, 10);
    }, 12);
}

function s2c(p) {
    p.removeTag("s2gm");
    check(p, "effectAddB.cancel", p.getEffect("haste") === undefined);
    check(p, "effectAddB.duration", p.getEffect("slowness")?.duration > 200, `${p.getEffect("slowness")?.duration}`);
    check(p, "gameModeB.cancel", seen.gmB !== undefined && p.getGameMode() === "Survival", `${seen.gmB} ${p.getGameMode()}`);
    p.removeEffect("slowness");
    p.runCommand("gamemode creative @s");
    say(p, "endc");
}

// エンダーチェスト（ゲームの側）: 中身をスクリプトで入れ、横にエンダーチェストを置いて位置を返す。gt-join が開いて中身を見る
function s2e(p) {
    p.getComponent("minecraft:ender_inventory").container.setItem(3, new ItemStack("minecraft:diamond", 7));
    const l = p.location, x = Math.floor(l.x) + 2, y = Math.floor(l.y), z = Math.floor(l.z);
    p.dimension.getBlock({ x, y, z }).setType("minecraft:ender_chest");
    p.dimension.getBlock({ x, y: y + 1, z }).setType("minecraft:air");
    p.dimension.getBlock({ x: x + 1, y, z }).setType("minecraft:stone");
    p.getComponent("inventory").container.setItem(0, new ItemStack("minecraft:stick", 1));
    seen.useStart = 0; seen.useStop = 0; seen.iwbFirst = 0; seen.iwbRepeat = 0;
    say(p, `ender ${x},${y},${z}`);
    say(p, "ende");
}
world.afterEvents.itemStartUseOn.subscribe(() => { seen.useStart = (seen.useStart ?? 0) + 1; });
world.afterEvents.itemStopUseOn.subscribe(() => { seen.useStop = (seen.useStop ?? 0) + 1; });
world.afterEvents.playerInteractWithBlock.subscribe((e) => { if (e.isFirstEvent) seen.iwbFirst = (seen.iwbFirst ?? 0) + 1; else seen.iwbRepeat = (seen.iwbRepeat ?? 0) + 1; });
// 開いて閉じたあと: 中身が残っているか・押した数（エンダーチェストを開いた 1 回 ＋ 石に 1 回押して 5 回繰り返し = 始め 2・終わり 2・1 回目 2・繰り返し 5）
function s2f(p) {
    const c = p.getComponent("minecraft:ender_inventory").container;
    check(p, "enderKeep", c.getItem(3)?.amount === 7, `${c.getItem(3)?.amount}`);
    c.setItem(3, undefined);
    check(p, "useOnHold", seen.useStart === 2 && seen.useStop === 2 && seen.iwbFirst === 2 && seen.iwbRepeat === 5, `start=${seen.useStart} stop=${seen.useStop} first=${seen.iwbFirst} repeat=${seen.iwbRepeat}`);
    say(p, "endf");
}

world.beforeEvents.chatSend.subscribe((ev) => {
    const m = ev.message.trim();
    const f = { "!s2": s2, "!s2b": s2b, "!s2c": s2c, "!s2e": s2e, "!s2f": s2f }[m];
    if (!f) return;
    ev.cancel = true;
    const p = ev.sender;
    system.run(() => { try { f(p); } catch (e) { say(p, `crash NG ${e} ${e?.stack ?? ""}`); say(p, { "!s2": "end", "!s2b": "endb", "!s2c": "endc", "!s2e": "ende", "!s2f": "endf" }[m]); } });
});
