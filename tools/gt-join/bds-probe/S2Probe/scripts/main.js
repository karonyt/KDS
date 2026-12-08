// BDS で確かめる: カメラのスプライン・照準補助のパケットと、itemStartUseOn/StopUseOn の回数
import { world, system, ItemStack, LinearSpline, CatmullRomSpline, AimAssistCategorySettings, AimAssistPresetSettings } from "@minecraft/server";
const log = (s) => { console.warn("S2P " + system.currentTick + " " + s); for (const p of world.getPlayers()) p.sendMessage("S2P " + s); };
world.afterEvents.itemStartUseOn.subscribe((e) => log(`startUseOn ${e.itemStack?.typeId} ${e.block.x},${e.block.y},${e.block.z} ${e.blockFace}`));
world.afterEvents.itemStopUseOn.subscribe((e) => log(`stopUseOn ${e.itemStack?.typeId} ${e.block.x},${e.block.y},${e.block.z}`));
world.afterEvents.playerInteractWithBlock.subscribe((e) => log(`iwb first=${e.isFirstEvent} ${e.itemStack?.typeId}`));
world.beforeEvents.playerInteractWithBlock.subscribe((e) => log(`iwbB first=${e.isFirstEvent}`));
world.afterEvents.playerPlaceBlock.subscribe((e) => log(`place ${e.block.typeId} ${e.block.x},${e.block.y},${e.block.z}`));
world.afterEvents.itemUse.subscribe((e) => log(`itemUse ${e.itemStack?.typeId}`));
world.afterEvents.itemStartUse.subscribe((e) => log(`itemStartUse ${e.itemStack?.typeId}`));
world.afterEvents.itemStopUse.subscribe((e) => log(`itemStopUse ${e.itemStack?.typeId}`));
world.afterEvents.worldLoad.subscribe(() => {
    try {
        const r = world.getAimAssist();
        const c = new AimAssistCategorySettings("s2:cat");
        c.defaultBlockPriority = 3; c.defaultEntityPriority = 7;
        c.setEntityPriorities({ "minecraft:pig": 5 }); c.setBlockPriorities({ "minecraft:stone": 2 });
        c.setBlockTagPriorities({ "wood": 4 }); c.setEntityTypeFamilyPriorities({ "mob": 6 });
        r.addCategory(c);
        const p = new AimAssistPresetSettings("s2:pre");
        p.defaultItemSettings = "s2:cat"; p.handSettings = "s2:cat";
        p.setItemSettings({ "minecraft:bow": "s2:cat" }); p.setExcludedEntityTargets(["minecraft:cow"]); p.setExcludedBlockTargets(["minecraft:dirt"]);
        p.setExcludedBlockTagTargets(["stone"]); p.setExcludedEntityTypeFamilyTargets(["monster"]); p.setLiquidTargetingItems(["minecraft:bucket"]);
        r.addPreset(p);
        log("aim registered");
    } catch (e) { log("aim ERR " + e); }
});
// コマンドの権限が無くても試せるように、入ったら物と足場をスクリプトで用意する
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    const p = e.player;
    system.runTimeout(() => {
        try {
            const l = p.location, d = p.dimension;
            const fx = Math.floor(l.x), fy = Math.floor(l.y), fz = Math.floor(l.z);
            d.getBlock({ x: fx + 2, y: fy, z: fz })?.setType("minecraft:stone");
            d.getBlock({ x: fx + 2, y: fy, z: fz + 1 })?.setType("minecraft:stone");
            p.getComponent("inventory").container.setItem(0, new ItemStack(globalThis.__item ?? "minecraft:dirt", 64));
            log(`ready ${fx},${fy},${fz}`);
        } catch (err) { log("ready ERR " + err); }
    }, 20);
});
world.beforeEvents.chatSend.subscribe((ev) => {
    const m = ev.message.trim(), p = ev.sender;
    system.run(() => {
        try {
            if (m === "!lin" || m === "!cat") {
                const s = m === "!lin" ? new LinearSpline() : new CatmullRomSpline();
                s.controlPoints = [{ x: 0, y: 10, z: 0 }, { x: 5, y: 12, z: 5 }, { x: 10, y: 10, z: 0 }];
                p.camera.playAnimation(s, { totalTimeSeconds: 3, animation: { progressKeyFrames: [{ alpha: 0, timeSeconds: 0 }, { alpha: 1, timeSeconds: 3, easingFunc: "Linear" }], rotationKeyFrames: [{ rotation: { x: 0, y: 0, z: 0 }, timeSeconds: 0 }, { rotation: { x: 10, y: 20, z: 0 }, timeSeconds: 1, easingFunc: "InOutQuad" }] } });
                log("spline " + m);
            } else if (m === "!aim") {
                p.getAimAssist().set({ presetId: "s2:pre" });
                p.getAimAssist().set({ presetId: "s2:pre", targetMode: "Distance", distance: 5, viewAngle: { x: 30, y: 40 } });
                p.getAimAssist().set(undefined);
                log("aim set");
            } else if (m === "!fov") {
                p.camera.setFov({ fov: 50, easeOptions: { easeTime: 0.5, easeType: "InOutQuad" } });
                log("fov");
            }
        } catch (e) { log("ERR " + m + " " + e); }
    });
});
