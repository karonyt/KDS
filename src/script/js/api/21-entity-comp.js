// ScriptAPI の JS 側の一部（21-entity-comp.js、B エンティティの部品）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 20-inventory.js の EntityComponent・EntityAttributeComponent を継ぐので、その後ろに置く。Rust 側は host/entity_more.rs。
// 部品があるか・値は、種類の定義（バニラは data/ents-comps.json、アドオンは entities/ の JSON。今の component_groups を重ねる）と、
// サーバーが持っている状態（子供・飼われている・毛を刈った・鞍など）から決める。定義は種類ごとに 1 回だけ Rust に聞いて覚える。
    const compDefs = new Map();
    const NO_COMPS = Object.freeze({});
    function compDef(t) {
        let d = compDefs.get(t);
        if (d === undefined) { const j = NR.ecomp_def(t); d = j ? JSON.parse(j) : null; if (d && COMP_ADD[t]) Object.assign(d.c, COMP_ADD[t]); compDefs.set(t, d); }
        return d;
    }
    // 今の部品（base に今の component_groups を重ねたもの。groups の組ごとに覚える）
    function compsOf(ent) {
        const d = compDef(ent.typeId);
        if (!d) return NO_COMPS;
        let any = false;
        for (const _ in d.g) { any = true; break; }
        if (!any) return d.c;
        const gk = NR.egroups(ent._r()) || vanillaGroups(ent, d);
        if (!gk || gk === "\u0001") return d.c;
        const mm = (d._m ??= new Map());
        let m = mm.get(gk);
        if (!m) { m = { ...d.c }; for (const g of gk.split("\n")) if (d.g[g]) Object.assign(m, d.g[g]); mm.set(gk, m); }
        return m;
    }
    const own = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
    // バニラのモブはサーバーが component_groups を持たないので、状態（子供・飼われている・鞍・チェスト・毛）から選ぶ。
    // 名前に状態の語が入る組はその状態のときだけ、怒り・変身などの一時的な組は入れず、残り（模様・リードなど）は部品ごとに最初の 1 つだけ。
    const G_STATE = [[/baby/, (e) => e._b(F.baby)], [/adult/, (e) => !e._b(F.baby)], [/unsaddled/, (e) => !e._b(F.saddled)], [/saddled/, (e) => e._b(F.saddled)],
        [/wild|untamed/, (e) => !e._b(F.tamed)], [/tame/, (e) => e._b(F.tamed)], [/unchested/, (e) => !e._b(F.chested)], [/chested/, (e) => e._b(F.chested)],
        [/unsheared/, (e) => !e._b(F.sheared)], [/sheared/, (e) => e._b(F.sheared)]];
    const G_SKIP = /angry|hostile|primed|instant_explode|on_|transform|despawn|attack|panic|calm|charged|celebrat|convert|start_|stop_|look_|increased|_raid|leader|leaving|hunting|sitting|scared|ignited|explod|_on_|_wait|sulfur_cube_(?!ai|medium$|medium_without|small)|angry|hostile|primed|instant_explode|on_|transform|despawn|attack|panic|calm|charged|celebrat|convert|start_|stop_|look_|increased|_raid|leader|leaving|hunting|sitting|scared|ignited|explod|_on_|_wait|jockey|_rider|stunned|in_powder_snow|countdown|captain/; //;
    function vanillaGroups(ent, d) {
        let key = 0;
        for (let i = 0; i < G_STATE.length; i++) if (G_STATE[i][1](ent)) key |= 1 << i;
        const vc = (d._v ??= new Map());
        let r = vc.get(key);
        if (r === undefined) {
            const out = [], taken = new Set();
            for (const g of Object.keys(d.g)) {
                const n = g.replace(/^[^:]*:/, "");
                const st = G_STATE.findIndex(([re]) => re.test(n));
                if (st >= 0) { if (key & (1 << st)) out.push(g); continue; }
                if (G_SKIP.test(n)) continue;
                const cs = Object.keys(d.g[g]);
                if (cs.every((c) => taken.has(c) || own(d.c, c))) continue;
                for (const c of cs) taken.add(c);
                out.push(g);
            }
            r = out.join("\n");
            vc.set(key, r);
        }
        return r;
    }
    const num = (v, d) => (typeof v === "number" ? v : typeof v?.value === "number" ? v.value : d);
    const itemName = (v) => (typeof v === "string" ? v : v?.item ?? v?.name ?? "");

    // 部品の基（10-entity.js が使っていた名前）
    class EComp extends EntityComponent {
        get _c() { return compsOf(this._e)[this._t] ?? {}; }
    }
    // 中身の無い印の部品（is_baby など）
    const MARKS = {};
    for (const [cls, id] of [["EntityCanClimbComponent", "can_climb"], ["EntityCanFlyComponent", "can_fly"], ["EntityCanPowerJumpComponent", "can_power_jump"],
        ["EntityFireImmuneComponent", "fire_immune"], ["EntityFloatsInLiquidComponent", "floats_in_liquid"], ["EntityIsBabyComponent", "is_baby"],
        ["EntityIsChargedComponent", "is_charged"], ["EntityIsChestedComponent", "is_chested"], ["EntityIsDyeableComponent", "is_dyeable"],
        ["EntityIsHiddenWhenInvisibleComponent", "is_hidden_when_invisible"], ["EntityIsIgnitedComponent", "is_ignited"], ["EntityIsIllagerCaptainComponent", "is_illager_captain"],
        ["EntityIsSaddledComponent", "is_saddled"], ["EntityIsShakingComponent", "is_shaking"], ["EntityIsShearedComponent", "is_sheared"],
        ["EntityIsStackableComponent", "is_stackable"], ["EntityIsStunnedComponent", "is_stunned"], ["EntityIsTamedComponent", "is_tamed"],
        ["EntityWantsJockeyComponent", "wants_jockey"]]) {
        const full = "minecraft:" + id;
        MARKS[full] = { [cls]: class extends EComp { static get componentId() { return full; } } }[cls];
    }
    // 1 つの数を持つ部品
    const VALUES = {};
    for (const [cls, id, rw] of [["EntityColorComponent", "color", 1], ["EntityColor2Component", "color2", 1], ["EntityFlyingSpeedComponent", "flying_speed", 1],
        ["EntityFrictionModifierComponent", "friction_modifier", 1], ["EntityMarkVariantComponent", "mark_variant", 1], ["EntityVariantComponent", "variant", 0],
        ["EntityPushThroughComponent", "push_through", 0], ["EntityScaleComponent", "scale", 0], ["EntitySkinIdComponent", "skin_id", 1]]) {
        const full = "minecraft:" + id;
        const C = { [cls]: class extends EComp {
            static get componentId() { return full; }
            get value() { if (own(this, "_set")) return this._set; return entValue(this._e, full, this._c); }
        } }[cls];
        if (rw) Object.defineProperty(C.prototype, "value", {
            get() { if (this._e._sets?.[full] !== undefined) return this._e._sets[full]; return entValue(this._e, full, this._c); },
            // color は本当の色を変える（host の ecolor。0〜15 のモブ）。ほかは読み返しの値だけ
            set(v) { this._e._need(); if (id === "color" && N.ecolor(this._e._r(), Math.trunc(+v)) === true) { if (this._e._sets) delete this._e._sets[full]; return; } (this._e._sets ??= {})[full] = id === "color" || id === "color2" ? Math.trunc(+v) : +v; },
            configurable: true,
        });
        VALUES[full] = C;
    }
    // 数の部品の値（サーバーが持っているものを先に）
    function entValue(ent, id, c) {
        switch (id) {
            case "minecraft:variant": return ent._f(F.variant);
            case "minecraft:mark_variant": return ent._f(F.mark);
            case "minecraft:color": return own(compsOf(ent), id) || ent._f(F.color) ? ent._f(F.color) : num(c, 0);
            // BDS は float で持つので 0.9 は 0.8999999761581421 になる（1.26.70.3）
            case "minecraft:scale": return Math.fround(num(c, ent._f(F.scale) || 1));
            case "minecraft:skin_id": return ent._f(F.skin);
            case "minecraft:push_through": return num(c, 0);
        }
        return num(c, 0);
    }
    class EntityStrengthComponent extends EComp {
        static get componentId() { return "minecraft:strength"; }
        get value() { return num(this._c, 1); }
        get max() { return this._c.max ?? 5; }
    }
    // BDS 1.26.66（12/8 cc-probe）: eventName は prototype の getter/setter（自分の欄なし）。引数なしは TypeError
    const TRG = new WeakMap();
    class Trigger {
        constructor(eventName) {
            if (arguments.length < 1) throw new TypeError("Incorrect number of arguments to function. Expected 1, received 0");
            TRG.set(this, String(eventName));
        }
        get eventName() { return TRG.get(this) ?? ""; }
        set eventName(v) { TRG.set(this, String(v)); }
    }
    enumGetters(Trigger, ["eventName"]);
    const trig = (v) => new Trigger(typeof v === "string" ? v : v?.event ?? "");
    class EntityAddRiderComponent extends EComp {
        static get componentId() { return "minecraft:addrider"; }
        get entityType() { return this._c.entity_type ?? ""; }
        get spawnEvent() { return this._c.spawn_event ?? ""; }
    }
    class EntityDefinitionFeedItem {
        constructor(d) { Object.defineProperty(this, "_d", { value: d }); }
        get growth() { return this._d.growth ?? 0; }
        get item() { return fullId(itemName(this._d)); }
        get resultItem() { return this._d.result_item ? fullId(this._d.result_item) : undefined; }
    }
    class EntityAgeableComponent extends EComp {
        static get componentId() { return "minecraft:ageable"; }
        get duration() { return this._c.duration ?? 1200; }
        get growUp() { return trig(this._c.grow_up); }
        get transformToItem() { return this._c.transform_to_item ?? ""; }
        getDropItems() { return (this._c.drop_items ?? []).map((x) => fullId(itemName(x))); }
        getFeedItems() { return (this._c.feed_items ?? []).map((x) => new EntityDefinitionFeedItem(typeof x === "string" ? { item: x } : x)); }
    }
    class FeedItemEffect {
        constructor(d) { Object.defineProperty(this, "_d", { value: d }); }
        get amplifier() { return this._d.amplifier ?? 0; }
        get chance() { return this._d.chance ?? 1; }
        get duration() { return this._d.duration ?? 0; }
        get name() { return this._d.name ?? ""; }
    }
    class FeedItem {
        constructor(d) { Object.defineProperty(this, "_d", { value: d }); }
        get healAmount() { return this._d.heal_amount ?? 0; }
        get item() { return fullId(itemName(this._d)); }
        get resultItem() { return this._d.result_item ? fullId(this._d.result_item) : undefined; }
        getEffects() { return (this._d.effects ?? []).map((e) => new FeedItemEffect(e)); }
    }
    class EntityHealableComponent extends EComp {
        static get componentId() { return "minecraft:healable"; }
        get forceUse() { return !!this._c.force_use; }
        getFeedItems() { return (this._c.items ?? []).map((x) => new FeedItem(typeof x === "string" ? { item: x } : x)); }
    }
    class EntityBreathableComponent extends EComp {
        static get componentId() { return "minecraft:breathable"; }
        get _p() { return this._e.typeId === "minecraft:player" ? JSON.parse(NR.einfo2(this._e._r(), "air") || "null") : null; }
        get airSupply() { const p = this._p; return p ? p[0] / 20 : this._own ?? this.totalSupply; }
        // プレイヤーは本当の空気（秒 × 20 tick）を書く。ほかのモブは空気を持たないので覚えるだけ（BDS 2.8.0 は読むと undefined・書いた値が残る）
        set airSupply(v) { v = Math.trunc(+v); /* 秒は整数（BDS） */ if (this._e.typeId === "minecraft:player") N.pair(this._e._id, +v * 20); else this._own = +v; }
        get breathesAir() { return this._c.breathes_air ?? true; }
        get breathesLava() { return this._c.breathes_lava ?? true; }
        get breathesSolids() { return this._c.breathes_solids ?? false; }
        get breathesWater() { return this._c.breathes_water ?? false; }
        get canBreathe() { const p = this._p; return p ? p[0] >= p[1] : true; }
        get generatesBubbles() { return this._c.generates_bubbles ?? true; }
        get inhaleTime() { return this._c.inhale_time ?? 0; }
        get suffocateTime() { return this._c.suffocate_time ?? this._c.suffocateTime ?? -20; }
        // アレイ・ハチの定義は totalSupply・suffocateTime の綴り（BDS は 15/0・0/-1 と読む）
        get totalSupply() { return this._c.total_supply ?? this._c.totalSupply ?? 15; }
        getBreatheBlocks() { return (this._c.breathe_blocks ?? []).map((n) => { try { return BlockPermutation.resolve(n); } catch { return undefined; } }).filter(Boolean); }
        getNonBreatheBlocks() { return (this._c.non_breathe_blocks ?? []).map((n) => { try { return BlockPermutation.resolve(n); } catch { return undefined; } }).filter(Boolean); }
    }
    const LEASH_D = { happy_ghast: [4, 14, 10], nautilus: [4, 14, 10], zombie_nautilus: [4, 14, 10], zombie_horse: [4, 14, 10], boat: [2, 12, 4], chest_boat: [2, 12, 4], dolphin: [4, 10, 6] };
    class EntityLeashableComponent extends EComp {
        static get componentId() { return "minecraft:leashable"; }
        // バニラの物の距離 [やわらかい・最大・かたい]（BDS 1.26.70.3 の値 12/22）
        get _ld() { return LEASH_D[this._e.typeId.replace(/^minecraft:/, "")] ?? [4, 12, 7]; }
        get _h() { const j = NR.einfo2(this._e._r(), "leash"); return j ? JSON.parse(j) : null; }
        get canBeStolen() { return this._c.can_be_stolen ?? true; }
        get hardDistance() { return this._c.hard_distance ?? this._ld[2]; }
        get maxDistance() { return this._c.max_distance ?? this._ld[1]; }
        get softDistance() { return this._c.soft_distance ?? this._ld[0]; }
        get isLeashed() { return this._h !== null; }
        get leashHolder() { const h = this._h; return h ? entityOf(h[0], h[1] ? "player" : "entity") : undefined; }
        get leashHolderEntityId() { return this._h?.[0]; }
        leashTo(holder) {
            this._e._need();
            // プレイヤー以外のエンティティ（モブ・乗り物・自分）にもつなぐ（BDS と同じ）
            N.eleash(this._e._r(), holder._id);
        }
        unleash() { this._e._need(); N.eleash(this._e._r(), ""); }
    }
    class EntityBaseMovementComponent extends EComp {
        get maxTurn() { return this._c.max_turn ?? 30; }
    }
    const MOVES = {};
    for (const [cls, id] of [["EntityMovementAmphibiousComponent", "amphibious"], ["EntityMovementBasicComponent", "basic"], ["EntityMovementFlyComponent", "fly"],
        ["EntityMovementGenericComponent", "generic"], ["EntityMovementHoverComponent", "hover"], ["EntityMovementJumpComponent", "jump"], ["EntityMovementSkipComponent", "skip"]]) {
        const full = "minecraft:movement." + id;
        MOVES[full] = { [cls]: class extends EntityBaseMovementComponent { static get componentId() { return full; } } }[cls];
    }
    class EntityMovementGlideComponent extends EntityBaseMovementComponent {
        static get componentId() { return "minecraft:movement.glide"; }
        get speedWhenTurning() { return this._c.speed_when_turning ?? 0.2; }
        get startSpeed() { return this._c.start_speed ?? 0.1; }
    }
    class EntityMovementSwayComponent extends EntityBaseMovementComponent {
        static get componentId() { return "minecraft:movement.sway"; }
        get swayAmplitude() { return this._c.sway_amplitude ?? 0.05; }
        get swayFrequency() { return this._c.sway_frequency ?? 0.5; }
    }
    MOVES["minecraft:movement.glide"] = EntityMovementGlideComponent;
    MOVES["minecraft:movement.sway"] = EntityMovementSwayComponent;
    // 道を探す部品（JSON の鍵 → d.ts の名前。既定は BDS の説明どおり）
    const NAV_KEYS = [["avoidDamageBlocks", "avoid_damage_blocks", false], ["avoidPortals", "avoid_portals", false], ["avoidSun", "avoid_sun", false], ["avoidWater", "avoid_water", false],
        ["canBreach", "can_breach", false], ["canBreakDoors", "can_break_doors", false], ["canFloat", "can_float", false], ["canJump", "can_jump", true], ["canOpenDoors", "can_open_doors", false],
        ["canOpenIronDoors", "can_open_iron_doors", false], ["canPassDoors", "can_pass_doors", true], ["canPathFromAir", "can_path_from_air", false], ["canPathOverLava", "can_path_over_lava", false],
        ["canPathOverWater", "can_path_over_water", false], ["canSink", "can_sink", true], ["canSwim", "can_swim", false], ["canWalk", "can_walk", true], ["canWalkInLava", "can_walk_in_lava", false],
        ["isAmphibious", "is_amphibious", false]];
    class EntityNavigationComponent extends EComp {}
    for (const [n, k, d] of NAV_KEYS) Object.defineProperty(EntityNavigationComponent.prototype, n, { get() {
        // BDS 1.26.70.3 は中の印が 1 つずれていて、canFloat は can_path_over_water（イルカのように can_breach の物は false）、canPathOverWater は can_path_over_lava を返す（42 種で測った）
        if (n === "canFloat") return !!this._c.can_path_over_water && !this._c.can_breach;
        if (n === "canPathOverWater") return !!this._c.can_path_over_lava;
        return this._c[k] ?? d;
    }, configurable: true });
    const NAVS = {};
    for (const [cls, id] of [["EntityNavigationClimbComponent", "climb"], ["EntityNavigationFloatComponent", "float"], ["EntityNavigationFlyComponent", "fly"],
        ["EntityNavigationGenericComponent", "generic"], ["EntityNavigationHoverComponent", "hover"], ["EntityNavigationWalkComponent", "walk"]]) {
        const full = "minecraft:navigation." + id;
        NAVS[full] = { [cls]: class extends EntityNavigationComponent { static get componentId() { return full; } } }[cls];
    }
    class EntityNpcComponent extends EComp {
        static get componentId() { return "minecraft:npc"; }
        get _s() { return (this._e._npc ??= { defaultScene: "", name: "NPC", skinIndex: -1 }); }
        get defaultScene() { return this._s.defaultScene; }
        set defaultScene(v) { this._s.defaultScene = String(v); }
        get name() { return this._s.name; }
        set name(v) { this._s.name = String(v); }
        get skinIndex() { return this._s.skinIndex; }
        set skinIndex(v) { this._s.skinIndex = v | 0; }
    }
    // 属性の部品（体力・速さ・満腹度など。20-inventory.js の EntityAttributeComponent を継ぐ）
    const MOVE_MAX = 3.4028234663852886e38;
    // BDS 1.26.70.3 で測った movement の値（KDS の歩きの速さとは別に、スクリプトに見せる値だけ。tools/use-cmp/entcomp）
    const MOVE_FIXED = { "minecraft:armadillo": 0.14, "minecraft:armor_stand": 0.7, "minecraft:creaking": 0.4, "minecraft:ravager": 0.4 };
    // BDS で minecraft:movement・health・lava_movement・underwater_movement が無いもの（乗り物・置き物）
    const NO_MOVE = /^minecraft:(boat|chest_boat|minecart|chest_minecart|command_block_minecart|hopper_minecart|tnt_minecart|cushion|ender_crystal|xp_orb)$/;
    // 個体・大きさ・子供で変わるもの（mobs/life.rs の shown_speed）
    const SPEED_OF = /^minecraft:(horse|donkey|mule|skeleton_horse|zombie_horse|slime|magma_cube|sulfur_cube|wither|frostbite|piglin)$/;
    let MoveErr;
    class EntityMovementComponent extends EntityAttributeComponent {
        static get componentId() { return "minecraft:movement"; }
        _v() {
            const c = compsOf(this._e)["minecraft:movement"];
            // 独自エンティティで minecraft:movement を書いていないものは、BDS 1.26.70.3 では 0.7（tools/use-cmp/entcomp）
            const t = this._e.typeId;
            const d = MOVE_FIXED[t] ?? (c === undefined && !t.startsWith("minecraft:") ? 0.7 : SPEED_OF.test(t) ? this._e._f(F.speed) : num(c, this._e._f(F.speed)));
            // プレイヤーは今の値（書き換えた値か、0.1 × 移動速度上昇・低下）。効果が付く／外れると書き換えた値は消える（BDS）
            const s = this._e._f(F.speedset);
            const v = s < 0 ? d : s;
            return [Math.fround(v), Math.fround(d), t === "minecraft:shulker" ? 0 : MOVE_MAX, 0];
        }
        get currentValue() { return this._v()[0]; }
        // 速さを変える（Earth の馬のレベル: MakeCountry features/horse）。BDS 1.26.66: 0 未満は ArgumentOutOfBoundsError、上は f32 の最大（dur-probe で撮った）
        // プレイヤーは host/entity.rs の movement（属性を送り直す）。モブは speed（乗ったときの速さ・見ている人へ属性）と movement（AI の速さ）の両方
        setCurrentValue(v) {
            this._e._need();
            v = +v;
            if (!(v >= 0 && v <= MOVE_MAX)) throw new (MoveErr ??= karoErrClass("ArgumentOutOfBoundsError"))(`Unsupported or out of bounds value passed to function argument [0]: value, Value: ${v}, Argument bounds: [0, 340282346638528859811704183484516925440.00]`);
            if (this._e.typeId === "minecraft:player") { const ok = N.eset2(this._e._r(), "movement", v, "") === true; if (ok) this._e._mv = v; return ok; }
            const ok = N.eset2(this._e._r(), "speed", v, "") === true;
            N.eset2(this._e._r(), "movement", v, "");
            return ok;
        }
    }
    class EntityLavaMovementComponent extends EntityAttributeComponent {
        static get componentId() { return "minecraft:lava_movement"; }
        _v() { const d = num(compsOf(this._e)["minecraft:lava_movement"], 0.02); const v = this._e._attr?.["minecraft:lava_movement"] ?? d; return [v, d, Math.max(v, d), 0]; }
        get currentValue() { return this._v()[0]; }
        setCurrentValue(v) { if (!(v >= 0)) return false; const ok = N.eset2(this._e._r(), "attr", +v, "minecraft:lava_movement") === true; if (ok) (this._e._attr ??= {})["minecraft:lava_movement"] = +v; return ok; }
    }
    class EntityUnderwaterMovementComponent extends EntityAttributeComponent {
        static get componentId() { return "minecraft:underwater_movement"; }
        _v() { const d = this._e.typeId === "minecraft:zombie_nautilus" ? 0.1 : num(compsOf(this._e)["minecraft:underwater_movement"], 0.02); const v = this._e._attr?.["minecraft:underwater_movement"] ?? d; return [v, d, Math.max(v, d), 0]; }
        get currentValue() { return this._v()[0]; }
        setCurrentValue(v) { if (!(v >= 0)) return false; const ok = N.eset2(this._e._r(), "attr", +v, "minecraft:underwater_movement") === true; if (ok) (this._e._attr ??= {})["minecraft:underwater_movement"] = +v; return ok; }
    }
    class EntityHungerComponent extends EntityAttributeComponent {
        static get componentId() { return "minecraft:player.hunger"; }
        _v() { return [this._e._f(F.food), 20, 20, 0]; }
        setCurrentValue(v) { return N.eset2(this._e._r(), "food", +v, "") === true; }
    }
    class EntitySaturationComponent extends EntityAttributeComponent {
        static get componentId() { return "minecraft:player.saturation"; }
        _v() { return [this._e._f(F.sat), 5, 20, 0]; }
        setCurrentValue(v) { return N.eset2(this._e._r(), "saturation", +v, "") === true; }
    }
    class EntityExhaustionComponent extends EntityAttributeComponent {
        static get componentId() { return "minecraft:player.exhaustion"; }
        _v() { return [this._e._f(F.exh), 0, 20, 0]; }
        setCurrentValue(v) { return N.eset2(this._e._r(), "exhaustion", +v, "") === true; }
    }
    class EntityRidingComponent extends EComp {
        static get componentId() { return "minecraft:riding"; }
        get entityRidingOn() {
            const id = this._e.typeId === "minecraft:player" ? (() => { const r = this._e._f(F.ride); return r < 0 ? undefined : String(r); })() : JSON.parse(NR.einfo2(this._e._r(), "mount") || "null") ?? undefined;
            return id === undefined ? undefined : entityOf(id);
        }
    }
    class Seat {
        constructor(d) { Object.defineProperty(this, "_d", { value: d }); }
        get lockRiderRotation() { return this._d.lock_rider_rotation ?? 181; }
        get maxRiderCount() { return this._d.max_rider_count ?? 0; }
        get minRiderCount() { return this._d.min_rider_count ?? 0; }
        get position() { const p = this._d.position ?? [0, 0, 0]; return { x: p[0], y: p[1], z: p[2] }; }
        get seatRotation() { return this._d.rotate_rider_by ?? 0; }
    }
    class EntityRideableComponent extends EComp {
        static get componentId() { return "minecraft:rideable"; }
        get seatCount() { return this._c.seat_count ?? 1; }
        get controllingSeat() { return this._c.controlling_seat ?? 0; }
        get crouchingSkipInteract() { return this._c.crouching_skip_interact ?? true; }
        get interactText() { return this._c.interact_text ?? ""; }
        get passengerMaxWidth() { return this._c.passenger_max_width ?? 0; }
        get pullInEntities() { return !!this._c.pull_in_entities; }
        get riderCanInteract() { return !!this._c.rider_can_interact; }
        getRiders() { return JSON.parse(NR.einfo2(this._e._r(), "riders") || "[]").map(([id, pl]) => entityOf(id, pl ? "player" : "entity")); }
        getFamilyTypes() { return (this._c.family_types ?? []).slice(); }
        getSeats() { const s = this._c.seats; return (Array.isArray(s) ? s : s ? [s] : []).map((d) => new Seat(d)); }
        addRider(r) {
            this._e._need();
            // family_types に合わないモブは乗せない（BDS 1.26.70.3: 馬にゾンビ・豚に牛は false）
            const fam = this.getFamilyTypes();
            if (fam.length && r instanceof Entity) { const tf = r.getComponent("minecraft:type_family"); if (!fam.some((f) => tf?.hasTypeFamily(f))) return false; }
            return N.eride(r._id, this._e._r(), 0) === true; }
        ejectRider(r) { this._e._need(); N.eride(r._id, this._e._r(), 1); }
        ejectRiders() { this._e._need(); N.eride("", this._e._r(), 2); }
    }
    const ownerOf = (ent) => { const j = NR.einfo2(ent._r(), "owner"); return j ? JSON.parse(j) : undefined; };
    class EntityTameableComponent extends EComp {
        static get componentId() { return "minecraft:tameable"; }
        get isTamed() { return this._e._b(F.tamed); }
        get probability() { return Math.fround(this._c.probability ?? 1); }
        get getTameItems() { const t = this._c.tame_items; return (Array.isArray(t) ? t : t ? [t] : []).map((n) => { try { return new ItemStack(n); } catch { return undefined; } }).filter(Boolean); }
        get tamedToPlayerId() { return this.isTamed ? ownerOf(this._e) : undefined; }
        get tamedToPlayer() { const id = this.tamedToPlayerId; return id === undefined ? undefined : world.getEntity(id); }
        tame(p) { this._e._need(); if (this.isTamed) return false; return N.etame(this._e._r(), p?._id ?? "") === true; }
    }
    class EntityTameMountComponent extends EComp {
        static get componentId() { return "minecraft:tamemount"; }
        get isTamed() { return this._e._b(F.tamed); }
        get tamedToPlayerId() { return this.isTamed ? ownerOf(this._e) : undefined; }
        get isTamedToPlayer() { return this.tamedToPlayerId !== undefined; }
        get tamedToPlayer() { const id = this.tamedToPlayerId; return id === undefined ? undefined : world.getEntity(id); }
        tame(showParticles) { this._e._need(); N.etame(this._e._r(), ""); }
        tameToPlayer(showParticles, p) { this._e._need(); if (!(p instanceof Player)) return false; return N.etame(this._e._r(), p._id) === true; }
    }
    class EntityTypeFamilyComponent extends EComp {
        static get componentId() { return "minecraft:type_family"; }
        getTypeFamilies() { const fx = FIXED_ENT_COMPS[this._e.typeId]; if (fx) return fx[1].slice(); return JSON.parse(N.einfo(this._e._r(), "families") || "[]"); }
        hasTypeFamily(f) { return this.getTypeFamilies().includes(String(f)); }
    }
    class EntityItemComponent extends EComp {
        static get componentId() { return "minecraft:item"; }
        get itemStack() { const j = N.einfo(this._e._r(), "item"); return j ? ItemStack._from(JSON.parse(j)) : undefined; }
    }
    class EntityOnFireComponent extends EComp {
        static get componentId() { return "minecraft:onfire"; }
        get onFireTicksRemaining() { return this._e._f(F.fireticks); }
    }
    // 飛び道具: owner・shoot はサーバーの矢などに効く。ほかの値は定義（projectile 部品）を読み、書いた値はその物の間だけ覚える（飛び方には効かない）
    const PROJ_KEYS = [["airInertia", "inertia", 0.99], ["catchFireOnHurt", "catch_fire", false], ["critParticlesOnProjectileHurt", "crit_particle_on_hurt", false],
        ["destroyOnProjectileHurt", "destroy_on_hurt", false], ["gravity", "gravity", 0.05], ["hitEntitySound", "hit_sound", undefined], ["hitGroundSound", "hit_ground_sound", undefined],
        ["hitParticle", "particle", "iconcrack"], ["lightningStrikeOnHit", "lightning", false], ["liquidInertia", "liquid_inertia", 0.6], ["onFireTime", "on_fire_time", 5],
        ["shouldBounceOnHit", "should_bounce", false], ["stopOnHit", "stop_on_hurt", false]];
    // 定義に書いていない音（BDS 1.26.70.3 の値）
    const LAND = { hitEntitySound: "land", hitGroundSound: "land" };
    const PROJ_SND = { "minecraft:arrow": { hitGroundSound: "bow.hit" }, "minecraft:splash_potion": LAND, "minecraft:lingering_potion": LAND, "minecraft:xp_bottle": LAND };
    class EntityProjectileComponent extends EComp {
        static get componentId() { return "minecraft:projectile"; }
        get owner() {
            const j = N.proj_owner(this._e._r());
            if (!j) return undefined;
            const [id, pl] = JSON.parse(j);
            return entityOf(id, pl ? "player" : "entity");
        }
        set owner(v) { N.proj_set_owner(this._e._r(), v?._id ?? ""); }
        shoot(v, o) {
            const u = +(o?.uncertainty ?? 0);
            let { x, y, z } = v;
            if (u > 0) { const k = u * 0.0075; x += (Math.random() - 0.5) * 2 * k; y += (Math.random() - 0.5) * 2 * k; z += (Math.random() - 0.5) * 2 * k; }
            N.impulse(this._e._r(), x, y, z, false);
        }
    }
    for (const [n, k, d] of PROJ_KEYS) Object.defineProperty(EntityProjectileComponent.prototype, n, {
        get() { const s = this._e._proj; if (s && n in s) return s[n]; const v = PROJ_SND[this._e.typeId]?.[n] ?? this._c[k]; return v === undefined ? d : typeof d === "number" ? num(v, d) : typeof d === "boolean" ? !!v : v; },
        set(v) { this._e._need(); (this._e._proj ??= {})[n] = v ?? undefined; },
        configurable: true,
    });
    const PROJ_TYPES = /arrow|trident|snowball|ice_ball|egg|ender_pearl|fireball|potion|wind_charge|fishing_hook|llama_spit|shulker_bullet|xp_bottle|wither_skull|dragon_fireball|thrown/;

    // ---- getComponent の表: 名前 → (ent, 今の部品, プレイヤーか) → 部品か undefined ----
    const has = (ent, c, id) => own(c, id);
    const flagOr = (code) => (ent, c, id, isP) => (!isP && (own(c, id) || ent._b(code)));
    class EntityEnderInventoryComponent extends EntityComponent {
        static get componentId() { return "minecraft:ender_inventory"; }
        get container() { this._e._need(); return new Container(6, this._e._id); }
    }
    const ENT_COMP = {
        "minecraft:health": (e, c, id) => (e.typeId === "minecraft:item" || NO_MOVE.test(e.typeId) ? undefined : new EntityHealthComponent(e)),
        "minecraft:movement": (e, c, id) => (e.typeId === "minecraft:item" || PROJ_TYPES.test(e.typeId) || NO_MOVE.test(e.typeId) ? undefined : new EntityMovementComponent(e, id)),
        // BDS 1.26.66: json に書いていなくても、動くもの（プレイヤー・豚）は持っている（既定 0.02。12/8 ent-probe）
        "minecraft:lava_movement": (e, c, id) => (own(c, id) || (e.typeId !== "minecraft:item" && !PROJ_TYPES.test(e.typeId) && !NO_MOVE.test(e.typeId)) ? new EntityLavaMovementComponent(e, id) : undefined),
        "minecraft:underwater_movement": (e, c, id) => (own(c, id) || (e.typeId !== "minecraft:item" && !PROJ_TYPES.test(e.typeId) && !NO_MOVE.test(e.typeId)) ? new EntityUnderwaterMovementComponent(e, id) : undefined),
        "minecraft:player.hunger": (e, c, id, isP) => (isP ? new EntityHungerComponent(e, id) : undefined),
        // エンダーチェストの中身（プレイヤーだけ。サーバーが持つ 27 か所。Container の kind 6）
        "minecraft:ender_inventory": (e, c, id, isP) => (isP ? new EntityEnderInventoryComponent(e, id) : undefined),
        "minecraft:player.saturation": (e, c, id, isP) => (isP ? new EntitySaturationComponent(e, id) : undefined),
        "minecraft:player.exhaustion": (e, c, id, isP) => (isP ? new EntityExhaustionComponent(e, id) : undefined),
        "minecraft:riding": (e, c, id, isP) => ((isP ? e._f(F.ride) >= 0 : NR.einfo2(e._r(), "mount") !== "") ? new EntityRidingComponent(e, id) : undefined),
        "minecraft:rideable": (e, c, id) => (own(c, id) ? new EntityRideableComponent(e, id) : undefined),
        "minecraft:tameable": (e, c, id) => (own(c, id) ? new EntityTameableComponent(e, id) : undefined),
        "minecraft:tamemount": (e, c, id) => (own(c, id) ? new EntityTameMountComponent(e, id) : undefined),
        // 家族の無いもの（エンダークリスタルなど）には部品が無い（BDS 1.26.70.3）
        "minecraft:type_family": (e, c, id) => (FIXED_ENT_COMPS[e.typeId]?.[1].length || JSON.parse(N.einfo(e._r(), "families") || "[]").length ? new EntityTypeFamilyComponent(e, id) : undefined),
        "minecraft:item": (e, c, id) => (e.typeId === "minecraft:item" ? new EntityItemComponent(e, id) : undefined),
        "minecraft:onfire": (e, c, id) => (e._b(F.fire) ? new EntityOnFireComponent(e, id) : undefined),
        "minecraft:projectile": (e, c, id) => (own(c, id) || PROJ_TYPES.test(e.typeId) ? new EntityProjectileComponent(e, id) : undefined),
        "minecraft:addrider": (e, c, id) => (own(c, id) ? new EntityAddRiderComponent(e, id) : undefined),
        "minecraft:ageable": (e, c, id) => (own(c, id) ? new EntityAgeableComponent(e, id) : undefined),
        "minecraft:breathable": (e, c, id, isP) => (own(c, id) || isP ? new EntityBreathableComponent(e, id) : undefined),
        "minecraft:healable": (e, c, id) => (own(c, id) ? new EntityHealableComponent(e, id) : undefined),
        "minecraft:leashable": (e, c, id) => (own(c, id) ? new EntityLeashableComponent(e, id) : undefined),
        "minecraft:strength": (e, c, id) => (own(c, id) ? new EntityStrengthComponent(e, id) : undefined),
        "minecraft:npc": (e, c, id) => (own(c, id) ? new EntityNpcComponent(e, id) : undefined),
        "minecraft:is_baby": flagOr(F.baby), "minecraft:is_charged": flagOr(F.charged), "minecraft:is_tamed": flagOr(F.tamed), "minecraft:is_sheared": flagOr(F.sheared), "minecraft:is_saddled": flagOr(F.saddled),
        "minecraft:is_chested": flagOr(F.chested), "minecraft:is_illager_captain": (e) => e._b(F.captain), "minecraft:is_ignited": flagOr(F.ignited),
        "minecraft:can_fly": (e, c, id, isP) => (isP ? e._b(F.fly) : own(c, id)),
        "minecraft:fire_immune": (e, c, id, isP) => own(c, id),
        // 定義（components/component_groups）があるものは、今の部品にあるときだけ（BDS 1.26.70: 色のグループを入れていない knw:pet_cat などは無い。12/12）
        "minecraft:variant": (e, c, id, isP) => !isP && (own(c, id) || (!compDef(e.typeId) && e._f(F.variant) !== 0)),
        "minecraft:mark_variant": (e, c, id, isP) => !isP && (own(c, id) || e._f(F.mark) !== 0),
        "minecraft:color": (e, c, id, isP) => !isP && (own(c, id) || e._f(F.color) !== 0),
    };
    for (const [id, C] of Object.entries(MARKS)) { const f = ENT_COMP[id] ?? has; ENT_COMP[id] = (e, c, i, isP) => (f(e, c, i, isP) === true ? new C(e, i) : undefined); }
    for (const [id, C] of Object.entries(VALUES)) { const f = ENT_COMP[id] ?? has; ENT_COMP[id] = (e, c, i, isP) => (f(e, c, i, isP) === true ? new C(e, i) : undefined); }
    for (const T of [MOVES, NAVS]) for (const [id, C] of Object.entries(T)) ENT_COMP[id] = (e, c, i) => (own(c, i) ? new C(e, i) : undefined);
    // can_fly などの印（上の関数は true/false を返す）を部品にする
    for (const id of ["minecraft:can_fly", "minecraft:fire_immune"]) { const f = ENT_COMP[id]; const C = MARKS[id]; ENT_COMP[id] = (e, c, i, isP) => (f(e, c, i, isP) ? new C(e, i) : undefined); }

    // Entity.getComponent の本体（持ち物・装備・カーソルは 20-inventory.js の component）
    // BDS 1.26.70 で投げ物・TNT などが持つ部品と家族（資源4 で spawnEntity して測った 12/12）。ここにある種類は、この部品だけを返す
    const FIXED_ENT_COMPS = {"minecraft:xp_orb":[["minecraft:type_family"],["inanimate"]],"minecraft:falling_block":[[],[]],"minecraft:area_effect_cloud":[[],[]],"minecraft:eye_of_ender_signal":[[],[]],"minecraft:evocation_fang":[[],[]],"minecraft:arrow":[["minecraft:projectile","minecraft:type_family"],["arrow","projectile"]],"minecraft:egg":[["minecraft:projectile","minecraft:type_family"],["egg","projectile"]],"minecraft:fireworks_rocket":[["minecraft:type_family"],["fireworks_rocket","projectile"]],"minecraft:ice_ball":[["minecraft:projectile","minecraft:type_family"],["ice_ball","projectile"]],"minecraft:snowball":[["minecraft:projectile","minecraft:type_family"],["projectile","snowball"]],"minecraft:splash_potion":[["minecraft:projectile","minecraft:type_family"],["projectile","splash_potion"]],"minecraft:tnt":[["minecraft:type_family"],["inanimate","tnt"]],"minecraft:wind_charge_projectile":[["minecraft:projectile","minecraft:type_family"],["projectile","wind_charge","wind_charge_projectile"]],"minecraft:xp_bottle":[["minecraft:projectile","minecraft:type_family"],["projectile","xp_bottle"]]};
    // 組（component_groups）を名前で選ぶと余分に出る部品（BDS 1.26.70.3 で 115 種の大人と子供を比べた 12/22）: [いつも, 子供のとき, 大人のとき]
    const COMP_HIDE = {
        spider: ["addrider"], ravager: ["addrider is_stunned"], strider: ["", "rideable tamemount"], zombie_horse: ["addrider", "rideable tamemount leashable"],
        camel: ["", "inventory"], ocelot: ["", "rideable"], trader_llama: ["", "rideable tamemount"], drowned: ["", "is_shaking"], frostbite: ["", "is_shaking"], husk: ["", "is_shaking"], zombie: ["", "is_shaking"],
        skeleton: ["is_shaking"], zombie_villager: ["is_shaking mark_variant skin_id"], zombie_villager_v2: ["is_shaking mark_variant"], villager: ["mark_variant skin_id"], bee: ["mark_variant"],
        creaking: ["fire_immune"], wolf: ["variant"], goat: ["variant"], sulfur_cube: ["leashable"], donkey: ["", "rideable tamemount"], horse: ["", "rideable tamemount"],
        mule: ["", "rideable tamemount"], skeleton_horse: ["", "rideable tamemount"], llama: ["", "rideable tamemount"], pig: ["", "rideable"], piglin: ["", "variant"],
    };
    for (const k of Object.keys(COMP_HIDE)) COMP_HIDE["minecraft:" + k] = COMP_HIDE[k].map((x) => new Set(x.split(" ").filter(Boolean).map((n) => "minecraft:" + n)));
    // 逆に足りない部品
    const COMP_ADD = { "minecraft:camel_husk": { "minecraft:leashable": {} }, "minecraft:zombie_nautilus": { "minecraft:tameable": { probability: 0.33 } } };
    function entComponent(ent, name, quiet) {
        const n = name.includes(":") ? name : "minecraft:" + name;
        const fx = FIXED_ENT_COMPS[ent.typeId];
        if (fx && !fx[0].includes(n)) return undefined;
        const mk = ENT_COMP[n];
        if (!mk) {
            if (n === "minecraft:inventory" || n === "minecraft:equippable" || n === "minecraft:cursor_inventory") {
                const isP = ent.typeId === "minecraft:player";
                if (!isP && n !== "minecraft:inventory") return undefined; // 装備・カーソルはプレイヤーだけ（BDS 1.26.66）
                return component(ent, n, true);
            }
            if (quiet) return undefined;
            // 独自の部品・知らない名前（BDS も undefined。部品は 87/87 そろっている）
            return undefined;
        }
        if (ent._r() < 0) return undefined;
        const hd = COMP_HIDE[ent.typeId];
        if (hd && (hd[0].has(n) || (hd[1]?.size && hd[1].has(n) && ent._b(F.baby)) || (hd[2]?.size && hd[2].has(n) && !ent._b(F.baby)))) return undefined;
        if (n === "minecraft:rideable" && ent.typeId === "minecraft:nautilus" && !ent._b(F.tamed)) return undefined;
        return mk(ent, compsOf(ent), n, ent.typeId === "minecraft:player");
    }
    const ENT_COMP_IDS = Object.keys(ENT_COMP).concat(["minecraft:inventory", "minecraft:equippable", "minecraft:cursor_inventory"]);
    // 20-inventory.js の component() が先に見る表（値が undefined なら「その部品は無い」）
    const ENTITY_COMPONENTS = {};
    for (const n of Object.keys(ENT_COMP)) ENTITY_COMPONENTS[n] = (ent) => entComponent(ent, n, true);

    // ---- 種類（EntityTypes・EffectTypes） ----
    class EntityType {
        constructor(id) { Object.defineProperty(this, "_id", { value: id }); }
        get id() { return this._id; }
        get localizationKey() { return `entity.${this.id.replace(/^minecraft:/, "")}.name`; }
    }
    let entTypeList = null;
    const entTypes = new Map();
    class EntityTypes {
        static get(id) {
            const t = fullId(id);
            let e = entTypes.get(t);
            if (e === undefined) { e = NR.etype_ok(t) ? new EntityType(t) : null; entTypes.set(t, e); }
            return e ?? undefined;
        }
        static getAll() { entTypeList ??= JSON.parse(NR.etype_all()).map((t) => EntityTypes.get(t)).filter(Boolean); return entTypeList.slice(); }
    }
    class EffectType {
        constructor(n) { Object.defineProperty(this, "_n", { value: n }); }
        getName() { return "minecraft:" + this._n; }
    }
    const effTypes = new Map();
    class EffectTypes {
        static get(id) {
            const n = String(id).replace(/^minecraft:/, "");
            let e = effTypes.get(n);
            if (e === undefined) { e = NR.effect_ok(n) ? new EffectType(n) : null; effTypes.set(n, e); }
            return e ?? undefined;
        }
        static getAll() { return JSON.parse(NR.effect_all()).map((n) => EffectTypes.get(n)).filter(Boolean); }
    }
    class EntityHealSource { constructor(cause) { Object.defineProperty(this, "_c", { value: cause }); } get cause() { return this._c; } }

    // ---- エラー（BDS と同じ名前） ----
    const InvalidEntityError = karoErrClass("InvalidEntityError");
    const InvalidEntityComponentError = karoErrClass("InvalidEntityComponentError");
    const EntitySpawnError = karoErrClass("EntitySpawnError");

    exportApi(S, { EntityEnderInventoryComponent });
    exportApi(S, {
        Effect, EComp: undefined, Trigger, EntityAddRiderComponent, EntityAgeableComponent, EntityBreathableComponent, EntityDefinitionFeedItem, FeedItem, FeedItemEffect,
        EntityHealableComponent, EntityLeashableComponent, EntityBaseMovementComponent, EntityMovementGlideComponent, EntityMovementSwayComponent, EntityNavigationComponent,
        EntityNpcComponent, EntityStrengthComponent, EntityMovementComponent, EntityLavaMovementComponent, EntityUnderwaterMovementComponent, EntityHungerComponent,
        EntitySaturationComponent, EntityExhaustionComponent, EntityRidingComponent, EntityRideableComponent, Seat, EntityTameableComponent, EntityTameMountComponent,
        EntityTypeFamilyComponent, EntityItemComponent, EntityOnFireComponent, EntityProjectileComponent, EntityType, EntityTypes, EffectType, EffectTypes, EntityHealSource,
        InvalidEntityError, InvalidEntityComponentError, EntitySpawnError,
        ...Object.fromEntries([...Object.values(MARKS), ...Object.values(VALUES), ...Object.values(MOVES), ...Object.values(NAVS)].map((C) => [C.name, C])),
    });
    delete EXPORT[S].EComp;
