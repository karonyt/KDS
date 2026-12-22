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
        // ---- E（kev-work）の組み立ての部品 ----
        const wBlk = (a) => { const b = B_(a.block); return { block: b, dimension: b?.dimension }; };
        const wEnch = (l) => (l ?? []).map(([n, lv]) => ({ type: EnchantmentTypes.get(n) ?? { id: n }, level: lv }));
        // 書き換えられる result: 前のパックが書き換えた物（a.out）から始め、元の形を覚える
        const wRes = (a) => { const d = a.out ?? a.result; a._r0 = JSON.stringify(d ?? null); return I_(d); };
        // result を変えた → a.out（Rust が持ち物にする）。undefined にした → cancel
        const wOut = (ev, a) => {
            const r = ev.result;
            if (r === undefined || r === null) { a.cancel = true; return; }
            if (!(r instanceof ItemStack)) { console.warn("[karo] result は ItemStack か undefined"); return; }
            if (r._to() !== a._r0) a.out = JSON.parse(r._to());
        };
        // ==== A: ブロックの変化（kev-blocks） ここから ====
        // blockChange の組み立て。source は実体（id）かブロック（p）
        const bcSrc = (s) => (!s ? undefined : s.id ? E_(s) : s.p ? B_(s) : undefined);
        const bcOne = (e) => { const b = B_(e.block); return { block: b, previousPermutation: P_({ r: e.prev }), newPermutation: P_({ r: e.new }), regionIds: e.regions ?? [] }; };
        const blockChangeEv = (a) => {
            const one = bcOne(a);
            const ev = { ...one, dimension: one.block?.dimension, cause: a.cause, source: bcSrc(a.source), isLiquidLayer: a.layer === 1 };
            if (a.blocks) ev.blocks = a.blocks.map(bcOne);
            return ev;
        };
        // ==== A ここまで ====
        // Rust の JSON → イベント（E_・B_・I_ は 99-hooks.js）
        const fishEv = (a) => ({ player: pl(a), hook: E_(a.hook), dimension: dims[a.d] ?? dims[0], location: { x: a.l[0], y: a.l[1], z: a.l[2] }, isInWater: !!a.w });
        const fishCatchEv = (a) => Object.assign(fishEv(a), { itemStack: I_(a.item), hookedEntity: E_(a.hooked), lootTable: a.table ?? undefined, experience: a.xp });
        const blockDropsEv = (a) => { const b = B_(a.block); return { player: pl(a), block: b, dimension: b?.dimension, brokenBlockPermutation: P_({ r: a.block?.r }), itemStack: I_(a.item), drops: (a.drops ?? []).map((d) => I_(d)).filter((d) => d), experience: a.xp }; };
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
            // 額縁から物を取る（src/game/blocks の frame_punch）。itemStack は入っていた物の写し、frameType は額縁の種類
            "KaroBeforeEvents.itemFrameItemRemove": (a) => { const b = B_(a.block); return { player: pl(a), block: b, dimension: b?.dimension, itemStack: I_(a.item), frameType: b?.typeId }; },
            "KaroAfterEvents.itemFrameItemRemove": (a) => { const b = B_(a.block); return { player: pl(a), block: b, dimension: b?.dimension, itemStack: I_(a.item), frameType: b?.typeId }; },
            // 釣り（戦い。src/game/mobs/fishing.rs の script_*）: 浮きは hook、location は浮きの位置
            "KaroAfterEvents.fishCast": (a) => fishEv(a),
            "KaroAfterEvents.fishBite": (a) => fishEv(a),
            "KaroBeforeEvents.fishCatch": (a) => fishCatchEv(a),
            "KaroAfterEvents.fishCatch": (a) => fishCatchEv(a),

            // ==== A: ブロックの変化（kev-blocks） ここから ====
            // blockChange: 原因つきのブロックの変化（kevents_blocks.rs）。爆発・ピストンは 1 回の before に blocks（全部）
            "KaroBeforeEvents.blockChange": (a) => blockChangeEv(a),
            "KaroAfterEvents.blockChange": (a) => blockChangeEv(a),
            // ==== A ここまで ====

            // ==== B: 容器・ホッパー（kev-cont） ここから ====
            // 組み立ては下の B の節の kc* （src/script/kevents_cont.rs の JSON）
            "KaroBeforeEvents.containerOpen": (a) => kcOpen(a),
            "KaroAfterEvents.containerOpen": (a) => kcOpen(a),
            "KaroBeforeEvents.containerItemMove": (a) => kcMove(a),
            "KaroAfterEvents.containerItemMove": (a) => kcMove(a),
            "KaroBeforeEvents.hopperItemMove": (a) => kcHop(a),
            "KaroAfterEvents.hopperItemMove": (a) => kcHop(a),
            // ==== B ここまで ====

            // ==== C: 傷・飛び道具・ワープ・湧き・チャンク（kev-dmg） ここから ====
            "KaroBeforeEvents.entityDamage": (a) => ({ entity: E_(a.e), damage: a.damage, rawDamage: a.raw, cause: a.cause ?? "none", damagingEntity: E_(a.by), damagingProjectile: E_(a.proj), weapon: I_(a.weapon), isCritical: !!a.crit }),
            "KaroBeforeEvents.projectileHit": (a) => {
                const b = B_(a.block);
                return { projectile: E_(a.proj), source: E_(a.src), dimension: dims[a.d] ?? dims[0], location: v3(a.l), hitVector: v3(a.v), hitEntity: E_(a.hit), hitBlock: b, blockFace: b ? (FACES[a.face] ?? "Up") : undefined };
            },
            "KaroBeforeEvents.playerWarp": (a) => ({ player: pl(a), dimension: dims[a.d] ?? dims[0], fromLocation: v3(a.from), toLocation: v3(a.to), cause: a.cause }),
            "KaroAfterEvents.playerWarp": (a) => ({ player: pl(a), dimension: dims[a.d] ?? dims[0], fromLocation: v3(a.from), toLocation: v3(a.to), cause: a.cause }),
            "KaroBeforeEvents.playerPortal": (a) => ({ player: pl(a), fromDimension: dims[a.from] ?? dims[0], toDimension: dims[a.to] ?? dims[0], portal: a.portal }),
            "KaroBeforeEvents.entitySpawn": (a) => ({ typeId: a.t, location: v3(a.l), dimension: dims[a.d] ?? dims[0], cause: a.cause }),
            "KaroAfterEvents.chunkLoad": (a) => ({ dimension: dims[a.d] ?? dims[0], x: a.x, z: a.z }),
            "KaroAfterEvents.chunkUnload": (a) => ({ dimension: dims[a.d] ?? dims[0], x: a.x, z: a.z }),
            // ==== C ここまで ====

            // ==== D: 文字・コマンド（kev-text） ここから ====
            // 看板: side は "Front" | "Back"。text は before で書き換えてよい
            "KaroBeforeEvents.signChange": (a) => { const b = B_(a.block); return { player: pl(a), block: b, dimension: b?.dimension, side: a.side, text: a.text, previousText: a.prev }; },
            "KaroAfterEvents.signChange": (a) => { const b = B_(a.block); return { player: pl(a), block: b, dimension: b?.dimension, side: a.side, text: a.text, previousText: a.prev }; },
            // 本と羽ペン: pages は書いたあとの全ページ（before で書き換えてよい）・isSigning は署名したか（title・author はそのときだけ）
            "KaroBeforeEvents.bookEdit": (a) => ({ player: pl(a), slot: a.slot, pages: [...(a.pages ?? [])], previousPages: a.prev ?? [], title: a.title ?? undefined, author: a.author ?? undefined, isSigning: !!a.signing }),
            "KaroAfterEvents.bookEdit": (a) => ({ player: pl(a), slot: a.slot, pages: a.pages ?? [], previousPages: a.prev ?? [], title: a.title ?? undefined, author: a.author ?? undefined, isSigning: !!a.signing }),
            // コマンド: commandLine は先頭の / なし（before で書き換えてよい）。source はプレイヤー・エンティティ、sourceBlock はコマンドブロック
            "KaroBeforeEvents.commandRun": (a) => ({ sourceType: a.type, source: a.source ? E_(a.source) : undefined, sourceBlock: B_(a.block), dimension: dims[a.dim] ?? dims[0], commandLine: a.line }),
            "KaroAfterEvents.commandRun": (a) => ({ sourceType: a.type, source: a.source ? E_(a.source) : undefined, sourceBlock: B_(a.block), dimension: dims[a.dim] ?? dims[0], commandLine: a.line, successCount: a.success, outputs: a.outs ?? [] }),
            // ==== D ここまで ====

            // ==== E: 作業台・取引・寝る・落とす（kev-work） ここから ====
            // result は before で書き換えられる（K_WB の wOut）。a.out は前のパックが書き換えた物
            "KaroBeforeEvents.villagerTrade": (a) => ({ player: pl(a), entity: E_(a.entity), inputs: (a.inputs ?? []).map(I_), result: wRes(a) }),
            "KaroAfterEvents.villagerTrade": (a) => ({ player: pl(a), entity: E_(a.entity), inputs: (a.inputs ?? []).map(I_), result: I_(a.result) }),
            "KaroBeforeEvents.itemEnchant": (a) => ({ player: pl(a), ...wBlk(a), itemStack: I_(a.item), result: wRes(a), enchantments: wEnch(a.ench), levelCost: a.cost, requiredLevel: a.need }),
            "KaroAfterEvents.itemEnchant": (a) => ({ player: pl(a), ...wBlk(a), itemStack: I_(a.item), result: I_(a.result), enchantments: wEnch(a.ench), levelCost: a.cost, requiredLevel: a.need }),
            "KaroBeforeEvents.anvilUse": (a) => ({ player: pl(a), ...wBlk(a), left: I_(a.left), right: I_(a.right), result: wRes(a), name: a.name ?? undefined, levelCost: a.cost }),
            "KaroAfterEvents.anvilUse": (a) => ({ player: pl(a), ...wBlk(a), left: I_(a.left), right: I_(a.right), result: I_(a.result), name: a.name ?? undefined, levelCost: a.cost }),
            "KaroBeforeEvents.grindstoneUse": (a) => ({ player: pl(a), ...wBlk(a), inputs: (a.inputs ?? []).map(I_), result: wRes(a), experience: a.xp }),
            "KaroAfterEvents.grindstoneUse": (a) => ({ player: pl(a), ...wBlk(a), inputs: (a.inputs ?? []).map(I_), result: I_(a.result), experience: a.xp }),
            "KaroBeforeEvents.furnaceTake": (a) => ({ player: pl(a), ...wBlk(a), itemStack: I_(a.item), experience: a.xp }),
            "KaroAfterEvents.furnaceTake": (a) => ({ player: pl(a), ...wBlk(a), itemStack: I_(a.item), experience: a.xp }),
            "KaroAfterEvents.brewComplete": (a) => ({ ...wBlk(a), items: (a.items ?? []).map(I_) }),
            "KaroBeforeEvents.playerCraft": (a) => ({ player: pl(a), ...wBlk(a), recipeId: a.recipe ?? undefined, result: wRes(a) }),
            "KaroBeforeEvents.playerSleep": (a) => ({ player: pl(a), ...wBlk(a) }),
            "KaroAfterEvents.playerSleep": (a) => ({ player: pl(a), ...wBlk(a) }),
            "KaroAfterEvents.playerWake": (a) => ({ player: pl(a), ...wBlk(a), reason: a.reason }),
            "KaroBeforeEvents.playerItemDrop": (a) => ({ player: pl(a), itemStack: I_(a.item), slot: a.slot ?? undefined }),
            // ==== E ここまで ====

            // 壊したブロックのドロップ（kevents_drops.rs）。drops は ItemStack の配列
            "KaroBeforeEvents.blockDrops": (a) => blockDropsEv(a),
            "KaroAfterEvents.blockDrops": (a) => blockDropsEv(a),
            // ==== F: 地図（jfx） ここから ====
            // 地図を写す（作業台・製図台）。blockedBy は写せない理由（"server": karo-map-copy=false・"mark": 写せない印）。あれば cancel は意味が無い
            "KaroBeforeEvents.mapCopy": (a) => ({ player: pl(a), mapId: a.map, blockType: a.block, count: a.count, blockedBy: a.blockedBy ?? undefined }),
            "KaroAfterEvents.mapCopy": (a) => ({ player: pl(a), mapId: a.map, blockType: a.block, count: a.count }),
            // ==== F ここまで ====
        };
        // before で書き換えてよい欄（ev → Rust へ返す JSON a）。cancel はどれも共通
        const K_WB = {

            // ==== A: ブロックの変化（kev-blocks） ここから ====
            // 爆発: blocks から外した物は変えない（keep に残りの位置）。ピストンは 1 つでも外すと全部止める
            "KaroBeforeEvents.blockChange": (ev, a) => { if (a.blocks && Array.isArray(ev.blocks)) a.keep = ev.blocks.map((e) => { const b = e?.block ?? e; return [b.x, b.y, b.z]; }); },
            // ==== A ここまで ====

            // ==== B: 容器・ホッパー（kev-cont） ここから ====
            // ==== B ここまで ====

            // ==== C: 傷・飛び道具・ワープ・湧き・チャンク（kev-dmg） ここから ====
            // damage: 数（0 以下は取消と同じ）
            "KaroBeforeEvents.entityDamage": (ev, a) => { const d = Number(ev.damage); if (Number.isFinite(d)) a.damage = d; },
            // toLocation: {x, y, z}（足の位置）
            "KaroBeforeEvents.playerWarp": (ev, a) => { const t = ev.toLocation; if (t && [t.x, t.y, t.z].every(Number.isFinite)) a.to = [+t.x, +t.y, +t.z]; },
            // ==== C ここまで ====

            // ==== D: 文字・コマンド（kev-text） ここから ====
            "KaroBeforeEvents.signChange": (ev, a) => { a.text = String(ev.text ?? ""); },
            "KaroBeforeEvents.bookEdit": (ev, a) => { a.pages = Array.isArray(ev.pages) ? ev.pages.map((p) => String(p ?? "")) : a.pages; if (a.signing && ev.title !== undefined) a.title = String(ev.title); },
            "KaroBeforeEvents.commandRun": (ev, a) => { a.line = String(ev.commandLine ?? ""); },
            // ==== D ここまで ====

            // ==== E: 作業台・取引・寝る・落とす（kev-work） ここから ====
            "KaroBeforeEvents.villagerTrade": (ev, a) => wOut(ev, a),
            "KaroBeforeEvents.itemEnchant": (ev, a) => wOut(ev, a),
            "KaroBeforeEvents.playerCraft": (ev, a) => wOut(ev, a),
            // name: 名前付けの新しい名前（undefined・空で名前を消す）
            "KaroBeforeEvents.anvilUse": (ev, a) => { wOut(ev, a); a.name = ev.name === undefined || ev.name === null || ev.name === "" ? null : String(ev.name).slice(0, 255); },
            "KaroBeforeEvents.grindstoneUse": (ev, a) => { wOut(ev, a); a.xp = Math.max(0, Math.floor(+ev.experience) || 0); },
            // ==== E ここまで ====

            // 壊したブロックのドロップ: drops（ItemStack の配列。空で物なし）と experience
            "KaroBeforeEvents.blockDrops": (ev, a) => {
                if (Array.isArray(ev.drops)) a.drops = ev.drops.filter((d) => d instanceof ItemStack).map((d) => JSON.parse(d._to()));
                if (typeof ev.experience === "number" && isFinite(ev.experience)) a.xp = Math.max(0, Math.floor(ev.experience));
            },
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

            // ==== A: ブロックの変化（kev-blocks） ここから ====
            // { causes: ["Fluid", ...], regionIds: [...] }: Rust でも全部の購読の和で絞る（kb_opts）
            ...(() => {
                const KEYS = ["KaroAfterEvents.blockChange", "KaroBeforeEvents.blockChange"];
                const CAUSES = ["Piston", "Explosion", "Fluid", "Fire", "LeafDecay", "Mob", "Melt", "Grow", "Dispenser"];
                const push = () => {
                    const subs = [...KA.blockChange._subs, ...KB.blockChange._subs];
                    const allC = subs.length === 0 || subs.some((x) => !x.opts?.causes);
                    const allR = subs.length === 0 || subs.some((x) => !x.opts?.regionIds);
                    N.kb_opts(JSON.stringify({
                        causes: allC ? null : [...new Set(subs.flatMap((x) => [...x.opts.causes].map(String)))],
                        regionIds: allR ? null : [...new Set(subs.flatMap((x) => [...x.opts.regionIds].map(String)))],
                    }));
                };
                const s0 = Signal.prototype.subscribe, u0 = Signal.prototype.unsubscribe;
                Signal.prototype.subscribe = function (cb, opts) {
                    const r = s0.call(this, cb, opts);
                    if (KEYS.includes(this._key)) {
                        for (const c of opts?.causes ?? []) if (!CAUSES.includes(c)) console.warn(`[karo] blockChange: 知らない cause ${c}`);
                        push();
                    }
                    return r;
                };
                Signal.prototype.unsubscribe = function (cb) {
                    const r = u0.call(this, cb);
                    if (KEYS.includes(this._key)) push();
                    return r;
                };
                const f = (ev) => (o) => (!o?.causes || o.causes.includes(ev.cause)) && (!o?.regionIds || o.regionIds.some((id) => ev.regionIds.includes(String(id))));
                return { "KaroAfterEvents.blockChange": f, "KaroBeforeEvents.blockChange": f };
            })(),
            // ==== A ここまで ====

            // ==== B: 容器・ホッパー（kev-cont） ここから ====
            // { containerTypes: ["minecraft:chest", ...] }（ブロック・モブの typeId）
            "KaroAfterEvents.containerOpen": (ev) => (o) => kcType(ev, o),
            "KaroBeforeEvents.containerOpen": (ev) => (o) => kcType(ev, o),
            // { containerTypes, includePlayerInventory }: 既定は入れ物・作業ブロックの場所に触れる動きだけ
            "KaroAfterEvents.containerItemMove": (ev) => (o) => kcType(ev, o) && (!!o?.includePlayerInventory || kcTouch(ev)),
            "KaroBeforeEvents.containerItemMove": (ev) => (o) => kcType(ev, o) && (!!o?.includePlayerInventory || kcTouch(ev)),
            // { regionIds, toBlockTypes }: その範囲の中のホッパーだけ・行き先がその種類のブロックの動きだけ（Rust の側でも絞る）
            "KaroAfterEvents.hopperItemMove": (ev) => (o) => (!o?.regionIds || o.regionIds.some((r) => ev.regionIds.includes(String(r)))) && hopTo(o, ev),
            "KaroBeforeEvents.hopperItemMove": (ev) => (o) => (!o?.regionIds || o.regionIds.some((r) => ev.regionIds.includes(String(r)))) && hopTo(o, ev),
            // ==== B ここまで ====

            // ==== C: 傷・飛び道具・ワープ・湧き・チャンク（kev-dmg） ここから ====
            // { entityTypes: [...], causes: [...] }
            "KaroBeforeEvents.entityDamage": (ev) => (o) => (!o?.entityTypes || o.entityTypes.includes(ev.entity?.typeId)) && (!o?.causes || o.causes.includes(ev.cause)),
            "KaroBeforeEvents.entitySpawn": (ev) => (o) => (!o?.entityTypes || o.entityTypes.includes(ev.typeId)) && (!o?.causes || o.causes.includes(ev.cause)),
            // { causes: ["EnderPearl", "ChorusFruit"] }
            "KaroBeforeEvents.playerWarp": (ev) => (o) => !o?.causes || o.causes.includes(ev.cause),
            "KaroAfterEvents.playerWarp": (ev) => (o) => !o?.causes || o.causes.includes(ev.cause),
            // ==== C ここまで ====

            // ==== D: 文字・コマンド（kev-text） ここから ====
            // ==== D ここまで ====

            // ==== E: 作業台・取引・寝る・落とす（kev-work） ここから ====
            // ==== E ここまで ====
        };
        // ==== B: 容器・ホッパー（kev-cont） ここから ====
        // Rust の JSON → イベント（src/script/kevents_cont.rs）。ブロックは typeId、モブは typeId を containerType に
        const kcDim = (b, e, p) => b?.dimension ?? e?.dimension ?? p?.dimension;
        const kcOpen = (a) => { const b = B_(a.block), e = E_(a.e), p = pl(a); return { player: p, block: b, entity: e, dimension: kcDim(b, e, p), containerType: a.block?.t ?? a.e?.t ?? e?.typeId }; };
        const kcSlot = (x) => ({ type: x?.t ?? "none", slot: x?.s ?? undefined });
        const kcMove = (a) => {
            const b = B_(a.block), e = E_(a.e), p = pl(a);
            return { player: p, itemStack: I_(a.item), amount: a.n, from: kcSlot(a.from), to: kcSlot(a.to), block: b, entity: e, dimension: kcDim(b, e, p), containerType: a.block?.t ?? (e ? e.typeId : undefined) };
        };
        const kcAt = (x) => ({ type: x?.k ?? "none", block: B_(x?.b), entity: E_(x?.e), slot: x?.s ?? undefined });
        // toBlockTypes の * は「何文字でも」（Rust の kevents_cont.rs の glob と同じ）
        const globRe = new Map();
        const glob = (pat, s) => { let r = globRe.get(pat); if (!r) globRe.set(pat, (r = new RegExp("^" + String(pat).split("*").map((x) => x.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*") + "$"))); return r.test(s); };
        const hopTo = (o, ev) => { if (!o?.toBlockTypes) return true; if (ev.to?.type !== "block" || !ev.to.block) return false; const t = ev.to.block.typeId; return o.toBlockTypes.some((p) => glob(p, t)); };
        const kcHop = (a) => { const b = B_(a.block); return { block: b, dimension: b?.dimension, itemStack: I_(a.item), from: kcAt(a.from), to: kcAt(a.to), regionIds: a.regions ?? [] }; };
        const kcType = (ev, o) => !o?.containerTypes || o.containerTypes.includes(ev.containerType);
        const kcTouch = (ev) => ["container", "ui"].includes(ev.from.type) || ["container", "ui"].includes(ev.to.type);
        // ==== B ここまで ====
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
        // ==== B: 容器・ホッパー（kev-cont） ここから ====
        // hopperItemMove の regionIds（全部の購読の和。どれか 1 つでも指定が無ければ全部）と containerItemMove の includePlayerInventory を Rust へ
        {
            const keys = ["KaroAfterEvents.hopperItemMove", "KaroBeforeEvents.hopperItemMove", "KaroAfterEvents.containerItemMove", "KaroBeforeEvents.containerItemMove"];
            const push = () => {
                const hs = [...KA.hopperItemMove._subs, ...KB.hopperItemMove._subs];
                const ms = [...KA.containerItemMove._subs, ...KB.containerItemMove._subs];
                const all = hs.length === 0 || hs.some((s) => !s.opts?.regionIds);
                const allTo = hs.length === 0 || hs.some((s) => !s.opts?.toBlockTypes);
                N.k_cont_opts(JSON.stringify({
                    hopperRegionIds: all ? null : [...new Set(hs.flatMap((s) => [...s.opts.regionIds].map(String)))],
                    hopperToBlockTypes: allTo ? null : [...new Set(hs.flatMap((s) => [...s.opts.toBlockTypes].map(String)))],
                    includePlayerInventory: ms.some((s) => !!s.opts?.includePlayerInventory),
                }));
            };
            const sub1 = Signal.prototype.subscribe, unsub1 = Signal.prototype.unsubscribe;
            Signal.prototype.subscribe = function (cb, opts) { const r = sub1.call(this, cb, opts); if (keys.includes(this._key)) push(); return r; };
            Signal.prototype.unsubscribe = function (cb) { const r = unsub1.call(this, cb); if (keys.includes(this._key)) push(); return r; };
        }
        // ==== B ここまで ====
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
        // ---- 能力の印（karo.abilities）: 権限の無い所で実機が先に予測しないように UpdateAbilities の印を外す ----
        // set(player, { build, mine, doors, containers, attackPlayers, attackMobs }) の false が外す印（書かない・true は外さない）。
        // ゲームモード・op の値から外すだけ（外すのをやめれば元の値）。サーバー側の判定（壊す・置く・扉・入れ物・殴る）も断る
        const AB = Object.freeze({ build: 1, mine: 2, doors: 4, containers: 8, attackPlayers: 16, attackMobs: 32 });
        const abPid = (p) => { if (!(p instanceof Player)) throw new TypeError("karo.abilities: player は Player"); return p.id; };
        const abilities = Object.freeze({
            set(player, o) {
                let deny = 0;
                for (const [k, bit] of Object.entries(AB)) if (o?.[k] === false) deny |= bit;
                return N.k_abil_set(abPid(player), deny) ?? false;
            },
            reset(player) { return N.k_abil_set(abPid(player), 0) ?? false; },
            // 今の印（外していれば false）。いなければ undefined
            get(player) {
                const d = N.k_abil_get(abPid(player));
                if (d < 0) return undefined;
                const r = {};
                for (const [k, bit] of Object.entries(AB)) r[k] = (d & bit) === 0;
                return r;
            },
        });
        // ---- コマンドの補完（karo.commands）: 独自コマンドの候補と一覧を、登録のあとで・人ごとに変える（見た目だけ） ----
        // 候補を変えられるのは registerEnum で登録した列挙。打てる値は変わらない（BDS と同じく知らない値も通る）ので、受けた側で必ず確かめる
        const cmdPid = (p) => { if (!(p instanceof Player)) throw new TypeError("karo.commands: player は Player"); return p.id; };
        const cmdVals = (vs) => {
            if (vs === null || vs === undefined || typeof vs === "string" || typeof vs[Symbol.iterator] !== "function") throw new TypeError("karo.commands: 候補は文字列の並び");
            const out = new Set();
            for (const v of vs) {
                const t = String(v);
                if (t === "" || t.length > 128) continue; // 空・長すぎる値は出さない
                out.add(t); // 同じ値は 1 つに
                if (out.size > 4096) throw new RangeError("karo.commands: 候補は 4096 個まで");
            }
            return [...out];
        };
        const cmdRes = (r, what) => { if (r === -2) throw new TypeError(`karo.commands: 登録していない${what}`); return r === 1; };
        const karoCommands = Object.freeze({
            // その人だけの候補。変えて送ったら true（同じ・その人がいなければ false）。入り直すと消える
            setEnum(player, name, values) { return cmdRes(N.k_cmd_enum(cmdPid(player), String(name), cmdVals(values)), `列挙 ${name}`); },
            // 全員と同じ候補へ戻す
            resetEnum(player, name) { return cmdRes(N.k_cmd_enum(cmdPid(player), String(name), undefined), `列挙 ${name}`); },
            // 全員の候補（あとから入る人にも。setEnum した人はその人だけの候補のまま）
            setEnumForAll(name, values) { return cmdRes(N.k_cmd_enum_all(String(name), cmdVals(values)), `列挙 ${name}`); },
            // その人の一覧に出さない独自コマンド（名前空間つき）を入れ替える。[] で全部出す
            setHidden(player, names) { return cmdRes(N.k_cmd_hidden(cmdPid(player), cmdVals(names).map((n) => n.toLowerCase())), "コマンド"); },
        });
        // ==== F: 地図（jfx） ここから ====
        // ---- 地図（karo.maps）: 写せない印（マップアートを守る）。地図は番号か描いた地図の ItemStack ----
        const mapIdOf = (m) => {
            if (typeof m === "number" && Number.isFinite(m)) return Math.trunc(m);
            if (m instanceof ItemStack) { const id = N.k_map_item(m._to()); if (id === null || id === undefined) throw new TypeError("karo.maps: 描いた地図（番号の付いた filled_map）ではない"); return id; }
            throw new TypeError("karo.maps: 地図は番号か ItemStack");
        };
        const ownerOf = (o) => (o === undefined || o === null ? undefined : typeof o === "string" ? o : typeof o?.id === "string" ? o.id : (() => { throw new TypeError("karo.maps: owner は Player か Player.id"); })());
        const maps = Object.freeze({
            // 写せない印を付ける（locked = true）・外す（false）。{ owner: Player } で持ち主だけ写せる。地図が無ければ false。
            // 付けるとき server.properties の karo-map-copy-lock=true（既定 false）なら地図を固定する（描き直して同じ絵を写されない）
            setCopyLocked(map, locked, options) { return N.k_map_set(mapIdOf(map), !!locked, ownerOf(options?.owner) ?? null); },
            isCopyLocked(map) { const r = N.k_map_get(mapIdOf(map)); return !!r?.[0]; },
            // 持ち主の Player.id（無ければ undefined）
            getCopyOwner(map) { const r = N.k_map_get(mapIdOf(map)); return r?.[1] ?? undefined; },
            // 描いた地図の ItemStack の番号（地図でなければ undefined）
            getMapId(itemStack) { return itemStack instanceof ItemStack ? (N.k_map_item(itemStack._to()) ?? undefined) : undefined; },
        });
        // ==== F ここまで ====
        g.karo = Object.freeze({
            isKaro: true,
            version: 1,
            // karo.display の返事のイベント（99-karo-display.js）も karo.afterEvents に入れる
            afterEvents: Object.freeze({ ...KA, ...(g.__karo_display_ev ?? {}) }),
            beforeEvents: Object.freeze(KB),
            regions,
            nearby,
            abilities,
            commands: karoCommands,
            // その人にだけ見せる表示（99-karo-display.js・src/script/kdisplay.rs）
            display: g.__karo_display,
            // ==== F: 地図（jfx） ここから ====
            maps,
            // ==== F ここまで ====
            // playerInput の pressed・released に入る名前（InputData の印。Java は届く分だけ）
            inputButtons: Object.freeze([...INPUTS]),
        });
        delete g.__karo_display;
        delete g.__karo_display_ev;
    }
