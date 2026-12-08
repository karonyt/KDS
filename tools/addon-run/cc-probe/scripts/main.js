// まだ BDS で撮っていない 17 個（CustomCommandOrigin・BlockVolume.from/to・CommandResult・Trigger・Spline・AimAssist の設定・エラーの reason）を BDS と karo で比べる（12/8）
import * as mc from "@minecraft/server";
const { world, system, BlockVolume, Trigger, LinearSpline, CatmullRomSpline, AimAssistCategorySettings, AimAssistPresetSettings, CustomCommandStatus, CommandPermissionLevel, CustomCommandParamType } = mc;
const log = (s) => console.warn("CC " + s);
const S = (v) => { try { return JSON.stringify(v); } catch (e) { return String(v); } };
const desc = (o) => { if (o === undefined || o === null) return String(o); const own = Object.getOwnPropertyNames(o); const p = Object.getPrototypeOf(o); const proto = p ? Object.getOwnPropertyNames(p).filter((k) => k !== "constructor") : []; return `ctor=${p?.constructor?.name} own=${S(own)} keys=${S(Object.keys(o))} proto=${S(proto)} json=${S(o)}`; };
const T = (name, f) => { try { log(`${name} -> ${S(f())}`); } catch (err) { log(`${name} -> ERR ${String(err?.name ?? "")}|${String(err).replace(/\n/g, " ").slice(0, 240)}|${desc(err)}|reason=${S(err?.reason)}`); } };
const originOf = (o) => ({ type: o.sourceType, ent: o.sourceEntity ? [o.sourceEntity.typeId, o.sourceEntity.nameTag || o.sourceEntity.name] : String(o.sourceEntity), init: o.initiator ? [o.initiator.typeId, o.initiator.name] : String(o.initiator), blk: o.sourceBlock ? [o.sourceBlock.typeId, o.sourceBlock.location] : String(o.sourceBlock), d: desc(o) });
system.beforeEvents.startup.subscribe((ev) => {
    const r = ev.customCommandRegistry;
    T("reg ok", () => r.registerCommand({ name: "ccp:hi", description: "probe", permissionLevel: CommandPermissionLevel.Any }, (o) => { log(`origin -> ${S(originOf(o))}`); return { status: CustomCommandStatus.Success, message: "ok" }; }));
    T("reg dup", () => r.registerCommand({ name: "ccp:hi", description: "probe", permissionLevel: CommandPermissionLevel.Any }, () => undefined));
    T("reg nons", () => r.registerCommand({ name: "hi2", description: "probe", permissionLevel: CommandPermissionLevel.Any }, () => undefined));
    T("reg mcns", () => r.registerCommand({ name: "minecraft:hi3", description: "probe", permissionLevel: CommandPermissionLevel.Any }, () => undefined));
    T("reg enum missing", () => r.registerCommand({ name: "ccp:e", description: "probe", permissionLevel: CommandPermissionLevel.Any, mandatoryParameters: [{ name: "ccp:nope", type: CustomCommandParamType.Enum }] }, () => undefined));
    T("enum nons", () => r.registerEnum("plain", ["a"]));
    T("comp nons", () => ev.blockComponentRegistry.registerCustomComponent("plain", {}));
    T("comp mcns", () => ev.blockComponentRegistry.registerCustomComponent("minecraft:x", {}));
    T("item nons", () => ev.itemComponentRegistry.registerCustomComponent("plain", {}));
});
T("bv early", () => new BlockVolume({ x: 1, y: 2, z: 3 }, { x: 4, y: 0, z: 6 }).from);
world.afterEvents.worldLoad.subscribe(() => {
T("bv", () => { const v = new BlockVolume({ x: 1, y: 2, z: 3 }, { x: 4, y: 0, z: 6 }); return [desc(v), v.from, v.to, v.getMin(), v.getCapacity()]; });
T("bv set", () => { const v = new BlockVolume({ x: 1, y: 2, z: 3 }, { x: 4, y: 0, z: 6 }); v.from = { x: 10.7, y: -1, z: 0 }; return [v.from, v.getMin(), v.getCapacity()]; });
T("trigger", () => { const t = new Trigger("ev:a"); const a = desc(t); t.eventName = "ev:b"; return [a, t.eventName]; });
T("trigger noarg", () => { const t = new Trigger(); return desc(t); });
T("linear", () => { const s = new LinearSpline(); const a = desc(s); s.controlPoints = [{ x: 1, y: 2, z: 3 }]; return [a, s.controlPoints]; });
T("catmull", () => { const s = new CatmullRomSpline(); return desc(s); });
T("aacat", () => { const c = new AimAssistCategorySettings("ccp:cat"); const a = desc(c); c.defaultBlockPriority = 7; return [a, c.defaultBlockPriority, c.defaultEntityPriority, c.identifier]; });
T("aapre", () => { const c = new AimAssistPresetSettings("ccp:pre"); return [desc(c), String(c.defaultItemSettings), String(c.handSettings), c.getExcludedBlockTargets(), c.getItemSettings()]; });
});
const tam = () => world.tickingAreaManager;
system.runTimeout(() => {
    const d = world.getDimension("overworld");
    T("cr say", () => desc(d.runCommand("say probe")));
    T("cr fail", () => desc(d.runCommand("kill @e[type=minecraft:nope_nothing]")));
    T("cr tag", () => d.runCommand("tag @e add none_ok").successCount);
    T("cr say n", () => d.runCommand("say probe").successCount);
    T("cr own", () => { const r = d.runCommand("say probe"); return [Object.getOwnPropertyDescriptor(Object.getPrototypeOf(r), "successCount") ? "proto-getter" : "?", typeof Object.getOwnPropertyDescriptor(Object.getPrototypeOf(r), "successCount")?.get]; });
    T("ta big", () => tam().createTickingArea("ccp:big", { dimension: d, from: { x: 0, y: 0, z: 0 }, to: { x: 16 * 300, y: 0, z: 0 } }));
    T("ta ok", () => { const p = tam().createTickingArea("ccp:a", { dimension: d, from: { x: 0, y: 0, z: 0 }, to: { x: 15, y: 0, z: 15 } }); p.then(() => log("ta ok resolved"), (e) => log("ta ok rejected " + String(e))); return String(p); });
    T("ta dup", () => { const p = tam().createTickingArea("ccp:a", { dimension: d, from: { x: 0, y: 0, z: 0 }, to: { x: 15, y: 0, z: 15 } }); p.then(() => log("ta dup resolved"), (e) => log(`ta dup rejected ${e?.name}|${String(e)}|reason=${S(e?.reason)}`)); return String(p); });
    T("ta rm unknown", () => tam().removeTickingArea("ccp:zz"));
    T("ta get unknown", () => String(tam().getTickingArea("ccp:zz")));
    T("ta cap", () => [tam().chunkCount, tam().maxChunkCount, tam().hasCapacity({ dimension: d, from: { x: 0, y: 0, z: 0 }, to: { x: 16 * 30, y: 0, z: 16 * 30 } })]);
    T("ta list", () => tam().getAllTickingAreas().map((a) => [a.identifier, a.chunkCount, a.boundingBox, a.isFullyLoaded, Object.keys(a)]));
    T("ta rm", () => tam().removeTickingArea("ccp:a"));
    T("cmd script", () => desc(d.runCommand("ccp:hi")));
}, 40);
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    const p = e.player;
    system.runTimeout(() => {
        T("cmd player", () => desc(p.runCommand("ccp:hi")));
        T("cmd exec", () => desc(world.getDimension("overworld").runCommand("execute as @a run ccp:hi")));
        T("cr tag p", () => world.getDimension("overworld").runCommand("tag @a add ccp_t").successCount);
        T("err proto", () => { try { world.tickingAreaManager.removeTickingArea("ccp:none"); } catch (e) { const d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), "reason"); return [typeof d?.get, d?.enumerable, Object.getPrototypeOf(Object.getPrototypeOf(e)) === Error.prototype, e instanceof mc.TickingAreaError]; } });
        T("origin proto", () => { const d = Object.getOwnPropertyDescriptor(mc.CustomCommandOrigin.prototype, "sourceEntity"); return [typeof d?.get, d?.enumerable]; });
        T("cmd pig", () => { const pig = p.dimension.spawnEntity("minecraft:pig", p.location); pig.nameTag = "pg"; return desc(pig.runCommand("ccp:hi")); });
        log("DONE");
    }, 60);
});
