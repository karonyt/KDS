// Earth（KaroEarthBehavior）が多く呼ぶ持ち物まわり（ItemStack・Container・equippable・enchantable・durability）を BDS と karo で比べる
import { world, system, ItemStack, EnchantmentTypes, ItemLockMode, EquipmentSlot } from "@minecraft/server";
const log = (s) => console.warn("IV " + s);
const S = (v) => { try { return JSON.stringify(v, (k, x) => (typeof x === "number" && !Number.isInteger(x) ? Math.round(x * 1e4) / 1e4 : x)); } catch (e) { return String(v); } };
const T = (name, f) => { try { log(`${name} -> ${S(f())}`); } catch (err) { log(`${name} -> ERR ${String(err).replace(/\n/g, " ").slice(0, 220)}`); } };
const it = (x) => (x ? `${x.typeId}x${x.amount}${x.nameTag ? " n=" + x.nameTag : ""}` : String(x));
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    const p = e.player;
    system.runTimeout(() => {
        // ---- ItemStack ----
        const sw = new ItemStack("minecraft:diamond_sword", 1);
        T("sword basics", () => [sw.typeId, sw.amount, sw.maxAmount, sw.isStackable, sw.keepOnDeath, sw.lockMode, sw.nameTag, sw.localizationKey, sw.type?.id]);
        T("dirt basics", () => { const d = new ItemStack("dirt", 64); return [d.typeId, d.amount, d.maxAmount, d.isStackable, d.localizationKey]; });
        T("amount 0", () => new ItemStack("minecraft:dirt", 0));
        T("amount 65", () => new ItemStack("minecraft:dirt", 65).amount);
        T("amount 255", () => new ItemStack("minecraft:dirt", 255).amount);
        T("amount 256", () => new ItemStack("minecraft:dirt", 256));
        T("bad type", () => new ItemStack("minecraft:nope", 1));
        T("set amount 70", () => { const d = new ItemStack("dirt", 1); d.amount = 70; return d.amount; });
        T("set amount 0", () => { const d = new ItemStack("dirt", 1); d.amount = 0; return d.amount; });
        T("set amount 1.5", () => { const d = new ItemStack("dirt", 1); d.amount = 1.5; return d.amount; });
        T("nameTag", () => { const d = new ItemStack("dirt", 1); d.nameTag = "§a名前"; const a = d.nameTag; d.nameTag = ""; const b = d.nameTag; d.nameTag = undefined; return [a, b, d.nameTag]; });
        T("nameTag long", () => { const d = new ItemStack("dirt", 1); d.nameTag = "x".repeat(300); return d.nameTag?.length; });
        T("lore", () => { const d = new ItemStack("dirt", 1); d.setLore(["a", "§bb", ""]); return [d.getLore(), d.getRawLore()]; });
        T("lore raw", () => { const d = new ItemStack("dirt", 1); d.setLore([{ text: "x" }, { translate: "item.dirt.name" }, "y"]); return [d.getLore(), d.getRawLore()]; });
        T("lore clear", () => { const d = new ItemStack("dirt", 1); d.setLore(["a"]); d.setLore(); const a = d.getLore(); d.setLore(["b"]); d.setLore([]); return [a, d.getLore()]; });
        T("lore 101", () => { const d = new ItemStack("dirt", 1); d.setLore(Array(101).fill("a")); return d.getLore().length; });
        T("lore long line", () => { const d = new ItemStack("dirt", 1); d.setLore(["x".repeat(60)]); return d.getLore()[0].length; });
        T("lore 51 chars", () => { const d = new ItemStack("dirt", 1); d.setLore(["x".repeat(51)]); return d.getLore()[0].length; });
        T("lockMode", () => { const d = new ItemStack("dirt", 1); d.lockMode = ItemLockMode.slot; const a = d.lockMode; d.lockMode = "inventory"; return [a, d.lockMode]; });
        T("lockMode bad", () => { const d = new ItemStack("dirt", 1); d.lockMode = "zzz"; return d.lockMode; });
        T("keepOnDeath", () => { const d = new ItemStack("dirt", 1); d.keepOnDeath = true; return d.keepOnDeath; });
        T("dynprop", () => { const d = new ItemStack("minecraft:diamond_sword", 1); d.setDynamicProperty("a", 1); d.setDynamicProperty("b", "s"); d.setDynamicProperty("c", true); d.setDynamicProperty("v", { x: 1, y: 2, z: 3 }); return [d.getDynamicProperty("a"), d.getDynamicProperty("b"), d.getDynamicProperty("c"), d.getDynamicProperty("v"), d.getDynamicPropertyIds(), d.getDynamicPropertyTotalByteCount(), d.getDynamicProperty("zz")]; });
        T("dynprop stackable", () => { const d = new ItemStack("dirt", 2); d.setDynamicProperty("a", 1); return d.getDynamicProperty("a"); });
        T("dynprop undefined clears", () => { const d = new ItemStack("minecraft:diamond_sword", 1); d.setDynamicProperty("a", 1); d.setDynamicProperty("a", undefined); return d.getDynamicPropertyIds(); });
        T("dynprop clone keeps", () => { const d = new ItemStack("minecraft:diamond_sword", 1); d.setDynamicProperty("a", 5); d.nameTag = "n"; d.setLore(["l"]); const c = d.clone(); return [c.getDynamicProperty("a"), c.nameTag, c.getLore(), c.isStackableWith(d)]; });
        T("stackableWith", () => { const a = new ItemStack("dirt", 1), b = new ItemStack("dirt", 5), c = new ItemStack("stone", 1); const n = new ItemStack("dirt", 1); n.nameTag = "x"; return [a.isStackableWith(b), a.isStackableWith(c), a.isStackableWith(n)]; });
        T("canDestroy", () => { const d = new ItemStack("minecraft:diamond_pickaxe", 1); d.setCanDestroy(["minecraft:stone", "dirt"]); return d.getCanDestroy(); });
        T("canPlaceOn", () => { const d = new ItemStack("minecraft:dirt", 1); d.setCanPlaceOn(["minecraft:grass_block"]); return d.getCanPlaceOn(); });
        T("canDestroy bad", () => { const d = new ItemStack("minecraft:diamond_pickaxe", 1); d.setCanDestroy(["minecraft:nope"]); return d.getCanDestroy(); });
        T("getComponent names", () => ["durability", "minecraft:durability", "enchantable", "minecraft:enchantable", "minecraft:food", "food", "cooldown", "minecraft:cooldown", "dyeable", "potion", "book", "inventory", "compostable", "nope"].map((n) => [n, !!new ItemStack("minecraft:diamond_sword", 1).getComponent(n)]));
        T("getComponents sword", () => new ItemStack("minecraft:diamond_sword", 1).getComponents().map((c) => c.typeId));
        T("getComponents apple", () => new ItemStack("minecraft:apple", 1).getComponents().map((c) => c.typeId));
        // ---- durability ----
        T("durability", () => { const s0 = new ItemStack("minecraft:diamond_sword", 1); const d = s0.getComponent("durability"); return [d.damage, d.maxDurability, d.unbreakable, d.getDamageChance(0), d.getDamageChance(3), d.getDamageChanceRange()]; });
        T("durability set", () => { const s = new ItemStack("minecraft:diamond_sword", 1); const d = s.getComponent("durability"); d.damage = 100; return [d.damage, s.getComponent("durability").damage]; });
        T("durability over", () => { const s = new ItemStack("minecraft:diamond_sword", 1); const d = s.getComponent("durability"); d.damage = 99999; return d.damage; });
        T("durability neg", () => { const s = new ItemStack("minecraft:diamond_sword", 1); const d = s.getComponent("durability"); d.damage = -1; return d.damage; });
        T("durability float", () => { const s = new ItemStack("minecraft:diamond_sword", 1); const d = s.getComponent("durability"); d.damage = 2.7; return d.damage; });
        T("unbreakable set", () => { const s = new ItemStack("minecraft:diamond_sword", 1); const d = s.getComponent("durability"); d.unbreakable = true; return [d.unbreakable, s.getComponent("durability").unbreakable]; });
        T("damageChance bad", () => new ItemStack("minecraft:diamond_sword", 1).getComponent("durability").getDamageChance(-1));
        T("damageChance 4", () => new ItemStack("minecraft:diamond_sword", 1).getComponent("durability").getDamageChance(4));
        // ---- enchantable ----
        const sh = () => new ItemStack("minecraft:diamond_sword", 1);
        T("ench types", () => ["sharpness", "minecraft:sharpness", "nope"].map((n) => [n, EnchantmentTypes.get(n)?.id, EnchantmentTypes.get(n)?.maxLevel]));
        T("ench add", () => { const s = sh(); const c = s.getComponent("enchantable"); c.addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 3 }); return [c.getEnchantments().map((x) => [x.type.id, x.level]), c.hasEnchantment("sharpness"), c.getEnchantment("sharpness")?.level, c.slots]; });
        T("ench add str type", () => { const s0 = sh(); const c = s0.getComponent("enchantable"); c.addEnchantment({ type: "sharpness", level: 1 }); return c.getEnchantments().map((x) => [x.type.id ?? x.type, x.level]); });
        T("ench level 0", () => { const s0 = sh(); return s0.getComponent("enchantable").addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 0 }); });
        T("ench level 6", () => { const s0 = sh(); return s0.getComponent("enchantable").addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 6 }); });
        T("ench incompatible", () => { const s0 = sh(); const c = s0.getComponent("enchantable"); c.addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 1 }); c.addEnchantment({ type: EnchantmentTypes.get("smite"), level: 1 }); return "added"; });
        T("ench wrong item", () => { const s0 = sh(); return s0.getComponent("enchantable").addEnchantment({ type: EnchantmentTypes.get("efficiency"), level: 1 }); });
        T("ench canAdd", () => { const s0 = sh(); const c = s0.getComponent("enchantable"); return [c.canAddEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 1 }), c.canAddEnchantment({ type: EnchantmentTypes.get("efficiency"), level: 1 }), c.canAddEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 9 })]; });
        T("ench readd higher", () => { const s0 = sh(); const c = s0.getComponent("enchantable"); c.addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 1 }); c.addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 4 }); return c.getEnchantments().map((x) => [x.type.id, x.level]); });
        T("ench addMany", () => { const s0 = sh(); const c = s0.getComponent("enchantable"); c.addEnchantments([{ type: EnchantmentTypes.get("unbreaking"), level: 2 }, { type: EnchantmentTypes.get("looting"), level: 1 }]); return c.getEnchantments().map((x) => [x.type.id, x.level]); });
        T("ench remove", () => { const s0 = sh(); const c = s0.getComponent("enchantable"); c.addEnchantment({ type: EnchantmentTypes.get("unbreaking"), level: 2 }); c.removeEnchantment("unbreaking"); const a = c.getEnchantments().length; c.addEnchantment({ type: EnchantmentTypes.get("unbreaking"), level: 2 }); c.removeAllEnchantments(); return [a, c.getEnchantments().length]; });
        T("ench on dirt", () => String(new ItemStack("dirt", 1).getComponent("enchantable")));
        T("ench book", () => { const b = new ItemStack("minecraft:enchanted_book", 1); const c = b.getComponent("enchantable"); c.addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 5 }); c.addEnchantment({ type: EnchantmentTypes.get("efficiency"), level: 5 }); return c.getEnchantments().map((x) => [x.type.id, x.level]); });
        // ---- container ----
        const inv = p.getComponent("inventory");
        const ct = inv.container;
        T("inv comp", () => [inv.inventorySize, inv.containerType, inv.private, inv.restrictToOwner, inv.additionalSlotsPerStrength, inv.canBeSiphonedFrom, ct.size, ct.emptySlotsCount, ct.isValid]);
        T("setItem/getItem", () => { ct.setItem(0, new ItemStack("dirt", 10)); ct.setItem(1, new ItemStack("dirt", 60)); const a = it(ct.getItem(0)); ct.setItem(0); return [a, it(ct.getItem(0)), ct.emptySlotsCount]; });
        T("getItem bad slot", () => ct.getItem(36));
        T("getItem -1", () => ct.getItem(-1));
        T("setItem bad slot", () => ct.setItem(40, new ItemStack("dirt", 1)));
        T("addItem merge", () => { ct.clearAll(); ct.setItem(0, new ItemStack("dirt", 60)); const r = ct.addItem(new ItemStack("dirt", 10)); return [it(r), it(ct.getItem(0)), it(ct.getItem(1))]; });
        T("addItem full", () => { ct.clearAll(); for (let i = 0; i < 36; i++) ct.setItem(i, new ItemStack("stone", 64)); const r = ct.addItem(new ItemStack("dirt", 5)); return [it(r), ct.emptySlotsCount]; });
        T("addItem leftover", () => { ct.clearAll(); for (let i = 1; i < 36; i++) ct.setItem(i, new ItemStack("stone", 64)); ct.setItem(0, new ItemStack("dirt", 60)); const r = ct.addItem(new ItemStack("dirt", 10)); return [it(r), it(ct.getItem(0))]; });
        T("addItem order", () => { ct.clearAll(); ct.setItem(0, new ItemStack("stone", 1)); ct.setItem(5, new ItemStack("dirt", 1)); ct.addItem(new ItemStack("dirt", 3)); ct.addItem(new ItemStack("gravel", 3)); return [0, 1, 5].map((i) => it(ct.getItem(i))); });
        T("getItem is copy", () => { ct.clearAll(); ct.setItem(0, new ItemStack("dirt", 3)); const g = ct.getItem(0); g.amount = 9; return it(ct.getItem(0)); });
        T("moveItem", () => { ct.clearAll(); ct.setItem(0, new ItemStack("dirt", 3)); ct.moveItem(0, 2, ct); return [it(ct.getItem(0)), it(ct.getItem(2))]; });
        T("moveItem merge", () => { ct.clearAll(); ct.setItem(0, new ItemStack("dirt", 3)); ct.setItem(2, new ItemStack("dirt", 63)); ct.moveItem(0, 2, ct); return [it(ct.getItem(0)), it(ct.getItem(2))]; });
        T("swapItems", () => { ct.clearAll(); ct.setItem(0, new ItemStack("dirt", 3)); ct.setItem(1, new ItemStack("stone", 2)); ct.swapItems(0, 1, ct); return [it(ct.getItem(0)), it(ct.getItem(1))]; });
        T("transferItem", () => { ct.clearAll(); ct.setItem(0, new ItemStack("dirt", 3)); const r = ct.transferItem(0, ct); return [it(r), it(ct.getItem(0)), it(ct.getItem(1))]; });
        T("getSlot", () => { ct.clearAll(); ct.setItem(3, new ItemStack("dirt", 3)); const s = ct.getSlot(3); s.amount = 5; s.nameTag = "q"; return [it(ct.getItem(3)), s.typeId, s.isValid, s.hasItem(), s.maxAmount]; });
        T("getSlot empty", () => { const s = ct.getSlot(10); return [s.hasItem(), s.isValid, String(s.getItem())]; });
        T("getSlot empty typeId", () => ct.getSlot(10).typeId);
        T("slot setItem", () => { const s = ct.getSlot(11); s.setItem(new ItemStack("stone", 2)); return it(ct.getItem(11)); });
        T("clearAll", () => { ct.clearAll(); return ct.emptySlotsCount; });
        T("contains/find", () => { ct.setItem(4, new ItemStack("dirt", 3)); return [ct.contains(new ItemStack("dirt", 1)), ct.find(new ItemStack("dirt", 1)), ct.findLast?.(new ItemStack("dirt", 1)), ct.firstEmptySlot?.(), ct.firstItem?.()]; });
        // ---- equippable ----
        const eq = p.getComponent("equippable");
        T("equip get empty", () => Object.values(EquipmentSlot).map((s) => [s, String(eq.getEquipment(s))]));
        T("equip set head", () => { eq.setEquipment(EquipmentSlot.Head, new ItemStack("minecraft:iron_helmet", 1)); return [it(eq.getEquipment("Head")), eq.totalArmor, eq.totalToughness]; });
        T("equip set chest dirt", () => { const r = eq.setEquipment("Chest", new ItemStack("dirt", 1)); return [r, it(eq.getEquipment("Chest"))]; });
        T("equip set mainhand", () => { ct.clearAll(); p.selectedSlotIndex = 2; const r = eq.setEquipment("Mainhand", new ItemStack("minecraft:stick", 3)); return [r, it(eq.getEquipment("Mainhand")), it(ct.getItem(2))]; });
        T("equip offhand", () => { const r = eq.setEquipment("Offhand", new ItemStack("minecraft:shield", 1)); return [r, it(eq.getEquipment("Offhand"))]; });
        T("equip offhand dirt", () => { const r = eq.setEquipment("Offhand", new ItemStack("minecraft:dirt", 5)); return [r, it(eq.getEquipment("Offhand"))]; });
        T("equip clear", () => { eq.setEquipment("Head"); eq.setEquipment("Chest", undefined); return [String(eq.getEquipment("Head")), String(eq.getEquipment("Chest")), eq.totalArmor]; });
        T("equip slot", () => { eq.setEquipment("Feet", new ItemStack("minecraft:diamond_boots", 1)); const s = eq.getEquipmentSlot("Feet"); s.nameTag = "boots"; return [it(eq.getEquipment("Feet")), s.typeId, s.hasItem()]; });
        T("equip bad", () => eq.getEquipment("Nope"));
        T("equip armor all", () => { eq.setEquipment("Head", new ItemStack("minecraft:diamond_helmet", 1)); eq.setEquipment("Chest", new ItemStack("minecraft:diamond_chestplate", 1)); eq.setEquipment("Legs", new ItemStack("minecraft:diamond_leggings", 1)); return [eq.totalArmor, eq.totalToughness]; });
        T("equip durability", () => { const h = new ItemStack("minecraft:diamond_helmet", 1); h.getComponent("durability").damage = 10; eq.setEquipment("Head", h); const g = eq.getEquipment("Head"); return g.getComponent("durability").damage; });
        // ---- 残した違い（12/8 追加）: 耐久の範囲・壊せるブロックの広げ方・頭と左手に入る物 ----
        T("dmgRange held", () => { const s0 = new ItemStack("minecraft:diamond_sword", 1); const d = s0.getComponent("durability"); return [d.getDamageChance(0), d.getDamageChance(1), d.getDamageChance(3), d.getDamageChanceRange()]; });
        for (const l of [["stone"], ["minecraft:stone"], ["dirt"], ["grass_block"], ["oak_log"], ["planks"], ["oak_planks"], ["wool"], ["white_wool"], ["log"], ["sand"], ["stone_slab"], ["concrete"]]) {
            T("canDestroy " + l.join(","), () => { const s0 = new ItemStack("minecraft:diamond_pickaxe", 1); s0.setCanDestroy(l); return s0.getCanDestroy(); });
        }
        for (const t of ["minecraft:carved_pumpkin", "minecraft:skeleton_skull", "minecraft:player_head", "minecraft:creeper_head", "minecraft:turtle_helmet", "minecraft:dirt", "minecraft:diamond_chestplate", "minecraft:elytra", "minecraft:stick", "t:hat", "t:offok", "minecraft:pumpkin", "minecraft:leather_helmet"]) {
            T("equip head " + t, () => { eq.setEquipment("Head"); const r = eq.setEquipment("Head", new ItemStack(t, 1)); return [r, it(eq.getEquipment("Head"))]; });
        }
        for (const t of ["minecraft:shield", "minecraft:arrow", "minecraft:tipped_arrow", "minecraft:totem_of_undying", "minecraft:firework_rocket", "minecraft:filled_map", "minecraft:empty_map", "minecraft:nautilus_shell", "minecraft:spectral_arrow", "minecraft:dirt", "minecraft:stick", "minecraft:diamond_sword", "minecraft:torch", "minecraft:apple", "t:offok", "t:offno"]) {
            T("equip offhand " + t, () => { eq.setEquipment("Offhand"); const r = eq.setEquipment("Offhand", new ItemStack(t, 1)); return [r, it(eq.getEquipment("Offhand"))]; });
        }
        for (const [sl, t] of [["Chest", "minecraft:elytra"], ["Chest", "minecraft:diamond_helmet"], ["Feet", "minecraft:leather_boots"], ["Legs", "minecraft:chainmail_leggings"], ["Legs", "minecraft:carved_pumpkin"], ["Mainhand", "minecraft:dirt"]]) {
            T(`equip ${sl} ${t}`, () => { eq.setEquipment(sl); const r = eq.setEquipment(sl, new ItemStack(t, 1)); return [r, it(eq.getEquipment(sl))]; });
        }
        log("DONE");
    }, 40);
});
