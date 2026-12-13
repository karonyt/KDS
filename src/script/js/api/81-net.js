// ScriptAPI の JS 側の一部（81-net.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // ---- 通信（@minecraft/server-net） ----
    // **宛先は KARO_SCRIPT_NET_ALLOW にあるものだけ**（Rust 側で止める）。止めたら UriNotAllowedError で断る。
    // 失敗の種類と文は BDS 1.26.66 で確かめた: 形の悪い URI → MalformedUriError、届かない → InternalHttpRequestError / InternalWebSocketError、
    // 閉じたあとの send・close → WebSocketNotConnectedError。
    const NetErr = {};
    for (const n of ["HttpRequestLimitExceededError", "InternalHttpRequestError", "InternalWebSocketError", "MalformedUriError", "RequestBodyTooLargeError",
        "TLSOnlyError", "UriNotAllowedError", "WebSocketConnectionFailedError", "WebSocketLimitExceededError", "WebSocketNotConnectedError"]) NetErr[n] = karoErrClass(n);
    const schemeOf = (uri) => { const m = /^([A-Za-z][A-Za-z0-9+.-]*):\/\//.exec(String(uri)); return m ? m[1].toLowerCase() : ""; };
    const badScheme = (uri, ok) => {
        const s = schemeOf(uri);
        return ok.includes(s) ? null : new NetErr.MalformedUriError(`Supported URI schemes are '${ok[0]}' and '${ok[1]}', the value '${s}' provided is invalid.`);
    };
    // 文言の URI は「?」から後（token などが入る）を伏せる。ログに出ても漏れないように
    // 道と問いは隠す（Discord の webhook など道にトークンが入るものがある）
    const hideQuery = (uri) => String(uri).replace(/^([a-z]+:\/\/[^/?]+)[/?].*$/i, "$1/…");
    const notAllowed = (uri) => new NetErr.UriNotAllowedError(`The URI '${hideQuery(uri)}' is not in the allowed list.`, { uri: String(uri) });
    const MAX_BODY = 16 << 20;
    const MAX_HTTP = 64;
    // 失敗の欄（BDS の d.ts の名前。中身は投げるときに入れる）
    for (const [n, fs] of [["HttpRequestLimitExceededError", ["inFlightRequests", "maxConcurrentRequests"]], ["WebSocketConnectionFailedError", ["errorCode", "uri"]]])
        for (const f of fs) errField(NetErr[n].prototype, f, 0);

    // ---- http ----
    const pendingHttp = new Map(); // 番号 → {res, rej, req}
    class HttpHeader {
        constructor(key, value) { this.key = key; this.value = value; }
    }
    class HttpRequest {
        constructor(uri) { this.uri = uri; this.method = "Get"; this.body = ""; this.headers = []; this.timeout = 10; }
        addHeader(k, v) { this.headers.push(new HttpHeader(k, v)); return this; }
        setBody(b) { this.body = b; return this; }
        setHeaders(h) { this.headers = h; return this; }
        setMethod(m) { this.method = m; return this; }
        setTimeout(t) { this.timeout = t; return this; }
    }
    class HttpResponse {
        constructor(o) { Object.defineProperty(this, "_o", { value: o }); }
        get body() { return this._o.body; }
        get headers() { return this._o.headers; }
        get request() { return this._o.request; }
        get status() { return this._o.status; }
    }
    // 見出しの値: 文字はそのまま、SecretString は Rust で中身を入れる（82-admin.js の secretRef）
    const headerValue = (v) => (v instanceof SecretString ? secretRef(v) : String(v ?? ""));
    class HttpClient {
        request(req) {
            const bad = badScheme(req?.uri, ["https", "http"]);
            if (bad) return Promise.reject(bad);
            const body = String(req.body ?? "");
            if (body.length > MAX_BODY) return Promise.reject(new NetErr.RequestBodyTooLargeError(`Request body is too large.`, { maxBytes: MAX_BODY, providedBytes: body.length }));
            // 同時に待てる数（BDS の HttpRequestLimitExceededError）
            if (pendingHttp.size >= MAX_HTTP) return Promise.reject(new NetErr.HttpRequestLimitExceededError("Too many concurrent HTTP requests.", { inFlightRequests: pendingHttp.size, maxConcurrentRequests: MAX_HTTP }));
            return new Promise((res, rej) => {
                const hs = (req.headers ?? []).map((h) => [String(h.key), headerValue(h.value)]);
                const id = N.http(String(req.method ?? "Get"), String(req.uri), JSON.stringify(hs), body, +req.timeout || 10);
                pendingHttp.set(id, { res, rej, req });
            });
        }
        get(uri) { return this.request(new HttpRequest(uri)); }
        cancelAll(reason) { for (const [, p] of pendingHttp) p.rej(new KaroError(String(reason))); pendingHttp.clear(); }
    }
    const http = new HttpClient();
    g.__karo_http_done = function (id, status, body, headers) {
        const p = pendingHttp.get(id);
        if (!p) return;
        pendingHttp.delete(id);
        if (status === -1) { p.rej(notAllowed(p.req.uri)); return; }
        if (status < 0) {
            const [code, msg] = String(body).split("\t");
            p.rej(new NetErr.InternalHttpRequestError(`Internal HTTP error occurred with message '${msg}' and code ${code}.`, { errorCode: Number(code), errorMessage: msg }));
            return;
        }
        const hs = JSON.parse(headers || "[]").map(([k, v]) => new HttpHeader(k, v));
        p.res(new HttpResponse({ body, headers: hs, request: p.req, status }));
    };

    // ---- WebSocket ----
    // Rust（host/net.rs の ws）が別スレッドでつなぎ、出来事を溜める。開いている間だけ毎 tick 取りに行く（mod.rs には足さない）。
    class WsSignal {
        constructor() { this._subs = []; }
        subscribe(cb) { if (typeof cb !== "function") throw new TypeError("callback is not a function"); this._subs.push(cb); return cb; }
        unsubscribe(cb) { this._subs = this._subs.filter((x) => x !== cb); }
        _fire(ev) {
            for (const cb of this._subs.slice()) {
                try { const r = cb(ev); if (r && typeof r.then === "function") r.then(undefined, (e) => console.error("[WebSocketClient]", e)); }
                catch (e) { console.error("[WebSocketClient]", e); }
            }
        }
    }
    class CloseAfterEventSignal extends WsSignal {}
    class MessageAfterEventSignal extends WsSignal {}
    class WebSocketClientAfterEvents {
        constructor() {
            Object.defineProperty(this, "close", { value: new CloseAfterEventSignal(), enumerable: true });
            Object.defineProperty(this, "message", { value: new MessageAfterEventSignal(), enumerable: true });
        }
    }
    class WebSocketClientReceiveAfterEvent { constructor(m) { Object.defineProperty(this, "message", { value: m, enumerable: true }); } }
    class WebSocketClientCloseAfterEvent { constructor(r) { Object.defineProperty(this, "reason", { value: r, enumerable: true }); } }
    const notConnected = () => new NetErr.WebSocketNotConnectedError("This web socket is not connected.");
    class WebSocketClient {
        constructor(id) {
            Object.defineProperty(this, "_ws", { value: id });
            Object.defineProperty(this, "_open", { value: false, writable: true });
            Object.defineProperty(this, "afterEvents", { value: new WebSocketClientAfterEvents(), enumerable: true });
        }
        get isOpen() { return this._open; }
        send(payload) {
            if (!this._open) throw notConnected();
            const s = String(payload);
            if (s.length > MAX_BODY) throw new NetErr.RequestBodyTooLargeError("Request body is too large.", { maxBytes: MAX_BODY, providedBytes: s.length });
            const r = N.ws_send(this._ws, s);
            if (r === 1) throw notConnected();
        }
        close() {
            if (!this._open) throw notConnected();
            this._open = false;
            N.ws_close(this._ws);
        }
    }
    const wsConns = new Map(); // 番号 → {client, res, rej}
    let wsRun = 0;
    function wsPoll() {
        const s = N.ws_poll();
        if (s) {
            for (const [id, kind, data] of JSON.parse(s)) {
                const c = wsConns.get(id);
                if (!c) continue;
                if (kind === "open") { c.client._open = true; c.res?.(c.client); c.res = c.rej = undefined; }
                else if (kind === "fail") {
                    wsConns.delete(id);
                    const [code, msg] = String(data).split("\t");
                    // 相手が WebSocket に切り替えなかった（21: host/net.rs の手合わせの失敗）→ WebSocketConnectionFailedError
                    if (Number(code) === 21) c.rej?.(new NetErr.WebSocketConnectionFailedError(`Web socket connection failed with code ${code}.`, { errorCode: 21, uri: c.uri }));
                    else c.rej?.(new NetErr.InternalWebSocketError(`Internal Web Socket error occurred with message '${msg}' and code ${code}.`, { errorCode: Number(code), errorMessage: msg }));
                } else if (kind === "msg") c.client.afterEvents.message._fire(new WebSocketClientReceiveAfterEvent(data));
                else if (kind === "close") {
                    wsConns.delete(id);
                    c.client._open = false;
                    c.client.afterEvents.close._fire(new WebSocketClientCloseAfterEvent(Number(data) || 0));
                }
            }
        }
        if (!wsConns.size && wsRun) { runs.delete(wsRun); wsRun = 0; }
    }
    class WebSocket {
        connect(uri) {
            const bad = badScheme(uri, ["wss", "ws"]);
            if (bad) return Promise.reject(bad);
            const id = N.ws_connect(String(uri));
            if (id === -1) return Promise.reject(notAllowed(uri));
            if (id === -2) return Promise.reject(new NetErr.WebSocketLimitExceededError("Too many web socket connections.", { connectedSockets: wsConns.size, maxConcurrentConnections: wsConns.size }));
            return new Promise((res, rej) => {
                wsConns.set(id, { client: new WebSocketClient(id), res, rej, uri: String(uri) });
                if (!wsRun) wsRun = schedule(wsPoll, 1, 1);
            });
        }
    }
    const websocket = new WebSocket();
    // server-net の beforeEvents（packetReceive は 99-hooks.js が出す）
    class PacketReceiveBeforeEventSignal extends Signal { constructor() { super("NetworkBeforeEvents", "packetReceive"); } }
    class PacketSendBeforeEventSignal extends Signal { constructor() { super("NetworkBeforeEvents", "packetSend"); } }
    class NetworkBeforeEvents {
        constructor() {
            Object.defineProperty(this, "packetReceive", { value: new PacketReceiveBeforeEventSignal(), enumerable: true });
            Object.defineProperty(this, "packetSend", { value: new PacketSendBeforeEventSignal(), enumerable: true });
        }
    }
    // 出来事（cancel = true でそのパケットを捨てる。packetReceive は受けたとき、packetSend は送る直前）
    class PacketReceivedBeforeEvent {
        constructor(id, size, sender) { this.cancel = false; Object.defineProperty(this, "packetId", { value: id, enumerable: true }); Object.defineProperty(this, "packetSize", { value: size, enumerable: true }); Object.defineProperty(this, "sender", { value: sender, enumerable: true }); }
    }
    class PacketSendBeforeEvent {
        constructor(id, size, to) { this.cancel = false; Object.defineProperty(this, "packetId", { value: id, enumerable: true }); Object.defineProperty(this, "packetSize", { value: size }); Object.defineProperty(this, "recipients", { value: to, enumerable: true }); }
    }
    const NET_BEFORE = new NetworkBeforeEvents();

    exportApi(NET, { HttpClient, HttpHeader, HttpRequest, HttpResponse, WebSocket, WebSocketClient, WebSocketClientAfterEvents, CloseAfterEventSignal, MessageAfterEventSignal,
        WebSocketClientReceiveAfterEvent, WebSocketClientCloseAfterEvent,
        NetworkBeforeEvents, PacketReceiveBeforeEventSignal, PacketSendBeforeEventSignal, PacketReceivedBeforeEvent, PacketSendBeforeEvent, ...NetErr });
    exportObj(NET, { http, websocket });
