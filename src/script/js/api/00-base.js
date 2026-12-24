// karo-server の ScriptAPI の JS 側（パックごとの文脈で 1 回だけ動かす）。
// 中身（プレイヤー・ワールド・保存・通信・フォーム）は Rust の N.* が持つ。ここは API の形に合わせる薄い層。
// 名前と列挙の値は api.json（ディスク上の index.d.ts から tools/scriptapi-survey/api-data.mjs で作る）。
// 作っていないものは api.json から「未実装」の代わりを置く（呼ばれると N.missing で 1 回だけ記録、回数は数える）。
// 部品は mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす（ほかの部品の名前はそのまま見える）。
    "use strict";
    const g = globalThis;
    const STUB = Symbol("karo.stub");
    const missing = (name) => N.missing(name);
    const S = "@minecraft/server", UI = "@minecraft/server-ui", NET = "@minecraft/server-net", ADM = "@minecraft/server-admin", GT = "@minecraft/server-gametest";
    // 担当ごとの部品が足すクラス・関数（exportApi）と、world などの値（exportObj）。90-modules.js が手で作ったものに重ねて使う
    // パックの間で同じデータ（翻訳の表など）を 1 つにする（share.rs が読み込むときに置き換える）。深く freeze して共有する
    // 渡ってくるのは、文字の並びで確かめたただのデータだけ（share.rs の is_plain_literal。関数・getter・輪は無い）
    function deepFreeze(root) {
        const stack = [root];
        while (stack.length) {
            const o = stack.pop();
            for (const v of Array.isArray(o) ? o : Object.values(o)) if (v !== null && typeof v === "object") stack.push(v);
            Object.freeze(o);
        }
        return root;
    }
    Object.defineProperty(g, "__karo_share", {
        // 1 つ目のパックは作った値（made）を渡す。2 つ目からは made なし
        value: (h, path, made) => {
            let v = N.shared_get(h);
            if (v === undefined) {
                if (made === undefined) throw new Error(`共有のデータが無い: ${path}`);
                v = deepFreeze(made);
                N.shared_put(h, v);
            }
            return v;
        },
    });
    // 共有したデータから作った索引（翻訳の探し方の表など）も、パックの間で 1 つにする。鍵は __karo_share が返した物（アドオンの localization/runtime.js が使う）
    let memo = N.shared_get("memo");
    if (memo === undefined) N.shared_put("memo", memo = new WeakMap());
    Object.defineProperty(g, "__karo_memo", { value: memo });
    const EXPORT = {}; const EXPORT_OBJ = {}; const exportApi = (mod, o) => Object.assign((EXPORT[mod] ??= {}), o); const exportObj = (mod, o) => Object.assign((EXPORT_OBJ[mod] ??= {}), o);

    // ---- console ----
    const fmt = (args) => args.map((a) => {
        if (typeof a === "string") return a;
        if (a instanceof Error) return `${a.name}: ${a.message}\n${a.stack ?? ""}`;
        try { return JSON.stringify(a); } catch { return String(a); }
    }).join(" ");
    g.console = {
        log: (...a) => N.log(0, fmt(a)), info: (...a) => N.log(0, fmt(a)), debug: (...a) => N.log(0, fmt(a)),
        warn: (...a) => N.log(1, fmt(a)), error: (...a) => N.log(2, fmt(a)), trace: (...a) => N.log(0, fmt(a)),
    };

    // ---- 列挙 ----
    const enums = {};
    for (const [mod, d] of Object.entries(API)) {
        enums[mod] = {};
        // 数値の列挙は逆引き（値 → 名前）も持つ（BDS と同じ。TypeScript の数値の enum の形。12/11 BDS 1.26.70.3 で確かめた: MemoryTier[0] === "SuperLow"）
        for (const [name, vals] of Object.entries(d.e)) {
            // BDS 1.26.70.3 は EnchantmentSlot が空（型定義には値があるが Object.keys も EnchantmentSlot.Sword も無い。12/11 ItemProbe）
            const o = mod === "@minecraft/server" && name === "EnchantmentSlot" ? {} : { ...vals };
            for (const [k, v] of Object.entries(vals)) if (typeof v === "number" && !(String(v) in o)) o[String(v)] = k;
            enums[mod][name] = Object.freeze(o);
        }
    }
    const E = enums[S];

    // ---- 共通 ----
    const DIMS = ["minecraft:overworld", "minecraft:nether", "minecraft:the_end"];
    // 独自の次元（registerCustomDimension）は番号 1000〜の位置に足す（DIMS・dims は飛び飛びの配列）。startup の後に表が決まる
    const syncDims = () => { for (const [d, nm] of JSON.parse(N.dims())) if (DIMS[d] !== nm) { DIMS[d] = nm; dims[d] = new Dimension(d); } };
    const dimIndex = (id) => {
        const s = String(id).toLowerCase();
        const n = s.includes(":") ? s : "minecraft:" + s;
        let i = DIMS.indexOf(n === "minecraft:end" ? "minecraft:the_end" : n);
        if (i < 0 && !n.startsWith("minecraft:")) { syncDims(); i = DIMS.indexOf(n); }
        return i;
    };
    // BDS 1.26.66 の返す Vector3 は z, y, x の順に欄が並ぶ（JSON.stringify の並び。12/8 ent2-probe）
    const v3 = (a) => (a ? { z: a[2], y: a[1], x: a[0] } : undefined);
    // RawMessage | string | (RawMessage|string)[] → rawtext の JSON（文字だけなら null）
    function rawJson(msg) {
        if (typeof msg === "string") return null;
        const items = [];
        const push = (m) => {
            if (typeof m === "string") items.push({ text: m });
            else if (Array.isArray(m)) m.forEach(push);
            else if (m && typeof m === "object") {
                if (Array.isArray(m.rawtext) && Object.keys(m).length === 1) m.rawtext.forEach(push);
                else items.push(m);
            } else items.push({ text: String(m) });
        };
        push(msg);
        return JSON.stringify({ rawtext: items });
    }
    // フォームの文字（文字はそのまま、RawMessage は rawtext のオブジェクト）
    const formText = (t) => (t === undefined || t === null ? "" : typeof t === "string" ? t : JSON.parse(rawJson(t)));
    const KaroError = Error; // BDS の素の失敗は Error そのもの（constructor.name も Error。12/22）
    const invalid = (what) => { throw new KaroError(`Failed to call function on invalid object: ${what}`); };

    // ---- 予定（system.run など。ゲームの tick で進める） ----
    let currentTick = 0, inJob = false; // inJob: runJob の仕事を回している最中
    let nextRunId = 1;
    const runs = new Map(); // id → {at, every, fn}
    const jobs = new Map(); // id → generator
    function schedule(fn, delay, every) {
        if (typeof fn !== "function") throw new TypeError("callback is not a function");
        const id = nextRunId++;
        runs.set(id, { at: currentTick + Math.max(inJob ? 0 : 1, Math.floor(delay || 0)), every, fn });
        return id;
    }

    // ---- イベント ----
    const EMITTED = new Set(N.emitted()); // Rust が出すイベント（"WorldAfterEvents.playerSpawn" など）
    class Signal {
        constructor(owner, name) { this._key = `${owner}.${name}`; this._subs = []; this._warned = false; }
        subscribe(cb, opts) {
            if (typeof cb !== "function") throw new TypeError("callback is not a function");
            if (!EMITTED.has(this._key) && !this._warned) { this._warned = true; N.missing("event:" + this._key); }
            this._subs.push({ cb, opts });
            return cb;
        }
        unsubscribe(cb) { this._subs = this._subs.filter((s) => s.cb !== cb); }
        _fire(ev, filter) {
            for (const s of this._subs.slice()) {
                if (filter && !filter(s.opts)) continue;
                try {
                    const r = s.cb(ev);
                    if (r && typeof r.then === "function") r.then(undefined, (e) => console.error(`[${this._key}]`, e));
                } catch (e) { console.error(`[${this._key}]`, e); }
            }
        }
    }
    function signals(owner) {
        const cls = API[S].c[owner];
        const o = {};
        for (const [n, k] of Object.entries(cls ? cls[1] : {})) if (k === "r" || k === "p") o[n] = new Signal(owner, n);
        // index.d.ts に無い名前（本番の BDS の方が新しいときなど）も、落とさずに「未実装」の Signal を返す
        return new Proxy(o, {
            get(t, n) {
                if (typeof n !== "string" || n in t || n === "then" || n === "toJSON") return t[n];
                if (!EMITTED.has(`${owner}.${n}`)) missing(`event:${owner}.${n}(d.ts に無い)`);
                return (t[n] = new Signal(owner, n));
            },
        });
    }
