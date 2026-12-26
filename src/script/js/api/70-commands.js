// ScriptAPI の JS 側の一部（70-commands.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
// コマンド: 独自コマンド（customCommandRegistry）・runCommand（Entity・Dimension）・scriptevent（system.sendScriptEvent）。
// 形・失敗の文・例外の種類は BDS 1.26.66 で撮って確かめた（PLAN の ScriptAPI の節）。
    // ---- エラーの種類（Error を継ぐ。BDS と同じく name と message が自分の値。ほかの値は見えない欄） ----
    // function なのでどの部品からも使える（80-ui.js・81-net.js・82-admin.js も）
    // reason などの欄は BDS 1.26.66 では prototype の getter（自分の欄は name・message・stack だけ。12/8 cc-probe で確かめた）
    const ERR_F = new WeakMap();
    function errField(P, k, dflt) { Object.defineProperty(P, k, { get() { const f = ERR_F.get(this); return f && k in f ? f[k] : dflt; }, enumerable: true, configurable: true }); }
    // BDS のネイティブのクラスの getter は enumerable（12/8 cc-probe の Object.getOwnPropertyDescriptor）
    function enumGetters(C, names) { for (const k of names) { const d = Object.getOwnPropertyDescriptor(C.prototype, k); if (d) Object.defineProperty(C.prototype, k, { ...d, enumerable: true }); } }
    // stack は呼んだ道だけ（BDS 1.26.70.3 12/24: 自分の欄で "    at base (main.js:38:217)\n    at next (native)\n"。見出しの行は無い）。
    // 本体の JS（eval_script）の分は除く。前は道が無く見出しだけで、ログからどの行の失敗か分からなかった
    function callPath(e) {
        const q = String(e.stack ?? "").split("\n"), mine = (l) => l.includes("(eval_script");
        let i = 0;
        for (let k = 0; k < q.length && (mine(q[k]) || q[k].endsWith("(native)")); k++) if (mine(q[k])) i = k + 1;
        return q.slice(i).filter((l) => !mine(l)).map((l) => l.replace(/\([^()]*\/scripts\//, "(")).join("\n");
    }
    function karoErrClass(name) {
        return {
            [name]: class extends Error {
                constructor(msg, fields) {
                    super(); // message は name のあとに足す（BDS と同じく Object.keys が ["name","message"]）
                    Object.defineProperty(this, "name", { value: name, enumerable: true, writable: true, configurable: true });
                    Object.defineProperty(this, "message", { value: msg ?? name, enumerable: true, writable: true, configurable: true });
                    // BDS は stack も自分の欄（見えない）
                    Object.defineProperty(this, "stack", { value: callPath(this), writable: true, configurable: true });
                    if (fields) {
                        ERR_F.set(this, fields);
                        const P = new.target.prototype;
                        for (const k of Object.keys(fields)) if (!Object.getOwnPropertyDescriptor(P, k)?.get) errField(P, k);
                    }
                }
            },
        }[name];
    }
    // reason を持つ例外（BDS 1.26.70.3 は投げる前からクラスに reason の getter がある）
    const ERR_REASON = new Set(["CustomCommandError", "CustomComponentNameError", "NamespaceNameError", "TickingAreaError"]);
    const errReason = (C) => { if (C && !Object.getOwnPropertyDescriptor(C.prototype, "reason")) errField(C.prototype, "reason"); };
    const CommandError = karoErrClass("CommandError");
    const CustomCommandError = karoErrClass("CustomCommandError");
    const NamespaceNameError = karoErrClass("NamespaceNameError");
    // BDS 1.26.66: CommandResult は自分の欄なし（successCount は prototype の getter）。CustomCommandOrigin は sourceType だけが自分の欄で、
    // sourceEntity・initiator・sourceBlock は prototype の getter。initiator はコンソール・runCommand・execute では undefined（NPC の会話だけ）
    const HID = new WeakMap();
    class CommandResult {
        constructor(n) { HID.set(this, n); }
        get successCount() { return HID.get(this); }
    }
    class CustomCommandOrigin {
        constructor(src, type, initiator, block) {
            Object.defineProperty(this, "sourceType", { value: type, enumerable: true });
            HID.set(this, [src, initiator, block]);
        }
        get sourceType() { return undefined; } // BDS は prototype にも getter がある（自分の欄が先に見える）
        get sourceEntity() { return HID.get(this)?.[0]; }
        get initiator() { return HID.get(this)?.[1]; }
        get sourceBlock() { return HID.get(this)?.[2]; }
    }
    enumGetters(CommandResult, ["successCount"]);
    enumGetters(CustomCommandOrigin, ["sourceType", "sourceEntity", "initiator", "sourceBlock"]);
    // 名前空間の決まり（registerCommand・registerEnum・sendScriptEvent。BDS の文と同じ）
    function checkNamespace(name) {
        const s = String(name);
        const i = s.indexOf(":");
        if (i <= 0 || i === s.length - 1) throw new NamespaceNameError(`There was an error with name '${s}': string must be prefixed with a namespace (eg. namespace:value).`, { reason: "NoNamespace" });
        if (s.slice(0, i) === "minecraft") throw new NamespaceNameError(`There was an error with name '${s}': string has invalid namespace (minecraft).`, { reason: "DisallowedNamespace" });
    }

    // ---- 独自コマンド（customCommandRegistry） ----
    const commands = new Map(); // 名前（名前空間つき・小文字）→ {def, cb}
    const cmdEnums = new Map(); // 列挙の名前 → 値
    // コールバックの中（BDS は restricted execution。runCommand などは ReferenceError）
    let cmdRestricted = false;
    const PARAM_LIMIT = 8;
    function sendDefs() {
        const cmds = [...commands.entries()].map(([name, { def }]) => ({
            name, desc: String(def.description ?? ""), level: def.permissionLevel | 0, cheats: def.cheatsRequired !== false,
            params: [...(def.mandatoryParameters ?? []).map((p) => [p, false]), ...(def.optionalParameters ?? []).map((p) => [p, true])]
                .map(([p, opt]) => ({ name: String(p.name), type: String(p.type), enum: p.type === "Enum" ? String(p.enumName ?? p.name) : undefined, optional: opt })),
        }));
        N.cmd_define(JSON.stringify({ cmds, enums: [...cmdEnums.entries()] }));
    }
    class CustomCommandRegistry {
        registerCommand(def, cb) {
            if (currentTick > 0) throw new CustomCommandError("Custom Command registry can only be modified during startup.", { reason: "RegistryReadOnly" });
            const name = String(def?.name ?? "").toLowerCase();
            checkNamespace(name);
            if (typeof cb !== "function") throw new TypeError("callback is not a function");
            if (commands.has(name)) throw new CustomCommandError(`Custom Command '${name}' was already registered.`, { reason: "AlreadyRegistered" });
            const params = [...(def.mandatoryParameters ?? []), ...(def.optionalParameters ?? [])];
            if (params.length > PARAM_LIMIT) throw new CustomCommandError(`Custom Command '${name}' has '${params.length}' parameters, the limit is '${PARAM_LIMIT}'.`, { reason: "ParameterLimit" });
            const missingEnums = params.filter((p) => p.type === "Enum" && !cmdEnums.has(String(p.enumName ?? p.name))).map((p) => String(p.enumName ?? p.name));
            if (missingEnums.length) throw new CustomCommandError(`Custom Command depends on one or more unknown enums [${missingEnums.join(", ")}].`, { reason: "EnumDependencyMissing" });
            commands.set(name, { def, cb });
            N.cmd_register(name, def.permissionLevel ?? 0);
            sendDefs();
        }
        registerEnum(name, values) {
            if (currentTick > 0) throw new CustomCommandError("Custom Command registry can only be modified during startup.", { reason: "RegistryReadOnly" });
            const n = String(name);
            checkNamespace(n);
            if (cmdEnums.has(n)) throw new CustomCommandError(`Custom Command Enum '${n}' was already registered.`, { reason: "AlreadyRegistered" });
            cmdEnums.set(n, [...values].map(String));
            sendDefs();
        }
    }
    const regStub = (cls) => {
        const o = {};
        o.registerCustomComponent = (name) => { componentRegs.push(`${cls}:${name}`); };
        return o;
    };
    const componentRegs = [];

    // ---- 引数を読む（BDS と同じ: 区切りは空白、"…" で空白を含められる、セレクタの [] の中の空白はそのまま） ----
    function tokenize(s) {
        const out = []; // {t, at, end}
        let i = 0;
        while (i < s.length) {
            while (i < s.length && s[i] === " ") i++;
            if (i >= s.length) break;
            const at = i;
            let t = "";
            if (s[i] === '"') {
                i++;
                while (i < s.length && s[i] !== '"') { if (s[i] === "\\" && i + 1 < s.length) i++; t += s[i++]; }
                i++;
            } else {
                let depth = 0;
                while (i < s.length && (depth > 0 || s[i] !== " ")) {
                    if (s[i] === "[") depth++;
                    else if (s[i] === "]") depth--;
                    t += s[i++];
                }
            }
            out.push({ t, at, end: i });
        }
        return out;
    }
    // BDS の「Syntax error: Unexpected "x": at "前 10 字>>x<<後 10 字"」
    function syntaxError(full, at, end) {
        const tok = full.slice(at, end);
        return `Syntax error: Unexpected "${tok}": at "${full.slice(Math.max(0, at - 10), at)}>>${tok}<<${full.slice(end, end + 10)}"`;
    }
    class ParseError extends Error {}
    const TYPE_KEYS = { BlockType: "tile", ItemType: "item", EntityType: "entity" };
    function convertArg(p, toks, full, origin, dim) {
        const bad = (k) => { throw new ParseError(syntaxError(full, toks[k].at, toks[k].end)); };
        const tk = toks[0];
        switch (p.type) {
            case "Integer": if (!/^[-+]?\d+$/.test(tk.t)) bad(0); toks.shift(); return Number(tk.t);
            case "Float": if (!/^[-+]?(\d+\.?\d*|\.\d+)$/.test(tk.t)) bad(0); toks.shift(); return Number(tk.t);
            case "Boolean": if (tk.t !== "true" && tk.t !== "false") bad(0); toks.shift(); return tk.t === "true";
            case "PlayerSelector": case "EntitySelector": {
                const sid = origin.sourceEntity?.id ?? "";
                const r = N.cmd_select(sid, dim, tk.t, p.type === "PlayerSelector");
                if (r === null || r === undefined) bad(0);
                toks.shift();
                return JSON.parse(r).map(([id, kind]) => entityOf(id, kind));
            }
            case "Location": {
                if (toks.length < 3) throw new ParseError(syntaxError(full, full.length, full.length));
                const xs = toks.slice(0, 3).map((x) => x.t);
                const src = origin.sourceEntity;
                const base = src?.location ?? { x: 0, y: 0, z: 0 };
                if (xs.some((v) => v.startsWith("^"))) {
                    if (!xs.every((v) => v.startsWith("^"))) bad(0);
                    // ローカル座標（^左 ^上 ^前）。向きは発した物
                    const r = src ? src.getRotation() : { x: 0, y: 0 };
                    const yaw = (r.y * Math.PI) / 180, pitch = (r.x * Math.PI) / 180;
                    const [l, u, f] = xs.map((v) => Number(v.slice(1)) || 0);
                    const fw = { x: -Math.sin(yaw) * Math.cos(pitch), y: -Math.sin(pitch), z: Math.cos(yaw) * Math.cos(pitch) };
                    const up = { x: -Math.sin(yaw) * -Math.sin(pitch), y: Math.cos(pitch), z: Math.cos(yaw) * -Math.sin(pitch) };
                    const left = { x: Math.cos(yaw), y: 0, z: Math.sin(yaw) };
                    toks.splice(0, 3);
                    return { x: base.x + left.x * l + up.x * u + fw.x * f, y: base.y + up.y * u + fw.y * f, z: base.z + left.z * l + up.z * u + fw.z * f };
                }
                const c = (v, b, k) => {
                    if (v.startsWith("~")) { const n = v.length > 1 ? Number(v.slice(1)) : 0; if (!Number.isFinite(n)) bad(k); return b + n; }
                    const n = Number(v); if (!Number.isFinite(n) || v === "") bad(k); return n;
                };
                const out = { x: c(xs[0], base.x, 0), y: c(xs[1], base.y, 1), z: c(xs[2], base.z, 2) };
                toks.splice(0, 3);
                return out;
            }
            case "ItemType": case "BlockType": case "EntityType": {
                const id = N.cmd_type(p.type, tk.t);
                if (id === null || id === undefined) bad(0);
                toks.shift();
                const C = mods[S]?.[p.type];
                const o = Object.create(C ? C.prototype : Object.prototype);
                Object.defineProperty(o, "id", { value: id, enumerable: true });
                Object.defineProperty(o, "localizationKey", { value: `${TYPE_KEYS[p.type]}.${id.replace(/^minecraft:/, "")}.name`, enumerable: true });
                return o;
            }
            // Enum は BDS では動的な列挙（soft enum）なので、知らない値もそのまま通る（BDS で確認）
            default: toks.shift(); return tk.t;
        }
    }
    // 独自コマンドを動かす → [状態, 文]（状態 0 成功・1 失敗・2 引数が読めない）
    // Rust の Source（script/mod.rs）→ 出どころ。まだ触っていない NPC・モブも、プレイヤーと取り違えない（#1652）
    function cmdSource(a) {
        const b = a?.block;
        return { type: a?.type ?? "Server", src: a?.source ? entityOf(a.source, a.player ? "player" : undefined) : undefined, by: a?.by ? entityOf(a.by, "player") : undefined,
            block: b ? dims[b[3]]?.getBlock({ x: b[0], y: b[1], z: b[2] }) : undefined };
    }
    function runCustom(c, name, src, rest, dim, o) {
        const origin = new CustomCommandOrigin(src, o?.type ?? (src ? "Entity" : "Server"), o?.by, o?.block);
        const full = rest ? `${name} ${rest}` : name;
        const off = name.length + 1;
        const toks = tokenize(rest).map((x) => ({ t: x.t, at: x.at + off, end: x.end + off }));
        const mand = c.def.mandatoryParameters ?? [];
        const params = [...mand, ...(c.def.optionalParameters ?? [])];
        const args = [];
        try {
            for (let i = 0; i < params.length; i++) {
                if (!toks.length) {
                    if (i < mand.length) return [2, syntaxError(full, full.length, full.length)];
                    break;
                }
                args.push(convertArg(params[i], toks, full, origin, dim));
            }
            if (toks.length) return [2, syntaxError(full, toks[0].at, toks[0].end)];
        } catch (e) {
            if (e instanceof ParseError) return [2, e.message];
            throw e;
        }
        let r;
        const was = cmdRestricted;
        cmdRestricted = true;
        try {
            r = c.cb(origin, ...args);
        } catch (e) {
            console.error(`[custom command ${name}]`, e);
            return [1, ""];
        } finally { cmdRestricted = was; }
        return [r?.status ?? 0, r?.message ?? ""];
    }
    function findCommand(name) {
        const n = String(name).toLowerCase();
        const c = commands.get(n);
        if (c) return [n, c];
        const hit = [...commands.entries()].filter(([k]) => k.split(":")[1] === n);
        return hit.length === 1 ? hit[0] : [undefined, undefined];
    }
    g.__karo_cmd = function (name, source, line) {
        const [full, c] = findCommand(name);
        if (!c) return JSON.stringify([1, `commands.generic.unknown`]);
        const o = cmdSource(JSON.parse(source)), src = o.src;
        const dim = src?.isValid ? dimIndex(src.dimension.id) : (o.block ? dimIndex(o.block.dimension.id) : 0);
        try {
            return JSON.stringify(runCustom(c, full, src, String(line ?? ""), dim, o));
        } catch (e) {
            console.error(`[custom command ${name}]`, e);
            return JSON.stringify([1, String(e?.message ?? e)]);
        }
    };

    // ---- runCommand ----
    // BDS: 文の読み違い（知らないコマンド・引数）は CommandError を投げる。動いたが当たらない（セレクタが空など）は successCount 0。
    const THROW_KEYS = new Set(["commands.generic.unknown", "commands.generic.syntax", "commands.generic.num.invalid", "commands.generic.parameter.invalid", "commands.generic.json.invalid", "commands.give.item.notFound", "commands.generic.invalidItem"]);
    function runCommandAs(who, entId, dim, cmd, src) {
        if (cmdRestricted) throw new ReferenceError(`Native function [${who}::runCommand] cannot be used in restricted execution.`);
        const line = String(cmd).trim().replace(/^\//, "");
        const word = line.split(/\s+/)[0] ?? "";
        // このパックの独自コマンドはこの場で（BDS も同じ tick の中で動かす）
        const [full, c] = findCommand(word);
        if (c && !/^(minecraft:)/.test(word)) {
            const r = runCustom(c, full, src, line.slice(word.length).trimStart(), dim);
            if (r[0] === 2) throw new CommandError(`Error occurred with parsing command params: ${r[1]}\n`);
            return new CommandResult(r[0] === 0 ? 1 : 0);
        }
        const [n, key, params] = JSON.parse(N.run_cmd(entId, dim, line));
        if (key === "invalid") invalid(who);
        if (n === 0 && key && (THROW_KEYS.has(key) || /\.notFound$|invalid(Item|Block)/.test(key))) {
            // commands.generic.syntax の引数は [前, その区切り, 後]（cmd_parse.rs syntax_params）。後ろは行の終わりと同じなので、そこから位置を出す
            const syn = key === "commands.generic.syntax" && Array.isArray(params) && params.length === 3;
            const tok = key === "commands.generic.unknown" ? word : String((syn ? params[1] : params?.[0]) ?? "");
            const at = syn ? Math.max(0, line.length - params[2].length - tok.length) : Math.max(0, line.indexOf(tok));
            const msg = key === "commands.generic.unknown" || key === "commands.generic.syntax"
                ? syntaxError(line, at, at + tok.length)
                : `${key} ${JSON.stringify(params ?? [])}`;
            throw new CommandError(`Error occurred with parsing command params: ${msg}\n`);
        }
        return new CommandResult(n);
    }
    Entity.prototype.runCommand = function (cmd) { this._need(); return runCommandAs("Entity", this._id, -1, cmd, this); };
    Dimension.prototype.runCommand = function (cmd) { return runCommandAs("Dimension", "", this._i, cmd, undefined); };

    // ---- scriptevent ----
    System.prototype.sendScriptEvent = function (id, msg) {
        checkNamespace(id);
        N.script_event(String(id), String(msg));
    };

    exportApi(S, { CustomCommandRegistry, CommandError, CustomCommandError, NamespaceNameError, CommandResult, CustomCommandOrigin });
    for (const n of ERR_REASON) errReason(EXPORT[S]?.[n]);
