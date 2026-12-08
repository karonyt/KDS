// Earth（KaroEarthBehavior）が多く呼ぶ実体・次元・世界まわりを BDS と karo で比べる（12/8）
import { world, system, BlockVolume, GameMode, ItemStack } from "@minecraft/server";
const log = (s) => console.warn("EP " + s);
const S = (v) => { try { return JSON.stringify(v, (k, x) => (typeof x === "number" && !Number.isInteger(x) ? Math.round(x * 1e3) / 1e3 : x)); } catch (e) { return String(v); } };
const T = (name, f) => { try { log(`${name} -> ${S(f())}`); } catch (err) { log(`${name} -> ERR ${String(err?.name ?? "")}|${String(err).replace(/\n/g, " ").slice(0, 240)}`); } };
const fl = (v) => ({ x: Math.floor(v.x), y: Math.floor(v.y), z: Math.floor(v.z) });
const add = (a, x, y, z) => ({ x: a.x + x, y: a.y + y, z: a.z + z });
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    const p = e.player;
    system.runTimeout(() => {
        const d = p.dimension;
        // 空の中の決まった場所（ワールドの違いを避ける）
        const base = { x: Math.floor(p.location.x), y: 200, z: Math.floor(p.location.z) };
        p.teleport(add(base, 0.5, 2, 0.5), { rotation: { x: 10, y: 90 } });
        system.runTimeout(() => {
            // ---- タグ ----
            T("tag add", () => [p.addTag("a1"), p.addTag("a1"), p.hasTag("a1"), p.removeTag("a1"), p.removeTag("a1"), p.hasTag("a1")]);
            T("tag empty", () => p.addTag(""));
            T("tag long", () => p.addTag("x".repeat(300)));
            T("tags list", () => { p.addTag("zz"); p.addTag("aa"); const t = p.getTags().filter((x) => x === "zz" || x === "aa"); p.removeTag("zz"); p.removeTag("aa"); return t; });
            // ---- 動的プロパティ ----
            T("dp basic", () => { p.setDynamicProperty("n", 1.5); p.setDynamicProperty("s", "x"); p.setDynamicProperty("b", false); p.setDynamicProperty("v", { x: 1, y: 2, z: 3 }); return [p.getDynamicProperty("n"), p.getDynamicProperty("s"), p.getDynamicProperty("b"), p.getDynamicProperty("v"), p.getDynamicProperty("none")]; });
            T("dp ids", () => p.getDynamicPropertyIds().sort());
            T("dp bytes", () => p.getDynamicPropertyTotalByteCount());
            T("dp unset", () => { p.setDynamicProperty("n", undefined); p.setDynamicProperty("s"); return [p.getDynamicProperty("n"), p.getDynamicProperty("s"), p.getDynamicPropertyIds().sort()]; });
            T("dp object", () => p.setDynamicProperty("o", { a: 1 }));
            T("dp array", () => p.setDynamicProperty("o", [1, 2]));
            T("dp null", () => p.setDynamicProperty("o", null));
            T("dp bigint", () => p.setDynamicProperty("o", 1n));
            T("dp long string", () => { p.setDynamicProperty("ls", "x".repeat(40000)); return p.getDynamicProperty("ls")?.length; });
            T("dp clear", () => { p.clearDynamicProperties(); return [p.getDynamicPropertyIds(), p.getDynamicPropertyTotalByteCount()]; });
            T("dp set multi", () => { p.setDynamicProperties({ m1: 1, m2: "b" }); const r = [p.getDynamicProperty("m1"), p.getDynamicProperty("m2")]; p.clearDynamicProperties(); return r; });
            // ---- 体力・属性 ----
            T("health", () => { const h = p.getComponent("health"); return [h.typeId, h.currentValue, h.defaultValue, h.effectiveMax, h.effectiveMin]; });
            T("health set", () => { const h = p.getComponent("minecraft:health"); return [h.setCurrentValue(10), h.currentValue, h.setCurrentValue(50), h.currentValue, h.setCurrentValue(-5), h.currentValue, h.resetToMaxValue(), h.currentValue]; });
            T("movement", () => { const m = p.getComponent("movement"); return [m.typeId, m.currentValue, m.defaultValue, m.effectiveMax, m.effectiveMin]; });
            T("hunger", () => { const m = p.getComponent("minecraft:player.hunger"); return [m.currentValue, m.defaultValue, m.effectiveMax, m.setCurrentValue(10), m.currentValue, m.setCurrentValue(20)]; });
            T("lava/water", () => [p.getComponent("lava_movement")?.currentValue, p.getComponent("underwater_movement")?.currentValue]);
            T("comp unknown", () => [String(p.getComponent("nope")), String(p.getComponent("minecraft:tameable")), p.hasComponent("health"), p.hasComponent("nope")]);
            T("comp list", () => p.getComponents().map((c) => c.typeId).sort());
            T("inventory size", () => [p.getComponent("inventory").container.size, p.getComponent("inventory").inventorySize, p.getComponent("inventory").containerType]);
            // ---- 効果 ----
            T("effect add", () => { const r = p.addEffect("speed", 200, { amplifier: 2, showParticles: false }); const f = p.getEffect("speed"); return [String(r), f.typeId, f.duration, f.amplifier, f.displayName, f.isValid]; });
            T("effect add again lower", () => { p.addEffect("speed", 100, { amplifier: 0 }); const f = p.getEffect("minecraft:speed"); return [f.duration, f.amplifier]; });
            T("effect bad", () => p.addEffect("nope", 10));
            T("effect 0", () => p.addEffect("speed", 0));
            T("effect huge", () => p.addEffect("speed", 20000001));
            T("effect amp 300", () => p.addEffect("speed", 10, { amplifier: 300 }));
            T("effects", () => p.getEffects().map((f) => [f.typeId, f.amplifier]));
            T("effect remove", () => [p.removeEffect("speed"), p.removeEffect("speed"), String(p.getEffect("speed"))]);
            // ---- 位置・向き ----
            T("loc", () => { const l = p.location, h = p.getHeadLocation(); return [l.x - base.x, l.y - base.y, l.z - base.z, h.y - l.y]; });
            T("rotation", () => p.getRotation());
            T("view", () => p.getViewDirection());
            T("teleport rot", () => { p.teleport(add(base, 0.5, 2, 0.5), { rotation: { x: -30, y: 45 } }); return p.getRotation(); });
            T("teleport facing", () => { p.teleport(add(base, 0.5, 2, 0.5), { facingLocation: add(base, 10.5, 2, 0.5) }); return p.getRotation(); });
            T("tryTeleport solid", () => { d.setBlockType(add(base, 3, 2, 0), "minecraft:stone"); d.setBlockType(add(base, 3, 3, 0), "minecraft:stone"); const r = p.tryTeleport(add(base, 3.5, 2, 0.5), { checkForBlocks: true }); return [r, Math.floor(p.location.x) - base.x]; });
            T("velocity", () => p.getVelocity());
            // ---- コマンド ----
            T("runCommand say", () => p.runCommand("say hi").successCount);
            T("runCommand tag", () => [p.runCommand("tag @s add rc").successCount, p.hasTag("rc"), p.runCommand("tag @s remove nope").successCount]);
            T("runCommand bad", () => p.runCommand("nosuch"));
            T("runCommand slash", () => p.runCommand("/say hi").successCount);
            T("dim runCommand", () => d.runCommand("testfor @a").successCount);
            T("gamemode", () => { const a = p.getGameMode(); p.setGameMode(GameMode.Survival); const b = p.getGameMode(); return [a, b]; });
            // ---- 実体を出す ----
            const at = add(base, 0.5, 2, 4.5);
            d.setBlockType(add(base, 0, 1, 4), "minecraft:stone");
            let pig;
            T("spawn pig", () => { pig = d.spawnEntity("minecraft:pig", at); return [pig.typeId, typeof pig.id, pig.isValid, Math.round(pig.location.y - base.y), pig.nameTag]; });
            T("spawn bad", () => d.spawnEntity("minecraft:nope", at));
            T("spawn no ns", () => d.spawnEntity("pig", at).typeId);
            T("pig health", () => { const h = pig.getComponent("health"); return [h.currentValue, h.effectiveMax, h.defaultValue]; });
            T("pig comps", () => pig.getComponents().map((c) => c.typeId).sort());
            T("pig lava set", () => { const c = pig.getComponent("lava_movement"); return c ? [c.currentValue, c.setCurrentValue(0.5), c.currentValue] : "none"; });
            T("pig move set", () => { const c = pig.getComponent("movement"); return [c.currentValue, c.setCurrentValue(0.4), c.currentValue]; });
            T("pig damage", () => [pig.applyDamage(3), pig.getComponent("health").currentValue]);
            T("pig damage cause", () => [pig.applyDamage(1, { cause: "fire" }), pig.getComponent("health").currentValue]);
            T("pig nameTag", () => { pig.nameTag = "ぶた"; return pig.nameTag; });
            T("pig families", () => pig.getComponent("type_family")?.getTypeFamilies().sort());
            T("pig matches", () => [pig.matches({ type: "minecraft:pig" }), pig.matches({ families: ["pig"] }), pig.matches({ excludeTypes: ["pig"] })]);
            T("pig knockback", () => { pig.applyKnockback({ x: 1, z: 0 }, 0.3); return "ok"; });
            T("pig impulse", () => { pig.applyImpulse({ x: 0, y: 0.5, z: 0 }); return "ok"; });
            T("query pig", () => d.getEntities({ type: "minecraft:pig", location: at, maxDistance: 3 }).length);
            T("query families", () => d.getEntities({ families: ["pig"], location: at, maxDistance: 3 }).length);
            T("query closest", () => d.getEntities({ location: at, closest: 1 }).map((x) => x.typeId));
            T("query bad type", () => d.getEntities({ type: "minecraft:nope" }).length);
            T("players", () => [world.getPlayers().length, d.getPlayers({ name: p.name }).length, world.getAllPlayers().length]);
            T("getEntity", () => [world.getEntity(pig.id)?.typeId, String(world.getEntity("123456789"))]);
            T("pig remove", () => { pig.remove(); return pig.isValid; });
            T("pig after remove", () => pig.location);
            T("pig after remove tag", () => pig.hasTag("x"));
            T("pig after remove comp", () => pig.getComponent("health"));
            // ---- 独自モブのプロパティ・propertyOptions ----
            let m1, m2;
            T("propmob", () => { m1 = d.spawnEntity("t:propmob", at); m2 = d.spawnEntity("t:propmob", at); return [m1.getProperty("t:lv"), m1.getProperty("t:on"), m1.getProperty("t:kind"), m1.getProperty("t:f"), String(m1.getProperty("t:none"))]; });
            T("prop set", () => { m2.setProperty("t:lv", 7); m2.setProperty("t:on", true); m2.setProperty("t:kind", "c"); m2.setProperty("t:f", 0.25); return [m2.getProperty("t:lv"), m2.getProperty("t:on"), m2.getProperty("t:kind"), m2.getProperty("t:f")]; });
            T("prop set range", () => m2.setProperty("t:lv", 11));
            T("prop set type", () => m2.setProperty("t:lv", "x"));
            T("prop set enum bad", () => m2.setProperty("t:kind", "z"));
            T("prop set none", () => m2.setProperty("t:none", 1));
            T("prop set float int", () => { m2.setProperty("t:lv", 7.6); return m2.getProperty("t:lv"); });
            const Q = (po) => d.getEntities({ type: "t:propmob", propertyOptions: po }).map((x) => x.getProperty("t:lv")).sort();
            T("po has", () => Q([{ propertyId: "t:lv" }]));
            T("po eq 7", () => Q([{ propertyId: "t:lv", value: { equals: 7 } }]));
            T("po ne 7", () => Q([{ propertyId: "t:lv", value: { notEquals: 7 } }]));
            T("po gt 3", () => Q([{ propertyId: "t:lv", value: { greaterThan: 3 } }]));
            T("po ge 3", () => Q([{ propertyId: "t:lv", value: { greaterThanOrEquals: 3 } }]));
            T("po lt 7", () => Q([{ propertyId: "t:lv", value: { lessThan: 7 } }]));
            T("po le 7", () => Q([{ propertyId: "t:lv", value: { lessThanOrEquals: 7 } }]));
            T("po range 3-7", () => Q([{ propertyId: "t:lv", value: { lowerBound: 3, upperBound: 7 } }]));
            T("po range 4-7", () => Q([{ propertyId: "t:lv", value: { lowerBound: 4, upperBound: 7 } }]));
            T("po bool", () => Q([{ propertyId: "t:on", value: true }]));
            T("po enum", () => Q([{ propertyId: "t:kind", value: "c" }]));
            T("po enum eq", () => Q([{ propertyId: "t:kind", value: { equals: "a" } }]));
            T("po exclude", () => Q([{ propertyId: "t:lv", value: { equals: 7 }, exclude: true }]));
            T("po none", () => Q([{ propertyId: "t:none" }]));
            T("po none ex", () => Q([{ propertyId: "t:none", exclude: true }]));
            T("po float", () => Q([{ propertyId: "t:f", value: { lessThan: 0.3 } }]));
            T("po players", () => d.getPlayers({ propertyOptions: [{ propertyId: "t:lv" }] }).length);
            T("po matches", () => [m2.matches({ propertyOptions: [{ propertyId: "t:lv", value: { equals: 7 } }] }), m1.matches({ propertyOptions: [{ propertyId: "t:lv", value: { equals: 7 } }] })]);
            T("prop reset", () => { m2.resetProperty("t:lv"); return m2.getProperty("t:lv"); });
            m1.remove(); m2.remove();
            // ---- 落ちている物 ----
            T("spawnItem", () => { const s = d.spawnItem(new ItemStack("minecraft:apple", 3), at); const ic = s.getComponent("item"); const r = [s.typeId, ic?.itemStack?.typeId, ic?.itemStack?.amount]; s.remove(); return r; });
            // ---- ブロック・BlockFilter のタグ ----
            const b0 = add(base, 5, 0, 5);
            T("fill", () => { const r = d.fillBlocks(new BlockVolume(b0, add(b0, 2, 0, 0)), "minecraft:stone"); return r.getCapacity?.() ?? r; });
            T("set mix", () => { d.setBlockType(add(b0, 1, 0, 0), "minecraft:oak_planks"); d.setBlockType(add(b0, 2, 0, 0), "minecraft:dirt"); return [d.getBlock(b0).typeId, d.getBlock(add(b0, 1, 0, 0)).typeId, d.getBlock(add(b0, 2, 0, 0)).typeId]; });
            T("block tags", () => [d.getBlock(b0).getTags().sort(), d.getBlock(add(b0, 1, 0, 0)).getTags().sort(), d.getBlock(add(b0, 2, 0, 0)).getTags().sort()]);
            const V = new BlockVolume(b0, add(b0, 2, 0, 0));
            const L = (f) => [...d.getBlocks(V, f, true).getBlockLocationIterator()].map((l) => d.getBlock(l).typeId.replace("minecraft:", "")).sort();
            T("filter types", () => L({ includeTypes: ["minecraft:stone"] }));
            T("filter tag stone", () => L({ includeTags: ["stone"] }));
            T("filter tag wood", () => L({ includeTags: ["wood"] }));
            T("filter tag pick", () => L({ includeTags: ["minecraft:is_pickaxe_item_destructible"] }));
            T("filter tag shovel", () => L({ includeTags: ["minecraft:is_shovel_item_destructible"] }));
            T("filter ex tag", () => L({ excludeTags: ["stone"] }));
            T("filter tag + type", () => L({ includeTags: ["wood"], includeTypes: ["minecraft:dirt"] }));
            T("containsBlock tag", () => [d.containsBlock(V, { includeTags: ["wood"] }, true), d.containsBlock(V, { includeTags: ["nope"] }, true)]);
            T("fill replace tag", () => { const r = d.fillBlocks(V, "minecraft:glass", { blockFilter: { includeTags: ["wood"] } }); return [r.getCapacity?.(), d.getBlock(add(b0, 1, 0, 0)).typeId]; });
            // ---- スコア ----
            const sb = world.scoreboard;
            T("sb add", () => { const o = sb.addObjective("ep_o", "表示"); return [o.id, o.displayName]; });
            T("sb add dup", () => sb.addObjective("ep_o", "x"));
            T("sb set", () => { const o = sb.getObjective("ep_o"); o.setScore(p, 5); o.addScore(p, 2); return [o.getScore(p), o.hasParticipant(p), o.getParticipants().map((x) => [x.displayName, x.type])]; });
            T("sb fake", () => { const o = sb.getObjective("ep_o"); o.setScore("fake1", 9); return [o.getScore("fake1"), o.getScores().map((s) => [s.participant.displayName, s.score]).sort()]; });
            T("sb remove", () => { const o = sb.getObjective("ep_o"); return [o.removeParticipant("fake1"), o.removeParticipant("fake1"), sb.removeObjective("ep_o"), String(sb.getObjective("ep_o"))]; });
            T("sb score none", () => { const o = sb.addObjective("ep_o2"); const r = [String(o.getScore(p)), o.displayName]; sb.removeObjective(o); return r; });
            // ---- 世界 ----
            T("world dp", () => { world.setDynamicProperty("ep", 3); const r = [world.getDynamicProperty("ep"), world.getDynamicPropertyIds().includes("ep")]; world.setDynamicProperty("ep"); return r; });
            T("time", () => [typeof world.getTimeOfDay(), typeof world.getDay(), typeof world.getAbsoluteTime()]);
            T("dims", () => ["overworld", "nether", "the_end", "minecraft:overworld"].map((n) => world.getDimension(n).id));
            T("dim bad", () => world.getDimension("nope"));
            T("system", () => [typeof system.currentTick, typeof system.run(() => {}), system.clearRun(-5)]);
            log("DONE");
        }, 40);
    }, 100);
});
