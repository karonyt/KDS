// BDS 1.26.66 の時計（world.getClock・WorldClockRegistry・時刻の印・時計のイベント）を撮る。出力は "CK " で始まる行。
import { world, system } from "@minecraft/server";
const out = (...a) => console.warn("CK " + a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" "));
const err = (e) => (e && typeof e === "object" ? { name: e.name, message: e.message, keys: Object.keys(e), reason: e.reason } : String(e));
const tryv = (label, f) => { try { const v = f(); out(label, "=", v === undefined ? "undefined" : v); return v; } catch (e) { out(label, "ERR", err(e)); } };
const tm = (c) => c.timeMarkers.map((t) => [t.name, t.time, t.period]);
system.beforeEvents.startup.subscribe((ev) => {
    const r = ev.worldClockRegistry;
    tryv("reg a", () => r.registerClock("ck:a", { timeMarkers: [{ name: "ck:m1", time: 100 }, { name: "ck:p", time: 50, period: 200 }] }));
    tryv("reg b", () => r.registerClock("ck:b"));
    tryv("reg mc marker", () => r.registerClock("ck:c", { timeMarkers: [{ name: "minecraft:x", time: 1 }] }));
    tryv("reg neg time", () => r.registerClock("ck:d", { timeMarkers: [{ name: "ck:n", time: -5 }] }));
    tryv("reg dup marker", () => r.registerClock("ck:e", { timeMarkers: [{ name: "ck:m", time: 1 }, { name: "ck:m", time: 2 }] }));
    tryv("reg minecraft ns", () => r.registerClock("minecraft:mine"));
    tryv("reg period<=time", () => r.registerClock("ck:f", { timeMarkers: [{ name: "ck:q", time: 300, period: 100 }] }));
    tryv("reg period 0", () => r.registerClock("ck:g", { timeMarkers: [{ name: "ck:z", time: 0, period: 0 }] }));
    system.run(() => tryv("reg after startup", () => r.registerClock("ck:late")));
});
world.afterEvents.worldClockOnTimeMarker.subscribe((e) => out("ev marker", e.clock.name, e.timeMarker.name, e.timeMarker.time, e.clock.time, system.currentTick), { clock: "ck:a" });
world.afterEvents.worldClockOnPaused.subscribe((e) => out("ev paused", e.clock.name, e.clock.time), { clock: "ck:a" });
world.afterEvents.worldClockOnResumed.subscribe((e) => out("ev resumed", e.clock.name, e.clock.time), { clock: "ck:a" });
world.afterEvents.worldClockOnTimeModified.subscribe((e) => out("ev modified", e.clock.name, e.clock.time, Object.keys(e)), { clock: "ck:a" });
world.beforeEvents.worldClockOnRestart.subscribe((e) => out("ev restart(before)", e.clock.name, e.clock.time, e.newTime, Object.keys(e)), { clock: "ck:a" });
world.afterEvents.worldClockOnTimeModified.subscribe((e) => out("ev modified ow", e.clock.name, e.clock.time), { clock: "minecraft:overworld" });
world.afterEvents.worldClockOnTimeMarker.subscribe((e) => out("ev marker ow", e.timeMarker.name, e.clock.time), { clock: "minecraft:overworld" });
world.afterEvents.worldLoad.subscribe(() => {
    const t0 = system.currentTick;
    out("load tick", t0, "abs", world.getAbsoluteTime(), "tod", world.getTimeOfDay(), "day", world.getDay());
    for (const n of ["minecraft:overworld", "minecraft:nether", "minecraft:the_end", "ck:a", "ck:b", "ck:c", "ck:d", "ck:e", "ck:f", "ck:g", "minecraft:mine", "ck:late"]) {
        const c = tryv("get " + n, () => world.getClock(n)?.name);
        if (c) tryv("  " + n, () => ({ t: world.getClock(n).time, p: world.getClock(n).isPaused, m: tm(world.getClock(n)) }));
    }
    const a = world.getClock("ck:a");
    tryv("a same obj", () => world.getClock("ck:a") === a);
    tryv("marker obj keys", () => [Object.keys(a.timeMarkers[0]), a.timeMarkers[0] === a.timeMarkers[0], typeof a.timeMarkers[0].period]);
    tryv("add ck:m2", () => a.addTimeMarker({ name: "ck:m2", time: 400 }));
    tryv("add dup", () => a.addTimeMarker({ name: "ck:m2", time: 10 }));
    tryv("add mc", () => a.addTimeMarker({ name: "minecraft:foo", time: 10 }));
    tryv("add noNs", () => a.addTimeMarker({ name: "plain", time: 10 }));
    tryv("add neg", () => a.addTimeMarker({ name: "ck:neg", time: -1 }));
    tryv("remove none", () => a.removeTimeMarker("ck:none"));
    const ow = world.getClock("minecraft:overworld");
    tryv("remove mc", () => ow.removeTimeMarker("minecraft:noon"));
    tryv("set none", () => a.set("ck:none"));
    tryv("set m1", () => { a.set("ck:m1"); return a.time; });
    tryv("time=10", () => { a.time = 10; return a.time; });
    tryv("time=-3", () => { a.time = -3; return a.time; });
    tryv("time=1.7", () => { a.time = 1.7; return a.time; });
    tryv("rewindTo m2 (before first)", () => { a.time = 10; a.rewindTo("ck:m2"); return a.time; });
    tryv("rewindTo m1 from 150", () => { a.time = 150; a.rewindTo("ck:m1"); return a.time; });
    tryv("rewindTo p from 470", () => { a.time = 470; a.rewindTo("ck:p"); return a.time; });
    tryv("skipTo p from 60", () => { a.time = 60; a.skipTo("ck:p"); return a.time; });
    tryv("skipTo m1 from 150", () => { a.time = 150; a.skipTo("ck:m1"); return a.time; });
    tryv("skipTo by obj", () => { a.time = 0; a.skipTo(a.timeMarkers.find((m) => m.name === "ck:m2")); return a.time; });
    tryv("remove m2", () => a.removeTimeMarker("ck:m2"));
    tryv("markers", () => tm(a));
    tryv("paused=true", () => { a.isPaused = true; return a.isPaused; });
    tryv("paused again", () => { a.isPaused = true; return a.isPaused; });
    system.runTimeout(() => {
        tryv("after 10 paused t", () => a.time);
        a.isPaused = false;
        a.time = 90;
        const t1 = system.currentTick;
        system.runTimeout(() => {
            tryv("after 20 t (from 90)", () => [a.time, system.currentTick - t1]);
            tryv("ow t/tod", () => [ow.time, world.getTimeOfDay(), world.getAbsoluteTime()]);
            tryv("ow time=5000", () => { ow.time = 5000; return [ow.time, world.getTimeOfDay(), world.getAbsoluteTime()]; });
            tryv("ow set noon", () => { ow.set("minecraft:noon"); return [ow.time, world.getTimeOfDay()]; });
            tryv("setTimeOfDay 7000 → ow", () => { world.setTimeOfDay(7000); return ow.time; });
            tryv("ow time=30000", () => { ow.time = 30000; return [ow.time, world.getTimeOfDay(), world.getAbsoluteTime()]; });
            tryv("ow paused", () => { ow.isPaused = true; return ow.isPaused; });
            system.runTimeout(() => { tryv("ow t after pause", () => ow.time); ow.isPaused = false;
                // 印の無い時計は時刻が延々と進むか（周期なし）
                const b = world.getClock("ck:b"); b.time = 2147483000; system.runTimeout(() => { tryv("b near max", () => b.time); out("DONE"); }, 20);
            }, 20);
        }, 20);
    }, 10);
});
