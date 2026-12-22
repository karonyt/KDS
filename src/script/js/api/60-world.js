// ScriptAPI の JS 側の一部（60-world.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // ---- ワールド ----
    let playersCache = null; // getPlayers() の一覧 { tick, ps }（Player の並び）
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
            let ps;
            if (o?._dim === undefined) {
                // Player の物の並びごと使い回す（返すのは毎回新しい配列。呼んだ側が並べ替えても次に響かない）
                if (playersCache === null || playersCache.tick !== currentTick) playersCache = { tick: currentTick, ps: JSON.parse(N.players(-1)).map(([id]) => playerOf(id)) };
                ps = playersCache.ps.slice();
            } else ps = JSON.parse(N.players(o._dim)).map(([id]) => playerOf(id));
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
        setDynamicProperties(o) { dpAll(o); for (const [k, v] of Object.entries(o)) dpSet("", k, v); }
        getDynamicPropertyIds() { return N.dp_keys(""); }
        getDynamicPropertyTotalByteCount() { return N.dp_bytes(""); }
        clearDynamicProperties() { N.dp_clear(""); }
        getAbsoluteTime() { return N.time(); }
        getTimeOfDay() { return N.time() % 24000; }
        getDay() { return Math.floor(N.time() / 24000); }
        setTimeOfDay(t) { N.cmd("", 0, `time set ${t | 0}`); }
        getDefaultSpawnLocation() { return v3(N.spawn()); }
        // world.playSound は BDS 1.26.70 に無い（dimension.playSound を使う）。KDS だけにあると「あるか」の判定が変わるので置かない
        // /music play と同じく全員へ（各人の位置で PlaySound）。同じ Handle を付けて、SoundInstance で全員の分を動かす
        playMusic(id) {
            const s = String(id?.soundEventId ?? id), ps = this.getPlayers();
            return globalThis[Symbol.for("karo.mkSound")](s, undefined, undefined, { dim: 0, players: ps.map((p) => p._id) }, (h) => { for (const p of ps) { const l = p.location; N.sound(p.dimension._i, s, [l.x, l.y, l.z], 1, 1, p._id, h); } });
        }
    }
    const world = new World();
