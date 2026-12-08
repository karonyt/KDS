// karo-server の ScriptAPI の試験（gt-join scriptef）: 通信（http・WebSocket）・管理（variables・secrets・asyncPlayerJoin）・UI・コマンド。
// 結果は「KE:<名前> <JSON>」でプレイヤーへ返す（入る前のものは溜めて、入ったら返す）。
// 期待する値の多くは BDS 1.26.66 で同じことをして撮ったもの（PLAN の ScriptAPI の節）。
// 宛先（run-ef.sh）: 偽の Core 127.0.0.1:39389・偽の WS 127.0.0.1:39388（許す）、見張り 127.0.0.1:39387（許さない）、127.0.0.1:39384（許すが誰も待たない）。
import { world, system, CommandPermissionLevel, CustomCommandParamType, CustomCommandStatus, Player } from "@minecraft/server";
import { ActionFormData, ModalFormData, MessageFormData, FormCancelationReason, FormRejectError, uiManager } from "@minecraft/server-ui";
import { http, HttpRequest, HttpHeader, HttpRequestMethod, websocket, UriNotAllowedError } from "@minecraft/server-net";
import { variables, secrets, beforeEvents as adminBefore, SecretString } from "@minecraft/server-admin";

const early = [];
let player;
const out = (k, v) => {
    let s;
    try { s = JSON.stringify(v); } catch { s = String(v); }
    if (player?.isValid) player.sendMessage(`KE:${k} ${s}`);
    else early.push(`KE:${k} ${s}`);
    console.warn(`KE:${k} ${s}`);
};
const E = (e) => ({ name: e?.name, message: e?.message, reason: e?.reason, code: e?.errorCode, emsg: e?.errorMessage, keys: e && typeof e === "object" ? Object.keys(e) : [] });
const T = (k, f) => { try { out(k, { ok: f() }); } catch (e) { out(k, { err: E(e) }); } };

system.beforeEvents.startup.subscribe((ev) => {
    const r = ev.customCommandRegistry;
    T("reg.enum", () => r.registerEnum("kef:color", ["red", "blue", "light_green"]));
    T("reg.enum.nons", () => r.registerEnum("color2", ["a"]));
    T("reg.types", () => r.registerCommand({
        name: "kef:types", description: "all types", permissionLevel: CommandPermissionLevel.Any,
        mandatoryParameters: [
            { name: "i", type: CustomCommandParamType.Integer }, { name: "f", type: CustomCommandParamType.Float },
            { name: "b", type: CustomCommandParamType.Boolean }, { name: "loc", type: CustomCommandParamType.Location },
            { name: "pl", type: CustomCommandParamType.PlayerSelector }, { name: "en", type: CustomCommandParamType.EntitySelector },
        ],
        optionalParameters: [{ name: "s", type: CustomCommandParamType.String }],
    }, (o, i, f, b, loc, pl, en, s) => {
        out("cb.types", { src: o.sourceType, i, f, b, loc: [loc.x, loc.y, loc.z].map((v) => Math.round(v * 10) / 10), pl: pl.map((x) => x instanceof Player), en: en.length > 0, s });
        return { status: CustomCommandStatus.Success, message: "types ok" };
    }));
    T("reg.types2", () => r.registerCommand({
        name: "kef:types2", description: "types 2", permissionLevel: CommandPermissionLevel.Any,
        mandatoryParameters: [{ name: "bt", type: CustomCommandParamType.BlockType }, { name: "it", type: CustomCommandParamType.ItemType },
            { name: "et", type: CustomCommandParamType.EntityType }, { name: "kef:color", type: CustomCommandParamType.Enum }],
        optionalParameters: [{ name: "n", type: CustomCommandParamType.Integer }, { name: "rest", type: CustomCommandParamType.String }],
    }, (o, bt, it, et, c, n, rest) => { out("cb.types2", { src: o.sourceType, bt: bt.id, it: it.id, et: et.id, c, n, rest }); return undefined; }));
    T("reg.pick", () => r.registerCommand({ name: "kef:pick", description: "pick", permissionLevel: CommandPermissionLevel.Any, mandatoryParameters: [{ name: "c", type: CustomCommandParamType.Enum, enumName: "kef:color" }] }, () => undefined));
    T("reg.gd", () => r.registerCommand({ name: "kef:gd", description: "gd", permissionLevel: CommandPermissionLevel.GameDirectors }, () => undefined));
    T("reg.admin", () => r.registerCommand({ name: "kef:admin", description: "admin cheat", permissionLevel: CommandPermissionLevel.Admin, cheatsRequired: true }, () => undefined));
    T("reg.owner", () => r.registerCommand({ name: "kef:owner", description: "owner", permissionLevel: CommandPermissionLevel.Owner, cheatsRequired: false }, () => undefined));
    T("reg.nons", () => r.registerCommand({ name: "nonamespace", description: "x", permissionLevel: 0 }, () => undefined));
    T("reg.dup", () => r.registerCommand({ name: "kef:gd", description: "dup", permissionLevel: 0 }, () => undefined));
    T("reg.missingenum", () => r.registerCommand({ name: "kef:me", description: "x", permissionLevel: 0, mandatoryParameters: [{ name: "kef:nosuch", type: CustomCommandParamType.Enum }] }, () => undefined));
    T("reg.mc", () => r.registerCommand({ name: "minecraft:kefx", description: "x", permissionLevel: 0 }, () => undefined));
    T("reg.limit", () => r.registerCommand({ name: "kef:many", description: "x", permissionLevel: 0, mandatoryParameters: Array.from({ length: 9 }, (_, i) => ({ name: "p" + i, type: CustomCommandParamType.Integer })) }, () => undefined));
    T("reg.fail", () => r.registerCommand({ name: "kef:fail", description: "fail", permissionLevel: 0, cheatsRequired: false }, () => ({ status: CustomCommandStatus.Failure, message: "fail msg" })));
    T("reg.throw", () => r.registerCommand({ name: "kef:throw", description: "throw", permissionLevel: 0, cheatsRequired: false }, () => { throw new Error("boom"); }));
    T("reg.run", () => r.registerCommand({ name: "kef:run", description: "run in cb", permissionLevel: 0, cheatsRequired: false }, (o) => {
        try { o.sourceEntity?.runCommand("say incb"); out("cb.run", "no error"); } catch (e) { out("cb.run", E(e)); }
        return undefined;
    }));
});

system.afterEvents.scriptEventReceive.subscribe((ev) => out("se", { id: ev.id, message: ev.message, sourceType: ev.sourceType, ent: ev.sourceEntity?.typeId }));
system.afterEvents.scriptEventReceive.subscribe((ev) => out("se.filtered", ev.id), { namespaces: ["kefonly"] });

let apj = null;
world.afterEvents.worldLoad.subscribe(() => {
    adminBefore.asyncPlayerJoin.subscribe(async (ev) => {
        const t0 = system.currentTick;
        apj = { name: ev.name, pidType: typeof ev.persistentId, valid: ev.isValid(), keys: Object.keys(ev) };
        if (ev.name === "KefBanned") { ev.disallowJoin("kef banned"); return; }
        await system.waitTicks(10);
        apj.waited = system.currentTick - t0 >= 10;
        apj.valid2 = ev.isValid();
    });
    const d = world.getDimension("overworld");
    T("rc.say", () => d.runCommand("say hi").successCount);
    T("rc.slash", () => d.runCommand("/say slash").successCount);
    T("rc.unknown", () => d.runCommand("nosuchcmd 1 2").successCount);
    T("rc.nomatch", () => d.runCommand("tp @e[type=pig] 0 100 0").successCount);
    T("rc.custom.fail", () => d.runCommand("kef:fail").successCount);
    T("rc.custom.throw", () => d.runCommand("kef:throw").successCount);
    T("rc.custom2", () => d.runCommand("kef:types2 stone diamond pig light_green 5 rest").successCount);
    T("rc.custom.extra", () => d.runCommand("kef:types2 stone diamond pig red 5 rest of it").successCount);
    T("rc.custom.softenum", () => d.runCommand("kef:types2 stone diamond pig purple").successCount);
    T("rc.custom.badint", () => d.runCommand("kef:types 1.5 2 true 1 2 3 @a @e").successCount);
    T("rc.custom.missing", () => d.runCommand("kef:types 1").successCount);
    T("rc.custom.short", () => d.runCommand("types2 stone diamond pig red").successCount);
    T("rc.custom.baditem", () => d.runCommand("kef:types2 stone nosuchitem_kef pig red").successCount);
    T("rc.se", () => d.runCommand("scriptevent kef:a hello there").successCount);
    T("rc.se.nons", () => d.runCommand("scriptevent nons hi").successCount);
    T("sse", () => system.sendScriptEvent("kef:b", "msg b"));
    T("sse.filtered", () => system.sendScriptEvent("kefonly:c", "msg c"));
    T("sse.nons", () => system.sendScriptEvent("nons", "x"));
    T("sse.mc", () => system.sendScriptEvent("minecraft:y", "x"));
    T("vars.names", () => variables.names);
    T("vars.get", () => variables.get("kt_value"));
    T("vars.none", () => variables.get("nosuch") === undefined);
    T("secrets.names", () => secrets.names);
    T("secrets.get", () => { const s = secrets.get("kef_secret"); return { s: String(s), j: JSON.stringify(s), keys: Object.keys(s ?? {}), inst: s instanceof SecretString }; });
    T("secrets.none", () => secrets.get("nosuch") === undefined);
});

function netTests() {
    const hreq = (k, req) => http.request(req).then((r) => out(k, { status: r.status, body: r.body }), (e) => out(k, { rej: E(e), uriNA: e instanceof UriNotAllowedError }));
    const r1 = new HttpRequest("http://127.0.0.1:39389/kef/post?x=1");
    r1.method = HttpRequestMethod.Post; r1.body = "{\"a\":1}"; r1.headers = [new HttpHeader("Content-Type", "application/json")]; r1.timeout = 2;
    hreq("http.post", r1);
    hreq("http.put", new HttpRequest("http://127.0.0.1:39389/kef/put").setMethod(HttpRequestMethod.Put).setBody("pp"));
    http.get("http://127.0.0.1:39389/kef/get").then((r) => out("http.get", { status: r.status, body: r.body }), (e) => out("http.get", { rej: E(e) }));
    hreq("http.blocked", new HttpRequest("http://127.0.0.1:39387/never"));
    hreq("http.blocked2", new HttpRequest("http://core.invalid:28901/api/x"));
    hreq("http.refused", new HttpRequest("http://127.0.0.1:39384/none"));
    hreq("http.bad", new HttpRequest("not a url"));
    // secret は見出しで相手に届く（偽の WS の /headers が見出しを返す）
    const r2 = new HttpRequest("http://127.0.0.1:39388/headers").addHeader("X-Sec", secrets.get("kef_secret")).addHeader("X-Lit", new SecretString("lit"));
    http.request(r2).then((r) => { const h = JSON.parse(r.body); out("http.secret", { sec: h["x-sec"], lit: h["x-lit"] }); }, (e) => out("http.secret", { rej: E(e) }));
    const wsc = (k, uri, fn) => websocket.connect(uri).then((c) => { out(k, { isOpen: c.isOpen, keys: Object.keys(c) }); fn?.(c); }, (e) => out(k, { rej: E(e), uriNA: e instanceof UriNotAllowedError }));
    const msgs = [];
    wsc("ws.ok", "ws://127.0.0.1:39388/kef", (c) => {
        c.afterEvents.message.subscribe((ev) => {
            msgs.push(ev.message);
            if (msgs.length === 4) { out("ws.msgs", msgs); c.send("close"); }
        });
        c.afterEvents.close.subscribe((ev) => {
            out("ws.close", { reason: ev.reason, isOpen: c.isOpen });
            T("ws.sendAfterClose", () => c.send("x"));
        });
        c.send("hello");
        c.send("push");
    });
    wsc("ws.self", "ws://127.0.0.1:39388/self", (c) => {
        c.afterEvents.close.subscribe((ev) => out("ws.self.close", { reason: ev.reason, isOpen: c.isOpen }));
        system.runTimeout(() => { c.close(); out("ws.self.after", { isOpen: c.isOpen }); T("ws.self.closeAgain", () => c.close()); }, 5);
    });
    wsc("ws.blocked", "ws://127.0.0.1:39387/never");
    wsc("ws.refused", "ws://127.0.0.1:39384/none");
    wsc("ws.http", "http://127.0.0.1:39388/x");
}

function formTests(p) {
    const res = (k) => [(r) => out(k, { canceled: r.canceled, reason: r.cancelationReason, sel: r.selection, vals: r.formValues }), (e) => out(k, { rej: E(e), fre: e instanceof FormRejectError })];
    (async () => {
        let r = await new ActionFormData().title("AT").body("AB").header("AH").label("AL").divider().button("B1").button("B2", "textures/items/diamond")
            .button({ rawtext: [{ text: "B3" }] }, "https://example.invalid/x.png").label({ translate: "kef.key" }).show(p);
        out("form.action", { canceled: r.canceled, sel: r.selection });
        r = await new ModalFormData().title("MT").label("ML").header("MH").divider()
            .textField("TF", "PH", { defaultValue: "DV", tooltip: "TT" }).toggle("TG", { defaultValue: true, tooltip: "TGT" })
            .slider("SL", 0, 10, { valueStep: 2, defaultValue: 4, tooltip: "SLT" }).dropdown("DD", ["a", { text: "b" }], { defaultValueIndex: 1, tooltip: "DDT" })
            .submitButton("GO").show(p);
        out("form.modal", { canceled: r.canceled, vals: r.formValues });
        r = await new ModalFormData().title("M2").textField("t", "p").slider("s", 1, 5).dropdown("d", ["x"]).toggle("g").show(p);
        out("form.modal2", { canceled: r.canceled, vals: r.formValues });
        r = await new MessageFormData().title("GT").body("GB").button1("Y").button2("N").show(p);
        out("form.message", { canceled: r.canceled, sel: r.selection });
        // UserBusy なら出し直す（よくある書き方）
        let tries = 0;
        do { tries++; r = await new ActionFormData().title("busy").button("x").show(p); } while (r.canceled && r.cancelationReason === FormCancelationReason.UserBusy && tries < 5);
        out("form.busy", { tries, canceled: r.canceled, sel: r.selection });
        r = await new ActionFormData().show(p);
        out("form.empty", { canceled: r.canceled, reason: r.cancelationReason });
        const pr = new ActionFormData().title("toclose").button("x").show(p);
        system.runTimeout(() => uiManager.closeAllForms(p), 2);
        r = await pr;
        out("form.closed", { canceled: r.canceled, reason: r.cancelationReason });
    })().catch((e) => out("form.err", E(e)));
}

world.afterEvents.playerSpawn.subscribe(({ player: p, initialSpawn }) => {
    if (!initialSpawn) return;
    player = p;
    for (const s of early.splice(0)) p.sendMessage(s);
    out("apj", apj);
    T("p.rc", () => p.runCommand("say from player").successCount);
    T("p.rc.unknown", () => p.runCommand("nosuchcmd").successCount);
    T("p.rc.se", () => p.runCommand("scriptevent kef:p from player").successCount);
    T("p.rc.custom", () => p.runCommand("kef:types 1 2.5 true ~ ~1 ~ @s @e").successCount);
    T("p.rc.run", () => p.runCommand("kef:run").successCount);
    netTests();
});

world.beforeEvents.chatSend.subscribe((ev) => {
    if (ev.message === "!forms") { ev.cancel = true; const p = ev.sender; system.run(() => formTests(p)); }
});
