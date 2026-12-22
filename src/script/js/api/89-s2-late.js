// ScriptAPI の JS 側の一部（89-s2-late.js、受け持ち 2 の残り）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 1 人目の部品（SystemInfo・LootItemCondition・LootItemFunction など）を継ぐものは、名前を直に書かず EXPORT から取る
// （1 人目のクラスはブロックの中にあって見えない。後ろの部品で宣言されると TDZ になるため）。90-modules.js より前に置く。
    const baseOf = (name, fallback) => EXPORT[S]?.[name] ?? fallback;

    // ---- ClientSystemInfo（Player.clientSystemInfo） ----
    const SysInfoBase = baseOf("SystemInfo", class SystemInfo { get memoryTier() { return 4; } });
    class ClientSystemInfo extends SysInfoBase {
        constructor(p) { super(); Object.defineProperty(this, "_p", { value: p }); }
        get locale() { return N.eget(this._p._id, "locale") ?? "en_US"; }
        get maxRenderDistance() { return N.eget(this._p._id, "maxview") ?? 32; }
        get memoryTier() { return N.eget(this._p._id, "memtier") ?? 4; }
        get platformType() { return N.eget(this._p._id, "platform") ?? "Desktop"; }
    }
    Object.defineProperty(Player.prototype, "clientSystemInfo", { configurable: true, get() { return (this._csi ??= new ClientSystemInfo(this)); } });

    // ---- 戦利品の表の部品（データの形だけ。1 人目の LootTableManager が JSON から作るときに LOOT2 を使う） ----
    class EnchantInfo {
        constructor(e, r) { Object.defineProperty(this, "_e", { value: e }); Object.defineProperty(this, "_r", { value: r }); }
        get enchantment() { return this._e; }
        get range() { return this._r; }
    }
    class BannerPattern {
        constructor(c, p) { Object.defineProperty(this, "_c", { value: c }); Object.defineProperty(this, "_p", { value: p }); }
        get color() { return this._c; }
        get pattern() { return this._p; }
    }
    const LIC = baseOf("LootItemCondition", class LootItemCondition {});
    const LIF = baseOf("LootItemFunction", class LootItemFunction { get conditions() { return []; } });
    // 数の範囲（loot の JSON は 3・{min,max}・[min,max] のどれか）
    const range = (v) => (typeof v === "number" ? { min: v, max: v } : Array.isArray(v) ? { min: +v[0], max: +(v[1] ?? v[0]) } : { min: +(v?.min ?? 0), max: +(v?.max ?? v?.min ?? 0) });
    const LOOT2 = { conditions: {}, functions: {} };
    // [クラス名, 基, JSON の名前, {欄: JSON → 値}]
    for (const [cls, base, json, fields] of [
        ["DamagedByEntityCondition", LIC, "damaged_by_entity", { entityType: (j) => j.entity_type ?? "" }],
        ["EntityHasMarkVariantCondition", LIC, "has_mark_variant", { value: (j) => +(j.value ?? 0) }],
        ["EntityHasVariantCondition", LIC, "has_variant", { value: (j) => +(j.value ?? 0) }],
        ["EntityKilledCondition", LIC, "entity_killed", { entityType: (j) => j.entity_type ?? "" }],
        ["IsBabyCondition", LIC, "is_baby", {}],
        ["KilledByEntityCondition", LIC, "killed_by_entity", { entityType: (j) => j.entity_type ?? "" }],
        ["KilledByPlayerCondition", LIC, "killed_by_player", {}],
        ["KilledByPlayerOrPetsCondition", LIC, "killed_by_player_or_pets", {}],
        ["PassengerOfEntityCondition", LIC, "passenger_of_entity", { entityType: (j) => j.entity_type ?? "" }],
        ["EnchantRandomEquipmentFunction", LIF, "enchant_random_gear", { chance: (j) => +(j.chance ?? 0) }],
        ["EnchantRandomlyFunction", LIF, "enchant_randomly", { treasure: (j) => !!j.treasure }],
        ["EnchantWithLevelsFunction", LIF, "enchant_with_levels", { levels: (j) => range(j.levels ?? 0), treasure: (j) => !!j.treasure }],
    ]) {
        const C = { [cls]: class extends base {} }[cls];
        for (const [k, f] of Object.entries(fields)) Object.defineProperty(C.prototype, k, { configurable: true, get() { return f(this._j ?? {}); } });
        // 基のコンストラクタは呼ばない（private constructor。1 人目の基が引数を取っても壊れないように）
        (base === LIC ? LOOT2.conditions : LOOT2.functions)[json] = (j) => { const o = Object.create(C.prototype); Object.defineProperty(o, "_j", { value: j ?? {} }); return o; };
        exportApi(S, { [cls]: C });
    }

    // ---- 照準補助（world.getAimAssist・Player.getAimAssist().set） ----
    const objOf = (m) => Object.fromEntries(Object.entries(m ?? {}).map(([k, v]) => [fullId(k), v]));
    const AAS = new WeakMap();
    class AimAssistCategorySettings {
        // BDS 1.26.66（12/8 cc-probe）: 自分の欄なし（中身は AAS に持つ）。defaultEntityPriority の既定は 1
        constructor(id) { AAS.set(this, { id: String(id), db: 1, de: 1, b: {}, bt: {}, e: {}, f: {} }); }
        get defaultBlockPriority() { return AAS.get(this).db; }
        set defaultBlockPriority(v) { AAS.get(this).db = Math.trunc(v); }
        get defaultEntityPriority() { return AAS.get(this).de; }
        set defaultEntityPriority(v) { AAS.get(this).de = Math.trunc(v); }
        get _b() { return AAS.get(this).b; } set _b(v) { AAS.get(this).b = v; }
        get _bt() { return AAS.get(this).bt; } set _bt(v) { AAS.get(this).bt = v; }
        get _e() { return AAS.get(this).e; } set _e(v) { AAS.get(this).e = v; }
        get _f() { return AAS.get(this).f; } set _f(v) { AAS.get(this).f = v; }
        get identifier() { return AAS.get(this).id; }
        getBlockPriorities() { return { ...this._b }; }
        getBlockTagPriorities() { return { ...this._bt }; }
        getEntityPriorities() { return { ...this._e }; }
        getEntityTypeFamilyPriorities() { return { ...this._f }; }
        setBlockPriorities(m) { this._b = objOf(m); }
        setBlockTagPriorities(m) { this._bt = { ...m }; }
        setEntityPriorities(m) { this._e = objOf(m); }
        setEntityTypeFamilyPriorities(m) { this._f = { ...m }; }
    }
    class AimAssistPresetSettings {
        constructor(id) { AAS.set(this, { id: String(id), def: undefined, hand: undefined, x: {}, i: {} }); }
        get defaultItemSettings() { return AAS.get(this).def; }
        set defaultItemSettings(v) { AAS.get(this).def = v ?? undefined; }
        get handSettings() { return AAS.get(this).hand; }
        set handSettings(v) { AAS.get(this).hand = v ?? undefined; }
        get _x() { return AAS.get(this).x; } set _x(v) { AAS.get(this).x = v; }
        get _i() { return AAS.get(this).i; } set _i(v) { AAS.get(this).i = v; }
        get identifier() { return AAS.get(this).id; }
        getExcludedBlockTagTargets() { return this._x.btag?.slice(); }
        getExcludedBlockTargets() { return this._x.blk?.slice(); }
        getExcludedEntityTargets() { return this._x.ent?.slice(); }
        getExcludedEntityTypeFamilyTargets() { return this._x.fam?.slice(); }
        getItemSettings() { return { ...this._i }; }
        getLiquidTargetingItems() { return this._x.liq?.slice(); }
        setExcludedBlockTagTargets(t) { this._x.btag = t ? [...t] : undefined; }
        setExcludedBlockTargets(t) { this._x.blk = t ? t.map(fullId) : undefined; }
        setExcludedEntityTargets(t) { this._x.ent = t ? t.map(fullId) : undefined; }
        setExcludedEntityTypeFamilyTargets(t) { this._x.fam = t ? [...t] : undefined; }
        setItemSettings(m) { this._i = objOf(m); }
        setLiquidTargetingItems(t) { this._x.liq = t ? t.map(fullId) : undefined; }
    }
    enumGetters(AimAssistCategorySettings, ["defaultBlockPriority", "defaultEntityPriority", "identifier"]);
    enumGetters(AimAssistPresetSettings, ["defaultItemSettings", "handSettings", "identifier"]);
    // 登録したあとの読むだけの形（写しを持つ）
    class AimAssistCategory {
        constructor(s) { Object.defineProperty(this, "_s", { value: { id: s.identifier, db: s.defaultBlockPriority, de: s.defaultEntityPriority, b: { ...s._b }, bt: { ...s._bt }, e: { ...s._e }, f: { ...s._f } } }); }
        get identifier() { return this._s.id; }
        get defaultBlockPriority() { return this._s.db; }
        get defaultEntityPriority() { return this._s.de; }
        getBlockPriorities() { return { ...this._s.b }; }
        getBlockTagPriorities() { return { ...this._s.bt }; }
        getEntityPriorities() { return { ...this._s.e }; }
        getEntityTypeFamilyPriorities() { return { ...this._s.f }; }
        _json() { const s = this._s; return { id: s.id, ent: s.e, blk: s.b, btag: s.bt, fam: s.f, de: s.de | 0, db: s.db | 0 }; }
    }
    class AimAssistPreset {
        constructor(s) { Object.defineProperty(this, "_s", { value: { id: s.identifier, def: s.defaultItemSettings, hand: s.handSettings, x: { ...s._x }, i: { ...s._i } } }); }
        get identifier() { return this._s.id; }
        get defaultItemSettings() { return this._s.def; }
        get handSettings() { return this._s.hand; }
        getExcludedBlockTagTargets() { return (this._s.x.btag ?? []).slice(); }
        getExcludedBlockTargets() { return (this._s.x.blk ?? []).slice(); }
        getExcludedEntityTargets() { return (this._s.x.ent ?? []).slice(); }
        getExcludedEntityTypeFamilyTargets() { return (this._s.x.fam ?? []).slice(); }
        getItemSettings() { return { ...this._s.i }; }
        getLiquidTargetingItems() { return (this._s.x.liq ?? []).slice(); }
        _json() { const s = this._s; return { id: s.id, xblk: s.x.blk ?? [], xent: s.x.ent ?? [], xbtag: s.x.btag ?? [], xfam: s.x.fam ?? [], liquid: s.x.liq ?? [], items: s.i, def: s.def, hand: s.hand }; }
    }
    const aimCats = new Map(), aimPresets = new Map();
    // バニラのもの（BDS が入るときに送る CameraAimAssistPresets にあるので、こちらからは送らない）
    {
        const c = new AimAssistCategorySettings("minecraft:default");
        aimCats.set(c.identifier, Object.assign(new AimAssistCategory(c), { _vanilla: true }));
        const p = new AimAssistPresetSettings("minecraft:aim_assist_default");
        p.defaultItemSettings = "minecraft:default"; p.handSettings = "minecraft:default";
        aimPresets.set(p.identifier, Object.assign(new AimAssistPreset(p), { _vanilla: true }));
    }
    const aimSend = (p, cats, pres) => N.psend(p._id, "aim_presets", JSON.stringify([cats.map((c) => c._json()), pres.map((x) => x._json())]));
    let aimHooked = false;
    function aimAdded(cats, pres) {
        for (const p of world.getPlayers()) aimSend(p, cats, pres);
        if (aimHooked) return;
        aimHooked = true;
        // あとから入った人にも、自分で足したもの全部を送る
        world.afterEvents.playerSpawn.subscribe((e) => {
            if (!e.initialSpawn) return;
            const c = [...aimCats.values()].filter((x) => !x._vanilla), q = [...aimPresets.values()].filter((x) => !x._vanilla);
            if (c.length || q.length) aimSend(e.player, c, q);
        });
    }
    const AimAssistErr = (m) => new (EXPORT[S]?.EngineError ?? KaroError)(m);
    class AimAssistRegistry {
        static get DefaultCategoryId() { return "minecraft:default"; }
        static get DefaultPresetId() { return "minecraft:aim_assist_default"; }
        addCategory(s) {
            if (!(s instanceof AimAssistCategorySettings)) throw new TypeError("Expected AimAssistCategorySettings");
            if (aimCats.has(s.identifier)) throw AimAssistErr(`Aim assist category '${s.identifier}' already exists`);
            const c = new AimAssistCategory(s);
            aimCats.set(c.identifier, c);
            aimAdded([c], []);
            return c;
        }
        addPreset(s) {
            if (!(s instanceof AimAssistPresetSettings)) throw new TypeError("Expected AimAssistPresetSettings");
            if (aimPresets.has(s.identifier)) throw AimAssistErr(`Aim assist preset '${s.identifier}' already exists`);
            const p = new AimAssistPreset(s);
            aimPresets.set(p.identifier, p);
            aimAdded([], [p]);
            return p;
        }
        getCategories() { return [...aimCats.values()]; }
        getCategory(id) { return aimCats.get(String(id)); }
        getPreset(id) { return aimPresets.get(String(id)); }
        getPresets() { return [...aimPresets.values()]; }
    }
    const aimRegistry = new AimAssistRegistry();
    Object.defineProperty(World.prototype, "getAimAssist", { configurable: true, writable: true, value: function () { return aimRegistry; } });
    // Player.getAimAssist().set: CameraAimAssist を送る（targetMode・viewAngle・distance の既定は BDS の d.ts に無いので Angle・20x20 度・8 ブロック）
    PlayerAimAssist.prototype.set = function (s) {
        this._p._need();
        if (s && !aimPresets.has(String(s.presetId))) throw AimAssistErr(`Aim assist preset '${s.presetId}' does not exist`);
        this._s = s ? { ...s } : undefined;
        const mode = s?.targetMode === "Distance" ? 1 : 0;
        // 既定と消すときの値は BDS 1.26.66 を撮って合わせた（既定 50×50 度・8.5、消すときは "" 30×45・5.7・Angle）
        N.psend(this._p._id, "aim", JSON.stringify(s ? [String(s.presetId), s.viewAngle?.x ?? 50, s.viewAngle?.y ?? 50, s.distance ?? 8.5, mode, 0] : ["", 30, 45, 5.7, 0, 1]));
    };

    // ---- データの欄（コンストラクタで値を置くエラーやフォームの答え。読むだけの getter を形として置く。値は自分の欄が先に読まれる） ----
    const declareFields = (C, ks) => { if (C) for (const k of ks) if (!(k in C.prototype)) Object.defineProperty(C.prototype, k, { configurable: true, get() { return undefined; } }); };
    for (const [n, ks] of [["BookError", ["reason"]], ["BookPageContentError", ["pageIndex", "reason"]], ["ContainerRulesError", ["reason"]], ["InvalidEntityError", ["id", "type"]],
        ["InvalidItemStackError", ["itemType"]], ["LocatorBarError", ["reason"]]]) declareFields(EXPORT[S]?.[n], ks);
    for (const [n, ks] of [["FormResponse", ["cancelationReason", "canceled"]], ["ActionFormResponse", ["selection"]], ["MessageFormResponse", ["selection"]], ["ModalFormResponse", ["formValues"]],
        ["FormRejectError", ["reason"]]]) declareFields(EXPORT[UI]?.[n], ks);

    // 古い名前の worldInitialize（2.0 で startup・worldLoad に分かれた。まだ使う見本・アドオンがある）。
    // before は startup の最初に同じ登録口（blockComponentRegistry・itemComponentRegistry）で、after は worldLoad で出す
    {
        const wb = new Signal("WorldBeforeEvents", "worldInitialize"), wa = new Signal("WorldAfterEvents", "worldInitialize");
        wb._warned = wa._warned = true;
        world._before.worldInitialize = wb;
        world._after.worldInitialize = wa;
        system._before.startup.subscribe((ev) => wb._fire({ blockComponentRegistry: ev.blockComponentRegistry, itemComponentRegistry: ev.itemComponentRegistry }));
        world._after.worldLoad.subscribe(() => wa._fire({}));
    }

    // 独自の次元の中身（番号・DimensionData は src/game/dim.rs）。名前の確かめと受け口は受け持ち 1（63-world1.js の DimensionRegistry）:
    // 登録のたびに W1.onCustomDimension(id)、world.getDimension は W1.customDimension(id)。エラーの名前は index.d.ts 2.11 の CustomDimension*Error
    class CustomDimErr extends Error { constructor(n, m) { super(m); this.name = n; } }
    W1.onCustomDimension = (typeId) => {
        const r = N.dim_reg(String(typeId));
        if (r) throw new CustomDimErr(r, `registerCustomDimension(${typeId}): ${r}`);
    };
    // startup が終わって番号が決まった後だけ引ける（startup の中は BDS も引けない）
    W1.customDimension = (id) => { const i = dimIndex(id); return i >= 0 ? dims[i] : undefined; };

    // 独自の次元: startup が終わって番号が決まったら、パックのスクリプトより先に表を足す（world.getDimension で引けるように）
    world._after.worldLoad.subscribe(syncDims);

    exportApi(S, { ClientSystemInfo, EnchantInfo, BannerPattern, AimAssistCategorySettings, AimAssistPresetSettings, AimAssistCategory, AimAssistPreset, AimAssistRegistry });
