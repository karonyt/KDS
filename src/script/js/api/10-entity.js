// ScriptAPI の JS 側の一部（10-entity.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // 読むだけの関数（before の中でも呼べるよう、99-hooks.js が書く関数を包む前のものを取っておく）
    const NR = {};
    for (const k of ["ecomp_def", "egroups", "einfo2", "eprop", "eprop_names", "phud", "etype_ok", "etype_all", "effect_ok", "effect_all"]) NR[k] = N[k];
    // ---- エンティティ ----
    const entCache = new Map();
    function entityOf(id, kind) {
        if (id === undefined || id === null) return undefined;
        id = String(id);
        let e = entCache.get(id);
        if (!e) {
            e = kind === "player" ? new Player(id) : new Entity(id);
            entCache.set(id, e);
        }
        return e;
    }
    const playerOf = (id) => entityOf(id, "player");

    // 速く読む印の番号（host/entity.rs の flag）。rid と番号だけを Rust へ渡し、数が返る（割り当てなし）
    const F = { ground: 0, water: 1, glide: 2, climb: 3, swim: 4, sneak: 5, sprint: 6, fly: 7, fall: 8, sleep: 9, fire: 10, hp: 11, hpmax: 12,
        level: 13, xptotal: 14, xpnow: 15, xpnext: 16, food: 17, dim: 18, ride: 19, slot: 20, baby: 21, tamed: 22, mx: 23, my: 24, jump: 25, speed: 26,
        variant: 27, mark: 28, ridden: 29, os: 30, locks: 31, sheared: 32, saddled: 33, chested: 34, color: 35, captain: 36, ignited: 37, fireticks: 38,
        scale: 39, skin: 40, sat: 41, exh: 42, speedset: 43, jumpbtn: 44, sneakbtn: 45, inmode: 46, charged: 47 };
    const effName = (t) => { const n = typeof t === "string" ? t : (t?.getName?.() ?? t?.id ?? String(t)); return n.replace(/^minecraft:/, ""); };
    const EFFECT_EN = { speed: "Speed", slowness: "Slowness", haste: "Haste", mining_fatigue: "Mining Fatigue", strength: "Strength", instant_health: "Instant Health", instant_damage: "Instant Damage", jump_boost: "Jump Boost", nausea: "Nausea", regeneration: "Regeneration", resistance: "Resistance", fire_resistance: "Fire Resistance", water_breathing: "Water Breathing", invisibility: "Invisibility", blindness: "Blindness", night_vision: "Night Vision", hunger: "Hunger", weakness: "Weakness", poison: "Poison", wither: "Wither", health_boost: "Health Boost", absorption: "Absorption", saturation: "Saturation", levitation: "Levitation", fatal_poison: "Fatal Poison", conduit_power: "Conduit Power", slow_falling: "Slow Falling", bad_omen: "Bad Omen", village_hero: "Hero of the Village", darkness: "Darkness", trial_omen: "Trial Omen", wind_charged: "Wind Charged", weaving: "Weaving", oozing: "Oozing", infested: "Infested", raid_omen: "Raid Omen" };
    const ROMAN = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    class Effect {
        constructor(e, t, amp, dur) { this._e = e; this._t = t; this._a = amp; this._d = dur; }
        // BDS 1.26.66: typeId は minecraft: 付き、displayName は英語の名前と強さ（speed 強さ 2 → "Speed III"。12/8 ent2-probe）
        get typeId() { return "minecraft:" + this._t; }
        get amplifier() { return this._a; }
        get duration() { return this._d; }
        get displayName() {
            const base = EFFECT_EN[this._t] ?? this._t.replace(/(^|_)(.)/g, (_, s, c) => (s ? " " : "") + c.toUpperCase());
            // 強さ 0 は数字なし（推測: BDS で撮ったのは 2 だけ）
            return this._a > 0 ? `${base} ${ROMAN[this._a + 1] ?? this._a + 1}` : base;
        }
        get isValid() { return this._e.isValid && this._e.getEffect(this._t) !== undefined; }
    }

    const ENT_PROPS = new Map();
    // 速い道（host/fast.rs）: rid で 1 回だけ Rust を呼ぶ。数は共有の Float64Array に書かれる。読めなければ前の道へ
    // （古い本体で JS だけ差し替えて試すときは N.fbuf が無いので、速い道を使わない）
    const FAST = N.fbuf !== undefined, FB = FAST ? new Float64Array(N.fbuf) : null;
    class Entity {
        constructor(id) { Object.defineProperty(this, "_id", { value: String(id) }); }
        get id() { return this._id; }
        // 生きているか: 覚えた runtime id の次元（印 18）が読めれば生きている（文字の id で探し直さない）
        get isValid() {
            let r = this._rc;
            if (r !== undefined) { const v = N.ef(r, 18); if (v === v) return true; this._rc = undefined; }
            r = N.erid(this._id);
            if (r < 0) return false;
            this._rc = r;
            return true;
        }
        // BDS 1.26.66 の文: 関数は "Failed to call function 'hasTag' due to …"、読みは "Failed to get property 'location' due to …"
        _need(fn, prop) {
            // 速い道: 覚えた rid の次元が読めれば生きている（isValid の getter を通さない。ほとんどの関数が最初に呼ぶ）
            const r = this._rc;
            if (r !== undefined) { const v = N.ef(r, 18); if (v === v) return; }
            if (this.isValid) return;
            const m = fn ? `Failed to ${prop ? "get property" : "call function"} '${fn}' due to Entity being invalid (has the Entity been removed?).` : `Failed to call function on invalid entity (${this._id})`;
            throw new InvalidEntityError(m, { id: this._id, type: this._tc ?? this._snap?.t ?? "" });
        }
        // runtime id（一度聞いたら覚える）
        _r() { let r = this._rc; if (r === undefined) { r = N.erid(this._id); if (r < 0) return -1; this._rc = r; } return r; }
        _f(code) { let v = N.ef(this._r(), code); if (v !== v) { this._rc = undefined; v = N.ef(this._r(), code); if (v !== v) invalid(this.constructor.name); } return v; }
        _b(code) { return this._f(code) === 1; }
        // 種類は変わらないので一度聞いたら覚える
        get typeId() { let t = this._tc; if (t === undefined) { t = N.eget(this._id, "type"); if (t === undefined) return this._snap?.t ?? "minecraft:unknown"; this._tc = t; } return t; }
        get location() {
            const r = this._rc;
            if (FAST && r !== undefined && N.eloc(r) === 1) return { z: FB[2], y: FB[1], x: FB[0] };
            if (this._snap && !this.isValid) return v3(this._snap.l); this._need("location", true); return v3(N.eget(this._id, "loc"));
        }
        // 速い道: 覚えた rid の次元（ef の 18。isValid と同じ読み）が読めれば、それを返す（前は isValid と eget の 2 回）
        get dimension() {
            const r = this._rc;
            if (r !== undefined) { const d = N.ef(r, 18); if (d === d) return dims[d]; }
            if (this._snap && !this.isValid) return dims[this._snap.d ?? 0]; this._need(); return dims[N.eget(this._id, "dim") ?? 0];
        }
        get nameTag() { return N.eget(this._id, "nametag") ?? this._snap?.n ?? ""; }
        set nameTag(v) { N.eset(this._id, "nametag", String(v ?? "")); }
        get localizationKey() { return `entity.${this.typeId.replace(/^minecraft:/, "")}.name`; }
        get isOnGround() { return this._b(F.ground); }
        get isInWater() { return this._b(F.water); }
        get isClimbing() { return this._b(F.climb); }
        get isFalling() { return this._b(F.fall); }
        get isSleeping() { return this._b(F.sleep); }
        get isSneaking() { return this._b(F.sneak); }
        set isSneaking(v) { this._need(); if (this.typeId === "minecraft:player") N.eset2(this._r(), "sneak", v ? 1 : 0, ""); }
        get isSprinting() { return this._b(F.sprint); }
        get isSwimming() { return this._b(F.swim); }
        get target() { const j = NR.einfo2(this._r(), "target"); return j ? playerOf(JSON.parse(j)) : undefined; }
        // 名札の見え方（BDS の beta。値を覚えるだけで、まだクライアントへは送らない）
        get nameplateDepthTested() { return this._npd ?? false; }
        set nameplateDepthTested(v) { this._need(); this._npd = !!v; }
        get nameplateRenderDistance() { return this._npr ?? 64; }
        set nameplateRenderDistance(v) { this._need(); this._npr = +v; }
        get scoreboardIdentity() { const n = this.typeId === "minecraft:player" ? this.name : "#" + this._id; return N.sb("known", "", n, 0) ? new ScoreboardIdentity(n) : undefined; } // 点が 1 つも無ければ undefined（BDS）
        addItem(it) {
            this._need();
            if (this.typeId === "minecraft:player") return new Container(0, this._id).addItem(it);
            // 乗り物・馬の持ち物へ。持ち物の無いモブは BDS と同じ例外
            if (N.c_size(7, this._id) < 0) throw new InvalidEntityComponentError("Attempting to access invalid entity component minecraft:inventory.");
            return new Container(7, this._id).addItem(it);
        }
        getAllBlocksStandingOn(o) {
            this._need();
            const l = this.location, w = this.typeId === "minecraft:player" ? 0.3 : 0.4, y = Math.floor(l.y - 0.01);
            const out = [], seen = new Set();
            for (const dx of [-w, w]) for (const dz of [-w, w]) {
                const x = Math.floor(l.x + dx), z = Math.floor(l.z + dz), k = x + "," + z;
                if (seen.has(k)) continue;
                seen.add(k);
                const b = this.dimension.getBlock({ x, y, z });
                if (!b || b.isAir) continue;
                if (o?.ignoreTypes?.includes?.(b.typeId)) continue;
                out.push(b);
            }
            return out;
        }
        // BDS は { y, x } の順
        getRotation() { this._need(); const r = N.eget(this._id, "rot"); return { y: r[1], x: r[0] }; }
        setRotation(r) { this._need(); N.eset(this._id, "rot", [r.x, ((((r.y + 180) % 360) + 360) % 360) - 180]); } // y は -180〜180 に丸める（BDS 1.26.70.3: 200 → -160・540 → -180）
        lookAt(t) {
            const h = this.getHeadLocation();
            const dx = t.x - h.x, dy = t.y - h.y, dz = t.z - h.z;
            this.setRotation({ x: (-Math.atan2(dy, Math.hypot(dx, dz)) * 180) / Math.PI, y: (Math.atan2(-dx, dz) * 180) / Math.PI });
        }
        getHeadLocation() { this._need(); return v3(N.eget(this._id, "head")); }
        getViewDirection() {
            const r = this.getRotation();
            const p = (r.x * Math.PI) / 180, y = (r.y * Math.PI) / 180;
            return { z: Math.cos(y) * Math.cos(p), y: -Math.sin(p), x: -Math.sin(y) * Math.cos(p) };
        }
        getVelocity() { const v = N.evel(this._r()); return { z: v[2], y: v[1], x: v[0] }; }
        clearVelocity() { this._need(); N.impulse(this._r(), 0, 0, 0, false); }
        applyImpulse(v) {
            this._need();
            // BDS 1.26.66 はプレイヤーにも投げない（12/8 tt-probe。速さはクライアントが持つので、動きとして送る。Earth のシャドウパール・Karontoon のジェットパック）
            N.impulse(this._r(), +v.x || 0, +v.y || 0, +v.z || 0, true);
        }
        applyKnockback(h, vy) {
            this._need();
            // 2.x: (VectorXZ, 縦)。1.x: (dirX, dirZ, 横の強さ, 縦)
            let x, z, y;
            if (typeof h === "object") { x = +h.x || 0; z = +h.z || 0; y = +vy || 0; }
            else { const [dx, dz, hs, v] = arguments; x = dx * hs; z = dz * hs; y = +v || 0; }
            // 落ちている物・飛び道具には効かない（BDS は UnsupportedFunctionalityError を投げる。アドオンを止めないよう KDS は投げない）
            N.knock(this._r(), x, z, y);
        }
        applyDamage(amount, o) {
            this._need();
            const by = o?.damagingEntity ?? o?.damagingProjectile;
            // cause:"projectile" を damagingProjectile なしで渡しても投げない（KDS はわざと通す）。
            // ハンターHP（karoearth hunter/health.ts の enqueueHunterHit）は矢の傷を取り消してから cause と damagingEntity だけで当て直すので、投げると矢の傷が 0 になる
            const cause = o?.cause ?? (o?.damagingProjectile ? "projectile" : by ? "entityAttack" : "none");
            return N.edmg(this._r(), +amount || 0, String(cause), by ? by.id : "") === true;
        }
        setOnFire(sec) { this._need(); sec = Math.trunc(+sec || 0); if (sec < 1) return false; N.eset2(this._r(), "onfire", sec * 20, ""); return true; } // 秒は切り捨て・1 未満は何もせず false（BDS）
        extinguishFire() { this._need(); const was = this._b(F.fire); N.eset2(this._r(), "onfire", 0, ""); return was; }
        getEffect(t) {
            const n = effName(t);
            for (const [name, amp, dur] of JSON.parse(N.effects(this._r()))) if (name === n) return new Effect(this, name, amp, dur);
            return undefined;
        }
        getEffects() { return JSON.parse(N.effects(this._r())).map(([n, a, d]) => new Effect(this, n, a, d)); }
        addEffect(t, duration, o) {
            this._need();
            const n = effName(t);
            // BDS 1.26.66 と同じ検査・文
            if (!NR.effect_ok(n)) throw ierr("InvalidArgumentError", "Invalid type passed to argument [0]. Expected type: effectType");
            const d = duration | 0;
            if (!(d >= 1 && d <= 20000000)) throw argOut(1, duration, 1, 20000000);
            const amp = o?.amplifier ?? 0;
            if (!(amp >= 0 && amp <= 255)) throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [2]: amplifier, Value: ${amp}, Argument bounds: [0, 255]`);
            // 弱い・短い付け直しは今の効果を返す。beforeEvents.effectAdd で長さを変えたらその長さ（BDS 1.26.70.3）
            const ok = N.effect(this._r(), n, d, amp, o?.showParticles ?? true);
            return this.getEffect(n) ?? (ok ? new Effect(this, n, amp, d) : undefined);
        }
        removeEffect(t) { this._need(); return N.effect(this._r(), effName(t), -2, 0, false) === true; }
        getBlockFromViewDirection(o) {
            this._need();
            // Dimension.getBlockFromRay と同じ当て方（BDS 1.26.70.3 で測った: 当たった所はブロックの形の上。草・松明と maxDistance の扱いは 40-dimension.js の注記）。
            // 前は 0.05 マスずつ進んで升だけを見ていた
            return this.dimension.getBlockFromRay(this.getHeadLocation(), this.getViewDirection(), o);
        }
        getEntitiesFromViewDirection(o) {
            this._need();
            // 光線の当て方は Dimension.getEntitiesFromRay と共通（40-dimension.js の entityRay。ブロックで止まる・実の箱。sapi1）
            if (typeof entityRay === "function") return entityRay(this.dimension, this.getHeadLocation(), this.getViewDirection(), { ...(o ?? {}), exclude: this });
            const max = o?.maxDistance ?? 64;
            const h = this.getHeadLocation(), d = this.getViewDirection();
            const out = [];
            for (const e of queryEntities(N.eget(this._id, "dim") ?? 0, { ...(o ?? {}), location: h, maxDistance: max + 2 })) {
                if (e._id === this._id) continue;
                const { x, y, z } = e.location;
                const hw = e.typeId === "minecraft:player" ? 0.3 : 0.4, ht = e.typeId === "minecraft:player" ? 1.8 : 1.6;
                // 箱との交わり（スラブ法。大きさは人とその他の 2 通りだけ）
                let t0 = 0, t1 = max, ok = true;
                for (const [o0, dd, lo, hi] of [[h.x, d.x, x - hw, x + hw], [h.y, d.y, y, y + ht], [h.z, d.z, z - hw, z + hw]]) {
                    if (Math.abs(dd) < 1e-9) { if (o0 < lo || o0 > hi) { ok = false; break; } continue; }
                    let a = (lo - o0) / dd, b = (hi - o0) / dd;
                    if (a > b) [a, b] = [b, a];
                    t0 = Math.max(t0, a); t1 = Math.min(t1, b);
                    if (t0 > t1) { ok = false; break; }
                }
                if (ok) out.push({ entity: e, distance: t0 });
            }
            return out.sort((a, b) => a.distance - b.distance);
        }
        getAABB() { // 当たり箱の真ん中と、真ん中から端まで（前はどのモブも 0.4×0.9 と答えていた。BDS 1.26.70.3 で 113 種を比べた 12/22）
            const l = this.location; let sz; try { sz = JSON.parse(N.einfo(this._r(), "size")); } catch {}
            const [w, h] = sz ?? [0.6, 1.8]; return { center: { x: l.x, y: l.y + h / 2, z: l.z }, extent: { x: w / 2, y: h / 2, z: w / 2 } }; }
        getBlockStandingOn() { const l = this.location; return this.dimension.getBlock({ x: Math.floor(l.x), y: Math.floor(l.y - 0.01), z: Math.floor(l.z) }); }
        hasTag(t) {
            const r = this._rc;
            if (FAST && r !== undefined) { const v = N.htag(r, String(t)); if (v >= 0) return v === 1; }
            if (this._snap?.g && !this.isValid) return this._snap.g.includes(String(t)); // 消えた後の写し（entityDie の deadEntity など。BDS は読める）
            this._need("hasTag"); return N.tag(this._id, 0, String(t)) === true;
        }
        // BDS 1.26.66: 255 字を超える名前は投げる
        addTag(t) { this._need("addTag"); t = String(t); if (t.length > 255) throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [0]: tag length, Value: ${t.length}, Argument max: 255`); return N.tag(this._id, 1, t) === true; }
        removeTag(t) { this._need("removeTag"); return N.tag(this._id, 2, String(t)) === true; }
        getTags() {
            const r = this._rc;
            if (FAST && r !== undefined) { const l = N.etags(r); if (l !== null && l !== undefined) return l; }
            if (this._snap?.g && !this.isValid) return [...this._snap.g];
            this._need("getTags"); return JSON.parse(N.eget(this._id, "tags") ?? "[]");
        }
        getDynamicProperty(k) { return dpGet(this._id, k); }
        setDynamicProperty(k, v) { dpSet(this._id, k, v); }
        setDynamicProperties(o) { dpAll(o); for (const [k, v] of Object.entries(o)) dpSet(this._id, k, v); }
        getDynamicPropertyIds() { return N.dp_keys(this._id); }
        getDynamicPropertyTotalByteCount() { return N.dp_bytes(this._id); }
        clearDynamicProperties() { N.dp_clear(this._id); }
        runCommand(cmd) { this._need(); const r = N.cmd(this._id, -1, String(cmd)); return { successCount: r }; }
        teleport(loc, opts) {
            this._need();
            // 有限でない・世界の外（横 3000 万・高さ ±2 万）の行き先は断る（12/13 Earth: [-2147483648…] へ移してクライアントが落ちた）。
            // BDS の例外の種類・文は確かめていない
            if (![loc?.x, loc?.y, loc?.z].every(Number.isFinite)) throw new TypeError(`teleport: location is not finite: ${loc?.x}, ${loc?.y}, ${loc?.z}`);
            if (Math.abs(loc.x) > 3e7 || Math.abs(loc.z) > 3e7 || Math.abs(loc.y) > 2e4) {
                const C = EXPORT[S]?.LocationOutOfWorldBoundariesError ?? Error;
                throw new C(`Location is outside of the world boundaries: ${loc.x}, ${loc.y}, ${loc.z}`);
            }
            const d = opts?.dimension ? dimIndex(opts.dimension.id) : -1;
            let rot = null;
            if (opts?.rotation) rot = [opts.rotation.x, opts.rotation.y];
            else if (opts?.facingLocation) {
                const dx = opts.facingLocation.x - loc.x, dy = opts.facingLocation.y - loc.y, dz = opts.facingLocation.z - loc.z;
                rot = [(-Math.atan2(dy, Math.hypot(dx, dz)) * 180) / Math.PI, (Math.atan2(-dx, dz) * 180) / Math.PI];
            }
            N.tp(this._id, loc.x, loc.y, loc.z, d, rot ? rot[1] : NaN, rot ? rot[0] : NaN);
            if (opts?.keepVelocity === false && this.typeId !== "minecraft:player") N.impulse(this._r(), 0, 0, 0, false);
        }
        // BDS 1.26.66（12/8 tt-probe）: プレイヤーはどこへでも移して true（読み込んでいない所・別の次元・石の中も）。
        // ほかは、行き先のチャンクが読み込まれていなければ false。checkForBlocks: true なら、行き先で体の箱が固いブロックと重なると false（既定は見ない）
        tryTeleport(loc, opts) {
            this._need();
            if (this.typeId === "minecraft:player") { this.teleport(loc, opts); return true; }
            const dim = opts?.dimension ?? this.dimension;
            // 行き先のチャンクが読み込まれていなければ false（BDS 1.26.66 tt-probe: 豚を人のいないネザーへ → false）
            if (!dim.isChunkLoaded(loc) || !dim.getBlock({ x: Math.floor(loc.x), y: Math.floor(loc.y), z: Math.floor(loc.z) })) return false;
            if (opts?.checkForBlocks) {
                const sz = (() => { try { const j = N.einfo?.(this._r(), "size"); if (j) return JSON.parse(j); } catch {} return [0.9, 0.9]; })();
                const hw = sz[0] / 2 - 1e-4, ht = sz[1] - 1e-4;
                for (let x = Math.floor(loc.x - hw); x <= Math.floor(loc.x + hw); x++)
                    for (let y = Math.floor(loc.y); y <= Math.floor(loc.y + ht); y++)
                        for (let z = Math.floor(loc.z - hw); z <= Math.floor(loc.z + hw); z++) {
                            const b = dim.getBlock({ x, y, z });
                            if (b?.isSolid) return false;
                        }
            }
            this.teleport(loc, opts);
            return true;
        }
        kill() { this._need(); return N.ekill(this._r(), 0) === true; }
        remove() { this._need(); if (this.typeId === "minecraft:player") throw new KaroError("Cannot remove a player"); N.ekill(this._r(), 1); }
        getComponent(name) {
            if (this._snap?.g && !this.isValid) { const n = String(name).replace(/^minecraft:/, ""); if (n === "health") return { typeId: "minecraft:health", entity: this, isValid: false, currentValue: this._snap.h ?? 0, defaultValue: this._snap.h ?? 0, effectiveMax: this._snap.h ?? 0, effectiveMin: 0 }; }
            this._need("getComponent"); return entComponent(this, String(name)); }
        hasComponent(name) { this._need("hasComponent"); return entComponent(this, String(name), true) !== undefined; }
        getComponents() { this._need("getComponents"); return ENT_COMP_IDS.map((n) => entComponent(this, n, true)).filter(Boolean); }
        matches(o) { return filterEntity(this, o ?? {}); }
        // エンティティのプロパティ（entity.json の properties）。独自モブはサーバーの値（client_sync ならクライアントへも）、
        // それ以外（バニラ・プレイヤー）は書いた値をこの起動の間だけ覚える
        getProperty(k) {
            k = String(k);
            const v = NR.eprop(this._r(), k);
            return v !== undefined ? v : ENT_PROPS.get(this._id)?.get(k);
        }
        setProperty(k, v) {
            this._need();
            k = String(k);
            const r = N.eprop_set(this._r(), k, v, false);
            // BDS 1.26.66 の文（12/8 ent-probe）。int に文字を入れたときも "string property" と言う
            if (r === 2) throw ierr("InvalidArgumentError", `Invalid type passed to argument [0]. Expected type: ${typeof v === "string" ? "string" : typeof v === "boolean" ? "boolean" : "number"} property`);
            if (r === 3) { const b = N.eprop_bounds(this._r(), k); throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [1]: number property, Value: ${v}, Argument bounds: [${b[0]}, ${b[1]}]`); }
            if (r === 4) throw ierr("InvalidArgumentError", `Invalid value passed to argument [0]. Property "${k}" does not exist on Entity of type "${this.typeId}".`);
            if (r === 5) throw ierr("InvalidArgumentError", "Invalid type passed to argument [1]. Expected type: enum property");
            if (r === 1) { let m = ENT_PROPS.get(this._id); if (!m) ENT_PROPS.set(this._id, (m = new Map())); m.set(k, v); }
        }
        resetProperty(k) {
            this._need();
            k = String(k);
            // 戻すのも tick の終わり。返すのは既定の値
            if (N.eprop_set(this._r(), k, undefined, true) === 0) return N.eprop_def(this._r(), k);
            const m = ENT_PROPS.get(this._id); const v = m?.get(k); m?.delete(k); return v;
        }
        triggerEvent(e) { this._need(); if (!N.eevent(this._r(), String(e)) && this.typeId === "minecraft:player") N.cmd(this._id, -1, `event entity @s ${e}`); }
        playAnimation(a, o) {
            this._need();
            // nextState・blendOutTime・stopExpression・controller を全部渡す（前は nextState だけで、stopExpression が落ちて
            // ワイヤー機動装置の fly が止まらなかった）。空は playanimation 側で BDS の既定にする
            const q = (v) => `"${String(v ?? "").replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
            N.cmd(this._id, -1, `playanimation @s ${q(a)} ${q(o?.nextState)} ${Number(o?.blendOutTime ?? 0)} ${q(o?.stopExpression)} ${q(o?.controller)}`);
        }
    }

    class Player extends Entity {
        // 名前は入っている間は変わらない。生きていれば（ef の 1 回だけで）覚えた名前を返す
        get name() {
            const r = this._rc;
            if (r !== undefined && this._nm !== undefined) { const v = N.ef(r, 18); if (v === v) return this._nm; }
            const n = N.eget(this._id, "name");
            if (n !== undefined && this._rc !== undefined) this._nm = n;
            return n ?? this._snap?.n ?? "";
        }
        get typeId() { return "minecraft:player"; }
        get selectedSlotIndex() { return this._f(F.slot); }
        set selectedSlotIndex(v) { if (!(v >= 0 && v <= 8)) throw ierr("PropertyOutOfBoundsError", `Unsupported or out of bounds value set on Property: selectedSlot, Value: ${v}, Property bounds: [0, 8]`); N.eset(this._id, "slot", v | 0); }
        get onScreenDisplay() { return new ScreenDisplay(this); }
        get camera() { return new Camera(this); }
        get inputInfo() { return new InputInfo(this); }
        get inputPermissions() { return new PlayerInputPermissions(this); }
        get commandPermissionLevel() { return N.eget(this._id, "level") ?? 0; }
        get playerPermissionLevel() { return N.eget(this._id, "perm") ?? 1; }
        get clientSystemInfo() { return { platformType: N.eget(this._id, "platform") ?? "Desktop", locale: N.eget(this._id, "locale") ?? "en_US", maxRenderDistance: 32, memoryTier: 4 }; }
        get graphicsMode() { return "Simple"; }
        get isFlying() { return this._b(F.fly); }
        get isGliding() { return this._b(F.glide); }
        get isJumping() { return this._b(F.jump); }
        get isEmoting() { return false; }
        get level() { return this._f(F.level); }
        get totalXpNeededForNextLevel() { return this._f(F.xpnext); }
        get xpEarnedAtCurrentLevel() { return this._f(F.xpnow); }
        getTotalXp() { return this._f(F.xptotal); }
        sendMessage(msg) {
            if (!this.isValid) return;
            const j = rawJson(msg);
            // BDS は文字だけでも rawtext の JSON（Text type 10）で送る（12/8 ロビー・1.26.66.1）
            N.msg(this._id, 1, j ?? JSON.stringify({ rawtext: [{ text: String(msg) }] }));
        }
        getGameMode() { return ["Survival", "Creative", "Adventure", "Spectator"][N.eget(this._id, "gamemode") ?? 0] ?? "Survival"; }
        setGameMode(m) { N.cmd(this._id, -1, `gamemode ${String(m ?? "survival").toLowerCase()} @s`); }
        playSound(id, o) {
            const l = o?.location;
            // d.ts は SoundInstance を返す（12/12）。PlaySound に Handle を付けて、あとで fade・setVolume などで動かせるようにする
            // 位置を書かないときは目の高さ（足もと +1.62）から（BDS 1.26.70.3・12/23 par/SndA: 足もとではない）
            const f = l ?? this.location, p = l ?? { x: f.x, y: f.y + 1.62, z: f.z }, d = this.dimension._i;
            return globalThis[Symbol.for("karo.mkSound")](String(id), this, undefined, { dim: d, players: [this._id] }, (h) => N.sound(d, String(id), [p.x, p.y, p.z], o?.volume ?? 1, o?.pitch ?? 1, this._id, h));
        }
        spawnParticle(id, l, molang) { N.particle(this.dimension._i, String(id), l.x, l.y, l.z, this._id, molangJson(molang)); }
        stopSound(id) { N.cmd(this._id, -1, `stopsound @s ${id}`); }
        stopAllSounds() { N.cmd(this._id, -1, "stopsound @s"); }
        // /music play と同じく、その人の位置で PlaySound（音量は 0.01〜1）。Handle を付けて SoundInstance で動かせるようにする
        playMusic(id, o) {
            const s = String(id?.soundEventId ?? id), p = this.location, d = this.dimension._i, v = Math.min(1, Math.max(0.01, o?.volume ?? 1));
            return globalThis[Symbol.for("karo.mkSound")](s, this, undefined, { dim: d, players: [this._id] }, (h) => N.sound(d, s, [p.x, p.y, p.z], v, 1, this._id, h));
        }
        queueMusic(id, o) { N.cmd(this._id, -1, `music queue ${id} ${o?.volume ?? 1} ${o?.fade ?? 0} ${o?.loop ? "loop" : "play_once"}`); }
        stopMusic() { N.cmd(this._id, -1, "music stop"); }
        getSpawnPoint() { const j = NR.einfo2(this._r(), "spawn"); if (!j) return undefined; const [x, y, z, d] = JSON.parse(j); return { dimension: dims[d] ?? dims[0], x, y, z }; }
        setSpawnPoint(p) {
            this._need();
            if (!p) { N.cmd(this._id, -1, "clearspawnpoint @s"); return; }
            // 別の次元も決められる（BDS 1.26.66 で撮った: ネザー・エンドも getSpawnPoint がその次元を返す）
            const at = `spawnpoint @s ${Math.floor(p.x)} ${Math.floor(p.y)} ${Math.floor(p.z)}`;
            // その人がほかの次元にいても、渡した次元にする（BDS 1.26.70.3 12/24: ネザーとエンドにいる人へオーバーワールドを渡すと、
            // 倒れたあとオーバーワールドで生き返る。前はオーバーワールドのときだけ、その人がいる次元になっていた）
            const did = p.dimension?.id;
            N.cmd(this._id, -1, did && dimIndex(did) !== this.dimension._i ? `execute in ${did.replace(/^minecraft:/, "")} run ${at}` : at);
        }
        eatItem(it) { this._need(); if (!N.peat(this._id, it.typeId)) throw new KaroError("Can't eat items that are *not* food"); }
        postClientMessage(id, value) { this._need(); N.psend(this._id, "scriptmsg", JSON.stringify([String(id), String(value)])); }
        getControlScheme() { return this._scheme ?? "LockedPlayerRelativeStrafe"; }
        setControlScheme(c) {
            this._need();
            const i = c === undefined ? 0 : CONTROL_SCHEMES.indexOf(c);
            if (i < 0) throw new TypeError(`Invalid control scheme '${c}'`);
            this._scheme = CONTROL_SCHEMES[i];
            N.psend(this._id, "scheme", `[${i}]`);
        }
        get locatorBar() { return (this._lb ??= new LocatorBar(this)); }
        getAimAssist() { return (this._aa ??= new PlayerAimAssist(this)); }
        // 見る人ごとのプロパティの上書き（BDS と同じく PlayerUpdateEntityOverrides をその人へだけ送る。host/entity_more.rs の epo。文言は dur-probe で撮った）
        _epo(t, k, v, mode) {
            this._need();
            k = String(k);
            const r = N.epo(this._id, String(typeof t === "string" ? t : t?._id ?? ""), k, v, mode);
            if (r === 1) throw new Error(`Property "${k}" does not exist on Entity of type "${t?.typeId}".`);
            if (r === 2 || r === 3) throw new Error(`Provided value does not match the expected type or range for property "${k}".`);
            if (r === 4) throw new Error(`Property "${k}" does not exist on Entity of type "${t?.typeId}".`); // プロパティの無い種類も同じ文（1.26.70.3）
            if (r === 5) throw new Error(`To override property "${k}", it must have client sync enabled.`);
        }
        setPropertyOverrideForEntity(t, k, v) { this._epo(t, k, v, 0); }
        removePropertyOverrideForEntity(t, k) { this._epo(t, k, undefined, 1); }
        clearPropertyOverridesForEntity(t) { this._epo(t, "", undefined, 2); }
        // チャットの名前の飾り（覚える。チャットを配るときに使う）
        get chatDisplayName() { return this._chat?.d ?? this.name; }
        set chatDisplayName(v) { this._need(); (this._chat ??= {}).d = v === undefined || v === null ? undefined : String(v); chatFmt(this); }
        get chatNamePrefix() { return this._chat?.np; }
        set chatNamePrefix(v) { this._need(); (this._chat ??= {}).np = v === undefined || v === null ? undefined : String(v); chatFmt(this); }
        get chatNameSuffix() { return this._chat?.ns; }
        set chatNameSuffix(v) { this._need(); (this._chat ??= {}).ns = v === undefined || v === null ? undefined : String(v); chatFmt(this); }
        get chatMessagePrefix() { return this._chat?.mp; }
        set chatMessagePrefix(v) { this._need(); (this._chat ??= {}).mp = v === undefined || v === null ? undefined : String(v); chatFmt(this); }
        // 経験値（BDS 1.26.70.3 で測った。Rust は survival.rs の script_*）: 小数は切り捨て・±16777216 の外は投げる。
        // resetLevel は進み具合も 0（前は /xp -<n>L で割合が残り、鯖移動の読み込み resetLevel → addLevels → addExperience(差) で、差がマイナスのときに経験値が増えた）
        _xpArg(n) { n = Math.trunc(+n); if (!(n >= -16777216 && n <= 16777216)) throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [0]. Value: ${n}, Argument bounds: [-16777216, 16777216]`); return n; }
        addLevels(n) { N.eset2(this._r(), "xp_levels", this._xpArg(n), ""); return this.level; }
        addExperience(n) { N.eset2(this._r(), "xp_add", this._xpArg(n), ""); return this.getTotalXp(); }
        resetLevel() { N.eset2(this._r(), "xp_reset", 0, ""); }
        // 使ったあとの待ち（分類ごと。サーバーの tick で数える。ClientStartItemCooldown で手の絵も）
        getItemCooldown(cat) { const e = this._cd?.get(String(cat)); return e === undefined ? 0 : Math.max(0, e - currentTick); }
        startItemCooldown(cat, ticks) {
            this._need();
            cat = String(cat); ticks = Math.max(0, ticks | 0);
            (this._cd ??= new Map()).set(cat, currentTick + ticks);
            N.psend(this._id, "cooldown", JSON.stringify([cat, ticks]));
        }
    }

    const HUD_ALL = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    const CONTROL_SCHEMES = ["LockedPlayerRelativeStrafe", "CameraRelative", "CameraRelativeStrafe", "PlayerRelative", "PlayerRelativeStrafe"];
    // EasingType（"InOutQuad"）→ クライアントの名前（"in_out_quad"）
    const easeName = (t) => String(t ?? "Linear").replace(/([a-z])([A-Z])/g, "$1_$2").toLowerCase();
    // チャットの名前の飾りを Rust へ（chatSend を通したあと、チャットを配るときに使う）
    function chatFmt(p) { const c = p._chat ?? {}; N.pchat(p._id, c.np ?? "", c.d ?? "", c.ns ?? "", c.mp ?? ""); }
    // スプライン（Camera.playAnimation）
    // BDS 1.26.66（12/8 cc-probe）: controlPoints は prototype の getter/setter（自分の欄なし・既定は []）
    const SPL = new WeakMap();
    // 入れた点は読み返せる（BDS 1.26.70.3。1.26.66 は [] だった）
    class LinearSpline { get controlPoints() { return (SPL.get(this) ?? []).map(v3z); } set controlPoints(v) { SPL.set(this, [...v]); } }
    class CatmullRomSpline { get controlPoints() { return (SPL.get(this) ?? []).map(v3z); } set controlPoints(v) { SPL.set(this, [...v]); } }
    enumGetters(LinearSpline, ["controlPoints"]);
    enumGetters(CatmullRomSpline, ["controlPoints"]);
    // ロケーターバー（LocatorBar パケット 341。BDS 1.26.66 で撮った形・文。12/8 lb-probe）
    // 道しるべごとに UUID。見せている人のバーへ足す(1)・変える(3)・外す(2)を送る。実体の道しるべはクライアントが位置を追う
    const WP_TEX = { "minecraft:square": ["textures/ui/locator_bar_dot_0", 1], "minecraft:circle": ["textures/ui/locator_bar_dot_1", 1], "minecraft:small_square": ["textures/ui/locator_bar_dot_2", 0.6], "minecraft:small_star": ["textures/ui/locator_bar_dot_3", 0.2] };
    const uuid4 = () => "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, (c) => { const r = (Math.random() * 16) | 0; return (c === "x" ? r : (r & 3) | 8).toString(16); });
    const c255 = (x) => Math.max(0, Math.min(255, Math.floor((+x || 0) * 255)));
    // 見せている人ごとに送る（[UUID, 動き, ビット, …]）
    function wpSend(p, list) { if (list.length && p?.isValid) N.psend(p._id, "locbar", JSON.stringify(list)); }
    class Waypoint {
        constructor() {
            if (new.target === Waypoint) throw new TypeError("Illegal constructor");
            Object.defineProperty(this, "_g", { value: uuid4() });
            this._ok = true; this._en = true; this._bars = new Set();
        }
        get isValid() { return this._ok && (!this._e || this._e.isValid); }
        get isEnabled() { return this._en; }
        set isEnabled(v) { v = !!v; if (v === this._en) return; this._en = v; this._upd(2, (e) => { e[3] = v; }); }
        get color() { return this._c; }
        set color(c) { this._c = c === undefined ? undefined : { blue: c.blue, green: c.green, red: c.red }; this._upd(16, (e) => { e[7] = this._argb(); }); }
        get textureSelector() { return this._ts; }
        set textureSelector(t) { this._ts = Waypoint._sel(t); for (const bar of this._bars) bar._tex(this, true); }
        static _sel(t) { return { textureBoundsList: (t?.textureBoundsList ?? []).map((x) => { const o = { texture: x.texture, lowerBound: x.lowerBound }; if (x.upperBound !== undefined) o.upperBound = x.upperBound; return o; }) }; }
        _argb() { const c = this._c; return c ? (0xff000000 | (c255(c.red) << 16) | (c255(c.green) << 8) | c255(c.blue)) >>> 0 : null; }
        // 場所（EntityWaypoint・PlayerWaypoint はその実体の今の場所。LocationWaypoint は決めた場所）
        getDimensionLocation() { if (!this.isValid) throw new InvalidWaypointError("Waypoint is not valid"); const l = this._loc(); return l; }
        remove() { if (!this._ok) return; for (const bar of [...this._bars]) bar._drop(this, true); this._ok = false; }
        // 見せている全員へ「変える」を送る（ビット・欄の書き方）
        _upd(flag, fill) { for (const bar of this._bars) { const e = [this._g, 3, flag, null, null, null, null, null, null, null]; fill(e); wpSend(bar._p, [e]); } }
        _posArr() { const l = this._loc(); return l ? [l.x, l.y, l.z, dimIndex(l.dimension?.id ?? "minecraft:overworld")] : [0, 0, 0, 0]; }
    }
    class EntityWaypoint extends Waypoint {
        constructor(entity, textureSelector, entityRules, color) {
            super(); this._e = entity; this._ts = Waypoint._sel(textureSelector);
            const r = entityRules ?? {};
            this._r = { showDead: r.showDead ?? true, showInvisible: r.showInvisible ?? true, showSneaking: r.showSneaking ?? true };
            this._c = color === undefined ? undefined : { blue: color.blue, green: color.green, red: color.red };
        }
        get entity() { return this._e; }
        get entityRules() { return this._r; }
        _loc() { const l = this._e.location; return { dimension: this._e.dimension, x: l.x, y: l.y, z: l.z }; }
        _posArr() { const l = this._e.location; const y = this._e.typeId === "minecraft:player" ? l.y + 1.62 : l.y; return [l.x, y, l.z, dimIndex(this._e.dimension.id)]; }
    }
    class PlayerWaypoint extends EntityWaypoint {
        constructor(player, textureSelector, playerRules, color) {
            super(player, textureSelector, undefined, color);
            const r = playerRules ?? {};
            // BDS の欄の並び
            this._r = { showDead: r.showDead ?? true, showSneaking: r.showSneaking ?? true, showInvisible: r.showInvisible ?? true, showSpectatorToSpectator: r.showSpectatorToSpectator ?? true, showSpectator: r.showSpectator ?? true, showHidden: r.showHidden ?? true };
        }
        get playerRules() { return this._r; }
    }
    class LocationWaypoint extends Waypoint {
        constructor(dl, textureSelector, color) {
            super(); this._l = { ...dl }; this._ts = Waypoint._sel(textureSelector);
            this._c = color === undefined ? undefined : { blue: color.blue, green: color.green, red: color.red };
        }
        _loc() { return { ...this._l }; }
        setDimensionLocation(dl) { this._l = { ...dl }; this._upd(1, (e) => { e[4] = this._posArr(); }); }
    }
    const LocatorBarError = karoErrClass("LocatorBarError");
    const InvalidWaypointError = karoErrClass("InvalidWaypointError");
    const InvalidWaypointTextureSelectorError = karoErrClass("InvalidWaypointTextureSelectorError");
    const allBars = new Set();
    class LocatorBar {
        constructor(p) { this._p = p; this._w = new Set(); this._t = new Map(); }
        get count() { return this._w.size; }
        get maxCount() { return 256; }
        // 距離で絵を選ぶ（textureBoundsList の lowerBound ≤ 距離 < upperBound。合うものが無ければ最初）
        _pick(w) {
            const l = w._loc?.(), me = this._p.isValid ? this._p.location : undefined;
            const d = l && me ? Math.hypot(l.x - me.x, l.y - me.y, l.z - me.z) : 0;
            const list = w._ts?.textureBoundsList ?? [];
            const b = list.find((x) => d >= (x.lowerBound ?? 0) && (x.upperBound === undefined || d < x.upperBound)) ?? list[0];
            const t = b?.texture;
            if (t && typeof t === "object") return [String(t.path), [+t.iconWidth || 1, +t.iconHeight || 1]];
            const k = WP_TEX[String(t ?? "minecraft:square")] ?? WP_TEX["minecraft:square"];
            return [k[0], [k[1], k[1]]];
        }
        _tex(w, force) {
            const [tex, size] = this._pick(w);
            if (!force && this._t.get(w) === tex) return;
            this._t.set(w, tex);
            wpSend(this._p, [[w._g, 3, 12, null, null, tex, size, null, null, null]]);
        }
        addWaypoint(w) {
            if (!w?.isValid) throw new InvalidWaypointError("Waypoint is not valid");
            if (this._w.has(w)) throw new LocatorBarError("Cannot add waypoint: this waypoint already exists in the locator bar.", { reason: "WaypointAlreadyExists" });
            if (this._w.size >= 256) throw new LocatorBarError("Cannot add waypoint: the locator bar is full.", { reason: "WaypointLimitExceeded" });
            this._w.add(w); w._bars.add(this); allBars.add(this);
            const [tex, size] = this._pick(w);
            this._t.set(w, tex);
            const ent = w._e;
            wpSend(this._p, [[w._g, 1, 63, w._en, w._posArr(), tex, size, w._argb(), !!ent, ent ? ent._r() : null]]);
        }
        getAllWaypoints() { return [...this._w]; }
        hasWaypoint(w) { return this._w.has(w); }
        _drop(w, send) { if (!this._w.delete(w)) return false; w._bars.delete(this); this._t.delete(w); if (send) wpSend(this._p, [[w._g, 2, 0, null, null, null, null, null, null, null]]); return true; }
        removeAllWaypoints() { const l = [...this._w]; for (const w of l) this._drop(w, false); wpSend(this._p, l.map((w) => [w._g, 2, 0, null, null, null, null, null, null, null])); }
        removeWaypoint(w) { if (!this._drop(w, true)) throw new LocatorBarError("The specified waypoint does not exist.", { reason: "WaypointNotFound" }); }
        // 1 秒ごと: 実体の消えた（死んだ）道しるべを外す（BDS は豚が死ぬと外した）・距離で絵が変われば送る
        _tick() {
            if (!this._p.isValid) { for (const w of [...this._w]) this._drop(w, false); allBars.delete(this); return; }
            for (const w of [...this._w]) {
                if (w._e && !w._e.isValid) { this._drop(w, true); continue; }
                if ((w._ts?.textureBoundsList?.length ?? 0) > 1) this._tex(w, false);
            }
        }
    }
    // エイムアシスト（覚えるだけ。CameraAimAssist はまだ送らない）
    class PlayerAimAssist {
        constructor(p) { this._p = p; this._s = undefined; }
        get settings() { return this._s; }
        set(s) { this._s = s; } // 送るのは 89-s2-late.js（CameraAimAssist）
    }
    exportApi("@minecraft/server", { LinearSpline, CatmullRomSpline, Waypoint, EntityWaypoint, PlayerWaypoint, LocationWaypoint, LocatorBar, LocatorBarError,
        InvalidWaypointError, InvalidWaypointTextureSelectorError, PlayerAimAssist });

    // ---- カメラ（/camera を打つ）----
    let camShakeErr;
    class Camera {
        constructor(p) { this._p = p; }
        get isValid() { return this._p.isValid; }
        _c(s) { N.cmd(this._p._id, -1, `camera @s ${s}`); }
        clear() { this._c("clear"); }
        fade(o) {
            let s = "fade";
            const t = o?.fadeTime;
            if (t) s += ` time ${t.fadeInTime} ${t.holdTime} ${t.fadeOutTime}`;
            const c = o?.fadeColor;
            if (c) s += ` color ${Math.round(c.red * 255)} ${Math.round(c.green * 255)} ${Math.round(c.blue * 255)}`;
            this._c(s);
        }
        setCamera(preset, o) {
            if (!String(preset).includes(":")) throw new KaroError("Invalid camera preset."); // 名前空間なしは断る（BDS）
            let s = `set ${preset}`;
            if (o?.easeOptions) s += ` ease ${o.easeOptions.easeTime ?? 1} ${easeName(o.easeOptions.easeType)}`;
            if (o?.location) s += ` pos ${o.location.x} ${o.location.y} ${o.location.z}`;
            if (o?.rotation) s += ` rot ${o.rotation.x} ${o.rotation.y}`;
            else if (o?.facingLocation) s += ` facing ${o.facingLocation.x} ${o.facingLocation.y} ${o.facingLocation.z}`;
            else if (o?.facingEntity) { const l = o.facingEntity.location; s += ` facing ${l.x} ${l.y + 1.62} ${l.z}`; }
            this._c(s);
        }
        // 揺れ（CameraShake パケット。/camerashake add|stop と同じ）。index.d.ts 2.12.0-beta.1.26.66: intensity は 0 より大きく 4.0 まで・duration は 0 より大きい
        addShake(o) {
            const i = +o?.intensity, d = +o?.duration;
            const bad = (n, v, lo) => { throw new (camShakeErr ??= karoErrClass("ArgumentOutOfBoundsError"))(`Unsupported or out of bounds value passed to function argument [0]: ${n}, Value: ${v}, Argument bounds: [${lo}, ${n === "intensity" ? "4.00" : "340282346638528859811704183484516925440.00"}]`); };
            if (!(i > 0 && i <= 4)) bad("intensity", o?.intensity, "0.00");
            if (!(d > 0)) bad("duration", o?.duration, "0.00");
            this._shake(`add @s ${i} ${d} ${o?.type === "Rotational" ? "rotational" : "positional"}`);
        }
        stopShaking() { this._shake("stop @s"); }
        _shake(s) { N.cmd(this._p._id, -1, `camerashake ${s}`); }
        setCameraWithEase(preset, e) { if (!String(preset).includes(":")) throw new KaroError("Invalid camera preset!"); this.setCamera(preset, { easeOptions: e }); }
        setDefaultCamera(preset, e) { if (!String(preset).includes(":")) throw new KaroError("Invalid camera preset!"); this.setCamera(preset, e ? { easeOptions: e } : undefined); }
        // CameraInstruction の FieldOfView（o なしで元へ）
        setFov(o) {
            o ??= undefined;
            const e = o?.easeOptions;
            N.psend(this._p._id, "cam_fov", JSON.stringify([o?.fov ?? 70, e?.easeTime ?? 0, easeName(e?.easeType), o === undefined || o.fov === undefined]));
        }
        attachToEntity(o) {
            if (!o?.entity) { N.psend(this._p._id, "cam_detach", "[]"); return; }
            N.psend(this._p._id, "cam_attach", JSON.stringify([+o.entity._r()]));
        }
        playAnimation(spline, o) {
            const pts = ((spline && SPL.get(spline)) ?? spline?.controlPoints ?? []).map((p) => [p.x, p.y, p.z]);
            const a = o?.animation ?? {};
            // BDS と同じく、回転の最初のキーは 0 秒でなければ投げる
            if ((a.rotationKeyFrames ?? []).length && +a.rotationKeyFrames[0].timeSeconds !== 0) throw new Error("First rotation key frame must be at time 0.0");
            N.psend(this._p._id, "cam_spline", JSON.stringify([+(o?.totalTimeSeconds ?? 1), spline instanceof LinearSpline ? 1 : 0, pts,
                (a.progressKeyFrames ?? []).map((k) => [k.alpha, k.timeSeconds, easeName(k.easingFunc)]),
                (a.rotationKeyFrames ?? []).map((k) => [k.rotation.x, k.rotation.y, k.rotation.z, k.timeSeconds, easeName(k.easingFunc)])]));
        }
    }

    // ---- 入力 ----
    class InputInfo {
        constructor(p) { this._p = p; }
        // PlayerAuthInput の InputMode（1 キーボード 2 タッチ 3 ゲームパッド 4 VR）。まだ来ていなければ端末の種類から
        get lastInputModeUsed() { const m = this._p._f(F.inmode); if (m >= 1 && m <= 4) return ["", "KeyboardAndMouse", "Touch", "Gamepad", "MotionController"][m]; const os = this._p._f(F.os); return os === 1 || os === 2 ? "Touch" : os === 11 || os === 12 || os === 13 ? "Gamepad" : "KeyboardAndMouse"; }
        get touchOnlyAffectsHotbar() { return false; }
        getButtonState(b) { const on = b === "Jump" ? this._p._b(F.jumpbtn) : b === "Sneak" ? this._p._b(F.sneakbtn) : false; return on ? "Pressed" : "Released"; }
        getMovementVector() { return { x: this._p._f(F.mx), y: this._p._f(F.my) }; }
    }
    const PERM_NAMES = { 1: "camera", 2: "movement", 4: "lateral_movement", 5: "sneak", 6: "jump", 7: "mount", 8: "dismount", 9: "move_forward", 10: "move_backward", 11: "move_left", 12: "move_right" };
    class PlayerInputPermissions {
        constructor(p) { this._p = p; }
        isPermissionCategoryEnabled(c) { return (this._p._f(F.locks) & (1 << c)) === 0; }
        setPermissionCategory(c, on) { const n = PERM_NAMES[c]; if (n) N.cmd(this._p._id, -1, `inputpermission set @s ${n} ${on ? "enabled" : "disabled"}`); }
        // cameraEnabled・movementEnabled は BDS 1.26.70 に無い（setPermissionCategory を使う）
    }
    exportApi("@minecraft/server", { Camera, InputInfo, PlayerInputPermissions });

    class ScreenDisplay {
        constructor(p) { this._p = p; }
        get isValid() { return this._p.isValid; }
        setActionBar(t) { this._title(4, t); }
        setTitle(t, o) {
            if (o) N.title(this._p._id, 5, "", o.fadeInDuration ?? 10, o.stayDuration ?? 70, o.fadeOutDuration ?? 20, false);
            if (o?.subtitle !== undefined) this._title(3, o.subtitle);
            this._title(2, t);
        }
        updateSubtitle(t) { this._title(3, t); }
        // HUD（SetHud。隠したものはサーバーが覚える）
        setHudVisibility(vis, els) { N.psend(this._p._id, "hud", JSON.stringify([els ?? HUD_ALL, vis === 1 || vis === "Reset" ? 1 : 0])); }
        hideAllExcept(els) { const keep = new Set(els ?? []); this.resetHudElementsVisibility(); const hide = HUD_ALL.filter((e) => !keep.has(e)); if (hide.length) N.psend(this._p._id, "hud", JSON.stringify([hide, 0])); }
        resetHudElementsVisibility() { N.psend(this._p._id, "hud", JSON.stringify([HUD_ALL, 1])); }
        getHiddenHudElements() { const b = NR.phud(this._p._id); return HUD_ALL.filter((e) => b & (1 << e)); }
        isForcedHidden(e) { return (NR.phud(this._p._id) & (1 << e)) !== 0; }
        _title(action, t) {
            const j = rawJson(t);
            if (j === null) N.title(this._p._id, action, String(t), 0, 0, 0, false);
            else N.title(this._p._id, action, j, 0, 0, 0, true);
        }
    }
