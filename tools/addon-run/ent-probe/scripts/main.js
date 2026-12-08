// docs/scriptapi-missing.md の受け持ち 2 の残り（addItem・装備・空気・スポーン地点・引き綱）が BDS でどう動くかを書く。
import { world, system, ItemStack } from "@minecraft/server";
const log = (s) => console.warn("EP " + s);
const T = (name, f) => { try { log(`${name} -> ${f()}`); } catch (err) { log(`${name} -> ERR ${String(err).replace(/\n/g, " ").slice(0, 200)}`); } };
const it = (x) => (x ? `${x.typeId}x${x.amount}` : String(x));
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    const p = e.player;
    system.runTimeout(() => {
        const d = p.dimension, l = p.location;
        const at = (dx) => ({ x: l.x + dx, y: l.y, z: l.z + 3 });
        const z = d.spawnEntity("minecraft:zombie", at(0));
        const cb = d.spawnEntity("minecraft:chest_boat", at(2));
        const dk = d.spawnEntity("minecraft:donkey", at(4));
        const c1 = d.spawnEntity("minecraft:cow", at(6));
        const c2 = d.spawnEntity("minecraft:cow", at(8));
        for (const [n, en] of [["zombie", z], ["chest_boat", cb], ["donkey", dk], ["cow", c1]]) {
            T(`${n} inventory comp`, () => { const c = en.getComponent("minecraft:inventory"); return c ? `size=${c.inventorySize} cont=${c.container?.size} type=${c.containerType}` : "undefined"; });
            T(`${n} addItem dirt3`, () => it(en.addItem(new ItemStack("minecraft:dirt", 3))));
            T(`${n} after slot0`, () => it(en.getComponent("minecraft:inventory")?.container?.getItem(0)));
            T(`${n} equippable`, () => String(!!en.getComponent("minecraft:equippable")));
        }
        const eq = z.getComponent("minecraft:equippable");
        if (eq) {
            for (const s of ["Mainhand", "Offhand", "Head", "Chest", "Legs", "Feet", "Body"]) {
                T(`zombie getEquipment ${s}`, () => it(eq.getEquipment(s)));
                T(`zombie getEquipmentSlot ${s}`, () => { const sl = eq.getEquipmentSlot(s); return `${sl?.constructor?.name} ${it(sl?.getItem())}`; });
            }
            T("zombie setEquipment Head", () => eq.setEquipment("Head", new ItemStack("minecraft:iron_helmet", 1)));
            T("zombie after Head", () => it(eq.getEquipment("Head")));
            T("zombie setEquipment Offhand", () => eq.setEquipment("Offhand", new ItemStack("minecraft:shield", 1)));
            T("zombie after Offhand", () => it(eq.getEquipment("Offhand")));
            T("zombie setEquipment Body", () => eq.setEquipment("Body", new ItemStack("minecraft:diamond_horse_armor", 1)));
            T("zombie totalArmor", () => eq.totalArmor);
        }
        const peq = p.getComponent("minecraft:equippable");
        T("player getEquipment Body", () => it(peq.getEquipment("Body")));
        T("player setEquipment Body", () => peq.setEquipment("Body", new ItemStack("minecraft:diamond_horse_armor", 1)));
        // 空気
        const br = p.getComponent("minecraft:breathable");
        T("player airSupply", () => br.airSupply);
        T("player set airSupply 5", () => { br.airSupply = 5; return br.airSupply; });
        T("player set airSupply 999", () => { br.airSupply = 999; return br.airSupply; });
        T("player set airSupply -3", () => { br.airSupply = -3; return br.airSupply; });
        T("zombie airSupply", () => z.getComponent("minecraft:breathable")?.airSupply);
        T("zombie set airSupply 4", () => { const b = z.getComponent("minecraft:breathable"); b.airSupply = 4; return b.airSupply; });
        // スポーン地点
        const nether = world.getDimension("minecraft:nether"), end = world.getDimension("minecraft:the_end");
        T("setSpawnPoint nether", () => { p.setSpawnPoint({ dimension: nether, x: 10, y: 70, z: 20 }); const s = p.getSpawnPoint(); return `${s?.dimension?.id} ${s?.x} ${s?.y} ${s?.z}`; });
        T("setSpawnPoint end", () => { p.setSpawnPoint({ dimension: end, x: 1, y: 60, z: 2 }); const s = p.getSpawnPoint(); return `${s?.dimension?.id} ${s?.x} ${s?.y} ${s?.z}`; });
        T("setSpawnPoint overworld", () => { p.setSpawnPoint({ dimension: d, x: 5, y: 80, z: 6 }); const s = p.getSpawnPoint(); return `${s?.dimension?.id} ${s?.x} ${s?.y} ${s?.z}`; });
        // 引き綱
        const lc = c1.getComponent("minecraft:leashable");
        T("cow leashTo cow", () => { lc.leashTo(c2); return `${lc.isLeashed} ${lc.leashHolder?.typeId} ${lc.leashHolderEntityId === c2.id}`; });
        T("cow leashTo zombie", () => { lc.leashTo(z); return `${lc.isLeashed} ${lc.leashHolder?.typeId}`; });
        T("cow leashTo chest_boat", () => { lc.leashTo(cb); return `${lc.isLeashed} ${lc.leashHolder?.typeId}`; });
        T("cow leashTo self", () => { lc.leashTo(c1); return `${lc.isLeashed} ${lc.leashHolder?.typeId}`; });
        T("cow leashTo player", () => { lc.leashTo(p); return `${lc.isLeashed} ${lc.leashHolder?.typeId}`; });
        T("zombie leashable", () => String(!!z.getComponent("minecraft:leashable")));
        system.runTimeout(() => {
            T("later cow leashed", () => `${lc.isLeashed} ${lc.leashHolder?.typeId}`);
            T("later air", () => br.airSupply);
            log("done");
        }, 40);
    }, 60);
});
