// early execution（最上段・startup の中）で、どの関数・constructor が ReferenceError になるかを BDS と karo で比べる（12/8）
// 1 行 1 件: "EE <いつ> <名前> R"（early で断られた）。断られなかったものは数だけ出す
import * as mc from "@minecraft/server";
import * as ui from "@minecraft/server-ui";
const log = (s) => console.warn("EE " + s);
const isEarly = (e) => e instanceof ReferenceError && /early execution/.test(String(e?.message));
function sweep(when) {
    const hit = [], other = [];
    const tryIt = (name, f) => { try { f(); other.push(name); } catch (e) { if (isEarly(e)) hit.push(`${name}|${String(e.message)}`); else other.push(name); } };
    for (const [modName, mod] of [["server", mc], ["ui", ui]]) {
        for (const [n, C] of Object.entries(mod)) {
            if (typeof C !== "function" || !C.prototype) continue;
            tryIt(`${modName}:new ${n}`, () => new C());
        }
    }
    const objs = [["world", mc.world], ["system", mc.system], ["world.scoreboard", null], ["world.gameRules", null], ["uiManager", ui.uiManager]];
    for (const [on, o0] of objs) {
        let o = o0;
        if (!o) { try { o = on.split(".").slice(1).reduce((a, k) => a[k], mc.world); } catch (e) { if (isEarly(e)) hit.push(`${on}|${e.message}`); continue; } }
        if (!o) continue;
        for (let p = Object.getPrototypeOf(o); p && p !== Object.prototype; p = Object.getPrototypeOf(p)) {
            for (const k of Object.getOwnPropertyNames(p)) {
                if (k === "constructor") continue;
                const d = Object.getOwnPropertyDescriptor(p, k);
                if (d.get) tryIt(`${on}.${k}`, () => o[k]);
                else if (typeof d.value === "function") tryIt(`${on}.${k}()`, () => o[k]());
            }
        }
    }
    // 出来事の箱
    for (const s of ["afterEvents", "beforeEvents"]) for (const [on, o] of [["world", mc.world], ["system", mc.system]]) {
        let box; try { box = o[s]; } catch { continue; }
        for (const k of Object.getOwnPropertyNames(Object.getPrototypeOf(box))) { if (k === "constructor") continue; tryIt(`${on}.${s}.${k}.subscribe`, () => box[k].subscribe(() => {})); }
    }
    for (const h of hit.sort()) log(`${when} ${h}`);
    log(`${when} count early=${hit.length} other=${other.length}`);
}
sweep("top");
mc.system.beforeEvents.startup.subscribe(() => sweep("startup"));
mc.world.afterEvents.worldLoad.subscribe(() => { log("worldLoad"); });
mc.system.run(() => log("first run"));
