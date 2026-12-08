// ScriptAPI の JS 側の一部（99-karo.js）。karo だけのイベント（BDS に無い）。99-hooks.js・99-world1-ev.js の後ろ。
// 入口は globalThis.karo（BDS には無いので、アドオンは `globalThis.karo` の有無で karo か見分ける）。world.afterEvents には足さない。
// Rust: src/script/kevents.rs（番号・購読・毎 tick の比べ）。一覧は docs/karo-events.md、型は docs/karo-events.d.ts。
// 足すときは kevents.rs の kev! に 1 行・ここの K_EVENTS に組み立てを 1 つ（before で欄を書き換えさせるなら K_WB にも）。
    {
        const KA = {}, KB = {};
        for (const key of N.k_names()) {
            const i = key.indexOf(".");
            const owner = key.slice(0, i), n = key.slice(i + 1);
            (owner === "KaroBeforeEvents" ? KB : KA)[n] = new Signal(owner, n);
        }
        const INPUTS = N.k_inputs();
        const SLOTS = ["Head", "Chest", "Legs", "Feet", "Offhand"];
        const DIG = { Start: "Start", Abort: "Abort", Stop: "Stop", Continue: "Continue" };
        const vec2 = (a) => ({ x: a?.[0] ?? 0, y: a?.[1] ?? 0 });
        const mode = (m) => INPUT_MODES[m] ?? "KeyboardAndMouse";
        // Rust の JSON → イベント（E_・B_・I_ は 99-hooks.js）
        const fishEv = (a) => ({ player: pl(a), hook: E_(a.hook), dimension: dims[a.d] ?? dims[0], location: { x: a.l[0], y: a.l[1], z: a.l[2] } });
        const fishCatchEv = (a) => Object.assign(fishEv(a), { itemStack: I_(a.item), hookedEntity: E_(a.hooked), lootTable: a.table ?? undefined, experience: a.xp });
        const K_EVENTS = {
            // ---- 体の状態（変わった時だけ）。a.f は欄の名前（isSneaking など）----
            "KaroAfterEvents.playerSneak": (a) => ({ player: pl(a), isSneaking: !!a.on }),
            "KaroAfterEvents.playerSprint": (a) => ({ player: pl(a), isSprinting: !!a.on }),
            "KaroAfterEvents.playerSwim": (a) => ({ player: pl(a), isSwimming: !!a.on }),
            "KaroAfterEvents.playerGlide": (a) => ({ player: pl(a), isGliding: !!a.on }),
            "KaroBeforeEvents.playerGlide": (a) => ({ player: pl(a) }),
            "KaroAfterEvents.playerFly": (a) => ({ player: pl(a), isFlying: !!a.on }),
            "KaroAfterEvents.playerShield": (a) => ({ player: pl(a), isBlocking: !!a.on }),
            "KaroAfterEvents.playerJump": (a) => ({ player: pl(a) }),
            "KaroAfterEvents.playerFallStart": (a) => ({ player: pl(a) }),
            "KaroAfterEvents.playerLand": (a) => { const b = B_(a.block); return { player: pl(a), fallDistance: a.fall, block: b, dimension: b?.dimension, wasGliding: !!a.gliding }; },
            "KaroAfterEvents.playerHeldItemChange": (a) => ({ player: pl(a), slot: a.slot, previousSlot: a.prevSlot, beforeItemStack: I_(a.before), itemStack: I_(a.item) }),
            "KaroAfterEvents.playerEquipmentChange": (a) => ({ player: pl(a), slot: a.slot, beforeItemStack: I_(a.before), itemStack: I_(a.item) }),
            "KaroAfterEvents.entityMount": (a) => ({ rider: E_(a.rider), mount: E_(a.mount) }),
            "KaroBeforeEvents.entityMount": (a) => ({ rider: E_(a.rider), mount: E_(a.mount) }),
            "KaroAfterEvents.entityDismount": (a) => ({ rider: E_(a.rider), mount: E_(a.mount) }),
            "KaroAfterEvents.playerXpChange": (a) => ({ player: pl(a), previousXp: a.prevXp, xp: a.xp, previousLevel: a.prevLevel, level: a.level }),
            "KaroAfterEvents.playerFoodChange": (a) => ({ player: pl(a), previousFood: a.prev, food: a.food, saturation: a.saturation }),
            "KaroAfterEvents.playerChunkChange": (a) => ({ player: pl(a), dimension: dims[a.dim] ?? dims[0], previousDimension: dims[a.fromDim] ?? dims[0], from: { x: a.from[0], z: a.from[1] }, to: { x: a.to[0], z: a.to[1] } }),
            "KaroAfterEvents.playerBlockEnter": (a) => { const b = B_(a.block); return { player: pl(a), block: b, dimension: b?.dimension, previousTypeId: a.prevType }; },
            "KaroAfterEvents.playerPingChange": (a) => ({ player: pl(a), previousPing: a.prev ?? undefined, ping: a.ping }),
            // ---- 範囲・近く ----
            "KaroAfterEvents.regionEnter": (a) => ({ player: pl(a), regionId: a.id, dimension: dims[a.dim] ?? dims[0] }),
            "KaroBeforeEvents.regionEnter": (a) => ({ player: pl(a), regionId: a.id, dimension: dims[a.dim] ?? dims[0] }),
            "KaroAfterEvents.regionLeave": (a) => ({ player: pl(a), regionId: a.id, dimension: dims[a.dim] ?? dims[0] }),
            "KaroAfterEvents.entityNear": (a) => ({ player: pl(a), entity: E_(a.e), watchId: a.id, distance: a.dist }),
            "KaroAfterEvents.entityFar": (a) => ({ player: pl(a), entity: E_(a.e), watchId: a.id }),
            // ---- 入力 ----
            "KaroAfterEvents.playerInput": (a) => ({ player: pl(a), pressed: a.pressed, released: a.released, held: a.held, moveVector: vec2(a.mv), inputMode: mode(a.mode) }),
            "KaroAfterEvents.playerMoveVector": (a) => ({ player: pl(a), previousMoveVector: vec2(a.prev), moveVector: vec2(a.mv) }),
            "KaroAfterEvents.playerBlockDig": (a) => { const b = B_(a.block); return { player: pl(a), block: b, dimension: b?.dimension, blockFace: FACES[a.face] ?? "Up", action: DIG[a.action] ?? a.action }; },
            // ---- サーバー ----
            "KaroAfterEvents.tickEnd": (a) => ({ currentTick: a.tick, durationMs: a.ms, tps: a.tps }),
            // ---- ほかの担当（性能: 畑・コマンド: 額縁・戦い: 釣り）。組み立ては各担当がここに足す ----
            "KaroBeforeEvents.farmlandTrample": (a) => { const b = B_(a.block); return { entity: E_(a.entity), block: b, dimension: b?.dimension, fallDistance: a.fall }; },
            // 釣り（戦い。src/game/mobs/fishing.rs の script_*）: 浮きは hook、location は浮きの位置
            "KaroAfterEvents.fishCast": (a) => fishEv(a),
            "KaroAfterEvents.fishBite": (a) => fishEv(a),
            "KaroBeforeEvents.fishCatch": (a) => fishCatchEv(a),
            "KaroAfterEvents.fishCatch": (a) => fishCatchEv(a),
        };
        // before で書き換えてよい欄（ev → Rust へ返す JSON a）。cancel はどれも共通
        const K_WB = {
            // 釣り: 獲れる物（undefined で物なし）と経験値
            "KaroBeforeEvents.fishCatch": (ev, a) => {
                a.item = ev.itemStack instanceof ItemStack ? JSON.parse(ev.itemStack._to()) : null;
                if (typeof ev.experience === "number" && isFinite(ev.experience)) a.xp = Math.max(0, Math.floor(ev.experience));
            },
        };
        // subscribe の 2 つ目（options）で絞るもの
        const K_FILTERS = {
            // { buttons: ["JumpDown", ...] }: そのどれかが押された・離された時だけ
            "KaroAfterEvents.playerInput": (ev) => (o) => !o?.buttons || o.buttons.some((b) => ev.pressed.includes(b) || ev.released.includes(b)),
            // { regionIds: [...] }
            "KaroAfterEvents.regionEnter": (ev) => (o) => !o?.regionIds || o.regionIds.includes(ev.regionId),
            "KaroBeforeEvents.regionEnter": (ev) => (o) => !o?.regionIds || o.regionIds.includes(ev.regionId),
            "KaroAfterEvents.regionLeave": (ev) => (o) => !o?.regionIds || o.regionIds.includes(ev.regionId),
            // { watchIds: [...] }
            "KaroAfterEvents.entityNear": (ev) => (o) => !o?.watchIds || o.watchIds.includes(ev.watchId),
            "KaroAfterEvents.entityFar": (ev) => (o) => !o?.watchIds || o.watchIds.includes(ev.watchId),
            // { minFallDistance }
            "KaroAfterEvents.playerLand": (ev) => (o) => !(ev.fallDistance < (o?.minFallDistance ?? 0)),
            // { slots: ["Head", ...] }
            "KaroAfterEvents.playerEquipmentChange": (ev) => (o) => !o?.slots || o.slots.includes(ev.slot),
        };
        // 購読が全部外れたら Rust に知らせる（費用を 0 に戻す）・playerInput の buttons は Rust でも絞る
        const pushOpts = () => {
            const subs = KA.playerInput._subs;
            const all = subs.length === 0 || subs.some((s) => !s.opts?.buttons);
            N.k_opts(JSON.stringify({ inputButtons: all ? [] : [...new Set(subs.flatMap((s) => s.opts.buttons))] }));
        };
        {
            const sub0 = Signal.prototype.subscribe, unsub0 = Signal.prototype.unsubscribe;
            Signal.prototype.subscribe = function (cb, opts) {
                const r = sub0.call(this, cb, opts);
                if (this._key === "KaroAfterEvents.playerInput") {
                    for (const b of opts?.buttons ?? []) if (!INPUTS.includes(b)) console.warn(`[karo] playerInput: 知らないボタン ${b}`);
                    pushOpts();
                }
                return r;
            };
            Signal.prototype.unsubscribe = function (cb) {
                const r = unsub0.call(this, cb);
                if (this._key.startsWith("Karo") && this._subs.length === 0) N.k_unsub(this._key);
                if (this._key === "KaroAfterEvents.playerInput") pushOpts();
                return r;
            };
        }
        const emit0 = g.__karo_emit;
        g.__karo_emit = function (name, json) {
            if (!name.startsWith("KaroAfterEvents.")) return emit0(name, json);
            const sig = KA[name.slice(16)], mk = K_EVENTS[name];
            if (!sig || !sig._subs.length || !mk) return 0;
            const ev = mk(JSON.parse(json));
            sig._fire(ev, K_FILTERS[name]?.(ev));
            return 0;
        };
        const before0 = g.__karo_before;
        g.__karo_before = function (name, json) {
            if (!name.startsWith("KaroBeforeEvents.")) return before0(name, json);
            const sig = KB[name.slice(17)], mk = K_EVENTS[name];
            if (!sig || !sig._subs.length || !mk) return "";
            const a = JSON.parse(json);
            const ev = mk(a);
            ev.cancel = !!a.cancel;
            roDepth++;
            try { sig._fire(ev, K_FILTERS[name]?.(ev)); } finally { roDepth--; }
            a.cancel = !!ev.cancel;
            K_WB[name]?.(ev, a);
            return JSON.stringify(a);
        };
        // ---- 範囲（karo.regions）: 登録した箱・球・円柱に入った・出た（regionEnter・regionLeave）----
        const dimOf = (d) => { const i = typeof d === "number" ? d : dimIndex(typeof d === "string" ? d : d?.id ?? "minecraft:overworld"); if (i < 0) throw new KaroError(`Dimension '${d?.id ?? d}' is invalid.`); return i; };
        const xyz = (v, what) => { if (!v || ![v.x, v.y, v.z].every(Number.isFinite)) throw new TypeError(`${what} は {x, y, z}`); return { x: +v.x, y: +v.y, z: +v.z }; };
        const regions = Object.freeze({
            // add(id, { dimension, min, max }) か add(id, { dimension, center, radius, height? })（height があれば円柱: center.y から上へ）
            add(id, o) {
                id = String(id);
                const j = { dimension: dimOf(o?.dimension ?? 0) };
                if (o?.min || o?.max) { j.min = xyz(o.min, "min"); j.max = xyz(o.max, "max"); }
                else { j.center = xyz(o?.center, "center"); j.radius = +o.radius; if (o.height !== undefined) j.height = +o.height; }
                const err = N.k_region_set(id, JSON.stringify(j));
                if (err) throw new TypeError(`karo.regions.add: ${err}`);
                return id;
            },
            remove(id) { return N.k_region_del(String(id)); },
            has(id) { return N.k_region_ids().includes(String(id)); },
            getIds() { return N.k_region_ids(); },
            clear() { for (const id of N.k_region_ids()) N.k_region_del(id); },
            // 点が入っている範囲の id
            getRegionsAt(dimension, l) { const p = xyz(l, "location"); return N.k_region_at(dimOf(dimension), p.x, p.y, p.z); },
            // その人が今いる範囲の id（regionEnter を購読しているときの写し）
            getPlayerRegions(player) { return N.k_region_of(String(player._r())); },
        });
        // ---- 近く（karo.nearby）: 登録した種類のエンティティがプレイヤーの半径に入った・出た（entityNear・entityFar）----
        const nearIds = new Set();
        const nearby = Object.freeze({
            // add(id, { types: ["minecraft:zombie", "minecraft:player"], radius, leaveRadius? })。leaveRadius の既定は radius + 1
            add(id, o) {
                id = String(id);
                const err = N.k_near_set(id, JSON.stringify({ types: [...(o?.types ?? [])].map(String), radius: +o?.radius, leaveRadius: o?.leaveRadius === undefined ? undefined : +o.leaveRadius }));
                if (err) throw new TypeError(`karo.nearby.add: ${err}`);
                nearIds.add(id);
                return id;
            },
            remove(id) { nearIds.delete(String(id)); return N.k_near_del(String(id)); },
            getIds() { return [...nearIds]; },
        });
        g.karo = Object.freeze({
            isKaro: true,
            version: 1,
            afterEvents: Object.freeze(KA),
            beforeEvents: Object.freeze(KB),
            regions,
            nearby,
            // playerInput の pressed・released に入る名前（InputData の印。Java は届く分だけ）
            inputButtons: Object.freeze([...INPUTS]),
        });
    }
