// ScriptAPI の JS 側の一部（65-player-new.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 1.26.66 で増えた Player・Entity の名前（BDS 1.26.66 で pl-probe を流して撮った。/srv/bulk/work/sapi2-pl-bds.txt）
// - Player.getPing(): 数（ms）。Player.persistentId: PlayFab の ID（オフラインの人は ""）。getSplitScreenSlot(): 画面分割でなければ undefined
// - Player.fogSettings: いつも同じ物。積みは /fog と同じ（tag と霧の組）。tag を書かなければ "untagged"。
//   push は入れた位置（0 から）を返す。名前空間の無い霧は FogSettingsError、16 を超えると FogSettingsError（/fog は 64 まで）。
//   pop(tag) はその tag のいちばん上を外して霧の名前を返す（無ければ undefined）。remove(tag) はその tag を全部（tag なしは全部）外して、外せたか。
//   setStack(ids, tag) は全部をその tag で置き換える。getTags は重ならない tag を文字の順
// - EntityIsTamedComponent.tamedToPlayer・tamedToPlayerId（手なずけた人。is_tamed の部品）
    const FogSettingsError = karoErrClass("FogSettingsError");
    const FOG = new WeakMap();
    class FogSettings {
        constructor() { throw new TypeError("No constructor for native class 'FogSettings'."); }
        _p() { const p = FOG.get(this); if (!p.isValid) throw new (EXPORT[S]?.InvalidEntityError ?? KaroError)("Failed to call function 'getStack'"); return p; }
        _get() { return JSON.parse(N.eget(this._p()._id, "fog") || "[]"); }
        _put(st) { N.fog_set(this._p()._id, JSON.stringify(st)); }
        getStack() { return this._get().map((f) => f[1]); }
        getTags() { return [...new Set(this._get().map((f) => f[0]))].sort(); }
        push(id, tag) {
            if (typeof id !== "string" || !/^[^:\s]+:[^:\s]+$/.test(id)) throw new FogSettingsError("Failed to modify fog settings due to an invalid fog identifier.");
            const st = this._get();
            if (st.length >= 16) throw new FogSettingsError("Failed to modify fog settings because the limit of 16 fog settings has been reached.");
            st.push([String(tag ?? "untagged"), id]);
            this._put(st);
            return st.length - 1;
        }
        pop(tag) {
            tag ??= undefined;
            const st = this._get();
            const i = tag === undefined ? st.length - 1 : st.map((f) => f[0]).lastIndexOf(tag);
            if (i < 0) return undefined;
            const [f] = st.splice(i, 1);
            this._put(st);
            return f[1];
        }
        remove(tag) {
            tag ??= undefined;
            const st = this._get();
            const left = tag === undefined ? [] : st.filter((f) => f[0] !== tag);
            if (left.length === st.length) return false;
            this._put(left);
            return true;
        }
        setStack(ids, tag) {
            if (ids.length > 16) throw new FogSettingsError("Failed to modify fog settings because the limit of 16 fog settings has been reached.");
            for (const id of ids) if (typeof id !== "string" || !/^[^:\s]+:[^:\s]+$/.test(id)) throw new FogSettingsError("Failed to modify fog settings due to an invalid fog identifier.");
            this._put(ids.map((id) => [String(tag ?? "untagged"), id]));
        }
    }
    const fogOf = new WeakMap();
    Object.defineProperties(Player.prototype, {
        getPing: { value() { return N.eget(this._id, "ping") ?? 0; }, writable: true, configurable: true },
        getSplitScreenSlot: { value() { return undefined; }, writable: true, configurable: true },
        persistentId: { get() { return N.eget(this._id, "pfid") ?? ""; }, enumerable: true, configurable: true },
        fogSettings: {
            get() {
                let f = fogOf.get(this);
                if (!f) { f = Object.create(FogSettings.prototype); FOG.set(f, this); fogOf.set(this, f); }
                return f;
            },
            enumerable: true, configurable: true,
        },
    });
    exportApi(S, { FogSettings, FogSettingsError });
    {
        const T = MARKS["minecraft:is_tamed"];
        Object.defineProperties(T.prototype, {
            tamedToPlayerId: { get() { this._e._need?.(); return ownerOf(this._e); }, enumerable: true, configurable: true },
            tamedToPlayer: { get() { const id = this.tamedToPlayerId; return id === undefined ? undefined : world.getEntity(id); }, enumerable: true, configurable: true },
        });
    }
    // tameable.tame(p) でも beforeEvents.entityTamed が出る（BDS 1.26.66 は tame の中で同期で出す。12/8 pl-probe）。
    // Rust からの before はスクリプトの中（入れ子）では呼ばないので、ここで出す。cancel なら手なずけない（false）
    {
        const t0 = EntityTameableComponent.prototype.tame;
        EntityTameableComponent.prototype.tame = function (p) {
            const sig = world._before.entityTamed;
            if (sig._subs.length && !this.isTamed) {
                const ev = { entity: this._e, tamingEntity: p, cancel: false };
                roDepth++;
                try { sig._fire(ev); } finally { roDepth--; }
                if (ev.cancel) return false;
            }
            return t0.call(this, p);
        };
    }
    // PrimitiveShape の見せる相手（BDS 1.26.66、12/8 sh-probe）: defaultVisibleToAll（既定 true）・hiddenFrom・visibleTo は別々の欄。
    // 見せるのは（visibleTo があればその人、無ければ defaultVisibleToAll なら全員、でなければ誰も）から hiddenFrom を除いた人（推測: 組み合わせの見え方は撮っていない）。
    // TextPrimitive.lineGapHeight は数のまま（既定 0、負も入る）。PrimitiveShapesManager.getShapes は出している物（remove で外れる）
    {
        const PS = EXPORT[S].PrimitiveShape, TP = EXPORT[S].TextPrimitive, PM = EXPORT[S].PrimitiveShapesManager;
        const P = PS.prototype;
        const to = (sh) => {
            const s = sh._s, hid = new Set((s.hid ?? []).map((p) => p.id));
            const base = s.vis?.length ? s.vis : s.dva === false ? [] : world.getAllPlayers();
            return base.filter((p) => !hid.has(p.id)).map((p) => p.id);
        };
        P._send = function () { if (this._s.on) W1.R.w1_shape(JSON.stringify({ ...this._s, att: this._s.att?.id, vis: undefined, hid: undefined, to: to(this) })); };
        // 消すのは全員へ（見せる相手が変わる前の人にも届くように）
        P._rm = function () { W1.R.w1_shape(JSON.stringify({ id: this._s.id, rm: true, d: this._s.d })); };
        const resend = (sh) => { if (sh._s.on) { sh._rm(); sh._send(); } };
        Object.defineProperties(P, {
            defaultVisibleToAll: { get() { return this._s.dva !== false; }, set(v) { this._s.dva = !!v; resend(this); }, enumerable: true, configurable: true },
            hiddenFrom: { get() { return [...(this._s.hid ?? [])]; }, set(ps) { this._s.hid = ps?.length ? [...ps] : undefined; resend(this); }, enumerable: true, configurable: true },
            visibleTo: { get() { return [...(this._s.vis ?? [])]; }, set(ps) { this._s.vis = ps?.length ? [...ps] : undefined; resend(this); }, enumerable: true, configurable: true },
        });
        Object.defineProperty(TP.prototype, "lineGapHeight", { get() { return this._s.lg ?? 0; }, set(v) { this._s.lg = +v; this._send(); }, enumerable: true, configurable: true });
        Object.defineProperty(PM.prototype, "getShapes", { value() { return W1.shapesLive(); }, writable: true, configurable: true });
    }
