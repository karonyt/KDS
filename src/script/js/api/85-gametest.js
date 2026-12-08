// ScriptAPI の JS 側の一部（85-gametest.js、@minecraft/server-gametest。受け持ち 1）。mod.rs の JS_PARTS の順に 1 つの関数の中へつないで動かす。
// 試験の仕組み: register で登録し、/scriptevent gametest:run <クラス:名前>・gametest:runall [タグ]・gametest:list で動かす（BDS の /gametest の代わり）。
// 試験の場所は構造物（structureName。既定は「クラス:名前」）を、最初のプレイヤーの足もと（いなければ 0,100,0）から x に 32 ずつずらして置く。構造物が無ければ置かずに動かす。
// 結果は console に「gametest: 通った/落ちた …」と書き、setAfterBatchCallback を呼ぶ。SimulatedPlayer は host/sim1.rs の通信の無いプレイヤー（動きはこのファイルの tick）。
    {
        const GTE = enums[GT] ?? {};
        class GameTestError extends Error {
            constructor(type, msg, ctx) { super(msg); this.name = "GameTestError"; Object.defineProperty(this, "_t", { value: type }); Object.defineProperty(this, "_c", { value: ctx }); }
            get type() { return this._t; }
            get context() { return this._c; }
            get messageParameters() { return []; }
        }
        class GameTestCompletedError extends Error {
            constructor(reason) { super(`Test already completed (${reason})`); this.name = "GameTestCompletedError"; Object.defineProperty(this, "_r", { value: reason }); }
            get reason() { return this._r; }
        }
        class Tags {
            static get suiteAll() { return "suite:all"; }
            static get suiteDebug() { return "suite:debug"; }
            static get suiteDefault() { return "suite:default"; }
            static get suiteDisabled() { return "suite:disabled"; }
            static get suiteNextUpdate() { return "suite:nextupdate"; }
        }
        const tests = new Map(); // "クラス:名前" → 設定
        const batchCb = { before: new Map(), after: new Map() };
        class RegistrationBuilder {
            constructor(t) { Object.defineProperty(this, "_t", { value: t }); }
            batch(n) { this._t.batch = String(n); return this; }
            maxAttempts(n) { this._t.maxAttempts = n | 0; return this; }
            maxTicks(n) { this._t.maxTicks = n | 0; return this; }
            padding(n) { this._t.padding = n | 0; return this; }
            required(b) { this._t.required = !!b; return this; }
            requiredSuccessfulAttempts(n) { this._t.requiredOk = n | 0; return this; }
            rotateTest(b) { this._t.rotate = !!b; return this; }
            setupTicks(n) { this._t.setupTicks = n | 0; return this; }
            structureLocation(l, d) { this._t.structLoc = { ...l, d }; return this; }
            structureName(n) { this._t.structure = String(n); return this; }
            tag(t) { this._t.tags.push(String(t)); return this; }
        }
        function register(cls, name, fn, isAsync) {
            const id = `${cls}:${name}`;
            const t = { id, fn, isAsync: !!isAsync, batch: "batch_1", maxTicks: 100, setupTicks: 0, maxAttempts: 1, requiredOk: 1, tags: [], structure: id, padding: 0, required: true };
            tests.set(id, t);
            return new RegistrationBuilder(t);
        }
        // 試験の位置の並び（同時に動くものはずらす）
        let slot = 0;
        class Test {
            constructor(t, origin, dim) {
                this._t = t; this._o = origin; this._dim = dim; this._done = null; this._tick0 = currentTick; this._waits = []; this._finish = []; this._timers = [];
            }
            _check() { if (this._done) throw new GameTestCompletedError("Done"); }
            _end(ok, err) {
                if (this._done) return;
                this._done = ok ? "ok" : "ng";
                for (const id of this._timers) system.clearRun(id);
                for (const f of this._finish) { try { f(); } catch (e) { console.error(e); } }
                // 試験が終わったら、その試験の SimulatedPlayer を抜けさせる（BDS と同じ）
                for (const sp of this._sims ?? []) sp.disconnect();
                const ms = currentTick - this._tick0;
                if (ok) console.log(`gametest: 通った ${this._t.id}（${ms} tick）`);
                else console.warn(`gametest: 落ちた ${this._t.id}（${ms} tick）: ${err?.message ?? err}`);
                running.delete(this);
                results.push({ id: this._t.id, ok, msg: ok ? "" : String(err?.message ?? err) });
                if (!running.size) finishBatch();
            }
            _fail(type, msg) { throw new GameTestError(type, msg); }
            // ---- 位置 ----
            worldBlockLocation(l) { return { x: this._o.x + Math.floor(l.x), y: this._o.y + Math.floor(l.y), z: this._o.z + Math.floor(l.z) }; }
            worldLocation(l) { return { x: this._o.x + l.x, y: this._o.y + l.y, z: this._o.z + l.z }; }
            relativeBlockLocation(l) { return { x: Math.floor(l.x) - this._o.x, y: Math.floor(l.y) - this._o.y, z: Math.floor(l.z) - this._o.z }; }
            relativeLocation(l) { return { x: l.x - this._o.x, y: l.y - this._o.y, z: l.z - this._o.z }; }
            getTestDirection() { return "South"; }
            rotateDirection(d) { return d; }
            rotateVector(v) { return { ...v }; }
            getDimension() { return this._dim; }
            getBlock(l) { return this._dim.getBlock(this.worldBlockLocation(l)); }
            print(t) { console.log(`gametest: [${this._t.id}] ${t}`); }
            isCompleted() { return !!this._done; }
            isCleaningUp() { return false; }
            // ---- 終わらせる ----
            succeed() { this._check(); this._end(true); }
            fail(m) { this._check(); this._end(false, new GameTestError("Assert", m)); }
            succeedIf(cb) { try { cb(); this.succeed(); } catch (e) { if (!(e instanceof GameTestError)) throw e; } }
            failIf(cb) { try { cb(); } catch (e) { return; } this.fail("failIf: 条件が満たされた"); }
            succeedWhen(cb) { this._waits.push({ cb, then: () => this.succeed() }); }
            succeedOnTick(n) { this.runAtTickTime(n, () => this.succeed()); }
            succeedOnTickWhen(n, cb) { this.runAtTickTime(n, () => { try { cb(); this.succeed(); } catch (e) { this._end(false, e); } }); }
            succeedWhenBlockPresent(t, l, present = true) { this.succeedWhen(() => this.assertBlockPresent(t, l, present)); }
            succeedWhenEntityPresent(t, l, present = true) { this.succeedWhen(() => this.assertEntityPresent(t, l, 0, present)); }
            succeedWhenEntityHasComponent(t, comp, l, has = true) { this.succeedWhen(() => this.assertEntityHasComponent(t, comp, l, has)); }
            until(cb) { return new Promise((res) => this._waits.push({ cb, then: res })); }
            idle(n) { return new Promise((res) => this.runAfterDelay(n, res)); }
            runAfterDelay(n, cb) { this._timers.push(system.runTimeout(() => { if (!this._done) { try { cb(); } catch (e) { this._end(false, e); } } }, Math.max(1, n | 0))); }
            runAtTickTime(n, cb) { this.runAfterDelay(Math.max(1, (this._tick0 + (n | 0)) - currentTick), cb); }
            runOnFinish(cb) { this._finish.push(cb); }
            startSequence() { return new GameTestSequence(this); }
            // ---- 確かめる ----
            assert(c, m) { if (!c) this._fail("Assert", m); }
            assertBlockPresent(t, l, present = true) {
                const b = this.getBlock(l);
                const id = typeof t === "string" ? blockId(t) : t.id;
                if ((b?.typeId === id) !== present) this._fail("AssertAtPosition", `${present ? "Expected" : "Did not expect"} ${id} at ${JSON.stringify(l)}, found ${b?.typeId}`);
            }
            assertBlockState(l, cb) { const b = this.getBlock(l); if (!cb(b)) this._fail("AssertAtPosition", `Block state check failed at ${JSON.stringify(l)}`); }
            assertIsWaterlogged(l, w = true) { if (this.getBlock(l).isWaterlogged !== w) this._fail("AssertAtPosition", `Waterlogged was not ${w} at ${JSON.stringify(l)}`); }
            assertRedstonePower(l, p) { const v = this.getBlock(l).getRedstonePower(); if (v !== p) this._fail("AssertAtPosition", `Expected power ${p}, got ${v}`); }
            _entities(t, l, r) { const o = { type: blockId(t) }; if (l) { o.location = this.worldLocation({ x: l.x + 0.5, y: l.y, z: l.z + 0.5 }); o.maxDistance = r ?? 1; } return this._dim.getEntities(o); }
            assertEntityPresent(t, l, r = 0, present = true) { if ((this._entities(t, l, Math.max(r, 1)).length > 0) !== present) this._fail("AssertAtPosition", `${present ? "Expected" : "Did not expect"} ${t} at ${JSON.stringify(l)}`); }
            assertEntityPresentInArea(t, present = true) { if ((this._entities(t).filter((e) => this._inArea(e.location)).length > 0) !== present) this._fail("Assert", `${present ? "Expected" : "Did not expect"} ${t} in the test area`); }
            assertEntityInstancePresent(e, l, present = true) { const near = l ? this._entities(e.typeId, l).some((x) => x.id === e.id) : e.isValid; if (near !== present) this._fail("AssertAtPosition", `Entity ${e.id} presence was not ${present}`); }
            assertEntityInstancePresentInArea(e, present = true) { if ((e.isValid && this._inArea(e.location)) !== present) this._fail("Assert", `Entity ${e.id} presence in area was not ${present}`); }
            assertEntityHasComponent(t, comp, l, has = true) { const es = this._entities(t, l); if (!es.length) this._fail("AssertAtPosition", `No ${t} at ${JSON.stringify(l)}`); if (es.some((e) => e.hasComponent(comp)) !== has) this._fail("AssertAtPosition", `${t} component ${comp} was not ${has}`); }
            // 防具の場所: 0 頭・1 胴・2 脚・3 足（armorData は見ない）
            assertEntityHasArmor(t, slot, item, data, l, has = true) {
                const es = this._entities(t, l);
                if (!es.length) this._fail("AssertAtPosition", `No ${t} at ${JSON.stringify(l)}`);
                const want = blockId(item), sl = ["Head", "Chest", "Legs", "Feet"][slot] ?? "Head";
                const ok = es.some((e) => e.getComponent("minecraft:equippable")?.getEquipment(sl)?.typeId === want);
                if (ok !== has) this._fail("AssertAtPosition", `${t} armor ${want} in slot ${slot} was not ${has}`);
            }
            assertEntityState(l, t, cb) { const es = this._entities(t, l); if (!es.length || !cb(es[0])) this._fail("AssertAtPosition", `Entity state check failed for ${t}`); }
            assertEntityTouching(t, l, touching = true) { if ((this._entities(t, l, 0.5).length > 0) !== touching) this._fail("AssertAtPosition", `${t} touching was not ${touching}`); }
            assertItemEntityPresent(item, l, r = 1, present = true) { const es = this._entities("minecraft:item", l, r).filter((e) => e.getComponent("minecraft:item")?.itemStack?.typeId === (typeof item === "string" ? blockId(item) : item.typeId ?? item.id)); if ((es.length > 0) !== present) this._fail("AssertAtPosition", `Item ${item.typeId ?? item} presence was not ${present}`); }
            assertItemEntityCountIs(item, l, r, n) { const id = typeof item === "string" ? blockId(item) : item.typeId ?? item.id; const c = this._entities("minecraft:item", l, r).reduce((s, e) => { const it = e.getComponent("minecraft:item")?.itemStack; return s + (it?.typeId === id ? it.amount : 0); }, 0); if (c !== n) this._fail("AssertAtPosition", `Expected ${n} ${id}, found ${c}`); }
            assertContainerContains(item, l) { const c = this.getBlock(l)?.getComponent("minecraft:inventory")?.container; if (!c) this._fail("AssertAtPosition", "No container"); for (let i = 0; i < c.size; i++) { const it = c.getItem(i); if (it && it.typeId === item.typeId && it.amount >= item.amount) return; } this._fail("AssertAtPosition", `Container does not contain ${item.typeId}`); }
            assertContainerEmpty(l) { const c = this.getBlock(l)?.getComponent("minecraft:inventory")?.container; if (!c) this._fail("AssertAtPosition", "No container"); if (c.emptySlotsCount !== c.size) this._fail("AssertAtPosition", "Container is not empty"); }
            // 歩いて行けるか（足と頭が空いていて下に足場のある所を、1 段の上り・3 段までの下りでたどる。4096 か所まで）
            assertCanReachLocation(mob, l, can = true) {
                const to = this.worldBlockLocation(l), d = this._dim;
                const free = (x, y, z) => { const b = d.getBlock({ x, y, z }); return !b || b.isAir || b.isLiquid || !b.isSolid; };
                const stand = (x, y, z) => free(x, y, z) && free(x, y + 1, z) && !free(x, y - 1, z);
                const s = mob.location, start = [Math.floor(s.x), Math.floor(s.y), Math.floor(s.z)];
                const seen = new Set([start.join()]), q = [start];
                let ok = false;
                while (q.length && seen.size < 4096) {
                    const [x, y, z] = q.shift();
                    if (x === to.x && z === to.z && Math.abs(y - to.y) <= 1) { ok = true; break; }
                    for (const [dx, dz] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) {
                        for (const dy of [0, 1, -1, -2, -3]) {
                            const n = [x + dx, y + dy, z + dz];
                            if (dy === 1 && !free(x, y + 2, z)) continue;
                            if (!stand(...n)) continue;
                            const k = n.join();
                            if (!seen.has(k)) { seen.add(k); q.push(n); }
                            break;
                        }
                    }
                }
                if (ok !== can) this._fail("AssertAtPosition", `${mob.typeId} ${can ? "could not" : "could"} reach ${JSON.stringify(l)}`);
            }
            _inArea(p) { const s = this._size ?? { x: 16, y: 16, z: 16 }; return p.x >= this._o.x && p.y >= this._o.y && p.z >= this._o.z && p.x < this._o.x + s.x && p.y < this._o.y + s.y && p.z < this._o.z + s.z; }
            // ---- 変える ----
            setBlockType(t, l) { this._dim.setBlockType(this.worldBlockLocation(l), t); }
            setBlockPermutation(p, l) { this._dim.setBlockPermutation(this.worldBlockLocation(l), p); }
            destroyBlock(l, drop = false) { const w = this.worldBlockLocation(l); N.cmd("", this._dim._i, `setblock ${w.x} ${w.y} ${w.z} air ${drop ? "destroy" : "replace"}`); }
            setFluidContainer(l, type) { this.getBlock(l).getComponent("minecraft:fluid_container")?.setFluidType(type); }
            pressButton(l) { const b = this.getBlock(l); b.setPermutation(b.permutation.withState("button_pressed_bit", true)); this.runAfterDelay(20, () => b.setPermutation(b.permutation.withState("button_pressed_bit", false))); }
            pullLever(l) { const b = this.getBlock(l); b.setPermutation(b.permutation.withState("open_bit", !b.permutation.getState("open_bit"))); }
            pulseRedstone(l, d) { const b = this.getBlock(l), old = b.permutation; b.setType("minecraft:redstone_block"); this.runAfterDelay(d, () => b.setPermutation(old)); }
            spawn(t, l) { return this._dim.spawnEntity(t, this.worldLocation({ x: l.x + 0.5, y: l.y, z: l.z + 0.5 })); }
            spawnAtLocation(t, l) { return this._dim.spawnEntity(t, this.worldLocation(l)); }
            spawnWithoutBehaviors(t, l) { return this.spawn(t, l); }
            spawnWithoutBehaviorsAtLocation(t, l) { return this.spawnAtLocation(t, l); }
            spawnItem(it, l) { return this._dim.spawnItem(it, this.worldLocation(l)); }
            killAllEntities() { for (const e of this._dim.getEntities({ excludeTypes: ["minecraft:player"] })) if (this._inArea(e.location)) e.remove?.(); }
            walkTo(mob, l, s) { mob.teleport?.(this.worldLocation({ x: l.x + 0.5, y: l.y, z: l.z + 0.5 })); }
            walkToLocation(mob, l, s) { mob.teleport?.(this.worldLocation(l)); }
            setTntFuse(e, n) { if (!W1.R.w1_tnt_fuse(String(e.id), Math.floor(n))) this._fail("Assert", `${e.typeId} is not primed TNT`); }
            // 跳んだ回数を数え、n 回で通す（足が地面を離れて上へ動いたら 1 回）
            onPlayerJump(mob, n) {
                let c = 0, ground = true, lastY = mob.location.y;
                const h = system.runInterval(() => {
                    if (!mob.isValid) { system.clearRun(h); return; }
                    const y = mob.location.y;
                    if (ground && y > lastY + 0.05 && !mob.isOnGround) { c++; ground = false; if (c >= n) { system.clearRun(h); this.succeed(); } }
                    if (mob.isOnGround) ground = true;
                    lastY = y;
                }, 1);
            }
            // drip・grow_up・grow_down・grow_sideways・grow_stalagtite・grow_stalagmite
            triggerInternalBlockEvent(l, ev, p) {
                const b = this.getBlock(l), d = this._dim, at = b.location;
                const put = (q, t, st) => { const x = d.getBlock(q); if (x?.isAir) { x.setPermutation(BlockPermutation.resolve(t, st)); return true; } return false; };
                switch (String(ev).replace(/^minecraft:/, "")) {
                    case "grow_up": put({ x: at.x, y: at.y + 1, z: at.z }, b.typeId); break;
                    case "grow_down": put({ x: at.x, y: at.y - 1, z: at.z }, b.typeId); break;
                    case "grow_sideways": for (const [dx, dz] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) if (put({ x: at.x + dx, y: at.y, z: at.z + dz }, b.typeId)) break; break;
                    case "grow_stalagtite": { let y = at.y - 1; while (d.getBlock({ x: at.x, y, z: at.z })?.typeId === "minecraft:pointed_dripstone" && y > at.y - 16) y--; put({ x: at.x, y, z: at.z }, "minecraft:pointed_dripstone", { hanging: true }); break; }
                    case "grow_stalagmite": { let y = at.y - 1; while (d.getBlock({ x: at.x, y, z: at.z })?.isAir && y > at.y - 16) y--; put({ x: at.x, y: y + 1, z: at.z }, "minecraft:pointed_dripstone", { hanging: false }); break; }
                    case "drip": break;
                    default: this._fail("Assert", `Unknown block event ${ev}`);
                }
            }
            // 面の多いブロック（光る苔・スカルクの脈）を、ある面から向きの方へ 1 つ広げる
            spreadFromFaceTowardDirection(l, f, dir) {
                const BIT = { Down: 1, Up: 2, South: 4, West: 8, North: 16, East: 32 }, OFF = { Down: [0, -1, 0], Up: [0, 1, 0], South: [0, 0, 1], West: [-1, 0, 0], North: [0, 0, -1], East: [1, 0, 0] };
                const b = this.getBlock(l), bits = b.permutation.getState("multi_face_direction_bits");
                if (bits === undefined || !(bits & BIT[f])) this._fail("AssertAtPosition", `Block at ${JSON.stringify(l)} has no ${f} face`);
                const o = OFF[dir], t = this._dim.getBlock({ x: b.location.x + o[0], y: b.location.y + o[1], z: b.location.z + o[2] });
                if (!t) return;
                if (t.typeId === b.typeId) t.setPermutation(t.permutation.withState("multi_face_direction_bits", t.permutation.getState("multi_face_direction_bits") | BIT[f]));
                else if (t.isAir) t.setPermutation(BlockPermutation.resolve(b.typeId, { multi_face_direction_bits: BIT[f] }));
            }
            getFenceConnectivity(l) {
                const has = (d) => { const b = this.getBlock({ x: l.x + d[0], y: l.y, z: l.z + d[1] }); return !!b && (b.isSolid || /fence|wall|pane|bars/.test(b.typeId)); };
                return new FenceConnectivity({ east: has([1, 0]), west: has([-1, 0]), north: has([0, -1]), south: has([0, 1]) });
            }
            getSculkSpreader(l) { const b = this.getBlock(l); return b?.typeId === "minecraft:sculk_catalyst" ? new SculkSpreader(this._dim, b.location) : undefined; }
            spawnSimulatedPlayer(l, n = "Player", m = "Survival") { const sp = spawnSim(this._dim, this.worldLocation({ x: l.x + 0.5, y: l.y, z: l.z + 0.5 }), n, m, this); (this._sims ??= []).push(sp); return sp; }
            removeSimulatedPlayer(p) { p?.disconnect?.(); }
        }
        class FenceConnectivity {
            constructor(o) { Object.defineProperty(this, "_o", { value: o }); }
            get east() { return this._o.east; }
            get north() { return this._o.north; }
            get south() { return this._o.south; }
            get west() { return this._o.west; }
        }
        // 手順の並び（then… を順に。待つものは 1 tick ごとに確かめる）
        class GameTestSequence {
            constructor(t) { this._t = t; this._q = []; }
            _push(s) { this._q.push(s); if (this._q.length === 1) system.run(() => this._next()); return this; }
            _next() {
                const t = this._t;
                if (t._done || !this._q.length) return;
                const s = this._q[0];
                const done = () => { this._q.shift(); system.run(() => this._next()); };
                try {
                    if (s.k === "exec") { s.cb(); done(); }
                    else if (s.k === "after") system.runTimeout(() => { try { s.cb(); done(); } catch (e) { t._end(false, e); } }, Math.max(1, s.n));
                    else if (s.k === "idle") system.runTimeout(done, Math.max(1, s.n));
                    else if (s.k === "wait") { try { s.cb(); done(); } catch (e) { if (!(e instanceof GameTestError)) throw e; system.run(() => this._next()); } }
                    else if (s.k === "waitAfter") system.runTimeout(() => { s.k = "wait"; this._next(); }, Math.max(1, s.n));
                    else if (s.k === "for") { const end = currentTick + s.n; const step = () => { if (t._done) return; try { s.cb(); } catch (e) { return t._end(false, e); } if (currentTick >= end) done(); else system.run(step); }; step(); }
                    else if (s.k === "ok") t.succeed();
                    else if (s.k === "ng") t.fail(s.m);
                } catch (e) { t._end(false, e); }
            }
            thenExecute(cb) { return this._push({ k: "exec", cb }); }
            thenExecuteAfter(n, cb) { return this._push({ k: "after", n, cb }); }
            thenExecuteFor(n, cb) { return this._push({ k: "for", n, cb }); }
            thenIdle(n) { return this._push({ k: "idle", n }); }
            thenWait(cb) { return this._push({ k: "wait", cb }); }
            thenWaitAfter(n, cb) { return this._push({ k: "waitAfter", n, cb }); }
            thenSucceed() { this._push({ k: "ok" }); }
            thenFail(m) { this._push({ k: "ng", m }); }
        }
        class NavigationResult {
            constructor(full, path) { Object.defineProperty(this, "_f", { value: full }); Object.defineProperty(this, "_p", { value: path }); }
            get isFullPath() { return this._f; }
            getPath() { return this._p.map((p) => ({ ...p })); }
        }
        // ---- SimulatedPlayer（host/sim1.rs が通信の無いプレイヤーを入れる。動きはここで tick ごとに決める） ----
        // 位置は足もと。歩く速さ 0.2158/tick（BDS の歩き）× speed、走ると ×1.3。重力 0.08・空気抵抗 0.98、跳ぶ 0.42。
        // 1 段の段差は上る。座標は Test から出したものはその試験の中の位置、spawnSimulatedPlayer（関数）から出したものはワールドの位置。
        const sims = new Set();
        const MODE_N = { survival: 0, creative: 1, adventure: 2, spectator: 6 };
        const solidAt = (d, x, y, z) => { const b = d.getBlock({ x: Math.floor(x), y: Math.floor(y), z: Math.floor(z) }); return !!b && !b.isAir && !b.isLiquid && b.isSolid !== false; };
        const pathTo = (d, from, to) => {
            const free = (x, y, z) => !solidAt(d, x, y, z);
            const stand = (x, y, z) => free(x, y, z) && free(x, y + 1, z) && !free(x, y - 1, z);
            const s0 = [Math.floor(from.x), Math.floor(from.y), Math.floor(from.z)], t = [Math.floor(to.x), Math.floor(to.y), Math.floor(to.z)];
            const prev = new Map([[s0.join(), null]]), q = [s0];
            let best = s0, bestD = Infinity, hit = null;
            while (q.length && prev.size < 4096) {
                const c = q.shift();
                const dd = Math.abs(c[0] - t[0]) + Math.abs(c[1] - t[1]) + Math.abs(c[2] - t[2]);
                if (dd < bestD) { bestD = dd; best = c; }
                if (c[0] === t[0] && c[2] === t[2] && Math.abs(c[1] - t[1]) <= 1) { hit = c; break; }
                for (const [dx, dz] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) for (const dy of [0, 1, -1, -2, -3]) {
                    const n = [c[0] + dx, c[1] + dy, c[2] + dz];
                    if (dy === 1 && !free(c[0], c[1] + 2, c[2])) continue;
                    if (!stand(...n)) continue;
                    const k = n.join();
                    if (!prev.has(k)) { prev.set(k, c); q.push(n); }
                    break;
                }
            }
            const end = hit ?? best, path = [];
            for (let c = end; c; c = prev.get(c.join())) path.unshift({ x: c[0] + 0.5, y: c[1], z: c[2] + 0.5 });
            return new NavigationResult(!!hit, path);
        };
        class SimulatedPlayer extends Player {
            _init(t, d, l) {
                Object.defineProperty(this, "_s", { value: { t, d, p: { x: l.x, y: l.y, z: l.z }, vy: 0, yaw: 0, pitch: 0, ground: false, sprint: false, fly: false, glide: false, swim: false,
                    dir: null, to: null, path: [], speed: 1, look: null, lookKeep: false, gone: false, skin: undefined } });
                sims.add(this);
            }
            _loc(l) { return this._s.t ? this._s.t.worldBlockLocation(l) : { x: Math.floor(l.x), y: Math.floor(l.y), z: Math.floor(l.z) }; }
            _pos(l) { return this._s.t ? this._s.t.worldLocation(l) : { ...l }; }
            _act(op, arg = "") { return W1.R.w1_sim_act(this.id, op, String(arg)); }
            get headRotation() { return { x: this._s.pitch, y: this._s.yaw }; }
            get isSprinting() { return this._s.sprint; }
            set isSprinting(v) { this._s.sprint = !!v; }
            attack() {
                const s = this._s, p = s.p;
                const es = this.dimension.getEntities({ location: { x: p.x, y: p.y + 1, z: p.z }, maxDistance: 3.5, excludeTypes: [] }).filter((e) => e.id !== this.id);
                return es.length ? this.attackEntity(es[0]) : false;
            }
            attackEntity(e) { return !!e?.isValid && this._act("attack", e.id); }
            breakBlock(l) { const w = this._loc(l); return this._act("break", `${w.x},${w.y},${w.z}`); }
            chat(m) { this._act("chat", m); }
            disconnect() { if (this._s.gone) return; this._s.gone = true; sims.delete(this); this._act("disconnect"); }
            _inv() { return this.getComponent("minecraft:inventory")?.container; }
            dropSelectedItem() {
                const c = this._inv(), i = this.selectedSlotIndex, it = c?.getItem(i);
                if (!it) return false;
                c.setItem(i, undefined);
                const p = this._s.p, y = (this._s.yaw * Math.PI) / 180;
                this.dimension.spawnItem(it, { x: p.x - Math.sin(y) * 1.2, y: p.y + 1.3, z: p.z + Math.cos(y) * 1.2 });
                return true;
            }
            fly() { this._s.fly = true; this._s.vy = 0; }
            stopFlying() { this._s.fly = false; }
            glide() { if (this._s.ground) return false; this._s.glide = true; return true; }
            stopGliding() { this._s.glide = false; }
            swim() { this._s.swim = true; }
            stopSwimming() { this._s.swim = false; }
            giveItem(it, select = false) {
                const c = this._inv(); if (!c || !it) return false;
                const before = [];
                for (let i = 0; i < c.size; i++) before.push(c.getItem(i)?.amount ?? 0);
                const rest = c.addItem(it);
                if (rest && rest.amount === it.amount) return false;
                if (select) for (let i = 0; i < 9; i++) if ((c.getItem(i)?.amount ?? 0) !== before[i]) { this.selectedSlotIndex = i; break; }
                return true;
            }
            setItem(it, slot, select = false) { const c = this._inv(); if (!c) return false; c.setItem(slot, it); if (select && slot < 9) this.selectedSlotIndex = slot; return true; }
            // 開け閉めできるもの（レバー・ボタン・扉・トラップドア・柵の門）を切り替える
            interactWithBlock(l) {
                const b = this.dimension.getBlock(this._loc(l)); if (!b) return false;
                const pm = b.permutation, t = b.typeId;
                if (/lever$/.test(t)) { b.setPermutation(pm.withState("open_bit", !pm.getState("open_bit"))); return true; }
                if (/button$/.test(t)) { if (pm.getState("button_pressed_bit")) return false; b.setPermutation(pm.withState("button_pressed_bit", true)); system.runTimeout(() => { if (b.typeId === t) b.setPermutation(b.permutation.withState("button_pressed_bit", false)); }, /wooden|_button$/.test(t) && !/stone/.test(t) ? 30 : 20); return true; }
                if (/(door|trapdoor|fence_gate)$/.test(t) && !/iron_(door|trapdoor)$/.test(t) && pm.getState("open_bit") !== undefined) {
                    const v = !pm.getState("open_bit");
                    b.setPermutation(pm.withState("open_bit", v));
                    if (/door$/.test(t) && !/trapdoor$/.test(t)) { const o = b.permutation.getState("upper_block_bit") ? b.below() : b.above(); if (o?.typeId === t) o.setPermutation(o.permutation.withState("open_bit", v)); }
                    return true;
                }
                return false;
            }
            interact() { const h = this.getBlockFromViewDirection?.({ maxDistance: 5 }); return h ? this.interactWithBlock(this._s.t ? this._s.t.relativeBlockLocation(h.block.location) : h.block.location) : false; }
            interactWithEntity(e) { return !!e?.isValid && e.id !== this.id && this._act("interact", e.id); }
            jump() { if (!this._s.ground) return false; this._s.vy = 0.42; this._s.ground = false; return true; }
            _lookAt(w, keep) { const s = this._s, p = s.p, dx = w.x - p.x, dy = w.y - (p.y + 1.62), dz = w.z - p.z; s.yaw = (-Math.atan2(dx, dz) * 180) / Math.PI; s.pitch = (-Math.atan2(dy, Math.hypot(dx, dz)) * 180) / Math.PI; s.look = keep; s.dirty = true; }
            lookAtBlock(l, dur = "Instant") { const w = this._loc(l); this._lookAt({ x: w.x + 0.5, y: w.y + 0.5, z: w.z + 0.5 }, dur === "Continuous" ? () => ({ x: w.x + 0.5, y: w.y + 0.5, z: w.z + 0.5 }) : dur === "UntilMove" ? "move" : null); }
            lookAtEntity(e, dur = "Instant") { const f = () => (e.isValid ? { x: e.location.x, y: e.location.y + 1.5, z: e.location.z } : null); const w = f(); if (w) this._lookAt(w, dur === "Continuous" ? f : dur === "UntilMove" ? "move" : null); }
            lookAtLocation(l, dur = "Instant") { const w = this._pos(l); this._lookAt(w, dur === "Continuous" ? () => w : dur === "UntilMove" ? "move" : null); }
            move(we, ns, speed = 1) { this._s.dir = { x: we, z: ns, rel: false }; this._s.to = null; this._s.path = []; this._s.speed = speed; }
            moveRelative(lr, bf, speed = 1) { this._s.dir = { x: lr, z: bf, rel: true }; this._s.to = null; this._s.path = []; this._s.speed = speed; }
            moveToBlock(l, o) { const w = this._loc(l); this._goto([{ x: w.x + 0.5, y: w.y, z: w.z + 0.5 }], o?.speed ?? 1, o?.faceTarget ?? true); }
            moveToLocation(l, o) { this._goto([this._pos(l)], o?.speed ?? 1, o?.faceTarget ?? true); }
            _goto(list, speed, face = true) { const s = this._s; s.dir = null; s.path = list.slice(); s.to = s.path.shift() ?? null; s.speed = speed; s.face = face; }
            navigateToBlock(l, speed = 1) { const w = this._loc(l); return this._nav({ x: w.x + 0.5, y: w.y, z: w.z + 0.5 }, speed); }
            navigateToEntity(e, speed = 1) { return this._nav(e.location, speed); }
            navigateToLocation(l, speed = 1) { return this._nav(this._pos(l), speed); }
            _nav(w, speed) { const r = pathTo(this.dimension, this._s.p, w); this._goto(r.getPath(), speed); return r; }
            navigateToLocations(ls, speed = 1) { const all = []; let from = this._s.p; for (const l of ls) { const w = this._pos(l); all.push(...pathTo(this.dimension, from, w).getPath()); from = w; } this._goto(all, speed); }
            respawn() { return this._act("respawn"); }
            rotateBody(a) { this._s.yaw += a; this._s.dirty = true; }
            setBodyRotation(a) { this._s.yaw = a; this._s.dirty = true; }
            // 着せ替え（腕の太さ・肌の色・persona の部品）。ほかの人には PlayerSkin と一覧の項目で届く（host/sim1.rs の skin）
            setSkin(o) {
                this._s.skin = o;
                const c = o?.skinColor;
                this._act("skin", JSON.stringify({ arm: o?.armSize, color: c ? [c.red, c.green, c.blue] : undefined, pieces: o?.personaPieces ?? [] }));
            }
            startBuild(slot) { if (slot !== undefined) this.selectedSlotIndex = slot; }
            stopBuild() {}
            stopBreakingBlock() {}
            stopInteracting() {}
            stopMoving() { const s = this._s; s.dir = null; s.to = null; s.path = []; }
            stopUsingItem() { return undefined; }
            // 使う: ブロックなら向けた面の先へ置く。食べ物・道具の使用はしない（false）
            useItem(it) { return false; }
            useItemInSlot(slot) { return this.useItem(this._inv()?.getItem(slot)); }
            useItemOnBlock(it, l, dir = "Up") {
                if (!it) return false;
                const w = this._loc(l), o = { Down: [0, -1, 0], Up: [0, 1, 0], North: [0, 0, -1], South: [0, 0, 1], West: [-1, 0, 0], East: [1, 0, 0] }[dir] ?? [0, 1, 0];
                const at = this.dimension.getBlock({ x: w.x + o[0], y: w.y + o[1], z: w.z + o[2] });
                if (!at?.isAir) return this.interactWithBlock(l);
                try { at.setType(it.typeId); } catch { return false; }
                return at.typeId === it.typeId;
            }
            useItemInSlotOnBlock(slot, l, dir, f) {
                const c = this._inv(), it = c?.getItem(slot);
                if (!this.useItemOnBlock(it, l, dir, f)) return false;
                if (this.getGameMode?.() !== "Creative") { if (it.amount > 1) { it.amount--; c.setItem(slot, it); } else c.setItem(slot, undefined); }
                return true;
            }
        }
        const spawnSim = (dim, at, name, mode, test) => {
            const m = MODE_N[String(mode).toLowerCase()] ?? 0;
            const id = W1.R.w1_sim_spawn(String(name), dim._i ?? 0, at.x, at.y, at.z, m);
            if (!id) throw new GameTestError("SimulatedPlayer", `Failed to spawn simulated player '${name}'`);
            const sp = new SimulatedPlayer(id);
            sp._init(test, dim, at);
            entCache.set(id, sp);
            return sp;
        };
        // 1 tick ごとに全部の SimulatedPlayer を動かす
        system.runInterval(() => {
            for (const sp of sims) {
                const s = sp._s;
                if (!sp.isValid) { if (s.born && system.currentTick > s.born + 40) sims.delete(sp); s.born ??= system.currentTick; continue; }
                const d = s.d, p = s.p, old = { ...p }, oy = s.yaw, op = s.pitch;
                // 横の動き
                let mx = 0, mz = 0;
                const sp0 = 0.2158 * s.speed * (s.sprint ? 1.3 : 1);
                if (s.to) {
                    const dx = s.to.x - p.x, dz = s.to.z - p.z, dist = Math.hypot(dx, dz);
                    if (dist < 0.15) { s.to = s.path.shift() ?? null; }
                    else { const k = Math.min(sp0, dist) / dist; mx = dx * k; mz = dz * k; if (s.face !== false) s.yaw = (-Math.atan2(dx, dz) * 180) / Math.PI; }
                } else if (s.dir) {
                    let { x, z } = s.dir;
                    if (s.dir.rel) { const y = (s.yaw * Math.PI) / 180, f = z, l = x; x = -Math.sin(y) * f + Math.cos(y) * l; z = Math.cos(y) * f + Math.sin(y) * l; }
                    const n = Math.hypot(x, z); if (n > 0) { mx = (x / n) * sp0; mz = (z / n) * sp0; }
                }
                if ((mx || mz) && s.look === "move") s.look = null;
                // ぶつかる・1 段上る
                const tryMove = (nx, nz) => {
                    if (!solidAt(d, nx, p.y, nz) && !solidAt(d, nx, p.y + 1, nz)) { p.x = nx; p.z = nz; return; }
                    if (s.ground && !solidAt(d, nx, p.y + 1, nz) && !solidAt(d, nx, p.y + 2, nz)) { p.x = nx; p.z = nz; p.y = Math.floor(p.y) + 1; }
                };
                if (mx || mz) { tryMove(p.x + mx, p.z); tryMove(p.x, p.z + mz); }
                // 縦（飛んでいれば落ちない。泳ぐ・滑空はゆっくり落ちる）
                if (s.fly) s.vy = 0;
                else {
                    s.vy = (s.vy - (s.glide ? 0.01 : 0.08)) * 0.98;
                    if (s.swim && sp.isInWater) s.vy = Math.max(s.vy, 0.02);
                    const ny = p.y + s.vy;
                    if (s.vy <= 0 && solidAt(d, p.x, ny, p.z)) { p.y = Math.floor(ny) + 1; s.vy = 0; s.ground = true; s.glide = false; }
                    else if (s.vy > 0 && solidAt(d, p.x, ny + 1.8, p.z)) { s.vy = 0; }
                    else { p.y = ny; s.ground = false; }
                }
                if (typeof s.look === "function") { const w = s.look(); if (w) sp._lookAt(w, s.look); }
                if (old.x !== p.x || old.y !== p.y || old.z !== p.z || oy !== s.yaw || op !== s.pitch || s.dirty) {
                    s.dirty = false;
                    if (!W1.R.w1_sim_move(sp.id, p.x, p.y, p.z, s.yaw, s.pitch)) sims.delete(sp);
                }
            }
        }, 1);
        // 触媒の広がり。足した分は Rust の触媒（game/mobs/sculk.rs）が倒れたモブと同じに広げる。カーソルはここで数え、1 秒に 1 割ずつ減らす
        class SculkSpreader {
            constructor(dim, at) { Object.defineProperty(this, "_d", { value: dim }); Object.defineProperty(this, "_a", { value: at }); Object.defineProperty(this, "_c", { value: [] }); }
            get maxCharge() { return 1000; }
            _live() { const now = system.currentTick; for (const c of this._c) c.charge = Math.max(0, Math.floor(c.charge0 * (1 - (now - c.t) / 200))); return this._c.filter((c) => c.charge > 0); }
            addCursorsWithOffset(off, charge) {
                const p = { x: this._a.x + off.x, y: this._a.y + off.y, z: this._a.z + off.z };
                const ch = Math.min(1000, Math.max(0, Math.floor(charge)));
                this._c.push({ p, charge0: ch, charge: ch, t: system.currentTick });
                W1.R.w1_sculk(this._d._i, p.x + 0.5, p.y + 0.5, p.z + 0.5, ch);
            }
            getCursorPosition(i) { const c = this._live()[i]; return c ? { ...c.p } : undefined; }
            getNumberOfCursors() { return this._live().length; }
            getTotalCharge() { return this._live().reduce((s, c) => s + c.charge, 0); }
        }
        // ---- 動かす ----
        const running = new Set();
        let results = [], batchName = null;
        function finishBatch() {
            const ok = results.filter((r) => r.ok).length;
            console.log(`gametest: 終わり ${ok}/${results.length} 通った`);
            const cb = batchCb.after.get(batchName);
            batchName = null;
            if (cb) { try { cb(); } catch (e) { console.error(e); } }
        }
        function runTests(list) {
            if (!list.length) { console.warn("gametest: 動かす試験が無い"); return; }
            results = [];
            batchName = list[0].batch;
            const bcb = batchCb.before.get(batchName);
            if (bcb) { try { bcb(); } catch (e) { console.error(e); } }
            const p = world.getAllPlayers()[0];
            const base = p ? { x: Math.floor(p.location.x) + 4, y: Math.floor(p.location.y), z: Math.floor(p.location.z) + 4 } : { x: 0, y: 100, z: 0 };
            const dim = p ? p.dimension : dims[0];
            for (const t of list) {
                const o = t.structLoc ? { x: Math.floor(t.structLoc.x), y: Math.floor(t.structLoc.y), z: Math.floor(t.structLoc.z) } : { x: base.x + (slot++ % 16) * 32, y: base.y, z: base.z };
                const d = t.structLoc?.d ?? dim;
                const test = new Test(t, o, d);
                if (structureManager.get(t.structure)) {
                    try { structureManager.place(t.structure, d, o); test._size = structureManager.get(t.structure).size; } catch (e) { console.warn(`gametest: 構造物 ${t.structure} を置けない: ${e.message}`); }
                }
                running.add(test);
                const start = () => {
                    try {
                        const r = t.fn(test);
                        if (r && typeof r.then === "function") r.then(undefined, (e) => test._end(false, e));
                    } catch (e) { test._end(false, e); return; }
                    // 待つもの（succeedWhen・until）は 1 tick ごと、maxTicks で時間切れ
                    const end = currentTick + t.maxTicks;
                    const poll = () => {
                        if (test._done) return;
                        for (const w of test._waits.slice()) {
                            try { w.cb(); test._waits.splice(test._waits.indexOf(w), 1); w.then(); } catch (e) { if (!(e instanceof GameTestError)) { test._end(false, e); return; } }
                        }
                        if (test._done) return;
                        if (currentTick >= end) { test._end(false, new GameTestError("ExecutionTimeout", `Test timed out after ${t.maxTicks} ticks`)); return; }
                        system.run(poll);
                    };
                    system.run(poll);
                };
                if (t.setupTicks > 0) system.runTimeout(start, t.setupTicks); else start();
            }
        }
        // /scriptevent gametest:run <クラス:名前> ・ gametest:runall [タグ] ・ gametest:runset <クラス> ・ gametest:list
        system.afterEvents.scriptEventReceive.subscribe((ev) => {
            if (!tests.size) return;
            const arg = ev.message.trim();
            if (ev.id === "gametest:list") console.log(`gametest: ${[...tests.keys()].join(" ")}`);
            else if (ev.id === "gametest:run") runTests([...tests.values()].filter((t) => t.id === arg || t.id.endsWith(":" + arg)));
            else if (ev.id === "gametest:runset") runTests([...tests.values()].filter((t) => t.id.startsWith(arg + ":")));
            else if (ev.id === "gametest:runall") runTests([...tests.values()].filter((t) => !t.tags.includes("suite:disabled") && (!arg || t.tags.includes(arg) || arg === "suite:all")));
        }, { namespaces: ["gametest"] });
        exportApi(GT, { GameTestError, GameTestCompletedError, Tags, RegistrationBuilder, Test, GameTestSequence, FenceConnectivity, NavigationResult, SculkSpreader, SimulatedPlayer });
        exportObj(GT, {
            register: (c, n, f) => register(c, n, f, false),
            registerAsync: (c, n, f) => register(c, n, f, true),
            setAfterBatchCallback: (b, f) => { batchCb.after.set(String(b), f); },
            setBeforeBatchCallback: (b, f) => { batchCb.before.set(String(b), f); },
            spawnSimulatedPlayer: (l, name = "Player", mode = "Survival") => spawnSim(l.dimension ?? world.getDimension("minecraft:overworld"), { x: l.x, y: l.y, z: l.z }, name, mode, null),
            // 腕の太さだけ（ペルソナの部品と肌の色はサーバーが覚えていない）
            getPlayerSkin: (p) => {
                const k = JSON.parse(W1.R.w1_skin(String(p?.id)));
                const TYPES = ["Skeleton", "Body", "Skin", "Bottom", "Feet", "Dress", "Top", "HighPants", "Hands", "Outerwear", "FacialHair", "Mouth", "Eyes", "Hair", "Hood", "Back", "FaceAccessory", "Head", "Legs", "LeftLeg", "RightLeg", "Arms", "LeftArm", "RightArm", "Capes"];
                const out = { armSize: k.arm === 0 ? "Slim" : "Wide", personaPieces: k.pieces.map(([id, t, packId, d, productId]) => ({ id, type: TYPES[t - 1], packId, isDefaultPiece: d, productId })) };
                if (k.color !== null) out.skinColor = { red: ((k.color >> 16) & 255) / 255, green: ((k.color >> 8) & 255) / 255, blue: (k.color & 255) / 255 };
                return out;
            },
        });
    }
