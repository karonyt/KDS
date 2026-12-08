// ScriptAPI の JS 側の一部（80-ui.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // ---- フォーム（@minecraft/server-ui） ----
    // クライアントへ送る JSON は BDS 1.26.66 が送るものと同じ形（12/7 に撮って確かめた。キーの並びも同じ）:
    //   ActionFormData → {"content","elements":[header/label/divider/button…] か null,"title","type":"form"}
    //     ボタンの画像は {"data","type":"path"}（BDS は URL でも "path"）、無ければ null。divider は {"text":"","type":"divider"}
    //   ModalFormData → {"content":[…],"icon":null,("submit"),"title","type":"custom_form"}
    //     slider は min/max/step と "timeout":100、default・tooltip は渡されたときだけ
    //   MessageFormData → {"button1","button2","content","title","type":"modal"}
    // 返事: action はボタンの番号、message は true → 0（button1）・false → 1（button2）、modal は並びどおり（label などは undefined）。
    // 閉じた: cancelationReason は 0 → UserClosed・1 → UserBusy（スクリプトが UserBusy のとき出し直す）。
    // 抜けた: FormRejectError（reason PlayerQuit、"Player quit before responding."）。
    const FormRejectError = karoErrClass("FormRejectError");
    const formReject = (reason) => new FormRejectError(
        reason === "PlayerQuit" ? "Player quit before responding." : reason === "ServerShutdown" ? "Server shut down before player responded." : "Malformed response.",
        { reason });
    const pendingForms = new Map(); // フォームの番号 → {res, rej, kind, extra, player}
    function showForm(player, json, kind, extra) {
        return new Promise((res, rej0) => {
            if (!(player instanceof Player) || !player.isValid) { rej0(new KaroError("Player is not valid")); return; }
            // ほかの部品（99-hooks.js の playerLeave）が reason だけ付けた Error で断っても、FormRejectError にそろえる
            const rej = (e) => rej0(e instanceof FormRejectError || !e?.reason ? e : formReject(e.reason));
            const id = N.form(player._id, JSON.stringify(json));
            pendingForms.set(id, { res, rej, kind, extra, player: player._id });
        });
    }
    class FormResponse {
        constructor(o) { for (const [k, v] of Object.entries(o)) Object.defineProperty(this, k, { value: v, enumerable: true }); }
    }
    // 無い欄も undefined の自分の値として持つ（読まれても「未実装」に数えない）
    class ActionFormResponse extends FormResponse { constructor(o) { super({ cancelationReason: undefined, selection: undefined, ...o }); } }
    class MessageFormResponse extends FormResponse { constructor(o) { super({ cancelationReason: undefined, selection: undefined, ...o }); } }
    class ModalFormResponse extends FormResponse { constructor(o) { super({ cancelationReason: undefined, formValues: undefined, ...o }); } }

    class ActionFormData {
        constructor() { this._t = ""; this._b = ""; this._el = []; }
        title(t) { this._t = formText(t); return this; }
        body(t) { this._b = formText(t); return this; }
        button(t, icon) { this._el.push({ image: icon ? { data: String(icon), type: "path" } : null, text: formText(t), type: "button" }); return this; }
        divider() { this._el.push({ text: "", type: "divider" }); return this; }
        header(t) { this._el.push({ text: formText(t), type: "header" }); return this; }
        label(t) { this._el.push({ text: formText(t), type: "label" }); return this; }
        show(p) {
            return showForm(p, { content: this._b, elements: this._el.length ? this._el : null, title: this._t, type: "form" }, "action");
        }
    }
    class MessageFormData {
        constructor() { this._t = ""; this._b = ""; this._1 = ""; this._2 = ""; }
        title(t) { this._t = formText(t); return this; }
        body(t) { this._b = formText(t); return this; }
        button1(t) { this._1 = formText(t); return this; }
        button2(t) { this._2 = formText(t); return this; }
        show(p) { return showForm(p, { button1: this._1, button2: this._2, content: this._b, title: this._t, type: "modal" }, "message"); }
    }
    class ModalFormData {
        constructor() { this._t = ""; this._c = []; this._submit = undefined; }
        title(t) { this._t = formText(t); return this; }
        textField(label, ph, o) {
            const e = {};
            if (o?.defaultValue !== undefined) e.default = formText(o.defaultValue);
            e.placeholder = formText(ph); e.text = formText(label);
            if (o?.tooltip !== undefined) e.tooltip = formText(o.tooltip);
            e.type = "input";
            this._c.push(e); return this;
        }
        toggle(label, o) {
            const e = {};
            if (o?.defaultValue !== undefined) e.default = !!o.defaultValue;
            e.text = formText(label);
            if (o?.tooltip !== undefined) e.tooltip = formText(o.tooltip);
            e.type = "toggle";
            this._c.push(e); return this;
        }
        slider(label, min, max, o) {
            const e = {};
            if (o?.defaultValue !== undefined) e.default = o.defaultValue;
            e.max = max; e.min = min; e.step = o?.valueStep ?? 1; e.text = formText(label); e.timeout = 100;
            if (o?.tooltip !== undefined) e.tooltip = formText(o.tooltip);
            e.type = "slider";
            this._c.push(e); return this;
        }
        dropdown(label, items, o) {
            const e = {};
            if (o?.defaultValueIndex !== undefined) e.default = o.defaultValueIndex;
            e.options = [...items].map(formText); e.text = formText(label);
            if (o?.tooltip !== undefined) e.tooltip = formText(o.tooltip);
            e.type = "dropdown";
            this._c.push(e); return this;
        }
        label(t) { this._c.push({ text: formText(t), type: "label" }); return this; }
        header(t) { this._c.push({ text: formText(t), type: "header" }); return this; }
        divider() { this._c.push({ text: "", type: "divider" }); return this; }
        submitButton(t) { this._submit = formText(t); return this; }
        show(p) {
            const j = { content: this._c, icon: null };
            if (this._submit !== undefined) j.submit = this._submit;
            j.title = this._t; j.type = "custom_form";
            return showForm(p, j, "modal", this._c.map((c) => c.type));
        }
    }
    g.__karo_form_done = function (id, data, cancel) {
        const f = pendingForms.get(id);
        if (!f) return;
        pendingForms.delete(id);
        if (cancel === -2) { f.rej(formReject("PlayerQuit")); return; }
        if (data === null || data === undefined) {
            const R = f.kind === "action" ? ActionFormResponse : f.kind === "message" ? MessageFormResponse : ModalFormResponse;
            f.res(new R({ canceled: true, cancelationReason: cancel === 1 ? "UserBusy" : "UserClosed" }));
            return;
        }
        let v;
        try { v = JSON.parse(data); } catch { f.rej(formReject("MalformedResponse")); return; }
        if (v === null) {
            const R = f.kind === "action" ? ActionFormResponse : f.kind === "message" ? MessageFormResponse : ModalFormResponse;
            f.res(new R({ canceled: true, cancelationReason: "UserClosed" }));
            return;
        }
        if (f.kind === "action") f.res(new ActionFormResponse({ canceled: false, selection: typeof v === "number" ? v : undefined }));
        else if (f.kind === "message") f.res(new MessageFormResponse({ canceled: false, selection: v === true ? 0 : 1 }));
        else {
            const vals = Array.isArray(v) ? v : [];
            f.res(new ModalFormResponse({ canceled: false, formValues: f.extra.map((t, i) => (t === "label" || t === "header" || t === "divider" ? undefined : vals[i] ?? undefined)) }));
        }
    };
    class UIManager {
        // ClientboundCloseForm を送る。約束はクライアントの返事（閉じた）で決まる（BDS と同じ）
        closeAllForms(p) { if (p instanceof Player && p.isValid) N.close_forms(p._id); }
    }
    const uiManager = new UIManager();
    exportApi(UI, { ActionFormData, MessageFormData, ModalFormData, FormResponse, ActionFormResponse, MessageFormResponse, ModalFormResponse, FormRejectError, UIManager });
    exportObj(UI, { uiManager });
