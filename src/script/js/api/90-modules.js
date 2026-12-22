// ScriptAPI の JS 側の一部（90-modules.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // JSON.stringify で出る中身（BDS 1.26.70.3。前は KDS の中の欄 _rc・_dim などが出ていた）。キーの並びでは見えないようにする
    for (const [C, ks] of [[Entity, ["id", "typeId"]], [Block, ["x", "z", "y"]], [Dimension, ["id"]], [BlockPermutation, ["localizationKey"]],
        [EntityComponent, ["typeId"]], [World, ["seed"]]]) {
        Object.defineProperty(C.prototype, "toJSON", { value() { const o = {}; for (const k of ks) o[k] = this[k]; return o; }, enumerable: false, configurable: true, writable: true });
    }
    // ---- モジュールを組む（作っていない名前は「未実装」を置く） ----
    const handmade = {
        [S]: { Entity, Player, World, System, Dimension, Block, ItemStack, Container, ContainerSlot, ScreenDisplay, Scoreboard, ScoreboardObjective, ScoreboardIdentity, EntityComponent, EntityInventoryComponent, EntityHealthComponent, EntityEquippableComponent, CustomCommandRegistry },
        [UI]: { ActionFormData, MessageFormData, ModalFormData },
        [NET]: { HttpRequest, HttpHeader },
        [ADM]: { SecretString },
    };
    const objects = {
        [S]: { world, system, TicksPerSecond: 20, TicksPerDay: 24000 },
        [UI]: { uiManager: { closeAllForms(p) { N.close_forms(p._id); } } },
        [NET]: { http, beforeEvents: NET_BEFORE },
        [ADM]: { variables, secrets, transferPlayer, beforeEvents: { asyncPlayerJoin: new Signal("AdminBeforeEvents", "asyncPlayerJoin") } },
        [GT]: {},
    };
    const implemented = [];
    // 手で作ったクラスで、データの欄をその物ごとに持つもの（constructor で入れる。prototype には無いので下の調べで見えない）。
    // 12/8 に 1 つずつ作りを確かめた: BlockVolume は this.from/to、CustomCommandOrigin・CommandResult は defineProperty、
    // エラーの reason は karoErrClass/errors の fields、Trigger・Spline・AimAssist の設定は constructor で入れる
    const OWN_FIELDS = new Set(["BlockVolume.from", "BlockVolume.to", "CustomCommandOrigin.initiator", "CustomCommandOrigin.sourceBlock", "CustomCommandOrigin.sourceEntity", "CustomCommandOrigin.sourceType",
        "CommandResult.successCount", "Trigger.eventName", "LinearSpline.controlPoints", "CatmullRomSpline.controlPoints",
        "AimAssistCategorySettings.defaultBlockPriority", "AimAssistCategorySettings.defaultEntityPriority", "AimAssistPresetSettings.defaultItemSettings", "AimAssistPresetSettings.handSettings",
        "TickingAreaError.reason", "NamespaceNameError.reason", "CustomComponentNameError.reason", "CustomCommandError.reason",
        // server-admin（82-admin.js）・server-net（81-net.js）
        "AsyncPlayerJoinBeforeEvent.name", "AsyncPlayerJoinBeforeEvent.persistentId", "DedicatedServerUtils.allowList", "DedicatedServerUtils.levelStorage",
        "LevelStorageQuerySnapshotFile.fileName", "LevelStorageQuerySnapshotFile.fileSize",
        "HttpHeader.key", "HttpHeader.value", "HttpRequest.body", "HttpRequest.headers", "HttpRequest.method", "HttpRequest.timeout", "HttpRequest.uri",
        "WebSocketClient.afterEvents", "WebSocketClientReceiveAfterEvent.message", "InternalHttpRequestError.errorCode", "InternalHttpRequestError.errorMessage",
        "InternalWebSocketError.errorCode", "InternalWebSocketError.errorMessage", "RequestBodyTooLargeError.maxBytes", "RequestBodyTooLargeError.providedBytes",
        "UriNotAllowedError.uri", "WebSocketConnectionFailedError.uri", "WebSocketLimitExceededError.connectedSockets", "WebSocketLimitExceededError.maxConcurrentConnections",
        "WebSocketClientAfterEvents.close", "WebSocketClientAfterEvents.message", "AdminBeforeEvents.asyncPlayerJoin", "NetworkBeforeEvents.packetReceive", "NetworkBeforeEvents.packetSend",
        "PacketReceivedBeforeEvent.cancel", "PacketReceivedBeforeEvent.packetId", "PacketReceivedBeforeEvent.packetSize", "PacketReceivedBeforeEvent.sender",
        "PacketSendBeforeEvent.cancel", "PacketSendBeforeEvent.packetId", "PacketSendBeforeEvent.recipients"]);
    const mods = {};
    for (const [mod, d] of Object.entries(API)) {
        const M = {};
        const made = { ...(handmade[mod] ?? {}), ...(EXPORT[mod] ?? {}) };
        // クラス: 手で作ったものはそのまま（足りないメンバーだけ「未実装」）、無いものは丸ごと「未実装」
        const order = Object.keys(d.c);
        const build = (name) => {
            if (M[name]) return M[name];
            const [ext, members] = d.c[name];
            let C = made[name];
            if (!C) {
                const Base = ext && d.c[ext] ? build(ext) : ext === "Error" ? Error : null;
                const priv = members.constructor === "x";
                C = Base
                    ? { [name]: class extends Base { constructor(...a) { super(...a); if (!priv) missing(`${name}.constructor`); } } }[name]
                    : { [name]: class { constructor(...a) { if (!priv) missing(`${name}.constructor`); this._args = a; } } }[name];
                C[STUB] = true;
            } else implemented.push(`${mod}:${name}`);
            for (const [m, k] of Object.entries(members)) {
                if (m === "constructor") continue;
                const key = `${name}.${m}`;
                const target = k === "s" || k === "t" ? C : C.prototype;
                if (m in target || (m === "[Symbol.iterator]" && Symbol.iterator in target)) { if (!C[STUB]) implemented.push(`${mod}:${key}`); continue; }
                if (!C[STUB] && OWN_FIELDS.has(key)) { implemented.push(`${mod}:${key}`); continue; }
                if (k === "m" || k === "s") Object.defineProperty(target, m, { value: function () { missing(key); return undefined; }, writable: true, configurable: true });
                else {
                    // 代入はその物の値として持つ（手で作ったクラスのデータの欄・イベントの cancel など）。作っていないクラスへの代入だけ数える
                    const auto = !!C[STUB];
                    Object.defineProperty(target, m, {
                        get() { missing(key); return undefined; },
                        set(v) { if (auto) missing(key + "="); Object.defineProperty(this, m, { value: v, writable: true, enumerable: true, configurable: true }); },
                        configurable: true,
                    });
                }
            }
            // BDS 1.26.70.3 の prototype のメンバーは全部 enumerable（for in で名前が出る。12/22 に全クラスで確かめた）
            for (const m of Object.keys(members)) {
                if (m === "constructor") continue;
                const d = Object.getOwnPropertyDescriptor(C.prototype, m);
                if (d && !d.enumerable && d.configurable) { d.enumerable = true; Object.defineProperty(C.prototype, m, d); }
            }
            M[name] = C;
            return C;
        };
        for (const n of order) build(n);
        for (const [n, v] of Object.entries(enums[mod])) { M[n] = v; implemented.push(`${mod}:${n}`); }
        for (const n of d.f) {
            if ((EXPORT_OBJ[mod]?.[n] ?? objects[mod]?.[n])) { M[n] = (EXPORT_OBJ[mod]?.[n] ?? objects[mod]?.[n]); implemented.push(`${mod}:${n}`); }
            else M[n] = function () { missing(n); return undefined; };
        }
        for (const n of d.v) {
            if ((EXPORT_OBJ[mod]?.[n] ?? objects[mod]?.[n]) !== undefined) { M[n] = (EXPORT_OBJ[mod]?.[n] ?? objects[mod]?.[n]); implemented.push(`${mod}:${n}`); }
            else M[n] = new Proxy({}, { get(_, p) { if (typeof p === "symbol" || p === "then") return undefined; missing(`${n}.${String(p)}`); return () => undefined; } });
        }
        // 手で作ったが api.json に無いもの（内部用）は出さない
        mods[mod] = M;
    }
    // world・system のメンバーのうち作ったもの（World.getPlayers など）
    for (const ev of EMITTED) implemented.push(`${S}:${ev}`);
    Object.defineProperty(g, "__karo_mods", { value: mods });
    g.__karo_implemented = () => implemented.join("\n");
