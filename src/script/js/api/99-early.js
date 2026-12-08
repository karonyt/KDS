// ScriptAPI の JS 側の一部（99-early.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす（いちばん最後）。
// early execution（パックの最上段と system.beforeEvents.startup の中）: BDS 1.26.66 は一部のネイティブの constructor・関数を ReferenceError で断る。
// 断る物は BDS で撮った一覧だけ（tools/addon-run/ee-probe。12/8 /srv/bulk/work/sapi2-ee-bds.txt の 57 件。撮っていない物は通す）。
// early は startup を出し終えたとき（か最初の tick）に終わる。中の部品（JS の内部）はもとのクラス・関数を使うので止まらない
    {
        let EARLY = true;
        const end = () => { EARLY = false; };
        const em0 = g.__karo_emit;
        g.__karo_emit = function (name, json) { const r = em0(name, json); if (name === "startup") end(); return r; };
        const tk0 = g.__karo_tick;
        g.__karo_tick = function (...a) { end(); return tk0.apply(this, a); };
        const rerr = (what) => new ReferenceError(`${what} cannot be used in early execution.`);
        // constructor（モジュールに出すクラスを、作るときだけ見る Proxy に替える。instanceof・static はそのまま）
        const CTORS = {
            [S]: ["AimAssistCategorySettings", "AimAssistPresetSettings", "BlockVolume", "CatmullRomSpline", "EnchantmentType", "EntityWaypoint", "ItemStack", "LinearSpline",
                "ListBlockVolume", "LocationWaypoint", "MolangVariableMap", "PlayerWaypoint", "TextPrimitive", "Trigger"],
            [UI]: ["ActionFormData", "CustomForm", "MessageBox", "MessageFormData", "ModalFormData"],
        };
        for (const [mod, names] of Object.entries(CTORS)) {
            const M = mods[mod];
            if (!M) continue;
            for (const n of names) {
                const C = M[n];
                if (typeof C !== "function") continue;
                M[n] = new Proxy(C, { construct(t, a, nt) { if (EARLY) throw rerr(`Native constructor for [${n}]`); return Reflect.construct(t, a, nt === M[n] ? t : nt); } });
            }
        }
        // 関数・getter（物そのものに付ける。prototype は内部も使うので替えない）
        const guard = (obj, cls, fns, getters) => {
            if (!obj) return;
            for (const k of fns) {
                const f = obj[k];
                if (typeof f !== "function") continue;
                Object.defineProperty(obj, k, { value: function (...a) { if (EARLY) throw rerr(`Native function [${cls}::${k}]`); return f.apply(this, a); }, writable: true, configurable: true });
            }
            for (const k of getters) {
                let p = obj, d;
                while (p && !(d = Object.getOwnPropertyDescriptor(p, k))) p = Object.getPrototypeOf(p);
                if (!d) continue;
                Object.defineProperty(obj, k, {
                    get() { if (EARLY) throw rerr(`Native property getter [${cls}::${k}]`); return d.get ? d.get.call(this) : d.value; },
                    set: d.set ? function (v) { d.set.call(this, v); } : undefined,
                    configurable: true,
                });
            }
        };
        guard(world, "World",
            ["clearDynamicProperties", "getAbsoluteTime", "getAimAssist", "getAllPlayers", "getClock", "getDay", "getDefaultSpawnLocation", "getDifficulty", "getDimension",
                "getDynamicProperty", "getDynamicPropertyIds", "getDynamicPropertyTotalByteCount", "getEntity", "getLootTableManager", "getMoonPhase", "getPlayers", "getTimeOfDay",
                "playMusic", "queueMusic", "sendMessage", "setAbsoluteTime", "setDefaultSpawnLocation", "setDifficulty", "setDynamicProperties", "setDynamicProperty", "setTimeOfDay", "stopMusic"],
            ["gameRules", "isHardcore", "primitiveShapesManager", "scoreboard", "soundDefinitionRegistry", "structureManager", "tickingAreaManager"]);
        guard(system, "System", ["sendScriptEvent"], []);
        guard(mods[UI]?.uiManager, "UIManager", ["closeAllForms"], []);
    }
