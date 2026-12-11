// ScriptAPI の JS 側の一部（84-sapi-misc.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// 2.13.0-beta 世代で増えた小さな名前（server-net・server-admin・server-ui）。形は 2.13.0-beta.1.26.70-stable の index.d.ts（/srv/bulk/work/sapi-dts/）に合わせた。
// BDS では撮っていない（d.ts に書いていない細部は推測）。
    // ---- ISerializable・SerializableParseError・HttpResponse.deserialize ----
    // d.ts: ISerializable は private constructor の入れ物（欄なし）。HttpResponse.deserialize(identifier: string): ISerializable は
    // 「識別子（文字）の型として本文を読む」もの。どんな識別子があるかは d.ts にも書かれていない（BDS の内部の型の名前のはず）ので、KDS は
    // 本文を JSON として読み、その欄を写した ISerializable を返す（識別子は見ない）。読めない本文は SerializableParseError（未確認）
    const SerializableParseError = karoErrClass("SerializableParseError");
    class ISerializable { constructor() { throw new TypeError("No constructor for native class 'ISerializable'."); } }
    HttpResponse.prototype.deserialize = function (identifier) {
        if (typeof identifier !== "string") throw new TypeError("Native type conversion failed.\nFunction argument [0] ('identifier') expected type: string");
        let v;
        try { v = JSON.parse(this.body); } catch (e) { throw new SerializableParseError(`Failed to parse the response body: ${e?.message ?? e}`); }
        if (v === null || typeof v !== "object") throw new SerializableParseError("Failed to deserialize: the response body is not an object.");
        return Object.assign(Object.create(ISerializable.prototype), v);
    };
    exportApi(NET, { SerializableParseError });
    exportApi(S, { ISerializable });

    // ---- server-admin: AllowList.entries・clear() ----
    // entries は AllowListEntry の配列 { name, ignoresPlayerLimit }（KDS の許可リストは名前だけ。xuid は持たない・ignoresPlayerLimit はいつも false。未確認）。
    // clear() は全員を外す（外せなければ AllowListModificationError）
    Object.defineProperty(AllowList.prototype, "entries", { get() { return adm("allow_list")[1].map((n) => ({ name: String(n), ignoresPlayerLimit: false })); }, enumerable: true, configurable: true });
    AllowList.prototype.clear = function () { for (const e of this.entries) this.remove(e.name); };

    // ---- server-ui: InvalidFormError.formId（d.ts では文字。作ったときの欄 { formId } を読む。無ければ空） ----
    Object.defineProperty(InvalidFormError.prototype, "formId", { get() { return ERR_F.get(this)?.formId ?? ""; }, enumerable: true, configurable: true });
