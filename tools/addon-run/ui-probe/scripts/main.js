// BDS 1.26.66 で server-ui の新しい形（CustomForm・MessageBox・Observable*）と、時計・音の定義を撮る。出力は "UP " で始まる行。
import * as S from "@minecraft/server";
import * as UI from "@minecraft/server-ui";
const { world, system } = S;
const out = (...a) => console.warn("UP " + a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" "));
const err = (e) => (e && typeof e === "object" ? { name: e.name, message: e.message, keys: Object.keys(e), ...Object.fromEntries(["reason", "formId"].filter((k) => k in e).map((k) => [k, e[k]])), ctor: e.constructor?.name } : String(e));
const tryv = (label, f) => { try { const v = f(); out(label, "=", v === undefined ? "undefined" : v); return v; } catch (e) { out(label, "ERR", err(e)); } };
const protoNames = (C) => (C ? Object.getOwnPropertyNames(C.prototype).filter((k) => k !== "constructor").sort() : null);
system.beforeEvents.startup.subscribe((ev) => {
    out("startup.worldClockRegistry", typeof ev.worldClockRegistry, protoNames(S.WorldClockRegistry));
    tryv("registerClock", () => ev.worldClockRegistry?.registerClock("up:clock", { }));
    tryv("registerClock dup", () => ev.worldClockRegistry?.registerClock("up:clock"));
    tryv("registerClock bad", () => ev.worldClockRegistry?.registerClock("noNamespace"));
});
world.afterEvents.playerSpawn.subscribe(({ player: p, initialSpawn }) => {
    if (!initialSpawn) return;
    system.runTimeout(() => run(p), 40);
});
function run(p) {
    out("exports", Object.keys(UI).sort());
    for (const n of ["ObservableBoolean", "ObservableNumber", "ObservableString", "ObservableUIRawMessage", "CustomForm", "MessageBox"]) out("proto", n, protoNames(UI[n]), Object.getOwnPropertyNames(UI[n] ?? {}).sort());
    // Observable
    const ob = tryv("new ObservableNumber(3)", () => new UI.ObservableNumber(3));
    tryv("new ObservableNumber('x')", () => new UI.ObservableNumber("x"));
    tryv("new ObservableBoolean(1)", () => new UI.ObservableBoolean(1));
    tryv("new ObservableString(5)", () => new UI.ObservableString(5));
    tryv("new ObservableString('a',{clientWritable:true})", () => JSON.stringify(Object.keys(new UI.ObservableString("a", { clientWritable: true }))));
    tryv("new ObservableNumber()", () => new UI.ObservableNumber());
    tryv("ObservableUIRawMessage", () => new UI.ObservableUIRawMessage({ text: "x" }).getData());
    if (ob) {
        let calls = [];
        const f = (v) => calls.push(v);
        tryv("subscribe ret===f", () => ob.subscribe(f) === f);
        ob.setData(3); ob.setData(4); ob.setData(4);
        out("calls", calls);
        tryv("unsubscribe", () => ob.unsubscribe(f));
        tryv("unsubscribe again", () => ob.unsubscribe(f));
        tryv("setData('s')", () => ob.setData("s"));
        tryv("getData", () => ob.getData());
        tryv("JSON", () => JSON.stringify(ob));
    }
    tryv("ObservableString.getFilteredText", () => typeof new UI.ObservableString("hi").getFilteredText(p)?.then);
    new UI.ObservableString("hello").getFilteredText(p).then((r) => out("filtered", r), (e) => out("filtered ERR", err(e)));
    // CustomForm
    tryv("new CustomForm()", () => new UI.CustomForm());
    tryv("new CustomForm(p)", () => new UI.CustomForm(p));
    tryv("new CustomForm(p,5)", () => new UI.CustomForm(p, 5));
    const f = new UI.CustomForm(p, "t");
    tryv("CustomForm keys", () => Object.keys(f));
    tryv("close before show", () => f.close());
    tryv("isShowing0", () => f.isShowing());
    tryv("label chain", () => f.label("a") === f);
    tryv("slider num not observable", () => f.slider("s", 3, 0, 10));
    tryv("toggle plain bool", () => f.toggle("t", true));
    tryv("textField plain", () => f.textField("t", "x"));
    tryv("dropdown plain", () => f.dropdown("d", 0, [{ label: "a", value: 0 }]));
    tryv("image", () => f.image("textures/x", "pack") === f);
    tryv("multiButtonRow", () => f.multiButtonRow([{ label: "a", onClick() {} }, { label: "b", onClick() {} }]) === f);
    tryv("button no onClick", () => f.button("b"));
    let pr;
    tryv("show", () => { pr = f.show(); return typeof pr?.then; });
    pr?.then((r) => out("show1 resolved", r), (e) => out("show1 rejected", err(e)));
    tryv("isShowing1", () => f.isShowing());
    tryv("show again", () => { const q = f.show(); q.then((r) => out("show2 resolved", r), (e) => out("show2 rejected", err(e))); return "promise"; });
    tryv("label while showing", () => f.label("late"));
    system.runTimeout(() => {
        tryv("close", () => f.close());
        tryv("isShowing2", () => f.isShowing());
        tryv("close again", () => f.close());
        system.runTimeout(() => {
            tryv("isShowing3", () => f.isShowing());
            // 2 回目の show（閉じたあと）
            tryv("show after close", () => { f.show().then((r) => out("show3 resolved", r), (e) => out("show3 rejected", err(e))); return "ok"; });
            system.runTimeout(() => { tryv("close3", () => f.close()); runMb(p); }, 20);
        }, 10);
    }, 30);
}
function runMb(p) {
    tryv("new MessageBox(p)", () => new UI.MessageBox(p));
    tryv("new MessageBox(p,'t',{})", () => new UI.MessageBox(p, "t", {}));
    const m = new UI.MessageBox(p, "mt", { showHorizontalButtons: true });
    tryv("mb chain", () => m.body("b").button1("one", "tip").button2WithOptions("two", { tooltip: "x" }).button3WithOptions("three") === m);
    m.show().then((r) => out("mb resolved", r, Object.keys(r)), (e) => out("mb rejected", err(e)));
    system.runTimeout(() => { tryv("mb close", () => m.close()); system.runTimeout(() => runClock(p), 10); }, 20);
}
function runClock(p) {
    out("World proto has getClock", typeof world.getClock, "soundDefinitionRegistry", typeof world.soundDefinitionRegistry);
    for (const n of ["overworld", "minecraft:overworld", "up:clock", "nope:clock", "minecraft:day"]) {
        const c = tryv(`getClock(${n})`, () => world.getClock(n));
        if (c) {
            tryv(`  ${n}.name`, () => c.name);
            tryv(`  ${n}.time`, () => c.time);
            tryv(`  ${n}.isPaused`, () => c.isPaused);
            tryv(`  ${n}.timeMarkers`, () => c.timeMarkers.map((t) => ({ name: t.name, time: t.time, period: t.period })));
            tryv(`  ${n}.keys`, () => Object.keys(c));
        }
    }
    const reg = tryv("soundDefinitionRegistry", () => world.soundDefinitionRegistry);
    if (reg) {
        tryv("getDefinitions().length", () => reg.getDefinitions().length);
        tryv("getDefinitions()[0..3]", () => reg.getDefinitions().slice(0, 3).map((d) => ({ id: d.soundEventId, dur: d.durationInfo, music: d.musicInfo, tags: d.tags, keys: Object.keys(d) })));
        tryv("getDefinitions(random.click)", () => reg.getDefinitions({ soundEventIds: ["random.click"] }).map((d) => ({ id: d.soundEventId, dur: d.durationInfo, music: d.musicInfo, tags: d.tags })));
    }
    tryv("player.fogSettings", () => typeof p.fogSettings);
    tryv("player.persistentId", () => typeof p.persistentId);
    tryv("player.getPing", () => p.getPing());
    tryv("player.getSplitScreenSlot", () => p.getSplitScreenSlot());
    out("DONE");
}
