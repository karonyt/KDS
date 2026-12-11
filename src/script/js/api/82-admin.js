// ScriptAPI の JS 側の一部（82-admin.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // ---- server-admin ----
    // SecretString: BDS と同じく中身はスクリプトから見えない（String() は "[object Object]"、JSON は {}）。
    // secrets.get の物は名前だけ持ち、http の見出しに入れるときに Rust が中身を引く。new SecretString("x") は書いた値そのもの。
    const SECRET = new WeakMap(); // SecretString → {name} か {value}
    class SecretString { constructor(v) { SECRET.set(this, { value: String(v) }); } }
    // 81-net.js から: 見出しの値（文字か {"secret": 名前}）
    function secretRef(s) {
        const r = SECRET.get(s);
        if (!r) return "";
        return r.name !== undefined ? { secret: r.name } : r.value;
    }
    class ServerVariables {
        get names() { return JSON.parse(N.vars("", 0) ?? "[]"); }
        get(name) { const v = N.vars(String(name), 0); return v === null || v === undefined ? undefined : JSON.parse(v); }
    }
    class ServerSecrets {
        get names() { return JSON.parse(N.vars("", 1) ?? "[]"); }
        get(name) {
            const v = N.vars(String(name), 1);
            if (v === null || v === undefined) return undefined;
            const s = Object.create(SecretString.prototype);
            SECRET.set(s, { name: String(name) });
            return s;
        }
    }
    const variables = new ServerVariables();
    const secrets = new ServerSecrets();

    const needPlayer = (p) => { if (!(p instanceof Player) || !p.isValid) throw new KaroError("Invalid argument: player"); };
    function transferPlayer(player, opt) {
        needPlayer(player);
        if (opt?.hostname !== undefined) N.transfer(player._id, String(opt.hostname), opt.port | 0);
        else if (opt?.netherNetId !== undefined) {
            // BDS 1.26.66（12/8 tp-probe）: Transfer(85) に NetherNet ID をそのまま住所として・port 0 で送る。空など形の違うものは InvalidArgumentError
            const id = String(opt.netherNetId);
            if (!/^\d+$/.test(id)) throw ierr("InvalidArgumentError", `Invalid value passed to argument [1]. NetherNet Id provided '${id}' does not match expected format.`);
            N.transfer(player._id, id, 0);
        } else throw new TypeError("Native variant type conversion failed. Function argument [1] expected type: TransferPlayerIpPortOptions | TransferPlayerNetherNetOptions");
    }
    const AdminErr = {};
    for (const n of ["CannotKickPlayerError", "CannotDeopPlayerError", "PlayerAlreadyOpError", "DisconnectedError"]) AdminErr[n] = karoErrClass(n);
    function kickPlayer(player, reason) {
        needPlayer(player);
        const [n] = JSON.parse(N.adm_cmd(player._id, "kick", reason === undefined ? "" : String(reason)));
        if (!n) throw new AdminErr.CannotKickPlayerError("Cannot kick player.");
    }
    function opPlayer(player) {
        needPlayer(player);
        if (player.commandPermissionLevel >= 2) throw new AdminErr.PlayerAlreadyOpError("Player is already an operator.");
        N.adm_cmd(player._id, "op", "");
    }
    function deopPlayer(player) {
        needPlayer(player);
        const [n] = JSON.parse(N.adm_cmd(player._id, "deop", ""));
        if (!n) throw new AdminErr.CannotDeopPlayerError("Cannot deop player.");
    }

    // ---- beforeEvents.asyncPlayerJoin ----
    // Rust（session.rs）が資源パックのあと StartGame の前で止め、ここが毎 tick 新しく来た人を取りに行く。
    // 購読の Promise がすべて解けたら入れる。断る（disallowJoin・disconnect・Promise の失敗）と理由を出して切る。60 秒で決まらなければ Rust が断る。
    class AsyncPlayerJoinBeforeEvent {
        constructor(rid, name, pid) {
            Object.defineProperty(this, "_rid", { value: rid });
            Object.defineProperty(this, "name", { value: name, enumerable: true });
            Object.defineProperty(this, "persistentId", { value: pid, enumerable: true });
        }
        isValid() { return N.join_valid(this._rid) === true; }
        allowJoin() { if (!this.isValid()) throw Object.assign(new AdminErr.DisconnectedError("Player disconnected."), { _id: this.persistentId }); }
        disallowJoin(reason) {
            if (!this.isValid()) throw Object.assign(new AdminErr.DisconnectedError("Player disconnected."), { _id: this.persistentId });
            N.join_done(this._rid, false, reason === undefined ? "disconnectionScreen.noReason" : String(reason));
        }
        disconnect(reason) { this.disallowJoin(reason); }
    }
    let joinRun = 0;
    class AsyncPlayerJoinBeforeEventSignal {
        constructor() { this._subs = []; }
        subscribe(cb) {
            if (typeof cb !== "function") throw new TypeError("callback is not a function");
            this._subs.push(cb);
            N.join_subs(this._subs.length);
            if (!joinRun) joinRun = schedule(joinPoll, 1, 1);
            return cb;
        }
        unsubscribe(cb) {
            const n = this._subs.length;
            this._subs = this._subs.filter((x) => x !== cb);
            N.join_subs(this._subs.length);
            return this._subs.length !== n;
        }
    }
    class AdminBeforeEvents {
        constructor() { Object.defineProperty(this, "asyncPlayerJoin", { value: new AsyncPlayerJoinBeforeEventSignal(), enumerable: true }); }
    }
    const adminBefore = new AdminBeforeEvents();
    function joinPoll() {
        const s = N.join_poll();
        if (!s) return;
        for (const [rid, name, pid] of JSON.parse(s)) {
            const ev = new AsyncPlayerJoinBeforeEvent(rid, name, pid);
            const ps = [];
            for (const cb of adminBefore.asyncPlayerJoin._subs.slice()) {
                try { ps.push(Promise.resolve(cb(ev))); } catch (e) { ps.push(Promise.reject(e)); }
            }
            Promise.all(ps).then(
                () => N.join_done(rid, true, ""),
                (e) => { console.error("[asyncPlayerJoin]", e); N.join_done(rid, false, "disconnectionScreen.noReason"); },
            );
        }
    }

    // ---- dedicatedServer（allowlist・permission・save・stop をサーバーのコマンドで） ----
    for (const n of ["AllowListFileReloadError", "AllowListModificationError", "LevelStorageSaveStateChangeError"]) AdminErr[n] = karoErrClass(n);
    // DisconnectedError.id（asyncPlayerJoin の persistentId）
    Object.defineProperty(AdminErr.DisconnectedError.prototype, "id", { get() { return this._id ?? this.data?.id ?? ""; }, configurable: true });
    const adm = (w) => JSON.parse(N.w1_adm(w));
    const alName = (w) => String(typeof w === "string" ? w : (w?.name ?? "")).replace(/"/g, "");
    class AllowList {
        get enabled() { return !!adm("allow_list")[0]; }
        set enabled(v) { if (!!v !== this.enabled) throw new AdminErr.AllowListModificationError("allow-list can only be changed in server.properties"); }
        // d.ts: 引数は 名前の文字・{ name?, xuid? }・Player。add/remove は戻り値なし（12/12。前は真偽値）。xuid だけでは KDS は探せない（未対応）
        add(who, ignorePlayerLimit) {
            const n = alName(who);
            if (this.contains(n)) return;
            const [ok, m] = adm(`allow add "${n}"`);
            if (!ok) throw new AdminErr.AllowListModificationError(m || "Failed to add to the allow list");
        }
        contains(who) { const n = alName(who).toLowerCase(); return adm("allow_list")[1].some((x) => String(x).toLowerCase() === n); }
        remove(who) {
            const n = alName(who);
            if (!this.contains(n)) return;
            const [ok, m] = adm(`allow remove "${n}"`);
            if (!ok) throw new AdminErr.AllowListModificationError(m || "Failed to remove from the allow list");
        }
        reloadFile() { const [ok, m] = adm("allow reload"); if (!ok) throw new AdminErr.AllowListFileReloadError(m || "Failed to reload allowlist.json"); }
    }
    class LevelStorageQuerySnapshotFile {
        constructor(f, n) { Object.defineProperty(this, "fileName", { value: f, enumerable: true }); Object.defineProperty(this, "fileSize", { value: n, enumerable: true }); }
    }
    class LevelStorage {
        saveHold() { const [ok, m] = adm("save hold"); if (!ok) throw new AdminErr.LevelStorageSaveStateChangeError(m || "Save is already held"); }
        saveQuery() {
            const [ok, , msgs] = adm("save query");
            if (!ok) throw new AdminErr.LevelStorageSaveStateChangeError("Save is not held");
            // 書いている途中（BDS の「A previous save has not been completed.」）は一覧が無い
            if (!msgs || msgs.length < 2) return [];
            const line = msgs[msgs.length - 1] ?? "";
            return line ? line.split(", ").map((x) => { const i = x.lastIndexOf(":"); return new LevelStorageQuerySnapshotFile(x.slice(0, i), +x.slice(i + 1) || 0); }) : [];
        }
        saveResume() { const [ok, m] = adm("save resume"); if (!ok) throw new AdminErr.LevelStorageSaveStateChangeError(m || "Save is not held"); }
    }
    class DedicatedServerUtils {
        constructor() {
            Object.defineProperty(this, "allowList", { value: new AllowList(), enumerable: true });
            Object.defineProperty(this, "levelStorage", { value: new LevelStorage(), enumerable: true });
        }
        reloadPermissions() { adm("perm reload"); }
        // config/<pack>/ の変数・秘密は読むたびにファイルから読む（host/admin.rs の vars）ので、読み直すものが無い
        reloadScriptingConfig() {}
        reloadCDNConfig() {}
        stopServer() { adm("stop"); }
    }
    const dedicatedServer = new DedicatedServerUtils();

    exportApi(ADM, { SecretString, ServerVariables, ServerSecrets, AdminBeforeEvents, AsyncPlayerJoinBeforeEvent, AsyncPlayerJoinBeforeEventSignal, AllowList, LevelStorage, LevelStorageQuerySnapshotFile, DedicatedServerUtils, ...AdminErr });
    exportObj(ADM, { variables, secrets, transferPlayer, kickPlayer, opPlayer, deopPlayer, beforeEvents: adminBefore, dedicatedServer });
