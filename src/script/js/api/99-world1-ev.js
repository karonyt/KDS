// ScriptAPI の JS 側の一部（99-world1-ev.js、受け持ち 1 のイベント）。99-hooks.js の後ろ。A_EVENTS に足し、__karo_emit を包む。
// Rust 側: host/world1.rs の tick（gameRuleChange・weatherChange・tripWireTrip）、events.rs（爆発・飛び道具・感圧板・ピストン）。
    {
        const WN = ["minecraft:overworld", "minecraft:nether", "minecraft:the_end"];
        Object.assign(A_EVENTS, {
            "WorldAfterEvents.gameRuleChange": (a) => ({ rule: API[S].c.GameRules ? Object.keys(API[S].c.GameRules[1]).find((k) => k.toLowerCase() === String(a.rule).toLowerCase()) ?? a.rule : a.rule, value: a.value }),
            "WorldAfterEvents.weatherChange": (a) => ({ dimension: WN[a.d ?? 0], newWeather: a.now, previousWeather: a.prev }),
            // before は newWeather・duration を書き換えられる（a に書けば Rust へ戻る）
            "WorldBeforeEvents.weatherChange": (a) => ({
                get newWeather() { return a.now; }, set newWeather(v) { a.now = String(v); },
                get duration() { return a.dur; }, set duration(v) { a.dur = Math.floor(+v); },
                previousWeather: a.prev,
            }),
            "WorldAfterEvents.pistonActivate": (a) => { const b = B_(a.block); return { block: b, dimension: b?.dimension, isExpanding: !!a.ext, piston: b?.getComponent("minecraft:piston") }; },
            "WorldAfterEvents.pressurePlatePop": (a) => { const b = B_(a.block); return { block: b, dimension: b?.dimension, previousRedstonePower: a.prev, redstonePower: a.power }; },
            "WorldAfterEvents.messageReceive": (a) => ({ id: a.id, message: a.message, player: E_(a.player) }),
            "WorldAfterEvents.packSettingChange": (a) => ({ settingName: a.name, settingValue: a.value }),
            "WorldAfterEvents.tripWireTrip": (a) => { const b = B_(a.block); return { block: b, dimension: b?.dimension, isPowered: !!a.on, sources: (a.src ?? []).map(E_).filter(Boolean) }; },
        });
        const emit0 = g.__karo_emit;
        g.__karo_emit = function (name, json) {
            const W = world._after;
            // 爆発: 壊れたブロックごとの blockExplode → explosion の順（BDS 1.26.70.3）
            if (name === "WorldAfterEvents.explosion" && W.blockExplode._subs.length) {
                const a = JSON.parse(json);
                for (const bd of a.blocks ?? []) {
                    const b = B_(bd);
                    W.blockExplode._fire({ block: b, dimension: b?.dimension, explodedBlockPermutation: P_(bd), source: E_(a.source) });
                }
            }
            const r = emit0(name, json);
            // 的（target）に当たった飛び道具 → targetBlockHit（強さは真ん中からの近さ）
            if (name === "WorldAfterEvents.projectileHitBlock" && W.targetBlockHit._subs.length) {
                const a = JSON.parse(json);
                if (a.block?.t === "minecraft:target") {
                    const b = B_(a.block), p = a.block.p, l = a.l ?? [p[0] + 0.5, p[1] + 0.5, p[2] + 0.5];
                    const f = a.face ?? 1, ax = f < 2 ? [0, 2] : f < 4 ? [0, 1] : [1, 2];
                    const d = Math.max(...ax.map((i) => Math.abs(l[i] - p[i] - 0.5)));
                    const power = Math.max(1, Math.ceil(15 * (1 - d * 2)));
                    W.targetBlockHit._fire({ block: b, dimension: b?.dimension, hitVector: v3(a.v), previousRedstonePower: 0, redstonePower: power, source: E_(a.proj) });
                }
            }
            return r;
        };
        // 爆発・飛び道具は、blockExplode・targetBlockHit だけの購読でも Rust に出させる
        const sub0 = Signal.prototype.subscribe;
        Signal.prototype.subscribe = function (cb, opts) {
            if (this._key === "WorldAfterEvents.blockExplode") N.ev_sub("WorldAfterEvents.explosion");
            if (this._key === "WorldAfterEvents.targetBlockHit") N.ev_sub("WorldAfterEvents.projectileHitBlock");
            // packetSend は送る直前に before で届く（99-hooks.js）。表に無い名前は PacketId ではないので見張らない
            if (this._key === "NetworkBeforeEvents.packetSend") W1.R.w1_pk_watch((opts?.monitoredPacketIds ?? []).map(String));
            return sub0.call(this, cb, opts);
        };
    
        // ---- 独自ブロックのコンポーネントへ配る（45 の後ろの W1.bcFire） ----
        {
            const emit1 = g.__karo_emit;
            g.__karo_emit = function (name, json) {
                if (name === "karo:blockcomp") {
                    // その tick の分がまとめて来る。登録の無いパックは読まずに捨てる
                    if (!W1.bcBits) return 0;
                    for (const a of JSON.parse(json)) {
                        // onBreak の block は今そこにある物（空気）を見せる（BDS 1.26.70.3）
                        const b = B_(a.k === "onBreak" ? { ...a.block, r: undefined } : a.block);
                        if (b) W1.bcFire(P_(a.block), a.k, { block: b, dimension: b.dimension, entity: E_(a.e), fallDistance: a.fall,
                            powerLevel: a.pw, previousPowerLevel: a.prev, firstUpdate: a.first, previousPermutation: a.pp !== undefined ? P_({ r: a.pp }) : undefined,
                            previousBlock: a.pb !== undefined ? P_({ r: a.pb }) : undefined, brokenBlockPermutation: a.k === "onBreak" ? P_(a.block) : undefined,
                            getChanges: a.ch && (() => a.ch.map(([direction, o, n]) => ({ blockPermutation: P_({ r: n }), previousPermutation: P_({ r: o }), direction }))) });
                    }
                    return 0;
                }
                const r = emit1(name, json);
                if (!W1.bcAny()) return r;
                switch (name) {
                    case "WorldAfterEvents.playerInteractWithBlock": {
                        const a = JSON.parse(json), b = B_(a.block);
                        if (b) W1.bcFire(b.permutation, "onPlayerInteract", { block: b, dimension: b.dimension, player: E_(a.player), face: ["Down", "Up", "North", "South", "West", "East"][a.face] ?? "Up", faceLocation: v3(a.fl) });
                        break;
                    }
                    case "WorldAfterEvents.playerBreakBlock": {
                        const a = JSON.parse(json), b = B_(a.block), old = P_(a.old);
                        if (b) {
                            const ev = { block: b, dimension: b.dimension, brokenBlockPermutation: old, player: E_(a.player) };
                            W1.bcFire(old, "onPlayerBreak", ev);
                            W1.bcFire(old, "onBreak", { block: b, dimension: b.dimension, brokenBlockPermutation: old, entitySource: ev.player, blockDestructionSource: "Player" });
                        }
                        break;
                    }
                    case "WorldAfterEvents.explosion": {
                        const a = JSON.parse(json);
                        for (const bd of a.blocks ?? []) {
                            const b = B_(bd), old = P_(bd);
                            W1.bcFire(old, "onBreak", { block: b, dimension: b?.dimension, brokenBlockPermutation: old, entitySource: E_(a.source), blockDestructionSource: "Explosion" });
                        }
                        break;
                    }
                }
                return r;
            };
            const before1 = g.__karo_before;
            g.__karo_before = function (name, json) {
                // 時間切れで JS を止めたあと（Rust の world1::tick から）。止めても止めなくても、止めるのは JS の実行だけ
                if (name === "SystemBeforeEvents.watchdogTerminate") {
                    const ev = { cancel: false, terminateReason: JSON.parse(json).reason ?? "Hang" };
                    roDepth++;
                    try { system._before.watchdogTerminate._fire(ev); } finally { roDepth--; }
                    return JSON.stringify({ cancel: !!ev.cancel });
                }
                const r = before1(name, json);
                if (name !== "WorldBeforeEvents.playerPlaceBlock" || !W1.bcAny()) return r;
                const a = JSON.parse(r || json);
                const perm = P_(a.perm);
                const b = B_(a.block);
                if (!perm || !b) return r;
                const ev = { block: b, dimension: b.dimension, face: ["Down", "Up", "North", "South", "West", "East"][a.face] ?? "Up", permutationToPlace: perm, player: E_(a.player), cancel: !!a.cancel };
                roDepth++;
                try { W1.bcFire(perm, "beforeOnPlayerPlace", ev); } finally { roDepth--; }
                const np = ev.permutationToPlace;
                const swap = np !== perm && np && typeof np._r === "number" && np._r >= 0;
                if (!!ev.cancel === !!a.cancel && !swap) return r;
                a.cancel = !!ev.cancel;
                if (swap) a.place = np._r;
                return JSON.stringify(a);
            };
        }
    }
