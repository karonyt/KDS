// ScriptAPI の JS 側の一部（83-ui-dd.js、F UI の残り）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// @minecraft/server-ui の新しい形（CustomForm・MessageBox・Observable*。BDS は DataDrivenUI のパケットで出す）を、今のフォームに置き換えて出す:
//   ボタンと文字だけ → ActionForm（"form"）。ボタンを押すと onClick を呼び、close() されなければ出し直す（画面が残るのと同じに見せる）。
//   入力（toggle・slider・dropdown・textField）がある → ModalForm（"custom_form"）。送ると Observable に値を入れる。ボタンもあれば最後に選ぶ欄を足し、選んだものの onClick を呼ぶ。
//   MessageBox → MessageForm（"modal"）。
// どれも今のフォームの JSON なので、Java 版の橋渡し（src/java/form.rs）もそのまま出せる。
    // BDS 1.26.66（2.4.0-beta、12/8 ui-probe で撮った）: Observable は型ごとの 4 つ（create は無い）。値は自分の欄に持たない（JSON は {}）。
    // setData は値が変わったときだけ呼ぶ。unsubscribe は外せたかを返す。型の違う値は TypeError
    const PlayerLeftError = karoErrClass("PlayerLeftError");
    const FormVisibilityError = karoErrClass("FormVisibilityError");
    const InvalidFormError = karoErrClass("InvalidFormError");
    const InvalidFormModificationError = karoErrClass("InvalidFormModificationError");
    const InvalidObservableError = karoErrClass("InvalidObservableError");
    const OBS = new WeakMap();
    const argc = (n, lo, hi) => { if (n < lo) throw new TypeError(`Incorrect number of arguments to function. Expected ${lo === hi ? lo : `${lo}-${hi}`}, received ${n}`); };
    const mkObs = (name, check, tname) => ({ [name]: class {
        constructor(d, o) {
            argc(arguments.length, 1, 2);
            if (!check(d)) throw new TypeError(`Native type conversion failed. Function argument [0] expected type: ${tname}`);
            OBS.set(this, { d, l: [], w: !!o?.clientWritable });
        }
        getData() { return OBS.get(this).d; }
        setData(v) {
            if (!check(v)) throw new TypeError(`Native type conversion failed. Function argument [0] expected type: ${tname}`);
            const s = OBS.get(this);
            if (v === s.d) return;
            s.d = v;
            for (const f of s.l.slice()) { try { f(v); } catch (e) { console.error(`[${name}]`, e); } }
        }
        subscribe(f) { OBS.get(this).l.push(f); return f; }
        unsubscribe(f) { const s = OBS.get(this); const n = s.l.length; s.l = s.l.filter((x) => x !== f); return s.l.length !== n; }
    } })[name];
    const ObservableBoolean = mkObs("ObservableBoolean", (v) => typeof v === "boolean", "boolean");
    const ObservableNumber = mkObs("ObservableNumber", (v) => typeof v === "number", "number");
    const ObservableString = mkObs("ObservableString", (v) => typeof v === "string", "string");
    const ObservableUIRawMessage = mkObs("ObservableUIRawMessage", (v) => v !== null && typeof v === "object", "UIRawMessage");
    // 文字の中身を、相手の設定に合わせて見せる（karo は文字の検閲をしないので、そのまま返す。BDS は相手が検閲を切っていると ["DisabledByPlayer"]）
    ObservableString.prototype.getFilteredText = function (p) { return Promise.resolve(String(OBS.get(this).d ?? "")); };
    const isObs = (v) => OBS.has(v);
    const obs = (v) => (isObs(v) ? OBS.get(v).d : v);
    const uiText = (t) => formText(obs(t));
    const visible = (o) => obs(o?.visible) !== false;
    const TEXT_T = "string | ObservableString | ObservableUIRawMessage | UIRawMessage";
    const needText = (v, i) => { if (!(typeof v === "string" || v instanceof ObservableString || v instanceof ObservableUIRawMessage || (v !== null && typeof v === "object" && !isObs(v)))) throw new TypeError(`Native variant type conversion failed. Function argument [${i}] expected type: ${TEXT_T}`); };
    const needObs = (v, C, i) => { if (!(v instanceof C)) throw new TypeError(`Native type conversion failed. Function argument [${i}] expected type: ${C.name}`); };
    const ddReject = (form, e) => (e?.reason === "PlayerQuit" ? new PlayerLeftError("Player left before the form was closed.", { formId: form._id }) : e);
    const INPUTS = new Set(["toggle", "slider", "dropdown", "textField"]);
    class CustomForm {
        constructor(p, title, o) { argc(arguments.length, 2, 3); needText(title, 1); this._p = p; this._t = title; this._el = []; this._open = false; this._closing = false; this._id = "minecraft:custom_form"; }
        _add(e) { if (this._open) throw new InvalidFormModificationError(`'${this._id}' cannot be modified because it is already showing.`, { formId: this._id }); this._el.push(e); return this; }
        button(label, onClick, o) { argc(arguments.length, 2, 3); needText(label, 0); return this._add({ k: "button", label, onClick, o }); }
        closeButton() { return this._add({ k: "_close" }); }
        divider(o) { return this._add({ k: "divider", o }); }
        header(text, o) { argc(arguments.length, 1, 2); needText(text, 0); return this._add({ k: "header", text, o }); }
        label(text, o) { argc(arguments.length, 1, 2); needText(text, 0); return this._add({ k: "label", text, o }); }
        spacer(o) { return this._add({ k: "label", text: "", o }); }
        // 画像は今のフォームに出せないので、押せるもの（onClick）はボタン、ほかは出さない
        image(src, pack, o) { argc(arguments.length, 2, 3); return o?.onClick ? this._add({ k: "button", label: "", onClick: o.onClick, o: { ...o, imageDetails: { imageSrc: src, imagePackId: pack } } }) : this._add({ k: "_image", o }); }
        multiButtonRow(buttons, o) { argc(arguments.length, 1, 2); for (const b of buttons) this._add({ k: "button", label: b.label, onClick: b.onClick, o: { ...(b.options ?? {}), visible: o?.visible ?? b.options?.visible } }); return this; }
        dropdown(label, value, items, o) { argc(arguments.length, 3, 4); needText(label, 0); needObs(value, ObservableNumber, 1); return this._add({ k: "dropdown", label, value, items: [...items], o }); }
        slider(label, value, min, max, o) { argc(arguments.length, 4, 5); needText(label, 0); needObs(value, ObservableNumber, 1); return this._add({ k: "slider", label, value, min, max, o }); }
        textField(label, text, o) { argc(arguments.length, 2, 3); needText(label, 0); needObs(text, ObservableString, 1); return this._add({ k: "textField", label, value: text, o }); }
        toggle(label, toggled, o) { argc(arguments.length, 2, 3); needText(label, 0); needObs(toggled, ObservableBoolean, 1); return this._add({ k: "toggle", label, value: toggled, o }); }
        isShowing() { return this._open; }
        close() {
            if (!this._open) throw new FormVisibilityError(`'${this._id}' cannot be closed because it is not showing.`, { formId: this._id, reason: "NotShowing" });
            this._closing = true; uiManager.closeAllForms(this._p);
        }
        show() {
            if (this._open) throw new FormVisibilityError(`'${this._id}' is already showing.`, { formId: this._id, reason: "AlreadyShowing" });
            this._open = true;
            this._closing = false;
            return new Promise((res, rej) => this._loop(res, rej));
        }
        _done(res, reason) { this._open = false; res(reason); }
        _loop(res, rej) {
            const els = this._el.filter((e) => !e.k.startsWith("_") && visible(e.o));
            const inputs = els.filter((e) => INPUTS.has(e.k));
            const buttons = els.filter((e) => e.k === "button");
            const reason = (r) => (this._closing ? "ServerClosed" : r.cancelationReason === "UserBusy" ? "UserBusy" : "ClientClosed");
            if (!inputs.length) {
                const f = new ActionFormData().title(uiText(this._t));
                for (const e of els) {
                    if (e.k === "button") f.button(uiText(e.label));
                    else if (e.k === "divider") f.divider();
                    else if (e.k === "header") f.header(uiText(e.text));
                    else f.label(uiText(e.text));
                }
                f.show(this._p).then((r) => {
                    if (r.canceled) return this._done(res, reason(r));
                    const b = buttons[r.selection];
                    if (b && obs(b.o?.disabled) !== true) { try { b.onClick?.(); } catch (e) { console.error("[CustomForm.button]", e); } }
                    // close() されなければ出し直す（BDS の画面は押しても閉じない）
                    if (this._closing || !this._p.isValid) return this._done(res, "ServerClosed");
                    system.run(() => (this._closing ? this._done(res, "ServerClosed") : this._loop(res, rej)));
                }, (e) => { this._open = false; rej(ddReject(this, e)); });
                return;
            }
            const f = new ModalFormData().title(uiText(this._t));
            const map = [];
            for (const e of els) {
                if (e.k === "button") continue;
                if (e.k === "divider") { f.divider(); map.push(null); continue; }
                if (e.k === "header") { f.header(uiText(e.text)); map.push(null); continue; }
                if (e.k === "label") { f.label(uiText(e.text)); map.push(null); continue; }
                const tip = e.o?.description !== undefined ? { tooltip: uiText(e.o.description) } : {};
                if (e.k === "toggle") f.toggle(uiText(e.label), { defaultValue: !!obs(e.value), ...tip });
                else if (e.k === "slider") f.slider(uiText(e.label), +obs(e.min), +obs(e.max), { defaultValue: +obs(e.value), valueStep: +(obs(e.o?.step) ?? 1), ...tip });
                else if (e.k === "textField") f.textField(uiText(e.label), "", { defaultValue: String(obs(e.value) ?? ""), ...tip });
                else if (e.k === "dropdown") {
                    const i = e.items.findIndex((x) => x.value === obs(e.value));
                    f.dropdown(uiText(e.label), e.items.map((x) => uiText(x.label)), { defaultValueIndex: Math.max(0, i), ...tip });
                }
                map.push(e);
            }
            if (buttons.length) { f.dropdown("", ["—", ...buttons.map((b) => uiText(b.label))], { defaultValueIndex: 0 }); map.push({ k: "_buttons" }); }
            f.show(this._p).then((r) => {
                if (r.canceled) return this._done(res, reason(r));
                const v = r.formValues ?? [];
                let pick;
                map.forEach((e, i) => {
                    if (!e || v[i] === undefined) return;
                    if (e.k === "_buttons") { pick = v[i] > 0 ? buttons[v[i] - 1] : undefined; return; }
                    if (obs(e.o?.disabled) === true || !isObs(e.value)) return;
                    if (e.k === "dropdown") e.value.setData(e.items[v[i]]?.value ?? e.value.getData());
                    else e.value.setData(v[i]);
                });
                if (pick && obs(pick.o?.disabled) !== true) { try { pick.onClick?.(); } catch (e) { console.error("[CustomForm.button]", e); } }
                this._done(res, this._closing ? "ServerClosed" : "ClientClosed");
            }, (e) => { this._open = false; rej(ddReject(this, e)); });
        }
    }
    class MessageBox {
        constructor(p, title, o) {
            argc(arguments.length, 2, 3); needText(title, 1);
            if (o !== undefined && typeof o?.showHorizontalButtons !== "boolean") throw new TypeError("Native setter cannot be assigned null or undefined. Interface property ['showHorizontalButtons'] expected type: boolean (failed parsing interface to Function argument [2]).");
            this._p = p; this._t = title; this._b = ""; this._btn = []; this._open = false; this._closing = false; this._id = "minecraft:message_box";
        }
        _set(f) { if (this._open) throw new InvalidFormModificationError(`'${this._id}' cannot be modified because it is already showing.`, { formId: this._id }); f(); return this; }
        body(t, o) { argc(arguments.length, 1, 2); needText(t, 0); return this._set(() => (this._b = t)); }
        button1(l, tip) { argc(arguments.length, 1, 2); needText(l, 0); return this._set(() => (this._btn[0] = l)); }
        button2(l, tip) { argc(arguments.length, 1, 2); needText(l, 0); return this._set(() => (this._btn[1] = l)); }
        button1WithOptions(l, o) { argc(arguments.length, 1, 2); needText(l, 0); return this._set(() => (this._btn[0] = l)); }
        button2WithOptions(l, o) { argc(arguments.length, 1, 2); needText(l, 0); return this._set(() => (this._btn[1] = l)); }
        button3WithOptions(l, o) { argc(arguments.length, 1, 2); needText(l, 0); return this._set(() => (this._btn[2] = l)); }
        isShowing() { return this._open; }
        close() {
            if (!this._open) throw new FormVisibilityError(`'${this._id}' cannot be closed because it is not showing.`, { formId: this._id, reason: "NotShowing" });
            this._closing = true; uiManager.closeAllForms(this._p);
        }
        show() {
            if (this._open) throw new FormVisibilityError(`'${this._id}' is already showing.`, { formId: this._id, reason: "AlreadyShowing" });
            this._open = true;
            this._closing = false;
            const btn = this._btn.filter((b) => b !== undefined);
            const idx = this._btn.map((b, i) => (b !== undefined ? i : -1)).filter((i) => i >= 0);
            const done = (r) => {
                this._open = false;
                if (r.canceled) return { closeReason: this._closing ? "ServerClosed" : r.cancelationReason === "UserBusy" ? "UserBusy" : "ClientClosed", selection: undefined };
                return { closeReason: "ClientClosed", selection: idx[r.selection] ?? r.selection };
            };
            const fail = (e) => { this._open = false; throw ddReject(this, e); };
            // ボタンが 2 つまでなら MessageForm（"modal"）、3 つなら ActionForm で出す
            if (btn.length <= 2) {
                const f = new MessageFormData().title(uiText(this._t)).body(uiText(this._b)).button1(uiText(btn[0] ?? "")).button2(uiText(btn[1] ?? ""));
                return f.show(this._p).then(done, fail);
            }
            const f = new ActionFormData().title(uiText(this._t)).body(uiText(this._b));
            for (const b of btn) f.button(uiText(b));
            return f.show(this._p).then(done, fail);
        }
    }
    exportApi(UI, { ObservableBoolean, ObservableNumber, ObservableString, ObservableUIRawMessage, CustomForm, MessageBox, PlayerLeftError, FormVisibilityError, InvalidFormError, InvalidFormModificationError, InvalidObservableError });
