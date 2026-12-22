// ScriptAPI の JS 側の一部（50-scoreboard.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // ---- スコアボード ----
    const participantName = (p) => (typeof p === "string" ? p : p instanceof Player ? p.name : p instanceof Entity ? "#" + p.id : p?.displayName ?? String(p));
    class ScoreboardIdentity {
        constructor(name) { this._n = name; }
        get displayName() { return this._n.startsWith("#") ? this._n.slice(1) : this._n; }
        get id() { return N.sb("id", this._n, "", 0); }
        get type() { return this._n.startsWith("#") ? "Entity" : world.getPlayers({ name: this._n }).length ? "Player" : "FakePlayer"; }
        get isValid() { return true; }
        getEntity() { return this._n.startsWith("#") ? world.getEntity(this._n.slice(1)) : world.getPlayers({ name: this._n })[0]; }
    }
    class ScoreboardObjective {
        constructor(id) { this._id = id; }
        // 消した目的に触ると投げる（BDS 1.26.70.3）
        _chk() { if (!this.isValid) throw new KaroError(`Failed to find objective '${this._id}'.`); return this._id; }
        get id() { return this._chk(); }
        get displayName() { this._chk(); return N.sb("display", this._id, "", 0) ?? this._id; }
        get isValid() { return N.sb("exists", this._id, "", 0) === true; }
        // BDS 1.26.66: どこにも点の無いプレイヤー・実体は投げる（Failed to resolve identity。12/8 ent2-probe。文字の名前は撮っていない）
        getScore(p) {
            this._chk();
            const n = participantName(p);
            const v = N.sb("get", this._id, n, 0);
            if (v === null && !N.sb("known", "", n, 0)) throw new KaroError(`Failed to resolve identity for '${typeof p === "string" ? p : p instanceof Player ? p.name : p instanceof Entity ? p.id : n}'.`);
            return v === null ? undefined : v;
        }
        setScore(p, s) { N.sb("set", this._id, participantName(p), s | 0); }
        addScore(p, s) { return N.sb("add", this._id, participantName(p), s | 0); }
        hasParticipant(p) { return N.sb("get", this._id, participantName(p), 0) !== null; }
        removeParticipant(p) { return N.sb("reset", this._id, participantName(p), 0) === true; }
        getParticipants() { return JSON.parse(N.sb("participants", this._id, "", 0)).map((n) => new ScoreboardIdentity(n)); }
        getScores() { return JSON.parse(N.sb("scores", this._id, "", 0)).map(([n, s]) => ({ participant: new ScoreboardIdentity(n), score: s })); }
    }
    class Scoreboard {
        addObjective(id, display) {
            if (N.sb("exists", id, "", 0)) throw new KaroError(`Failed to add objective '${id}' as it is already being tracked.`);
            N.sb("addobj", id, display ?? id, 0);
            return new ScoreboardObjective(id);
        }
        getObjective(id) { return N.sb("exists", id, "", 0) ? new ScoreboardObjective(id) : undefined; }
        getObjectives() { return JSON.parse(N.sb("objectives", "", "", 0)).map((n) => new ScoreboardObjective(n)); }
        removeObjective(o) { if (!N.sb("exists", typeof o === "string" ? o : o._id, "", 0)) throw new KaroError("Failed to find the objective specified."); return N.sb("removeobj", typeof o === "string" ? o : o._id, "", 0) === true; }
        getParticipants() { return JSON.parse(N.sb("allparticipants", "", "", 0)).map((n) => new ScoreboardIdentity(n)); }
        setObjectiveAtDisplaySlot(slot, opt) { const o = opt.objective; N.cmd("", 0, `scoreboard objectives setdisplay ${String(slot).toLowerCase()} ${o.id} ${(opt.sortOrder ?? 1) === 1 ? "descending" : "ascending"}`); return o; }
        clearObjectiveAtDisplaySlot(slot) { N.cmd("", 0, `scoreboard objectives setdisplay ${String(slot).toLowerCase()}`); return undefined; }
    }
