// ScriptAPI の JS 側の一部（61-system.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // ---- system ----
    class System {
        constructor() {
            Object.defineProperty(this, "_after", { value: signals("SystemAfterEvents") });
            Object.defineProperty(this, "_before", { value: signals("SystemBeforeEvents") });
        }
        get afterEvents() { return this._after; }
        get beforeEvents() { return this._before; }
        get currentTick() { return currentTick; }
        get isEditorWorld() { return false; }
        get serverSystemInfo() { return { memoryTier: 4 }; }
        run(fn) { return schedule(fn, 0, 0); }
        runTimeout(fn, d) { return schedule(fn, d, 0); }
        runInterval(fn, d) { const e = Math.max(1, Math.floor(d || 1)); return schedule(fn, inJob && !(d >= 1) ? 0 : e, e); }
        clearRun(id) { if (!(id >= 0 && id <= 4294967295)) throw argOut(0, id, 0, "4294967295.00"); runs.delete(id); }
        runJob(gen) { const id = nextRunId++; jobs.set(id, gen); return id; }
        clearJob(id) { jobs.delete(id); }
        waitTicks(n) { return new Promise((res) => schedule(res, Math.max(1, n | 0), 0)); }
        sendScriptEvent(id, msg) { N.script_event(String(id), String(msg)); }
    }
    const system = new System();
