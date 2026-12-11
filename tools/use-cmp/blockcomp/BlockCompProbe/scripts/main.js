// 全ブロックの climbable・instrument_sound・map_color・vibration_properties・precipitation_interactions・movable を BDS と KDS で比べる（12/11）。
// 結果は「CPROBE <番号> <json の一部>」で分けて出す（最後に CPROBE end）
import { world, system, BlockTypes } from "@minecraft/server";
const tryv = (f) => { try { const v = f(); return v === undefined ? "undefined" : v; } catch (e) { return "ERR:" + (e?.message ?? String(e)).slice(0, 100); } };
let done = false;
const SKIP = [];
const START = "";
world.afterEvents.playerSpawn.subscribe((ev) => {
    if (done) return; done = true;
    const p = ev.player;
    system.runTimeout(() => {
        const dim = p.dimension;
        const pos = { x: Math.floor(p.location.x) + 4, y: Math.floor(p.location.y) + 20, z: Math.floor(p.location.z) + 4 };
        const R = {};
        const rgba = (c) => (c && typeof c === "object" ? [c.red, c.green, c.blue, c.alpha].map((n) => Math.round(n * 1000) / 1000) : c);
        const skip = new Set((world.getDynamicProperty("cskip") ?? "").split(",").concat(SKIP));
        const types = BlockTypes.getAll().map((t) => t.id).sort().filter((t) => !skip.has(t) && t > START);
        let k = 0;
        const step = () => {
            for (let j = 0; j < 10 && k < types.length; j++, k++) {
                const id = types[k];
                console.warn(`CPTRY ${id}`);
                const r = {};
                const ok = tryv(() => { dim.getBlock(pos).setType(id); return 1; });
                if (ok !== 1) { console.warn(`CPR ${id} ${JSON.stringify(["set", ok])}`); continue; }
                const b = dim.getBlock(pos);
                if (b.typeId !== id) { console.warn(`CPR ${id} ${JSON.stringify(["became", b.typeId])}`); continue; }
                r.c = tryv(() => { const c = b.getComponent("minecraft:climbable"); return c ? [c.canClimb, c.canHoldPositionWhileSneaking] : "none"; });
                r.i = tryv(() => { const c = b.getComponent("minecraft:instrument_sound"); return c ? [tryv(() => c.getInstrumentName(b.permutation)), tryv(() => c.getInstrumentName(0)), tryv(() => c.getInstrumentName("harp"))] : "none"; });
                r.m = tryv(() => { const c = b.getComponent("minecraft:map_color"); return c ? [rgba(c.color), rgba(c.tintedColor), c.tintMethod] : "none"; });
                r.v = tryv(() => { const c = b.getComponent("minecraft:vibration_properties"); return c ? [c.getCanDampenVibrations(), c.getCanOccludeVibrations()] : "none"; });
                r.p = tryv(() => { const c = b.getComponent("minecraft:precipitation_interactions"); return c ? [c.accumulatesSnow(), c.isSnowLoggable(), c.obstructsRain()] : "none"; });
                r.mv = tryv(() => { const c = b.getComponent("minecraft:movable"); return c ? [c.movementType, c.stickyType] : "none"; });
                r.all = tryv(() => b.getComponents().map((c) => c.typeId).sort().join(","));
                tryv(() => dim.getBlock(pos).setType("minecraft:air"));
                console.warn(`CPR ${id} ${JSON.stringify(r)}`);
            }
            if (k < types.length) system.runTimeout(step, 1);
            else console.warn("CPROBE end " + types.length);
        };
        step();
    }, 60);
});
