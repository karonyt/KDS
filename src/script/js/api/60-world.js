// ScriptAPI の JS 側の一部（60-world.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // ---- ワールド ----
    let playersCache = null; // getPlayers() の一覧 { tick, ids }
    class World {
        constructor() {
            Object.defineProperty(this, "_after", { value: signals("WorldAfterEvents") });
            Object.defineProperty(this, "_before", { value: signals("WorldBeforeEvents") });
            Object.defineProperty(this, "_sb", { value: new Scoreboard() });
        }
        get afterEvents() { return this._after; }
        get beforeEvents() { return this._before; }
        get scoreboard() { return this._sb; }
        // 浮かぶ文字は 63-world1.js の PrimitiveShapesManager が差し替える
        get primitiveShapesManager() { return undefined; }
        getPlayers(o) {
            if (o && (o.location || o.closest || o.farthest)) {
                const ds = o._dim !== undefined ? [o._dim] : [0, 1, 2];
                return ds.flatMap((d) => queryEntities(d, { ...o, type: "minecraft:player" }));
            }
            // 次元を問わない一覧は同じ tick の中で使い回す（Earth のアドオンは 1 tick に何十回も呼ぶ。毎回 Rust で全員分の JSON を作っていた）。
            // 入る・抜ける・スポーンの出来事が来たら捨てる（99-hooks.js の __karo_emit）
            let ids;
            if (o?._dim === undefined) {
                if (playersCache === null || playersCache.tick !== currentTick) playersCache = { tick: currentTick, ids: JSON.parse(N.players(-1)).map(([id]) => id) };
                ids = playersCache.ids;
            } else ids = JSON.parse(N.players(o._dim)).map(([id]) => id);
            let ps = ids.map((id) => playerOf(id));
            if (o) ps = ps.filter((p) => filterEntity(p, o));
            return ps;
        }
        getAllPlayers() { return this.getPlayers(); }
        getDimension(id) {
            const i = dimIndex(id);
            if (i < 0) throw new KaroError(`Dimension '${id}' is invalid.`);
            return dims[i];
        }
        getEntity(id) { return N.eget(String(id), "valid") ? entityOf(id, N.eget(String(id), "type") === "minecraft:player" ? "player" : "entity") : undefined; }
        sendMessage(msg) { N.msg("", 1, rawJson(msg) ?? JSON.stringify({ rawtext: [{ text: String(msg) }] })); } // BDS と同じく type 10
        getDynamicProperty(k) { return dpGet("", k); }
        setDynamicProperty(k, v) { dpSet("", k, v); }
        setDynamicProperties(o) { for (const [k, v] of Object.entries(o)) dpSet("", k, v); }
        getDynamicPropertyIds() { return N.dp_keys(""); }
        getDynamicPropertyTotalByteCount() { return N.dp_bytes(""); }
        clearDynamicProperties() { N.dp_clear(""); }
        getAbsoluteTime() { return N.time(); }
        getTimeOfDay() { return N.time() % 24000; }
        getDay() { return Math.floor(N.time() / 24000); }
        setTimeOfDay(t) { N.cmd("", 0, `time set ${t | 0}`); }
        getDefaultSpawnLocation() { return v3(N.spawn()); }
        // world.playSound は BDS 1.26.70 に無い（dimension.playSound を使う）。KDS だけにあると「あるか」の判定が変わるので置かない
        playMusic(id) { const s = String(id?.soundEventId ?? id); N.cmd("", 0, `music play ${s}`); return globalThis[Symbol.for("karo.mkSound")]?.(s, undefined, undefined); }
    }
    const world = new World();
