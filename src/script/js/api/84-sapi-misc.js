// ScriptAPI の JS 側の一部（84-sapi-misc.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 2.13.0-beta 世代で増えた小さな名前（server-net・server-admin・server-ui）。BDS では撮っていない（api.json の名前だけが根拠。形・文は推測）。
    // ---- ISerializable・SerializableParseError・HttpResponse.deserialize ----
    // ISerializable は型だけの入れ物（new は TypeError）。deserialize(型) は、本文を JSON として読み、
    // 型（constructor）を渡されたらその instance に入れる（instance.deserialize(値) があればそれ、無ければ欄をそのまま写す）。
    // 読めない本文は SerializableParseError（推測）
    const SerializableParseError = karoErrClass("SerializableParseError");
    class ISerializable { constructor() { throw new TypeError("No constructor for native class 'ISerializable'."); } }
    HttpResponse.prototype.deserialize = function (type) {
        let v;
        try { v = JSON.parse(this.body); } catch (e) { throw new SerializableParseError(`Failed to parse the response body: ${e?.message ?? e}`); }
        if (typeof type !== "function") return v;
        const inst = new type();
        if (typeof inst.deserialize === "function") inst.deserialize(v);
        else if (v !== null && typeof v === "object") Object.assign(inst, v);
        else throw new SerializableParseError("Failed to deserialize: the response body is not an object.");
        return inst;
    };
    exportApi(NET, { SerializableParseError });
    exportApi(S, { ISerializable });

    // ---- server-admin: AllowList.entries・clear() ----
    // entries は名前の配列（型を撮っていない。名前だけ返す）。clear() は全員を外す
    Object.defineProperty(AllowList.prototype, "entries", { get() { return adm("allow_list")[1].map(String); }, enumerable: true, configurable: true });
    AllowList.prototype.clear = function () { for (const n of this.entries) this.remove(n); };

    // ---- server-ui: InvalidFormError.formId（作ったときの欄 { formId } を読む。無ければ 0） ----
    Object.defineProperty(InvalidFormError.prototype, "formId", { get() { return ERR_F.get(this)?.formId ?? 0; }, enumerable: true, configurable: true });
