// karo-server の ScriptAPI の試験（gt-join scd: C 持ち物・アイテム、D 次元・ブロック）。
// チャットの「?cd」で全部を順に試し、「KTCD:ok 名前」「KTCD:ng 名前: 中身」、最後に「KTCD:done 合格/全部」を返す。
// 「?cdperf」は getBlock・getEntities を多く呼んで時間（ms）を返す。
import { world, system, ItemStack, ItemTypes, EnchantmentTypes, BlockPermutation, BlockTypes, BlockVolume, ListBlockVolume, Container, EquipmentSlot } from "@minecraft/server";

const say = (p, s) => p.sendMessage("KTCD:" + s);

function runAll(p) {
    const results = [];
    const t = (name, f) => {
        try {
            const r = f();
            if (r === true) results.push(["ok", name]);
            else results.push(["ng", `${name}: ${JSON.stringify(r)}`]);
        } catch (e) {
            results.push(["ng", `${name}: 投げた ${e?.message ?? e}`]);
        }
    };
    const inv = p.getComponent("inventory").container;
    const dim = p.dimension;
    const base = { x: Math.floor(p.location.x) + 4, y: Math.floor(p.location.y), z: Math.floor(p.location.z) + 4 };
    const at = (dx, dy, dz) => ({ x: base.x + dx, y: base.y + dy, z: base.z + dz });

    // ---- C: アイテム ----
    t("ItemStack 剣の欄（耐久・エンチャント・名前・説明文・ロック・残る・置ける/壊せる・動的プロパティ）が setItem/getItem で残る", () => {
        const it = new ItemStack("minecraft:diamond_sword");
        const d = it.getComponent("minecraft:durability");
        if (!d || d.maxDurability < 1000) return ["durability", d?.maxDurability];
        d.damage = 10;
        it.getComponent("enchantable").addEnchantment({ type: EnchantmentTypes.get("sharpness"), level: 3 });
        it.nameTag = "KT剣";
        it.setLore(["a", "b"]);
        it.lockMode = "slot";
        it.keepOnDeath = true;
        it.setCanDestroy(["minecraft:stone"]);
        it.setDynamicProperty("kt", 42);
        it.setDynamicProperty("v", { x: 1, y: 2, z: 3 });
        inv.setItem(1, it);
        const b = inv.getItem(1);
        const e = b.getComponent("enchantable").getEnchantments();
        const got = [b.typeId, b.amount, b.getComponent("durability").damage, e.length, e[0]?.type.id, e[0]?.level, b.nameTag, b.getLore().join(","), b.lockMode, b.keepOnDeath, b.getCanDestroy()[0], b.getDynamicProperty("kt"), b.getDynamicProperty("v").z];
        const want = ["minecraft:diamond_sword", 1, 10, 1, "sharpness", 3, "KT剣", "a,b", "slot", true, "minecraft:stone", 42, 3];
        return JSON.stringify(got) === JSON.stringify(want) || got;
    });
    t("clone・isStackableWith・重ねられる物の動的プロパティは投げる", () => {
        const a = new ItemStack("minecraft:diamond", 3);
        const b = a.clone();
        b.amount = 5;
        const c = a.clone();
        c.nameTag = "x";
        let threw = false;
        try { a.setDynamicProperty("k", 1); } catch { threw = true; }
        return (a.isStackableWith(b) && !a.isStackableWith(c) && threw && a.maxAmount === 64) || [a.isStackableWith(b), a.isStackableWith(c), threw];
    });
    t("エンチャント: 両立しない（鋭さと聖なる力）・道具に合わない（剣に効率）は付けられない", () => {
        const it = new ItemStack("minecraft:iron_sword");
        const en = it.getComponent("enchantable");
        en.addEnchantment({ type: EnchantmentTypes.get("minecraft:sharpness"), level: 1 });
        const smite = en.canAddEnchantment({ type: EnchantmentTypes.get("smite"), level: 1 });
        const eff = en.canAddEnchantment({ type: EnchantmentTypes.get("efficiency"), level: 1 });
        const unb = en.canAddEnchantment({ type: EnchantmentTypes.get("unbreaking"), level: 3 });
        const lv = en.canAddEnchantment({ type: EnchantmentTypes.get("unbreaking"), level: 4 });
        return (!smite && !eff && unb && !lv && EnchantmentTypes.get("sharpness").maxLevel === 5) || [smite, eff, unb, lv];
    });
    t("ItemTypes・食べ物・色・ポーション", () => {
        const apple = new ItemStack(ItemTypes.get("apple"));
        const f = apple.getComponent("food");
        const helm = new ItemStack("minecraft:leather_helmet");
        const dye = helm.getComponent("dyeable");
        dye.color = { red: 1, green: 0, blue: 0 };
        inv.setItem(2, helm);
        const back = inv.getItem(2).getComponent("dyeable").color;
        const pot = new ItemStack("minecraft:splash_potion");
        return (ItemTypes.get("nosuch:thing") === undefined && apple.typeId === "minecraft:apple" && f?.nutrition === 4 && back?.red === 1 && back?.green === 0 && pot.getComponent("potion")?.potionDeliveryType.id === "ThrownSplash" && !apple.getComponent("durability")) || [f?.nutrition, back];
    });
    t("知らない NBT（説明文の RawMessage・ほかの鍵）を持ち回る", () => {
        const it = new ItemStack("minecraft:paper");
        it.setLore([{ rawtext: [{ translate: "item.apple.name" }] }]);
        inv.setItem(3, it);
        const raw = inv.getItem(3).getRawLore()[0];
        return raw?.rawtext?.[0]?.translate === "item.apple.name" || raw;
    });
    t("本（book: setContents・signBook・getPageContent）が setItem/getItem で残る", () => {
        const it = new ItemStack("minecraft:writable_book");
        const bk = it.getComponent("book");
        bk.setContents(["一ページ", { rawtext: [{ text: "二" }] }]);
        bk.signBook("題", "作者");
        inv.setItem(4, it);
        const b = inv.getItem(4).getComponent("book");
        return (inv.getItem(4).typeId === "minecraft:written_book" && b.isSigned && b.title === "題" && b.author === "作者" && b.pageCount === 2 && b.getPageContent(0) === "一ページ" && b.getRawPageContent(1).rawtext[0].text === "二") || [b?.title, b?.pageCount, b?.contents];
    });
    t("Container: addItem は重ねる・emptySlotsCount・find・contains・firstEmptySlot", () => {
        for (let i = 4; i < 36; i++) inv.setItem(i, undefined);
        const empty0 = inv.emptySlotsCount;
        inv.setItem(5, new ItemStack("minecraft:cobblestone", 60));
        const left = inv.addItem(new ItemStack("minecraft:cobblestone", 10));
        const s5 = inv.getItem(5).amount;
        const f = inv.find(new ItemStack("minecraft:cobblestone"));
        const has = inv.contains(new ItemStack("minecraft:cobblestone", 70));
        const not = inv.contains(new ItemStack("minecraft:cobblestone", 71));
        return (left === undefined && s5 === 64 && f !== undefined && has && !not && inv.size === 36 && inv.emptySlotsCount === empty0 - 2) || [left, s5, f, has, not, inv.emptySlotsCount, empty0];
    });
    t("Container: moveItem（重ねる）・swapItems・transferItem・getSlot", () => {
        inv.setItem(10, new ItemStack("minecraft:dirt", 5));
        inv.setItem(11, new ItemStack("minecraft:dirt", 7));
        inv.moveItem(10, 11, inv);
        const a = [inv.getItem(10), inv.getItem(11)?.amount];
        inv.setItem(12, new ItemStack("minecraft:sand", 1));
        inv.swapItems(11, 12, inv);
        const b = [inv.getItem(11)?.typeId, inv.getItem(12)?.typeId];
        const slot = inv.getSlot(12);
        slot.amount = 3;
        slot.nameTag = "砂";
        const c = [inv.getItem(12).amount, inv.getItem(12).nameTag, slot.typeId];
        const left = inv.transferItem(12, inv);
        return (a[0] === undefined && a[1] === 12 && b[0] === "minecraft:sand" && b[1] === "minecraft:dirt" && c[0] === 3 && c[1] === "砂" && left === undefined) || [a, b, c, left];
    });
    t("equippable: 頭・胸・左手・手（選んでいる場所）・totalArmor・getEquipmentSlot", () => {
        const eq = p.getComponent("equippable");
        eq.setEquipment(EquipmentSlot.Head, new ItemStack("minecraft:iron_helmet"));
        eq.setEquipment("Chest", new ItemStack("minecraft:diamond_chestplate"));
        eq.setEquipment("Offhand", new ItemStack("minecraft:shield"));
        inv.setItem(p.selectedSlotIndex, new ItemStack("minecraft:stick", 2));
        const r = [eq.getEquipment("Head")?.typeId, eq.getEquipment("Chest")?.typeId, eq.getEquipment("Offhand")?.typeId, eq.getEquipment("Mainhand")?.typeId, eq.totalArmor, eq.totalToughness, eq.getEquipmentSlot("Head").typeId];
        const want = ["minecraft:iron_helmet", "minecraft:diamond_chestplate", "minecraft:shield", "minecraft:stick", 10, 2, "minecraft:iron_helmet"];
        return JSON.stringify(r) === JSON.stringify(want) || r;
    });

    // ---- D: ブロック ----
    t("setBlockType・getBlock・isSolid/isAir・above/below・permutation", () => {
        dim.setBlockType(at(0, 0, 0), "minecraft:stone");
        dim.setBlockType(at(0, 1, 0), "minecraft:air");
        const b = dim.getBlock(at(0, 0, 0));
        const up = b.above();
        return (b.typeId === "minecraft:stone" && b.isSolid && !b.isAir && up.isAir && up.below().typeId === "minecraft:stone" && b.permutation.type.id === "minecraft:stone" && b.location.x === base.x) || [b.typeId, b.isSolid, up.typeId];
    });
    t("BlockPermutation.resolve・withState・getState・setPermutation・matches・BlockTypes", () => {
        const log = BlockPermutation.resolve("minecraft:oak_log", { pillar_axis: "x" });
        dim.setBlockPermutation(at(1, 0, 0), log);
        const b = dim.getBlock(at(1, 0, 0));
        const z = b.permutation.withState("pillar_axis", "z");
        b.setPermutation(z);
        let threw = false;
        try { BlockPermutation.resolve("minecraft:oak_log", { nosuch: 1 }); } catch { threw = true; }
        return (b.permutation.getState("pillar_axis") === "z" && b.matches("oak_log", { pillar_axis: "z" }) && !b.matches("oak_log", { pillar_axis: "x" }) && threw && BlockTypes.get("minecraft:stone")?.id === "minecraft:stone" && BlockTypes.get("nosuch:block") === undefined && b.permutation.getAllStates().pillar_axis === "z") || [b.permutation.getAllStates()];
    });
    t("fillBlocks（BlockVolume・blockFilter で石だけ置き換え）", () => {
        const v = new BlockVolume(at(-1, 0, 2), at(1, 0, 4));
        const r1 = dim.fillBlocks(v, "minecraft:glass");
        dim.setBlockType(at(0, 0, 3), "minecraft:stone");
        const r2 = dim.fillBlocks(v, BlockPermutation.resolve("minecraft:gold_block"), { blockFilter: { includeTypes: ["minecraft:stone"] } });
        return (r1.getCapacity() === 9 && r2.getCapacity() === 1 && dim.getBlock(at(0, 0, 3)).typeId === "minecraft:gold_block" && dim.getBlock(at(1, 0, 4)).typeId === "minecraft:glass" && v.getCapacity() === 9 && v.isInside(at(0, 0, 3)) && [...v.getBlockLocationIterator()].length === 9) || [r1.getCapacity(), r2.getCapacity()];
    });
    t("getTopmostBlock・getBlockFromRay・getBlockBelow", () => {
        dim.fillBlocks(new BlockVolume(at(3, 1, 0), at(3, 20, 0)), "minecraft:air");
        dim.setBlockType(at(3, 5, 0), "minecraft:diamond_block");
        const top = dim.getTopmostBlock({ x: base.x + 3, z: base.z });
        const hit = dim.getBlockFromRay({ x: base.x + 3.5, y: base.y + 15, z: base.z + 0.5 }, { x: 0, y: -1, z: 0 }, { maxDistance: 30 });
        const below = dim.getBlockBelow({ x: base.x + 3.5, y: base.y + 15, z: base.z + 0.5 });
        return (top?.typeId === "minecraft:diamond_block" && hit?.block.typeId === "minecraft:diamond_block" && hit.face === "Up" && below?.y === base.y + 5) || [top?.typeId, top?.y, hit?.block?.typeId, hit?.face, below?.y];
    });
    t("チェストの inventory（getComponent・size・setItem/getItem・addItem）", () => {
        dim.setBlockType(at(5, 0, 0), "minecraft:chest");
        const c = dim.getBlock(at(5, 0, 0)).getComponent("inventory")?.container;
        if (!c) return "no container";
        c.setItem(0, new ItemStack("minecraft:apple", 5));
        c.addItem(new ItemStack("minecraft:apple", 3));
        const none = dim.getBlock(at(0, 0, 0)).getComponent("inventory");
        return (c.size === 27 && c.getItem(0)?.amount === 8 && none === undefined && c.emptySlotsCount === 26) || [c.size, c.getItem(0)?.amount, c.emptySlotsCount];
    });
    t("看板の文字（sign: setText/getText）", () => {
        dim.setBlockType(at(6, 0, 0), "minecraft:standing_sign");
        const s = dim.getBlock(at(6, 0, 0)).getComponent("sign");
        if (!s) return "no sign";
        s.setText("こんにちは");
        return dim.getBlock(at(6, 0, 0)).getComponent("sign").getText() === "こんにちは" || s.getText();
    });

    // ---- D: 次元 ----
    t("spawnEntity・getEntities（type・location・maxDistance・closest・tags・families・excludeTypes・scoreOptions）・getPlayers（name）", () => {
        const cow = dim.spawnEntity("minecraft:cow", at(0, 1, -3));
        cow.addTag("kt_cow");
        const near = { location: at(0, 1, -3), maxDistance: 3 };
        const a = dim.getEntities({ ...near, type: "minecraft:cow" }).length;
        const b = dim.getEntities({ tags: ["kt_cow"] }).length;
        const c = dim.getEntities({ ...near, families: ["cow"], excludeTypes: ["minecraft:player"] }).some((e) => e.id === cow.id);
        const d = dim.getEntities({ location: p.location, closest: 1 })[0]?.id === p.id;
        const e = dim.getPlayers({ name: p.name }).length;
        const f = dim.getEntities({ tags: ["kt_cow"], excludeTags: ["kt_cow"] }).length;
        world.scoreboard.getObjective("ktcd") ?? world.scoreboard.addObjective("ktcd", "ktcd");
        p.runCommand("scoreboard players set @s ktcd 5");
        const g = dim.getPlayers({ scoreOptions: [{ objective: "ktcd", minScore: 4, maxScore: 6 }] }).length;
        const h = dim.getPlayers({ scoreOptions: [{ objective: "ktcd", minScore: 6 }] }).length;
        return (cow.typeId === "minecraft:cow" && a >= 1 && b === 1 && c && d && e === 1 && f === 0 && g === 1 && h === 0 && p.matches({ name: p.name }) && !cow.matches({ type: "minecraft:pig" })) || [a, b, c, d, e, f, g, h];
    });
    t("spawnItem（落ちている物のエンティティ）", () => {
        const e = dim.spawnItem(new ItemStack("minecraft:emerald", 2), at(0, 2, -5));
        return (e?.typeId === "minecraft:item" && e.isValid) || e?.typeId;
    });
    t("天気（setWeather/getWeather）・音・粒・爆発（壊さない）", () => {
        dim.setWeather("Rain", 200);
        const r = dim.getWeather();
        dim.setWeather("Clear");
        dim.playSound("random.orb", p.location, { volume: 0.5, pitch: 1.2 });
        dim.spawnParticle("minecraft:heart_particle", p.location);
        dim.setBlockType(at(8, 0, 0), "minecraft:stone");
        dim.createExplosion(at(8, 1, 0), 2, { breaksBlocks: false });
        return (r === "Rain" && dim.getWeather() === "Clear" && dim.getBlock(at(8, 0, 0)).typeId === "minecraft:stone") || [r, dim.getWeather()];
    });
    t("structureManager（createFromWorld・get・place・delete）", () => {
        const sm = world.structureManager;
        const s = sm.createFromWorld("ktcd:box", dim, at(-1, 0, 2), at(1, 0, 4));
        sm.place("ktcd:box", dim, at(-1, 3, 2));
        const placed = dim.getBlock(at(0, 3, 3)).typeId;
        const got = sm.get("ktcd:box");
        const del = sm.delete("ktcd:box");
        return (s?.size.x === 3 && s.size.y === 1 && placed === "minecraft:gold_block" && got?.id === "ktcd:box" && del && sm.get("ktcd:box") === undefined) || [s?.size, placed, got?.id, del];
    });
    t("world: getDimension・時刻・月・ListBlockVolume", () => {
        const l = new ListBlockVolume([{ x: 0, y: 0, z: 0 }, { x: 2, y: 0, z: 0 }]);
        const tm = world.tickingAreaManager;
        tm.createTickingArea("ktcd_area", { dimension: dim, from: at(0, 0, 0), to: at(20, 0, 20) });
        const had = tm.hasTickingArea("ktcd_area") && tm.getTickingArea("ktcd_area").chunkCount >= 1;
        tm.removeTickingArea("ktcd_area");
        if (!had || tm.hasTickingArea("ktcd_area")) return "tickingArea";
        return (world.getDimension("overworld") === dim && typeof world.getMoonPhase() === "number" && world.getTimeOfDay() >= 0 && l.getCapacity() === 2 && l.getSpan().x === 3 && l.isInside({ x: 2, y: 0, z: 0 }) && !l.isInside({ x: 1, y: 0, z: 0 })) || "x";
    });

    let ok = 0;
    for (const [r, s] of results) {
        if (r === "ok") ok++;
        say(p, `${r} ${s}`);
    }
    say(p, `done ${ok}/${results.length}`);
}

function perf(p) {
    const dim = p.dimension;
    const l = p.location;
    let t0 = Date.now();
    let n = 0;
    for (let i = 0; i < 10000; i++) {
        const b = dim.getBlock({ x: l.x + (i % 20), y: l.y - 1, z: l.z + ((i / 20) | 0) % 20 });
        if (b && b.typeId !== "minecraft:air") n++;
    }
    const tb = Date.now() - t0;
    t0 = Date.now();
    let m = 0;
    for (let i = 0; i < 1000; i++) m += dim.getEntities({ location: l, maxDistance: 16, excludeTypes: ["minecraft:item"] }).length;
    const te = Date.now() - t0;
    t0 = Date.now();
    const inv = p.getComponent("inventory").container;
    for (let i = 0; i < 1000; i++) inv.getItem(i % 36);
    const ti = Date.now() - t0;
    say(p, `perf getBlock+typeId x10000=${tb}ms solid=${n} getEntities x1000=${te}ms n=${m} getItem x1000=${ti}ms`);
}

world.beforeEvents.chatSend.subscribe((ev) => {
    if (ev.message === "?cd" || ev.message === "?cdperf") {
        ev.cancel = true;
        const p = ev.sender;
        system.run(() => (ev.message === "?cd" ? runAll(p) : perf(p)));
    }
});
