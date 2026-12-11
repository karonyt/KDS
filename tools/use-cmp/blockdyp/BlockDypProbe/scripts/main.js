// ブロックの minecraft:dynamic_properties を BDS と KDS で比べる（12/11）。プレイヤーが入ったら足元の近くで試し、結果を「BPROBE <json>」で出す
import { world, system } from "@minecraft/server";
const tryv = (f) => { try { const v = f(); return v === undefined ? "undefined" : v; } catch (e) { return "ERR:" + (e?.message ?? String(e)).slice(0, 120); } };
let done = false;
world.afterEvents.playerSpawn.subscribe((ev) => {
    if (done) return; done = true;
    const p = ev.player;
    system.runTimeout(() => {
        const R = {};
        const dim = p.dimension;
        const base = { x: Math.floor(p.location.x) + 3, y: Math.floor(p.location.y), z: Math.floor(p.location.z) + 3 };
        const at = (i) => dim.getBlock({ x: base.x + i, y: base.y, z: base.z });
        const types = ["minecraft:stone", "minecraft:chest", "mc:gift_box_large_block", "mc:placed_sw_icecream_salt", "mc:industrial_forge"];
        R.has = {};
        types.forEach((t, i) => { const b = at(i); R.has[t] = tryv(() => { b.setType(t); return [b.typeId, b.hasComponent("minecraft:dynamic_properties"), typeof b.getComponent("minecraft:dynamic_properties"), b.hasComponent("dynamic_properties")]; }); });
        const b = at(2);
        const dp = () => b.getComponent("minecraft:dynamic_properties");
        R.empty = tryv(() => [dp().get("a"), dp().totalByteCount()]);
        R.types = tryv(() => {
            const o = [];
            const step = (f) => { try { f(); } catch (e) { o.push("ERR:" + e.message.slice(0, 60)); } };
            dp().set("s", "hello"); o.push(dp().get("s"), dp().totalByteCount());
            dp().set("n", 1.5); o.push(dp().get("n"), dp().totalByteCount());
            dp().set("i", 7); o.push(dp().get("i"), dp().totalByteCount());
            dp().set("b", true); o.push(dp().get("b"), dp().totalByteCount());
            dp().set("v", { x: 1, y: 2.5, z: -3 }); o.push(dp().get("v"), dp().totalByteCount());
            step(() => dp().set("s", undefined)); o.push(dp().get("s"), dp().totalByteCount());
            step(() => dp().set("s")); o.push(dp().get("s"), dp().totalByteCount());
            return o;
        });
        R.badKey = tryv(() => { dp().set("", 1); return dp().get(""); });
        R.badVal = tryv(() => { dp().set("o", { a: 1 }); return dp().get("o"); });
        R.arr = tryv(() => { dp().set("o", [1]); return dp().get("o"); });
        R.nul = tryv(() => { dp().set("o", null); return dp().get("o"); });
        R.big = {};
        for (const n of [400, 900, 990, 1000, 1010, 1024, 1100, 3000, 33000]) R.big[n] = tryv(() => { const k = "big"; dp().set(k, "x".repeat(n)); const r = [typeof dp().get(k), dp().totalByteCount()]; dp().set(k, undefined); return r; });
        R.bigKey = tryv(() => { const k = "k".repeat(300); dp().set(k, 1); const r = dp().get(k); dp().set(k, undefined); return r; });
        R.many = tryv(() => { let i = 0; try { for (; i < 400; i++) dp().set("m" + i, i); } catch (e) { return ["stop", i, e.message.slice(0, 100), dp().totalByteCount()]; } return ["all", i, dp().totalByteCount()]; });
        for (let i = 0; i < 400; i++) tryv(() => dp().set("m" + i, undefined));
        R.afterMany = tryv(() => dp().totalByteCount());
        // 置き直し
        R.sameType = tryv(() => { dp().set("keep", "x"); b.setType("mc:gift_box_large_block"); return dp().get("keep"); });
        R.otherBack = tryv(() => { dp().set("keep", "x"); b.setType("minecraft:stone"); b.setType("mc:gift_box_large_block"); return dp().get("keep"); });
        R.perm = tryv(() => { dp().set("keep", "y"); b.setPermutation(b.permutation); return dp().get("keep"); });
        R.cmdSet = tryv(() => { dp().set("keep", "z"); dim.runCommand(`setblock ${b.x} ${b.y} ${b.z} mc:gift_box_large_block`); return dp().get("keep"); });
        R.cmdReplace = tryv(() => { dp().set("keep", "w"); dim.runCommand(`setblock ${b.x} ${b.y} ${b.z} mc:gift_box_large_block replace`); return dp().get("keep"); });
        R.otherType = tryv(() => { const c = at(3); c.getComponent("minecraft:dynamic_properties").set("q", 1); return [at(2).getComponent("minecraft:dynamic_properties").get("q"), c.getComponent("minecraft:dynamic_properties").get("q")]; });
        R.stale = tryv(() => { const c = dp(); b.setType("minecraft:stone"); return [tryv(() => c.get("keep")), tryv(() => c.isValid), tryv(() => c.typeId)]; });
        R.comps = tryv(() => { b.setType("mc:gift_box_large_block"); return b.getComponents?.().map((c) => c.typeId).sort(); });
        R.inv = tryv(() => { b.setType("mc:gift_box_large_block"); const c = b.getComponent("minecraft:inventory"); return [typeof c, c?.container?.size, tryv(() => c.container.containerType)]; });
        R.invForge = tryv(() => { const c = at(4).getComponent("inventory"); return [at(4).typeId, typeof c, c?.container?.size]; });
        R.mapColor = tryv(() => { const c = b.getComponent("minecraft:map_color"); return [c?.color, c?.tintMethod]; });
        R.climb = tryv(() => { const c = b.getComponent("minecraft:climbable"); return c ? [c.canClimb, c.canHoldPositionWhileSneaking] : "none"; });
        R.instr = tryv(() => { const c = b.getComponent("minecraft:instrument_sound"); return c ? tryv(() => c.getInstrumentName()) : "none"; });
        R.vib = tryv(() => { const c = b.getComponent("minecraft:vibration_properties"); return c ? [tryv(() => c.getCanDampenVibrations()), tryv(() => c.getCanOccludeVibrations())] : "none"; });
        R.stoneComps = tryv(() => at(0).getComponents().map((c) => c.typeId).sort());
        R.chestComps = tryv(() => at(1).getComponents().map((c) => c.typeId).sort());
        R.json = tryv(() => { dp().set("j", JSON.stringify({ a: "日本語", b: [1, 2] })); return [dp().get("j"), dp().totalByteCount()]; });
        R.forge = R.has["mc:industrial_forge"];
        // 大きさの数え方: まっさらなブロックに 1 つだけ置いて数える
        const fresh = () => { b.setType("minecraft:stone"); b.setType("mc:gift_box_large_block"); return dp(); };
        R.size = {};
        const one = (name, k, v) => { R.size[name] = tryv(() => { const d = fresh(); d.set(k, v); return d.totalByteCount(); }); };
        one("n_a", "a", 1); one("n_ab", "ab", 1); one("n_abc", "abc", 1); one("n_k10", "k".repeat(10), 1); one("n_big", "a", 123456789.25);
        one("s_empty", "a", ""); one("s_x", "a", "x"); one("s_xx", "a", "xx"); one("s_x10", "a", "x".repeat(10)); one("s_ja", "a", "日"); one("s_ja3", "a", "日本語");
        one("b_t", "a", true); one("b_f", "a", false); one("v", "a", { x: 1, y: 2, z: 3 }); one("k_ja", "日本", 1);
        R.size.two = tryv(() => { const d = fresh(); d.set("a", 1); d.set("b", 1); return d.totalByteCount(); });
        R.size.three = tryv(() => { const d = fresh(); d.set("a", 1); d.set("b", 1); d.set("c", 1); return d.totalByteCount(); });
        R.size.overwrite = tryv(() => { const d = fresh(); d.set("a", "xxxxxxxxxx"); d.set("a", "x"); return d.totalByteCount(); });
        // 1 つの文字の上限
        R.maxStr = tryv(() => { const d = fresh(); let lo = 0, hi = 2000; while (lo < hi) { const m = (lo + hi + 1) >> 1; let ok = true; try { d.set("a", "x".repeat(m)); } catch { ok = false; } if (ok) lo = m; else hi = m - 1; } d.set("a", "x".repeat(lo)); return [lo, d.totalByteCount()]; });
        R.overLimitKeeps = tryv(() => { const d = fresh(); d.set("a", "old"); try { d.set("a", "x".repeat(5000)); } catch { } return d.get("a"); });
        R.removeMissing = tryv(() => { const d = fresh(); d.set("zz", undefined); return "ok"; });
        R.nullExisting = tryv(() => { const d = fresh(); d.set("a", 1); d.set("a", null); return d.get("a"); });
        R.intType = tryv(() => { const d = fresh(); d.set("a", 7); const v = d.get("a"); return [v, Number.isInteger(v)]; });
        R.nan = tryv(() => { const d = fresh(); d.set("a", NaN); return d.get("a"); });
        R.inf = tryv(() => { const d = fresh(); d.set("a", Infinity); return d.get("a"); });
        R.vecExtra = tryv(() => { const d = fresh(); d.set("a", { x: 1, y: 2, z: 3, w: 4 }); return d.get("a"); });
        R.vecMissing = tryv(() => { const d = fresh(); d.set("a", { x: 1, y: 2 }); return d.get("a"); });
        R.numKey = tryv(() => { const d = fresh(); d.set(5, 1); return d.get("5"); });
        console.warn("BPROBE " + JSON.stringify(R));
        // 残す（入り直しで読む）
        tryv(() => { dp().set("persist", "p1"); dp().set("pv", { x: 1, y: 2, z: 3 }); });
        world.setDynamicProperty("bprobe_at", JSON.stringify([b.x, b.y, b.z]));
    }, 40);
});
// 2 回めの入場で残っているか
world.afterEvents.playerSpawn.subscribe((ev) => {
    const at = world.getDynamicProperty("bprobe_at");
    if (typeof at !== "string" || ev.initialSpawn === false) return;
    system.runTimeout(() => {
        const [x, y, z] = JSON.parse(at);
        const b = ev.player.dimension.getBlock({ x, y, z });
        console.warn("BPROBE2 " + JSON.stringify(tryv(() => [b.typeId, b.getComponent("minecraft:dynamic_properties")?.get("persist"), b.getComponent("minecraft:dynamic_properties")?.get("pv")])));
    }, 40);
});
