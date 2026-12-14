// ScriptAPI の JS 側の一部（99-prof.js）。KARO_SCRIPT_PROF=1 のときだけ、N.*（Rust の関数）の呼ばれた回数と時間、
// イベントごとの JS の時間を数え、1200 tick ごとに「script-prof:」で多い順に書く。ふだんは何もしない（包まない）。
    if (N.w1_prof()) {
        // 時計は QuickJS の performance.now()（組み込みの C 関数。ms・µs まで）を µs にして使う。前は N.w1_us（Rust の関数）で、
        // N を 1 回呼ぶたびに Rust をもう 2 回呼んでいた（20 人の試験で本体スレッドの 0.6%。本番の Earth も PROF を付けている）
        const PERF = g.performance;
        const now = PERF && typeof PERF.now === "function" ? () => PERF.now() * 1000 : N.w1_us;
        const P = new Map(), E = new Map();
        const stat = (m, k) => { let s = m.get(k); if (!s) m.set(k, (s = { n: 0, t: 0 })); return s; };
        for (const k of Object.keys(N)) {
            const f = N[k];
            if (typeof f !== "function" || k === "w1_us") continue;
            const s = stat(P, k);
            N[k] = function (...a) { const t0 = now(); try { return f(...a); } finally { s.n++; s.t += now() - t0; } };
        }
        for (const h of ["__karo_emit", "__karo_before"]) {
            const f = g[h];
            g[h] = function (name, json) { const t0 = now(); try { return f(name, json); } finally { const s = stat(E, name); s.n++; s.t += now() - t0; } };
        }
        // system.run・runTimeout・runInterval の関数と、イベントの購読ごとの時間（アドオンのどこが重いかを運営に見せる材料）。
        // 名前は「種類 関数名: 先頭 70 文字」。unsubscribe は元の関数で外せるよう覚えておく
        const C = new Map();
        const wrapped = new WeakMap();
        const label = (fn) => { let s = ""; try { s = String(fn).replace(/\s+/g, " ").slice(0, 70); } catch {} return (fn.name ? fn.name + ": " : "") + s; };
        const wrapCb = (fn, kind) => {
            if (typeof fn !== "function") return fn;
            const s = stat(C, `${kind} ${label(fn)}`);
            const w = function (...a) { const t0 = now(); try { return fn.apply(this, a); } finally { s.n++; s.t += now() - t0; } };
            wrapped.set(fn, w);
            return w;
        };
        for (const m of ["run", "runTimeout", "runInterval"]) {
            const o = System.prototype[m];
            System.prototype[m] = function (fn, d) { return o.call(this, wrapCb(fn, m), d); };
        }
        {
            const so = Signal.prototype.subscribe, uo = Signal.prototype.unsubscribe;
            Signal.prototype.subscribe = function (cb, opts) { so.call(this, wrapCb(cb, this._key), opts); return cb; };
            Signal.prototype.unsubscribe = function (cb) { return uo.call(this, wrapped.get(cb) ?? cb); };
        }
        const tick0 = g.__karo_tick;
        let ticks = 0;
        g.__karo_tick = function (tick, budget) {
            const t0 = now();
            try { return tick0(tick, budget); } finally {
                const s = stat(E, "(tick: system.run など)"); s.n++; s.t += now() - t0;
                if (++ticks % 1200 === 0) {
                    const top = (m, n) => [...m].filter(([, s]) => s.n).sort((a, b) => b[1].t - a[1].t).slice(0, n).map(([k, s]) => `${k} ${s.n}回 ${(s.t / 1000).toFixed(1)}ms`).join("・");
                    console.log(`script-prof: N（1200 tick）: ${top(P, 25)}`);
                    console.log(`script-prof: イベント（1200 tick）: ${top(E, 15)}`);
                    console.log(`script-prof: 関数（1200 tick）: ${top(C, 20)}`);
                    for (const m of [P, E, C]) for (const s of m.values()) s.n = s.t = 0;
                }
            }
        };
    }
