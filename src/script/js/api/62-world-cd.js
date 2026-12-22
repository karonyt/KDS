// ScriptAPI の JS 側の一部（62-world-cd.js、D 担当が World に足すもの）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 60-world.js の World の後ろで、まだ無いメンバーだけを足す（60-world.js を直さないため）。
    {
        const add = (name, desc) => { if (!Object.prototype.hasOwnProperty.call(World.prototype, name)) Object.defineProperty(World.prototype, name, { configurable: true, ...desc }); };
        // ticking area（/tickingarea と同じ表。名前はこのスクリプトが作ったものを覚える）
        const areas = new Map();
        // BDS 1.26.66（12/8 cc-probe）: 上限 300 チャンク・失敗は TickingAreaError を同期で投げる（reason は prototype の getter）・
        // boundingBox の y は次元の高さいっぱい・作った直後の isFullyLoaded は false・欄の並びは boundingBox, chunkCount, isFullyLoaded, identifier, dimension
        const TAE = (m, reason) => new EXPORT[S].TickingAreaError(m, { reason });
        const MAX_TA = 300;
        const chunksOf = (o) => { const a = flr(minV(o.from, o.to)), b = flr(maxV(o.from, o.to)); return [a, b, (Math.floor(b.x / 16) - Math.floor(a.x / 16) + 1) * (Math.floor(b.z / 16) - Math.floor(a.z / 16) + 1)]; };
        class TickingAreaManager {
            get chunkCount() { let n = 0; for (const a of areas.values()) n += a.chunkCount; return n; }
            get maxChunkCount() { return MAX_TA; }
            createTickingArea(id, o) {
                id = String(id);
                if (areas.has(id)) throw TAE(`Identifier '${id}' already exists.`, "IdentifierAlreadyExists");
                const [a, b, chunks] = chunksOf(o);
                if (this.chunkCount + chunks > MAX_TA) throw TAE(`Adding '${id}' pushes the ticking chunks over the limit of '${MAX_TA}'.`, "OverChunkLimit");
                N.cmd("", o.dimension._i, `tickingarea add ${a.x} ${a.y} ${a.z} ${b.x} ${b.y} ${b.z} "${id}"`);
                const h = o.dimension.heightRange ?? { min: -64, max: 320 };
                const area = { boundingBox: { max: { z: (b.z >> 4) * 16 + 15, y: h.max, x: (b.x >> 4) * 16 + 15 }, min: { z: (a.z >> 4) * 16, y: h.min, x: (a.x >> 4) * 16 } } /* チャンクごとに広がる（BDS） */, chunkCount: chunks, isFullyLoaded: false, identifier: id, dimension: o.dimension };
                areas.set(id, area);
                // 12/14: 前は 1 tick 後に必ず解いていた。エンティティの記録は 1 秒に 1 回しか読まないので、
                // 解いた直後の getEntities が保存済みのもの（ダンジョンの帰還ゲート）を見つけられず 2 体目を出していた。
                // 箱の中のチャンクを読み終えるまで待つ（最長 30 秒で解く。消されたら待たない）
                return new Promise((res) => {
                    let n = 0;
                    const step = () => {
                        n++;
                        if (areas.get(id) !== area || n >= 600 || N.taloaded(o.dimension._i, a.x, a.z, b.x, b.z)) { area.isFullyLoaded = true; res(); return; }
                        system.runTimeout(step, 1);
                    };
                    system.runTimeout(step, 1);
                });
            }
            getAllTickingAreas() { return [...areas.values()]; }
            getTickingArea(id) { return areas.get(typeof id === "string" ? id : id?.identifier); }
            hasCapacity(o) { return this.chunkCount + chunksOf(o)[2] <= MAX_TA; }
            hasTickingArea(id) { return areas.has(String(id)); }
            removeTickingArea(id) {
                const n = typeof id === "string" ? id : String(id?.identifier);
                const a = areas.get(n);
                if (!a) throw TAE(`Unknown identifier '${n}'.`, "UnknownIdentifier");
                N.cmd("", a.dimension._i, `tickingarea remove "${n}"`);
                areas.delete(n);
            }
            removeAllTickingAreas() { for (const n of [...areas.keys()]) this.removeTickingArea(n); }
        }
        const tam = new TickingAreaManager();
        add("structureManager", { get() { return structureManager; } });
        add("tickingAreaManager", { get() { return tam; } });
        add("getMoonPhase", { value() { return Math.floor(N.time() / 24000) % 8; }, writable: true });
        add("setAbsoluteTime", { value(t) { N.cmd("", 0, `time set ${Math.floor(t)}`); }, writable: true });
        add("setDefaultSpawnLocation", { value(l) { N.cmd("", 0, `setworldspawn ${Math.floor(l.x)} ${Math.floor(l.y)} ${Math.floor(l.z)}`); }, writable: true });
        add("isHardcore", { get() { return false; } });
        exportApi(S, { TickingAreaManager });
    }
