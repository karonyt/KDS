// onBeforeDurabilityDamage（いつ・何回・durabilityDamage の初めの値・書き換えの効き）と、見る人ごとのプロパティの上書きを BDS で撮る。
import { world, system, ItemStack, GameMode } from "@minecraft/server";
const log = (s) => console.warn("DP " + s);
const T = (name, f) => { try { log(`${name} -> ${f()}`); } catch (err) { log(`${name} -> ERR ${String(err).replace(/\n/g, " ").slice(0, 200)}`); } };
const dmgOf = (it) => { if (!it) return "none"; const d = it.getComponent("minecraft:durability"); return `${it.typeId} dmg=${d?.damage} max=${d?.maxDurability}`; };
let n = 0;
const plan = [undefined, 5, 0, undefined, 100];
system.beforeEvents.startup.subscribe((ev) => {
    ev.itemComponentRegistry.registerCustomComponent("t:dur", {
        onBeforeDurabilityDamage(e, p) {
            const k = n++;
            log(`bdd#${k} tag=${p.params?.tag} dd=${e.durabilityDamage} item=${dmgOf(e.itemStack)} hit=${e.hitEntity?.typeId} by=${e.attackingEntity?.typeId} keys=${Object.keys(Object.getPrototypeOf(e)).join(",")}`);
            T(`bdd#${k} itemStack frozen?`, () => { e.itemStack.nameTag = "x"; return "ok"; });
            if (plan[k] !== undefined) { e.durabilityDamage = plan[k]; log(`bdd#${k} set ${plan[k]} -> ${e.durabilityDamage}`); }
            T(`bdd#${k} set -1`, () => { const o = e.durabilityDamage; e.durabilityDamage = -1; const r = e.durabilityDamage; e.durabilityDamage = o; return r; });
        },
        onHitEntity(e) { log(`hit item=${dmgOf(e.itemStack)} had=${e.hadEffect}`); },
        onMineBlock(e) { log(`mine item=${dmgOf(e.itemStack)}`); },
    });
});
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    const p = e.player;
    system.runTimeout(() => {
        p.setGameMode(GameMode.Survival);
        const inv = p.getComponent("minecraft:inventory").container;
        inv.setItem(0, new ItemStack("t:blade", 1));
        inv.setItem(1, new ItemStack("t:chance", 1));
        inv.setItem(2, new ItemStack("t:plain", 1));
        p.selectedSlotIndex = 0;
        const l = p.location;
        const pot = p.dimension.spawnEntity("t:pot", { x: l.x + 1.5, y: l.y, z: l.z });
        log(`pot id=${pot.id}`);
        // 上書き（見る人ごと）
        T("override n 7", () => p.setPropertyOverrideForEntity(pot, "t:n", 7));
        T("after override getProperty", () => pot.getProperty("t:n"));
        T("override f 0.25", () => p.setPropertyOverrideForEntity(pot, "t:f", 0.25));
        T("override bad type", () => p.setPropertyOverrideForEntity(pot, "t:n", "a"));
        T("override range", () => p.setPropertyOverrideForEntity(pot, "t:n", 11));
        T("override unknown", () => p.setPropertyOverrideForEntity(pot, "t:zz", 1));
        T("override nosync", () => p.setPropertyOverrideForEntity(pot, "t:hid", true));
        T("override player", () => p.setPropertyOverrideForEntity(p, "t:n", 1));
        system.runTimeout(() => { T("setProperty n 3", () => pot.setProperty("t:n", 3)); log("MARK set3"); }, 20);
        system.runTimeout(() => { T("remove n", () => p.removePropertyOverrideForEntity(pot, "t:n")); log("MARK remove"); }, 40);
        system.runTimeout(() => { T("clear", () => p.clearPropertyOverridesForEntity(pot)); log("MARK clear"); }, 60);
        system.runTimeout(() => { T("clear by id", () => p.clearPropertyOverridesForEntity(pot.id)); T("remove unknown", () => p.removePropertyOverrideForEntity(pot, "t:zz")); }, 70);
        // 移動の速さ（Earth の馬のレベル: MakeCountry features/horse が setCurrentValue する）
        const hz = p.dimension.spawnEntity("minecraft:horse", { x: l.x - 3, y: l.y, z: l.z });
        const mv = () => { const c = hz.getComponent("minecraft:movement"); return `cur=${c?.currentValue} def=${c?.defaultValue} max=${c?.effectiveMax} min=${c?.effectiveMin}`; };
        T("horse movement", mv);
        T("horse set 0.5", () => hz.getComponent("minecraft:movement").setCurrentValue(0.5));
        T("horse after", mv);
        T("horse set -1", () => hz.getComponent("minecraft:movement").setCurrentValue(-1));
        T("horse after -1", mv);
        T("horse reset", () => hz.getComponent("minecraft:movement").resetToDefaultValue());
        T("horse after reset", mv);
        T("player movement", () => { const c = p.getComponent("movement"); return `cur=${c?.currentValue} def=${c?.defaultValue} max=${c?.effectiveMax}`; });
        T("player set 0.3", () => p.getComponent("movement").setCurrentValue(0.3));
        T("player after", () => p.getComponent("movement").currentValue);
        T("ender_inventory", () => { const c = p.getComponent("minecraft:ender_inventory"); return c ? `${c.constructor?.name} typeId=${c.typeId} size=${c.container?.size} cont=${c.container?.constructor?.name} empty=${c.container?.emptySlotsCount} valid=${c.isValid}` : String(c); });
        T("ender_inventory short", () => String(p.getComponent("ender_inventory")?.typeId));
        T("ender_inventory set/get", () => { const ct = p.getComponent("minecraft:ender_inventory").container; ct.setItem(3, new ItemStack("minecraft:diamond", 2)); const it = ct.getItem(3); return `${it?.typeId}x${it?.amount} empty=${ct.emptySlotsCount}`; });
        T("ender_inventory on pot", () => String(pot.getComponent("minecraft:ender_inventory")));
        T("dynamic_properties block", () => String(p.dimension.getBlock({ x: Math.floor(l.x), y: Math.floor(l.y) - 1, z: Math.floor(l.z) })?.getComponent("minecraft:dynamic_properties")));
        // gophertunnel から殴る InventoryTransaction は BDS 1.26.66 が突き返すので、/damage と applyDamage で耐久が減るかを見る
        system.runTimeout(() => { log("MARK dmgcmd"); p.runCommand("damage @e[type=t:pot,c=1] 1 entity_attack entity @s"); }, 80);
        system.runTimeout(() => { log("MARK apply"); T("applyDamage", () => pot.applyDamage(1, { cause: "entityAttack", damagingEntity: p })); }, 90);
        // 耐久: しばらく殴られたあとの手の物
        for (const t of [100, 200, 300]) system.runTimeout(() => { log(`t${t} slot0 ${dmgOf(inv.getItem(0))} slot1 ${dmgOf(inv.getItem(1))} slot2 ${dmgOf(inv.getItem(2))} sel=${p.selectedSlotIndex}`); }, t);
        system.runTimeout(() => { p.selectedSlotIndex = 1; log("MARK slot1"); }, 120);
        system.runTimeout(() => { p.selectedSlotIndex = 2; log("MARK slot2"); }, 170);
    }, 40);
});
let hurtN = 0;
world.afterEvents.entityHurt.subscribe((e) => { if (hurtN++ < 6) log(`hurt ${e.hurtEntity.typeId} dmg=${e.damage} cause=${e.damageSource.cause} by=${e.damageSource.damagingEntity?.typeId}`); });
let hitN = 0;
world.afterEvents.entityHitEntity.subscribe((e) => { if (hitN++ < 6) log(`hitEntity ${e.hitEntity.typeId} by=${e.damagingEntity.typeId}`); });
