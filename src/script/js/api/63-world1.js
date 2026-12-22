// ScriptAPI の JS 側の一部（63-world1.js、受け持ち 1: ワールド・ブロックの残り）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 40-dimension.js・60-world.js の後ろ（クラスはもうある）で、足りないメンバーとクラスを足す。Rust 側は host/world1.rs（N.w1_*）。
// 速さ: ブロックの性質（N.w1_binfo）は rid ごとに 1 回だけ聞いて BlockPermutation に覚える。ゲームルールは同じ tick の間は覚える。
    // 99-world1-ev.js へ渡すもの（独自ブロックのコンポーネント）
    const W1 = {};
    {
        const def = (C, name, desc) => Object.defineProperty(C.prototype, name, { configurable: true, writable: true, ...desc });
        const fn = (C, name, f) => def(C, name, { value: f });
        const getter = (C, name, get, set) => Object.defineProperty(C.prototype, name, { configurable: true, get, ...(set ? { set } : {}) });
        const vec = (v) => ({ x: v.x, y: v.y, z: v.z });
        // 読むだけの関数は before の中でも呼べるよう、99-hooks.js が包む前の物を持っておく
        const R = {};
        for (const k of ["w1_binfo", "w1_wl", "w1_light", "w1_biome", "w1_biomes", "w1_rules", "w1_info", "w1_be", "w1_states", "w1_sblock", "w1_ssize", "w1_sids", "w1_bcc", "w1_loot_has", "w1_settings", "w1_loot_json", "w1_shape", "w1_pk_watch", "w1_tnt_fuse", "w1_sculk", "w1_skin", "w1_feature", "w1_feature_fail", "w1_gen_structs", "w1_custom_dims", "w1_sim_spawn", "w1_sim_move", "w1_sim_act"]) R[k] = N[k] ?? (() => null);
        W1.R = R;

        // ---- エラー（受け持ち 1 のもの。投げる側も使う） ----
        const errors = {};
        for (const n of ["BlockCustomComponentAlreadyRegisteredError", "BlockCustomComponentReloadNewComponentError", "BlockCustomComponentReloadNewEventError", "BlockCustomComponentReloadVersionError",
            "CustomComponentInvalidRegistryError", "CustomComponentNameError", "CustomDimensionAlreadyRegisteredError", "CustomDimensionInvalidRegistryError", "CustomDimensionNameError",
            "CustomDimensionReloadNewDimensionError", "InvalidBlockComponentError", "InvalidIteratorError", "InvalidStructureError", "LocationInUnloadedChunkError",
            "LocationOutOfWorldBoundariesError", "PlaceJigsawError", "PrimitiveShapeError", "RawMessageError", "TickingAreaError", "UnloadedChunksError"]) {
            errors[n] = karoErrClass(n); // name・message が自分の欄、reason などは prototype の getter（BDS と同じ）
        }
        exportApi(S, errors);

        // ---- ブロックの性質（rid ごとに 1 回） ----
        // [水を含められる(0..3), 液体で壊れる(0..2), 光, 光の通しにくさ, 置き換えられる, 地図の色 RGB, タグ]
        const infoOf = (p) => p._i ?? Object.defineProperty(p, "_i", { value: R.w1_binfo(p._r) ?? [0, 0, 0, 15, false, -1, []] })._i;
        fn(BlockPermutation, "getTags", function () { return infoOf(this)[6].slice(); });
        fn(BlockPermutation, "hasTag", function (t) { return infoOf(this)[6].includes(String(t)); });
        fn(BlockPermutation, "canContainLiquid", function (t) { if ((t ?? "Water") !== "Water") return false; const b = bpropOf(this._d[0]); return b ? (b[0] & 1) !== 0 : infoOf(this)[0] > 0; });
        // 液体で「消える」だけの物。流されてアイテムになる物（苗木・レールなど）は liquidSpreadCausesSpawn のほう（BDS）
        fn(BlockPermutation, "canBeDestroyedByLiquidSpread", function (t) { const b = bpropOf(this._d[0]); return b ? (b[0] & 2) !== 0 : infoOf(this)[1] === 1; });
        fn(BlockPermutation, "liquidSpreadCausesSpawn", function (t) { const b = bpropOf(this._d[0]); return b ? (b[0] & 8) !== 0 : infoOf(this)[1] === 2; });
        fn(BlockPermutation, "isLiquidBlocking", function (t) { const b = bpropOf(this._d[0]); if (b) return (b[0] & 4) !== 0; const i = infoOf(this); return !this._d[3] && !this._d[4] && i[1] === 0 && i[0] === 0; });
        // レッドストーンの強さ（状態から読む。動力を出さないブロックは undefined）
        function powerOf(p) {
            const n = p._d[0], s = p._d[1];
            if ("redstone_signal" in s) return s.redstone_signal;
            if (n === "minecraft:redstone_block") return 15;
            if (n === "minecraft:redstone_torch" || n === "minecraft:redstone_wall_torch") return 15;
            if (n === "minecraft:unlit_redstone_torch") return 0;
            if (n === "minecraft:lever") return s.open_bit ? 15 : 0;
            if (n.endsWith("_button")) return s.button_pressed_bit ? 15 : 0;
            if (n === "minecraft:observer") return s.powered_bit ? 15 : 0;
            if (n === "minecraft:tripwire_hook") return s.powered_bit ? 15 : 0;
            if (n === "minecraft:powered_repeater") return 15;
            if (n === "minecraft:unpowered_repeater") return 0;
            if (n === "minecraft:powered_comparator" || n === "minecraft:unpowered_comparator") return s.output_lit_bit ? 15 : 0;
            if (n === "minecraft:target" || n === "minecraft:lectern" || n === "minecraft:trapped_chest") return 0;
            return undefined;
        }

        // ---- Block ----
        const wl = (b, set) => (set < 0 ? R.w1_wl : N.w1_wl)(b._dim._i, b._x, b._y, b._z, set);
        getter(Block, "isWaterlogged", function () { return wl(this, -1) === 1; });
        fn(Block, "setWaterlogged", function (v) {
            if (v && infoOf(this._p)[0] === 0 && !this._p.canContainLiquid("Water")) throw new KaroError("Block type cannot be waterlogged.");
            bump();
            if (wl(this, v ? 1 : 0) < 0) invalid("Block");
        });
        fn(Block, "getLightLevel", function () { return Math.max(0, R.w1_light(this._dim._i, this._x, this._y, this._z, 0)); });
        fn(Block, "getSkyLightLevel", function () { return Math.max(0, R.w1_light(this._dim._i, this._x, this._y, this._z, 1)); });
        fn(Block, "getRedstonePower", function () { return powerOf(this._p); });
        fn(Block, "canContainLiquid", function (t) { return this._p.canContainLiquid(t); });
        fn(Block, "canBeDestroyedByLiquidSpread", function (t) { return this._p.canBeDestroyedByLiquidSpread(t); });
        fn(Block, "liquidSpreadCausesSpawn", function (t) { return this._p.liquidSpreadCausesSpawn(t); });
        fn(Block, "isLiquidBlocking", function (t) { return this._p.isLiquidBlocking(t); });
        // BDS 1.26.70.3 の全ブロック: false になるのは水を含められて面がふさがっている物の、その面だけ（階段・ハーフ・棚・スカルクセンサー・重いコア）。石などもどの面も true
        fn(Block, "liquidCanFlowFromDirection", function (t, dir) {
            const p = this._p, n = p._d[0], s = p._d[1];
            if ("weirdo_direction" in s) return dir !== (s.upside_down_bit ? "Up" : "Down") && dir !== ["East", "West", "South", "North"][s.weirdo_direction];
            if (n.endsWith("_slab") && !n.includes("double_")) return dir !== (s["minecraft:vertical_half"] === "top" ? "Up" : "Down");
            if (n.endsWith("_shelf") && "minecraft:cardinal_direction" in s) return dir !== { north: "South", south: "Up", east: "North", west: "Down" }[s["minecraft:cardinal_direction"]];
            if (n.endsWith("sculk_sensor") || n === "minecraft:heavy_core") return dir !== "Down";
            return true;
        });
        fn(Block, "canPlace", function (perm, face) {
            const p = this._p;
            if (typeof perm === "string" && N.perm_find(blockId(perm), null) < 0) throw new KaroError("Block.canPlace: Could not resolve the passed in block or permutation.");
            return p._d[3] || p._d[4] || !!infoOf(p)[4];
        });
        fn(Block, "getMapColor", function () {
            const c = infoOf(this._p)[5];
            return c < 0 ? { red: 0, green: 0, blue: 0, alpha: 0 } : { red: ((c >> 16) & 255) / 255, green: ((c >> 8) & 255) / 255, blue: (c & 255) / 255, alpha: 1 };
        });
        // いくつかのブロックでできているもの（扉・ベッド・背の高い草花）の全部
        fn(Block, "getParts", function () {
            const s = this._p._d[1], n = this.typeId;
            // ほかは undefined（BDS 1.26.70.3 で全ブロック）
            if ("upper_block_bit" in s) return s.upper_block_bit ? [this.below(), this] : [this, this.above()];
            if (n.endsWith("_bed") || n === "minecraft:bed") {
                const d = [[0, 1], [-1, 0], [0, -1], [1, 0]][s.direction ?? 0];
                const k = s.head_piece_bit ? -1 : 1;
                const o = this.offset({ x: d[0] * k, y: 0, z: d[1] * k });
                return s.head_piece_bit ? [o, this] : [this, o];
            }
            return undefined;
        });

        // ---- ブロックのコンポーネント ----
        const be = (b) => { const j = R.w1_be(b._dim._i, b._x, b._y, b._z); return j === null ? undefined : JSON.parse(j); };
        class BlockPistonComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:piston"); }
            static get componentId() { return "minecraft:piston"; }
            get state() { return ["Retracted", "Expanding", "Expanded", "Retracting"][be(this._b)?.State ?? 0] ?? "Retracted"; }
            get isMoving() { const s = be(this._b)?.State ?? 0; return s === 1 || s === 3; }
            getAttachedBlocksLocations() { const a = be(this._b)?.AttachedBlocks ?? []; const o = []; for (let i = 0; i + 2 < a.length; i += 3) o.push({ x: a[i], y: a[i + 1], z: a[i + 2] }); return o; }
            getAttachedBlocks() { return this.getAttachedBlocksLocations().map((l) => this._b.dimension.getBlock(l)).filter(Boolean); }
        }
        const playing = new Set(); // ジュークボックスで鳴っているもの（位置）
        const posKey = (b) => `${b._dim._i},${b._x},${b._y},${b._z}`;
        // 額縁（BDS 1.26.70.3 で測った。tools/use-cmp/blockmisc）: 入るのは 1 個・入れると向きは None・空で落としても何もしない
        const FRAME_ROT = ["None", "Clockwise45", "Clockwise90", "Clockwise135", "Clockwise180", "Clockwise225", "Clockwise270", "Clockwise315"];
        class BlockItemFrameComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:item_frame"); }
            static get componentId() { return "minecraft:item_frame"; }
            _kind() { return this._b.typeId === "minecraft:glow_frame" ? "glow_frame" : "frame"; }
            getFramedItem() { const r = be(this._b)?.Item; return r && r.Name ? new ItemStack(r.Name, 1) : undefined; }
            setFramedItem(item) {
                const it = item === undefined || item === null ? undefined : item instanceof ItemStack ? item : new ItemStack(typeof item === "string" ? item : item.id, 1);
                N.w1_be_set(this._b._dim._i, this._b._x, this._b._y, this._b._z, this._kind(), it ? it._to() : null);
            }
            getRotation() { const d = Number(be(this._b)?.ItemRotation ?? 0); return FRAME_ROT[((Math.round(d / 45) % 8) + 8) % 8]; }
            setRotation(r) {
                if (typeof r !== "string") throw new TypeError("Invalid type passed to argument [0]. Expected type: ItemFrameRotation");
                const i = FRAME_ROT.indexOf(r);
                if (i < 0) throw new TypeError("Native type conversion failed.\nFunction argument [0] ('rotation') in function 'BlockItemFrameComponent::setRotation' expected type: ItemFrameRotation.");
                N.w1_be_set(this._b._dim._i, this._b._x, this._b._y, this._b._z, "frame_rot", String(i * 45));
            }
            dropFramedItem() {
                const r = this.getFramedItem();
                if (!r) return;
                this.setFramedItem(undefined);
                this._b.dimension.spawnItem(r, this._b.center());
            }
        }
        // クラフターの recipe_processing（BDS 1.26.70.3 で測った）。中身はブロックの入れ物（3）、止めたマスは BE の disabled_slots。
        // getOutputItem はレシピの見当てをせず undefined（BDS で中身 1 個のとき undefined なのは確かめた。揃ったときの値は未確認）
        const u32Err = (v) => argOut(0, v, 0, 4294967295);
        class BlockRecipeProcessingComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:recipe_processing"); }
            static get componentId() { return "minecraft:recipe_processing"; }
            get inputSlotCount() { return 9; }
            _c() { return new Container(3, `${this._b._dim._i} ${this._b._x} ${this._b._y} ${this._b._z}`); }
            _slot(i, fn) {
                if (typeof i !== "number" || !(i >= 0) || i > 4294967295) throw u32Err(i);
                if (i >= 9) throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [0]: ${fn}, Value: ${i}, Argument bounds: [0, 9]`);
                return Math.floor(i);
            }
            getInputItem(i) { return this._c().getItem(this._slot(i, "getInputItem")); }
            setInputItem(i, item) { this._c().setItem(this._slot(i, "setInputItem"), item); }
            getInputSlotEnabled(i) { const k = this._slot(i, "getInputSlotEnabled"); return ((Number(be(this._b)?.disabled_slots ?? 0) >> k) & 1) === 0; }
            setInputSlotEnabled(i, on) {
                const k = this._slot(i, "setInputSlotEnabled");
                let bits = Number(be(this._b)?.disabled_slots ?? 0);
                bits = on ? bits & ~(1 << k) : bits | (1 << k);
                N.w1_be_set(this._b._dim._i, this._b._x, this._b._y, this._b._z, "crafter_disabled", String(bits));
            }
            getOutputItem() { return undefined; }
        }
        // 石切台の recipe_crafting。BDS 1.26.70.3 で誰も使っていないときは players [] ・getCraftingContext は undefined（使っている間の値は未確認）
        class BlockRecipeCraftingComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:recipe_crafting"); }
            static get componentId() { return "minecraft:recipe_crafting"; }
            get players() { return []; }
            getCraftingContext(_player) { return undefined; }
        }
        class BlockRecordPlayerComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:record_player"); }
            static get componentId() { return "minecraft:record_player"; }
            getRecord() { const r = be(this._b)?.RecordItem; return r && r.Name ? new ItemStack(r.Name, r.Count ?? 1) : undefined; }
            setRecord(t, startPlaying = true) {
                let it;
                if (t !== undefined && t !== null) try { it = t instanceof ItemStack ? t : new ItemStack(typeof t === "string" ? t : t.id, 1); } catch { throw new KaroError(`Failed to getItem '${typeof t === "string" ? t : t.id}'.`); }
                N.w1_be_set(this._b._dim._i, this._b._x, this._b._y, this._b._z, "record", it ? it._to() : null);
                if (it && startPlaying) this.playRecord(); else playing.delete(posKey(this._b));
            }
            ejectRecord() {
                const r = this.getRecord();
                if (!r) return;
                this.setRecord(undefined, false);
                this._b.dimension.spawnItem(r, this._b.above().center());
            }
            isPlaying() { return playing.has(posKey(this._b)) && !!this.getRecord(); }
            playRecord() {
                const r = this.getRecord();
                if (!r) return;
                playing.add(posKey(this._b));
                this._b.dimension.playSound("record." + r.typeId.replace(/^minecraft:music_disc_/, ""), this._b.center());
            }
            pauseRecord() { playing.delete(posKey(this._b)); N.cmd("", this._b._dim._i, "stopsound @a"); }
        }
        const POTION_COLOR = 0xff385dc6 | 0;
        class BlockFluidContainerComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:fluid_container"); }
            static get componentId() { return "minecraft:fluid_container"; }
            get fillLevel() { return this._b.permutation.getState("fill_level") ?? 0; }
            set fillLevel(v) {
                v = Math.trunc(+v);
                if (v < 0) throw new KaroError("Cannot set fillLevel property below 0.");
                if (v > 6) throw new KaroError("Cannot set fillLevel property above 6.");
                this._b.setPermutation(this._b.permutation.withState("fill_level", v));
            }
            getFluidType() {
                const l = this._b.permutation.getState("cauldron_liquid");
                if (l === "lava") return "Lava";
                if (l === "powder_snow") return "PowderSnow";
                const b = be(this._b);
                return b && (b.PotionId ?? -1) >= 0 ? "Potion" : "Water";
            }
            setFluidType(t) {
                const liq = { Water: "water", Potion: "water", Lava: "lava", PowderSnow: "powder_snow" }[t];
                if (!liq) throw new KaroError(`Invalid fluid type '${t}'`);
                this._b.setPermutation(this._b.permutation.withState("cauldron_liquid", liq));
                if (t !== "Potion") N.w1_be_set(this._b._dim._i, this._b._x, this._b._y, this._b._z, "potion", "-1");
            }
            setPotion(item) {
                this.setFluidType("Potion");
                N.w1_be_set(this._b._dim._i, this._b._x, this._b._y, this._b._z, "potion", String(item?.getComponent?.("minecraft:potion")?._id ?? 0));
            }
            get fluidColor() {
                const c = be(this._b)?.CustomColor;
                if (c === undefined) return { red: 0, green: 0, blue: 0, alpha: 0 }; // 染めていない水（BDS 1.26.70.3）
                return { red: ((c >>> 16) & 255) / 255, green: ((c >>> 8) & 255) / 255, blue: (c & 255) / 255, alpha: ((c >>> 24) & 255) / 255 };
            }
            set fluidColor(c) {
                const b = (v) => Math.floor(Math.max(0, Math.min(1, v)) * 255); // 切り捨て（0.5 → 127。BDS）
                N.w1_be_set(this._b._dim._i, this._b._x, this._b._y, this._b._z, "color", String(((255 << 24) | /* 透け具合はいつも 1（BDS） */ (b(c.red) << 16) | (b(c.green) << 8) | b(c.blue)) >>> 0));
            }
            addDye(dye) {
                const i = DYE.indexOf(String(dye?.id ?? dye).replace(/^minecraft:/, "").replace(/_dye$/, "").replace(/(^|_)([a-z])/g, (_, a, c) => c.toUpperCase()));
                const c = DYE_ARGB[i < 0 ? 0 : i];
                const cur = be(this._b)?.CustomColor === undefined ? { red: 0.247, green: 0.463, blue: 0.894 } : this.fluidColor;
                const mix = (a, v) => (a + v) / 2;
                this.fluidColor = { red: mix(cur.red, ((c >>> 16) & 255) / 255), green: mix(cur.green, ((c >>> 8) & 255) / 255), blue: mix(cur.blue, (c & 255) / 255), alpha: 1 };
            }
        }
        class BlockRedstoneProducerComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:redstone_producer"); }
            static get componentId() { return "minecraft:redstone_producer"; }
            get power() { return powerOf(this._b.permutation) ?? 0; }
            getConnectedFaces() { return ["Down", "Up", "North", "South", "West", "East"]; }
            getStronglyPoweredFace() {
                const n = this._b.typeId, s = this._b.permutation.getAllStates();
                if (n.includes("redstone_torch")) return "Up";
                if (n === "minecraft:lever" || n.endsWith("_button")) return ["Up", "Down", "South", "North", "East", "West"][s.facing_direction ?? 1] ?? undefined;
                return undefined;
            }
        }
        // climbable・instrument_sound・map_color・movable・precipitation_interactions・vibration_properties（BDS 1.26.70.3 は全ブロックに付く）。
        // バニラは BDS で測った表（62-blockcomp-data.js）。独自ブロックは BDS の決まり: 登れない・振動 false・雨と雪は [true, false, true]・
        // movable はパックの minecraft:movable（無ければ PushPull）・地図の色はパックの minecraft:map_color（無ければ透明な黒）。
        const RGBA0 = Object.freeze({ red: 0, green: 0, blue: 0, alpha: 0 });
        const ADDON_COMP = new Map();
        const compOf = (id) => {
            const v = bcompOf(id);
            if (v) return v;
            let a = ADDON_COMP.get(id);
            if (!a) {
                const [mvb, c] = N.bcomp_addon(id);
                const mv = String.fromCharCode(...mvb);
                const col = c ? [c[0] / 255, c[1] / 255, c[2] / 255, 1] : [0, 0, 0, 0];
                a = [[false, false], [col, col, "None"], [false, false], [true, false, true], [mv, "None"]];
                ADDON_COMP.set(id, a);
            }
            return a;
        };
        const rgbaOf = (a) => ({ red: a[0], green: a[1], blue: a[2], alpha: a[3] });
        class BlockMovableComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:movable"); }
            static get componentId() { return "minecraft:movable"; }
            get movementType() { return compOf(this._b.typeId)[4][0]; }
            get stickyType() { return compOf(this._b.typeId)[4][1]; }
        }
        class BlockPrecipitationInteractionsComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:precipitation_interactions"); }
            static get componentId() { return "minecraft:precipitation_interactions"; }
            accumulatesSnow() { return compOf(this._b.typeId)[3][0]; }
            isSnowLoggable() { return compOf(this._b.typeId)[3][1]; }
            obstructsRain() { return compOf(this._b.typeId)[3][2]; }
        }
        class BlockMapColorComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:map_color"); }
            static get componentId() { return "minecraft:map_color"; }
            get color() { return rgbaOf(compOf(this._b.typeId)[1][0]); }
            get tintedColor() { return rgbaOf(compOf(this._b.typeId)[1][1]); }
            get tintMethod() { return compOf(this._b.typeId)[1][2]; }
        }
        class BlockClimbablePropertiesComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:climbable"); }
            static get componentId() { return "minecraft:climbable"; }
            get canClimb() { return compOf(this._b.typeId)[0][0]; }
            get canHoldPositionWhileSneaking() { return compOf(this._b.typeId)[0][1]; }
        }
        class BlockVibrationPropertiesComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:vibration_properties"); }
            static get componentId() { return "minecraft:vibration_properties"; }
            getCanDampenVibrations() { return compOf(this._b.typeId)[2][0]; }
            getCanOccludeVibrations() { return compOf(this._b.typeId)[2][1]; }
        }
        // getInstrumentName(face): 面は Direction（BDS は数も受け取る）。頭の 6 種だけ鳴き声、ほかは note.none
        const DIRS = ["Down", "Up", "North", "South", "West", "East"];
        class BlockInstrumentComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:instrument_sound"); }
            static get componentId() { return "minecraft:instrument_sound"; }
            getInstrumentName(face) {
                if (arguments.length < 1) throw new TypeError("Incorrect number of arguments to function. Expected 1, received 0");
                if (typeof face === "number" ? !(face >= 0 && face < 6) : !DIRS.includes(face)) {
                    if (typeof face === "object") throw new TypeError("Invalid type passed to argument [0]. Expected type: Direction");
                    throw new TypeError("Native type conversion failed.\nFunction argument [0] ('face') in function 'BlockInstrumentComponent::getInstrumentName' expected type: Direction");
                }
                return BCOMP_INSTR[this._b.typeId] ?? "note.none";
            }
            playInstrumentSound() {}
        }
        // ---- ブロックの動的プロパティ（minecraft:dynamic_properties。Rust は script/block_dyp.rs）----
        // BDS 1.26.70.3 で測った決まり（tools/use-cmp/blockdyp）: block_entity に dynamic_properties: true を書いた独自ブロックだけ。
        // 大きさは 1 件 28・文字は 37 + UTF-8 のバイト数（キーの長さは数えない）で、パックごとに 1024 まで（超えると投げて前の値が残る）。
        // 無いキーを消すと投げる。null は消す。値は数（有限）・文字・真偽・Vector3（x・y・z が数。ほかの欄は捨てる）。
        const BDP_LIMIT = 1024;
        const BDP_TYPE = "\u0000karo:type";
        const utf8len = (str) => { let n = 0; for (const ch of str) { const c = ch.codePointAt(0); n += c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4; } return n; };
        const bdpSize = (v) => (typeof v === "string" ? 37 + utf8len(v) : 28);
        class BlockDynamicPropertiesComponent extends BlockComponent {
            constructor(b) { super(b, "minecraft:dynamic_properties"); }
            static get componentId() { return "minecraft:dynamic_properties"; }
            get isValid() { try { return this._b.isValid && !!N.bdp_cap(this._b.typeId); } catch { return false; } }
            // 持ち主の名前（その位置にまだ dynamic_properties のあるブロックがあるか確かめ、途中で種類が変わっていたら古い値を捨てる）
            _owner() {
                const b = this._b; let t;
                try { t = b.typeId; } catch { t = undefined; }
                if (t === undefined || !N.bdp_cap(t)) throw new Error("Failed to find a block entity at that position.");
                N.bdp_check(b._dim._i, b._x, b._y, b._z, t);
                return `block:${b._dim._i}:${b._x}:${b._y}:${b._z}`;
            }
            _keys(o) { return N.dp_keys(o).filter((k) => k !== BDP_TYPE); }
            get(key) {
                if (typeof key !== "string") throw new TypeError("Native type conversion failed.\nFunction argument [0] ('key') in function 'BlockDynamicPropertiesComponent::get' expected type: string");
                const o = this._owner();
                return dpGet(o, key);
            }
            set(key, value) {
                if (typeof key !== "string") throw new TypeError("Native type conversion failed.\nFunction argument [0] ('key') in function 'BlockDynamicPropertiesComponent::set' expected type: string");
                const t = typeof value;
                const vec = t === "object" && value !== null && !Array.isArray(value) && [value.x, value.y, value.z].every((n) => typeof n === "number" && Number.isFinite(n));
                if (value !== undefined && value !== null && !(t === "string" || t === "boolean" || (t === "number" && Number.isFinite(value)) || vec)) {
                    throw new TypeError("Native variant type conversion failed.\nFunction argument [1] ('value') in function 'BlockDynamicPropertiesComponent::set' expected type: boolean | number | string | Vector3");
                }
                const o = this._owner();
                const b = this._b;
                if (value === undefined || value === null) {
                    if (dpGet(o, key) === undefined) throw new Error("Failed to remove metadata value: property was not found.");
                    N.dp_set(o, key, undefined);
                    if (this._keys(o).length === 0) N.bdp_mark(b._dim._i, b._x, b._y, b._z, null);
                    return;
                }
                let total = bdpSize(value);
                for (const k of this._keys(o)) if (k !== key) total += bdpSize(dpGet(o, k));
                if (total > BDP_LIMIT) throw new Error("World metadata storage limit exceeded.");
                if (vec) N.dp_set(o, key, [value.x, value.y, value.z]); else N.dp_set(o, key, value);
                N.bdp_mark(b._dim._i, b._x, b._y, b._z, b.typeId);
            }
            totalByteCount() {
                const o = this._owner();
                let n = 0;
                for (const k of this._keys(o)) n += bdpSize(dpGet(o, k));
                return n;
            }
        }
        const PISTON = /^minecraft:(sticky_)?piston$/;
        // BDS 1.26.70.3 で redstone_producer が付くもの（tools/use-cmp/blockcomp で全ブロックを測った。トーチ・ワイヤー・リピーター・コンパレーター・オブザーバー・的には付かない）
        const PRODUCER = /^minecraft:(.*_button|.*_pressure_plate|lever|detector_rail|daylight_detector(_inverted)?|(waxed_)?((exposed|weathered|oxidized)_)?lightning_rod|(calibrated_)?sculk_sensor|jukebox|lectern|redstone_block|trapped_chest|tripwire_hook)$/;
        const COMP = {
            "minecraft:dynamic_properties": (b) => (N.bdp_cap(b.typeId) ? new BlockDynamicPropertiesComponent(b) : undefined),
            "minecraft:piston": (b) => (PISTON.test(b.typeId) ? new BlockPistonComponent(b) : undefined),
            "minecraft:recipe_crafting": (b) => (b.typeId === "minecraft:stonecutter_block" ? new BlockRecipeCraftingComponent(b) : undefined),
            "minecraft:recipe_processing": (b) => (b.typeId === "minecraft:crafter" ? new BlockRecipeProcessingComponent(b) : undefined),
            "minecraft:item_frame": (b) => (b.typeId === "minecraft:frame" || b.typeId === "minecraft:glow_frame" ? new BlockItemFrameComponent(b) : undefined),
            "minecraft:record_player": (b) => (b.typeId === "minecraft:jukebox" ? new BlockRecordPlayerComponent(b) : undefined),
            "minecraft:fluid_container": (b) => (/cauldron$/.test(b.typeId) ? new BlockFluidContainerComponent(b) : undefined),
            "minecraft:redstone_producer": (b) => (PRODUCER.test(b.typeId) ? new BlockRedstoneProducerComponent(b) : undefined),
            "minecraft:movable": (b) => new BlockMovableComponent(b),
            "minecraft:precipitation_interactions": (b) => new BlockPrecipitationInteractionsComponent(b),
            "minecraft:map_color": (b) => new BlockMapColorComponent(b),
            "minecraft:climbable": (b) => new BlockClimbablePropertiesComponent(b),
            "minecraft:vibration_properties": (b) => new BlockVibrationPropertiesComponent(b),
            "minecraft:instrument_sound": (b) => new BlockInstrumentComponent(b),
        };
        {
            const get0 = Block.prototype.getComponent;
            fn(Block, "getComponent", function (name) {
                const n = blockId(name);
                if (n === "minecraft:inventory" || n === "minecraft:sign") return get0.call(this, n);
                const mk = COMP[n];
                if (mk) return mk(this);
                const cc = blockCustomComponent(this, n);
                if (cc !== null) return cc;
                // BlockComponentTypeMap の id は全部 COMP にある。ここへ来るのはそのブロックが持たない部品か知らない id で、BDS 1.26.70 も undefined
                return undefined;
            });
            // 返す順は BDS 1.26.70.3 の全ブロックで測った並び
            const COMP_ORDER = ["piston", "sign", "fluid_container", "inventory", "item_frame", "redstone_producer", "recipe_crafting", "record_player", "recipe_processing",
                "map_color", "movable", "climbable", "vibration_properties", "instrument_sound", "precipitation_interactions"].map((n) => "minecraft:" + n);
            for (const n of Object.keys(COMP)) if (!COMP_ORDER.includes(n)) COMP_ORDER.push(n);
            fn(Block, "getComponents", function () {
                const out = [];
                for (const n of COMP_ORDER) { const c = this.getComponent(n); if (c) out.push(c); }
                out.push(...blockCustomComponents(this));
                return out;
            });
        }
        class FluidContainer { static get maxFillLevel() { return 6; } static get minFillLevel() { return 0; } }
        exportApi(S, { BlockRecipeCraftingComponent, BlockRecipeProcessingComponent, BlockItemFrameComponent, BlockClimbablePropertiesComponent, BlockVibrationPropertiesComponent, BlockInstrumentComponent, BlockDynamicPropertiesComponent, BlockPistonComponent, BlockRecordPlayerComponent, BlockFluidContainerComponent, BlockRedstoneProducerComponent, BlockMovableComponent, BlockPrecipitationInteractionsComponent, BlockMapColorComponent, FluidContainer });

        // ---- 独自コンポーネント（host の blockcomp と 99-world1-ev.js。ここは Block から見えるものだけ） ----
        class CustomComponentParameters { constructor(p) { Object.defineProperty(this, "_p", { value: p }); } get params() { return this._p; } }
        class BlockCustomComponentInstance extends BlockComponent {
            constructor(b, id, params) { super(b, id); Object.defineProperty(this, "_cp", { value: new CustomComponentParameters(params) }); }
            get customComponentParameters() { return this._cp; }
        }
        // 種類の名前 → [[コンポーネント名, 中身], …]（N.w1_bcc が rid ごとに返す。覚える）
        const ccOf = (p) => p._cc ?? Object.defineProperty(p, "_cc", { value: R.w1_bcc(p._r) ?? [] })._cc;
        function blockCustomComponent(b, n) {
            const hit = ccOf(b.permutation).find(([k]) => k === n);
            return hit ? new BlockCustomComponentInstance(b, hit[0], hit[1]) : null;
        }
        // パックの minecraft: の部品（redstone_consumer など）は、BDS 1.26.70.3 の getComponents に出ない
        function blockCustomComponents(b) { return ccOf(b.permutation).filter(([k]) => !k.startsWith("minecraft:")).map(([k, v]) => new BlockCustomComponentInstance(b, k, v)); }
        exportApi(S, { CustomComponentParameters, BlockCustomComponentInstance });

        // ---- 独自ブロックのコンポーネントの登録（system.beforeEvents.startup の blockComponentRegistry） ----
        // 出来事: onTick・onRandomTick・onStepOn・onStepOff・onEntityFallOn は Rust（host/blockcomp.rs）が "karo:blockcomp" で出す。
        // onPlayerInteract・onPlayerBreak・onBreak・beforeOnPlayerPlace は、ゲームのイベント（playerInteractWithBlock など）を Rust に出させて 99-world1-ev.js で配る。
        // onRedstoneUpdate（redstone_consumer を持つブロックの、来ている強さが変わって min_power 以上のとき）・onBlockStateChange（同じブロックで状態だけ変わった）・onPlace（だれが置いても）・onNeighborChanged も Rust が出す。
        // onBreak は人・爆発のほか、setPermutation で空気にしたとき・/setblock destroy に Rust が出す（BDS 1.26.70.3）。
        const BC_BITS = { onTick: 1, onRandomTick: 2, onStepOn: 4, onStepOff: 4, onEntityFallOn: 4, onRedstoneUpdate: 8, onBlockStateChange: 16, onPlayerInteract: 32, onPlace: 64, onNeighborChanged: 128, onBreak: 256 };
        const BC_EV = {
            onPlayerInteract: ["WorldAfterEvents.playerInteractWithBlock"],
            onPlayerBreak: ["WorldAfterEvents.playerBreakBlock"],
            onBreak: ["WorldAfterEvents.playerBreakBlock", "WorldAfterEvents.explosion"],
            beforeOnPlayerPlace: ["WorldBeforeEvents.playerPlaceBlock"],
        };
        const bcReg = new Map();
        class BlockComponentRegistry {
            registerCustomComponent(name, comp) {
                const n = String(name);
                checkNamespace(n); // BDS 1.26.66 は NamespaceNameError（12/8 cc-probe）
                if (!/^[a-z0-9_.-]+:[a-z0-9_./-]+$/i.test(n)) throw new errors.CustomComponentNameError(`Custom component name '${n}' is invalid`, { reason: 1 });
                if (bcReg.has(n)) throw new errors.BlockCustomComponentAlreadyRegisteredError(`Block custom component '${n}' was already registered.`);
                bcReg.set(n, comp ?? {});
                let bits = 0;
                for (const [k, b] of Object.entries(BC_BITS)) if (typeof comp?.[k] === "function") bits |= b;
                N.w1_bcreg(n, bits);
                W1.bcBits |= bits;
                for (const [k, evs] of Object.entries(BC_EV)) if (typeof comp?.[k] === "function") for (const e of evs) N.ev_sub(e);
            }
        }
        const blockRegistry = new BlockComponentRegistry();
        W1.blockRegistry = blockRegistry;
        // perm の独自コンポーネントのうち、登録された物で hk を持つものを呼ぶ
        // 出来事の引数のクラス（BlockEvent と BlockComponent…Event。中身は渡された素のオブジェクト _v を読む。cancel だけは書ける）
        class BlockEvent {
            constructor(v) { Object.defineProperty(this, "_v", { value: v }); }
            get block() { return this._v.block; }
            get dimension() { return this._v.dimension; }
        }
        const BCE = { BlockEvent };
        for (const [cn, [, mem]] of Object.entries(API[S].c)) {
            if (!/^BlockComponent\w+Event$/.test(cn)) continue;
            const C = { [cn]: class extends BlockEvent {} }[cn];
            for (const m of Object.keys(mem)) {
                if (m === "constructor") continue;
                // permutationToPlace も書ける（BDS の BlockComponentPlayerPlaceBeforeEvent は read-write。
                // 12/14 Earth: MakeCountry の段ボール箱が書き換えて「no setter for property」→置けなかった）
                Object.defineProperty(C.prototype, m, m === "cancel"
                    ? { get() { return !!this._v.cancel; }, set(x) { this._v.cancel = !!x; }, configurable: true, enumerable: true }
                    : m === "permutationToPlace"
                    ? { get() { return this._v[m]; }, set(x) { if (!(x instanceof BlockPermutation)) throw new TypeError("permutationToPlace must be a BlockPermutation"); this._v[m] = x; }, configurable: true, enumerable: true }
                    : { get() { return this._v[m]; }, configurable: true, enumerable: true });
            }
            BCE[cn] = C;
        }
        const BCE_OF = {
            onTick: "BlockComponentTickEvent", onRandomTick: "BlockComponentRandomTickEvent", onStepOn: "BlockComponentStepOnEvent", onStepOff: "BlockComponentStepOffEvent",
            onEntityFallOn: "BlockComponentEntityFallOnEvent", onPlayerInteract: "BlockComponentPlayerInteractEvent", onPlayerBreak: "BlockComponentPlayerBreakEvent",
            onBreak: "BlockComponentBlockBreakEvent", onPlace: "BlockComponentOnPlaceEvent", beforeOnPlayerPlace: "BlockComponentPlayerPlaceBeforeEvent",
            onRedstoneUpdate: "BlockComponentRedstoneUpdateEvent", onBlockStateChange: "BlockComponentBlockStateChangeEvent", onNeighborChanged: "BlockComponentNeighborChangedAfterEvent",
            onNamedTick: "BlockComponentNamedTickEvent", // 89-storage-poi.js の scheduleNamedTick が呼ぶ
        };
        exportApi(S, BCE);
        W1.bcFire = (perm, hk, v) => {
            if (!perm || !bcReg.size) return;
            let ev;
            for (const c of ccOf(perm)) {
                const n = c[0], h = bcReg.get(n);
                if (typeof h?.[hk] !== "function") continue;
                ev ??= new (BCE[BCE_OF[hk]] ?? BlockEvent)(v);
                try {
                    // 中身は perm ごとに同じなので 1 つを使い回す（ccOf が perm に覚えている並びに置く）
                    const r = h[hk](ev, (c[2] ??= new CustomComponentParameters(c[1])));
                    if (r && typeof r.then === "function") r.then(undefined, (e) => console.error(`[${n}.${hk}]`, e));
                } catch (e) { console.error(`[${n}.${hk}]`, e); }
            }
        };
        W1.bcAny = () => bcReg.size > 0;
        W1.bcBits = 0; // このパックが持つ onTick（1）・onRandomTick（2）・踏む（4）
        {
            const st = system._before.startup, f0 = st._fire;
            st._fire = function (ev, f) { ev.blockComponentRegistry = blockRegistry; ev.dimensionRegistry = dimRegistry; return f0.call(this, ev, f); };
        }
        exportApi(S, { BlockComponentRegistry });
        // ---- DimensionRegistry（名前の決まりは BDS と同じに確かめて覚える。中身の次元はまだ作れない） ----
        const customDims = new Set();
        class DimensionRegistry {
            registerCustomDimension(typeId) {
                const id = String(typeId);
                checkNamespace(id); // NamespaceNameError（BDS 1.26.70.3）
                if (!/^[a-z0-9_.-]+:[a-z0-9_./-]+$/.test(id) || id.startsWith("minecraft:")) throw new KaroError(`Invalid custom dimension identifier '${id}'`);
                if (customDims.has(id)) throw new errors.CustomDimensionAlreadyRegisteredError(`Custom dimension '${id}' was already registered.`);
                if (customDims.size >= 16) throw new KaroError("Too many custom dimensions");
                // 受け持ち 2 の受け口: 登録のたびに W1.onCustomDimension(id) を呼ぶ（startup の中・登録の順）。
                // 投げれば registerCustomDimension も投げ、一覧には足さない（getDimension が「未実装」にならないよう先に呼ぶ）
                W1.onCustomDimension?.(id);
                customDims.add(id);
                // Rust へ渡す 1 か所（host/world1.rs の CUSTOM_DIMS。中身の次元は受け持ち 2 がここから作る）
                W1.R.w1_custom_dims([...customDims]);
            }
        }
        const dimRegistry = new DimensionRegistry();
        {
            const gd0 = World.prototype.getDimension;
            fn(World, "getDimension", function (id) {
                // 中身の次元ができていれば W1.customDimension(id) が返す（受け持ち 2 がつなぐ）
                if (customDims.has(String(id))) {
                    const d = W1.customDimension?.(String(id));
                    if (d) return d;
                    // 番号が決まる前（startup の中）だけここへ来る。BDS 1.26.66 もそこでは引けない（12/8 tp-probe の文）
                    throw new ReferenceError("Native function [World::getDimension] cannot be used in early execution.");
                }
                return gd0.call(this, id);
            });
        }
        // ---- Component（ブロック・実体・アイテムのコンポーネントの共通の親） ----
        class Component {
            get isValid() { return false; }
            get typeId() { return ""; }
        }
        for (const C of [BlockComponent, EntityComponent, ItemComponent]) {
            if (Object.getPrototypeOf(C.prototype) === Object.prototype) Object.setPrototypeOf(C.prototype, Component.prototype);
            if (Object.getPrototypeOf(C) === Function.prototype) Object.setPrototypeOf(C, Component);
        }
        exportApi(S, { DimensionRegistry, Component });

        // ---- BlockFilter のタグ ----
        // 40-dimension.js の filterOk は種類だけを見る。タグも見る形にする（fillBlocks は Rust の filter がタグを見ないので、タグがあれば JS で場所を選ぶ）
        // include は種類・形・タグのどれかに当たればよい（BDS 1.26.66。filterOk と同じ）
        const tagOk = (f, p) => filterOk(f, p);
        {
            const getBlocks0 = Dimension.prototype.getBlocks, contains0 = Dimension.prototype.containsBlock, fill0 = Dimension.prototype.fillBlocks;
            // タグのあるときは Rust へ exclude の種類・形だけ渡し、残りを JS で選ぶ（include は足し合わせなので先に絞らない）
            const noTags = (f) => (f ? { ...f, includeTypes: undefined, includePermutations: undefined, includeTags: undefined, excludeTags: undefined } : f);
            const hasTags = (f) => !!(f && (f.includeTags?.length || f.excludeTags?.length));
            fn(Dimension, "getBlocks", function (v, f, u) {
                if (!hasTags(f)) return getBlocks0.call(this, v, f, u);
                const r = getBlocks0.call(this, v, noTags(f), u);
                return new ListBlockVolume([...r.getBlockLocationIterator()].filter((l) => tagOk(f, permOf(N.brid(this._i, l.x, l.y, l.z)))));
            });
            fn(Dimension, "containsBlock", function (v, f, u) {
                if (!hasTags(f)) return contains0.call(this, v, f, u);
                return this.getBlocks(v, f, u).getCapacity() > 0;
            });
            fn(Dimension, "fillBlocks", function (v, block, o) {
                if (!hasTags(o?.blockFilter)) return fill0.call(this, v, block, o);
                return fill0.call(this, this.getBlocks(v, o.blockFilter), block, { ...o, blockFilter: undefined });
            });
            const scan0 = Dimension.prototype._scan;
            fn(Dimension, "_scan", function (l, dy, o) {
                if (!hasTags(o)) return scan0.call(this, l, dy, o);
                const q = noTags(o), end = Math.floor(l.y) + dy * (o.maxDistance ?? Infinity);
                for (let at = { ...l }; ;) {
                    const b = scan0.call(this, at, dy, { ...q, maxDistance: Math.abs(end - Math.floor(at.y)) });
                    if (!b || tagOk(o, b.permutation)) return b;
                    at = { x: b.x, y: b.y + dy, z: b.z };
                }
            });
        }

        // ---- Dimension ----
        fn(Dimension, "spawnXp", function (l, amount) { N.w1_xp(this._i, l.x, l.y, l.z, amount ?? 1); });
        {
            const ex0 = Dimension.prototype.createExplosion;
            fn(Dimension, "createExplosion", function (l, radius, o) {
                const r = ex0.call(this, l, radius, o ? { ...o, causesFire: false } : o);
                if (r && o?.causesFire) {
                    // 爆発のあとの火（BDS と同じく、まわりの空気で下が固いところに 1/3 で）
                    const R = Math.ceil(radius);
                    const fire = BlockPermutation.resolve("minecraft:fire");
                    for (let x = -R; x <= R; x++) for (let y = -R; y <= R; y++) for (let z = -R; z <= R; z++) {
                        if (x * x + y * y + z * z > radius * radius || Math.random() >= 1 / 3) continue;
                        const p = { x: Math.floor(l.x) + x, y: Math.floor(l.y) + y, z: Math.floor(l.z) + z };
                        const a = N.brid(this._i, p.x, p.y, p.z), d = N.brid(this._i, p.x, p.y - 1, p.z);
                        if (a >= 0 && d >= 0 && permOf(a)._d[3] && permOf(d)._d[2]) N.bset(this._i, p.x, p.y, p.z, fire._r);
                    }
                    bump();
                }
                return r;
            });
        }
        fn(Dimension, "getLightLevel", function (l) { return Math.max(0, R.w1_light(this._i, l.x, l.y, l.z, 0)); });
        fn(Dimension, "getSkyLightLevel", function (l) { return Math.max(0, R.w1_light(this._i, l.x, l.y, l.z, 1)); });
        // バイオーム（biomes.json: 名前 → [番号, タグ]）
        let BIOMES;
        const biomes = () => {
            if (BIOMES) return BIOMES;
            const j = JSON.parse(R.w1_biomes());
            BIOMES = { byId: new Map(), byName: new Map() };
            for (const [n, [id, tags]] of Object.entries(j)) { const full = n.includes(":") ? n : "minecraft:" + n; const b = new BiomeType(full, tags); BIOMES.byId.set(id, b); BIOMES.byName.set(full, b); }
            return BIOMES;
        };
        class BiomeType {
            constructor(id, tags) { Object.defineProperty(this, "_id", { value: id }); Object.defineProperty(this, "_t", { value: tags }); }
            get id() { return this._id; }
            getTags() { return this._t.slice(); }
            hasTags(tags) { return tags.every((t) => this._t.includes(t)); }
        }
        class BiomeTypes {
            static get(id) { const n = String(id); return biomes().byName.get(n.includes(":") ? n : "minecraft:" + n); }
            static getAll() { return [...biomes().byName.values()]; }
        }
        const biomeAt = (d, l) => { const i = R.w1_biome(d, l.x, l.y, l.z); return i < 0 ? undefined : biomes().byId.get(i); };
        // 地物（host/feature1.rs）。名前が無ければ BDS と同じく投げる。shouldThrow なら置けなかったときも投げる
        fn(Dimension, "placeFeature", function (name, l, shouldThrow = false) {
            // BDS 1.26.66 の文（12/8 feat-probe）: 名前が無い → InvalidArgumentError、置けない → Error と失敗した地物の行
            const [ok, known] = R.w1_feature(this._i, String(name), l.x, l.y, l.z, false);
            if (!known) throw ierr("InvalidArgumentError", `Invalid value passed to argument [0]. Feature name ${name} cannot be found in the registry`);
            if (!ok && shouldThrow) throw new Error(`${name} could not be placed. The following features had failures:\n${(R.w1_feature_fail?.() ?? []).map((x) => x + "\n").join("")}`);
            return !!ok;
        });
        fn(Dimension, "placeFeatureRule", function (name, l) {
            const [ok, known] = R.w1_feature(this._i, String(name), l.x, l.y, l.z, true);
            if (!known) throw ierr("InvalidArgumentError", `Invalid value passed to argument [0]. Feature rule ${name} cannot be found`);
            return !!ok;
        });
        // その位置を箱に含む、地形生成でできた構造物（バニラの地形のワールドだけ）
        fn(Dimension, "getGeneratedStructures", function (l) { return R.w1_gen_structs(this._i, Math.floor(l.x), Math.floor(l.y), Math.floor(l.z)) ?? []; });
        fn(Dimension, "getBiome", function (l) { const b = biomeAt(this._i, l); if (!b) { const f1 = (v) => Math.floor(v).toFixed(1); throw new errors.LocationInUnloadedChunkError(`Trying to access location (${f1(l.x)}, ${f1(l.y)}, ${f1(l.z)}) which is not in a chunk currently loaded and ticking.`); } return b; });
        // findClosestBiome は 1.26.70 の型に無く BDS 1.26.70.3 にも無い（あると「あるか」の判定が BDS と変わる）ので置かない
        // 引数は 3 つとも要る・名前は名前空間つきだけ・条件が 1 つも無いと断る（BDS 1.26.70.3）。
        // isSuperset が true なら合うバイオームが 1 つでもあれば true、false なら全部が合うとき（d.ts）
        fn(Dimension, "containsBiomes", function (volume, filter, isSuperset) {
            if (arguments.length < 3) throw new TypeError(`Incorrect number of arguments to function. Expected 3, received ${arguments.length}`);
            const [a, b] = volume._box ? volume._box() : [volume.from, volume.to];
            const inc = filter?.includeBiomes ?? [], exc = filter?.excludeBiomes ?? [], incT = filter?.includeTags ?? [], excT = filter?.excludeTags ?? [];
            const known = (n) => biomes().byName.has(n);
            if (!(inc.length + exc.length + incT.length + excT.length) || ![...inc, ...exc].every(known)) throw ierr("InvalidArgumentError", "Invalid value passed to argument [1]. Value did not match one of the supported values.", "UnsupportedValue");
            // 4 マスごと（バイオームの細かさ）と端
            const at = (lo, hi) => { const r = []; for (let v = lo; v < hi; v += 4) r.push(v); r.push(hi); return r; };
            const seen = new Map();
            for (const x of at(a.x, b.x)) for (const y of at(a.y, b.y)) for (const z of at(a.z, b.z)) {
                const bm = biomeAt(this._i, { x, y, z });
                if (!bm || seen.has(bm.id)) continue;
                const ok = !exc.includes(bm.id) && !excT.some((t) => bm._t.includes(t)) && (!inc.length || inc.includes(bm.id)) && (!incT.length || incT.some((t) => bm._t.includes(t)));
                if (ok === !!isSuperset) return ok;
                seen.set(bm.id, ok);
            }
            return seen.size > 0 && !isSuperset;
        });
        // 光線に当たるエンティティ（近い順）。中身は 40-dimension.js の entityRay（getEntitiesFromViewDirection と共通）
        fn(Dimension, "getEntitiesFromRay", function (from, dir, o) { return entityRay(this, from, dir, o); });
        // 種類（overworld・nether・the_end）
        class DimensionType { constructor(id) { Object.defineProperty(this, "_id", { value: id }); } get typeId() { return this._id; } }
        const DTYPES = DIMS.map((n) => new DimensionType(n));
        class DimensionTypes {
            static get(id) { const i = dimIndex(id); return i < 0 ? undefined : DTYPES[i]; }
            static getAll() { return DTYPES.slice(); }
        }
        exportApi(S, { BiomeType, BiomeTypes, DimensionType, DimensionTypes });

        // ---- 状態の種類 ----
        let STATES;
        const states = () => (STATES ??= new Map(Object.entries(R.w1_states() ?? {}).map(([k, v]) => [k, new BlockStateType(k, v)])));
        class BlockStateType {
            constructor(id, v) { Object.defineProperty(this, "_id", { value: id }); Object.defineProperty(this, "_v", { value: Object.freeze(v) }); }
            get id() { return this._id; }
            get validValues() { return this._v.slice(); }
        }
        class BlockStates { static get(n) { return states().get(String(n)); } static getAll() { return [...states().values()]; } }
        exportApi(S, { BlockStateType, BlockStates });

        // ---- 箱 ----
        const box = (a, b) => ({ min: minV(a, b), max: maxV(a, b) });
        class BlockBoundingBoxUtils {
            static createValid(a, b) { return box(a, b); }
            static isValid(bb) { return bb.min.x <= bb.max.x && bb.min.y <= bb.max.y && bb.min.z <= bb.max.z; }
            static dilate(bb, s) { return { min: { x: bb.min.x - s.x, y: bb.min.y - s.y, z: bb.min.z - s.z }, max: { x: bb.max.x + s.x, y: bb.max.y + s.y, z: bb.max.z + s.z } }; }
            static expand(bb, o) { return { min: minV(bb.min, o.min), max: maxV(bb.max, o.max) }; }
            static equals(a, b) { return ["x", "y", "z"].every((k) => a.min[k] === b.min[k] && a.max[k] === b.max[k]); }
            static getCenter(bb) { return { x: bb.min.x + (bb.max.x - bb.min.x) / 2, y: bb.min.y + (bb.max.y - bb.min.y) / 2, z: bb.min.z + (bb.max.z - bb.min.z) / 2 }; }
            static getSpan(bb) { return { x: bb.max.x - bb.min.x + 1, y: bb.max.y - bb.min.y + 1, z: bb.max.z - bb.min.z + 1 }; }
            static intersects(a, b) { return ["x", "y", "z"].every((k) => a.min[k] <= b.max[k] && b.min[k] <= a.max[k]); }
            static getIntersection(a, b) { return BlockBoundingBoxUtils.intersects(a, b) ? { min: maxV(a.min, b.min), max: minV(a.max, b.max) } : undefined; }
            static isInside(bb, l) { return ["x", "y", "z"].every((k) => l[k] >= bb.min[k] && l[k] <= bb.max[k]); }
            static translate(bb, d) { return { min: { x: bb.min.x + d.x, y: bb.min.y + d.y, z: bb.min.z + d.z }, max: { x: bb.max.x + d.x, y: bb.max.y + d.y, z: bb.max.z + d.z } }; }
        }
        fn(BlockVolumeBase, "getBlockLocationIterator", function () {
            const [a, b] = this._box(); const l = [];
            for (let x = a.x; x <= b.x; x++) for (let y = a.y; y <= b.y; y++) for (let z = a.z; z <= b.z; z++) if (this.isInside({ x, y, z })) l.push({ x, y, z });
            return new BlockLocationIterator(l);
        });
        fn(BlockVolumeBase, "translate", function (d) { throw new KaroError("translate is not supported on this volume"); });
        // 足す・引くの箱の重なり（後のものが勝つ）
        class CompoundBlockVolume {
            constructor(origin) { this._o = origin ? flr(origin) : { x: 0, y: 0, z: 0 }; this._v = []; }
            get capacity() { return this.getBoundingBox() ? [...this.getBlockLocationIterator()].length : 0; }
            get items() { return this._v.map((i) => ({ action: i.action, locationRelativity: 0, volume: i.volume })); }
            get itemsAbsolute() { return this._v.map((i) => ({ action: i.action, locationRelativity: 1, volume: this._abs(i) })); }
            get volumeCount() { return this._v.length; }
            _abs(i) { return i.locationRelativity === 1 ? i.volume : new BlockVolume({ x: i.volume.from.x + this._o.x, y: i.volume.from.y + this._o.y, z: i.volume.from.z + this._o.z }, { x: i.volume.to.x + this._o.x, y: i.volume.to.y + this._o.y, z: i.volume.to.z + this._o.z }); }
            clear() { this._v = []; }
            isEmpty() { return this._v.length === 0; }
            getOrigin() { return { ...this._o }; }
            setOrigin(p, preserve) { if (preserve) this._fix(); this._o = flr(p); }
            translateOrigin(d, preserve) { this.setOrigin({ x: this._o.x + d.x, y: this._o.y + d.y, z: this._o.z + d.z }, preserve); }
            _fix() { this._v = this._v.map((i) => ({ action: i.action, locationRelativity: 1, volume: this._abs(i) })); }
            pushVolume(item) { this._v.push({ action: item.action ?? 0, locationRelativity: item.locationRelativity ?? 0, volume: item.volume }); }
            popVolume() { return this._v.pop() !== undefined; }
            peekLastVolume(forceRelativity) { const i = this._v[this._v.length - 1]; return i ? { action: i.action, locationRelativity: forceRelativity ?? i.locationRelativity, volume: forceRelativity === 1 ? this._abs(i) : i.volume } : undefined; }
            replaceOrAddLastVolume(item) { if (this._v.length) this._v.pop(); this.pushVolume(item); return true; }
            isInside(l) {
                const p = flr(l);
                let r = false;
                for (const i of this._v) if (this._abs(i).isInside(p)) r = i.action === 0;
                return r;
            }
            getBoundingBox() {
                let bb;
                for (const i of this._v) if (i.action === 0) { const v = this._abs(i), b = v.getBoundingBox(); bb = bb ? { min: minV(bb.min, b.min), max: maxV(bb.max, b.max) } : b; }
                return bb ?? { min: { ...this._o }, max: { ...this._o } };
            }
            getMin() { return this.getBoundingBox().min; }
            getMax() { return this.getBoundingBox().max; }
            getBlockLocationIterator() {
                if (!this._v.length) return new BlockLocationIterator([]);
                const { min: a, max: b } = this.getBoundingBox(); const l = [];
                for (let x = a.x; x <= b.x; x++) for (let y = a.y; y <= b.y; y++) for (let z = a.z; z <= b.z; z++) if (this.isInside({ x, y, z })) l.push({ x, y, z });
                return new BlockLocationIterator(l);
            }
        }
        exportApi(S, { BlockBoundingBoxUtils, CompoundBlockVolume });

        // MolangVariableMap は 40-dimension.js のもの（ここで作り直すと spawnParticle の変数が空で送られ、ワイヤーの鎖が出なかった）

        // ---- 構造物の残り ----
        const sname = (s) => (s instanceof Structure ? s.id : sid(s));
        const soob = (st, l) => { const z = st.size; return ierr("InvalidArgumentError", `Invalid value passed to argument [0]. The provided location (${Math.floor(l.x)}, ${Math.floor(l.y)}, ${Math.floor(l.z)}) is outside the structure bounds (${z.x}, ${z.y}, ${z.z}).`); };
        fn(Structure, "getBlockPermutation", function (l) {
            const r = R.w1_sblock(this._id, Math.floor(l.x), Math.floor(l.y), Math.floor(l.z));
            if (r === null) throw soob(this, l);
            return r[0] < 0 ? undefined : permOf(r[0]);
        });
        fn(Structure, "getIsWaterlogged", function (l) {
            const r = R.w1_sblock(this._id, Math.floor(l.x), Math.floor(l.y), Math.floor(l.z));
            if (r === null) throw soob(this, l);
            return !!r && r[1] >= 0 && permOf(r[1])?._d[4] === true;
        });
        fn(Structure, "setBlockPermutation", function (l, p, waterlogged) {
            if (!N.w1_sset(this._id, Math.floor(l.x), Math.floor(l.y), Math.floor(l.z), p ? permArg(p)._r : -1, !!waterlogged)) throw soob(this, l);
        });
        fn(Structure, "saveToWorld", function () { N.w1_ssave(this._id, null); });
        fn(Structure, "saveAs", function (id, mode) {
            const n = newSid(id);
            if ((mode ?? "World") === "World") N.w1_ssave(this._id, n); else { N.w1_ssave(this._id, n); }
            return structureManager.get(n);
        });
        getter(Structure, "size", function () { const s = R.w1_ssize(this._id) ?? this._s; return { x: s[0], y: s[1], z: s[2] }; });
        getter(Structure, "isValid", function () { return R.w1_ssize(this._id) !== null; });
        fn(StructureManager, "createEmpty", function (id, size, mode) {
            const n = newSid(id);
            for (const k of ["x", "y", "z"]) if (!(size[k] >= 1)) throw ierr("InvalidArgumentError", "Invalid value passed to argument [2]. All structure dimensions must be greater than 0.");
            if (size.x > 64 || size.y > 384 || size.z > 64) throw ierr("InvalidArgumentError", "Invalid value passed to argument [2]. Structure size exceeds the maximum of 64x384x64.");
            if (!N.w1_snew(n, size.x, size.y, size.z)) throw new KaroError(`Structure '${n}' already exists`);
            if ((mode ?? "Memory") === "World") N.w1_ssave(n, null);
            return new Structure(n, [size.x, size.y, size.z]);
        });
        {
            const get0 = StructureManager.prototype.get, place0 = StructureManager.prototype.place, del0 = StructureManager.prototype.delete;
            fn(StructureManager, "get", function (id) { if (typeof id === "string" && !hasNs(id)) return undefined; const n = sid(id); const s = R.w1_ssize(n); return s === null ? get0.call(this, id) : new Structure(n, s); });
            // 直したもの（createEmpty・setBlockPermutation）を先にワールドへ書いてから /structure load
            // ジグソー（host/jigsaw1.rs）。戻りは BlockBoundingBox、失敗は PlaceJigsawError
            const jbox = (r, msg) => {
                if (typeof r !== "string" || r.startsWith("!")) throw new errors.PlaceJigsawError(msg); // 文は BDS 1.26.70.3
                const v = JSON.parse(r);
                return { min: { x: v[0], y: v[1], z: v[2] }, max: { x: v[3], y: v[4], z: v[5] } };
            };
            fn(StructureManager, "placeJigsaw", function (pool, target, maxDepth, dim, l, o) {
                if (!(maxDepth >= 1 && maxDepth <= 20)) throw argOut(2, maxDepth, 1, 20);
                return jbox(N.w1_jigsaw(String(pool), String(target), Math.floor(maxDepth), dim._i, [Math.floor(l.x), Math.floor(l.y), Math.floor(l.z)], !!o?.keepJigsaws, o?.includeEntities ?? true), "Jigsaw structure generation failed.");
            });
            fn(StructureManager, "placeJigsawStructure", function (id, dim, l, o) {
                return jbox(N.w1_jigsaw_struct(String(id), dim._i, [Math.floor(l.x), Math.floor(l.y), Math.floor(l.z)], !!o?.ignoreStartHeight, !!o?.keepJigsaws, o?.includeEntities ?? true), "Invalid structure name.");
            });
            fn(StructureManager, "place", function (s, dim, l, o) { if (!this.get(sname(s))) throw new errors.InvalidStructureError("Structure does not exist."); N.w1_ssave(sname(s), null); return place0.call(this, s, dim, l, o); });
            fn(StructureManager, "delete", function (s) { const n = sname(s); const had = !!this.get(n); del0.call(this, n); N.w1_sforget(n); return had; });
        }
        fn(StructureManager, "getWorldStructureIds", function () { return R.w1_sids(true); });
        fn(StructureManager, "getPackStructureIds", function () { return R.w1_sids(false); });

        // ---- ルートテーブル（バニラ・行動パックの loot_tables。振るのは Rust の mobs::tables().roll と Tables::drops_for） ----
        const items = (a) => (a ?? []).map((j) => ItemStack._from(j)).filter(Boolean);
        const lpath = (p) => { p = String(p); if (!p.startsWith("loot_tables/")) p = "loot_tables/" + p; return p.endsWith(".json") ? p : p + ".json"; };
        class LootTable {
            constructor(p) { Object.defineProperty(this, "_p", { value: p }); }
            get path() { return this._p; }
            // プール・エントリー・関数・条件（元の JSON を読んで作る。読むのは初めて見たときだけ）
            get pools() {
                if (!this._pl) Object.defineProperty(this, "_pl", { value: (R.w1_loot_json(this._p)?.pools ?? []).map((j) => new LootPool(j)) });
                return this._pl;
            }
        }
        const NR = (v) => (typeof v === "number" ? { min: v, max: v } : v && typeof v === "object" ? { min: +(v.min ?? 0), max: +(v.max ?? v.min ?? 0) } : { min: 0, max: 0 });
        const num = (v, d = 0) => (typeof v === "number" ? v : v && typeof v === "object" ? +(v.max ?? v.min ?? d) : d);
        const ench = (a) => (a ?? []).map((e) => (typeof e === "string" ? { type: e, level: { min: 1, max: 1 } } : { type: e.id ?? e.type ?? e.enchantment, level: NR(e.level ?? 1) }));
        // 素の JSON を持ち、欄ごとに getter を置くクラスを作る
        const LT = {};
        const mkL = (name, base, fields) => {
            const B = base ? LT[base] : class { constructor(j) { Object.defineProperty(this, "_j", { value: j ?? {} }); } };
            const C = { [name]: class extends B {} }[name];
            for (const [k, f] of Object.entries(fields)) Object.defineProperty(C.prototype, k, { get() { return f(this._j); }, configurable: true, enumerable: true });
            return (LT[name] = C);
        };
        mkL("LootItemCondition", null, {});
        mkL("RandomChanceCondition", "LootItemCondition", { chance: (j) => num(j.chance) });
        mkL("RandomChanceWithLootingCondition", "LootItemCondition", { chance: (j) => num(j.chance), lootingMultiplier: (j) => num(j.looting_multiplier) });
        mkL("RandomDifficultyChanceCondition", "LootItemCondition", { chances: (j) => ["peaceful", "easy", "normal", "hard"].map((k) => num(j[k], num(j.default_chance))) });
        mkL("RandomRegionalDifficultyChanceCondition", "LootItemCondition", { maxChance: (j) => num(j.max_chance) });
        mkL("MatchToolCondition", "LootItemCondition", {
            count: (j) => NR(j.count ?? 1), durability: (j) => NR(j.durability ?? 0), enchantments: (j) => ench(j.enchantments), itemName: (j) => j.item ?? "",
            itemTagsAll: (j) => j["minecraft:match_tool_filter_all"] ?? [], itemTagsAny: (j) => j["minecraft:match_tool_filter_any"] ?? [], itemTagsNone: (j) => j["minecraft:match_tool_filter_none"] ?? [],
        });
        // 1.26.66 で増えた条件（BDS のゾンビの表で KilledByPlayerOrPetsCondition・PassengerOfEntityCondition・IsBabyCondition。12/8 sh-probe）
        for (const n of ["IsBabyCondition", "KilledByPlayerCondition", "KilledByPlayerOrPetsCondition"]) mkL(n, "LootItemCondition", {});
        for (const n of ["DamagedByEntityCondition", "EntityKilledCondition", "KilledByEntityCondition", "PassengerOfEntityCondition"]) mkL(n, "LootItemCondition", { entityType: (j) => j.entity_type ?? "" });
        mkL("EntityHasMarkVariantCondition", "LootItemCondition", { value: (j) => num(j.value) });
        mkL("EntityHasVariantCondition", "LootItemCondition", { value: (j) => num(j.value) });
        const COND = { random_chance: "RandomChanceCondition", random_chance_with_looting: "RandomChanceWithLootingCondition", random_difficulty_chance: "RandomDifficultyChanceCondition",
            random_regional_difficulty_chance: "RandomRegionalDifficultyChanceCondition", match_tool: "MatchToolCondition",
            is_baby: "IsBabyCondition", killed_by_player: "KilledByPlayerCondition", killed_by_player_or_pets: "KilledByPlayerOrPetsCondition", damaged_by_entity: "DamagedByEntityCondition",
            entity_killed: "EntityKilledCondition", killed_by_entity: "KilledByEntityCondition", passenger_of_entity: "PassengerOfEntityCondition",
            has_mark_variant: "EntityHasMarkVariantCondition", has_variant: "EntityHasVariantCondition" };
        const conds = (a) => (a ?? []).map((c) => new LT[COND[c.condition] ?? "LootItemCondition"](c));
        mkL("LootItemFunction", null, { conditions: (j) => conds(j.conditions) });
        const FN = {
            set_count: ["SetItemCountFunction", { count: (j) => NR(j.count) }], set_damage: ["SetItemDamageFunction", { damage: (j) => NR(j.damage) }],
            set_data: ["SetItemDataFunction", { data: (j) => NR(j.data) }], set_lore: ["SetItemLoreFunction", { lore: (j) => j.lore ?? [] }],
            set_name: ["SetItemNameFunction", { name: (j) => j.name ?? "" }], looting_enchant: ["LootingEnchantFunction", { count: (j) => NR(j.count) }],
            specific_enchants: ["SpecificEnchantFunction", { enchantments: (j) => ench(j.enchants) }], exploration_map: ["ExplorationMapFunction", { destination: (j) => j.destination ?? "" }],
            explosion_decay: ["ExplosionDecayFunction", {}], fill_container: ["FillContainerFunction", { lootTable: (j) => new LootTable(lpath(j.loot_table ?? "")) }],
            random_aux_value: ["RandomAuxValueFunction", { values: (j) => NR(j.values) }], random_block_state: ["RandomBlockStateFunction", { blockState: (j) => j.block_state ?? "", values: (j) => NR(j.values) }],
            random_dye: ["RandomDyeFunction", {}], set_armor_trim: ["SetArmorTrimFunction", { material: (j) => j.material ?? "", pattern: (j) => j.pattern ?? "" }],
            set_banner_details: ["SetBannerDetailsFunction", { baseColor: (j) => j.base_color ?? "", patterns: (j) => (j.patterns ?? []).map((p) => ({ color: p.color, pattern: p.pattern })), type: (j) => j.type ?? 0 }],
            set_book_contents: ["SetBookContentsFunction", { author: (j) => j.author ?? "", pages: (j) => j.pages ?? [], title: (j) => j.title ?? "" }],
            set_data_from_color_index: ["SetDataFromColorIndexFunction", {}], set_ominous_bottle_amplifier: ["SetOminousBottleFunction", { amplifier: (j) => NR(j.amplifier) }],
            set_potion: ["SetPotionFunction", { id: (j) => j.id ?? "" }], set_spawn_egg: ["SetSpawnEggFunction", { id: (j) => j.id ?? "" }],
            set_stew_effect: ["SetStewEffectFunction", { effects: (j) => (j.effects ?? []).map((e) => e.id ?? e) }], furnace_smelt: ["SmeltItemFunction", {}],
        };
        for (const [, [n, f]] of Object.entries(FN)) mkL(n, "LootItemFunction", f);
        const fns = (a) => (a ?? []).map((f) => new LT[FN[f.function]?.[0] ?? "LootItemFunction"](f));
        mkL("LootPoolEntry", null, { quality: (j) => j.quality ?? 0, weight: (j) => j.weight ?? 1, subTable: (j) => (j.pools ? new LootTableReference({ path: "" }) : undefined) });
        // conditions（1.26.66 の LootItem。BDS は項目の conditions を返す。バニラのゾンビは空、条件はプールの側。12/8 sh-probe）
        mkL("LootItem", "LootPoolEntry", { conditions: (j) => conds(j.conditions), functions: (j) => fns(j.functions), name: (j) => (j.name ? ItemTypes.get(j.name) ?? new ItemType(j.name) : undefined) });
        mkL("LootTableEntry", "LootPoolEntry", { lootTable: (j) => new LootTable(lpath(j.name ?? "")) });
        mkL("EmptyLootItem", "LootPoolEntry", {});
        const LootTableReference = mkL("LootTableReference", "LootPoolEntry", { path: (j) => j.path ?? "" });
        mkL("LootPoolTiers", null, { bonusChance: (j) => num(j.bonus_chance), bonusRolls: (j) => num(j.bonus_rolls), initialRange: (j) => num(j.initial_range) });
        const ENTRY = { item: "LootItem", loot_table: "LootTableEntry", empty: "EmptyLootItem" };
        const LootPool = mkL("LootPool", null, {
            bonusRolls: (j) => NR(j.bonus_rolls ?? 0), conditions: (j) => conds(j.conditions), rolls: (j) => NR(j.rolls ?? 1),
            entries: (j) => (j.entries ?? []).map((e) => new LT[ENTRY[e.type] ?? "LootPoolEntry"](e)),
            tiers: (j) => (j.tiers ? new LT.LootPoolTiers(j.tiers) : undefined),
        });
        exportApi(S, LT);
        class LootTableManager {
            getLootTable(path) { const p = lpath(path); return R.w1_loot_has(p) ? new LootTable(p) : undefined; }
            generateLootFromTable(t, tool) { const r = N.w1_loot_table(t instanceof LootTable ? t.path : lpath(t), false, 0, false); return r === null ? undefined : items(r); }
            generateLootFromBlockPermutation(p, tool) { return items(N.w1_loot_block(permArg(p)._r, tool ? tool._to() : null)); }
            generateLootFromBlock(b, tool) { return this.generateLootFromBlockPermutation(b.permutation, tool); }
            generateLootFromBlockType(t, tool) { return this.generateLootFromBlockPermutation(BlockPermutation.resolve(typeof t === "string" ? t : t.id), tool); }
            generateLootFromEntityType(t, tool) {
                // BDS 1.26.70.3 はバニラの牛・ゾンビでも undefined（種類だけでは定義の loot 部品が読めない）。実体から引く generateLootFromEntity だけが物を返す
                return undefined;
            }
            generateLootFromEntity(e, tool) {
                const looting = tool?.getComponent?.("minecraft:enchantable")?.getEnchantment?.("looting")?.level ?? 0;
                const r = N.w1_loot_table(e.typeId, true, looting, true);
                return r === null ? [] : items(r);
            }
        }
        const lootTableManager = new LootTableManager();
        exportApi(S, { LootTableManager, LootTable });

        // ---- World ----
        let RULES, RULES_T = -1;
        const rules = () => { if (RULES_T !== currentTick || !RULES) { RULES = new Map(R.w1_rules().map(([k, v]) => [k.toLowerCase(), v])); RULES_T = currentTick; } return RULES; };
        class GameRules {}
        for (const [m] of Object.entries(API[S].c.GameRules[1])) {
            if (m === "constructor") continue;
            Object.defineProperty(GameRules.prototype, m, {
                configurable: true, enumerable: true,
                get() { const v = rules().get(m.toLowerCase()); return m === "playerWaypoints" ? (v ? "Everyone" : "Off") : v; }, // 列挙 PlayerWaypointsMode の文字
                set(v) {
                    if (m === "playerWaypoints") { v = { Everyone: 1, Off: 0 }[v]; if (v === undefined) throw new TypeError("Native property setter [GameRules::playerWaypoints] cannot be assigned null or undefined."); }
                    // 範囲の外は黙って無視（BDS 1.26.70.3: 関数の上限 1 万・ランダム tick 4096・スポーン範囲 128）
                    const top = { functionCommandLimit: 10000, randomTickSpeed: 4096, spawnRadius: 128 }[m];
                    if (top !== undefined && !(v >= 0 && v <= top)) return;
                    N.cmd("", 0, `gamerule ${m} ${typeof v === "boolean" ? v : Math.floor(+v)}`); RULES = undefined;
                },
            });
        }
        const gameRules = new GameRules();
        const DIFF = ["Peaceful", "Easy", "Normal", "Hard"];
        const add = (name, desc) => Object.defineProperty(World.prototype, name, { configurable: true, ...desc });
        add("gameRules", { get() { return gameRules; } });
        add("seed", { get() { return R.w1_info()[1]; } });
        add("allowCheats", { get() { return !!R.w1_info()[2]; }, set(v) { N.cmd("", 0, `changesetting allow-cheats ${!!v}`); } });
        add("getDifficulty", { value() { return DIFF[R.w1_info()[0]] ?? "Normal"; }, writable: true });
        add("setDifficulty", { value(d) { const i = DIFF.indexOf(d); if (i < 0) throw new KaroError(`Invalid difficulty '${d}'`); N.cmd("", 0, `difficulty ${d.toLowerCase()}`); }, writable: true });
        add("queueMusic", { value(id, o) { N.cmd("", 0, `music queue ${id} ${o?.volume ?? 1} ${o?.fade ?? 0} ${o?.loop ? "loop" : "play_once"}`); }, writable: true });
        add("stopMusic", { value() { N.cmd("", 0, "music stop"); }, writable: true });
        // クライアントのスクリプト（BDS には無い）へ送るもの。サーバーだけでは受け手がいないので何もしない
        add("broadcastClientMessage", { value(id, v) {}, writable: true });
        add("getPackSettings", { value() { return R.w1_settings(); }, writable: true });
        add("getLootTableManager", { value() { return lootTableManager; }, writable: true });
        exportApi(S, { GameRules });

        // ---- スコアボードの表示枠 ----
        const slots = new Map();
        {
            const set0 = Scoreboard.prototype.setObjectiveAtDisplaySlot, clr0 = Scoreboard.prototype.clearObjectiveAtDisplaySlot;
            fn(Scoreboard, "setObjectiveAtDisplaySlot", function (slot, opt) { const prev = slots.get(slot)?.objective; slots.set(slot, { objective: opt.objective, sortOrder: opt.sortOrder ?? 1 }); /* 書かなければ Descending（BDS 1.26.70.3） */ set0.call(this, slot, opt); return prev; });
            fn(Scoreboard, "clearObjectiveAtDisplaySlot", function (slot) { const prev = slots.get(slot)?.objective; slots.delete(slot); clr0.call(this, slot); return prev; });
            fn(Scoreboard, "getObjectiveAtDisplaySlot", function (slot) { const s = slots.get(slot); return s && s.objective.isValid ? { objective: s.objective, sortOrder: s.sortOrder } : undefined; });
        }
        class ScoreboardScoreInfo {
            constructor(p, s) { Object.defineProperty(this, "_p", { value: p }); Object.defineProperty(this, "_s", { value: s }); }
            get participant() { return this._p; }
            get score() { return this._s; }
        }
        {
            const gs0 = ScoreboardObjective.prototype.getScores;
            fn(ScoreboardObjective, "getScores", function () { return gs0.call(this).map((o) => new ScoreboardScoreInfo(o.participant, o.score)); });
        }
        exportApi(S, { ScoreboardScoreInfo });

        // ---- system・ルートの値 ----
        class SystemInfo { get memoryTier() { return "SuperHigh"; } }
        const sysInfo = new SystemInfo();
        Object.defineProperty(System.prototype, "serverSystemInfo", { configurable: true, get() { return sysInfo; } });
        class CommandResult { constructor(n) { Object.defineProperty(this, "_n", { value: n }); } get successCount() { return this._n; } }
        {
            const rc0 = Dimension.prototype.runCommand;
            fn(Dimension, "runCommand", function (c) { return new CommandResult(rc0.call(this, c).successCount); });
        }
        exportApi(S, { SystemInfo, CommandResult });
        // 数値の列挙は逆引きの欄も持つので数えない（BDS 1.26.70.3: 13・2・8）
        const enumLen = (e) => Object.keys(e ?? {}).filter((k) => !/^-?\d+$/.test(k)).length;
        exportObj(S, { HudElementsCount: enumLen(E.HudElement), HudVisibilityCount: enumLen(E.HudVisibility), MoonPhaseCount: enumLen(E.MoonPhase) || 8 });
    }

    // ---- PrimitiveShapesManager・TextPrimitive（浮かぶ文字。host/world1.rs の w1_shape が PrimitiveShapes を送る） ----
    {
        let shapeSeq = 1;
        const live = new Map();
        const flat = (t) => (typeof t === "string" ? t : (t?.rawtext ?? [t]).map((m) => (typeof m === "string" ? m : m?.text ?? m?.translate ?? (m?.rawtext ? flat(m) : ""))).join(""));
        const cl = (c) => [c?.red ?? 1, c?.green ?? 1, c?.blue ?? 1, c?.alpha ?? 1];
        class PrimitiveShape {
            constructor(loc) {
                Object.defineProperty(this, "_s", { value: { id: shapeSeq++, l: [0, 0, 0], d: 0, s: 1, r: [0, 0, 0], c: [1, 1, 1, 1], on: false } });
                this.setLocation(loc);
            }
            _send() { if (this._s.on) W1.R.w1_shape(JSON.stringify({ ...this._s, att: this._s.att?.id, to: this._s.vis?.map((p) => p.id) })); }
            get attachedTo() { return this._s.att; }
            set attachedTo(e) { this._s.att = e ?? undefined; this._send(); }
            get color() { const c = this._s.c; return { red: c[0], green: c[1], blue: c[2], alpha: c[3] }; }
            set color(c) { this._s.c = cl(c); this._send(); }
            get dimension() { return dims[this._s.d]; }
            get hasDuration() { return this._s.t !== undefined; }
            get location() { return v3(this._s.l); }
            get maximumRenderDistance() { return this._s.md; }
            set maximumRenderDistance(v) { this._s.md = v ?? undefined; this._send(); }
            get rotation() { return v3(this._s.r); }
            set rotation(v) { this._s.r = [v.x, v.y, v.z]; this._send(); }
            get scale() { return this._s.s; }
            set scale(v) { this._s.s = +v; this._send(); }
            // 残り時間（秒）。end は system の tick で数える
            get timeLeft() { return this._s.end === undefined ? this._s.t : Math.max(0, (this._s.end - system.currentTick) / 20); }
            set timeLeft(v) { if (v === undefined || v === null || v < 0) { // 負・null は時間切れなし
                if (v < 0) { this._s.t = +v; delete this._s.end; this._send(); return; } delete this._s.t; delete this._s.end; } else { this._s.t = +v; this._s.end = system.currentTick + Math.round(v * 20); } this._send(); }
            get totalTimeLeft() { return this._s.t; }
            get visibleTo() { return this._s.vis ?? []; }
            set visibleTo(ps) { if (this._s.on && this._s.vis?.length) this._rm(); this._s.vis = ps?.length ? [...ps] : undefined; this._send(); }
            _rm() { W1.R.w1_shape(JSON.stringify({ id: this._s.id, rm: true, d: this._s.d, to: this._s.vis?.map((p) => p.id) })); }
            remove() { if (this._s.on) { this._rm(); this._s.on = false; live.delete(this._s.id); } }
            setLocation(loc) {
                if (loc?.dimension) { if (this._s.on && loc.dimension._i !== this._s.d) this._rm(); this._s.d = loc.dimension._i ?? 0; }
                this._s.l = [loc?.x ?? 0, loc?.y ?? 0, loc?.z ?? 0];
                this._send();
            }
        }
        class TextPrimitive extends PrimitiveShape {
            constructor(loc, text) { super(loc); Object.assign(this._s, { text: flat(text), raw: text, rot: false, depth: false, bf: true, tbf: false }); }
            get backfaceVisible() { return this._s.bf; }
            set backfaceVisible(v) { this._s.bf = !!v; this._send(); }
            get backgroundColorOverride() { const c = this._s.bg; return c && { red: c[0], green: c[1], blue: c[2], alpha: c[3] }; }
            set backgroundColorOverride(c) { this._s.bg = c ? cl(c) : undefined; this._send(); }
            get depthTest() { return this._s.depth; }
            set depthTest(v) { this._s.depth = !!v; this._send(); }
            get text() { return this._s.raw; }
            get textBackfaceVisible() { return this._s.tbf; }
            set textBackfaceVisible(v) { this._s.tbf = !!v; this._send(); }
            get useRotation() { return this._s.rot; }
            set useRotation(v) { this._s.rot = !!v; this._send(); }
            setText(t) { this._s.raw = t; this._s.text = flat(t); this._send(); }
        }
        // BDS と同じく 1000 個まで
        class PrimitiveShapesManager {
            get maxShapes() { return 1000; }
            addText(t, dim) {
                if (!(t instanceof TextPrimitive)) throw new TypeError("addText: TextPrimitive ではない");
                if (!live.has(t._s.id) && live.size >= 1000) throw new KaroError("PrimitiveShapesManager: maxShapes (1000) を超えた");
                if (dim) t._s.d = dim._i ?? 0;
                t._s.on = true;
                live.set(t._s.id, t);
                t._send();
            }
            removeText(t) { t?.remove?.(); }
            removeAll() { for (const t of [...live.values()]) t.remove(); }
        }
        const psm = new PrimitiveShapesManager();
        W1.shapesLive = () => [...live.values()];
        Object.defineProperty(World.prototype, "primitiveShapesManager", { configurable: true, get() { return psm; } });
        // あとから入った人にも出す・時間切れを外す
        world.afterEvents.playerSpawn.subscribe((ev) => {
            if (!ev.initialSpawn || !live.size) return;
            // 見せる相手は 65-player-new.js の _send が決める（visibleTo・hiddenFrom・defaultVisibleToAll）
            for (const t of live.values()) t._send();
        });
        system.runInterval(() => { for (const t of live.values()) if (t._s.end !== undefined && system.currentTick >= t._s.end) { t._s.on = false; live.delete(t._s.id); } }, 20);
        exportApi(S, { PrimitiveShape, TextPrimitive, PrimitiveShapesManager });
    }
