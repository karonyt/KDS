import { world, system, ItemStack, ItemTypes, Potions, EnchantmentTypes } from "@minecraft/server";
import * as MC from "@minecraft/server";
import * as UI from "@minecraft/server-ui";
// 書き出されている名前（クラスの static・prototype の各段・列挙の中身）。BDS に無い名前を KDS が持っていると、アドオンの「あるか」の判定が変わる
const apiNames = (M) => { const o = {}; for (const k of Object.keys(M).sort()) { const v = M[k];
    if (typeof v === "function") { const st = Object.getOwnPropertyNames(v).filter(n => !["length", "name", "prototype", "arguments", "caller"].includes(n)).sort();
        const pr = v.prototype ? Object.getOwnPropertyNames(v.prototype).filter(n => n !== "constructor").sort() : [];
        const base = v.prototype ? Object.getPrototypeOf(v.prototype)?.constructor?.name ?? null : null; o[k] = ["f", st, pr, base]; }
    else if (v && typeof v === "object") o[k] = ["o", Object.keys(v).sort()]; else o[k] = [typeof v]; } return o; };
const out = (tag, obj) => { const s = JSON.stringify(obj); for (let i = 0, n = 0; i < s.length; i += 1500, n++) console.warn(`IPROBE ${tag} ${n} ${s.slice(i, i + 1500)}`); console.warn(`IPROBE ${tag} end`); };
const tryv = (f) => { try { return f(); } catch (e) { return "ERR:" + String(e?.message ?? e).slice(0, 60); } };
system.runTimeout(() => {
    out("api", tryv(() => ({ server: apiNames(MC), ui: apiNames(UI) })));
    out("potions", tryv(() => Potions.getAllEffectTypes().map(t => [t.id, t.durationTicks])));
    out("delivery", tryv(() => Potions.getAllDeliveryTypes().map(t => t.id)));
    out("ench", tryv(() => EnchantmentTypes.getAll().map(t => [t.id, t.maxLevel])));
    const rows = {};
    for (const t of ItemTypes.getAll()) {
        
        rows[t.id] = tryv(() => {
            const it = new ItemStack(t.id);
            const d = it.getComponent("durability"), inv = it.getComponent("inventory");
            return [it.maxAmount, d ? d.maxDurability : -1, it.getComponent("enchantable") ? 1 : 0, inv ? tryv(() => inv.container.size) : -1,
                it.getComponent("dyeable") ? 1 : 0, it.getComponent("potion") ? 1 : 0, it.getComponent("food") ? 1 : 0, it.getComponent("cooldown") ? 1 : 0,
                it.getComponents().map(c => c.typeId.replace("minecraft:", "")).sort().join(","), it.getTags().sort().join(",")];
        });
    }
    out("items", rows);
    const more = {};
    for (const t of ItemTypes.getAll()) {
        
        const r = tryv(() => {
            const it = new ItemStack(t.id); const o = {};
            const cd = it.getComponent("cooldown"); if (cd) o.cd = [cd.cooldownCategory, cd.cooldownTicks];
            const f = it.getComponent("food"); if (f) o.food = [f.nutrition, f.saturationModifier, f.canAlwaysEat, f.usingConvertsTo ?? null];
            const c = it.getComponent("compostable"); if (c) o.comp = c.compostingChance;
            const e = it.getComponent("enchantable"); if (e) o.slots = tryv(() => e.slots.map(s => String(s)).sort().join(","));
            const dy = it.getComponent("dyeable"); if (dy) o.dye = [dy.color ?? null, dy.defaultColor ?? null];
            o.w = tryv(() => it.weight); o.lk = it.localizationKey;
            return o;
        });
        more[t.id] = r;
    }
    out("more", more);
    // どの物にどのエンチャントが付くか（canAddEnchantment・レベル 1 と最大）
    const ets = EnchantmentTypes.getAll();
    const mat = {};
    for (const t of ItemTypes.getAll()) {
        
        const r = tryv(() => {
            const e = new ItemStack(t.id).getComponent("enchantable"); if (!e) return undefined;
            return ets.filter(x => { try { return e.canAddEnchantment({ type: x, level: 1 }); } catch { return false; } }).map(x => x.id).sort().join(",");
        });
        if (r !== undefined) mat[t.id] = r;
    }
    out("mat", mat);
    // 並べられない組: 剣・防具・弓・クロスボウ・トライデント・メイス・槍・つるはし・ブーツで、1 つ付けた後に付けられなくなる物
    const conf = {};
    for (const id of ["minecraft:diamond_sword", "minecraft:diamond_chestplate", "minecraft:bow", "minecraft:crossbow", "minecraft:trident", "minecraft:mace", "minecraft:diamond_spear", "minecraft:diamond_pickaxe", "minecraft:diamond_boots", "minecraft:enchanted_book", "minecraft:diamond_helmet", "minecraft:diamond_axe"]) {
        const base = tryv(() => { const e = new ItemStack(id).getComponent("enchantable"); return ets.filter(x => { try { return e.canAddEnchantment({ type: x, level: 1 }); } catch { return false; } }); });
        if (typeof base === "string") { conf[id] = base; continue; }
        const o = {};
        for (const a of base) {
            const it = new ItemStack(id); const e = it.getComponent("enchantable");
            try { e.addEnchantment({ type: a, level: 1 }); } catch (err) { o[a.id] = "ERR"; continue; }
            const lost = base.map(x => [x.id, x.id === a.id ? true : tryv(() => e.canAddEnchantment({ type: x, level: 1 }))]).filter(r => r[1] !== true).map(r => r[0] + (r[1] === false ? "" : "!" + String(r[1]).slice(4, 44))).sort();
            if (lost.length) o[a.id] = lost.join(",");
        }
        conf[id] = o;
    }
    out("conf", conf);
    // getEnchantments の並び: BDS は 3 つの組（身に着けて効く・持って効く・自分に効く）の順で、組の中は付けた順。
    // 本に X → protection → sharpness → efficiency の順で付け、X がどこに出るかで組を決める
    const act = {};
    for (const x of ets) {
        act[x.id] = tryv(() => {
            const it = new ItemStack("minecraft:enchanted_book"); const e = it.getComponent("enchantable");
            e.addEnchantment({ type: x, level: 1 });
            for (const m of ["protection", "sharpness", "efficiency"]) { if (m !== x.id) { try { e.addEnchantment({ type: EnchantmentTypes.get(m), level: 1 }); } catch {} } }
            return e.getEnchantments().map(q => q.type.id).join(",");
        });
    }
    out("act", act);
    // 作り直しの細部: 持てる数を超える・範囲外の耐久・付けられないエンチャント・dyp の型
    const cases = {};
    cases.amount65 = tryv(() => { const it = new ItemStack("minecraft:stone"); it.amount = 65; return it.amount; });
    cases.amount0 = tryv(() => { const it = new ItemStack("minecraft:stone"); it.amount = 0; return it.amount; });
    cases.ctor99 = tryv(() => new ItemStack("minecraft:stone", 99).amount);
    cases.pearl17 = tryv(() => { const it = new ItemStack("minecraft:ender_pearl"); it.amount = 17; return it.amount; });
    cases.dmgOver = tryv(() => { const it = new ItemStack("minecraft:diamond_pickaxe"); it.getComponent("durability").damage = 99999; return 1; });
    cases.dmgMax = tryv(() => { const it = new ItemStack("minecraft:diamond_pickaxe"); const d = it.getComponent("durability"); d.damage = d.maxDurability; return d.damage; });
    cases.enchBad = tryv(() => { const it = new ItemStack("minecraft:diamond_pickaxe"); it.getComponent("enchantable").addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 5 }); return 1; });
    cases.enchOver = tryv(() => { const it = new ItemStack("minecraft:diamond_sword"); it.getComponent("enchantable").addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 6 }); return 1; });
    cases.enchConflict = tryv(() => { const it = new ItemStack("minecraft:diamond_sword"); const e = it.getComponent("enchantable"); e.addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 5 }); e.addEnchantment({ type: EnchantmentTypes.get("smite"), level: 5 }); return e.getEnchantments().map(x => x.type.id + x.level); });
    cases.enchDup = tryv(() => { const it = new ItemStack("minecraft:diamond_sword"); const e = it.getComponent("enchantable"); e.addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 3 }); e.addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 5 }); return e.getEnchantments().map(x => x.type.id + x.level); });
    cases.enchOrder = tryv(() => { const it = new ItemStack("minecraft:diamond_sword"); const e = it.getComponent("enchantable"); for (const [n, l] of [["unbreaking", 3], ["mending", 1], ["sharpness", 5], ["looting", 3], ["fire_aspect", 2], ["knockback", 2]]) e.addEnchantment({ type: EnchantmentTypes.get(n), level: l }); return e.getEnchantments().map(x => x.type.id + x.level); });
    cases.bookEnch = tryv(() => { const it = new ItemStack("minecraft:enchanted_book"); const e = it.getComponent("enchantable"); e.addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 5 }); e.addEnchantment({ type: EnchantmentTypes.get("protection"), level: 4 }); return e.getEnchantments().map(x => x.type.id + x.level); });
    cases.lore21 = tryv(() => { const it = new ItemStack("minecraft:stone"); it.setLore(Array.from({ length: 21 }, (_, i) => "l" + i)); return it.getLore().length; });
    cases.lore20 = tryv(() => { const it = new ItemStack("minecraft:stone"); it.setLore(Array.from({ length: 20 }, (_, i) => "l" + i)); return it.getLore().length; });
    cases.loreLong = tryv(() => { const it = new ItemStack("minecraft:stone"); it.setLore(["x".repeat(51)]); return it.getLore()[0].length; });
    cases.loreRaw = tryv(() => { const it = new ItemStack("minecraft:stone"); it.setLore([{ translate: "item.apple.name" }, "plain", { rawtext: [{ text: "a" }, { text: "b" }] }]); return [it.getLore(), it.getRawLore?.()]; });
    cases.nameLong = tryv(() => { const it = new ItemStack("minecraft:stone"); it.nameTag = "n".repeat(300); return it.nameTag.length; });
    cases.nameEmpty = tryv(() => { const it = new ItemStack("minecraft:stone"); it.nameTag = "a"; it.nameTag = ""; return String(it.nameTag); });
    cases.dypStack = tryv(() => { const it = new ItemStack("minecraft:stone", 2); it.setDynamicProperty("a", 1); return 1; });
    cases.dypTypes = tryv(() => { const it = new ItemStack("minecraft:diamond_sword"); it.setDynamicProperty("s", "x"); it.setDynamicProperty("n", 1.5); it.setDynamicProperty("b", false); it.setDynamicProperty("v", { x: 1, y: 2, z: 3 }); it.setDynamicProperty("i", 7); return [it.getDynamicPropertyIds(), it.getDynamicProperty("v"), it.getDynamicProperty("i"), it.getDynamicPropertyTotalByteCount()]; });
    cases.dypBig = tryv(() => { const it = new ItemStack("minecraft:diamond_sword"); it.setDynamicProperty("s", "x".repeat(40000)); return 1; });
    cases.lockStack = tryv(() => { const it = new ItemStack("minecraft:stone", 5); it.lockMode = "slot"; it.keepOnDeath = true; return [it.lockMode, it.keepOnDeath]; });
    cases.canDestroy = tryv(() => { const it = new ItemStack("minecraft:wooden_axe"); it.setCanDestroy(["minecraft:stone", "oak_log", "minecraft:log", "minecraft:planks", "minecraft:wool"]); return it.getCanDestroy(); });
    cases.canDestroyBad = tryv(() => { const it = new ItemStack("minecraft:wooden_axe"); it.setCanDestroy(["minecraft:not_a_block"]); return it.getCanDestroy(); });
    cases.canPlaceOn = tryv(() => { const it = new ItemStack("minecraft:stone"); it.setCanPlaceOn(["minecraft:stone", "minecraft:dirt", "minecraft:concrete"]); return it.getCanPlaceOn(); });
    cases.dye = tryv(() => { const it = new ItemStack("minecraft:leather_helmet"); const d = it.getComponent("dyeable"); const a = d.color; d.color = { red: 0.2, green: 0.4, blue: 0.6 }; return [a ?? null, d.color, d.defaultColor]; });
    cases.dyeHorse = tryv(() => { const it = new ItemStack("minecraft:leather_horse_armor"); const d = it.getComponent("dyeable"); d.color = { red: 1, green: 0, blue: 0.5019 }; return d.color; });
    cases.potionResolve = tryv(() => { const it = Potions.resolve("minecraft:strong_swiftness", "ThrownSplash"); const p = it.getComponent("potion"); return [it.typeId, p.potionEffectType.id, p.potionDeliveryType.id, p.potionEffectType.durationTicks]; });
    cases.potionBad = tryv(() => Potions.resolve("minecraft:nope", "Consume").typeId);
    cases.potionWater = tryv(() => { const p = new ItemStack("minecraft:potion").getComponent("potion"); return [p.potionEffectType.id, p.potionEffectType.durationTicks, p.isValid]; });
    // 古い名前で ItemStack を作ったときの typeId（command_item_aux.tsv のデータ値 0 の名前）
    cases.legacyNames = Object.fromEntries(["appleenchanted","banner_pattern","boat","carpet","carrotonastick","chain","chest_boat","chorus_fruit_popped","clownfish","concrete","concrete_powder","concretepowder","cooked_fish","coral","coral_block","coral_fan","coral_fan_dead","darkoak_sign","double_plant","double_stone_slab","double_stone_slab2","double_stone_slab3","double_stone_slab4","dye","emptymap","fence","fireball","fireworks","fireworkscharge","fish","glazedterracotta.black","glazedterracotta.blue","glazedterracotta.brown","glazedterracotta.cyan","glazedterracotta.gray","glazedterracotta.green","glazedterracotta.light_blue","glazedterracotta.lime","glazedterracotta.magenta","glazedterracotta.orange","glazedterracotta.pink","glazedterracotta.purple","glazedterracotta.red","glazedterracotta.silver","glazedterracotta.white","glazedterracotta.yellow","grass","horsearmordiamond","horsearmorgold","horsearmoriron","horsearmorleather","leaves","leaves2","light_block","lodestonecompass","log","log2","melon","monster_egg","muttoncooked","muttonraw","nametag","netherstar","pistonarmcollision","planks","prismarineshard","record_11","record_13","record_5","record_blocks","record_bounce","record_cat","record_chirp","record_creator","record_creator_music_box","record_far","record_flurry","record_lava_chicken","record_mall","record_mellohi","record_otherside","record_pigstep","record_precipice","record_relic","record_stal","record_strad","record_tears","record_wait","record_ward","red_flower","reeds","sapling","scute","sealantern","shulker_box","sign","skull","speckled_melon","stained_glass","stained_glass_pane","stained_hardened_clay","stickypistonarmcollision","stone_block_slab","stone_block_slab2","stone_block_slab3","stone_block_slab4","stone_slab","stone_slab2","stone_slab3","stone_slab4","stonebrick","tallgrass","totem","turtle_shell_piece","wood","wooden_slab","wool","yellow_flower"].map(n => [n, tryv(() => new ItemStack("minecraft:" + n).typeId)]));
    cases.shulkerNest = tryv(() => { const a = new ItemStack("minecraft:shulker_box"), b = new ItemStack("minecraft:shulker_box"); a.getComponent("inventory").container.setItem(0, b); return 1; });
    cases.bundleNest = tryv(() => { const a = new ItemStack("minecraft:bundle"), b = new ItemStack("minecraft:bundle"); b.getComponent("inventory").container.setItem(0, new ItemStack("minecraft:stone", 3)); a.getComponent("inventory").container.setItem(0, b); const c = a.getComponent("inventory").container; return [c.size, c.emptySlotsCount, c.getItem(0)?.typeId]; });
    cases.bundleOver = tryv(() => { const a = new ItemStack("minecraft:bundle"); const c = a.getComponent("inventory").container; c.setItem(0, new ItemStack("minecraft:stone", 64)); c.setItem(1, new ItemStack("minecraft:dirt", 64)); return [c.getItem(0)?.amount, c.getItem(1)?.amount]; });
    cases.bundleSlot5 = tryv(() => { const a = new ItemStack("minecraft:bundle"); const c = a.getComponent("inventory").container; c.setItem(5, new ItemStack("minecraft:stone", 3)); return [c.getItem(0)?.typeId ?? null, c.getItem(5)?.typeId ?? null]; });
    cases.shulkerInBundle = tryv(() => { const a = new ItemStack("minecraft:bundle"); a.getComponent("inventory").container.setItem(0, new ItemStack("minecraft:shulker_box")); return 1; });
    cases.shulkerFill = tryv(() => { const a = new ItemStack("minecraft:shulker_box"); const c = a.getComponent("inventory").container; const s = new ItemStack("minecraft:diamond_sword"); s.nameTag = "N"; s.getComponent("durability").damage = 7; c.setItem(26, s); c.setItem(3, new ItemStack("minecraft:stone", 64)); const g = c.getItem(26); return [c.emptySlotsCount, g.nameTag, g.getComponent("durability").damage, a.getLore()]; });
    cases.unbreak = tryv(() => { const it = new ItemStack("minecraft:diamond_pickaxe"); const d = it.getComponent("durability"); d.unbreakable = true; return [d.unbreakable, d.damage]; });
    cases.clone = tryv(() => { const it = new ItemStack("minecraft:diamond_sword"); it.nameTag = "A"; it.setDynamicProperty("k", 1); const c = it.clone(); return [c.nameTag, c.getDynamicProperty("k"), c.isStackableWith(it)]; });
    cases.stackable = tryv(() => { const a = new ItemStack("minecraft:stone", 1), b = new ItemStack("minecraft:stone", 1); b.setLore(["x"]); const c = new ItemStack("minecraft:stone", 1); c.keepOnDeath = true; return [a.isStackableWith(b), a.isStackableWith(c), a.isStackable, new ItemStack("minecraft:diamond_sword").isStackable]; });
    out("cases", cases);
}, 100);

// ---- 人が要る場面（入ってから 3 秒後に順に動かす。鯖移動の読み込みと同じ API） ----
world.afterEvents.playerSpawn.subscribe((ev) => {
    if (!ev.initialSpawn) return;
    const p = ev.player; const R = {};
    const mv = () => Math.round(p.getComponent("minecraft:movement").currentValue * 100000) / 100000;
    const fx = () => p.getEffects().map(e => [e.typeId, e.amplifier, e.duration, e.displayName]);
    const steps = [
        () => { R.mv0 = mv(); R.mvDef = p.getComponent("minecraft:movement").defaultValue; R.set = tryv(() => p.getComponent("minecraft:movement").setCurrentValue(0.3)); R.mvSet = mv(); },
        () => { R.mvSetNext = mv(); R.add = tryv(() => !!p.addEffect("speed", 600, { amplifier: 1 })); R.mvFxSame = mv(); },
        () => { R.mvFx = mv(); p.addEffect("slowness", 600, { amplifier: 0 }); },
        () => { R.mvFx2 = mv(); R.set2 = p.getComponent("minecraft:movement").setCurrentValue(0.5); R.mvSet2 = mv(); },
        () => { R.mvSet2Next = mv(); p.removeEffect("slowness"); },
        () => { R.mvRm1 = mv(); p.removeEffect("speed"); },
        () => { R.mvRm2 = mv(); R.fx0 = fx(); },
        () => { R.reset = tryv(() => p.getComponent("minecraft:movement").resetToDefaultValue()); R.mvReset = mv();
            p.addEffect("haste", 20000000, { amplifier: 0 }); p.addEffect("speed", 1200, { amplifier: 1, showParticles: true }); p.addEffect("night_vision", 300); p.addEffect("absorption", 400, { amplifier: 3 }); R.fxSame = fx(); },
        () => { R.fx1 = fx(); R.fxBig = tryv(() => !!p.addEffect("strength", 20000001)); R.fxNeg = tryv(() => !!p.addEffect("strength", -1)); R.fxZero = tryv(() => String(p.addEffect("strength", 0))); R.fxAmp = tryv(() => !!p.addEffect("jump_boost", 100, { amplifier: 256 })); },
        () => { p.getEffects().forEach(e => p.removeEffect(e.typeId)); },
        () => { R.fxCleared = fx(); R.mvEnd = mv();
            // 経験値: 読み込みと同じ順（resetLevel → addLevels → addExperience(差)）
            R.xp0 = [p.level, p.getTotalXp(), p.xpEarnedAtCurrentLevel, p.totalXpNeededForNextLevel];
            p.resetLevel(); p.addLevels(37); R.xp1 = [p.level, p.getTotalXp(), p.xpEarnedAtCurrentLevel, p.totalXpNeededForNextLevel];
            R.addXp = p.addExperience(2418 - p.getTotalXp()); R.xp2 = [p.level, p.getTotalXp(), p.xpEarnedAtCurrentLevel, p.totalXpNeededForNextLevel];
            R.addXpNeg = tryv(() => p.addExperience(-100)); R.xp3 = [p.level, p.getTotalXp(), p.xpEarnedAtCurrentLevel];
            R.addLvNeg = tryv(() => p.addLevels(-40)); R.xp4 = [p.level, p.getTotalXp(), p.xpEarnedAtCurrentLevel];
            p.resetLevel(); R.addXpBig = tryv(() => p.addExperience(1000000)); R.xp5 = [p.level, p.getTotalXp(), p.xpEarnedAtCurrentLevel, p.totalXpNeededForNextLevel];
            p.resetLevel(); p.addLevels(16); p.addExperience(3); R.xp6 = [p.level, p.getTotalXp(), p.xpEarnedAtCurrentLevel, p.totalXpNeededForNextLevel];
            const X = () => [p.level, p.getTotalXp(), p.xpEarnedAtCurrentLevel, p.totalXpNeededForNextLevel];
            const at = (lv, xp) => { p.resetLevel(); p.addLevels(lv); p.addExperience(xp); };
            at(37, 50); R.xa = [p.addLevels(-5), X()];
            at(5, 3); R.xb = [p.addLevels(-10), X()];
            at(37, 50); R.xc = [p.addExperience(-30), X()];
            at(37, 50); R.xe = [p.addLevels(2), X()];
            at(37, 50); R.xf = [p.addExperience(200), X()];
            at(37, 174); R.xg = [p.addLevels(-36), X()];
            at(30, 111); R.xh = [p.addLevels(1), X()];
            at(2, 5); R.xi = [p.addExperience(-3), X(), p.addExperience(-3), X()];
            at(0, 0); R.xj = [p.addExperience(2.7), X(), tryv(() => p.addLevels(1.9)), X()];
            at(0, 0); R.xk = [tryv(() => p.addLevels(24792)), X(), tryv(() => p.addLevels(1)), p.level, tryv(() => p.addExperience(100000)), X(), tryv(() => p.addLevels(-1)), X()];
            at(0, 0); R.xl = [tryv(() => p.addExperience(16777217)), tryv(() => p.addExperience(-16777217)), tryv(() => p.addLevels(-16777217)), tryv(() => p.addLevels(16777217))];
            p.resetLevel(); p.addLevels(31); R.xp7 = [p.level, p.getTotalXp(), p.xpEarnedAtCurrentLevel, p.totalXpNeededForNextLevel]; p.resetLevel(); },
        () => {
            const h = p.getComponent("health"); R.hp0 = [h.currentValue, h.defaultValue, h.effectiveMax, h.effectiveMin];
            R.hpSet = tryv(() => h.setCurrentValue(13)); R.hp1 = h.currentValue; R.hpOver = tryv(() => h.setCurrentValue(40)); R.hp2 = h.currentValue; R.hpNeg = tryv(() => h.setCurrentValue(-5)); R.hp3 = h.currentValue; h.setCurrentValue(7.5); R.hp4 = h.currentValue; h.resetToMaxValue(); },
        () => {
            const c = p.getComponent("inventory").container; const eq = p.getComponent("equippable");
            c.clearAll(); R.size = [c.size, c.emptySlotsCount, p.getComponent("inventory").inventorySize];
            const I = (id, n = 1) => new ItemStack(id, n);
            R.add1 = tryv(() => c.addItem(I("minecraft:stone", 64)) ?? null);
            R.add99 = tryv(() => { const r = c.addItem(I("minecraft:dirt", 99)); return [r ? r.amount : null, c.getItem(1)?.amount, c.getItem(2)?.amount]; });
            R.setBig = tryv(() => { c.setItem(35, I("minecraft:diamond", 64)); return c.getItem(35).amount; });
            R.setOut = tryv(() => { c.setItem(36, I("minecraft:diamond", 1)); return 1; });
            R.setLock = tryv(() => { const it = I("minecraft:iron_sword"); it.lockMode = "slot"; it.keepOnDeath = true; c.setItem(5, it); const g = c.getItem(5); return [g.lockMode, g.keepOnDeath]; });
            R.setUndef = tryv(() => { c.setItem(5, undefined); return c.getItem(5) ?? null; });
            R.fill = tryv(() => { for (let i = 0; i < 36; i++) c.setItem(i, I("minecraft:cobblestone", 64)); const r = c.addItem(I("minecraft:diamond", 5)); return [c.emptySlotsCount, r ? [r.typeId, r.amount] : null]; });
            R.partial = tryv(() => { c.setItem(0, I("minecraft:diamond", 62)); const r = c.addItem(I("minecraft:diamond", 5)); return [c.getItem(0).amount, r ? r.amount : null]; });
            c.clearAll();
            const slots = ["Head", "Chest", "Legs", "Feet", "Offhand", "Mainhand", "Body"];
            R.eq = {};
            for (const [sl, id] of [["Head", "minecraft:diamond_helmet"], ["Head", "minecraft:carved_pumpkin"], ["Head", "minecraft:stone"], ["Head", "minecraft:diamond_boots"], ["Chest", "minecraft:elytra"], ["Chest", "mc:wafuku_yellow"], ["Legs", "minecraft:netherite_leggings"], ["Feet", "minecraft:diamond_boots"],
                ["Offhand", "minecraft:shield"], ["Offhand", "minecraft:diamond"], ["Offhand", "minecraft:totem_of_undying"], ["Offhand", "minecraft:arrow"], ["Mainhand", "minecraft:diamond_sword"], ["Body", "minecraft:wolf_armor"], ["Head", "minecraft:player_head"], ["Head", "minecraft:turtle_helmet"]]) {
                R.eq[sl + ":" + id] = tryv(() => { const ok = eq.setEquipment(sl, I(id)); return [ok, eq.getEquipment(sl)?.typeId ?? null]; });
            }
            R.eqAll = slots.map(sl => tryv(() => eq.getEquipment(sl)?.typeId ?? null));
            R.eqClear = slots.map(sl => tryv(() => eq.setEquipment(sl, undefined)));
            R.sel = [p.selectedSlotIndex, c.getItem(p.selectedSlotIndex)?.typeId ?? null];
            R.eqStack = tryv(() => { const ok = eq.setEquipment("Offhand", I("minecraft:arrow", 64)); return [ok, eq.getEquipment("Offhand")?.amount ?? null]; });
            R.eqSlot = tryv(() => { const s = eq.getEquipmentSlot("Offhand"); return [s.typeId, s.amount, s.lockMode]; });
            eq.setEquipment("Offhand", undefined);
            R.dp = tryv(() => { p.setDynamicProperty("karo:probe", true); p.setDynamicProperty("karo:probe2", "x"); const r = [p.getDynamicProperty("karo:probe"), p.getDynamicPropertyIds().filter(k => k.startsWith("karo:probe")).sort()]; p.setDynamicProperty("karo:probe", undefined); p.setDynamicProperty("karo:probe2", undefined); return r; });
            R.tags = tryv(() => { p.addTag("status:loading"); const a = p.hasTag("status:loading"); const b = p.removeTag("status:loading"); const c2 = p.removeTag("status:loading"); return [a, b, c2]; });
            R.misc = [p.getGameMode(), p.isValid, typeof p.id, p.dimension.id, p.name, p.clientSystemInfo?.platformType, p.graphicsMode, p.inputInfo?.lastInputModeUsed, p.isOp?.() ?? p.playerPermissionLevel];
        },
        () => out("player", R),
    ];
    let i = 0;
    const run = () => { if (!p.isValid) return; try { steps[i](); } catch (e) { R["ERR" + i] = String(e?.message ?? e).slice(0, 120); } if (++i < steps.length) system.runTimeout(run, 4); };
    system.runTimeout(run, 60);
});
