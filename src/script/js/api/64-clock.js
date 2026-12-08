// ScriptAPI の JS 側の一部（64-clock.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 時計（@minecraft/server 2.11.0: world.getClock・WorldClock・TimeMarker・StartupEvent.worldClockRegistry・時計の出来事 5 つ）と
// world.soundDefinitionRegistry。BDS 1.26.66 で clock-probe・ui-probe を流して撮った（/srv/bulk/work/sapi2-clock-bds.txt・sapi2-ui-bds.txt）。
// - 時計は minecraft:overworld（世界の時刻そのもの。time = 通しの時刻、印は 6 つで周期 24000）と、startup で登録した独自の時計だけ。
//   nether・the_end の時計は無い（WorldClockNotFoundError）
// - 独自の時計は世界が始まったとき 0 で、1 tick に 1 進む（印が無ければ巻き戻らない）。印は時刻の順。
//   karo は独自の時計の時刻を保存しない（推測: BDS は世界に保存する。撮っていない）
// - 出来事は tick の終わりにまとめて出す: 時刻を変えた（代入・set・skipTo・rewindTo のたび）→ 止めた・動かした → 印に来た、の順。
//   印の出来事は、set などで印にちょうど来たときと、進んで印を過ぎたとき（そのときの時刻は印の 1 つ先）
// - worldClockOnRestart（before）は BDS でも出なかった（いつ出るか撮れていない）ので出さない
    const ClockErr = {};
    for (const n of ["WorldClockAddTimeMarkerError", "WorldClockInvalidRegistryError", "WorldClockInvalidTimeMarkerError", "WorldClockNotFoundError", "WorldClockRegistrationError",
        "WorldClockReloadNewWorldClockError", "WorldClockReloadTimeMarkerError", "WorldClockRemoveMinecraftTimeMarkerError", "WorldClockRewindError", "WorldClockTimeMarkerNotFoundError"]) ClockErr[n] = karoErrClass(n);
    // BDS の EngineError（@minecraft/common。Object.keys が ["name","message"]）
    let EngineErrC;
    const engineErr = () => new (EngineErrC ??= EXPORT[S]?.EngineError ?? karoErrClass("EngineError"))("An internal engine error occurred.");
    const OW = "minecraft:overworld";
    const OW_MARKS = [["minecraft:sunrise", 23000], ["minecraft:night", 13000], ["minecraft:noon", 6000], ["minecraft:midnight", 18000], ["minecraft:day", 1000], ["minecraft:sunset", 12000]].map(([name, time]) => ({ name, time, period: 24000 }));
    const clocks = new Map(); // 名前 → { name, t, paused, marks: [{name,time,period}], obj }
    clocks.set(OW, { name: OW, ow: true, marks: OW_MARKS.slice(), obj: null });
    let clockRegOpen = false;
    // 名前は「名前空間:名前」で、minecraft: ではないもの
    const okName = (n) => typeof n === "string" && /^[^:\s]+:[^:\s]+$/.test(n) && !n.startsWith("minecraft:");
    const checkMarks = (list) => {
        const seen = new Set();
        for (const m of list ?? []) {
            if (!okName(m?.name)) return "Time marker has invalid or missing name.";
            if (seen.has(m.name)) return "Time marker name already exists.";
            if (m.time < 0) return null; // BDS は EngineError
            if (m.period !== undefined && !(m.period > m.time)) return "Time marker period must be greater than its time.";
            seen.add(m.name);
        }
        return "";
    };
    const sortMarks = (c) => c.marks.sort((a, b) => a.time - b.time);
    class WorldClockRegistry {
        registerClock(name, o) {
            if (!clockRegOpen) throw new ClockErr.WorldClockInvalidRegistryError(`Cannot register world clock '${name}' outside of StartupEvent.`);
            const pre = `Failed to register world clock '${name}'.`;
            if (!okName(name)) throw new ClockErr.WorldClockRegistrationError(`${pre} World clock has invalid or missing name.`);
            if (clocks.has(name)) throw new ClockErr.WorldClockRegistrationError(`${pre} World clock name already exists.`);
            const bad = checkMarks(o?.timeMarkers);
            if (bad === null) throw engineErr();
            if (bad) throw new ClockErr.WorldClockRegistrationError(`${pre} ${bad}`);
            const c = { name, t: 0, paused: false, marks: (o?.timeMarkers ?? []).map((m) => ({ name: m.name, time: Math.floor(m.time), period: m.period === undefined ? undefined : Math.floor(m.period) })), obj: null };
            sortMarks(c);
            clocks.set(name, c);
        }
    }
    // 印は読むたびに新しい物（BDS も === にならない）。消したあとで読むと WorldClockInvalidTimeMarkerError
    const MARK = new WeakMap();
    class TimeMarker {
        constructor() { throw new TypeError("No constructor for native class 'TimeMarker'."); }
    }
    const markObj = (c, m) => {
        const o = Object.create(TimeMarker.prototype);
        Object.defineProperty(o, "name", { value: m.name, enumerable: true });
        MARK.set(o, { c, m });
        return o;
    };
    const markGet = (k) => function () {
        const r = MARK.get(this);
        if (!r || !r.c.marks.includes(r.m)) throw new ClockErr.WorldClockInvalidTimeMarkerError(`Failed to get property '${k}' due to the TimeMarker being invalid (has the TimeMarker been removed?).`);
        return r.m[k];
    };
    Object.defineProperty(TimeMarker.prototype, "time", { get: markGet("time"), enumerable: true, configurable: true });
    Object.defineProperty(TimeMarker.prototype, "period", { get: markGet("period"), enumerable: true, configurable: true });

    const owGet = () => N.time();
    const owSet = (t) => N.cmd("", 0, `time set ${t}`);
    const owPaused = () => { try { return world.gameRules?.doDayLightCycle === false; } catch { return false; } };
    const timeOf = (c) => (c.ow ? owGet() : c.t);
    // 起きたこと（tick の終わりに出す）
    const evMod = [], evPause = [], evMark = [];
    const putTime = (c, t) => {
        if (c.ow) { owSet(t); c.last = t; } else c.t = t;
        evMod.push(c);
        // ちょうど印に来たら印の出来事（その時刻から進むときは、もう出さない。BDS: 30000 にして止め、動かしても正午は 1 回）
        for (const m of c.marks) if (onMark(m, t)) evMark.push([c, m]);
        c.markAt = t;
    };
    // world.setTimeOfDay・setAbsoluteTime も世界の時計を変えた（BDS は 1 回ごとに出す）
    for (const k of ["setTimeOfDay", "setAbsoluteTime"]) {
        const f0 = World.prototype[k];
        if (typeof f0 !== "function") continue;
        Object.defineProperty(World.prototype, k, {
            value(...a) {
                const r = f0.apply(this, a);
                const c = clocks.get(OW), t = owGet();
                c.last = t;
                evMod.push(c);
                for (const m of c.marks) if (onMark(m, t)) evMark.push([c, m]);
                c.markAt = t;
                return r;
            },
            writable: true, configurable: true,
        });
    }
    const onMark = (m, t) => (m.period ? t >= m.time && (t - m.time) % m.period === 0 : t === m.time);
    const findMark = (c, m) => {
        const n = typeof m === "string" ? m : MARK.get(m)?.m?.name ?? m?.name;
        const r = c.marks.find((x) => x.name === n);
        if (!r) throw new ClockErr.WorldClockTimeMarkerNotFoundError(`Failed to find time marker '${n}' in world clock '${c.name}'.`);
        return r;
    };
    class WorldClock {
        constructor() { throw new TypeError("No constructor for native class 'WorldClock'."); }
        get time() { return timeOf(CL.get(this)); }
        set time(v) {
            const c = CL.get(this);
            if (!(v >= 0 && v <= 2147483647)) throw ierr("PropertyOutOfBoundsError", `Unsupported or out of bounds value set on Property: time, Value: ${v}, Property bounds: [0, 2147483647]`);
            putTime(c, Math.floor(v));
        }
        get isPaused() { const c = CL.get(this); return c.ow ? owPaused() : c.paused; }
        set isPaused(v) {
            const c = CL.get(this);
            v = !!v;
            if (this.isPaused === v) return;
            // gameRules を通す（読みの控えを消すため。N.cmd を直に呼ぶと同じ tick の isPaused が古いまま）
            if (c.ow) world.gameRules.doDayLightCycle = !v;
            else c.paused = v;
            evPause.push([c, v]);
        }
        get timeMarkers() { const c = CL.get(this); return c.marks.map((m) => markObj(c, m)); }
        addTimeMarker(o) {
            const c = CL.get(this);
            const pre = `Failed to add time marker '${o?.name}' on world clock '${c.name}'`;
            const bad = checkMarks([...c.marks.filter((m) => !m.name.startsWith("minecraft:")), o]);
            if (bad === null) throw engineErr();
            if (bad) throw new ClockErr.WorldClockAddTimeMarkerError(`${pre} ${bad}`);
            c.marks.push({ name: o.name, time: Math.floor(o.time), period: o.period === undefined ? undefined : Math.floor(o.period) });
            sortMarks(c);
        }
        removeTimeMarker(m) {
            const c = CL.get(this);
            const r = findMark(c, m);
            if (r.name.startsWith("minecraft:")) throw new ClockErr.WorldClockRemoveMinecraftTimeMarkerError(`Failed to remove time marker '${r.name}' from world clock '${c.name}'. A time marker with the 'minecraft' namespace cannot be removed.`);
            c.marks.splice(c.marks.indexOf(r), 1);
        }
        set(m) { const c = CL.get(this); putTime(c, findMark(c, m).time); }
        // 前に来たその印（今の時刻以下でいちばん近い）。最初の時刻より前なら WorldClockRewindError
        rewindTo(m) {
            const c = CL.get(this), r = findMark(c, m), t = timeOf(c);
            if (t < r.time) throw new ClockErr.WorldClockRewindError(`Failed to rewind world clock '${c.name}'. Current time is behind time marker '${r.name}'`);
            putTime(c, r.period ? r.time + Math.floor((t - r.time) / r.period) * r.period : r.time);
        }
        // 次に来るその印（今の時刻より後）。周期の無い印を過ぎていれば最初の時刻へ
        skipTo(m) {
            const c = CL.get(this), r = findMark(c, m), t = timeOf(c);
            if (t < r.time) return putTime(c, r.time);
            putTime(c, r.period ? r.time + (Math.floor((t - r.time) / r.period) + 1) * r.period : r.time);
        }
    }
    const CL = new WeakMap();
    const clockObj = (c) => {
        if (!c.obj) {
            c.obj = Object.create(WorldClock.prototype);
            Object.defineProperty(c.obj, "name", { value: c.name, enumerable: true });
            CL.set(c.obj, c);
        }
        return c.obj;
    };
    Object.defineProperty(World.prototype, "getClock", {
        value(name) {
            const c = clocks.get(name);
            if (!c) throw new ClockErr.WorldClockNotFoundError(`Failed to find world clock '${name}'.`);
            return clockObj(c);
        },
        writable: true, configurable: true,
    });
    // 音の定義（BDS 1.26.66 はバニラの世界で、どの絞り方でも空の配列を返した）
    class SoundDefinitionRegistry {
        constructor() { throw new TypeError("No constructor for native class 'SoundDefinitionRegistry'."); }
        getDefinitions(filter) { return []; }
    }
    const soundReg = Object.create(SoundDefinitionRegistry.prototype);
    Object.defineProperty(World.prototype, "soundDefinitionRegistry", { get() { return soundReg; }, enumerable: true, configurable: true });

    // startup の出来事に worldClockRegistry を足し、その間だけ登録を受け付ける
    {
        const st = system._before.startup, f0 = st._fire;
        const reg = Object.create(WorldClockRegistry.prototype);
        st._fire = function (ev, f) { ev.worldClockRegistry = reg; clockRegOpen = true; try { return f0.call(this, ev, f); } finally { clockRegOpen = false; } };
    }
    // 毎 tick: 独自の時計を進め、印を過ぎたら出来事。世界の時刻は前の tick と比べて、飛んだら「変えた」
    const filt = (c, m) => (o) => !o?.clock || (o.clock === c.name && (!m || !o.timeMarker || o.timeMarker === m.name));
    // 出来事の中身は BDS と同じく自分の欄に見えない（Object.keys が []）
    const evObj = (o) => { const e = {}; for (const k in o) Object.defineProperty(e, k, { value: o[k], configurable: true }); return e; };
    // 時刻を変えた・止めた/動かした（スクリプトが変えたもの）は時計を進める前に出す（BDS: time=90 の直後の出来事の time は 90）
    const clockFireSet = () => {
        const A = world._after;
        for (const c of evMod.splice(0)) A.worldClockOnTimeModified._fire(evObj({ clock: clockObj(c) }), filt(c));
        for (const [c, v] of evPause.splice(0)) (v ? A.worldClockOnPaused : A.worldClockOnResumed)._fire(evObj({ clock: clockObj(c) }), filt(c));
    };
    const clockFire = () => {
        clockFireSet();
        const A = world._after;
        for (const [c, m] of evMark.splice(0)) A.worldClockOnTimeMarker._fire(evObj({ clock: clockObj(c), timeMarker: markObj(c, m) }), filt(c, m));
    };
    // 99-hooks.js が __karo_tick を作るので、差し込みは 99-clock-tick.js（99-hooks の後）から呼ぶ。
    // 前はここで __karo_tick を包んでいて、99-hooks が上書きして時計が進まなかった（12/9）
    const clockTick = () => {
        if (evMod.length || evPause.length) clockFireSet();
        {
            for (const c of clocks.values()) {
                if (c.ow) {
                    const t = owGet();
                    if (c.last !== undefined && t !== c.last) {
                        // 少し進んだだけなら自然に進んだ（karo の世界の時刻は script の tick と 1 対 1 でないことがある）。過ぎた印を出す
                        if (t > c.last && t - c.last <= 40) {
                            for (let u = c.last; u < t; u++) if (u !== c.markAt) for (const m of c.marks) if (onMark(m, u)) evMark.push([c, m]);
                        } else {
                            // コマンド（/time set）などで飛んだ
                            evMod.push(c);
                            for (const m of c.marks) if (onMark(m, t)) evMark.push([c, m]);
                            c.markAt = t;
                        }
                    }
                    c.last = t;
                } else if (!c.paused) {
                    const t0 = c.t;
                    c.t = Math.min(2147483647, c.t + 1);
                    if (t0 !== c.markAt) for (const m of c.marks) if (onMark(m, t0)) evMark.push([c, m]);
                }
            }
            if (evMod.length || evPause.length || evMark.length) clockFire();
        }
    };
    exportApi(S, { WorldClock, WorldClockRegistry, TimeMarker, SoundDefinitionRegistry, ...ClockErr });
