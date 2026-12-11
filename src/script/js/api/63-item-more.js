// ScriptAPI の JS 側の一部（63-item-more.js、C アイテムの残り）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 独自コンポーネント（ItemComponentRegistry）・タグ・堆肥・ポーション（Potions）・アイテムまわりのエラー。Rust 側は host/item_more.rs。
// system（61-system.js）を使うので、その後ろに置く。
    // before の中でも読めるよう、読むだけの関数は元のまま取っておく（99-hooks.js が書く関数を包む前）
    const N_item_meta = N.item_meta;
    const itemMetas = new Map();
    // [独自コンポーネント {名前: params}, タグ, 堆肥の確率（-1 なし）]（種類ごとに 1 回だけ聞く）
    function itemMeta(t) {
        let m = itemMetas.get(t);
        if (m === undefined) { m = JSON.parse(N_item_meta(t)); itemMetas.set(t, m); }
        return m;
    }

    // ---- 独自コンポーネント ----
    // CustomComponentParameters はブロック（1 人目）と同じクラス。先にあればそれを使い、無ければここで作る（形は同じ: new C(params)）
    class CustomComponentParameters {
        constructor(p) { Object.defineProperty(this, "_p", { value: p }); }
        get params() { return this._p; }
    }
    const ccParams = (p) => new (EXPORT[S]?.CustomComponentParameters ?? CustomComponentParameters)(p);
    class ItemCustomComponentInstance extends ItemComponent {
        get customComponentParameters() { return ccParams(itemMeta(this._it._d.t)[0][this._id]); }
    }
    // アドオンの物には BDS 1.26.70.3 でいつも block_dynamic_properties と block_entity_storage が付く（バニラの物には無い）。
    // 置いたブロックへ値や生き物を持ち越す仕組み。KDS はブロックへは持ち越さず、値はその ItemStack の中だけで持つ
    class ItemBlockDynamicPropertiesComponent extends ItemComponent {
        static get componentId() { return "minecraft:block_dynamic_properties"; }
        get _m() { return this._it._d.bdp ?? (this._it._d.bdp = {}); }
        get(k) { return this._m[String(k)]; }
        set(k, v) { if (v === undefined) delete this._m[String(k)]; else this._m[String(k)] = v; }
        totalByteCount() { let n = 0; for (const [k, v] of Object.entries(this._m)) n += k.length + (typeof v === "string" ? v.length : typeof v === "object" ? 12 : 8); return n; }
    }
    class ItemBlockEntityStorageComponent extends ItemComponent {
        static get componentId() { return "minecraft:block_entity_storage"; }
        getEntities() { return []; }
        release(id) { throw new Error(`No stored entity with id ${id}`); }
    }
    const addonItem = (t) => !t.startsWith("minecraft:");
    const ItemCustomComponentAlreadyRegisteredError = karoErrClass("ItemCustomComponentAlreadyRegisteredError");
    const ItemCustomComponentReloadNewComponentError = karoErrClass("ItemCustomComponentReloadNewComponentError");
    const ItemCustomComponentReloadNewEventError = karoErrClass("ItemCustomComponentReloadNewEventError");
    const ItemCustomComponentReloadVersionError = karoErrClass("ItemCustomComponentReloadVersionError");
    const itemCustom = new Map(); // 名前 → ItemCustomComponent
    let registryOpen = false;
    class ItemComponentRegistry {
        registerCustomComponent(name, c) {
            name = String(name);
            if (!registryOpen) throw new KaroError("ItemComponentRegistry can only be used during startup");
            checkNamespace(name); // BDS 1.26.66 は NamespaceNameError（CustomComponentNameError ではない。12/8 cc-probe）
            if (!/^[^:]+:[^:]+$/.test(name)) throw new (EXPORT[S]?.CustomComponentNameError ?? karoErrClass("CustomComponentNameError"))(`Invalid custom component name '${name}'`, { reason: 1 });
            if (itemCustom.has(name)) throw new ItemCustomComponentAlreadyRegisteredError(`Custom component '${name}' is already registered`);
            itemCustom.set(name, c ?? {});
        }
    }
    // startup の Signal を包んで itemComponentRegistry を差し替える（99-hooks.js は触らない。blockComponentRegistry と同じやり方）
    {
        const sig = system._before.startup;
        const fire0 = sig._fire;
        sig._fire = function (ev, f) {
            const reg = new ItemComponentRegistry();
            if (ev && typeof ev === "object") ev.itemComponentRegistry = reg;
            registryOpen = true;
            try { return fire0.call(this, ev, f); } finally { registryOpen = false; hookItemCustom(); }
        };
    }
    // イベントの引数のクラス（中身は素の値。instanceof のため）
    // イベントの引数のクラス（値は _v に持ち、読むだけの欄は getter。durabilityDamage・itemStack など書ける欄は setter も）
    const ITEM_EV = {};
    for (const [n, keys, rw] of [["ItemComponentUseEvent", ["itemStack", "source"]], ["ItemComponentUseOnEvent", ["source", "usedOnBlockPermutation", "block", "blockFace", "faceLocation", "itemStack"]],
        ["ItemComponentCompleteUseEvent", ["itemStack", "source"]], ["ItemComponentReleaseUseEvent", ["itemStack", "remainingUseDuration", "source"]], ["ItemComponentConsumeEvent", ["itemStack", "source"]], ["ItemComponentHitEntityEvent", ["attackingEntity", "hadEffect", "hitEntity", "itemStack"]],
        ["ItemComponentMineBlockEvent", ["block", "itemStack", "minedBlockPermutation", "source"]], ["ItemComponentBeforeDurabilityDamageEvent", ["attackingEntity", "hitEntity"], ["durabilityDamage", "itemStack"]]]) {
        const C = { [n]: class { constructor(v) { Object.defineProperty(this, "_v", { value: v }); } } }[n];
        for (const k of keys) Object.defineProperty(C.prototype, k, { get() { return this._v[k]; }, configurable: true });
        for (const k of rw ?? []) Object.defineProperty(C.prototype, k, { get() { return this._v[k]; }, set(x) { this._v[k] = x; }, configurable: true });
        ITEM_EV[n] = C;
    }
    const CB_EV = { onUse: "ItemComponentUseEvent", onUseOn: "ItemComponentUseOnEvent", onCompleteUse: "ItemComponentCompleteUseEvent", onReleaseUse: "ItemComponentReleaseUseEvent", onConsume: "ItemComponentConsumeEvent",
        onHitEntity: "ItemComponentHitEntityEvent", onMineBlock: "ItemComponentMineBlockEvent", onBeforeDurabilityDamage: "ItemComponentBeforeDurabilityDamageEvent" };
    // そのアイテムの独自コンポーネントのうち、cb を持つものを呼ぶ
    function callCustom(item, cb, ev0) {
        if (!item) return;
        const ev = new ITEM_EV[CB_EV[cb]](ev0);
        const cc = itemMeta(item.typeId)[0];
        for (const n in cc) {
            const c = itemCustom.get(n);
            const f = c?.[cb];
            if (typeof f !== "function") continue;
            try { f.call(c, ev, ccParams(cc[n])); } catch (e) { console.error(`[${n}.${cb}]`, e); }
        }
    }
    let itemHooked = false;
    // 登録された中に cb があるイベントだけ購読する（購読が無ければ Rust はイベントを作らない）
    function hookItemCustom() {
        if (itemHooked || itemCustom.size === 0) return;
        itemHooked = true;
        const want = (cb) => [...itemCustom.values()].some((c) => typeof c?.[cb] === "function");
        const W = world._after;
        if (want("onUse")) W.itemUse.subscribe((e) => callCustom(e.itemStack, "onUse", { itemStack: e.itemStack, source: e.source }));
        if (want("onUseOn")) W.playerInteractWithBlock.subscribe((e) => {
            const it = e.beforeItemStack ?? e.itemStack;
            callCustom(it, "onUseOn", { source: e.player, block: e.block, blockFace: e.blockFace, faceLocation: e.faceLocation, itemStack: it, usedOnBlockPermutation: e.block?.permutation });
        });
        if (want("onCompleteUse") || want("onConsume")) W.itemCompleteUse.subscribe((e) => {
            callCustom(e.itemStack, "onCompleteUse", { itemStack: e.itemStack, source: e.source });
            if (e.itemStack && (itemInfo(e.itemStack.typeId)?.[3] || /potion|milk_bucket|ominous_bottle/.test(e.itemStack.typeId))) callCustom(e.itemStack, "onConsume", { itemStack: e.itemStack, source: e.source });
        });
        // 弓などを離したとき。remainingUseDuration は itemReleaseUse の useDuration（BDS が itemReleaseUse に渡す残り tick と同じ数のつもり。未確認）
        if (want("onReleaseUse")) W.itemReleaseUse.subscribe((e) => callCustom(e.itemStack, "onReleaseUse", { itemStack: e.itemStack, remainingUseDuration: e.useDuration, source: e.source }));
        if (want("onHitEntity")) W.entityHitEntity.subscribe((e) => {
            const a = e.damagingEntity;
            const it = a?.getComponent?.("minecraft:equippable")?.getEquipment?.("Mainhand");
            callCustom(it, "onHitEntity", { attackingEntity: a, hitEntity: e.hitEntity, hadEffect: true, itemStack: it });
        });
        if (want("onMineBlock")) W.playerBreakBlock.subscribe((e) => {
            callCustom(e.itemStackBeforeBreak, "onMineBlock", { block: e.block, itemStack: e.itemStackBeforeBreak, minedBlockPermutation: e.brokenBlockPermutation, source: e.player });
        });
        // 殴って耐久が減る直前に Rust（survival::wear_on_hit）がその場で呼ぶ。返すのは書き換えたあとの durabilityDamage
        if (want("onBeforeDurabilityDamage")) {
            const ent = (d) => { if (!d?.id) return undefined; const e = entityOf(d.id, d.p ? "player" : "entity"); if (d.t) e._snap = d; return e; };
            globalThis.__karo_item_dd = (json, dd) => {
                const a = JSON.parse(json);
                const it = a.item ? ItemStack._from(a.item) : undefined;
                if (!it) return dd;
                const v = { attackingEntity: ent(a.by), hitEntity: ent(a.hit), itemStack: it, durabilityDamage: dd };
                // BDS は restricted execution（世界を書き換える関数は使えない）。ほかの before と同じく roDepth（99-hooks.js）で止める
                roDepth++;
                try { callCustom(it, "onBeforeDurabilityDamage", v); } finally { roDepth--; }
                const n = Number(v.durabilityDamage);
                return Number.isFinite(n) ? Math.trunc(n) : dd;
            };
            N.idd_on();
        }
    }

    // ---- 堆肥・アイテムの中の入れ物 ----
    class ItemCompostableComponent extends ItemComponent {
        static get componentId() { return "minecraft:compostable"; }
        get compostingChance() { return Math.round(itemMeta(this._it._d.t)[2] * 100); }
    }
    ITEM_COMPONENTS["minecraft:compostable"] = (it) => (itemMeta(it._d.t)[2] >= 0 ? new ItemCompostableComponent(it, "minecraft:compostable") : undefined);

    // ---- ポーション（Potions）。データ値の並びは 20-inventory.js の POTIONS（名前は vanilla-data の MinecraftPotionEffectTypes に合わせる） ----
    let potionTicks = null; // 名前 → 効果の長さ（BDS 1.26.70.3 の Potions.getAllEffectTypes()）
    const potionId = (n) => "minecraft:" + n.replace("night_vision", "nightvision");
    class PotionEffectType { constructor(id, m) { Object.defineProperty(this, "_id", { value: id }); Object.defineProperty(this, "_m", { value: m }); } get id() { return this._id; } get durationTicks() { return (potionTicks ??= new Map(JSON.parse(N.potions_bds()))).get(this._id); } }
    class PotionDeliveryType { constructor(id, item) { Object.defineProperty(this, "_id", { value: id }); Object.defineProperty(this, "_i", { value: item }); } get id() { return this._id; } }
    const POTION_TYPES = new Map(POTIONS.map((n, i) => [potionId(n), new PotionEffectType(potionId(n), i)]));
    const DELIVERY = new Map([["Consume", "minecraft:potion"], ["ThrownSplash", "minecraft:splash_potion"], ["ThrownLingering", "minecraft:lingering_potion"]].map(([k, v]) => [k, new PotionDeliveryType(k, v)]));
    const InvalidPotionEffectTypeError = karoErrClass("InvalidPotionEffectTypeError");
    const InvalidPotionDeliveryTypeError = karoErrClass("InvalidPotionDeliveryTypeError");
    class Potions {
        static getAllEffectTypes() { return [...POTION_TYPES.values()]; }
        static getAllDeliveryTypes() { return [...DELIVERY.values()]; }
        static getEffectType(id) { return POTION_TYPES.get(fullId(id)); }
        static getDeliveryType(id) { return DELIVERY.get(String(id)); }
        static resolve(e, d) {
            const et = e instanceof PotionEffectType ? e : POTION_TYPES.get(fullId(e));
            if (!et) throw new InvalidPotionEffectTypeError(`PotionEffectType <${e}> does not exist. Prefer to use MinecraftPotionEffectTypes enum.`); // BDS 1.26.70.3 の文
            const dt = d instanceof PotionDeliveryType ? d : DELIVERY.get(String(d));
            if (!dt) throw new InvalidPotionDeliveryTypeError(`PotionDeliveryType <${d}> does not exist. Prefer to use MinecraftPotionDeliveryTypes enum.`);
            const it = new ItemStack(dt._i, 1);
            if (et._m) it._d.m = et._m;
            return it;
        }
    }
    // ItemPotionComponent も同じ物を返す（long_・strong_ を残す）
    // 水のポーション（効果なし）は BDS 1.26.70.3 で読むと投げる（"Failed to get property 'potionEffectType'."）。ありふれた・濃厚・奇妙は未確認
    Object.defineProperty(ItemPotionComponent.prototype, "potionEffectType", { get() { const m = this._it._d.m ?? 0; if (m === 0) throw new Error("Failed to get property 'potionEffectType'."); return [...POTION_TYPES.values()][m] ?? POTION_TYPES.get("minecraft:water"); }, configurable: true, enumerable: true });
    Object.defineProperty(ItemPotionComponent.prototype, "potionDeliveryType", { get() { for (const d of DELIVERY.values()) if (d._i === this._it._d.t) return d; return DELIVERY.get("Consume"); }, configurable: true });

    // ---- アイテムの中の入れ物（バンドル 64・シュルカーボックス 27）。その ItemStack の写しの中身を読み書きする（入れ物に戻すのは setItem） ----
    const N_iinv = N.iinv;
    class ItemContainer extends Container {
        constructor(it) { super(-1, ""); Object.defineProperty(this, "_it", { value: it }); }
        _all() { return JSON.parse(N_iinv(this._it._to())); }
        get isValid() { return this._all()[0] >= 0; }
        get size() { const n = this._all()[0]; if (n < 0) invalid("Container"); return n; }
        get emptySlotsCount() { return this._list().filter((x) => x === null).length; }
        get weight() { if (!/bundle$/.test(this._it._d.t)) return 0; let w = 0; for (const d of this._list()) if (d) w += Math.ceil(64 / Math.max(1, itemInfo(d.t)?.[0] ?? 64)) * d.n; return w; }
        _list() { return this._all()[1]; }
        getItem(slot) { const d = this._list()[this._slot(slot)]; return d ? ItemStack._from(d) : undefined; }
        setItem(slot, item) {
            if (item !== undefined && item !== null && !(item instanceof ItemStack)) throw new TypeError("setItem: itemStack");
            const r = N.iinv_set(this._it._to(), this._slot(slot), item ? item._to() : "");
            if (!r) invalid("Container");
            if (r[0] === "!") throw new ItemErr.ContainerRulesError(r.slice(1), { reason: "BannedItemStack" });
            this._it._d = JSON.parse(r);
        }
        addItem(item) {
            let left = item.amount;
            const l = this._list();
            for (let i = 0; i < l.length && left > 0; i++) {
                const d = l[i];
                if (d && ItemStack._from(d).isStackableWith(item)) {
                    const n = Math.min(left, item.maxAmount - d.n);
                    if (n > 0) { const x = ItemStack._from(d); x._d.n += n; this.setItem(i, x); left -= n; }
                }
            }
            for (let i = 0; i < l.length && left > 0; i++) {
                if (l[i] !== null) continue;
                const x = item.clone(); x._d.n = Math.min(left, item.maxAmount); this.setItem(i, x); left -= x._d.n;
            }
            if (left === 0) return undefined;
            const r = item.clone(); r._d.n = left; return r;
        }
        clearAll() { const l = this._list(); for (let i = 0; i < l.length; i++) if (l[i] !== null) this.setItem(i, undefined); }
    }
    class ItemInventoryComponent extends ItemComponent {
        static get componentId() { return "minecraft:inventory"; }
        get container() { return new ItemContainer(this._it); }
    }

    // ---- タグ・独自コンポーネント・待ち（ItemStack / ItemCooldownComponent の残り） ----
    // バニラの物のタグは BDS 1.26.70.3 で測った表（79 種。前は 19 種しか持っていなかった）
    const itemTags = (t) => bdsItem(t)?.[5] ?? itemMeta(t)[1];
    ItemStack.prototype.getTags = function () { return itemTags(this._d.t).slice(); };
    ItemStack.prototype.hasTag = function (t) { return itemTags(this._d.t).includes(String(t)); };
    {
        const gc0 = ItemStack.prototype.getComponent, hc0 = ItemStack.prototype.hasComponent, gcs0 = ItemStack.prototype.getComponents;
        ItemStack.prototype.getComponent = function (name) {
            const n = String(name);
            if (!n.startsWith("minecraft:") && n.includes(":")) return own(itemMeta(this._d.t)[0], n) ? new ItemCustomComponentInstance(this, n) : undefined;
            if (n === "minecraft:block_dynamic_properties" || n === "block_dynamic_properties") return addonItem(this._d.t) ? new ItemBlockDynamicPropertiesComponent(this, "minecraft:block_dynamic_properties") : undefined;
            if (n === "minecraft:block_entity_storage" || n === "block_entity_storage") return addonItem(this._d.t) ? new ItemBlockEntityStorageComponent(this, "minecraft:block_entity_storage") : undefined;
            if (n === "minecraft:inventory" || n === "inventory") return (/shulker_box|bundle$/.test(this._d.t) && !globalThis.__karoItemReplaced?.(this._d.t)) ? new ItemInventoryComponent(this, "minecraft:inventory") : undefined;
            return gc0.call(this, name);
        };
        ItemStack.prototype.hasComponent = function (name) {
            const n = String(name);
            if (!n.startsWith("minecraft:") && n.includes(":")) return own(itemMeta(this._d.t)[0], n);
            if (/^(minecraft:)?block_(dynamic_properties|entity_storage)$/.test(n)) return addonItem(this._d.t);
            if (n === "minecraft:inventory" || n === "inventory") return (/shulker_box|bundle$/.test(this._d.t) && !globalThis.__karoItemReplaced?.(this._d.t));
            return hc0.call(this, name);
        };
        ItemStack.prototype.getComponents = function () {
            const l = gcs0.call(this).concat(Object.keys(itemMeta(this._d.t)[0]).map((n) => new ItemCustomComponentInstance(this, n)));
            if ((/shulker_box|bundle$/.test(this._d.t) && !globalThis.__karoItemReplaced?.(this._d.t))) l.push(new ItemInventoryComponent(this, "minecraft:inventory"));
            if (addonItem(this._d.t)) l.unshift(new ItemBlockDynamicPropertiesComponent(this, "minecraft:block_dynamic_properties"), new ItemBlockEntityStorageComponent(this, "minecraft:block_entity_storage"));
            return l;
        };
    }
    ItemCooldownComponent.prototype.getCooldownTicksRemaining = function (p) { return p instanceof Player ? p.getItemCooldown(this.cooldownCategory) : 0; };
    ItemCooldownComponent.prototype.startCooldown = function (p) { if (p instanceof Player) p.startItemCooldown(this.cooldownCategory, this.cooldownTicks); };

    // ---- エラー（BDS と同じ名前） ----
    const ItemErr = {};
    for (const n of ["InvalidItemStackError", "InvalidContainerError", "InvalidContainerSlotError", "ContainerRulesError", "BookError", "BookPageContentError",
        "EnchantmentLevelOutOfBoundsError", "EnchantmentTypeNotCompatibleError", "EnchantmentTypeUnknownIdError"]) ItemErr[n] = karoErrClass(n);

    if (!EXPORT[S]?.CustomComponentParameters) exportApi(S, { CustomComponentParameters });
    exportApi(S, {
        ItemInventoryComponent, ItemBlockDynamicPropertiesComponent, ItemBlockEntityStorageComponent, ItemCustomComponentInstance, ItemComponentRegistry, ItemCompostableComponent, Potions, PotionEffectType, PotionDeliveryType,
        InvalidPotionEffectTypeError, InvalidPotionDeliveryTypeError, ItemCustomComponentAlreadyRegisteredError, ItemCustomComponentReloadNewComponentError,
        ItemCustomComponentReloadNewEventError, ItemCustomComponentReloadVersionError, ...ItemErr, ...ITEM_EV,
    });
