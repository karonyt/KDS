// ScriptAPI の JS 側の一部（30-dynprop.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// ほかの部品の const / class / function はそのまま見える。
    // ---- 保存（動的プロパティ） ----
    function dpGet(owner, k) {
        const v = N.dp_get(owner, String(k));
        if (v !== null && typeof v === "object" && Array.isArray(v)) return { z: v[2], y: v[1], x: v[0] };
        return v === null ? undefined : v;
    }
    // BDS 1.26.66: 数・文字・真偽・Vector3 だけ（ほかは TypeError の同じ文）。文字は 32767 字まで
    const dpOk = (v) => { const t = typeof v; return v === undefined || v === null || t === "number" || t === "string" || t === "boolean" || (t === "object" && !Array.isArray(v) && typeof v.x === "number" && typeof v.y === "number" && typeof v.z === "number"); };
    // setDynamicProperties: 1 つでも入れられない値があれば、どれも入れずに投げる（BDS 1.26.70.3）
    function dpAll(o) { for (const v of Object.values(o)) if (!dpOk(v)) throw new TypeError("Native variant type conversion failed."); }
    function dpSet(owner, k, v) {
        const t = typeof v;
        if (!dpOk(v)) {
            throw new TypeError("Native variant type conversion failed.");
        }
        if (t === "string" && v.length > 32767) throw ierr("ArgumentOutOfBoundsError", `Unsupported or out of bounds value passed to function argument [0]: String length for dynamic property '${k}', Value: ${v.length}, Argument max: 32767`);
        if (v !== undefined && v !== null && t === "object") {
            N.dp_set(owner, String(k), [v.x, v.y, v.z]);
        } else N.dp_set(owner, String(k), v === null ? undefined : v);
    }
