// ScriptAPI の JS 側の一部（89-storage-poi.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 89-s2-late.js（戦利品の部品 LIF・LOOT2）と 63-world1.js（W1.bcFire）の後ろ・90-modules.js の前に置く。
// 入れたもの（@minecraft/server 2.13.0-beta.1.26.70-stable）:
//   BlockEntityStorageComponent・BlockEntityStorageInfo・ItemBlockEntityStorageComponent の残り・CarryOverBlockEntityDataFunction
//   PoiBlockInstance・PoiBlockManager・PoiBlockType・PoiManager・Dimension.poiManager
//   Block の名前つき tick（scheduleNamedTick など）・BlockVolumeBase.getClosest/getFarthest・Dimension.cloneBlocks/calculateClosestBiomeFromSeed
//   RecipeCraftingContext・InvalidRecipeError・Entity.isPassengerOfBlock/startPassengerOfBlock/stopPassengerOfBlock
// 注意: このマシンには 2.13.0 の index.d.ts が無く（あるのは 2.8.0）、引数の型・返す値は api.json の名前と BDS の挙動の推測で作った。
//   BDS で撮れていないものは各所に「未確認」と書いた。
    const def89 = (C, name, desc) => Object.defineProperty(C.prototype, name, { configurable: true, writable: true, ...desc });
    const meth89 = (C, name, f) => def89(C, name, { value: f });
    const get89 = (C, name, f) => Object.defineProperty(C.prototype, name, { configurable: true, enumerable: true, get: f });
    const priv89 = (name) => () => { throw new TypeError(`No constructor for native class '${name}'.`); };
    const v3z = (v) => ({ z: v.z, y: v.y, x: v.x }); // BDS の Vector3 は {z,y,x} の並び（getMin と同じ）

    // ================= エンティティの入れ物（block_entity_storage） =================
    // BDS はエンティティを NBT ごとブロックのブロックエンティティ（またはアイテム）へしまう。KDS には「生き物を NBT にしまって戻す」道が
    // 無いので、スクリプトから見える物（種類・名前・タグ・動的プロパティ・体力）だけ覚えて remove し、release で同じ種類を湧かせて戻す（未確認: 装備・乗り物・NBT の細部は戻らない）。
    class BlockEntityStorageInfo {
        constructor() { priv89("BlockEntityStorageInfo")(); }
    }
    const BES_INFO = new WeakMap();
    const besInfo = (rec) => { const o = Object.create(BlockEntityStorageInfo.prototype); BES_INFO.set(o, rec); return o; };
    get89(BlockEntityStorageInfo, "definitionId", function () { return BES_INFO.get(this).d; });
    get89(BlockEntityStorageInfo, "uniqueId", function () { return BES_INFO.get(this).u; });

    function besSnapshot(e) {
        const s = { n: e.nameTag ?? "", t: e.getTags(), p: {} };
        try { for (const k of e.getDynamicPropertyIds()) s.p[k] = e.getDynamicProperty(k); } catch { /* 読めないものは持ち越さない */ }
        try { const h = e.getComponent("minecraft:health"); if (h) s.h = h.currentValue; } catch { /* 体力が無い */ }
        return s;
    }
    function besRestore(e, s) {
        try { if (s.n) e.nameTag = s.n; } catch { /* 名札を付けられない */ }
        for (const t of s.t ?? []) { try { e.addTag(t); } catch { /* 付けられないタグ */ } }
        for (const [k, v] of Object.entries(s.p ?? {})) { try { e.setDynamicProperty(k, v); } catch { /* 定義の無い値 */ } }
        try { if (s.h !== undefined) e.getComponent("minecraft:health").setCurrentValue(s.h); } catch { /* 体力が無い */ }
    }
    // 入れ物の中身の読み書き（b = { read(): [記録], write([記録]), dim(), at() }）
    function besMixin(C) {
        const B = (self) => self._bk();
        meth89(C, "getEntities", function () { return B(this).read().map(besInfo); });
        meth89(C, "size", function () { return B(this).read().length; });
        // 全部の記録の大きさ（バイト。動的プロパティの totalByteCount と同じ数え方の推測。未確認）
        meth89(C, "totalSize", function () { return B(this).read().reduce((n, r) => n + JSON.stringify(r).length, 0); });
        meth89(C, "store", function (entity) {
            if (!(entity instanceof Entity)) throw new TypeError("Native type conversion failed.\nFunction argument [0] ('entity') expected type: Entity");
            if (!entity.isValid) throw new KaroError("Entity is not valid");
            if (entity.typeId === "minecraft:player") throw new KaroError("Players cannot be stored in a block entity storage"); // 未確認: BDS の文
            const bk = B(this);
            const rec = { u: String(entity.id), d: entity.typeId, s: besSnapshot(entity) };
            const l = bk.read(); l.push(rec); bk.write(l);
            entity.remove();
            return besInfo(rec);
        });
        meth89(C, "release", function (id, location) {
            const bk = B(this), l = bk.read(), i = l.findIndex((r) => r.u === String(id));
            if (i < 0) throw new Error(`No stored entity with id ${id}`);
            const at = location ?? bk.at();
            const e = bk.dim().spawnEntity(l[i].d, at);
            besRestore(e, l[i].s);
            l.splice(i, 1); bk.write(l);
            return e;
        });
        meth89(C, "remove", function (id) {
            const bk = B(this), l = bk.read(), i = l.findIndex((r) => r.u === String(id));
            if (i < 0) return false;
            l.splice(i, 1); bk.write(l);
            return true;
        });
        // 別の入れ物（ブロック・アイテム・その入れ物のコンポーネント）へ記録をそのまま移す。返すのは移せたか（未確認）
        meth89(C, "transfer", function (id, dest) {
            const to = dest instanceof Block ? dest.getComponent("minecraft:block_entity_storage")
                : dest instanceof ItemStack ? dest.getComponent("minecraft:block_entity_storage") : dest;
            if (!to || typeof to._bk !== "function") throw new TypeError("Native type conversion failed.\nFunction argument [1] ('destination') expected a block entity storage");
            const from = B(this), l = from.read(), i = l.findIndex((r) => r.u === String(id));
            if (i < 0) throw new Error(`No stored entity with id ${id}`);
            const [rec] = l.splice(i, 1);
            from.write(l);
            const tb = to._bk(), tl = tb.read(); tl.push(rec); tb.write(tl);
            return true;
        });
    }
    // ブロック側: dynamic_properties を持てるブロック（アドオンの物）にだけ付く（アイテム側の「アドオンの物にいつも付く」に合わせた推測。未確認）
    // 値は動的プロパティの持ち主 blockes:<次元>:<x>:<y>:<z> へ JSON の文字で入れる（保存される。ブロックの動的プロパティの一覧には出ない）
    class BlockEntityStorageComponent extends BlockComponent {
        constructor(b) { super(b, "minecraft:block_entity_storage"); }
        static get componentId() { return "minecraft:block_entity_storage"; }
        _bk() {
            const b = this._b, t = b.typeId, o = `blockes:${b._dim._i}:${b._x}:${b._y}:${b._z}`;
            return {
                read() {
                    const raw = dpGet(o, "e");
                    if (typeof raw !== "string") return [];
                    try { const j = JSON.parse(raw); return j.t === t ? j.l : []; } catch { return []; } // 種類が変わっていたら古い記録は捨てる
                },
                write(l) { N.dp_set(o, "e", l.length ? JSON.stringify({ t, l }) : undefined); },
                dim: () => b.dimension,
                at: () => ({ x: b._x + 0.5, y: b._y + 1, z: b._z + 0.5 }),
            };
        }
    }
    besMixin(BlockEntityStorageComponent);
    {
        const g0 = Block.prototype.getComponent, gs0 = Block.prototype.getComponents;
        const has = (b) => { try { return !!N.bdp_cap(b.typeId); } catch { return false; } };
        Object.defineProperty(Block.prototype, "getComponent", { configurable: true, writable: true, value: function (name) {
            if (blockId(name) === "minecraft:block_entity_storage") return has(this) ? new BlockEntityStorageComponent(this) : undefined;
            return g0.call(this, name);
        } });
        Object.defineProperty(Block.prototype, "getComponents", { configurable: true, writable: true, value: function () {
            const l = gs0.call(this);
            if (has(this)) l.push(new BlockEntityStorageComponent(this));
            return l;
        } });
    }
    // アイテム側（63-item-more.js の ItemBlockEntityStorageComponent に足りない関数を足す。記録は ItemStack の中の bes）
    ItemBlockEntityStorageComponent.prototype._bk = function () {
        const it = this._it;
        return {
            read: () => (it._d.bes ?? []).map((r) => ({ ...r })),
            write: (l) => { if (l.length) it._d.bes = l; else delete it._d.bes; },
            // 未確認: BDS の release が出す場所の決め方。ここでは第 2 引数の場所（無ければ最初のプレイヤーの足元）に、その場所の次元へ
            dim: () => world.getDimension("overworld"),
            at: () => { throw new TypeError("ItemBlockEntityStorageComponent.release needs a location"); },
        };
    };
    besMixin(ItemBlockEntityStorageComponent);
    // 3 つ目の引数（次元）を使える形に: release(id, location, dimension?)
    {
        const r0 = ItemBlockEntityStorageComponent.prototype.release;
        meth89(ItemBlockEntityStorageComponent, "release", function (id, location, dimension) {
            if (dimension === undefined) return r0.call(this, id, location);
            const bk = this._bk; this._bk = function () { const o = bk.call(this); o.dim = () => dimension; return o; };
            try { return r0.call(this, id, location); } finally { delete this._bk; }
        });
    }
    {
        // 置いたブロックへ値や生き物を持ち越す戦利品の部品（欄は真偽の推測。JSON の名前も未確認）
        const C = { CarryOverBlockEntityDataFunction: class extends LIF {} }.CarryOverBlockEntityDataFunction;
        get89(C, "dynamicProperties", function () { return !!(this._j?.dynamic_properties ?? true); });
        get89(C, "entityStorage", function () { return !!(this._j?.entity_storage ?? true); });
        LOOT2.functions.carry_over_block_entity_data = (j) => { const o = Object.create(C.prototype); Object.defineProperty(o, "_j", { value: j ?? {} }); return o; };
        exportApi(S, { BlockEntityStorageComponent, BlockEntityStorageInfo, CarryOverBlockEntityDataFunction: C });
    }

    // ================= POI（村人の寝床・仕事場・鐘など） =================
    // 型は Java 版の村人の POI の表（home・各仕事場は ticket 1・射程 1、meeting（鐘）は 32・6、ハチの巣・避雷針・ネザーゲートは 0・1）。BDS 1.26.70.3 での値・名前は未確認。
    const POI_TYPES = {};
    const POI_OF_BLOCK = new Map();
    for (const [name, tickets, range, blocks, tags] of [
        ["home", 1, 1, ["minecraft:bed"], ["home"]],
        ["meeting", 32, 6, ["minecraft:bell"], ["meeting"]],
        ["armorer", 1, 1, ["minecraft:blast_furnace"], ["job_site"]],
        ["butcher", 1, 1, ["minecraft:smoker"], ["job_site"]],
        ["cartographer", 1, 1, ["minecraft:cartography_table"], ["job_site"]],
        ["cleric", 1, 1, ["minecraft:brewing_stand"], ["job_site"]],
        ["farmer", 1, 1, ["minecraft:composter"], ["job_site"]],
        ["fisherman", 1, 1, ["minecraft:barrel"], ["job_site"]],
        ["fletcher", 1, 1, ["minecraft:fletching_table"], ["job_site"]],
        ["leatherworker", 1, 1, ["minecraft:cauldron", "minecraft:water_cauldron", "minecraft:lava_cauldron", "minecraft:powder_snow_cauldron"], ["job_site"]],
        ["librarian", 1, 1, ["minecraft:lectern"], ["job_site"]],
        ["mason", 1, 1, ["minecraft:stonecutter_block"], ["job_site"]],
        ["shepherd", 1, 1, ["minecraft:loom"], ["job_site"]],
        ["toolsmith", 1, 1, ["minecraft:smithing_table"], ["job_site"]],
        ["weaponsmith", 1, 1, ["minecraft:grindstone"], ["job_site"]],
        ["beehive", 0, 1, ["minecraft:beehive"], ["bee_home"]],
        ["bee_nest", 0, 1, ["minecraft:bee_nest"], ["bee_home"]],
        ["lightning_rod", 0, 1, ["minecraft:lightning_rod", "minecraft:exposed_lightning_rod", "minecraft:weathered_lightning_rod", "minecraft:oxidized_lightning_rod"], []],
        ["nether_portal", 0, 1, ["minecraft:portal"], []],
    ]) {
        POI_TYPES[name] = { id: `minecraft:${name}`, name, tickets, range, tags };
        for (const b of blocks) POI_OF_BLOCK.set(b, POI_TYPES[name]);
    }
    class PoiBlockType { constructor() { priv89("PoiBlockType")(); } }
    const POI_T = new WeakMap(), POI_TOBJ = new Map();
    const poiTypeObj = (t) => {
        let o = POI_TOBJ.get(t.id);
        if (!o) { o = Object.create(PoiBlockType.prototype); POI_T.set(o, t); POI_TOBJ.set(t.id, o); }
        return o;
    };
    get89(PoiBlockType, "id", function () { return POI_T.get(this).id; });
    get89(PoiBlockType, "name", function () { return POI_T.get(this).name; });
    get89(PoiBlockType, "tickets", function () { return POI_T.get(this).tickets; });
    get89(PoiBlockType, "usableRange", function () { return POI_T.get(this).range; });
    meth89(PoiBlockType, "equals", function (o) { return o instanceof PoiBlockType && POI_T.get(o) === POI_T.get(this); });
    meth89(PoiBlockType, "hasTag", function (tag) { return POI_T.get(this).tags.includes(String(tag)); });

    class PoiBlockInstance { constructor() { priv89("PoiBlockInstance")(); } }
    const POI_I = new WeakMap();
    const poiInst = (d, x, y, z, t, used) => { const o = Object.create(PoiBlockInstance.prototype); POI_I.set(o, { d, x, y, z, t, used }); return o; };
    get89(PoiBlockInstance, "position", function () { const i = POI_I.get(this); return v3z({ x: i.x, y: i.y, z: i.z }); });
    // 残りの ticket（種類の数 - 使われている数）
    get89(PoiBlockInstance, "tickets", function () { const i = POI_I.get(this); return Math.max(0, i.t.tickets - i.used()); });
    get89(PoiBlockInstance, "type", function () { return poiTypeObj(POI_I.get(this).t); });

    const poiUsed = new Map();   // "次元:x,y,z" → 使われている ticket
    const poiTemp = new Map();   // "次元:x,y,z" → { t: 型, until: tick（無期限 Infinity） }
    const POI_SCAN_MAX = 32;     // 1 回に調べる射程の上限（立方体 65^3 ≒ 27 万マス。BDS は索引を持つが KDS には無く、ブロックを順に読む）
    const flr3 = (l) => ({ x: Math.floor(l.x), y: Math.floor(l.y), z: Math.floor(l.z) });
    class PoiBlockManager {
        constructor(dim) { Object.defineProperty(this, "_d", { value: dim }); }
        _key(p) { return `${this._d._i}:${p.x},${p.y},${p.z}`; }
        _typeAt(p) {
            const k = this._key(p), tmp = poiTemp.get(k);
            if (tmp && system.currentTick < tmp.until) return tmp.t;
            if (tmp) poiTemp.delete(k);
            const r = N.brid(this._d._i, p.x, p.y, p.z);
            return r < 0 ? undefined : POI_OF_BLOCK.get(permOf(r)._d[0]);
        }
        _inst(p, t) { const k = this._key(p); return poiInst(this._d._i, p.x, p.y, p.z, t, () => poiUsed.get(k) ?? 0); }
        at(l) { const p = flr3(l), t = this._typeAt(p); return t ? this._inst(p, t) : undefined; }
        exists(l) { return this._typeAt(flr3(l)) !== undefined; }
        // filter: PoiBlockOccupancyFilter（Any・Full・HasVacancy。既定 Any）。filter が配列/オブジェクトの {types} のときは種類の絞り込み
        _scan(center, range, filter, shape) {
            const c = flr3(center), r = Math.min(Math.max(0, Math.floor(range)), POI_SCAN_MAX);
            const occ = typeof filter === "string" ? filter : "Any";
            const types = Array.isArray(filter) ? filter : filter?.types;
            const out = [];
            const ry = r;
            for (let x = c.x - r; x <= c.x + r; x++) for (let z = c.z - r; z <= c.z + r; z++) for (let y = c.y - ry; y <= c.y + ry; y++) {
                const p = { x, y, z };
                if (shape === "range" && (x - c.x) ** 2 + (y - c.y) ** 2 + (z - c.z) ** 2 > r * r) continue;
                const t = this._typeAt(p);
                if (!t) continue;
                if (types && !types.some((q) => (typeof q === "string" ? q : q?.id) === t.id)) continue;
                const left = t.tickets - (poiUsed.get(this._key(p)) ?? 0);
                if (occ === "HasVacancy" && left <= 0) continue;
                if (occ === "Full" && left > 0) continue;
                out.push({ i: this._inst(p, t), d: (x - c.x) ** 2 + (y - c.y) ** 2 + (z - c.z) ** 2 });
            }
            return out;
        }
        getInRange(center, range, filter) { return this._scan(center, range, filter, "range").map((o) => o.i); }
        getInRangeSorted(center, range, filter) { return this._scan(center, range, filter, "range").sort((a, b) => a.d - b.d).map((o) => o.i); }
        // 水平は正方形（中心から range ブロック）、高さも ±range（未確認）
        getInSquare(center, range, filter) { return this._scan(center, range, filter, "square").map((o) => o.i); }
        // ticket を 1 つ取る（取れたら true。ticket が残っていなければ false。POI で無い所は投げる: 未確認）
        take(l) {
            const p = flr3(l), t = this._typeAt(p);
            if (!t) throw new KaroError("No point of interest at that location");
            const k = this._key(p), u = poiUsed.get(k) ?? 0;
            if (u >= t.tickets) return false;
            poiUsed.set(k, u + 1);
            return true;
        }
        release(l) {
            const p = flr3(l), t = this._typeAt(p);
            if (!t) throw new KaroError("No point of interest at that location");
            const k = this._key(p), u = poiUsed.get(k) ?? 0;
            if (u <= 0) return false;
            if (u === 1) poiUsed.delete(k); else poiUsed.set(k, u - 1);
            return true;
        }
        // 一時的な POI（ブロックが POI でなくても、duration tick の間 type の POI として扱う。duration を省くとずっと）
        addTemporary(l, type, duration) {
            const t = type instanceof PoiBlockType ? POI_T.get(type) : POI_TYPES[String(type).replace(/^minecraft:/, "")];
            if (!t) throw new KaroError(`Unknown POI type '${type}'`);
            const p = flr3(l);
            poiTemp.set(this._key(p), { t, until: duration === undefined ? Infinity : system.currentTick + Math.max(0, Math.floor(duration)) });
            return this._inst(p, t);
        }
    }
    class PoiManager { constructor() { priv89("PoiManager")(); } }
    get89(PoiManager, "blocks", function () { return this._b; });
    const POI_MGR = new Map();
    get89(Dimension, "poiManager", function () {
        let m = POI_MGR.get(this._i);
        if (!m) { m = Object.create(PoiManager.prototype); Object.defineProperty(m, "_b", { value: new PoiBlockManager(this) }); POI_MGR.set(this._i, m); }
        return m;
    });
    exportApi(S, { PoiBlockInstance, PoiBlockManager, PoiBlockType, PoiManager });

    // ================= ブロックの名前つき tick =================
    // 時間が来たらそのブロックの独自コンポーネントの onNamedTick を呼ぶ（名前は BlockComponentNamedTickEvent.name）。メモリだけ（再起動では消える。BDS が保存するかは未確認）。
    const namedTicks = new Map(); // "次元:x,y,z" → [{ name, at }]
    let namedTimer = null;
    const ntKey = (b) => `${b._dim._i}:${b._x}:${b._y}:${b._z}`;
    function namedRun() {
        const now = system.currentTick;
        for (const [k, l] of [...namedTicks]) {
            const due = l.filter((t) => t.at <= now);
            if (!due.length) continue;
            const rest = l.filter((t) => t.at > now);
            if (rest.length) namedTicks.set(k, rest); else namedTicks.delete(k);
            const [d, x, y, z] = k.split(":").map(Number);
            let b;
            try { b = world.getDimension(DIMS[d]).getBlock({ x, y, z }); } catch { b = undefined; }
            if (!b) continue; // 読み込まれていない所では呼ばない（未確認: BDS は読み込まれるまで持つのかもしれない）
            for (const t of due) {
                try { W1.bcFire(b.permutation, "onNamedTick", { block: b, dimension: b.dimension, name: t.name, isMine: () => true }); } catch (e) { console.error("[onNamedTick]", e); }
            }
        }
        if (!namedTicks.size && namedTimer !== null) { system.clearRun(namedTimer); namedTimer = null; }
    }
    meth89(Block, "scheduleNamedTick", function (name, delay) {
        if (typeof name !== "string") throw new TypeError("Native type conversion failed.\nFunction argument [0] ('name') expected type: string");
        const n = Number(delay);
        if (!Number.isFinite(n) || n < 0) throw new RangeError("scheduleNamedTick: delay must be a non-negative number");
        this._rid();
        const k = ntKey(this), l = namedTicks.get(k) ?? [];
        l.push({ name, at: system.currentTick + Math.max(1, Math.floor(n)) });
        namedTicks.set(k, l);
        if (namedTimer === null) namedTimer = system.runInterval(namedRun, 1);
    });
    // name を省くと全部
    meth89(Block, "hasScheduledNamedTick", function (name) { return (namedTicks.get(ntKey(this)) ?? []).some((t) => name === undefined || t.name === name); });
    meth89(Block, "getScheduledNamedTickCount", function (name) { return (namedTicks.get(ntKey(this)) ?? []).filter((t) => name === undefined || t.name === name).length; });
    // 返す形は名前の並び（時刻の順。同じ名前は回数だけ並ぶ。未確認: BDS は名前と残り tick の組かもしれない）
    meth89(Block, "getAllScheduledNamedTicks", function () { return (namedTicks.get(ntKey(this)) ?? []).slice().sort((a, b) => a.at - b.at).map((t) => t.name); });
    meth89(Block, "removeScheduledNamedTicks", function (name) {
        const k = ntKey(this), l = namedTicks.get(k) ?? [];
        const rest = l.filter((t) => name !== undefined && t.name !== name);
        if (rest.length) namedTicks.set(k, rest); else namedTicks.delete(k);
        return l.length - rest.length;
    });

    // ================= 箱の一番近い・遠い点 =================
    // 箱の中のブロックの位置のうち、l に一番近い・一番遠いもの（返すのは {z,y,x}。同じ距離のときの選び方は未確認）
    meth89(BlockVolumeBase, "getClosest", function (l) {
        if (this instanceof ListBlockVolume) {
            let best, bd = Infinity;
            for (const p of this._s.values()) { const d = (p.x + 0.5 - l.x) ** 2 + (p.y + 0.5 - l.y) ** 2 + (p.z + 0.5 - l.z) ** 2; if (d < bd) { bd = d; best = p; } }
            return best ? v3z(best) : undefined;
        }
        const [a, b] = this._box();
        const c = (v, lo, hi) => Math.min(hi, Math.max(lo, Math.floor(v)));
        return v3z({ x: c(l.x, a.x, b.x), y: c(l.y, a.y, b.y), z: c(l.z, a.z, b.z) });
    });
    meth89(BlockVolumeBase, "getFarthest", function (l) {
        if (this instanceof ListBlockVolume) {
            let best, bd = -1;
            for (const p of this._s.values()) { const d = (p.x + 0.5 - l.x) ** 2 + (p.y + 0.5 - l.y) ** 2 + (p.z + 0.5 - l.z) ** 2; if (d > bd) { bd = d; best = p; } }
            return best ? v3z(best) : undefined;
        }
        const [a, b] = this._box();
        const f = (v, lo, hi) => (Math.abs(v - (lo + 0.5)) >= Math.abs(v - (hi + 0.5)) ? lo : hi);
        return v3z({ x: f(l.x, a.x, b.x), y: f(l.y, a.y, b.y), z: f(l.z, a.z, b.z) });
    });

    // ================= Dimension.cloneBlocks・calculateClosestBiomeFromSeed =================
    // cloneBlocks(source, destination, options?): /clone と同じ（options.cloneMode は CloneMode: Copy 0・ForceCopy 1・Move 2。
    // 返す値は写したブロックの数、写せなければ 0 のつもり。型は未確認）。source は箱（BlockVolume・ListBlockVolume は外側の箱）
    meth89(Dimension, "cloneBlocks", function (source, destination, options) {
        const [a, b] = source._box();
        const mode = options?.cloneMode;
        const m = mode === 2 || mode === "Move" ? "move" : mode === 1 || mode === "ForceCopy" ? "force" : "normal";
        const ok = N.cmd("", this._i, `clone ${a.x} ${a.y} ${a.z} ${b.x} ${b.y} ${b.z} ${Math.floor(destination.x)} ${Math.floor(destination.y)} ${Math.floor(destination.z)} replace ${m}`) > 0;
        bump();
        return ok ? (b.x - a.x + 1) * (b.y - a.y + 1) * (b.z - a.z + 1) : 0;
    });
    // calculateClosestBiomeFromSeed(biome, origin, ...): 生成の気候の雑音から origin に一番近いそのバイオームの地点を返す（無ければ undefined）。
    // 雑音の種はこのワールドのものだけで、第 3 引数以降（種・探す範囲）は無視する（BDS は渡した種で計算するはずだが KDS は任意の種では計算できない。未確認）
    meth89(Dimension, "calculateClosestBiomeFromSeed", function (biome, origin) {
        const id = typeof biome === "string" ? biome : biome?.id;
        const r = N.w1_locate_biome(this._i, String(id), origin?.x ?? 0, origin?.z ?? 0, 6400, 64);
        if (!r) return undefined;
        const [x, y, z] = JSON.parse(r);
        return v3z({ x, y, z });
    });

    // ================= レシピのクラフト（石切台など）の文脈 =================
    // BlockRecipeCraftingComponent.getCraftingContext は誰も使っていないとき undefined（63-world1.js）。ここはクラスと、中身を渡されたときの動きだけ
    // 中身 c = { slots: [ItemStack|undefined], recipes: [レシピ名], out: ItemStack|undefined }
    const InvalidRecipeError = karoErrClass("InvalidRecipeError");
    errField(InvalidRecipeError.prototype, "recipeId");
    class RecipeCraftingContext { constructor() { priv89("RecipeCraftingContext")(); } }
    const RCC = new WeakMap();
    const rccOf = (self) => RCC.get(self) ?? (() => { throw new TypeError("Native type conversion failed."); })();
    get89(RecipeCraftingContext, "inputSlotCount", function () { return rccOf(this).slots.length; });
    get89(RecipeCraftingContext, "isValid", function () { return !rccOf(this).dead; });
    get89(RecipeCraftingContext, "validRecipes", function () { return rccOf(this).recipes.slice(); });
    const rccSlot = (c, i) => { if (!Number.isInteger(i) || i < 0 || i >= c.slots.length) throw ierr("ArgumentOutOfBoundsError", `Slot index ${i} is out of bounds (0 - ${c.slots.length - 1})`); return i; };
    meth89(RecipeCraftingContext, "getInputItem", function (i) { const c = rccOf(this); return c.slots[rccSlot(c, i)]; });
    meth89(RecipeCraftingContext, "setInputItem", function (i, item) { const c = rccOf(this); c.slots[rccSlot(c, i)] = item; });
    meth89(RecipeCraftingContext, "getOutputItem", function () { return rccOf(this).out; });
    meth89(RecipeCraftingContext, "setSelectedRecipe", function (id) {
        const c = rccOf(this);
        if (!c.recipes.includes(String(id))) throw new InvalidRecipeError(`Recipe '${id}' is not valid for this crafting context`, { recipeId: String(id) });
        c.sel = String(id);
    });
    // 受け持ち外から文脈を作る口（石切台の「使っている間」を作る人が使う）
    W1.makeCraftingContext = (c) => { const o = Object.create(RecipeCraftingContext.prototype); RCC.set(o, c); return o; };
    exportApi(S, { RecipeCraftingContext, InvalidRecipeError });

    // ================= ブロックに乗る（Entity.*PassengerOfBlock） =================
    // 乗っている印だけ持つ（KDS には「ブロックの座席」の保持が無いので、動かないように固定はしない。未確認: BDS は座席に固定する）。
    // エンティティが無くなる・ブロックが空気になると降りた扱い
    const onBlock = new Map(); // エンティティの id → { dim, x, y, z }
    get89(Entity, "isPassengerOfBlock", function () {
        const r = onBlock.get(String(this._id));
        if (!r) return false;
        let ok = false;
        try { ok = this.isValid && N.brid(r.dim, r.x, r.y, r.z) >= 0 && !/air$/.test(permOf(N.brid(r.dim, r.x, r.y, r.z))._d[0]); } catch { ok = false; }
        if (!ok) onBlock.delete(String(this._id));
        return ok;
    });
    meth89(Entity, "startPassengerOfBlock", function (block) {
        if (!(block instanceof Block)) throw new TypeError("Native type conversion failed.\nFunction argument [0] ('block') expected type: Block");
        this._need();
        block._rid();
        onBlock.set(String(this._id), { dim: block._dim._i, x: block._x, y: block._y, z: block._z });
    });
    meth89(Entity, "stopPassengerOfBlock", function () { this._need(); onBlock.delete(String(this._id)); });
