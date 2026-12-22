// ScriptAPI の JS 側の一部（89-storage-poi.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 89-s2-late.js（戦利品の部品 LIF・LOOT2）と 63-world1.js（W1.bcFire）の後ろ・90-modules.js の前に置く。
// 入れたもの（@minecraft/server 2.13.0-beta.1.26.70-stable）:
//   BlockEntityStorageComponent（componentId は minecraft:entity_storage）・BlockEntityStorageInfo・ItemBlockEntityStorageComponent の残り・CarryOverBlockEntityDataFunction
//   PoiBlockInstance・PoiBlockManager・PoiBlockType・PoiManager・Dimension.poiManager
//   Block の名前つき tick（scheduleNamedTick など）・BlockVolumeBase.getClosest/getFarthest・Dimension.cloneBlocks/calculateClosestBiomeFromSeed
//   RecipeCraftingContext・InvalidRecipeError・Entity.isPassengerOfBlock/startPassengerOfBlock/stopPassengerOfBlock
// 形・投げる例外は 2.13.0-beta.1.26.70-stable の index.d.ts（/srv/bulk/work/sapi-dts/）の説明文に合わせた（12/11）。
//   BDS 1.26.70.3 の実機では撮っていない。値の細部で d.ts に書いていないものは各所に「未確認」と書いた。
    const def89 = (C, name, desc) => Object.defineProperty(C.prototype, name, { configurable: true, writable: true, ...desc });
    const meth89 = (C, name, f) => def89(C, name, { value: f });
    const get89 = (C, name, f) => Object.defineProperty(C.prototype, name, { configurable: true, enumerable: true, get: f });
    const priv89 = (name) => () => { throw new TypeError(`No constructor for native class '${name}'.`); };
    const v3z = (v) => ({ z: v.z, y: v.y, x: v.x }); // BDS の Vector3 は {z,y,x} の並び（getMin と同じ）
    // 63-world1.js・21-entity-comp.js が exportApi した例外をその名前で作る（無ければ karoErrClass）
    const E89 = {};
    const serr = (name, msg, fields) => new (EXPORT[S]?.[name] ?? (E89[name] ??= karoErrClass(name)))(msg, fields);
    const conv89 = (i, n, t) => new TypeError(`Native type conversion failed.\nFunction argument [${i}] ('${n}') expected type: ${t}`);
    // ブロックが今読める所か（d.ts: 読み込まれていない所は LocationInUnloadedChunkError、世界の外は LocationOutOfWorldBoundariesError）
    const blockOk89 = (b) => {
        if (N.brid(b._dim._i, b._x, b._y, b._z) >= 0) return;
        const hr = b._dim.heightRange;
        if (b._y < hr.min || b._y >= hr.max) throw serr("LocationOutOfWorldBoundariesError", `Location is outside of the world boundaries: ${b._x}, ${b._y}, ${b._z}`);
        throw serr("LocationInUnloadedChunkError", `Location is in an unloaded chunk: ${b._x}, ${b._y}, ${b._z}`);
    };

    // ================= エンティティの入れ物（entity_storage） =================
    // BDS はエンティティを NBT ごとブロックのブロックエンティティ（またはアイテム）へしまう。KDS には「生き物を NBT にしまって戻す」道が
    // 無いので、スクリプトから見える物（種類・名前・タグ・動的プロパティ・体力・しまった場所と向き）だけ覚えて remove し、release で同じ種類を湧かせて戻す
    // （未確認: 装備・乗り物・NBT の細部は戻らない）。d.ts: 1 つの入れ物に最大 4 体（全パックの合計）・プレイヤーは不可・乗っている/乗せている物は不可。
    // KDS は 1 パックの分しか持たない（パックごとの入れ物・totalSize の「全パックの合計」の区別は付けない。未確認）。
    const BES_MAX = 4;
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
    // 乗っている・乗せているエンティティはしまえない（d.ts）
    function besBusy(e) {
        try { if (e.getComponent("minecraft:rideable")?.getRiders?.().length) return true; } catch { /* 乗れない物 */ }
        try { if (e.getComponent("minecraft:riding")) return true; } catch { /* 乗っていない */ }
        return false;
    }
    // 入れ物の中身の読み書き（kind は "block" か "item"。b = { read(): [記録], write([記録]) }）
    function besMixin(C, kind) {
        const B = (self) => self._bk();
        const idOf = (id) => { if (typeof id !== "string") throw conv89(0, "entityId", "string"); return id; };
        const noId = (id) => new KaroError(`No entity with id '${id}' is stored by this content pack`);
        meth89(C, "getEntities", function () { return B(this).read().map(besInfo); });
        meth89(C, "size", function () { return B(this).read().length; });
        // 全パックの合計（KDS は 1 パック分だけ持つので size と同じ。未確認）
        meth89(C, "totalSize", function () { return B(this).read().length; });
        // しまって remove する。返すのは「しまったエンティティの unique ID」（文字）
        meth89(C, "store", function (entity) {
            const bk = B(this);
            if (!(entity instanceof Entity)) throw conv89(0, "entity", "Entity");
            if (!entity.isValid) throw new KaroError("Entity is not valid");
            if (entity.typeId === "minecraft:player") throw new KaroError("Players cannot be stored in entity storage"); // 未確認: BDS の文
            if (besBusy(entity)) throw new KaroError("Entities that are riding or have passengers cannot be stored"); // 未確認: BDS の文
            const l = bk.read();
            if (l.length >= BES_MAX) throw new KaroError("The entity storage is full"); // 未確認: BDS の文
            const loc = entity.location;
            let rot; try { const r = entity.getRotation(); rot = [r.x, r.y]; } catch { rot = [0, 0]; }
            const rec = { u: String(entity.id), d: entity.typeId, w: { dm: entity.dimension._i, x: loc.x, y: loc.y, z: loc.z, r: rot }, s: besSnapshot(entity) };
            if (l.some((r) => r.u === rec.u)) throw new KaroError("The entity is already stored");
            l.push(rec); bk.write(l);
            entity.remove();
            return rec.u;
        });
        // 取り出して世界へ戻す。ブロックの入れ物は「しまったときの場所」へ。アイテムの入れ物は第 2 引数の DimensionLocation へ
        meth89(C, "release", function (entityId, location) {
            const bk = B(this), l = bk.read(), id = idOf(entityId), i = l.findIndex((r) => r.u === id);
            if (i < 0) throw noId(id);
            const rec = l[i];
            let dim, at, rot = rec.w?.r;
            if (kind === "item") {
                // d.ts: 有限の数で、世界の中で、読み込まれて tick している場所
                if (!location || !(location.dimension instanceof Dimension)) throw conv89(1, "location", "DimensionLocation");
                if (![location.x, location.y, location.z].every((n) => Number.isFinite(n))) throw new KaroError("The release location must be finite");
                const hr = location.dimension.heightRange;
                if (location.y < hr.min || location.y >= hr.max) throw serr("LocationOutOfWorldBoundariesError", `Location is outside of the world boundaries: ${location.x}, ${location.y}, ${location.z}`);
                dim = location.dimension; at = { x: location.x, y: location.y, z: location.z };
            } else {
                dim = world.getDimension(DIMS[rec.w?.dm ?? this._b._dim._i]);
                at = rec.w ? { x: rec.w.x, y: rec.w.y, z: rec.w.z } : { x: this._b._x + 0.5, y: this._b._y + 1, z: this._b._z + 0.5 };
            }
            const e = dim.spawnEntity(rec.d, at); // 失敗したら投げる（入れ物の中身はそのまま）
            try { if (rot) e.setRotation({ x: rot[0], y: rot[1] }); } catch { /* 向きを変えられない物 */ }
            besRestore(e, rec.s);
            l.splice(i, 1); bk.write(l);
            return e;
        });
        // 世界へ戻さず、ただ消す（落とし物も経験値も出さない）。無い ID は投げる
        meth89(C, "remove", function (entityId) {
            const bk = B(this), l = bk.read(), id = idOf(entityId), i = l.findIndex((r) => r.u === id);
            if (i < 0) throw noId(id);
            l.splice(i, 1); bk.write(l);
        });
        // 別のブロックの入れ物へ記録をそのまま移す（戻り値なし）。ブロックの入れ物どうしは同じ次元の別のブロックだけ。アイテムからはどの次元のブロックへも
        meth89(C, "transfer", function (entityId, targetBlock) {
            const from = B(this), id = idOf(entityId);
            if (!(targetBlock instanceof Block)) throw conv89(1, "targetBlock", "Block");
            blockOk89(targetBlock);
            if (kind === "block") {
                const sb = this._b;
                if (targetBlock._dim._i !== sb._dim._i) throw new KaroError("The target block must be in the same dimension as the source block");
                if (targetBlock._x === sb._x && targetBlock._y === sb._y && targetBlock._z === sb._z) throw new KaroError("The source and target blocks are the same");
            }
            const to = targetBlock.getComponent("minecraft:entity_storage");
            if (!to) throw new KaroError("The target block has no entity storage");
            const l = from.read(), i = l.findIndex((r) => r.u === id);
            if (i < 0) throw noId(id);
            const tb = to._bk(), tl = tb.read();
            if (tl.length >= BES_MAX) throw new KaroError("The target entity storage is full");
            if (tl.some((r) => r.u === id)) throw new KaroError("The entity id is already stored at the target");
            const [rec] = l.splice(i, 1);
            tl.push(rec); tb.write(tl);
            from.write(l);
        });
    }
    // ブロック側: block_entity に entity_storage を書いた物（アドオンのブロック）にだけ付く。entity_storage の欄の名前は未確認の推測で、
    // 無い物でも dynamic_properties を持つブロックには付ける（アイテム側の「アドオンの物にいつも付く」に合わせた推測。未確認）。
    // 値は動的プロパティの持ち主 blockes:<次元>:<x>:<y>:<z> へ JSON の文字で入れる（保存される。ブロックの動的プロパティの一覧には出ない）
    class BlockEntityStorageComponent extends BlockComponent {
        constructor(b) { super(b, "minecraft:entity_storage"); }
        static get componentId() { return "minecraft:entity_storage"; }
        _bk() {
            const b = this._b;
            blockOk89(b); // 読めない所は LocationInUnloadedChunkError / LocationOutOfWorldBoundariesError
            const t = b.typeId, o = `blockes:${b._dim._i}:${b._x}:${b._y}:${b._z}`;
            return {
                read() {
                    const raw = dpGet(o, "e");
                    if (typeof raw !== "string") return [];
                    try { const j = JSON.parse(raw); return j.t === t ? j.l : []; } catch { return []; } // 種類が変わっていたら古い記録は捨てる
                },
                write(l) { N.dp_set(o, "e", l.length ? JSON.stringify({ t, l }) : undefined); },
            };
        }
    }
    besMixin(BlockEntityStorageComponent, "block");
    {
        const g0 = Block.prototype.getComponent, gs0 = Block.prototype.getComponents;
        const has = (b) => {
            let t; try { t = b.typeId; } catch { return false; }
            try { if (N.bes_cap(t)) return true; } catch { /* 読めない */ }
            try { return !!N.bdp_cap(t); } catch { return false; }
        };
        // 名前は 'minecraft:entity_storage' と短い 'entity_storage'（名前空間なしは minecraft: を補う。d.ts の BlockComponentTypeMap）
        Object.defineProperty(Block.prototype, "getComponent", { configurable: true, writable: true, value: function (name) {
            if (blockId(name) === "minecraft:entity_storage") return has(this) ? new BlockEntityStorageComponent(this) : undefined;
            return g0.call(this, name);
        } });
        Object.defineProperty(Block.prototype, "getComponents", { configurable: true, writable: true, value: function () {
            const l = gs0.call(this);
            if (has(this)) l.push(new BlockEntityStorageComponent(this));
            return l;
        } });
    }
    // アイテム側（63-item-more.js の ItemBlockEntityStorageComponent に足りない関数を足す。記録は ItemStack の中の bes）。
    // d.ts: アイテム側の release は (entityId, location: DimensionLocation)・transfer は (entityId, targetBlock: Block)
    ItemBlockEntityStorageComponent.prototype._bk = function () {
        const it = this._it;
        return {
            read: () => (it._d.bes ?? []).map((r) => ({ ...r })),
            write: (l) => { if (l.length) it._d.bes = l; else delete it._d.bes; },
        };
    };
    besMixin(ItemBlockEntityStorageComponent, "item");
    {
        // 置いたブロックへ値や生き物を持ち越す戦利品の部品。d.ts: entityStorage の既定は false（dynamic_properties とは独立）。
        // dynamicProperties の既定と、JSON の dynamic_properties の名前は未確認
        const C = { CarryOverBlockEntityDataFunction: class extends LIF {} }.CarryOverBlockEntityDataFunction;
        get89(C, "dynamicProperties", function () { return !!(this._j?.dynamic_properties ?? true); });
        get89(C, "entityStorage", function () { return !!(this._j?.entity_storage ?? false); });
        LOOT2.functions.carry_over_block_entity_data = (j) => { const o = Object.create(C.prototype); Object.defineProperty(o, "_j", { value: j ?? {} }); return o; };
        exportApi(S, { BlockEntityStorageComponent, BlockEntityStorageInfo, CarryOverBlockEntityDataFunction: C });
    }

    // ================= POI（村人の寝床・仕事場・鐘など） =================
    // 型は Java 版の村人の POI の表（home・各仕事場は ticket 1・射程 1、meeting（鐘）は 32・6、ハチの巣・避雷針・ネザーゲートは 0・1）。
    // BDS 1.26.70.3 での型の名前・番号（id）・タグの名前は未確認（名前は minecraft:<名前>、id は下の並びの番号、タグは minecraft:<名前> の推測。比べるときは minecraft: を付けても外しても同じに扱う）。
    const POI_LIST = [];
    const POI_BY_NAME = {};
    const POI_OF_BLOCK = new Map();
    const pn = (s) => String(s).replace(/^minecraft:/, "");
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
        const t = { id: POI_LIST.length, name: `minecraft:${name}`, tickets, range, tags };
        POI_LIST.push(t); POI_BY_NAME[name] = t;
        for (const b of blocks) POI_OF_BLOCK.set(b, t);
    }
    class PoiBlockType { constructor() { priv89("PoiBlockType")(); } }
    const POI_T = new WeakMap(), POI_TOBJ = new Map();
    const poiTypeObj = (t) => {
        let o = POI_TOBJ.get(t.id);
        if (!o) { o = Object.create(PoiBlockType.prototype); POI_T.set(o, t); POI_TOBJ.set(t.id, o); }
        return o;
    };
    const poiHasTag = (t, tag) => t.tags.some((g) => g === pn(tag));
    get89(PoiBlockType, "id", function () { return POI_T.get(this).id; });
    get89(PoiBlockType, "name", function () { return POI_T.get(this).name; });
    get89(PoiBlockType, "tickets", function () { return POI_T.get(this).tickets; });
    get89(PoiBlockType, "usableRange", function () { return POI_T.get(this).range; });
    meth89(PoiBlockType, "equals", function (o) { if (!(o instanceof PoiBlockType)) throw conv89(0, "other", "PoiBlockType"); return POI_T.get(o) === POI_T.get(this); });
    meth89(PoiBlockType, "hasTag", function (tag) { if (typeof tag !== "string") throw conv89(0, "tag", "string"); return poiHasTag(POI_T.get(this), tag); });

    class PoiBlockInstance { constructor() { priv89("PoiBlockInstance")(); } }
    const POI_I = new WeakMap();
    const poiInst = (d, x, y, z, t, used) => { const o = Object.create(PoiBlockInstance.prototype); POI_I.set(o, { d, x, y, z, t, used }); return o; };
    get89(PoiBlockInstance, "position", function () { const i = POI_I.get(this); return v3z({ x: i.x, y: i.y, z: i.z }); });
    // 今取れる ticket の数（型の数 - 使われている数）
    get89(PoiBlockInstance, "tickets", function () { const i = POI_I.get(this); return Math.max(0, i.t.tickets - i.used()); });
    get89(PoiBlockInstance, "type", function () { return poiTypeObj(POI_I.get(this).t); });

    const poiUsed = new Map();   // "次元:x,y,z" → 使われている ticket
    const poiTemp = new Map();   // "次元:x,y,z" → { t: 型 }（addTemporary。チャンクの読み直しで消えるはずだが KDS は消さない。未確認）
    const POI_SCAN_MAX = 32;     // 1 回に調べる射程の上限（立方体 65^3 ≒ 27 万マス。BDS は索引を持つが KDS には無く、ブロックを順に読む。これより大きい半径は 32 に切る）
    const flr3 = (l) => ({ x: Math.floor(l.x), y: Math.floor(l.y), z: Math.floor(l.z) });
    const vec89 = (l, i, n) => { if (!l || ![l.x, l.y, l.z].every((v) => typeof v === "number")) throw conv89(i, n, "Vector3"); return l; };
    // フィルター: 関数（型を受けて真偽）・{ name }（型の名前とぴったり）・{ tags }（全部のタグを持つ型）
    function poiFilter(f, i) {
        if (typeof f === "function") return (t) => !!f(poiTypeObj(t));
        if (f && typeof f === "object" && typeof f.name === "string") { const n = pn(f.name); return (t) => pn(t.name) === n; }
        if (f && typeof f === "object" && Array.isArray(f.tags)) return (t) => f.tags.every((g) => poiHasTag(t, g));
        throw conv89(i, "filter", "((arg0: PoiBlockType) => boolean) | PoiNameFilter | PoiTagFilter");
    }
    const OCC = ["Any", "Full", "HasVacancy"];
    class PoiBlockManager {
        constructor(dim) { Object.defineProperty(this, "_d", { value: dim }); }
        _key(p) { return `${this._d._i}:${p.x},${p.y},${p.z}`; }
        _typeAt(p) {
            const tmp = poiTemp.get(this._key(p));
            if (tmp) return tmp.t;
            const r = N.brid(this._d._i, p.x, p.y, p.z);
            return r < 0 ? undefined : POI_OF_BLOCK.get(permOf(r)._d[0]);
        }
        _inst(p, t) { const k = this._key(p); return poiInst(this._d._i, p.x, p.y, p.z, t, () => poiUsed.get(k) ?? 0); }
        // 位置の POI の型（無ければ undefined）
        at(position) { const t = this._typeAt(flr3(vec89(position, 0, "position"))); return t ? poiTypeObj(t) : undefined; }
        exists(position, filter) {
            vec89(position, 0, "position");
            const f = poiFilter(filter, 1);
            const t = this._typeAt(flr3(position));
            return !!t && f(t);
        }
        // 立方体の中を順に読んで、フィルター・数え方（Any・Full・HasVacancy。既定 Any）に合うものを集める。shape: "range"（球）か "square"（各軸 ±半径）
        _scan(filter, center, radius, occupancy, shape) {
            const f = poiFilter(filter, 0);
            vec89(center, 1, "center");
            if (typeof radius !== "number" || Number.isNaN(radius)) throw conv89(2, "blockRadius", "number");
            if (occupancy !== undefined && !OCC.includes(occupancy)) throw conv89(3, "occupancyFilter", "PoiBlockOccupancyFilter");
            const occ = occupancy ?? "Any";
            const r = Math.min(Math.max(0, radius), POI_SCAN_MAX);
            const out = [];
            if (radius < 0) return out;
            for (let x = Math.floor(center.x - r); x <= Math.floor(center.x + r); x++) for (let z = Math.floor(center.z - r); z <= Math.floor(center.z + r); z++) for (let y = Math.floor(center.y - r); y <= Math.floor(center.y + r); y++) {
                // 距離は位置（整数）と center の間（未確認: BDS はブロックの中心から測るかもしれない）
                const d = (x - center.x) ** 2 + (y - center.y) ** 2 + (z - center.z) ** 2;
                if (shape === "range" ? d > r * r : (Math.abs(x - center.x) > r || Math.abs(y - center.y) > r || Math.abs(z - center.z) > r)) continue;
                const p = { x, y, z };
                const t = this._typeAt(p);
                if (!t || !f(t)) continue;
                const left = t.tickets - (poiUsed.get(this._key(p)) ?? 0);
                if (occ === "HasVacancy" && left <= 0) continue;
                if (occ === "Full" && left > 0) continue;
                out.push({ i: this._inst(p, t), d, p });
            }
            return out;
        }
        // filter・center・blockRadius（中心からの 3 次元の距離）・occupancyFilter?（既定 Any）。順番は決まっていない
        getInRange(filter, center, blockRadius, occupancyFilter) { return this._scan(filter, center, blockRadius, occupancyFilter, "range").map((o) => o.i); }
        // 近い順。返すのは { poi, distance }（distance は距離の 2 乗）
        getInRangeSorted(filter, center, blockRadius, occupancyFilter) {
            return this._scan(filter, center, blockRadius, occupancyFilter, "range").sort((a, b) => a.d - b.d).map((o) => ({ distance: o.d, poi: o.i }));
        }
        // 中心から各軸 ±blockRadius の立方体の中
        getInSquare(filter, center, blockRadius, occupancyFilter) { return this._scan(filter, center, blockRadius, occupancyFilter, "square").map((o) => o.i); }
        // 射程の中で一番近い、ticket が残っている合うものの ticket を 1 つ取り、その位置を返す（無ければ undefined）
        take(filter, center, blockRadius) {
            const l = this._scan(filter, center, blockRadius, "HasVacancy", "range").sort((a, b) => a.d - b.d);
            if (!l.length) return undefined;
            const p = l[0].p, k = this._key(p);
            poiUsed.set(k, (poiUsed.get(k) ?? 0) + 1);
            return v3z(p);
        }
        // 取っていた ticket を 1 つ返す。POI が無い・取っていないときは false（投げない）
        release(center) {
            const p = flr3(vec89(center, 0, "center")), t = this._typeAt(p);
            if (!t) return false;
            const k = this._key(p), u = poiUsed.get(k) ?? 0;
            if (u <= 0) return false;
            if (u === 1) poiUsed.delete(k); else poiUsed.set(k, u - 1);
            return true;
        }
        // 一時的な POI（ブロックが POI でなくても type の POI として扱う。poi は PoiBlockType・型の名前・型の番号。戻り値なし）
        addTemporary(position, poi) {
            vec89(position, 0, "position");
            const t = typeof poi === "number" ? POI_LIST[poi] : poi instanceof PoiBlockType ? POI_T.get(poi) : typeof poi === "string" ? POI_BY_NAME[pn(poi)] : undefined;
            if (typeof poi !== "number" && typeof poi !== "string" && !(poi instanceof PoiBlockType)) throw conv89(1, "poi", "PoiBlockType | string | number");
            if (!t) throw new KaroError(`Unknown POI type '${poi}'`);
            poiTemp.set(this._key(flr3(position)), { t });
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
    // 時間が来たらそのブロックの独自コンポーネントの onNamedTick を呼ぶ（名前は BlockComponentNamedTickEvent.name、isMine() はいつも true＝パックは 1 つ扱い）。
    // メモリだけ（再起動では消える。BDS が保存するかは未確認）。d.ts: 名前は 31 文字まで・遅れは 1 以上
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
    const ntName = (name) => { if (typeof name !== "string") throw conv89(0, "eventName", "string"); return name; };
    meth89(Block, "scheduleNamedTick", function (eventName, tickDelay) {
        ntName(eventName);
        if (typeof tickDelay !== "number" || Number.isNaN(tickDelay)) throw conv89(1, "tickDelay", "number");
        if (eventName.length > 31) throw new KaroError("The event name must be 31 characters or less"); // 未確認: BDS の文
        if (!eventName) throw new KaroError("The scheduled event name is invalid.");
        if (!(tickDelay >= 1 && tickDelay <= 4294967295)) throw argOut(1, tickDelay, 1, 4294967295);
        blockOk89(this);
        const k = ntKey(this), l = namedTicks.get(k) ?? [];
        l.push({ name: eventName, at: system.currentTick + Math.floor(tickDelay) });
        namedTicks.set(k, l);
        if (namedTimer === null) namedTimer = system.runInterval(namedRun, 1);
    });
    meth89(Block, "hasScheduledNamedTick", function (eventName) { ntName(eventName); blockOk89(this); return (namedTicks.get(ntKey(this)) ?? []).some((t) => t.name === eventName); });
    // 全パックの合計（KDS は 1 パック扱い）
    meth89(Block, "getScheduledNamedTickCount", function () { blockOk89(this); return (namedTicks.get(ntKey(this)) ?? []).length; });
    // 返すのは [{ eventName, tickDelay（今から呼ばれるまでの tick）}]（時刻の順。同じ名前は回数だけ並ぶ）
    meth89(Block, "getAllScheduledNamedTicks", function () {
        blockOk89(this);
        const now = system.currentTick;
        return (namedTicks.get(ntKey(this)) ?? []).slice().sort((a, b) => a.at - b.at).map((t) => ({ eventName: t.name, tickDelay: Math.max(0, t.at - now) }));
    });
    meth89(Block, "removeScheduledNamedTicks", function (eventName) {
        ntName(eventName); blockOk89(this);
        const k = ntKey(this), l = namedTicks.get(k) ?? [];
        const rest = l.filter((t) => t.name !== eventName);
        if (rest.length) namedTicks.set(k, rest); else namedTicks.delete(k);
    });

    // ================= 箱の近い順・遠い順の点 =================
    // getClosest(count, location): 箱の中のブロック位置のうち location に近い順に count 個（getFarthest は遠い順）。
    // 距離は升の角（整数の位置）から測る（BDS 1.26.70.3）。同じ距離の並びは BDS と違うことがある。count は 0 以上の整数（外は ArgumentOutOfBoundsError）。
    // 全部を 1 回なめるので、大きな箱（数百万マス）は重い
    function* volPositions89(vol) {
        if (vol instanceof ListBlockVolume) { for (const p of vol._s.values()) yield p; return; }
        const [a, b] = vol._box();
        for (let y = a.y; y <= b.y; y++) for (let z = a.z; z <= b.z; z++) for (let x = a.x; x <= b.x; x++) yield { x, y, z };
    }
    function volNearest89(vol, count, l, far) {
        if (!(count >= 0 && count <= 4294967295)) throw argOut(0, count, 0, 4294967295);
        count = Math.trunc(count);
        if (count === 0) throw ierr("ArgumentOutOfBoundsError", "Unsupported or out of bounds value passed to function argument [0]: count, Value: 0, Argument bounds: [1, 4294967295.00]");
        vec89(l, 1, "location");
        const top = []; // [{p, d}] を近い（遠い）順に最大 count 個
        for (const p of volPositions89(vol)) {
            const d = (p.x - l.x) ** 2 + (p.y - l.y) ** 2 + (p.z - l.z) ** 2;
            if (top.length === count && (far ? d <= top[count - 1].d : d >= top[count - 1].d)) continue;
            let lo = 0, hi = top.length;
            while (lo < hi) { const m = (lo + hi) >> 1; if (far ? top[m].d >= d : top[m].d <= d) lo = m + 1; else hi = m; }
            top.splice(lo, 0, { p, d });
            if (top.length > count) top.pop();
        }
        return top.map((o) => v3z(o.p));
    }
    meth89(BlockVolumeBase, "getClosest", function (count, location) { return volNearest89(this, count, location, false); });
    meth89(BlockVolumeBase, "getFarthest", function (count, location) { return volNearest89(this, count, location, true); });

    // ================= Dimension.cloneBlocks・calculateClosestBiomeFromSeed =================
    // cloneBlocks(beginLocation, endLocation, destination, cloneMode, filter?): 戻り値なし。cloneMode は CloneMode（Copy 0・ForceCopy 1・Move 2）。
    // filter（BlockFilter）が無ければ /clone と同じ。あれば合うブロックだけを 1 つずつ写す（ブロックエンティティの中身は写らない。1,048,576 マスまで）。
    // 写せなかったとき（読み込まれていない所・重なるのに Copy）は Error を投げる（未確認: BDS の文と、重なるときに投げるか）。世界の外は LocationOutOfWorldBoundariesError
    const CLONE_CAP = 1 << 20;
    meth89(Dimension, "cloneBlocks", function (beginLocation, endLocation, destination, cloneMode, filter) {
        vec89(beginLocation, 0, "beginLocation"); vec89(endLocation, 1, "endLocation"); vec89(destination, 2, "destination");
        const mode = cloneMode === "Copy" ? 0 : cloneMode === "ForceCopy" ? 1 : cloneMode === "Move" ? 2 : typeof cloneMode === "number" ? Math.trunc(cloneMode) : cloneMode; // 列挙に無い数は断らない（BDS）
        if (typeof mode !== "number") throw conv89(3, "cloneMode", "CloneMode");
        const a = { x: Math.floor(Math.min(beginLocation.x, endLocation.x)), y: Math.floor(Math.min(beginLocation.y, endLocation.y)), z: Math.floor(Math.min(beginLocation.z, endLocation.z)) };
        const b = { x: Math.floor(Math.max(beginLocation.x, endLocation.x)), y: Math.floor(Math.max(beginLocation.y, endLocation.y)), z: Math.floor(Math.max(beginLocation.z, endLocation.z)) };
        const d = { x: Math.floor(destination.x), y: Math.floor(destination.y), z: Math.floor(destination.z) };
        const sx = b.x - a.x, sy = b.y - a.y, sz = b.z - a.z;
        const hr = this.heightRange;
        for (const y of [a.y, b.y, d.y, d.y + sy]) if (y < hr.min || y >= hr.max) throw serr("LocationOutOfWorldBoundariesError", `Location is outside of the world boundaries: y ${y}`);
        if (!filter) {
            const m = mode === 2 ? "move" : mode === 1 ? "force" : "normal";
            const ok = N.cmd("", this._i, `clone ${a.x} ${a.y} ${a.z} ${b.x} ${b.y} ${b.z} ${d.x} ${d.y} ${d.z} replace ${m}`) > 0;
            bump();
            if (!ok) throw new KaroError("Failed to clone blocks");
            return;
        }
        if ((sx + 1) * (sy + 1) * (sz + 1) > CLONE_CAP) throw new KaroError("The clone area is too large to clone with a filter");
        // 先に全部読んでから書く（重なっていても壊れない）
        const air = permArg("minecraft:air");
        const items = [];
        for (let x = 0; x <= sx; x++) for (let y = 0; y <= sy; y++) for (let z = 0; z <= sz; z++) {
            const r = N.brid(this._i, a.x + x, a.y + y, a.z + z);
            if (r < 0) throw new KaroError("Failed to clone blocks: the area is not loaded");
            if (filterOk(filter, permOf(r))) items.push([x, y, z, r]);
        }
        bump();
        try {
            if (mode === 2) for (const [x, y, z] of items) N.bset(this._i, a.x + x, a.y + y, a.z + z, air._r);
            for (const [x, y, z, r] of items) if (!N.bset(this._i, d.x + x, d.y + y, d.z + z, r)) throw new KaroError(`Failed to clone blocks: cannot set block at ${d.x + x}, ${d.y + y}, ${d.z + z}`);
        } finally { bump(); }
    });
    // calculateClosestBiomeFromSeed(pos, biomeToFind, options?): 生成の気候の雑音から pos に一番近いそのバイオームの地点を返す（無ければ undefined）。
    // options.boundingSize は探す大きさ（x・z の大きい方の半分を半径に。既定は半径 6400）。雑音の種はこのワールドのものだけ
    // （BDS は世界の種で計算する。KDS も同じ種）。名前が分からないバイオームも undefined を返す（BDS は Error のはず。区別が付かない。未確認）
    meth89(Dimension, "calculateClosestBiomeFromSeed", function (pos, biomeToFind, options) {
        vec89(pos, 0, "pos");
        const id = typeof biomeToFind === "string" ? biomeToFind : biomeToFind?.id;
        if (typeof id !== "string") throw conv89(1, "biomeToFind", "BiomeType | string");
        const bs = options?.boundingSize;
        const radius = bs ? Math.max(16, Math.ceil(Math.max(bs.x ?? 0, bs.z ?? 0) / 2)) : 6400;
        const step = Math.max(4, Math.min(64, Math.floor(radius / 8)));
        const r = N.w1_locate_biome(this._i, id, pos.x, pos.z, radius, step);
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
    meth89(RecipeCraftingContext, "setInputItem", function (i, item) {
        const c = rccOf(this);
        if (item !== undefined && item !== null && !(item instanceof ItemStack)) throw conv89(1, "item", "ItemStack");
        c.slots[rccSlot(c, i)] = item ?? undefined;
    });
    meth89(RecipeCraftingContext, "getOutputItem", function () { return rccOf(this).out; });
    meth89(RecipeCraftingContext, "setSelectedRecipe", function (id) {
        if (typeof id !== "string") throw conv89(0, "recipeId", "string");
        const c = rccOf(this);
        if (!c.recipes.includes(String(id))) throw new InvalidRecipeError(`Recipe '${id}' is not valid for this crafting context`, { recipeId: String(id) });
        c.sel = String(id);
    });
    // 受け持ち外から文脈を作る口（石切台の「使っている間」を作る人が使う）
    W1.makeCraftingContext = (c) => { const o = Object.create(RecipeCraftingContext.prototype); RCC.set(o, c); return o; };
    exportApi(S, { RecipeCraftingContext, InvalidRecipeError });

    // ================= ブロックに乗る（Entity.*PassengerOfBlock） =================
    // d.ts: startPassengerOfBlock(blockPosition, offset, rotation, rotationLimit, emote)（emote は PassengerOfBlockEmoteType: Laying・Riding・Standing）。
    // プレイヤーはゲーム側（N.seatStart/seatStop/seatIs）で座らせる。プレイヤーでない物は印と値だけ持つ。
    // エンティティが無くなる・ブロックが空気になると降りた扱い。無効なエンティティは InvalidEntityError（_need）
    const onBlock = new Map(); // エンティティの id → { dim, x, y, z, offset, rotation, rotationLimit, emote }
    get89(Entity, "isPassengerOfBlock", function () {
        this._need("isPassengerOfBlock", true);
        // プレイヤーはゲーム側の印（ブロックが変わる・テレポートで降りたのも分かる）
        if (typeof N.seatIs === "function") { const k = N.seatIs(String(this._id)); if (k >= 0) return k === 1; }
        const r = onBlock.get(String(this._id));
        if (!r) return false;
        let ok = false;
        try { ok = N.brid(r.dim, r.x, r.y, r.z) >= 0 && !/air$/.test(permOf(N.brid(r.dim, r.x, r.y, r.z))._d[0]); } catch { ok = false; }
        if (!ok) onBlock.delete(String(this._id));
        return ok;
    });
    meth89(Entity, "startPassengerOfBlock", function (blockPosition, offset, rotation, rotationLimit, emote) {
        vec89(blockPosition, 0, "blockPosition"); vec89(offset, 1, "offset");
        if (typeof rotation !== "number") throw conv89(2, "rotation", "number");
        if (typeof rotationLimit !== "number") throw conv89(3, "rotationLimit", "number");
        if (!["Laying", "Riding", "Standing"].includes(emote)) throw conv89(4, "emote", "PassengerOfBlockEmoteType");
        this._need("startPassengerOfBlock");
        // プレイヤー: ゲーム側で座らせる（SetPassengerOfBlock を配る・座席に留める。src/game/block_seat.rs）
        const em = { Standing: 0, Riding: 1, Laying: 2 }[emote]; // BDS 1.26.70.3 の番号
        if (typeof N.seatStart === "function" && N.seatStart(String(this._id), [this.dimension._i, blockPosition.x, blockPosition.y, blockPosition.z, offset.x, offset.y, offset.z, rotation, rotationLimit, em])) return;
        onBlock.set(String(this._id), { dim: this.dimension._i, x: Math.floor(blockPosition.x), y: Math.floor(blockPosition.y), z: Math.floor(blockPosition.z), offset: { ...offset }, rotation, rotationLimit, emote });
    });
    meth89(Entity, "stopPassengerOfBlock", function () {
        this._need("stopPassengerOfBlock");
        if (typeof N.seatStop === "function") N.seatStop(String(this._id));
        onBlock.delete(String(this._id));
    });
