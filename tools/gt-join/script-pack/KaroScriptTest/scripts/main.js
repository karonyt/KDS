// karo-server の ScriptAPI の試験（gt-join script）。結果は「KT:」で始まる文字でプレイヤーへ返す。
import { world, system, CommandPermissionLevel, CustomCommandParamType, CustomCommandStatus, ItemStack, Player } from "@minecraft/server";
import { ActionFormData, ModalFormData, MessageFormData } from "@minecraft/server-ui";
import { http, HttpRequest, HttpRequestMethod, HttpHeader } from "@minecraft/server-net";
import { variables } from "@minecraft/server-admin";
import { helper } from "./helper.js";

const say = (p, s) => p.sendMessage("KT:" + s);
let loadedAt = -1;

// 受け取られない Promise の失敗: すぐ await される失敗は出さない・誰も受け取らない失敗だけ出す（BDS と同じ。サーバーの記録で見る）
async function throwsEarly() { throw new Error("KT-early-awaited"); }
system.run(async () => { const t = throwsEarly(); try { await t; } catch { } });
system.run(() => { Promise.reject(new Error("KT-really-unhandled")); });

system.beforeEvents.startup.subscribe((ev) => {
    ev.customCommandRegistry.registerCommand({ name: "karotest:form", description: "試験のフォーム", permissionLevel: CommandPermissionLevel.Any }, (origin) => {
        const p = origin.sourceEntity;
        system.run(() => {
            new ActionFormData().title("試験").body("どれ？").button("A").button("B", "textures/items/diamond").show(p).then((r) => {
                say(p, `action ${r.canceled ? "canceled" : r.selection}`);
            });
        });
        return { status: CustomCommandStatus.Success };
    });
    ev.customCommandRegistry.registerCommand({ name: "karotest:modal", description: "試験の入力", permissionLevel: CommandPermissionLevel.Any }, (origin) => {
        const p = origin.sourceEntity;
        system.run(async () => {
            const r = await new ModalFormData().title("入力").label("説明").textField("名前", "なまえ", { defaultValue: "x" }).toggle("はい", { defaultValue: true }).slider("数", 0, 10, { valueStep: 1, defaultValue: 3 }).dropdown("色", ["赤", "青"]).show(p);
            say(p, `modal ${JSON.stringify(r.formValues)}`);
            const m = await new MessageFormData().title("確認").body("よい？").button1("はい").button2("いいえ").show(p);
            say(p, `message ${m.selection}`);
        });
        return { status: CustomCommandStatus.Success };
    });
    ev.customCommandRegistry.registerCommand(
        { name: "karotest:add", description: "足す", permissionLevel: CommandPermissionLevel.Any, mandatoryParameters: [{ name: "n", type: CustomCommandParamType.Integer }], optionalParameters: [{ name: "memo", type: CustomCommandParamType.String }] },
        (origin, n, memo) => {
            system.run(() => say(origin.sourceEntity, `add ${n + 1} ${memo ?? ""}`));
            return { status: CustomCommandStatus.Success, message: `added ${n}` };
        },
    );
});

world.afterEvents.worldLoad.subscribe(() => {
    loadedAt = system.currentTick;
    const boots = (world.getDynamicProperty("boots") ?? 0) + 1;
    world.setDynamicProperty("boots", boots);
    world.setDynamicProperty("where", { x: 1, y: 2, z: 3 });
    if (!world.scoreboard.getObjective("kt")) world.scoreboard.addObjective("kt", "KT");
    // 作っていない API（「未実装」の記録の確かめ）
    void world.structureManager;
    console.warn(`[KaroScriptTest] worldLoad tick=${loadedAt} boots=${boots} helper=${helper()}`);
});

world.afterEvents.playerSpawn.subscribe(({ player, initialSpawn }) => {
    const joins = (player.getDynamicProperty("joins") ?? 0) + 1;
    player.setDynamicProperty("joins", joins);
    say(player, `spawn ${initialSpawn} joins=${joins} boots=${world.getDynamicProperty("boots")} loaded=${loadedAt >= 0} isPlayer=${player instanceof Player} name=${player.name}`);
});

// 持ち物の枠が変わった（!inv で 5 番へエメラルド）
world.afterEvents.playerInventoryItemChange.subscribe((e) => {
    if (e.itemStack?.typeId === "minecraft:emerald") say(e.player, `invchange ${e.slot} ${e.itemStack.typeId} ${e.itemStack.amount} ${e.inventoryType} before=${e.beforeItemStack?.typeId ?? "none"}`);
});
world.afterEvents.playerJoin.subscribe(({ playerName }) => console.warn(`[KaroScriptTest] join ${playerName}`));
world.afterEvents.playerLeave.subscribe(({ playerName }) => {
    world.setDynamicProperty("leaves", (world.getDynamicProperty("leaves") ?? 0) + 1);
    console.warn(`[KaroScriptTest] leave ${playerName}`);
});
world.beforeEvents.playerLeave.subscribe(({ player }) => console.warn(`[KaroScriptTest] before leave ${player.name} valid=${player.isValid}`));

system.afterEvents.scriptEventReceive.subscribe((ev) => {
    for (const p of world.getPlayers()) say(p, `scriptevent ${ev.id} ${ev.message} ${ev.sourceEntity ? "player" : "server"}`);
});

world.beforeEvents.chatSend.subscribe((ev) => {
    const p = ev.sender;
    const m = ev.message;
    if (!m.startsWith("!")) return;
    ev.cancel = true;
    const [cmd, ...rest] = m.slice(1).split(" ");
    switch (cmd) {
        case "ping":
            say(p, "pong");
            break;
        case "dp": {
            const w = world.getDynamicProperty("where");
            say(p, `dp joins=${p.getDynamicProperty("joins")} where=${w.x},${w.y},${w.z} ids=${world.getDynamicPropertyIds().sort().join(",")}`);
            break;
        }
        case "http": {
            const req = new HttpRequest("http://core.invalid:28901/kt/hello?x=1");
            req.method = HttpRequestMethod.Post;
            req.headers = [new HttpHeader("Content-Type", "application/json")];
            req.body = JSON.stringify({ hello: p.name });
            http.request(req).then((r) => say(p, `http ${r.status} ${r.body}`));
            break;
        }
        case "cmd": {
            const r = p.dimension.runCommand("scoreboard players set KTX kt 7");
            const o = world.scoreboard.getObjective("kt");
            o.addScore("KTX", 5);
            say(p, `cmd ${r.successCount} score=${o.getScore("KTX")} objs=${world.scoreboard.getObjectives().map((x) => x.id).join(",")}`);
            break;
        }
        case "timeout": {
            const t0 = system.currentTick;
            system.runTimeout(() => say(p, `timeout dt=${system.currentTick - t0}`), 10);
            break;
        }
        case "interval": {
            let n = 0;
            const t0 = system.currentTick;
            const id = system.runInterval(() => {
                if (++n === 3) {
                    system.clearRun(id);
                    say(p, `interval n=${n} dt=${system.currentTick - t0}`);
                }
            }, 5);
            break;
        }
        case "job": {
            let steps = 0;
            system.runJob((function* () { for (let i = 0; i < 3; i++) { steps++; yield; } say(p, `job steps=${steps}`); })());
            break;
        }
        case "wait":
            (async () => { const t0 = system.currentTick; await system.waitTicks(4); say(p, `wait dt=${system.currentTick - t0}`); })();
            break;
        case "item": {
            const inv = p.getComponent("inventory").container;
            const it = new ItemStack("minecraft:diamond", 3);
            it.nameTag = "KTダイヤ";
            it.setLore(["一行目"]);
            inv.setItem(0, it);
            const back = inv.getItem(0);
            say(p, `item ${back?.typeId} ${back?.amount} ${back?.nameTag} ${back?.getLore()[0]}`);
            break;
        }
        case "loc": {
            const l = p.location;
            say(p, `loc ${Number.isFinite(l.x) && Number.isFinite(l.y)} dim=${p.dimension.id} players=${world.getPlayers().length} near=${p.dimension.getEntities({ location: l, maxDistance: 5, type: "minecraft:player" }).length}`);
            break;
        }
        case "event":
            system.sendScriptEvent("kt:echo", "hi");
            break;
        case "var":
            say(p, `var ${JSON.stringify(variables.get("kt_value"))}`);
            break;
        case "tag":
            p.addTag("kt_tag");
            say(p, `tag ${p.hasTag("kt_tag")} ${p.getTags().includes("kt_tag")}`);
            break;
        case "title":
            p.onScreenDisplay.setActionBar({ rawtext: [{ text: "KTバー" }] });
            say(p, "title sent");
            break;
        case "inv":
            p.getComponent("inventory").container.setItem(5, new ItemStack("minecraft:emerald", 2));
            break;
        case "nametag": {
            p.nameTag = "KT名札";
            const set = p.nameTag;
            p.nameTag = "";
            say(p, `nametag ${set} locale=${typeof p.clientSystemInfo.locale} back=${p.nameTag === p.name}`);
            break;
        }
        case "say":
            ev.cancel = false;
            break;
        default:
            say(p, `unknown ${cmd} ${rest.join(" ")}`);
    }
});
