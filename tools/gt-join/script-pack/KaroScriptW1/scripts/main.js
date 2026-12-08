// karo-server の ScriptAPI の試験（gt-join sw1: 受け持ち 1 のワールド側）。
// チャットの「?w1」で順に試し、「KTW1:ok 名前」「KTW1:ng 名前: 中身」、最後に「KTW1:done 合格/全部」を返す。
// 待つもの（出来事・独自ブロックの onTick・gametest）は最後に 60 tick 待ってから見る。
import { world, system, BlockPermutation, BlockStates, ItemStack, CameraShakeType } from "@minecraft/server";
import * as gt from "@minecraft/server-gametest";
import { dedicatedServer } from "@minecraft/server-admin";

const say = (p, s) => p.sendMessage("KTW1:" + s);

// 独自ブロックのコンポーネント（kt:ticker の kt:counter。onTick ごとに step を足す）
let ticks = 0, stepSeen = 0;
// kt:rsin の onRedstoneUpdate（redstone の強さ・前の強さ・最初か）
const rs = [];
// 出来事は読み込みのときに購読しておく（天気・ゲームルールは購読してからの変化だけを見るため）
const ev = { gr: 0, wa: 0, piston: 0, bex: 0 };
world.afterEvents.gameRuleChange.subscribe((e) => { if (e.rule === "doDayLightCycle") ev.gr++; });
world.afterEvents.weatherChange.subscribe(() => ev.wa++);
world.afterEvents.pistonActivate.subscribe((e) => { if (e.block && typeof e.isExpanding === "boolean") ev.piston++; });
world.afterEvents.blockExplode.subscribe((e) => { if (e.explodedBlockPermutation) ev.bex++; });
system.beforeEvents.startup.subscribe((ev) => {
    ev.blockComponentRegistry.registerCustomComponent("kt:counter", {
        onTick(e, p) { ticks++; stepSeen = p.params?.step ?? -1; },
    });
    ev.blockComponentRegistry.registerCustomComponent("kt:rs", {
        onRedstoneUpdate(e) { rs.push([e.powerLevel, e.previousPowerLevel, e.firstUpdate]); },
    });
});

// gametest（/scriptevent gametest:run kt:place で動かす）
let gtResult = "";
gt.register("kt", "place", (test) => {
    test.setBlockType("minecraft:gold_block", { x: 1, y: 1, z: 1 });
    test.succeedWhenBlockPresent("minecraft:gold_block", { x: 1, y: 1, z: 1 });
}).maxTicks(40).batch("kt_batch");
gt.setAfterBatchCallback("kt_batch", () => { gtResult = gtResult || "after"; });

function runAll(p) {
    const results = [];
    const t = (name, f) => {
        const t0 = Date.now();
        try {
            const r = f();
            if (r === true) results.push(["ok", name]);
            else results.push(["ng", `${name}: ${JSON.stringify(r)}`]);
        } catch (e) {
            results.push(["ng", `${name}: 投げた ${e?.message ?? e}`]);
        }
        if (Date.now() - t0 > 50) console.log(`KTW1 遅い ${Date.now() - t0}ms ${name}`);
    };
    const dim = p.dimension;
    const base = { x: Math.floor(p.location.x) + 6, y: Math.floor(p.location.y), z: Math.floor(p.location.z) + 6 };
    const at = (dx, dy, dz) => ({ x: base.x + dx, y: base.y + dy, z: base.z + dz });

    t("BlockPermutation のタグ（stone・石のツルハシで掘れる）", () => {
        const s = BlockPermutation.resolve("minecraft:stone");
        return (s.hasTag("stone") && s.getTags().length > 0 && !s.hasTag("wood")) || s.getTags();
    });
    t("Block の光・地図の色・水浸し", () => {
        dim.setBlockType(at(0, 0, 0), "minecraft:oak_slab");
        const b = dim.getBlock(at(0, 0, 0));
        b.setWaterlogged(true);
        const c = dim.getBlock(at(0, -1, 0)).getMapColor();
        return (b.isWaterlogged === true && typeof b.getLightLevel() === "number" && typeof b.getSkyLightLevel() === "number" && c && typeof c.red === "number") || [b.isWaterlogged, c];
    });
    t("getPackSettings（manifest の settings の既定値）", () => {
        const s = world.getPackSettings();
        return (s["kt:flag"] === true && s["kt:level"] === 4) || s;
    });
    t("BlockStates.get・getAll", () => {
        const s = BlockStates.get("facing_direction");
        return (!!s && s.validValues.length >= 4 && BlockStates.getAll().length > 50) || s;
    });
    t("GameRules の読み書き", () => {
        const g = world.gameRules;
        const v = g.doDayLightCycle;
        g.doDayLightCycle = !v;
        system.runTimeout(() => { world.gameRules.doDayLightCycle = v; }, 5);
        return typeof v === "boolean" || v;
    });
    t("天気を変える（weatherChange は後で見る）", () => { dim.setWeather("Rain", 200); return true; });
    t("StructureManager の作る・置く・消す", () => {
        const sm = world.structureManager;
        try { sm.delete("kt:s1"); } catch {}
        const s = sm.createEmpty("kt:s1", { x: 2, y: 2, z: 2 });
        s.setBlockPermutation({ x: 1, y: 0, z: 1 }, BlockPermutation.resolve("minecraft:diamond_block"));
        const same = sm.get("kt:s1");
        sm.place("kt:s1", dim, at(3, 0, 0));
        const b = dim.getBlock(at(4, 0, 1));
        const ok = same && same.size.x === 2 && b?.typeId === "minecraft:diamond_block";
        sm.delete("kt:s1");
        return (ok && !sm.get("kt:s1")) || [same?.size, b?.typeId];
    });
    t("LootTableManager（石→丸石・ゾンビの表）", () => {
        const lm = world.getLootTableManager();
        const a = lm.generateLootFromBlockType("minecraft:stone", new ItemStack("minecraft:diamond_pickaxe"));
        const z = lm.getLootTable("entities/zombie");
        const e = lm.generateLootFromEntityType("minecraft:zombie");
        return (a.length === 1 && a[0].typeId === "minecraft:cobblestone" && !!z && Array.isArray(e)) || [a.map((x) => x.typeId), !!z, e];
    });
    t("server-admin の allowList・levelStorage", () => {
        const al = dedicatedServer.allowList;
        const ls = dedicatedServer.levelStorage;
        ls.saveHold();
        const files = ls.saveQuery();
        ls.saveResume();
        return (al.contains("kt_nobody_x") === false && typeof al.enabled === "boolean" && files.length > 0 && typeof files[0].fileSize === "number") || files.length;
    });
    t("独自ブロック kt:ticker を置く（onTick は後で見る）", () => {
        dim.setBlockType(at(0, 0, 4), "kt:ticker");
        return dim.getBlock(at(0, 0, 4))?.typeId === "kt:ticker" || dim.getBlock(at(0, 0, 4))?.typeId;
    });
    t("jigsaw の processors（rule で苔むした石レンガ・block_ignore のガラスは置かない）と terrain_matching", () => {
        const sm = world.structureManager;
        try { sm.delete("kt:jp"); } catch {}
        const s = sm.createEmpty("kt:jp", { x: 3, y: 1, z: 3 });
        for (let x = 0; x < 3; x++) for (let z = 0; z < 3; z++) s.setBlockPermutation({ x, y: 0, z }, BlockPermutation.resolve(x === 1 && z === 1 ? "minecraft:glass" : "minecraft:stone_bricks"));
        s.saveToWorld();
        const r0 = at(10, 3, 10);
        sm.placeJigsawStructure("kt:js_r", dim, r0, { ignoreStartHeight: true });
        const b = (l) => dim.getBlock(l)?.typeId;
        const rig = [b(r0), b({ x: r0.x + 1, y: r0.y, z: r0.z + 1 })];
        // 地形合わせ: 置く前のいちばん上のブロック（地表 − 1）を置き換える（start の y=+5 は使わない）
        const t0 = at(14, 5, 10);
        const top = dim.getTopmostBlock({ x: t0.x, z: t0.z })?.location;
        sm.placeJigsawStructure("kt:js_t", dim, t0, { ignoreStartHeight: true });
        const ter = [top ? b(top) : "no-top", b(t0)];
        return (rig[0] === "minecraft:mossy_stone_bricks" && rig[1] === "minecraft:air" && ter[0] === "minecraft:mossy_stone_bricks" && ter[1] === "minecraft:air") || [rig, ter];
    });
    t("placeFeatureRule の biome_filter（沼の草の規則は has_biome_tag deprecated なのでここでは置かない）", () => {
        const b = dim.getBiome(at(0, 0, -8));
        const r = dim.placeFeatureRule("minecraft:swamp_surface_tall_grass_feature", at(0, 0, -8));
        return (r === false && !b.getTags?.().includes("deprecated")) || [r, b?.id];
    });
    t("redstone を受けるブロック kt:rsin の横にレッドストーンブロック（onRedstoneUpdate は後で見る）", () => {
        dim.setBlockType(at(2, 0, 4), "kt:rsin");
        system.runTimeout(() => dim.setBlockType(at(3, 0, 4), "minecraft:redstone_block"), 45);
        return dim.getBlock(at(2, 0, 4))?.typeId === "kt:rsin" || dim.getBlock(at(2, 0, 4))?.typeId;
    });
    t("ピストンを動かす（pistonActivate は後で見る）", () => {
        dim.setBlockPermutation(at(-3, 0, 0), BlockPermutation.resolve("minecraft:piston", { facing_direction: 1 }));
        dim.setBlockType(at(-3, 0, 1), "minecraft:redstone_block");
        return true;
    });
    t("爆発でブロックを壊す（blockExplode は後で見る）", () => {
        dim.setBlockType(at(8, 0, 8), "minecraft:dirt");
        return dim.createExplosion(at(8, 0, 8), 2, { breaksBlocks: true }) !== false;
    });
    t("gametest を動かす", () => { dim.runCommand("scriptevent gametest:run kt:place"); return true; });
    t("LootTable.pools（ゾンビの表に腐った肉）", () => {
        const z = world.getLootTableManager().getLootTable("entities/zombie");
        const ids = JSON.stringify(z?.pools?.map((p) => p.entries.map((e) => e.subTable ? "sub" : e.name?.id)) ?? []);
        return (z.pools.length > 0 && ids.includes("rotten_flesh")) || ids;
    });
    let sim;
    t("spawnSimulatedPlayer（出て、名前で見つかる）", () => {
        sim = gt.spawnSimulatedPlayer({ dimension: dim, x: base.x - 4, y: base.y, z: base.z }, "KtSim", "Creative");
        const found = world.getAllPlayers().some((x) => x.name === "KtSim");
        sim.moveRelative(0, 1);
        sim.chat("KtSim:hello");
        sim.setSkin({ armSize: "Slim", skinColor: { red: 1, green: 0, blue: 0 } });
        return (sim instanceof gt.SimulatedPlayer && found) || found;
    });
    const sx = sim?.location.x ?? 0, sz = sim?.location.z ?? 0;
    t("SimulatedPlayer.setSkin → getPlayerSkin（細い腕・赤）", () => {
        const k = gt.getPlayerSkin(sim);
        return (k.armSize === "Slim" && k.skinColor?.red === 1 && k.skinColor?.green === 0) || JSON.stringify(k);
    });
    t("Camera.addShake・stopShaking（CameraShakeType。範囲外は ArgumentOutOfBoundsError）", () => {
        p.camera.addShake({ intensity: 1, duration: 0.5, type: CameraShakeType.Rotational });
        p.camera.stopShaking();
        let err = "";
        try { p.camera.addShake({ intensity: 5, duration: 1, type: CameraShakeType.Positional }); } catch (e) { err = e.name; }
        return (CameraShakeType.Rotational === "Rotational" && err === "ArgumentOutOfBoundsError") || [CameraShakeType.Rotational, err];
    });
    t("movement の setCurrentValue（プレイヤー・牛）", () => {
        const m = sim.getComponent("minecraft:movement");
        const ok = m.setCurrentValue(0.2);
        // 牛は出た次の tick から触れる（後で見る）
        const cow = dim.spawnEntity("minecraft:cow", at(-6, 0, -6));
        system.runTimeout(() => {
            if (!cow.isValid) { cowMv = "invalid"; return; }
            const cm = cow.getComponent("minecraft:movement");
            cowMv = [cm.setCurrentValue(0.5), cm.currentValue];
            cow.remove();
        }, 5);
        return (ok && Math.abs(m.currentValue - 0.2) < 1e-6) || [ok, m.currentValue];
    });
    t("SimulatedPlayer.interactWithEntity（牛。beforeEvents.playerInteractWithEntity が出る）", () => {
        const cow = dim.spawnEntity("minecraft:cow", { x: sim.location.x + 1, y: sim.location.y, z: sim.location.z });
        system.runTimeout(() => { if (cow.isValid) sim.interactWithEntity(cow); }, 2);
        return true;
    });

    // サーバーの tick は壁時計なので、重い tick の後は currentTick が飛ぶ。runInterval の呼ばれた回数（実際に進んだ回数）で待つ
    let laterN = 0;
    const laterId = system.runInterval(() => { if (++laterN === 160) { system.clearRun(laterId); later(); } }, 1);
    const later = () => {
        t("gameRuleChange が出た", () => ev.gr > 0 || ev.gr);
        t("weatherChange が出た", () => ev.wa > 0 || ev.wa);
        t("pistonActivate が出た", () => ev.piston > 0 || ev.piston);
        t("blockExplode が出た", () => ev.bex > 0 || ev.bex);
        t("独自ブロックの onRedstoneUpdate（15・最初）", () => rs.some(([p, , f]) => p === 15 && f === true) || JSON.stringify(rs));
        t("独自ブロックの onTick（params.step=2）", () => (ticks > 0 && stepSeen === 2) || [ticks, stepSeen]);
        t("gametest が通った（金ブロックが置かれ、バッチの後の呼び出し）", () => gtResult === "after" || gtResult);
        t("牛の movement の setCurrentValue", () => (cowMv?.[0] === true && Math.abs(cowMv[1] - 0.5) < 1e-6) || JSON.stringify(cowMv));
        t("interactWithEntity が届いた", () => simInteract > 0 || simInteract);
        t("SimulatedPlayer が歩いた・チャットが届いた・抜けた", () => {
            const moved = sim?.isValid ? Math.hypot(sim.location.x - sx, sim.location.z - sz) : -1;
            sim?.disconnect();
            return (moved > 1 && simChat > 0) || [moved, simChat];
        });
        let t1 = Date.now();
        dim.setWeather("Clear");
        console.log(`KTW1 setWeather ${Date.now() - t1}ms`);
        let ok = 0;
        for (const [r, s] of results) {
            if (r === "ok") ok++;
            say(p, `${r} ${s}`);
        }
        say(p, `done ${ok}/${results.length}`);
    };
}

let simChat = 0, simInteract = 0, cowMv;
world.beforeEvents.playerInteractWithEntity.subscribe((e) => { if (e.player?.name === "KtSim" && e.target?.typeId === "minecraft:cow") simInteract++; });
world.afterEvents.chatSend.subscribe((e) => { if (e.message === "KtSim:hello" && e.sender?.name === "KtSim") simChat++; });
world.beforeEvents.chatSend.subscribe((ev) => {
    if (ev.message === "?w1") {
        ev.cancel = true;
        const p = ev.sender;
        system.run(() => runAll(p));
    }
});
