// ScriptAPI の JS 側の一部（99-hooks.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // ---- Rust から呼ぶ ----
    // 1 tick 進める（予定・ジョブ）。ジョブは残り時間（ms）まで。
    g.__karo_tick = function (tick, jobBudgetMs) {
        currentTick = tick;
        const due = () => {
            for (const [id, r] of runs) {
                if (r.at > tick) continue;
                if (r.every) r.at = tick + r.every; else runs.delete(id);
                try {
                    const x = r.fn();
                    if (x && typeof x.then === "function") x.then(undefined, (e) => console.error("[system.run]", e));
                } catch (e) { console.error("[system.run]", e); }
            }
        };
        due();
        if (jobs.size) {
            // 仕事は 1 歩ずつ順に回す（BDS 1.26.70.3: 待っているだけの仕事があっても、ほかの仕事は同じ tick に進む。
            // 前は 1 つめが持ち時間を使い切り、2 つめ以降が 1 歩も進まなかった）。止まった所の次から、次の tick に続ける
            const until = Date.now() + jobBudgetMs, n0 = nextRunId;
            // 仕事の中で始めた仕事は次の tick から（BDS 1.26.70.3）
            const now = new Set(jobs.keys());
            inJob = true;
            out: while (now.size) {
                for (const id of now) if (!jobs.has(id)) now.delete(id); // clearJob で消された
                for (const id of [...jobs.keys()].filter((i) => now.has(i))) {
                    const gen = jobs.get(id);
                    if (!gen) { now.delete(id); continue; }
                    let over;
                    try {
                        // 1 つだけなら続けて回す
                        do { if (gen.next().done) { jobs.delete(id); now.delete(id); break; } } while (!(over = Date.now() >= until) && now.size === 1);
                    } catch (e) { jobs.delete(id); now.delete(id); console.error("[system.runJob]", e); }
                    if (over || Date.now() >= until) {
                        if (jobs.size > 1 && jobs.delete(id)) jobs.set(id, gen);
                        break out;
                    }
                }
            }
            inJob = false;
            // 仕事の中の system.run・runTimeout(0)・runInterval(0) は同じ tick に動く（BDS 1.26.70.3）
            if (nextRunId !== n0) due();
        }
        return runs.size + jobs.size;
    };
    // 出来事（名前, JSON）
    g.__karo_emit = function (name, json) {
        if (name.startsWith("player")) playersCache = null;
        const a = JSON.parse(json);
        const W = world._after, WB = world._before, SA = system._after, SB = system._before;
        switch (name) {
            case "startup": {
                const ev = { customCommandRegistry: new CustomCommandRegistry(), blockComponentRegistry: regStub("block"), itemComponentRegistry: regStub("item"), dimensionRegistry: {} }; // 63-world1.js が DimensionRegistry に差し替える
                SB.startup._fire(ev);
                return componentRegs.length;
            }
            case "worldLoad": W.worldLoad._fire({}); return 0;
            case "playerJoin": W.playerJoin._fire({ playerId: a.id, playerName: a.name }); return 0;
            case "playerSpawn": W.playerSpawn._fire({ player: playerOf(a.id), initialSpawn: !!a.initial }); return 0;
            case "playerLeaveBefore": WB.playerLeave._fire({ player: playerOf(a.id) }); return 0;
            case "playerLeave": {
                W.playerLeave._fire({ playerId: a.id, playerName: a.name });
                entCache.delete(a.id); ENT_PROPS.delete(a.id);
                for (const [fid, f] of pendingForms) if (f.player === a.id) { pendingForms.delete(fid); f.rej(Object.assign(new KaroError("Player quit"), { reason: "PlayerQuit" })); }
                return 0;
            }
            case "chatSend": {
                const ev = { message: a.message, sender: playerOf(a.id), targets: undefined, cancel: false };
                WB.chatSend._fire(ev);
                if (!ev.cancel) W.chatSend._fire({ message: ev.message, sender: ev.sender, targets: undefined });
                return ev.cancel ? 1 : 0;
            }
            case "scriptEvent": {
                const src = a.source ? entityOf(a.source, "player") : undefined;
                SA.scriptEventReceive._fire({ id: a.id, message: a.message, sourceEntity: src, initiator: src, sourceType: src ? "Entity" : "Server" },
                    (o) => !o?.namespaces || o.namespaces.includes(a.id.split(":")[0]));
                return 0;
            }
            case "shutdown": SB.shutdown._fire({}); return 0;
        }
        // server-net の packetReceive（読むだけ。monitoredPacketIds・ignoredPacketIds で絞る）
        if (name === "NetworkBeforeEvents.packetReceive") {
            const sig = NET_BEFORE.packetReceive;
            if (!sig._subs.length) return 0;
            const ev = new PacketReceivedBeforeEvent(a.pid, a.size, pl(a));
            sig._fire(ev, (o) => (!o?.monitoredPacketIds || o.monitoredPacketIds.includes(ev.packetId)) && !(o?.ignoredPacketIds ?? []).includes(ev.packetId));
            return 0;
        }
        // A イベントの after（src/script/events.rs が積んだもの。名前は "WorldAfterEvents.entityDie" の形）
        const mk = A_EVENTS[name];
        if (mk) {
            const sig = W[name.slice(17)];
            if (name === "WorldAfterEvents.entityRemove") { const e = entCache.get(a.id); if (e) e._gone = true; }
            if (sig && sig._subs.length) { const ev = mk(a); sig._fire(ev, A_FILTERS[name]?.(ev)); }
            if (name === "WorldAfterEvents.entityRemove") { entCache.delete(a.id); ENT_PROPS.delete(a.id); }
        }
        return 0;
    };

    // ---- A イベント（src/script/events.rs）----
    // 物の書き方: 実体 {id, p:1=プレイヤー, t, l, d, n}（t があれば写し。消えた後も種類・位置を読める）・ブロック {d, p, t, s}・持ち物（ItemStack._from の形）
    const E_ = (d) => {
        if (!d || !d.id) return undefined;
        const e = entityOf(d.id, d.p ? "player" : "entity");
        if (d.t) e._snap = d;
        return e;
    };
    const B_ = (b) => (b ? new Block(dims[b.d] ?? dims[0], b.p[0], b.p[1], b.p[2], b.r) : undefined);
    const P_ = (b) => (b ? permOf(b.r) : undefined);
    const I_ = (j) => (j ? ItemStack._from(j) : undefined);
    const FACES = ["Down", "Up", "North", "South", "West", "East"];
    const MODES = ["Survival", "Creative", "Adventure", "Spectator", "Spectator", "Creative", "Spectator"];
    const INPUT_MODES = { 1: "KeyboardAndMouse", 2: "Touch", 3: "Gamepad", 4: "MotionController" };
    const dmgSrc = (a) => ({ cause: a.cause ?? "none", damagingEntity: E_(a.by), damagingProjectile: E_(a.proj) });
    const effectOf = (id, amp, dur) => ({ typeId: id, amplifier: amp, duration: dur, displayName: id, isValid: true });
    const pl = (a) => E_(a.player);
    const blockEv = (a) => { const b = B_(a.block); return { player: pl(a), block: b, dimension: b?.dimension }; };
    const A_EVENTS = {
        "WorldAfterEvents.entityDie": (a) => ({ deadEntity: E_(a.dead), damageSource: dmgSrc(a) }),
        "WorldAfterEvents.entityHurt": (a) => ({ hurtEntity: E_(a.hurt), damage: a.damage, damageSource: dmgSrc(a) }),
        "WorldBeforeEvents.entityHurt": (a) => ({ hurtEntity: E_(a.hurt), damage: a.damage, damageSource: dmgSrc(a) }),
        "WorldAfterEvents.entityHitEntity": (a) => ({ damagingEntity: E_(a.by), hitEntity: E_(a.hit) }),
        "WorldAfterEvents.itemUse": (a) => ({ source: pl(a), itemStack: I_(a.item) }),
        "WorldBeforeEvents.itemUse": (a) => ({ source: pl(a), itemStack: I_(a.item) }),
        "WorldAfterEvents.itemCompleteUse": (a) => ({ source: pl(a), itemStack: I_(a.item), useDuration: a.dur }),
        "WorldAfterEvents.itemStartUse": (a) => ({ source: pl(a), itemStack: I_(a.item), useDuration: a.dur }),
        "WorldAfterEvents.itemReleaseUse": (a) => ({ source: pl(a), itemStack: I_(a.item), useDuration: a.dur }),
        "WorldAfterEvents.playerInteractWithBlock": (a) => ({ player: pl(a), block: B_(a.block), blockFace: FACES[a.face] ?? "Up", faceLocation: v3(a.fl), isFirstEvent: a.first ?? true, itemStack: I_(a.item), beforeItemStack: I_(a.before) }),
        "WorldBeforeEvents.playerInteractWithBlock": (a) => ({ player: pl(a), block: B_(a.block), blockFace: FACES[a.face] ?? "Up", faceLocation: v3(a.fl), isFirstEvent: a.first ?? true, itemStack: I_(a.item) }),
        "WorldAfterEvents.playerInteractWithEntity": (a) => ({ player: pl(a), target: E_(a.target), itemStack: I_(a.item), beforeItemStack: I_(a.before) }),
        "WorldBeforeEvents.playerInteractWithEntity": (a) => ({ player: pl(a), target: E_(a.target), itemStack: I_(a.item) }),
        "WorldBeforeEvents.playerItemAttackEntity": (a) => ({ player: pl(a), target: E_(a.target), itemStack: I_(a.item), aimDirection: v3(a.aim) }),
        "WorldAfterEvents.playerBreakBlock": (a) => ({ ...blockEv(a), brokenBlockPermutation: P_(a.old), itemStackBeforeBreak: I_(a.before), itemStackAfterBreak: I_(a.after) }),
        "WorldBeforeEvents.playerBreakBlock": (a) => ({ ...blockEv(a), itemStack: I_(a.item) }),
        "WorldAfterEvents.playerPlaceBlock": (a) => blockEv(a),
        "WorldBeforeEvents.playerPlaceBlock": (a) => ({ ...blockEv(a), face: FACES[a.face] ?? "Up", faceLocation: v3(a.fl), permutationToPlace: P_(a.perm) }),
        "WorldAfterEvents.entitySpawn": (a) => ({ entity: E_(a.e), cause: a.cause }),
        "WorldAfterEvents.entityLoad": (a) => ({ entity: E_(a.e) }),
        "WorldAfterEvents.entityRemove": (a) => ({ removedEntityId: a.id, typeId: a.t }),
        "WorldBeforeEvents.entityRemove": (a) => ({ removedEntity: E_(a.e) }),
        "WorldAfterEvents.playerDimensionChange": (a) => ({ player: pl(a), fromDimension: dims[a.from], toDimension: dims[a.to], fromLocation: v3(a.fl), toLocation: v3(a.tl) }),
        "WorldAfterEvents.effectAdd": (a) => ({ entity: E_(a.e), effect: effectOf(a.id, a.amp, a.dur) }),
        "WorldBeforeEvents.explosion": (a) => explosionEv(a),
        "WorldAfterEvents.explosion": (a) => explosionEv(a),
        "WorldAfterEvents.playerHotbarSelectedSlotChange": (a) => ({ player: pl(a), previousSlotSelected: a.prev, newSlotSelected: a.now, itemStack: I_(a.item) }),
        "WorldAfterEvents.playerSwingStart": (a) => ({ player: pl(a), swingSource: a.src, heldItemStack: I_(a.item) }),
        "WorldAfterEvents.playerButtonInput": (a) => ({ player: pl(a), button: a.button, newButtonState: a.state }),
        "WorldAfterEvents.playerGameModeChange": (a) => ({ player: pl(a), fromGameMode: MODES[a.from] ?? "Survival", toGameMode: MODES[a.to] ?? "Survival" }),
        "WorldAfterEvents.buttonPush": (a) => { const b = B_(a.block); return { source: E_(a.source), block: b, dimension: b?.dimension }; },
        "WorldAfterEvents.leverAction": (a) => ({ ...blockEv(a), isPowered: !!a.on }),
        "WorldAfterEvents.pressurePlatePush": (a) => { const b = B_(a.block); return { source: E_(a.source), block: b, dimension: b?.dimension, previousRedstonePower: a.prev, redstonePower: a.power }; },
        "WorldAfterEvents.entityHitBlock": (a) => ({ damagingEntity: E_(a.by), hitBlock: B_(a.block), hitBlockPermutation: P_(a.block), blockFace: FACES[a.face] ?? "Up" }),
        "WorldAfterEvents.projectileHitEntity": (a) => {
            const hit = { entity: E_(a.hit) };
            return { projectile: E_(a.proj), source: E_(a.src), dimension: dims[a.d] ?? dims[0], location: v3(a.l), hitVector: v3(a.v), getEntityHit: () => hit };
        },
        "WorldAfterEvents.projectileHitBlock": (a) => {
            const b = B_(a.block);
            const p = a.block?.p ?? [0, 0, 0];
            const hit = { block: b, face: FACES[a.face] ?? "Up", faceLocation: a.l ? { x: a.l[0] - p[0], y: a.l[1] - p[1], z: a.l[2] - p[2] } : { x: 0.5, y: 0.5, z: 0.5 } };
            return { projectile: E_(a.proj), source: E_(a.src), dimension: dims[a.d] ?? dims[0], location: v3(a.l), hitVector: v3(a.v), getBlockHit: () => hit };
        },
        "WorldBeforeEvents.entityItemPickup": (a) => ({ entity: E_(a.e), item: E_(a.item) }),
        "WorldAfterEvents.entityItemPickup": (a) => ({ entity: E_(a.e), items: (a.items ?? []).map(I_).filter(Boolean) }),
        "WorldAfterEvents.entityItemDrop": (a) => ({ entity: E_(a.e), items: (a.items ?? []).map(E_).filter(Boolean) }),
        "WorldAfterEvents.playerInventoryItemChange": (a) => ({ player: pl(a), slot: a.slot, inventoryType: a.type, beforeItemStack: I_(a.before), itemStack: I_(a.item), _q: !!a.q }),
        "WorldAfterEvents.playerCraftRecipe": (a) => ({ player: pl(a), itemStack: I_(a.item), block: B_(a.block) }),
        "WorldAfterEvents.entityTamed": (a) => ({ entity: E_(a.e), tamingEntity: E_(a.by) }),
        "WorldBeforeEvents.entityTamed": (a) => ({ entity: E_(a.e), tamingEntity: E_(a.by) }),
        "WorldAfterEvents.entityStartSneaking": (a) => ({ entity: E_(a.e) }),
        "WorldAfterEvents.entityStopSneaking": (a) => ({ entity: E_(a.e) }),
        "WorldAfterEvents.playerStartBreakingBlock": (a) => ({ player: pl(a), block: B_(a.block), blockPermutation: P_(a.block), face: FACES[a.face] ?? "Up", heldItemStack: I_(a.item), dimension: B_(a.block)?.dimension }),
        "WorldAfterEvents.playerCancelBreakingBlock": (a) => ({ player: pl(a), block: B_(a.block), blockPermutation: P_(a.block), face: FACES[a.face] ?? "Up", heldItemStack: I_(a.item), breakProgress: a.progress, dimension: B_(a.block)?.dimension }),
        "WorldAfterEvents.blockContainerOpened": (a) => { const b = B_(a.block); return { block: b, dimension: b?.dimension, openSource: { entity: pl(a) } }; },
        "WorldAfterEvents.blockContainerClosed": (a) => { const b = B_(a.block); return { block: b, dimension: b?.dimension, closeSource: { entity: pl(a) } }; },
        "WorldAfterEvents.itemStopUse": (a) => ({ source: pl(a), itemStack: I_(a.item), useDuration: a.dur }),
        "WorldAfterEvents.playerCursorItemGrab": (a) => ({ player: pl(a), item: I_(a.item), itemStack: I_(a.item) }),
        "WorldAfterEvents.playerCursorItemRelease": (a) => ({ player: pl(a), item: I_(a.item), itemStack: I_(a.item) }),
        "WorldAfterEvents.playerEmote": (a) => ({ player: pl(a), personaPieceId: a.piece }),
        "WorldAfterEvents.dataDrivenEntityTrigger": (a) => { const m = [{ addedComponentGroups: a.add ?? [], removedComponentGroups: a.rm ?? [], triggers: [] }]; return { entity: E_(a.e), eventId: a.id, getModifiers: () => m.map((x) => ({ ...x })) }; },
        "WorldAfterEvents.entityContainerOpened": (a) => ({ entity: E_(a.e), openSource: { entity: pl(a) } }),
        "WorldAfterEvents.entityContainerClosed": (a) => ({ entity: E_(a.e), closeSource: { entity: pl(a) } }),
        "WorldAfterEvents.entityHeal": (a) => ({ healedEntity: E_(a.e), healing: a.heal, healSource: new EntityHealSource(a.cause) }),
        "WorldBeforeEvents.entityHeal": (a) => ({ healedEntity: E_(a.e), healing: a.heal, healSource: new EntityHealSource(a.cause) }),
        "WorldAfterEvents.entityHealthChanged": (a) => ({ entity: E_(a.e), oldValue: a.old, newValue: a.new }),
        "WorldAfterEvents.itemStartUseOn": (a) => ({ source: pl(a), block: B_(a.block), blockFace: FACES[a.face] ?? "Up", itemStack: I_(a.item) }),
        "WorldAfterEvents.itemStopUseOn": (a) => ({ source: pl(a), block: B_(a.block), itemStack: I_(a.item) }),
        "WorldAfterEvents.playerInputModeChange": (a) => ({ player: pl(a), previousInputModeUsed: INPUT_MODES[a.prev] ?? "KeyboardAndMouse", newInputModeUsed: INPUT_MODES[a.now] ?? "KeyboardAndMouse" }),
        "WorldAfterEvents.playerInputPermissionCategoryChange": (a) => ({ player: pl(a), category: a.cat, enabled: !!a.on }),
        "WorldAfterEvents.playerUseNameTag": (a) => ({ player: pl(a), entityNamed: E_(a.e), previousName: a.prev ?? undefined, newName: a.name ?? "" }),
        "WorldBeforeEvents.effectAdd": (a) => ({ entity: E_(a.e), effectType: a.id, duration: a.dur }),
        "WorldBeforeEvents.playerGameModeChange": (a) => ({ player: pl(a), fromGameMode: MODES[a.from] ?? "Survival", toGameMode: MODES[a.to] ?? "Survival" }),
    };
    // subscribe の 2 つ目（options）で絞るもの
    const A_FILTERS = {
        "WorldAfterEvents.playerInventoryItemChange": (ev) => (o) =>
            !(o?.ignoreQuantityChange && ev._q) && (!o?.allowedSlots || o.allowedSlots.includes(ev.slot)) && (!o?.inventoryType || o.inventoryType === ev.inventoryType),
    };
    function explosionEv(a) {
        const blocks = (a.blocks ?? []).map(B_);
        const ev = { dimension: dims[a.d] ?? dims[0], source: E_(a.source), getImpactedBlocks: () => blocks.slice() };
        ev.setImpactedBlocks = (bs) => { ev._blocks = bs.map((b) => ({ p: [b.x, b.y, b.z] })); };
        return ev;
    }
    // EMITTED にあるが、まだゲームの側から出していないもの（購読したら「未実装」に数える）
    const A_NOT_YET = new Set([]);
    // beforeEvents.playerItemAttackEntity は BDS 1.26.70 で無くなったが、KDS 独自のイベントとして残す（12/12 かろん「独自イベントとして戻して」）。
    // 攻撃の前に呼ばれ、cancel で止まる（Rust は players.rs の Attack → script/events.rs）
    if (!("playerItemAttackEntity" in world._before)) world._before.playerItemAttackEntity = new Signal("WorldBeforeEvents", "playerItemAttackEntity");
    // 購読を Rust へ知らせる（購読の無いイベントは Rust が JSON も作らない）
    {
        const sub0 = Signal.prototype.subscribe;
        Signal.prototype.subscribe = function (cb, opts) {
            // packetReceive は見張るパケットを決めたときだけ（全部は重いので受けない）
            if (this._key === "NetworkBeforeEvents.packetReceive") {
                const ids = opts?.monitoredPacketIds;
                // 絞らないときは全部（ignoredPacketIds は除く。重いのは使う側の選んだこと）
                const all = ids?.length ? ids : Object.values(enums[NET]?.PacketId ?? {}).filter((n) => !(opts?.ignoredPacketIds ?? []).includes(n));
                // 表（events.rs・host/world1.rs の PACKET_IDS）は 1.26.70 の PacketId を全部持つ。表に無い名前は PacketId ではないので見張らない（BDS も届かない）
                for (const id of all) N.net_watch(String(id));
            }
            const r = sub0.call(this, cb, opts);
            // 残すもの（12/13）: entityUpgrade（KDS は実体の版の上げ直しをしない）・soundCompleted（音の長さはクライアントの音の素材にしかない）・virtualContainer の 2 つ（窓は 26.70 の VirtualContainerOpen が要り、1.26.66 のクライアントは持たない）・worldClockOnRestart（BDS でも出た例が撮れていない）
            if (A_NOT_YET.has(this._key) && !this._warned2) { this._warned2 = true; missing("event:" + this._key); }
            N.ev_sub(this._key);
            return r;
        };
    }

    // before は BDS と同じく「読むだけ」で動かす。ゲームの側が借りたままなので、書く関数は例外（BDS の文言）、
    // 文字・タイトル・フォームは次の tick へ回す。読むだけの関数（RO_OK）はそのまま。
    let roDepth = 0;
    const roLater = [];
    // 表を読むだけの物を足したら、ここにも足す（block_defaults が漏れて、前イベントの中で最初に BlockPermutation.resolve を呼ぶと例外になり、
    // 段ボールを置けなかった 12/23）
    const RO_OK = new Set(["block_defaults", "block_props", "w1_us", "w1_prof", "bprof", "block", "inv_get", "item_info", "item_replaced", "item_bds", "item_legacy_over", "item_lk_addon", "item_lks", "potions_bds", "vars", "sb", "log", "http", "bes_cap", "dp_get", "dp_set", "dp_keys", "dp_bytes", "dp_clear", "script_event", "cmd_register",
        "players", "eget", "ef", "entities", "missing", "emitted", "time", "spawn", "ev_sub", "erid", "effects", "view_hit", "comp", "evel", "einfo", "brid", "cloaded", "perm", "query", "ematch", "perm_find", "block_all", "btop", "sign_get", "sign_info", "c_size", "c_get", "c_list", "c_empty", "item_all", "ench_defs", "carry_need", "carry_out", "eloc", "htag", "etags",
        // 飛び道具の撃った者（EntityProjectileComponent.owner）は読むだけ。BDS も before の中で読める。外していた間、ハンターの体力・盾・モンスターの処理が毎回例外で止まっていた（12/17）
        // carry_out（武器の getDynamicProperty("karo:carry")）も読むだけ。殴る前のイベントでアドオンが武器の印を読むと例外になっていた（12/23 ダンジョン3）
        "proj_owner"]);
    const RO_LATER = new Set(["msg", "title", "form", "close_forms"]);
    for (const k of Object.keys(N)) {
        const f = N[k];
        if (typeof f !== "function" || RO_OK.has(k)) continue;
        if (RO_LATER.has(k)) N[k] = function (...a) { if (roDepth > 0) { roLater.push(() => f(...a)); return undefined; } return f(...a); };
        else if (k === "tag") N[k] = function (id, op, t) { if (roDepth > 0 && op !== 0) throw new KaroError(`Native function [Entity::${op === 1 ? "addTag" : "removeTag"}] does not have required privileges.`); return f(id, op, t); };
        else N[k] = function (...a) { if (roDepth > 0) throw new KaroError(`Native function [${k}] does not have required privileges.`); return f(...a); };
    }
    {
        const tick0 = g.__karo_tick;
        g.__karo_tick = function (tick, budget) {
            if (roLater.length) for (const f of roLater.splice(0)) { try { f(); } catch (e) { console.error("[before の後回し]", e); } }
            // ロケーターバー（10-entity.js）: 1 秒ごとに死んだ実体の道しるべを外し、距離で絵を選び直す
            if (tick % 20 === 0 && allBars.size) for (const b of [...allBars]) { try { b._tick(); } catch (e) { console.error("[locatorBar]", e); } }
            // 1 分ごとに、もういないエンティティ（消えた矢・拾われた物など）の Entity を捨てる（覚えたままにしない）
            if (tick % 1200 === 600 && entCache.size > 0) {
                for (const [id, e] of entCache) if (!(e instanceof Player) && !N.eget(id, "valid")) { entCache.delete(id); ENT_PROPS.delete(id); }
            }
            return tick0(tick, budget);
        };
    }
    // before（名前, JSON）→ 変えたあとの JSON（購読が無ければ ""）。cancel・damage・爆発のブロックを返す
    // KARO_BEFORE_PROF=1（N.bprof() が true）: JSON.parse とイベントの組み立て / ハンドラ / 結果の JSON に分けて数える
    const BP = N.bprof && N.bprof() ? new Map() : null;
    const bpNow = N.w1_us;
    g.__karo_before = function (name, json) {
        // server-net の packetReceive（cancel でそのパケットを捨てる）
        if (name === "NetworkBeforeEvents.packetReceive") {
            const sig = NET_BEFORE.packetReceive;
            if (!sig._subs.length) return "";
            const a = JSON.parse(json);
            const ev = new PacketReceivedBeforeEvent(a.pid, a.size, pl(a));
            roDepth++;
            try { sig._fire(ev, (o) => (!o?.monitoredPacketIds || o.monitoredPacketIds.includes(ev.packetId)) && !(o?.ignoredPacketIds ?? []).includes(ev.packetId)); } finally { roDepth--; }
            return ev.cancel ? '{"cancel":true}' : "";
        }
        // server-net の packetSend（送る直前。cancel でそのパケットを送らない。Rust は host/world1.rs の pk_filter）
        if (name === "NetworkBeforeEvents.packetSend") {
            const sig = NET_BEFORE.packetSend;
            if (!sig._subs.length) return "";
            const a = JSON.parse(json);
            const ev = new PacketSendBeforeEvent(a.pid, a.size, (a.to ?? []).map((p) => E_(p)));
            roDepth++;
            try { sig._fire(ev, (o) => (!o?.monitoredPacketIds || o.monitoredPacketIds.includes(ev.packetId)) && !(o?.ignoredPacketIds ?? []).includes(ev.packetId)); } finally { roDepth--; }
            return ev.cancel ? '{"cancel":true}' : "";
        }
        const owner = name.slice(0, name.indexOf("."));
        const sig = (owner === "WorldBeforeEvents" ? world._before : world._after)[name.slice(owner.length + 1)];
        const mk = A_EVENTS[name];
        if (!sig || !sig._subs.length || !mk) return "";
        const t0 = BP ? bpNow() : 0;
        const a = JSON.parse(json);
        const ev = mk(a);
        ev.cancel = !!a.cancel;
        const t1 = BP ? bpNow() : 0;
        roDepth++;
        try { sig._fire(ev); } finally { roDepth--; }
        if (BP) {
            const t2 = bpNow();
            let s = BP.get(name);
            if (!s) BP.set(name, (s = { n: 0, mk: 0, fire: 0, max: 0 }));
            s.n++; s.mk += t1 - t0; s.fire += t2 - t1; s.max = Math.max(s.max, t2 - t1);
            if (s.n >= 200) {
                console.log(`before-prof(js): ${name} ${s.n}回・組み立て ${(s.mk / s.n / 1000).toFixed(3)} ms・ハンドラ ${(s.fire / s.n / 1000).toFixed(3)} ms（最大 ${(s.max / 1000).toFixed(1)}）・購読 ${sig._subs.length}`);
                s.n = s.mk = s.fire = s.max = 0;
            }
        }
        a.cancel = !!ev.cancel;
        if (typeof a.damage === "number" && typeof ev.damage === "number") a.damage = ev.damage;
        if (ev._blocks) a.blocks = ev._blocks;
        if (typeof a.heal === "number" && typeof ev.healing === "number") a.heal = ev.healing;
        if (typeof a.dur === "number" && typeof ev.duration === "number") a.dur = ev.duration | 0;
        if (name === "WorldBeforeEvents.playerGameModeChange") { const i = ["Survival", "Creative", "Adventure", "Spectator"].indexOf(ev.toGameMode); if (i >= 0 && ev.toGameMode !== MODES[a.to]) a.to = i === 3 ? 6 : i; }
        return JSON.stringify(a);
    };

    // BDS 1.26.70.3 は world と system の一部の名前が実体の欄（Object.keys(world) = afterEvents・beforeEvents・seed、system = isEditorWorld）
    {
        const own = (o, names) => { for (const n of names) { let P = Object.getPrototypeOf(o), d; while (P && !(d = Object.getOwnPropertyDescriptor(P, n))) P = Object.getPrototypeOf(P); if (d?.get) Object.defineProperty(o, n, { get: d.get, set: d.set, enumerable: true, configurable: true }); } };
        own(world, ["afterEvents", "beforeEvents", "seed"]);
        own(system, ["isEditorWorld"]);
    }
