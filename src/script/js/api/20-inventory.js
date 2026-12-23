// ScriptAPI の JS 側の一部（20-inventory.js、C 持ち物・アイテム）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。Rust 側は host/inventory.rs。
// アイテムの中身 _d（Rust の item_json と同じ形）: t 名前・n 数・m データ値・max 最大数・name 名前・lore 説明文・dmg 耐久の減り・dp 動的プロパティ・
//   lock ロック・keep 死んでも残る・ench [[番号, レベル]]・place/destroy 置ける/壊せるブロック・unb 壊れない・color 色・x ほかの NBT（16 進）。
    // ---- 表（名前ごとに 1 回だけ Rust に聞く） ----
    const fullId = (t) => { t = String(t); return t.includes(":") ? t : "minecraft:" + t; };
    const itemInfos = new Map();
    // [最大数, 最大耐久, 防具の場所, 食べ物, 道具, エンチャントの種類のビット, 防御]
    function itemInfo(t) {
        let i = itemInfos.get(t);
        if (i === undefined) { i = N.item_info(t); itemInfos.set(t, i); }
        return i;
    }
    // BDS 1.26.70.3 で測ったバニラの物の性質（host/inventory.rs の item_bds・src/game/bds_items.rs）。表に無い物（アドオンの物など）は null
    // [最大耐久(-1 なし), エンチャント可, 染められる, 食べ物の部品, クールダウン [組, tick] か 0, タグ, 重さ, 堆肥の確率, 付くエンチャント（, 区切り）]
    const bdsRows = new Map();
    // パックが新しい形式で定義し直したバニラの物（karoearth のバンドル・ウィンドチャージなど）。BDS ではバニラの部品が無くなる
    const replacedItems = new Map();
    function itemReplaced(t) { let r = replacedItems.get(t); if (r === undefined) replacedItems.set(t, r = !!(N.item_replaced && t.startsWith("minecraft:") && N.item_replaced(t))); return r; }
    globalThis.__karoItemReplaced = itemReplaced;
    function bdsItem(t) {
        let r = bdsRows.get(t);
        if (r === undefined) { const j = N.item_bds && !itemReplaced(t) ? N.item_bds(t) : ""; r = j ? JSON.parse(j) : null; if (r) { r[8] = new Set(r[8] ? r[8].split(",") : []); if (t === "minecraft:chorus_fruit" && N.item_legacy_over?.(t)) r[4] = null; } bdsRows.set(t, r); }
        return r;
    }
    let enchDefs = null; // 名前 → [番号, 名前, 最大, 道具のビット, 組]
    let enchById = null;
    function enchTable() {
        if (!enchDefs) {
            enchDefs = new Map(); enchById = new Map();
            for (const d of N.ench_defs()) { enchDefs.set(d[1], d); enchById.set(d[0], d); }
        }
        return enchDefs;
    }
    // バニラの localizationKey は BDS 1.26.66 で全部撮った表（item.<名>.name と違うものだけ。ブロックは tile.…）
    let itemLks = null;
    const itemLkAddon = new Map();
    const itemLk = (t) => {
        if (!t.startsWith("minecraft:") || itemReplaced(t)) { let k = itemLkAddon.get(t); if (k === undefined) itemLkAddon.set(t, k = N.item_lk_addon(t)); return k; }
        return (itemLks ??= JSON.parse(N.item_lks()))[t] ?? `item.${t.replace(/^minecraft:/, "")}.name`;
    };
    // setEquipment に入る物（BDS 1.26.66 で撮った）: 防具はその場所だけ。頭はくり抜いたカボチャ・頭蓋骨も（カボチャは不可）、胸はエリトラも。
    // 左手は盾・矢・不死のトーテム・ロケット花火・地図（空の地図は不可）・オウムガイの殻と allow_off_hand のアドオンの物だけ
    const HEAD_OK = new Set(["minecraft:carved_pumpkin", "minecraft:skeleton_skull", "minecraft:wither_skeleton_skull", "minecraft:zombie_head", "minecraft:player_head", "minecraft:creeper_head", "minecraft:dragon_head", "minecraft:piglin_head"]);
    const OFF_OK = new Set(["minecraft:shield", "minecraft:arrow", "minecraft:totem_of_undying", "minecraft:firework_rocket", "minecraft:filled_map", "minecraft:nautilus_shell"]);
    function equipOk(slot, t) {
        if (slot === "Mainhand") return true;
        const i = itemInfo(t);
        if (slot === "Offhand") return OFF_OK.has(t) || !!i?.[7];
        if (slot === "Head" && HEAD_OK.has(t)) return true;
        if (slot === "Chest" && t === "minecraft:elytra") return true;
        return i?.[2] === slot.toLowerCase();
    }
    // setCanDestroy・setCanPlaceOn の古い名前は仲間に広げる（BDS 1.26.66 で撮った分だけ。ほかの古い名前は確かめていない）
    const COLORS = ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"];
    const BLOCK_GROUPS = {
        stone: ["stone", "granite", "polished_granite", "diorite", "polished_diorite", "andesite", "polished_andesite"],
        dirt: ["dirt", "coarse_dirt"],
        sand: ["sand", "red_sand"],
        planks: ["oak_planks", "spruce_planks", "birch_planks", "jungle_planks", "acacia_planks", "dark_oak_planks"],
        log: ["oak_log", "spruce_log", "birch_log", "jungle_log"],
        wool: COLORS.map((c) => c + "_wool"),
        concrete: COLORS.map((c) => c + "_concrete"),
        stone_slab: ["smooth_stone_slab", "sandstone_slab", "petrified_oak_slab", "cobblestone_slab", "brick_slab", "stone_brick_slab", "quartz_slab", "nether_brick_slab"],
    };
    const enchName = (t) => String(typeof t === "string" ? t : t?.id ?? "").replace(/^minecraft:/, "");
    // BDS 1.26.66 と同じ名前・文のエラー（karoErrClass は 70-commands.js。呼ぶときには定義済み）
    const IErrs = {};
    // InvalidArgumentError は type を持つ（BDS 1.26.70.3: 型違い InvalidType・列挙に無い値 UnsupportedValue・ほか Unspecified）
    const ierr = (name, msg) => new (IErrs[name] ??= karoErrClass(name))(msg, name === "InvalidArgumentError" ? { type: /^Invalid type/.test(msg) ? "InvalidType" : /supported values/.test(msg) ? "UnsupportedValue" : "Unspecified" } : undefined);
    // BDS の数の書き方: int32 に入らない数は小数 2 桁
    const numFmt = (v) => (typeof v === "number" && Number.isInteger(v) && Math.abs(v) > 2147483648 ? v.toFixed(2) : v);
    const u8len = (s) => { let n = 0; for (const c of s) { const p = c.codePointAt(0); n += p < 0x80 ? 1 : p < 0x800 ? 2 : p < 0x10000 ? 3 : 4; } return n; };
    const argOut = (i, v, lo, hi) => ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [${i}]. Value: ${numFmt(v)}, Argument bounds: [${numFmt(lo)}, ${numFmt(hi)}]`);

    class EnchantmentType {
        constructor(id) {
            const n = enchName(id);
            const d = enchTable().get(n);
            if (!d) throw new KaroError("Unknown enchantment type ID.");
            Object.defineProperty(this, "_d", { value: d });
        }
        get id() { return this._d[1]; }
        get maxLevel() { return this._d[2]; }
    }
    const enchTypeCache = new Map();
    const enchType = (n) => { let t = enchTypeCache.get(n); if (!t) { t = new EnchantmentType(n); enchTypeCache.set(n, t); } return t; };
    class EnchantmentTypes {
        static get(id) { const n = enchName(id); return enchTable().has(n) ? enchType(n) : undefined; }
        // BDS 1.26.70.3 は番号の大きい方から（lunge・breach・density … protection）
        static getAll() { return [...enchTable().keys()].reverse().map(enchType); }
    }

    class ItemType {
        constructor(id) { Object.defineProperty(this, "_t", { value: id }); }
        get id() { return this._t; }
        get localizationKey() { return itemLk(this._t); }
    }
    const itemTypeCache = new Map();
    class ItemTypes {
        static get(id) {
            const t = fullId(id);
            let it = itemTypeCache.get(t);
            if (!it) { if (itemInfo(t) === null) return undefined; it = new ItemType(t); itemTypeCache.set(t, it); }
            return it;
        }
        // バニラは BDS が一覧に出す物だけ（ブロックだけの名前 …_double_slab・…_wall_sign・air や教育版の物 458 種は出さない。12/11 BDS 1.26.70.3）
        static getAll() { return N.item_all().filter((t) => !t.startsWith("minecraft:") || bdsItem(t) !== null || itemReplaced(t)).map((t) => ItemTypes.get(t)); }
    }

    // ---- エンティティの部品（持ち物・装備・体力） ----
    function component(ent, name) {
        const n = fullId(name);
        // ほかの担当（B エンティティ）が 10-entity.js に `const ENTITY_COMPONENTS = { "minecraft:movement": (ent) => …, … }` を置けば、そちらを先に使う
        if (typeof ENTITY_COMPONENTS !== "undefined" && ENTITY_COMPONENTS[n]) return ENTITY_COMPONENTS[n](ent);
        const player = ent.typeId === "minecraft:player";
        switch (n) {
            // プレイヤー以外はチェスト付きボート・トロッコ・馬・チェスト付きロバなど（無いモブは BDS も undefined）
            case "minecraft:inventory": if (player || N.c_size(7, ent._id) >= 0) return new EntityInventoryComponent(ent); return undefined;
            case "minecraft:health": return new EntityHealthComponent(ent);
            // BDS 1.26.66 はプレイヤーだけ（ゾンビ・ロバも undefined。撮って確かめた）
            case "minecraft:equippable": return player ? new EntityEquippableComponent(ent) : undefined;
            case "minecraft:cursor_inventory": if (player) return new PlayerCursorInventoryComponent(ent); break;
        }
        // 部品は全部ある（docs/scriptapi-missing.md: Entity 87/87）。ここへ来るのは持たない部品だけ（BDS も undefined）
        return undefined;
    }
    class EntityComponent {
        constructor(ent, typeId) { this._e = ent; this._t = typeId; }
        get entity() { return this._e; }
        get typeId() { return this._t; }
        get isValid() { return this._e.isValid; }
    }
    class EntityInventoryComponent extends EntityComponent {
        constructor(e) { super(e, "minecraft:inventory"); }
        static get componentId() { return "minecraft:inventory"; }
        get _p() { return this._e.typeId === "minecraft:player"; }
        // 独自エンティティはパックの minecraft:inventory の値（BDS 1.26.70.3 と同じ）
        get _m() { if (this._p) return null; const j = N.ent_inv_meta(this._e._id); return j === null || j === undefined ? null : (typeof j === "string" ? JSON.parse(j) : j); }
        get container() { return new Container(this._p ? 0 : 7, this._e._id); }
        get inventorySize() { return this._p ? 36 : this.container.size; }
        get additionalSlotsPerStrength() { return this._m?.[5] ?? 0; }
        get canBeSiphonedFrom() { const m = this._m; return m ? m[2] : !this._p; }
        get containerType() { const m = this._m; if (m) return m[1]; const t = this._e.typeId.replace(/^minecraft:/, ""); return this._p ? "inventory" : ({ chest_minecart: "minecart_chest", hopper_minecart: "minecart_hopper" })[t] ?? (/horse|donkey|mule|llama/.test(t) ? "horse" : t); }
        get private() { return this._m?.[3] ?? false; }
        get restrictToOwner() { const m = this._m; return m ? m[4] : this._p; }
    }
    // 属性の部品（体力・速さ・満腹度など）。子は _v() で [今, 既定, 最大, 最小] を返す
    class EntityAttributeComponent extends EntityComponent {
        get currentValue() { return this._v()[0]; }
        get defaultValue() { return this._v()[1]; }
        get effectiveMax() { return this._v()[2]; }
        get effectiveMin() { return this._v()[3]; }
        // 子（体力・速さ・満腹度など 7 つ）はみな自分の書き方を持つ。ここは属性の id（typeId）でそのまま書く（lava_movement と同じ口）
        setCurrentValue(v) { v = +v; if (!(v >= this.effectiveMin && v <= this.effectiveMax)) return false; const ok = N.eset2(this._e._r(), "attr", v, this._t) === true; if (ok) (this._e._attr ??= {})[this._t] = v; return ok; }
        resetToDefaultValue() { this.setCurrentValue(this.defaultValue); }
        resetToMaxValue() { this.setCurrentValue(this.effectiveMax); }
        resetToMinValue() { this.setCurrentValue(this.effectiveMin); }
    }
    // 体力（速く読む印 hp・hpmax。書くのは Rust の eset2）
    class EntityHealthComponent extends EntityAttributeComponent {
        constructor(e) { super(e, "minecraft:health"); }
        static get componentId() { return "minecraft:health"; }
        // 独自エンティティで minecraft:health を書いていないものは、BDS 1.26.70.3 では 20・上限は float の最大
        get _noHp() { const t = this._e.typeId; return !t.startsWith("minecraft:") && compsOf(this._e)["minecraft:health"] === undefined; }
        _v() { const m = this._e._f(F.hpmax); return [this._e._f(F.hp), m, this._noHp ? 3.4028234663852886e38 : m, 0]; }
        get currentValue() { return Math.max(0, this._e._f(F.hp)); }
        get effectiveMax() { return this._noHp ? 3.4028234663852886e38 : this._e._f(F.hpmax); }
        // BDS 1.26.66: 範囲 [effectiveMin, effectiveMax] の外は投げる（50 → bounds [0, 20]）
        setCurrentValue(v) {
            this._e._need();
            const max = this.effectiveMax;
            if (!(+v >= 0 && +v <= max)) throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [0]: value, Value: ${v}, Argument bounds: [0, ${max}]`);
            return N.eset2(this._e._r(), "health", +v, "") === true;
        }
    }
    class PlayerCursorInventoryComponent extends EntityComponent {
        constructor(e) { super(e, "minecraft:cursor_inventory"); }
        static get componentId() { return "minecraft:cursor_inventory"; }
        get item() { return new Container(5, this._e._id).getItem(0); }
        clear() { N.c_set(5, this._e._id, 0, null); }
    }
    // 装備の場所 → [入れ物の種類, 場所]（Mainhand は持っている場所）
    const ARMOR_SLOT = { Head: 0, Chest: 1, Legs: 2, Feet: 3 };
    const EQUIP_SLOTS = new Set(["Mainhand", "Offhand", "Head", "Chest", "Legs", "Feet", "Body"]);
    const TOUGH = { diamond: 2, netherite: 3 };
    class EntityEquippableComponent extends EntityComponent {
        constructor(e) { super(e, "minecraft:equippable"); }
        static get componentId() { return "minecraft:equippable"; }
        // 装備の部品はプレイヤーだけ。Body はプレイヤーには無い（undefined・false）。ほかの文字は BDS と同じ TypeError
        _where(slot) {
            if (!EQUIP_SLOTS.has(slot)) throw new TypeError("Native type conversion failed. Function argument [0] expected type: EquipmentSlot");
            const player = this._e.typeId === "minecraft:player";
            if (slot === "Mainhand") return player ? [0, this._e.selectedSlotIndex] : [4, 0];
            if (!player) return null;
            if (slot === "Offhand") return [2, 0];
            if (slot in ARMOR_SLOT) return [1, ARMOR_SLOT[slot]];
            return null;
        }
        getEquipment(slot) {
            const w = this._where(slot);
            if (!w) return undefined;
            return new Container(w[0], this._e._id).getItem(w[1]);
        }
        setEquipment(slot, item) {
            item ??= undefined;
            const w = this._where(slot);
            // プレイヤーの Body は枠が無いが、外す（undefined）のは true（BDS 1.26.70.3）
            if (!w) return item === undefined && slot === "Body" && this._e.typeId === "minecraft:player";
            // 入る物だけ（BDS 1.26.66 で撮った。入らない物は false で入れない）
            // すでにその枠に同じ種類が入っているときの書き直しは通す: 前の版は画面から何でも入ったので、合わない品が入ったままの人がいる。
            // 断ると、MakeCountry の入室の持ち物の鍵（lockItems）が transfer_equipment_lock_refused になり、入るたびに蹴られて出し直せない（12/23）
            if (item && !equipOk(slot, item.typeId) && this.getEquipment(slot)?.typeId !== item.typeId) return false;
            return N.c_set(w[0], this._e._id, w[1], item ? item._to() : null);
        }
        getEquipmentSlot(slot) {
            const w = this._where(slot);
            if (!w) return undefined;
            return new ContainerSlot(new Container(w[0], this._e._id), w[1]);
        }
        get totalArmor() {
            let n = 0;
            for (const s of Object.keys(ARMOR_SLOT)) { const it = this.getEquipment(s); if (it) n += itemInfo(it.typeId)?.[6] ?? 0; }
            return n;
        }
        get totalToughness() {
            let n = 0;
            for (const s of Object.keys(ARMOR_SLOT)) { const it = this.getEquipment(s); if (it) n += TOUGH[it.typeId.replace(/^minecraft:/, "").split("_")[0]] ?? 0; }
            return n;
        }
    }

    // ---- 入れ物（kind: 0 持ち物・1 防具・2 左手・3 ブロック（owner "次元 x y z"）・4 モブの手・5 カーソル） ----
    const FIXED_SIZE = [36, 4, 1, -1, 1, 1, 27, -1, -1]; // 7 = 乗り物・馬の持ち物（大きさは物による）・8 = ビーコンなどのスクリプトだけの入れ物
    class Container {
        constructor(kind, owner) { this._k = kind; this._o = String(owner); this._n = FIXED_SIZE[kind]; }
        get isValid() { return N.c_size(this._k, this._o) >= 0; }
        get size() { if (this._n < 0) { const n = N.c_size(this._k, this._o); if (n < 0) invalid("Container"); this._n = n; } return this._n; }
        get emptySlotsCount() { return N.c_empty(this._k, this._o); }
        get weight() { return 0; }
        get containerRules() { return undefined; }
        _slot(i) {
            i = Math.floor(+i);
            if (i < 0) throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [0]. Value: ${i}, Argument min: 0`);
            if (!(i < this.size)) throw new KaroError(`Invalid container slot provided '${i}'. Maximum slot is '${this.size - 1}'.`);
            return i;
        }
        _list() { const l = N.c_list(this._k, this._o); if (l === null) invalid("Container"); return l; }
        getItem(slot) { const d = N.c_get(this._k, this._o, this._slot(slot)); return d === null ? undefined : ItemStack._from(d); }
        setItem(slot, item) {
            if (item !== undefined && item !== null && !(item instanceof ItemStack)) throw new TypeError("setItem: itemStack");
            N.c_set(this._k, this._o, this._slot(slot), item ? item._to() : null);
        }
        addItem(item) {
            // 持てる数より多い束（new ItemStack(id, 99)）は、持てる数だけ入って残りは消える（BDS 1.26.70.3: 土 99 → 64 が 1 枠・返り値なし。前は 64 + 35 に分けて入れていた）
            let d = item._to();
            const max = item.maxAmount;
            if (item._d.n > max) { const c = JSON.parse(d); c.n = max; d = JSON.stringify(c); }
            const left = N.c_add(this._k, this._o, d);
            if (left < 0) invalid("Container");
            if (left === 0) return undefined;
            const r = item.clone(); r._d.n = left; return r;
        }
        clearAll() { const l = this._list(); for (let i = 0; i < l.length; i++) if (l[i] !== null) N.c_set(this._k, this._o, i, null); }
        firstEmptySlot() { const i = this._list().indexOf(null); return i < 0 ? undefined : i; }
        firstItem() { const i = this._list().findIndex((x) => x !== null); return i < 0 ? undefined : i; }
        getSlot(i) { return new ContainerSlot(this, this._slot(i)); }
        find(item) { const l = this._list(); for (let i = 0; i < l.length; i++) if (l[i] && ItemStack._from(l[i]).isStackableWith(item)) return i; return undefined; }
        findLast(item) { const l = this._list(); for (let i = l.length - 1; i >= 0; i--) if (l[i] && ItemStack._from(l[i]).isStackableWith(item)) return i; return undefined; }
        contains(item) {
            // 同じ物を item.amount 個以上持っているか
            let n = 0;
            for (const d of this._list()) if (d && ItemStack._from(d).isStackableWith(item)) n += d.n;
            return n >= item.amount;
        }
        swapItems(a, b, other) {
            other = other ?? this;
            const x = this.getItem(a), y = other.getItem(b);
            this.setItem(a, y); other.setItem(b, x);
        }
        // BDS は行き先に物があっても重ねずに上書きする（同じ土 3 → 63 の所へ動かすと 3 だけ残る）
        moveItem(a, b, other) {
            other = other ?? this;
            const x = this.getItem(a);
            if (!x) return;
            if (other._k === this._k && other._o === this._o && this._slot(a) === other._slot(b)) return;
            other.setItem(b, x); this.setItem(a, undefined);
        }
        // 自分へ送るときは、いったん取り出してから前から入れる（BDS 1.26.66: 0 の土 3 → 0 のまま。2 回撮った）
        transferItem(a, other) {
            const x = this.getItem(a);
            if (!x) return undefined;
            if (other._k !== this._k || other._o !== this._o) { const left = other.addItem(x); this.setItem(a, left); return left; }
            this.setItem(a, undefined);
            const left = this.addItem(x);
            if (left) this.setItem(a, left);
            return left;
        }
    }
    // 1 か所（読むたびに入れ物から読む。物が無いときの読み書きは BDS と同じく投げる）
    class ContainerSlot {
        constructor(c, i) { this._c = c; this._i = i; }
        get isValid() { return this._c.isValid; }
        getItem() { return this._c.getItem(this._i); }
        setItem(it) { this._c.setItem(this._i, it); }
        hasItem() { return this._c.getItem(this._i) !== undefined; }
        _need() { const it = this.getItem(); if (!it) throw ierr("InvalidContainerSlotError", "The container slot is either empty or is no longer loaded."); return it; }
        _edit(f) { const it = this._need(); f(it); this.setItem(it); }
        get typeId() { return this._need().typeId; }
        get type() { return this._need().type; }
        get amount() { return this.getItem()?.amount ?? 0; }
        set amount(n) { this._edit((it) => { it.amount = n; }); }
        get maxAmount() { return this._need().maxAmount; }
        get isStackable() { return this._need().isStackable; }
        get nameTag() { return this.getItem()?.nameTag; }
        set nameTag(n) { this._edit((it) => { it.nameTag = n; }); }
        get lockMode() { return this._need().lockMode; }
        set lockMode(v) { this._edit((it) => { it.lockMode = v; }); }
        get keepOnDeath() { return this._need().keepOnDeath; }
        set keepOnDeath(v) { this._edit((it) => { it.keepOnDeath = v; }); }
        getLore() { return this.getItem()?.getLore() ?? []; }
        getRawLore() { return this.getItem()?.getRawLore() ?? []; }
        setLore(l) { this._edit((it) => it.setLore(l)); }
        getTags() { return this._need().getTags(); }
        hasTag(t) { return this._need().hasTag(t); }
        isStackableWith(o) { return this._need().isStackableWith(o); }
        getCanDestroy() { return this._need().getCanDestroy(); }
        getCanPlaceOn() { return this._need().getCanPlaceOn(); }
        setCanDestroy(l) { this._edit((it) => it.setCanDestroy(l)); }
        setCanPlaceOn(l) { this._edit((it) => it.setCanPlaceOn(l)); }
        getDynamicProperty(k) { return this.getItem()?.getDynamicProperty(k); }
        setDynamicProperty(k, v) { this._edit((it) => it.setDynamicProperty(k, v)); }
        setDynamicProperties(o) { this._edit((it) => it.setDynamicProperties(o)); }
        getDynamicPropertyIds() { return this.getItem()?.getDynamicPropertyIds() ?? []; }
        getDynamicPropertyTotalByteCount() { return this.getItem()?.getDynamicPropertyTotalByteCount() ?? 0; }
        clearDynamicProperties() { this._edit((it) => it.clearDynamicProperties()); }
    }

    // ---- アイテム ----
    const LOCK = { none: "none", slot: "slot", inventory: "inventory" };
    const sortedJson = (v) => JSON.stringify(v, (k, x) => (x && typeof x === "object" && !Array.isArray(x) ? Object.fromEntries(Object.keys(x).sort().map((kk) => [kk, x[kk]])) : x));
    const LEGACY_ITEM_NAMES = {"banner_pattern":"creeper_banner_pattern","boat":"oak_boat","carpet":"white_carpet","chest_boat":"oak_chest_boat","concrete":"white_concrete","concrete_powder":"white_concrete_powder","coral":"tube_coral","coral_block":"tube_coral_block","coral_fan":"tube_coral_fan","coral_fan_dead":"dead_tube_coral_fan","double_plant":"sunflower","dye":"ink_sac","fence":"oak_fence","leaves":"oak_leaves","leaves2":"acacia_leaves","light_block":"light_block_0","log":"oak_log","log2":"acacia_log","monster_egg":"infested_stone","planks":"oak_planks","red_flower":"poppy","sapling":"oak_sapling","shulker_box":"white_shulker_box","skull":"skeleton_skull","stained_glass":"white_stained_glass","stained_glass_pane":"white_stained_glass_pane","stained_hardened_clay":"white_terracotta","stone_block_slab":"smooth_stone_slab","stone_block_slab2":"red_sandstone_slab","stone_block_slab3":"end_stone_brick_slab","stone_block_slab4":"mossy_stone_brick_slab","stonebrick":"stone_bricks","tallgrass":"short_grass","wood":"oak_wood","wooden_slab":"oak_slab","wool":"white_wool"};
    class ItemStack {
        constructor(type, amount) {
            amount ??= 1;
            const t0 = typeof type === "string" ? type : type?.id;
            if (t0 === "") throw new KaroError("Invalid item identifier ''.");
            if (!t0) throw new TypeError("ItemStack: itemType");
            let t = fullId(t0);
            // 古い名前は今の名前で作る（BDS 1.26.70.3 で測った 36 個。shulker_box → white_shulker_box・log → oak_log など。tools/use-cmp/item-probe の legacyNames）
            const ln = t.startsWith("minecraft:") ? LEGACY_ITEM_NAMES[t.slice(10)] : undefined;
            if (ln) t = "minecraft:" + ln;
            const info = itemInfo(t);
            if (info === null) throw new KaroError(`Invalid item identifier '${t0}'.`);
            amount = Math.floor(+amount);
            if (!(amount >= 1 && amount <= 255)) throw argOut(1, amount, 1, 255);
            this._d = { t, n: amount, max: info[0] };
        }
        static _from(d) {
            const it = Object.create(ItemStack.prototype);
            it._d = d;
            return it;
        }
        _to() { return JSON.stringify(this._d); }
        get typeId() { return this._d.t; }
        get type() { return ItemTypes.get(this._d.t) ?? new ItemType(this._d.t); }
        get amount() { return this._d.n; }
        // BDS: 1〜255 の外は投げる。中なら最大数で止める（土に 70 → 64）
        set amount(v) {
            v = Math.floor(+v);
            if (!(v >= 1 && v <= 255)) throw ierr("PropertyOutOfBoundsError", `Unsupported or out of bounds value set on Property: amount, Value: ${v}, Property bounds: [1, 255]`);
            this._d.n = Math.min(v, this.maxAmount);
        }
        get maxAmount() { return this._d.max ?? 64; }
        get isStackable() { return this.maxAmount > 1; }
        // バンドルに入れるときの重さ（BDS: 64 ÷ 持てる数。バンドルは 4）
        get weight() { const b = bdsItem(this._d.t); return b ? b[6] : Math.floor(64 / this.maxAmount); }
        get nameTag() { return this._d.name; }
        set nameTag(v) { if (v === undefined || v === null || v === "") delete this._d.name; else { v = String(v); if (v.length > 255) throw new KaroError(`Name tag length (${v.length}) is longer than maximum length (255).`); this._d.name = v; } }
        get lockMode() { return this._d.lock ?? "none"; }
        set lockMode(v) { if (!(v in LOCK)) throw new TypeError("Native type conversion failed. Function return value expected type: ItemLockMode"); if (v === "none") delete this._d.lock; else this._d.lock = v; }
        get keepOnDeath() { return !!this._d.keep; }
        set keepOnDeath(v) { if (v) this._d.keep = true; else delete this._d.keep; }
        get localizationKey() { return itemLk(this._d.t); }
        getLore() { return (this._d.lore ?? []).slice(); }
        // BDS: RawMessage の行は {"rawtext":[渡した物]} の JSON に改行を付けて持ち、getRawLore では渡した物を返す
        getRawLore() {
            return (this._d.lore ?? []).map((t) => {
                if (t.startsWith('{"rawtext"')) { try { const j = JSON.parse(t); return Array.isArray(j.rawtext) && j.rawtext.length === 1 ? j.rawtext[0] : j; } catch {} }
                return { text: t };
            });
        }
        setLore(l) {
            const v = (l ?? []).map((x) => (typeof x === "string" ? x : JSON.stringify({ rawtext: [x] }) + "\n"));
            if (v.length > 100) throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [0]: Lore line count, Value: ${v.length}, Argument bounds: [0, 100]`);
            if (v.length) this._d.lore = v; else delete this._d.lore;
        }
        clone() { return ItemStack._from(JSON.parse(this._to())); }
        // 数のほかの中身（鍵の順に。Rust から来たものは鍵の並びが違う）
        _key() { const { n, ...rest } = this._d; return sortedJson(rest); }
        isStackableWith(o) { return !!o && o instanceof ItemStack && this.isStackable && o._d.t === this._d.t && o._key() === this._key(); }
        // karo:carry（KARO_ITEM_CARRY=on のときだけ。host/inventory.rs）: アドオンの持ち物の保存（鯖移動）が落とす aux と NBT を、
        // 動的プロパティの形で一緒に運ぶ隠しの欄。表せない中身のある物にだけ見せ、戻すときは重ねられる物でも受ける
        // アドオンが自分で保存する欄（名前・説明文・エンチャント・耐久・ロック・死んでも残る・置ける/壊せる・壊れない・色）だけの物には付けない
        // 色（color）は見る: 革の防具などは染めの部品を見せない（BDS と同じ）ので、アドオンは色を保存できない
        _carryNeed() { const d = this._d; return !!(d.m || d.x || d.book || d.color !== undefined); }
        getDynamicProperty(k) {
            // 中身を見せる入れ物（シュルカーボックス・バンドル）は中身を運ばない（アドオンが 1 つずつ保存する。host/inventory.rs の carry_strip）
            if (k === "karo:carry" && N.carry_on) return this._carryNeed() ? (N.carry_out(this._to(), !!this.hasComponent("minecraft:inventory")) ?? undefined) : undefined;
            const v = this._d.dp?.[k]; return Array.isArray(v) ? { z: v[2], y: v[1], x: v[0] } : v;
        }
        setDynamicProperty(k, v) {
            if (k === "karo:carry" && N.carry_on) { if (typeof v === "string") { const r = N.carry_in(this._to(), v); if (r) this._d = JSON.parse(r); } return; }
            if (this.maxAmount > 1) throw ierr("UnsupportedFunctionalityError", "Unsupported functionality: Cannot set dynamic properties on stackable items.");
            if (v === undefined || v === null) { if (this._d.dp) { delete this._d.dp[k]; if (!Object.keys(this._d.dp).length) delete this._d.dp; } return; }
            if (typeof v === "string" && v.length > 32767) throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [0]: String length for dynamic property '${k}', Value: ${v.length}, Argument max: 32767`);
            if (typeof v === "function" || typeof v === "bigint" || typeof v === "symbol") throw new TypeError("Native variant type conversion failed."); // 前は入ってしまい、あとの JSON が壊れた
            if (typeof v === "object") { if (typeof v.x !== "number") throw new TypeError("Native variant type conversion failed."); v = [v.x, v.y, v.z]; }
            (this._d.dp ??= {})[k] = v;
        }
        setDynamicProperties(o) { dpAll(o); for (const [k, v] of Object.entries(o)) this.setDynamicProperty(k, v); }
        // 中身だけの入れ物は運ぶ物が無いので見せない（carry_need は tick の上限を使わない）
        getDynamicPropertyIds() { const l = Object.keys(this._d.dp ?? {}); if (N.carry_on && this._carryNeed() && (!this.hasComponent("minecraft:inventory") || N.carry_need(this._to(), true))) l.push("karo:carry"); return l; }
        // 数え方は store.rs の bytes と同じ（BDS 1.26.70.3）
        getDynamicPropertyTotalByteCount() { let n = 0; for (const [k, v] of Object.entries(this._d.dp ?? {})) n += u8len(k) + 1 + (typeof v === "string" ? u8len(v) + 1 : typeof v === "boolean" ? 1 : typeof v === "number" ? 8 : 12); return n; }
        clearDynamicProperties() { delete this._d.dp; }
        getCanDestroy() { return (this._d.destroy ?? []).slice(); }
        getCanPlaceOn() { return (this._d.place ?? []).slice(); }
        // BDS: 無いブロック名は投げる。持つときは minecraft: を外し、古い名前（stone・wool など）は仲間に広げて重ねない
        _blocks(l, fn) {
            const out = new Set();
            for (const x of l) {
                const t = fullId(x), b = t.replace(/^minecraft:/, "");
                const g = t.startsWith("minecraft:") ? BLOCK_GROUPS[b] : undefined;
                if (g) { for (const y of g) out.add(y); continue; }
                if (!BlockTypes.get(t)) throw new KaroError(`Function ${fn} failed. Invalid block identifier provided.`);
                out.add(b);
            }
            return [...out];
        }
        setCanDestroy(l) { if (l && l.length) this._d.destroy = this._blocks(l, "setCanDestroy"); else delete this._d.destroy; }
        setCanPlaceOn(l) { if (l && l.length) this._d.place = this._blocks(l, "setCanPlaceOn"); else delete this._d.place; }
        // getTags・hasTag は 63-item-more.js
        matches(name, states) { return fullId(name) === this._d.t; }
        getComponent(name) {
            const n = fullId(name);
            const mk = ITEM_COMPONENTS[n];
            if (!mk) return undefined; // 知らない名前（Item 9/9 はある。独自の部品は 63-item-more.js）。BDS も undefined
            return mk(this);
        }
        hasComponent(name) { const mk = ITEM_COMPONENTS[fullId(name)]; return !!mk && mk(this) !== undefined; }
        getComponents() { return Object.values(ITEM_COMPONENTS).map((mk) => mk(this)).filter(Boolean); }
    }

    // ---- アイテムの部品 ----
    class ItemComponent {
        constructor(it, id) { Object.defineProperty(this, "_it", { value: it }); Object.defineProperty(this, "_id", { value: id }); }
        get typeId() { return this._id; }
        get isValid() { return true; }
    }
    class ItemDurabilityComponent extends ItemComponent {
        static get componentId() { return "minecraft:durability"; }
        get damage() { return this._it._d.dmg ?? 0; }
        set damage(v) {
            v = Math.floor(+v);
            if (v < 0) throw new KaroError(`Invalid damage value '${v}' set on item '${this._it._d.t}'. Damage values cannot be negative.`);
            if (!(v <= this.maxDurability)) throw new KaroError(`Invalid damage value '${v}' set on item '${this._it._d.t}'. Damage values cannot be greater than maxDurability.`); if (v) this._it._d.dmg = v; else delete this._it._d.dmg; }
        // バニラは BDS の値（内側の「壊れる減り」は物によって 1 多い: 弓 385・盾 337 など。BDS のスクリプトは 384・336）
        get maxDurability() { const b = bdsItem(this._it._d.t); return b ? b[0] : (itemInfo(this._it._d.t)?.[1] ?? 0); }
        get unbreakable() { return !!this._it._d.unb; }
        set unbreakable(v) { if (v) this._it._d.unb = true; else delete this._it._d.unb; }
        // 耐久のエンチャントのレベルから、使ったときに減る割合（%）
        getDamageChance(unbreaking = 0) { if (!(unbreaking >= 0 && unbreaking <= 3)) throw argOut(0, unbreaking, 0, 3);
            // 最小 + (最大 - 最小) / (レベル + 1)。防具は 60〜100（BDS 1.26.70.3 12/22）
            const [lo, hi] = this._range() ?? (ARMOR_WEAR.test(this._it._d.t) ? [60, 100] : [0, 100]); return Math.trunc(lo + (hi - lo) / ((unbreaking | 0) + 1)); }
        // 定義に damage_chance を持つ物（槍・釣り竿・オオカミの防具・歪んだキノコ付きの棒）。アドオンの物は 1/(lvl+1) のまま（運営の判断待ち）
        _range() { const t = this._it._d.t; if (/^minecraft:.*_spear$/.test(t)) return [0, 100]; if (FULL_WEAR.has(t)) return [100, 100]; return undefined; }
        // 定義に無いバニラの物は投げる（BDS。Failed to get property 'damageRange'.）
        getDamageChanceRange() { const r = this._range(); if (r) return { max: r[1], min: r[0] }; throw new KaroError("Failed to get property 'damageRange'."); }
    }
    const ARMOR_WEAR = /^minecraft:.*_(helmet|chestplate|leggings|boots)$/;
    const FULL_WEAR = new Set(["minecraft:fishing_rod", "minecraft:warped_fungus_on_a_stick", "minecraft:wolf_armor"]);
    // エンチャントの組（番号 → 0 身に着けて効く・1 持って効く・2 自分に効く）。書いていない番号は 1
    const ENCH_ACT = { 0: 0, 1: 0, 2: 0, 3: 0, 4: 0, 5: 0, 6: 0, 7: 0, 8: 0, 25: 0, 36: 0, 37: 0, 12: 2, 15: 2, 19: 2, 20: 2, 22: 2, 24: 2, 26: 2, 27: 2, 28: 2, 30: 2, 31: 2, 32: 2, 33: 2, 34: 2, 35: 2 };
    class ItemEnchantableComponent extends ItemComponent {
        static get componentId() { return "minecraft:enchantable"; }
        // BDS 1.26.70.3 は EnchantmentSlot が空なので、中身が undefined の配列になる（道具・防具は 1 つ・本は 32）
        get slots() { const t = this._it._d.t; return new Array(t === "minecraft:book" || t === "minecraft:enchanted_book" ? 32 : 1).fill(undefined); }
        _list() { return this._it._d.ench ?? []; }
        _set(l) { if (l.length) this._it._d.ench = l; else delete this._it._d.ench; }
        _def(t) { const d = enchTable().get(enchName(t)); if (!d) throw ierr("EnchantmentTypeUnknownIdError", "Unknown enchantment type ID."); return d; }
        // 並びは BDS と同じ: 3 つの組（身に着けて効く → 持って効く → 自分に効く）の順で、組の中は付けた順（12/11 BDS 1.26.70.3 で測った。
        // 付けた順: 効率・耐久・幸運・修繕 → 読むと 耐久・幸運・効率・修繕）
        getEnchantments() { enchTable(); return this._list().filter(([id]) => enchById.has(id)).map((e, i) => [ENCH_ACT[e[0]] ?? 1, i, e]).sort((a, b) => a[0] - b[0] || a[1] - b[1]).map(([, , [id, lvl]]) => ({ type: enchType(enchById.get(id)[1]), level: lvl })); }
        getEnchantment(t) { const d = this._def(t); const e = this._list().find(([id]) => id === d[0]); return e ? { type: enchType(d[1]), level: e[1] } : undefined; }
        hasEnchantment(t) { const d = this._def(t); return this._list().some(([id]) => id === d[0]); }
        // BDS: type は EnchantmentType でないと TypeError。canAdd は最大より上のレベルで投げる
        _arg(e) { if (typeof e?.type === "string") throw new TypeError("Native type conversion failed.\nInterface property ['type'] in interface 'Enchantment' expected type: EnchantmentType.\nFailed parsing interface to Function argument [0] ('enchantment')."); }
        canAddEnchantment(e) {
            this._arg(e);
            const d0 = enchTable().get(enchName(e?.type));
            if (d0 && e.level > d0[2]) throw ierr("EnchantmentLevelOutOfBoundsError", `When trying to create enchantment instance - Tyring to set enchantment level to ${e.level}, range for type ${d0[1]} is [0 - ${d0[2]}].`);
            // 今のと両立しない組は false でなく投げる（BDS 1.26.70.3。addEnchantment と同じ文）
            if (d0 && e.level >= 1 && this._fits(d0) && !this._mix(d0)) throw ierr("EnchantmentLevelOutOfBoundsError", `When trying to add enchantment instance - Tyring to set enchantment level to ${e.level}, range for type ${d0[1]} is [0 - ${d0[2]}].`);
            return this._can(e);
        }
        // その道具に付く種類か（バニラは BDS 1.26.70.3 で測った表。本・エンチャントの本は何でも。アドオンの物は種類のビット）
        _fits(d) {
            const t = this._it._d.t;
            if (t === "minecraft:enchanted_book" || t === "minecraft:book") return true;
            const b = bdsItem(t);
            if (b) return b[8].has(d[1]);
            return !!((itemInfo(t)?.[5] ?? 0) & d[3]);
        }
        // 今付いている物と両立するか（同じ組で違う種類は不可。激流 30 は召雷 32 とも不可・忠誠 31 と召雷は可）
        _mix(d) {
            return !this._list().some(([id]) => {
                if (id === d[0]) return false;
                if ((id === 30 && d[0] === 32) || (id === 32 && d[0] === 30)) return true;
                return d[4] !== 0 && enchById.get(id)?.[4] === d[4];
            });
        }
        _can(e) {
            const d = enchTable().get(enchName(e?.type));
            if (!d || !(e.level >= 1 && e.level <= d[2])) return false;
            return this._fits(d) && this._mix(d);
        }
        addEnchantment(e) {
            // BDS 1.26.66 で撮った順と文: 最大より上 → 道具に合わない → 今のと両立しない。レベル 0 は何もしない
            this._arg(e);
            const d0 = this._def(e?.type);
            // KDS 独自: 最大より上のレベルも付けられる（/enchant と同じ。上限は NBT の i16）。BDS は最大より上で投げるので、
            // /enchant で付けた品をアドオンが作り直せず、サーバー移動・バックパック・ショップなどで戻せなかった
            if (e.level > 32767) throw ierr("EnchantmentLevelOutOfBoundsError", `When trying to create enchantment instance - Tyring to set enchantment level to ${e.level}, range for type ${d0[1]} is [0 - ${d0[2]}].`);
            if (!(e.level >= 1)) return;
            if (!this._fits(d0)) throw ierr("EnchantmentTypeNotCompatibleError", `Enchantment of type ${d0[1]} is not compatible with item.`);
            if (!this._mix(d0)) throw ierr("EnchantmentLevelOutOfBoundsError", `When trying to add enchantment instance - Tyring to set enchantment level to ${e.level}, range for type ${d0[1]} is [0 - ${d0[2]}].`);
            const d = enchTable().get(enchName(e.type));
            // もう付いている種類は高い方が残る（BDS 1.26.70.3: ダメージ増加 3 に 2 を足しても 3）
            const had = this._list().find(([id]) => id === d[0]);
            if (had && had[1] >= (e.level | 0)) return;
            this._set(this._list().filter(([id]) => id !== d[0]).concat([[d[0], e.level | 0]]));
        }
        // 1 つでも付けられなければ、どれも付けずに投げる（BDS 1.26.70.3）
        addEnchantments(l) { const old = this._list(); try { for (const e of l) this.addEnchantment(e); } catch (x) { this._set(old); throw x; } }
        removeEnchantment(t) { const d = this._def(t); this._set(this._list().filter(([id]) => id !== d[0])); }
        removeAllEnchantments() { this._set([]); }
    }
    class ItemFoodComponent extends ItemComponent {
        static get componentId() { return "minecraft:food"; }
        get _f() { return itemInfo(this._it._d.t)[3]; }
        get nutrition() { return this._f[0]; }
        get saturationModifier() { return this._f[1]; }
        get canAlwaysEat() { return this._f[2]; }
        get usingConvertsTo() { return this._f[3] ?? ""; }
    }
    const DYE_DEFAULT = 0xa06540;
    class ItemDyeableComponent extends ItemComponent {
        static get componentId() { return "minecraft:dyeable"; }
        get color() {
            const c = this._it._d.color;
            if (c === undefined) return undefined;
            return { red: ((c >> 16) & 255) / 255, green: ((c >> 8) & 255) / 255, blue: (c & 255) / 255, alpha: 1 };
        }
        set color(v) {
            if (!v) { delete this._it._d.color; return; }
            const b = (x) => Math.max(0, Math.min(255, Math.round(x * 255)));
            this._it._d.color = (0xff << 24) | (b(v.red) << 16) | (b(v.green) << 8) | b(v.blue);
        }
        // 狼の鎧は既定の色を持たない（BDS 1.26.70.3: undefined）
        get defaultColor() { if (this._it._d.t === "minecraft:wolf_armor") return undefined; return { red: ((DYE_DEFAULT >> 16) & 255) / 255, green: ((DYE_DEFAULT >> 8) & 255) / 255, blue: (DYE_DEFAULT & 255) / 255, alpha: 1 }; }
    }
    // ポーションのデータ値 → 効果（統合版の番号の順。long_・strong_ は同じ効果）
    const POTIONS = ["water", "mundane", "long_mundane", "thick", "awkward", "night_vision", "long_night_vision", "invisibility", "long_invisibility", "leaping", "long_leaping", "strong_leaping",
        "fire_resistance", "long_fire_resistance", "swiftness", "long_swiftness", "strong_swiftness", "slowness", "long_slowness", "water_breathing", "long_water_breathing", "healing", "strong_healing",
        "harming", "strong_harming", "poison", "long_poison", "strong_poison", "regeneration", "long_regeneration", "strong_regeneration", "strength", "long_strength", "strong_strength", "weakness",
        "long_weakness", "wither", "turtle_master", "long_turtle_master", "strong_turtle_master", "slow_falling", "long_slow_falling", "strong_slowness", "wind_charged", "weaving", "oozing", "infested", "freezing", "long_freezing"];
    class ItemPotionComponent extends ItemComponent {
        static get componentId() { return "minecraft:potion"; }
        get potionEffectType() { const n = POTIONS[this._it._d.m ?? 0] ?? "water"; return { id: "minecraft:" + n.replace(/^(long|strong)_/, "") }; }
        get potionDeliveryType() { return { id: { "minecraft:splash_potion": "ThrownSplash", "minecraft:lingering_potion": "ThrownLingering" }[this._it._d.t] ?? "Consume" }; }
    }
    // 使ったあと待つ物（バニラ。独自アイテムの cooldown はまだ読まない）
    // バニラの物の決まったクールダウン（パックが定義し直した物には無い）
    // コーラスフルーツのクールダウンはバニラの定義ファイルにあり、古い形式で定義し直すと消える（パールは残る。BDS 1.26.70.3）
    const vanillaCd = (t) => t.startsWith("minecraft:") && !itemReplaced(t) && !(t === "minecraft:chorus_fruit" && N.item_legacy_over?.(t)) ? COOLDOWNS[t] : undefined;
    const COOLDOWNS = { "minecraft:ender_pearl": ["ender_pearl", 20], "minecraft:chorus_fruit": ["chorusfruit", 20], "minecraft:goat_horn": ["goat_horn", 140], "minecraft:wind_charge": ["wind_charge", 10], "minecraft:shield": ["shield", 100] };
    class ItemCooldownComponent extends ItemComponent {
        static get componentId() { return "minecraft:cooldown"; }
        // バニラは BDS の表（組の名前は minecraft: 付き: minecraft:ender_pearl・槍は minecraft:spear）
        get _cd() { const t = this._it._d.t, b = bdsItem(t); return b && b[4] ? b[4] : vanillaCd(t) ?? itemInfo(t)?.[9]; }
        get cooldownCategory() { return this._cd[0]; }
        get cooldownTicks() { return this._cd[1]; }
        isCooldownCategory(c) { return c === this.cooldownCategory; }
        // getCooldownTicksRemaining・startCooldown は 63-item-more.js
    }
    // 本（_d.book = {pages, author, title, generation}）
    const pageText = (c) => (typeof c === "string" ? c : rawJson(c));
    const pageRaw = (t) => { if (t === undefined) return undefined; if (t.startsWith('{"rawtext"')) { try { return JSON.parse(t); } catch {} } return { rawtext: [{ text: t }] }; };
    const isRawPage = (t) => typeof t === "string" && t.startsWith('{"rawtext"');
    let BookErr, BookPageErr;
    const bookMax = () => new (BookErr ??= karoErrClass("BookError"))("Failed to set book contents as the amount of pages exceeds the maximum of 50.", { reason: "ExceedsMaxPages" });
    const pageIn = (c, i) => {
        if (typeof c === "string" && c.length > 256) throw new (BookPageErr ??= karoErrClass("BookPageContentError"))("Failed to set book contents as the provided text exceeds the maximum page length of 256.", { reason: "ExceedsMaxPageLength", pageIndex: i });
        return pageText(c);
    };
    class ItemBookComponent extends ItemComponent {
        static get componentId() { return "minecraft:book"; }
        get _b() { return (this._it._d.book ??= {}); }
        get _p() { return (this._b.pages ??= []); }
        get author() { return this._it._d.book?.author; }
        get title() { return this._it._d.book?.title; }
        get isSigned() { return this._it._d.t === "minecraft:written_book"; }
        get pageCount() { return this._it._d.book?.pages?.length ?? 0; }
        get contents() { return (this._it._d.book?.pages ?? []).map((t) => (isRawPage(t) ? undefined : t)); }
        get rawContents() { return (this._it._d.book?.pages ?? []).map((t) => (isRawPage(t) ? pageRaw(t) : undefined)); }
        // 普通の文は getPageContent・rawtext のページは getRawPageContent だけが返す（BDS 1.26.70.3。contents・rawContents も同じ）
        getPageContent(i) { const t = this._it._d.book?.pages?.[Math.trunc(i)]; return isRawPage(t) ? undefined : t; }
        getRawPageContent(i) { const t = this._it._d.book?.pages?.[Math.trunc(i)]; return isRawPage(t) ? pageRaw(t) : undefined; }
        // 負のページは何もしない・先のページは空で埋める・50 を超えると BookError（BDS 1.26.70.3）
        setPageContent(i, c) { i = Math.trunc(i); if (!(i >= 0)) return; if (i >= 50) throw bookMax(); const t = pageIn(c, i), p = this._p; while (p.length <= i) p.push(""); p[i] = t; }
        insertPage(i, c) { i = Math.trunc(i); if (!(i >= 0)) return; const p = this._p; if (i >= 50 || p.length >= 50) throw bookMax(); const t = pageIn(c, i); while (p.length < i) p.push(""); p.splice(i, 0, t); }
        removePage(i) { i = Math.trunc(i); if (i >= 0 && i < this._p.length) this._p.splice(i, 1); }
        setContents(l) { if (l.length > 50) throw bookMax(); this._b.pages = l.map(pageIn); }
        signBook(title, author) {
            if (this.isSigned) throw new KaroError("Book is already signed");
            Object.assign(this._b, { title: String(title), author: String(author), generation: 0 });
            this._it._d.t = "minecraft:written_book";
        }
    }
    const DYEABLE = /^minecraft:(leather_(helmet|chestplate|leggings|boots)|leather_horse_armor|wolf_armor)$/;
    const ITEM_COMPONENTS = {
        // バニラの物は、部品の有無も BDS 1.26.70.3 のとおり（食べ物の部品はリンゴだけ・染められるのは狼の鎧だけ・頭やコンパスにもエンチャントの部品）。
        // 革の防具に dyeable を出していたときは、鯖移動の書き出しに dyeColor が入り、BDS の鯖で「missing_transfer_dyeable」で読み込めなくなる形だった
        "minecraft:durability": (it) => { const b = bdsItem(it._d.t); return (b ? b[0] > 0 : (itemInfo(it._d.t)?.[1] ?? 0) > 0) ? new ItemDurabilityComponent(it, "minecraft:durability") : undefined; },
        "minecraft:enchantable": (it) => { const b = bdsItem(it._d.t); return (b ? b[1] : itemInfo(it._d.t)?.[8]) ? new ItemEnchantableComponent(it, "minecraft:enchantable") : undefined; },
        "minecraft:food": (it) => { const b = bdsItem(it._d.t); return (b ? b[3] && itemInfo(it._d.t)?.[3] : itemInfo(it._d.t)?.[3]) ? new ItemFoodComponent(it, "minecraft:food") : undefined; },
        "minecraft:dyeable": (it) => { const b = bdsItem(it._d.t); return (b ? b[2] : DYEABLE.test(it._d.t)) ? new ItemDyeableComponent(it, "minecraft:dyeable") : undefined; },
        "minecraft:potion": (it) => (/^minecraft:(splash_|lingering_)?potion$/.test(it._d.t) ? new ItemPotionComponent(it, "minecraft:potion") : undefined),
        "minecraft:book": (it) => (/^minecraft:(writable|written)_book$/.test(it._d.t) ? new ItemBookComponent(it, "minecraft:book") : undefined),
        "minecraft:cooldown": (it) => { const b = bdsItem(it._d.t); return (b ? b[4] : vanillaCd(it._d.t) ?? itemInfo(it._d.t)?.[9]) ? new ItemCooldownComponent(it, "minecraft:cooldown") : undefined; },
    };

    exportApi(S, {
        ItemStack, ItemType, ItemTypes, EnchantmentType, EnchantmentTypes, Container, ContainerSlot,
        EntityComponent, EntityAttributeComponent, EntityInventoryComponent, EntityHealthComponent, EntityEquippableComponent, PlayerCursorInventoryComponent,
        ItemComponent, ItemDurabilityComponent, ItemEnchantableComponent, ItemFoodComponent, ItemDyeableComponent, ItemPotionComponent, ItemCooldownComponent, ItemBookComponent,
    });
