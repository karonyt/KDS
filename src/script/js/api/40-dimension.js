// ScriptAPI の JS 側の一部（40-dimension.js、D 次元・ブロック）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。Rust 側は host/block.rs（ブロック・次元）と host/query.rs（エンティティを探す）。
// ブロックは通信用ハッシュ（rid）の数で受け取り、名前・状態は rid ごとに 1 回だけ聞いて BlockPermutation に覚える。
    // ---- ブロックの種類・状態 ----
    const blockId = (t) => { t = String(t); return t.includes(":") ? t : "minecraft:" + t; };
    class BlockType {
        constructor(id) { Object.defineProperty(this, "_t", { value: id }); }
        get id() { return this._t; }
        get localizationKey() { return `tile.${this._t.replace(/^minecraft:/, "")}.name`; }
    }
    const blockTypes = new Map();
    const blockTypeOf = (id) => { let t = blockTypes.get(id); if (!t) { t = new BlockType(id); blockTypes.set(id, t); } return t; };
    class BlockTypes {
        static get(id) { const n = blockId(id); if (blockTypes.has(n)) return blockTypeOf(n); const r = N.perm_find(n, null); return r >= 0 && N.perm(r)?.[0] === n ? blockTypeOf(n) : undefined; }
        static getAll() { return N.block_all().map(blockTypeOf); }
    }
    const perms = new Map(); // rid → BlockPermutation
    function permOf(rid) {
        let p = perms.get(rid);
        if (!p) {
            const d = N.perm(rid);
            if (d === null) return undefined;
            p = Object.create(BlockPermutation.prototype);
            Object.defineProperty(p, "_r", { value: rid });
            Object.defineProperty(p, "_d", { value: d }); // [名前, 状態, 固い, 空気, 液体]
            perms.set(rid, p);
        }
        return p;
    }
    class BlockPermutation {
        // 古い名前（planks・wool…）と消えた状態（red_wool の color…）は Rust が読み替える（host/block.rs resolve_with）
        static resolve(name, states) {
            const r = N.perm_find(blockId(name), states ?? null);
            if (r === -2) throw new KaroError(`Failed to resolve block "${name}" with properties: ${JSON.stringify(states ?? {})}`);
            if (r < 0) throw new KaroError(`Failed to resolve block "${name}".`);
            return permOf(r);
        }
        get type() { return blockTypeOf(this._d[0]); }
        get localizationKey() { return `tile.${this._d[0].replace(/^minecraft:/, "")}.name`; }
        getAllStates() { return { ...this._d[1] }; }
        getState(k) { return this._d[1][k]; }
        withState(k, v) {
            if (!(k in this._d[1])) throw new KaroError(`Block '${this._d[0]}' has no state '${k}'`);
            const r = N.perm_find(this._d[0], { [k]: v }, this._r);
            if (r < 0) throw new KaroError(`Failed to resolve block "${this._d[0]}" with properties: ${JSON.stringify({ [k]: v })}`);
            return permOf(r);
        }
        matches(name, states) {
            if (blockId(name) !== this._d[0]) {
                // 古い名前（minecraft:wool + color red は red_wool に合う）
                const r = N.perm_find(blockId(name), states ?? null);
                if (r < 0 || permOf(r)?._d[0] !== this._d[0]) return false;
            }
            for (const [k, v] of Object.entries(states ?? {})) if (this._d[1][k] !== v) return false;
            return true;
        }
        // 空気・水・溶岩は undefined（BDS 1.26.70.3: Block.getItemStack・permutation.getItemStack とも。tools/eye-water/script-flow.sh）
        getItemStack(amount = 1) { return this._d[3] || this._d[4] || itemInfo(this._d[0]) === null ? undefined : new ItemStack(this._d[0], amount); }
        // getTags・hasTag・setWaterlogged・光・構造物の一部などは 63-world1.js が足す
    }
    const permArg = (p) => (p instanceof BlockPermutation ? p : BlockPermutation.resolve(typeof p === "string" ? p : p?.id));

    // ---- ブロック（位置への参照。今のワールドを見る） ----
    // 同じ JS の 1 回の呼び出しの間（Promise の後始末まで）で、ブロックを書いていなければ、読んだ rid を使い回す（getBlock のすぐ後の typeId で Rust を 2 回呼ばない）。
    // 書く道（setBlock*・fillBlocks・爆発・コマンド）は bump() で古くする。
    let wgen = 0, wq = false;
    const bump = () => { wgen++; };
    const turnEnd = () => { if (!wq) { wq = true; Promise.resolve().then(() => { wgen++; wq = false; }); } };
    { const cmd = N.cmd; N.cmd = function (...a) { wgen++; return cmd.apply(this, a); }; }
    const DIR = { Up: [0, 1, 0], Down: [0, -1, 0], North: [0, 0, -1], South: [0, 0, 1], East: [1, 0, 0], West: [-1, 0, 0] };
    class Block {
        constructor(dim, x, y, z, r) { this._dim = dim; this._x = x; this._y = y; this._z = z; this._r = r ?? -1; this._g = r === undefined ? -1 : wgen; if (r !== undefined) turnEnd(); }
        _rid() {
            if (this._g === wgen && this._r >= 0) return this._r;
            const r = N.brid(this._dim._i, this._x, this._y, this._z);
            if (r < 0) invalid("Block");
            this._r = r; this._g = wgen; turnEnd();
            return r;
        }
        get _p() { return permOf(this._rid()); }
        get dimension() { return this._dim; }
        get location() { return { x: this._x, y: this._y, z: this._z }; }
        get x() { return this._x; } get y() { return this._y; } get z() { return this._z; }
        get typeId() { return this._p._d[0]; }
        get type() { return blockTypeOf(this._p._d[0]); }
        get permutation() { return this._p; }
        get isValid() { return N.brid(this._dim._i, this._x, this._y, this._z) >= 0; }
        get isAir() { return this._p._d[3]; }
        get isLiquid() { return this._p._d[4]; }
        get isSolid() { return this._p._d[2]; }
        get isWaterlogged() { return false; }
        get localizationKey() { return this._p.localizationKey; }
        matches(n, s) { return this._p.matches(n, s); }
        setType(t) { this._dim.setBlockType(this.location, t); }
        setPermutation(p) { this._dim.setBlockPermutation(this.location, p); }
        trySetPermutation(p) { try { this.setPermutation(p); return true; } catch { return false; } }
        getItemStack(amount, withData) { return this._p.getItemStack(amount ?? 1); }
        getTags() { return this._p.getTags(); }
        hasTag(t) { return this._p.hasTag(t); }
        offset(o) { return this._dim.getBlock({ x: this._x + o.x, y: this._y + o.y, z: this._z + o.z }); }
        above(n = 1) { return this.offset({ x: 0, y: n, z: 0 }); }
        below(n = 1) { return this.offset({ x: 0, y: -n, z: 0 }); }
        north(n = 1) { return this.offset({ x: 0, y: 0, z: -n }); }
        south(n = 1) { return this.offset({ x: 0, y: 0, z: n }); }
        east(n = 1) { return this.offset({ x: n, y: 0, z: 0 }); }
        west(n = 1) { return this.offset({ x: -n, y: 0, z: 0 }); }
        center() { return { x: this._x + 0.5, y: this._y + 0.5, z: this._z + 0.5 }; }
        bottomCenter() { return { x: this._x + 0.5, y: this._y, z: this._z + 0.5 }; }
        getComponent(name) {
            const n = blockId(name);
            if (n === "minecraft:inventory") {
                // ビーコン・書見台・模様入りの本棚・ジュークボックスはスクリプトだけの入れ物（8）。クラフターは BDS 1.26.70.3 では inventory が無く recipe_processing
                const t = this.typeId;
                if (t === "minecraft:crafter") return undefined;
                const k = t === "minecraft:beacon" || t === "minecraft:lectern" || t === "minecraft:chiseled_bookshelf" || t === "minecraft:jukebox" ? 8 : 3;
                const c = new Container(k, `${this._dim._i} ${this._x} ${this._y} ${this._z}`);
                return c.isValid ? new BlockInventoryComponent(this, c) : undefined;
            }
            if (n === "minecraft:sign") return this.typeId.endsWith("_sign") ? new BlockSignComponent(this) : undefined;
            return undefined; // ほかのコンポーネントは 63-world1.js
        }
        hasComponent(name) { return this.getComponent(name) !== undefined; }
        getComponents() { return ["minecraft:inventory", "minecraft:sign"].map((n) => this.getComponent(n)).filter(Boolean); }
    }
    class BlockComponent {
        constructor(b, id) { Object.defineProperty(this, "_b", { value: b }); Object.defineProperty(this, "_id", { value: id }); }
        get block() { return this._b; }
        get typeId() { return this._id; }
        get isValid() { return this._b.isValid; }
    }
    class BlockInventoryComponent extends BlockComponent {
        constructor(b, c) { super(b, "minecraft:inventory"); Object.defineProperty(this, "_c", { value: c }); }
        static get componentId() { return "minecraft:inventory"; }
        get container() { return this._c; }
    }
    const DYE = ["Black", "Red", "Green", "Brown", "Blue", "Purple", "Cyan", "LightGray", "Gray", "Pink", "Lime", "Yellow", "LightBlue", "Magenta", "Orange", "White"];
    const DYE_ARGB = [0xff1d1d21, 0xffb02e26, 0xff5e7c16, 0xff835432, 0xff3c44aa, 0xff8932b8, 0xff169c9c, 0xff9d9d97, 0xff474f52, 0xfff38baa, 0xff80c71f, 0xfffed83d, 0xff3ab3da, 0xffc74ebd, 0xfff9801d, 0xfff9fffe];
    class BlockSignComponent extends BlockComponent {
        constructor(b) { super(b, "minecraft:sign"); }
        static get componentId() { return "minecraft:sign"; }
        _a(side) { const b = this._b; return [b._dim._i, b._x, b._y, b._z, side !== "Back"]; }
        getText(side) { return N.sign_get(...this._a(side)); }
        getRawText(side) { const t = this.getText(side); if (t === undefined) return undefined; try { const j = JSON.parse(t); if (j && j.rawtext) return j; } catch {} return { rawtext: [{ text: t }] }; }
        setText(msg, side) { N.sign_set(...this._a(side), typeof msg === "string" ? msg : JSON.stringify(msg.rawtext ? msg : { rawtext: [msg] }), null); }
        get isWaxed() { return N.sign_info(...this._a("Front"))[1] === 1; }
        setWaxed(v) { N.sign_set(...this._a("Front"), v ? "1" : "0", "waxed"); }
        getTextDyeColor(side) {
            const c = (N.sign_info(...this._a(side))[0] >>> 0);
            const i = DYE_ARGB.indexOf(c);
            return i < 0 ? undefined : DYE[i];
        }
        setTextDyeColor(color, side) { const i = DYE.indexOf(color); N.sign_set(...this._a(side), String((DYE_ARGB[i < 0 ? 0 : i] | 0)), "color"); }
    }

    // ---- 箱 ----
    const minV = (a, b) => ({ x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), z: Math.min(a.z, b.z) });
    const maxV = (a, b) => ({ x: Math.max(a.x, b.x), y: Math.max(a.y, b.y), z: Math.max(a.z, b.z) });
    const flr = (v) => ({ x: Math.floor(v.x), y: Math.floor(v.y), z: Math.floor(v.z) });
    class BlockLocationIterator {
        constructor(list) { this._l = list; this._i = 0; }
        [Symbol.iterator]() { return this; }
        isValid() { return true; }
        next() { return this._i < this._l.length ? { value: this._l[this._i++], done: false } : { value: undefined, done: true }; }
    }
    class BlockVolumeBase {
        // 返す Vector は BDS と同じ {z,y,x} の並び（getMin は 12/8 cc-probe で確かめた）
        getMin() { const v = this._box()[0]; return { z: v.z, y: v.y, x: v.x }; }
        getMax() { const v = this._box()[1]; return { z: v.z, y: v.y, x: v.x }; }
        getSpan() { const [a, b] = this._box(); return { z: b.z - a.z + 1, y: b.y - a.y + 1, x: b.x - a.x + 1 }; }
        getCapacity() { const s = this.getSpan(); return s.x * s.y * s.z; }
        getBoundingBox() { const [min, max] = this._box(); return { min, max }; }
        isInside(l) { const [a, b] = this._box(); const p = flr(l); return p.x >= a.x && p.x <= b.x && p.y >= a.y && p.y <= b.y && p.z >= a.z && p.z <= b.z; }
    }
    const BV_PTS = new WeakMap();
    class BlockVolume extends BlockVolumeBase {
        // BDS 1.26.66（12/8 cc-probe）: from・to は prototype の getter/setter（自分の欄なし・JSON は {}）。入れると整数に切り下げ、返すのは {z,y,x}
        constructor(from, to) {
            super();
            if (arguments.length < 2) throw new TypeError(`Incorrect number of arguments to function. Expected 2, received ${arguments.length}`);
            BV_PTS.set(this, [flr(from), flr(to)]);
        }
        get from() { const v = BV_PTS.get(this)[0]; return { z: v.z, y: v.y, x: v.x }; }
        set from(v) { BV_PTS.get(this)[0] = flr(v); }
        get to() { const v = BV_PTS.get(this)[1]; return { z: v.z, y: v.y, x: v.x }; }
        set to(v) { BV_PTS.get(this)[1] = flr(v); }
        _box() { const [f, t] = BV_PTS.get(this); return [flr(minV(f, t)), flr(maxV(f, t))]; }
        translate(d) { const s = BV_PTS.get(this); for (let i = 0; i < 2; i++) s[i] = flr({ x: s[i].x + d.x, y: s[i].y + d.y, z: s[i].z + d.z }); }
        getBlockLocationIterator() {
            const [a, b] = this._box(); const l = [];
            for (let x = a.x; x <= b.x; x++) for (let y = a.y; y <= b.y; y++) for (let z = a.z; z <= b.z; z++) l.push({ x, y, z });
            return new BlockLocationIterator(l);
        }
        doesLocationTouchFaces(p) {
            if (!this.isInside(p)) return false;
            const [a, b] = this._box(); p = flr(p);
            return p.x === a.x || p.x === b.x || p.y === a.y || p.y === b.y || p.z === a.z || p.z === b.z;
        }
        doesVolumeTouchFaces(o) {
            const [a, b] = this._box(), [c, d] = o._box();
            const touch = (lo1, hi1, lo2, hi2) => hi1 + 1 === lo2 || hi2 + 1 === lo1;
            const over = (lo1, hi1, lo2, hi2) => lo1 <= hi2 && lo2 <= hi1;
            const ax = [["x"], ["y"], ["z"]].map(([k]) => [a[k], b[k], c[k], d[k]]);
            return ax.some((t, i) => touch(...t) && ax.every((u, j) => j === i || over(...u)));
        }
        intersects(o) {
            const [a, b] = this._box(), [c, d] = o._box();
            if (a.x === c.x && a.y === c.y && a.z === c.z && b.x === d.x && b.y === d.y && b.z === d.z) return "Same";
            const inside = (p, q, r, s) => p.x >= r.x && p.y >= r.y && p.z >= r.z && q.x <= s.x && q.y <= s.y && q.z <= s.z;
            if (inside(c, d, a, b)) return "Contains";
            if (inside(a, b, c, d)) return "Contains";
            if (a.x <= d.x && c.x <= b.x && a.y <= d.y && c.y <= b.y && a.z <= d.z && c.z <= b.z) return "Intersects";
            return "Disjoint";
        }
    }
    enumGetters(BlockVolume, ["from", "to"]);
    class ListBlockVolume extends BlockVolumeBase {
        constructor(locations) { super(); this._s = new Map(); this.add(locations ?? []); }
        _k(p) { return `${p.x},${p.y},${p.z}`; }
        add(ls) { for (const l of ls) { const p = flr(l); this._s.set(this._k(p), p); } }
        remove(ls) { for (const l of ls) this._s.delete(this._k(flr(l))); }
        _box() {
            let a, b;
            for (const p of this._s.values()) { a = a ? minV(a, p) : p; b = b ? maxV(b, p) : p; }
            return [a ?? { x: 0, y: 0, z: 0 }, b ?? { x: 0, y: 0, z: 0 }];
        }
        isInside(l) { return this._s.has(this._k(flr(l))); }
        getCapacity() { return this._s.size; }
        translate(d) { const v = [...this._s.values()]; this._s.clear(); this.add(v.map((p) => ({ x: p.x + d.x, y: p.y + d.y, z: p.z + d.z }))); }
        getBlockLocationIterator() { return new BlockLocationIterator([...this._s.values()].map((p) => ({ ...p }))); }
    }

    // ---- 次元 ----
    // BlockFilter → Rust に渡す形（種類の名前・状態の rid）
    function filterArg(f) {
        if (!f) return null;
        const o = {};
        for (const k of ["includeTypes", "excludeTypes", "includeTags", "excludeTags"]) if (f[k]) o[k] = f[k].map(String);
        for (const k of ["includePermutations", "excludePermutations"]) if (f[k]) o[k] = f[k].map((p) => p._r);
        return o;
    }
    function filterOk(f, p) {
        if (!f) return true;
        const n = p._d[0];
        // BDS 1.26.66: include の種類・形・タグはどれか 1 つに当たればよい（足し合わせ。12/8 ent-probe）
        const inc = (f.includeTypes?.length ?? 0) + (f.includePermutations?.length ?? 0) + (f.includeTags?.length ?? 0);
        if (inc && !(f.includeTypes?.some((t) => blockId(t) === n) || f.includePermutations?.some((q) => q._r === p._r) || f.includeTags?.some((t) => p.hasTag(t)))) return false;
        if (f.excludeTypes?.some((t) => blockId(t) === n) || f.excludePermutations?.some((q) => q._r === p._r)) return false;
        if (f.excludeTags?.length && f.excludeTags.some((t) => p.hasTag(t))) return false;
        return true;
    }
    const PASSABLE = /(^minecraft:(air|cave_air|void_air|light_block.*|structure_void|short_grass|tall_grass|fern|large_fern|dead_bush|vine|snow_layer|torch|.*_torch|redstone_wire|rail|.*_rail|lever|.*_button|tripwire|.*_carpet|.*_sapling|.*_flower|dandelion|poppy|.*_tulip|.*_mushroom|seagrass|kelp|.*_coral_fan|.*_sign|ladder|.*_pressure_plate|wheat|carrots|potatoes|beetroot|sweet_berry_bush|cobweb)$)/;
    // 光線で当てるブロックの形（BDS 1.26.66 で撮った。12/8 KaroRayProbe）。
    // 当たり判定の箱を高さ 1 までに切る（柵・ガラス板は柱だけ・柵の上面は 1.0）。
    // 箱の無い物は選ぶ枠: 花・苗など 0.3〜0.7×高さ 0.6、松明 0.4〜0.6×0.6、雪 (height+1)/8、ほかは升まるごと（水など）
    const RAY_SHAPES = new Map();
    const PLANT = /^minecraft:(poppy|dandelion|.*_tulip|.*_flower|.*_orchid|allium|azure_bluet|oxeye_daisy|cornflower|lily_of_the_valley|wither_rose|torchflower|.*_sapling|.*_mushroom|.*_fungus|.*_roots|dead_bush|short_grass|fern|.*_propagule)$/;
    function rayShape(p) {
        let sh = RAY_SHAPES.get(p);
        if (sh) return sh;
        const n = p._d[0], bx = p._d[5] ?? [];
        if (bx.length) sh = bx.map((b) => [b[0], b[1], b[2], b[3], Math.min(b[4], 1), b[5]]);
        else if (n === "minecraft:snow_layer") sh = [[0, 0, 0, 1, ((p._d[1]?.height ?? 0) + 1) / 8, 1]];
        else if (/^minecraft:(.*_)?torch$/.test(n) && !/wall/.test(n) && (p._d[1]?.torch_facing_direction ?? "top") === "top") sh = [[0.4, 0, 0.4, 0.6, 0.6, 0.6]];
        else if (PLANT.test(n)) sh = [[0.3, 0, 0.3, 0.7, 0.6, 0.7]];
        else sh = [[0, 0, 0, 1, 1, 1]];
        RAY_SHAPES.set(p, sh);
        return sh;
    }
    // 光線と箱（升 c の中の 0〜1 の箱）の一番近い当たり。{ t, axis（入った面の軸。始点が中なら -1） }
    function rayBoxes(s, d, c, boxes, max) {
        let best;
        for (const bx of boxes) {
            let t0 = 0, t1 = max, ax = -1, ok = true;
            for (let i = 0; i < 3 && ok; i++) {
                const lo = c[i] + bx[i], hi = c[i] + bx[i + 3];
                if (Math.abs(d[i]) < 1e-12) { if (s[i] < lo || s[i] > hi) ok = false; continue; }
                let a = (lo - s[i]) / d[i], b = (hi - s[i]) / d[i];
                if (a > b) [a, b] = [b, a];
                if (a > t0) { t0 = a; ax = i; }
                if (b < t1) t1 = b;
                if (t0 > t1) ok = false;
            }
            if (ok && (!best || t0 < best.t)) best = { t: t0, axis: ax };
        }
        return best;
    }
    // 光線に当たるエンティティ（近い順。[{ entity, distance }]）。Dimension.getEntitiesFromRay と
    // Entity.getEntitiesFromViewDirection（目の位置と向きで呼ぶ）が共通で使う。
    // 箱は各エンティティの当たりの大きさ（N.einfo(rid,"size") = [幅, 高さ]）を 0.1 広げたもの。
    // o.ignoreBlockCollision が true でなければ、当たり判定のあるブロック（getBlockFromRay と同じ当て方）で止まる。
    // o の残り（type・families など EntityQueryOptions）はそのまま絞り込みに使う。o.exclude はその 1 体を除く（呼ぶ側の自分）
    function entityRay(dim, from, dir, o) {
        const len = Math.hypot(dir.x, dir.y, dir.z);
        if (!len) return [];
        const d = [dir.x / len, dir.y / len, dir.z / len], s = [from.x, from.y, from.z];
        let max = o?.maxDistance ?? 64;
        if (!o?.ignoreBlockCollision) {
            const h = dim.getBlockFromRay(from, dir, { maxDistance: max, includeLiquidBlocks: o?.includeLiquidBlocks, includePassableBlocks: o?.includePassableBlocks });
            if (h) max = Math.min(max, Math.hypot(h.block.x + h.faceLocation.x - s[0], h.block.y + h.faceLocation.y - s[1], h.block.z + h.faceLocation.z - s[2]));
        }
        const { ignoreBlockCollision: _i, includeLiquidBlocks: _l, includePassableBlocks: _p, maxDistance: _m, exclude, ...q } = o ?? {};
        const mid = { x: s[0] + d[0] * max / 2, y: s[1] + d[1] * max / 2, z: s[2] + d[2] * max / 2 };
        const out = [];
        for (const e of dim.getEntities({ ...q, location: mid, maxDistance: max / 2 + 4 })) {
            if (exclude && e.id === exclude.id) continue;
            const l = e.location;
            const [w, ht] = JSON.parse(N.einfo(e._r(), "size") || "[0.6,1.8]");
            // BDS は当たりの箱を四方へ 0.1 ずつ広げて当てる（12/8 撮影: ゾンビ・ニワトリ・アイアンゴーレム・防具立て）
            const g = 0.1;
            const h = rayBoxes(s, d, [0, 0, 0], [[l.x - w / 2 - g, l.y - g, l.z - w / 2 - g, l.x + w / 2 + g, l.y + ht + g, l.z + w / 2 + g]], max);
            if (h) out.push({ entity: e, distance: h.t });
        }
        out.sort((a, b) => a.distance - b.distance);
        return out;
    }
    const WEATHER = ["Clear", "Rain", "Thunder"];
    class Dimension {
        constructor(i) { this._i = i; }
        get id() { return DIMS[this._i]; }
        get localizationKey() { return ["dimension.dimensionName0", "dimension.dimensionName1", "dimension.dimensionName2"][this._i] ?? DIMS[this._i]; }
        // 独自の次元は地上と同じ −64〜320（BDS 1.26.66 で確かめた）
        get heightRange() { return this._i === 0 || this._i >= 1000 ? { min: -64, max: 320 } : { min: 0, max: this._i === 1 ? 128 : 256 }; }
        runCommand(cmd) { return { successCount: N.cmd("", this._i, String(cmd)) }; }
        getPlayers(o) { return queryEntities(this._i, { ...(o ?? {}), type: "minecraft:player" }); }
        getEntities(o) { return queryEntities(this._i, o ?? {}); }
        getEntitiesAtBlockLocation(l) { const p = flr(l); return queryEntities(this._i, { location: p, volume: { x: 0, y: 0, z: 0 } }); }
        getBlock(l) {
            const x = Math.floor(l.x), y = Math.floor(l.y), z = Math.floor(l.z);
            const r = N.brid(this._i, x, y, z);
            return r < 0 ? undefined : new Block(this, x, y, z, r);
        }
        _scan(l, dy, o) {
            const min = this.heightRange.min, max = this.heightRange.max - 1;
            const x = Math.floor(l.x), z = Math.floor(l.z);
            for (let y = Math.floor(l.y) + dy; y >= min && y <= max; y += dy) {
                const r = N.brid(this._i, x, y, z);
                if (r < 0) return undefined;
                const p = permOf(r);
                if (p._d[3]) continue;
                if (p._d[4] && !o?.includeLiquidBlocks) continue;
                if (!p._d[2] && !o?.includePassableBlocks && PASSABLE.test(p._d[0])) continue;
                if (!filterOk(o, p)) continue;
                return new Block(this, x, y, z, r);
            }
            return undefined;
        }
        getBlockAbove(l, o) { return this._scan(l, 1, o); }
        getBlockBelow(l, o) { return this._scan(l, -1, o); }
        // 升を 1 つずつ進む（Amanatides–Woo）。升の中ではブロックの形（当たり判定の箱）に当てる
        getBlockFromRay(from, dir, o) {
            const len = Math.hypot(dir.x, dir.y, dir.z);
            if (!len) return undefined;
            const d = [dir.x / len, dir.y / len, dir.z / len], s = [from.x, from.y, from.z];
            const max = o?.maxDistance ?? 64;
            const c = s.map(Math.floor);
            const step = d.map((v) => (v > 0 ? 1 : v < 0 ? -1 : 0));
            const tD = d.map((v) => (v ? Math.abs(1 / v) : Infinity));
            const tM = d.map((v, i) => (v > 0 ? (c[i] + 1 - s[i]) / v : v < 0 ? (s[i] - c[i]) / -v : Infinity));
            const faces = [["West", "East"], ["Down", "Up"], ["North", "South"]];
            for (let n = 0; n < 4096; n++) {
                const r = N.brid(this._i, c[0], c[1], c[2]);
                if (r >= 0) {
                    const p = permOf(r);
                    const hit = !p._d[3] && (!p._d[4] || o?.includeLiquidBlocks) && (p._d[2] || o?.includePassableBlocks || p._d[4] || !PASSABLE.test(p._d[0]));
                    if (hit && filterOk(o, p)) {
                        const h = rayBoxes(s, d, c, rayShape(p), max);
                        if (h) {
                            const hp = [s[0] + d[0] * h.t, s[1] + d[1] * h.t, s[2] + d[2] * h.t];
                            const face = h.axis < 0 ? "Up" : faces[h.axis][step[h.axis] > 0 ? 0 : 1];
                            const b = new Block(this, c[0], c[1], c[2], r);
                            // BDS は升の端（1.0）を 0 と書く（石の上面は y 0・南面は z 0。半ブロックの上面は y 0.5）
                            const fl = hp.map((v, i) => { const q = v - c[i]; return q >= 1 ? q - 1 : q; });
                            return { block: b, face, faceLocation: { x: fl[0], y: fl[1], z: fl[2] } };
                        }
                    }
                }
                const axis = tM[0] < tM[1] ? (tM[0] < tM[2] ? 0 : 2) : tM[1] < tM[2] ? 1 : 2;
                if (tM[axis] > max) break;
                tM[axis] += tD[axis];
                c[axis] += step[axis];
            }
            return undefined;
        }
        getBlocks(volume, filter, allowUnloaded) {
            const out = [];
            for (const l of volume.getBlockLocationIterator()) {
                const r = N.brid(this._i, l.x, l.y, l.z);
                if (r >= 0 && filterOk(filter, permOf(r))) out.push(l);
            }
            return new ListBlockVolume(out);
        }
        containsBlock(volume, filter, allowUnloaded) {
            for (const l of volume.getBlockLocationIterator()) {
                const r = N.brid(this._i, l.x, l.y, l.z);
                if (r >= 0 && filterOk(filter, permOf(r))) return true;
            }
            return false;
        }
        setBlockType(l, t) { this.setBlockPermutation(l, BlockPermutation.resolve(typeof t === "string" ? t : t.id)); }
        setBlockPermutation(l, p) {
            if (!(p instanceof BlockPermutation)) throw new TypeError("setBlockPermutation: permutation");
            bump();
            if (!N.bset(this._i, Math.floor(l.x), Math.floor(l.y), Math.floor(l.z), p._r)) throw new KaroError(`Cannot set block at ${l.x}, ${l.y}, ${l.z}`);
        }
        fillBlocks(volume, block, opts) {
            const p = permArg(block);
            const f = filterArg(opts?.blockFilter);
            bump();
            const run = (a, b) => N.bfill(this._i, [a.x, a.y, a.z, b.x, b.y, b.z], p._r, f);
            let flat;
            if (volume instanceof ListBlockVolume) {
                flat = [];
                for (const l of volume.getBlockLocationIterator()) flat.push(...run(l, l));
            } else {
                const box = volume.getBoundingBox ? volume.getBoundingBox() : { min: volume.from, max: volume.to };
                flat = run(box.min, box.max);
            }
            const ls = [];
            for (let i = 0; i < flat.length; i += 3) ls.push({ x: flat[i], y: flat[i + 1], z: flat[i + 2] });
            return new ListBlockVolume(ls);
        }
        getTopmostBlock(l, minHeight) {
            const y = N.btop(this._i, l.x, l.z, minHeight ?? NaN);
            return Number.isNaN(y) ? undefined : new Block(this, Math.floor(l.x), y, Math.floor(l.z));
        }
        // プレイヤーのまわり・/tickingarea のチャンクだけ true（BDS と同じ。前はいつも true）
        isChunkLoaded(l) { return N.cloaded(this._i, Number(l.x), Number(l.z)) === true; }
        // location は Entity でもよい（d.ts: Entity | Vector3）・SoundInstance を返す（12/12）
        playSound(id, l, o) {
            const ent = l && typeof l === "object" && "location" in l && !("x" in l) ? l : undefined;
            const p = ent ? ent.location : l;
            return globalThis[Symbol.for("karo.mkSound")](String(id), undefined, ent, { dim: this._i, players: [] }, (h) => N.sound(this._i, String(id), [p.x, p.y, p.z], o?.volume ?? 1, o?.pitch ?? 1, "", h));
        }
        stopSound(id) { N.cmd("", this._i, `stopsound @a ${id}`); }
        stopAllSounds() { N.cmd("", this._i, "stopsound @a"); }
        spawnParticle(id, l, molang) { N.particle(this._i, String(id), l.x, l.y, l.z, "", molangJson(molang)); }
        spawnEntity(id, l, o) {
            const t = blockId(typeof id === "string" ? id : id.id);
            if (t === "minecraft:player") throw new KaroError("Cannot spawn a player");
            const r = N.spawn_mob(this._i, t, l.x, l.y, l.z, o?.initialRotation ?? NaN, o?.spawnEvent ?? null);
            if (!r) {
                // 雷・花火などモブでないものはコマンドで
                if (N.cmd("", this._i, `summon ${t} ${l.x} ${l.y} ${l.z}`) > 0) return queryEntities(this._i, { type: t, location: l, closest: 1, maxDistance: 2 })[0];
                throw ierr("InvalidArgumentError", `Invalid value passed to argument [0]. '${t}' is not a valid entity type.`);
            }
            return entityOf(r, "entity");
        }
        spawnItem(item, l) {
            const r = N.spawn_item(this._i, item._to(), l.x, l.y, l.z);
            if (!r) throw new KaroError("spawnItem failed");
            return entityOf(r, "entity");
        }
        createExplosion(l, radius, o) {
            bump();
            N.explode(this._i, l.x, l.y, l.z, +radius, o?.breaksBlocks !== false, o?.source?._id ?? "");
            return true;
        }
        getWeather() { return WEATHER[N.weather(-1, NaN)]; }
        setWeather(t, duration) { N.weather(Math.max(0, WEATHER.indexOf(t)), duration ?? NaN); }
    }
    const dims = [new Dimension(0), new Dimension(1), new Dimension(2)];

    // ---- エンティティを探す（Rust の host/query.rs で絞る） ----
    function filterEntity(e, o) { return N.ematch(e._id, o ?? {}); }
    function queryEntities(dim, o) {
        const r = N.query(dim, o ?? {});
        const out = new Array(r.length / 2);
        for (let i = 0; i < r.length; i += 2) out[i / 2] = entityOf(r[i], r[i + 1] === 1 ? "player" : "entity");
        return out;
    }

    // ---- 構造物（/structure と同じ保存先） ----
    const ROT = { None: "0_degrees", Rotate90: "90_degrees", Rotate180: "180_degrees", Rotate270: "270_degrees" };
    const MIRROR = { None: "none", X: "x", Z: "z", XZ: "xz" };
    const sid = (s) => { s = typeof s === "string" ? s : s?.id; return s.includes(":") ? s : "mystructure:" + s; };
    class Structure {
        constructor(id, size) { Object.defineProperty(this, "_id", { value: id }); Object.defineProperty(this, "_s", { value: size }); }
        get id() { return this._id; }
        get isValid() { return N.struct_size(this._id) !== null; }
        get size() { return { x: this._s[0], y: this._s[1], z: this._s[2] }; }
        saveToWorld() {}
        getIsWaterlogged(l) { return false; }
    }
    class StructureManager {
        get(id) { const s = N.struct_size(sid(id)); return s === null ? undefined : new Structure(sid(id), s); }
        createFromWorld(id, dim, from, to, o) {
            const n = sid(id);
            const ok = N.cmd("", dim._i, `structure save "${n}" ${Math.floor(from.x)} ${Math.floor(from.y)} ${Math.floor(from.z)} ${Math.floor(to.x)} ${Math.floor(to.y)} ${Math.floor(to.z)} ${o?.includeEntities ?? true} disk ${o?.includeBlocks ?? true}`);
            if (!ok) throw new KaroError(`Failed to save structure '${n}'`);
            return this.get(n);
        }
        place(s, dim, l, o) {
            const n = sid(s);
            const ok = N.cmd("", dim._i, `structure load "${n}" ${Math.floor(l.x)} ${Math.floor(l.y)} ${Math.floor(l.z)} ${ROT[o?.rotation ?? "None"] ?? "0_degrees"} ${MIRROR[o?.mirror ?? "None"] ?? "none"} ${o?.includeEntities ?? true} ${o?.includeBlocks ?? true}`);
            if (!ok) throw new KaroError(`Failed to place structure '${n}'`);
        }
        delete(s) { return N.cmd("", 0, `structure delete "${sid(s)}"`) > 0; }
    }
    const structureManager = new StructureManager();

    // ---- MolangVariableMap（粒に渡す変数）。BDS 1.26.66 で撮った形の JSON にする ----
    // 名前: "." が無ければ "variable." を付ける。"." があれば "variable." か "v." で始まること（大文字は不可）
    const molangName = (n) => {
        n = String(n);
        if (!n.includes(".")) return "variable." + n;
        if (n.startsWith("variable.") || n.startsWith("v.")) return n;
        throw new Error("Variable name cannot contain '.' unless it is preceded by 'variable'.");
    };
    const molangNum = (v, i, what) => {
        if (typeof v !== "number") {
            if (what) throw new TypeError(`Native setter cannot be assigned null or undefined. Interface property ['${what}'] expected type: number (failed parsing interface to Function argument [${i}]).`);
            throw new TypeError(`Native type conversion failed. Function argument [${i}] expected type: number`);
        }
        if (Number.isNaN(v)) throw new TypeError(`NaN value is not supported. Function argument [${i}] expected type: number`);
        return Math.fround(v);
    };
    class MolangVariableMap {
        constructor() { this._v = new Map(); }
        setFloat(name, n) { const k = molangName(name); this._v.set(k, molangNum(n, 1)); }
        setColorRGB(name, c) { const k = molangName(name); this._v.set(k, [[".r", molangNum(c?.red, 1, "red")], [".g", molangNum(c?.green, 1, "green")], [".b", molangNum(c?.blue, 1, "blue")]]); }
        setColorRGBA(name, c) { const k = molangName(name); this._v.set(k, [[".r", molangNum(c?.red, 1, "red")], [".g", molangNum(c?.green, 1, "green")], [".b", molangNum(c?.blue, 1, "blue")], [".a", molangNum(c?.alpha, 1, "alpha")]]); }
        setVector3(name, v) { const k = molangName(name); this._v.set(k, [[".x", molangNum(v?.x, 1, "x")], [".y", molangNum(v?.y, 1, "y")], [".z", molangNum(v?.z, 1, "z")]]); }
        setSpeedAndDirection(name, sp, d) {
            const k = molangName(name);
            this._v.set(k, [[".speed", molangNum(sp, 1)], [".direction_x", molangNum(d?.x, 2, "x")], [".direction_y", molangNum(d?.y, 2, "y")], [".direction_z", molangNum(d?.z, 2, "z")]]);
        }
    }
    // BDS の数の書き方（%#.16g の末尾の 0 を 1 つだけ残す: 0.50・1.0・0.3000000119209290・1.000000020040877e+20）
    const molangFmt = (f) => {
        if (!Number.isFinite(f)) return String(f);
        if (f === 0) return "0.0";
        const e = Math.floor(Math.log10(Math.abs(f)));
        let s = (e < -4 || e >= 16) ? f.toExponential(15) : f.toFixed(Math.max(0, 15 - e));
        let [m, x] = s.split("e");
        // toFixed の丸めで桁が 1 つ増えたとき（9.99… → 10.0…）も 16 桁に揃える
        const sig = m.replace(/^-/, "").replace(".", "").replace(/^0+/, "");
        if (!x && sig.length > 16 && m.includes(".")) m = m.slice(0, -1);
        if (m.includes(".") && m.endsWith("0")) m = m.replace(/0+$/, "") + "0";
        if (!m.includes(".")) m += ".0";
        if (x) x = "e" + (x[0] === "-" ? "-" : "+") + x.replace(/^[+-]/, "").padStart(2, "0");
        return m + (x ?? "");
    };
    const molangJson = (m) => {
        const val = (v) => Array.isArray(v)
            ? `{"type":"member_array","value":[${v.map(([n, f]) => `{"name":"${n}","value":{"type":"float","value":${molangFmt(f)}}}`).join(",")}]}`
            : `{"type":"float","value":${molangFmt(v)}}`;
        const out = [];
        if (m instanceof MolangVariableMap) for (const [k, v] of m._v) out.push(`{"name":${JSON.stringify(k)},"value":${val(v)}}`);
        return `[${out.join(",")}]\n`;
    };

    exportApi(S, {
        MolangVariableMap,
        Dimension, Block, BlockType, BlockTypes, BlockPermutation, BlockComponent, BlockInventoryComponent, BlockSignComponent,
        BlockVolumeBase, BlockVolume, ListBlockVolume, BlockLocationIterator, Structure, StructureManager,
    });
