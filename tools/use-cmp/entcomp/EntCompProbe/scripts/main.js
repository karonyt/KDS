// 全エンティティの種類を出して、付いている部品と主な値を BDS と KDS で比べる（12/11）。1 体ずつ「EPR <種類> <json>」、終わりに「EPROBE end」
import { world, system, EntityTypes } from "@minecraft/server";
const tryv = (f) => { try { const v = f(); return v === undefined ? "undefined" : v; } catch (e) { return "ERR:" + (e?.message ?? String(e)).slice(0, 100); } };
const SKIP = new Set(["minecraft:player", "minecraft:ender_dragon", "minecraft:wither", "minecraft:agent", "minecraft:npc", "minecraft:tripod_camera", "minecraft:fishing_hook", "minecraft:lightning_bolt", "minecraft:evocation_fang", "minecraft:shulker_bullet"]);
const START = "";
let done = false;
world.afterEvents.playerSpawn.subscribe((ev) => {
    if (done) return; done = true;
    const p = ev.player;
    system.runTimeout(() => {
        const dim = p.dimension;
        const pos = { x: p.location.x + 6.5, y: p.location.y + 30, z: p.location.z + 6.5 };
        const types = EntityTypes.getAll().map((t) => t.id).sort().filter((t) => !SKIP.has(t) && t > START);
        let k = 0;
        const step = () => {
            if (k >= types.length) { console.warn("EPROBE end " + types.length); return; }
            const id = types[k++];
            console.warn(`EPTRY ${id}`);
            let e;
            const ok = tryv(() => { e = dim.spawnEntity(id, pos); return 1; });
            if (ok !== 1) { console.warn(`EPR ${id} ${JSON.stringify(["spawn", ok])}`); system.runTimeout(step, 1); return; }
            const r = {};
            r.comps = tryv(() => e.getComponents().map((c) => c.typeId).sort().join(","));
            r.hp = tryv(() => { const c = e.getComponent("minecraft:health"); return c ? [c.currentValue, c.defaultValue, c.effectiveMax, c.effectiveMin] : "none"; });
            r.fam = tryv(() => e.getComponent("minecraft:type_family")?.getTypeFamilies().sort().join(","));
            r.mv = tryv(() => { const c = e.getComponent("minecraft:movement"); return c ? [Math.round(c.currentValue * 1e4) / 1e4, Math.round(c.defaultValue * 1e4) / 1e4] : "none"; });
            r.inv = tryv(() => { const c = e.getComponent("minecraft:inventory"); return c ? [c.inventorySize, c.containerType, c.canBeSiphonedFrom, c.private, c.restrictToOwner, c.additionalSlotsPerStrength] : "none"; });
            r.tame = tryv(() => { const c = e.getComponent("minecraft:tameable"); return c ? [c.probability, c.isTamed, tryv(() => c.getTameItems().map((i) => i.typeId).sort().join(","))] : "none"; });
            r.breed = tryv(() => { const c = e.getComponent("minecraft:breedable"); return c ? [c.loveTimer ?? "u", tryv(() => c.getBreedItems?.()?.map((i) => i.typeId).sort().join(",") ?? "u")] : "none"; });
            r.rideable = tryv(() => { const c = e.getComponent("minecraft:rideable"); return c ? [c.seatCount, c.controllingSeat, c.crouchingSkipInteract, c.interactText, c.pullInEntities, c.riderCanInteract, tryv(() => c.getFamilyTypes().sort().join(","))] : "none"; });
            r.scale = tryv(() => e.getComponent("minecraft:scale")?.value);
            r.variant = tryv(() => e.getComponent("minecraft:variant")?.value);
            r.size = tryv(() => [e.getComponent("minecraft:collision_box") ? 1 : 0]);
            r.tags = tryv(() => e.getTags().sort().join(","));
            r.props = tryv(() => Object.keys(e.getProperty ? {} : {}).length);
            tryv(() => e.remove());
            console.warn(`EPR ${id} ${JSON.stringify(r)}`);
            system.runTimeout(step, 1);
        };
        step();
    }, 60);
});
