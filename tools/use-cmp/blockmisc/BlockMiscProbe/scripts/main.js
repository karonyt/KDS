// 額縁・ビーコンなどの inventory・クラフターの recipe_processing・石切台の recipe_crafting を BDS と KDS で比べる（12/11）。「MPROBE <json>」
import { world, system, ItemStack } from "@minecraft/server";
const tryv = (f) => { try { const v = f(); return v === undefined ? "undefined" : v; } catch (e) { return "ERR:" + (e?.message ?? String(e)).slice(0, 160); } };
const it = (s) => (s ? [s.typeId, s.amount] : s === undefined ? "undefined" : null);
let done = false;
world.afterEvents.playerSpawn.subscribe((ev) => {
    if (done) return; done = true;
    const p = ev.player;
    system.runTimeout(() => {
        const R = {};
        const dim = p.dimension;
        const base = { x: Math.floor(p.location.x) + 3, y: Math.floor(p.location.y) + 1, z: Math.floor(p.location.z) + 3 };
        const at = (i) => dim.getBlock({ x: base.x + i * 2, y: base.y, z: base.z });
        dim.getBlock({ x: base.x, y: base.y - 1, z: base.z }).setType("minecraft:stone");
        // 額縁
        for (const [i, ty] of [[0, "minecraft:frame"], [1, "minecraft:glow_frame"]]) {
            const b = at(i);
            tryv(() => dim.getBlock({ x: b.x, y: b.y - 1, z: b.z }).setType("minecraft:stone"));
            b.setType(ty);
            const r = {};
            const c = () => b.getComponent("minecraft:item_frame");
            r.empty = tryv(() => [it(c().getFramedItem()), c().getRotation()]);
            r.set = tryv(() => { c().setFramedItem(new ItemStack("minecraft:diamond", 5)); return [it(c().getFramedItem()), c().getRotation()]; });
            r.rot = tryv(() => { c().setRotation("Clockwise90"); return c().getRotation(); });
            r.rotBad = tryv(() => { c().setRotation("Up"); return c().getRotation(); });
            r.rotNum = tryv(() => { c().setRotation(3); return c().getRotation(); });
            r.setUndef = tryv(() => { c().setFramedItem(undefined); return it(c().getFramedItem()); });
            r.set2 = tryv(() => { c().setFramedItem(new ItemStack("minecraft:apple")); return it(c().getFramedItem()); });
            r.drop = tryv(() => { const before = dim.getEntities({ type: "minecraft:item", location: b.center(), maxDistance: 3 }).length; c().dropFramedItem(); const after = dim.getEntities({ type: "minecraft:item", location: b.center(), maxDistance: 3 }).map((e) => it(e.getComponent("item").itemStack)); return [before, after, it(c().getFramedItem()), c().getRotation()]; });
            r.dropEmpty = tryv(() => { c().dropFramedItem(); return "ok"; });
            r.state = tryv(() => b.permutation.getAllStates());
            R[ty] = r;
        }
        // inventory
        for (const [i, ty] of [[3, "minecraft:beacon"], [4, "minecraft:lectern"], [5, "minecraft:chiseled_bookshelf"], [6, "minecraft:jukebox"], [7, "minecraft:crafter"], [8, "minecraft:stonecutter_block"]]) {
            const b = at(i);
            b.setType(ty);
            const r = {};
            const inv = () => b.getComponent("minecraft:inventory");
            r.has = tryv(() => b.getComponents().map((c) => c.typeId).sort().join(","));
            r.inv = tryv(() => { const c = inv().container; return [c.size, c.emptySlotsCount, c.containerType ?? "u", c.isValid]; });
            r.put = tryv(() => { const c = inv().container; c.setItem(0, new ItemStack(ty.includes("bookshelf") ? "minecraft:book" : ty.includes("lectern") ? "minecraft:writable_book" : ty.includes("jukebox") ? "minecraft:music_disc_cat" : ty.includes("beacon") ? "minecraft:iron_ingot" : "minecraft:stone")); return [it(c.getItem(0)), c.emptySlotsCount, b.permutation.getAllStates()]; });
            r.putBad = tryv(() => { const c = inv().container; c.setItem(1, new ItemStack("minecraft:dirt")); return [it(c.getItem(1)), c.emptySlotsCount]; });
            r.add = tryv(() => { const c = inv().container; return it(c.addItem(new ItemStack("minecraft:dirt", 3))); });
            r.rp = tryv(() => { const c = b.getComponent("minecraft:recipe_processing"); if (!c) return "none"; return [c.inputSlotCount, tryv(() => it(c.getInputItem(0))), tryv(() => c.getInputSlotEnabled(0)), tryv(() => it(c.getOutputItem())), tryv(() => { c.setInputItem(0, new ItemStack("minecraft:oak_planks")); return it(c.getInputItem(0)); }), tryv(() => { c.setInputSlotEnabled(1, false); return [c.getInputSlotEnabled(1), b.permutation.getAllStates()]; }), tryv(() => c.getInputItem(9)), tryv(() => c.getInputSlotEnabled(-1))]; });
            r.rc = tryv(() => { const c = b.getComponent("minecraft:recipe_crafting"); if (!c) return "none"; return [tryv(() => c.players), tryv(() => { const x = c.getCraftingContext(p); return x ? [x.isValid, x.inputSlotCount] : x; })]; });
            R[ty] = r;
        }
        console.warn("MPROBE " + JSON.stringify(R));
    }, 60);
});
