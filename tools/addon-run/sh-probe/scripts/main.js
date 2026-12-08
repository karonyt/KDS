// BDS 1.26.66 の PrimitiveShape の見せる相手（defaultVisibleToAll・hiddenFrom・visibleTo）・lineGapHeight・getShapes と LootItem.conditions を撮る。出力は "SH "。
import { world, system } from "@minecraft/server";
const out = (...a) => console.warn("SH " + a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" "));
const err = (e) => (e && typeof e === "object" ? { name: e.name, message: e.message } : String(e));
const tryv = (label, f) => { try { const v = f(); out(label, "=", v === undefined ? "undefined" : v); return v; } catch (e) { out(label, "ERR", err(e)); } };
world.afterEvents.playerSpawn.subscribe(({ player: p, initialSpawn }) => { if (initialSpawn) system.runTimeout(() => run(p), 40); });
function run(p) {
    const { TextPrimitive } = globalThis.__sh ?? {};
    import("@minecraft/server").then((S) => {
        const m = world.primitiveShapesManager;
        const t = new S.TextPrimitive({ x: 0, y: 0, z: 0 }, "hi");
        tryv("defaults", () => ({ dva: t.defaultVisibleToAll, hidden: t.hiddenFrom, vis: t.visibleTo, lg: t.lineGapHeight, keys: Object.keys(t) }));
        tryv("getShapes0", () => m.getShapes().length);
        m.addText(t);
        tryv("getShapes1", () => [m.getShapes().length, m.getShapes()[0] === t, m.getShapes()[0]?.constructor?.name]);
        tryv("hiddenFrom=[p]", () => { t.hiddenFrom = [p]; return [t.hiddenFrom.map((x) => x.name), t.visibleTo.length, t.defaultVisibleToAll]; });
        tryv("visibleTo=[p]", () => { t.visibleTo = [p]; return [t.hiddenFrom.map((x) => x.name), t.visibleTo.map((x) => x.name), t.defaultVisibleToAll]; });
        tryv("dva=false", () => { t.defaultVisibleToAll = false; return [t.hiddenFrom.length, t.visibleTo.length, t.defaultVisibleToAll]; });
        tryv("visibleTo=[]", () => { t.visibleTo = []; return [t.hiddenFrom.length, t.visibleTo.length, t.defaultVisibleToAll]; });
        tryv("dva=true", () => { t.defaultVisibleToAll = true; return [t.hiddenFrom.length, t.visibleTo.length, t.defaultVisibleToAll]; });
        tryv("lineGap=2.5", () => { t.lineGapHeight = 2.5; return t.lineGapHeight; });
        tryv("lineGap=-1", () => { t.lineGapHeight = -1; return t.lineGapHeight; });
        tryv("lineGap=1000", () => { t.lineGapHeight = 1000; return t.lineGapHeight; });
        t.remove();
        tryv("getShapes after remove", () => m.getShapes().length);
        const lt = world.getLootTableManager?.();
        tryv("loot", () => {
            const tbl = lt.getLootTable("entities/zombie");
            const e = tbl.pools[0].entries[0];
            return [e.constructor.name, Object.keys(e), e.conditions?.map((c) => [c.constructor.name, Object.keys(c)]), e.functions?.map((f) => f.constructor.name)];
        });
        tryv("loot cond2", () => {
            const tbl = lt.getLootTable("entities/zombie");
            return tbl.pools.flatMap((pl) => pl.entries.map((e) => [e.name?.id, (e.conditions ?? []).length, (e.functions ?? []).length, (pl.conditions ?? []).map((c) => c.constructor.name)]));
        });
        out("DONE");
    });
}
