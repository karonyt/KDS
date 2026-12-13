// karo-server の karo だけのイベントの試験（gt-join kevtext）: 看板の文字・本の書き込み・コマンド。起きたことを「KT:kd …」で全員へ返す。
import { world, system } from "@minecraft/server";

const say = (s) => world.sendMessage("KT:kd " + s);
const k = globalThis.karo;
if (!k) {
    system.run(() => say("nokaro"));
} else {
    const A = k.afterEvents, B = k.beforeEvents;
    // ---- 看板 ----
    B.signChange.subscribe((e) => {
        if (e.text === "deny") e.cancel = true;
        if (e.text === "rewrite") e.text = "REWRITTEN";
        say(`signB ${e.side} ${e.block?.typeId} prev=${e.previousText} cancel=${e.cancel}`);
    });
    A.signChange.subscribe((e) => say(`signA ${e.side} ${e.text} prev=${e.previousText} by=${e.player?.name}`));
    // ---- 本 ----
    B.bookEdit.subscribe((e) => {
        if (e.pages.includes("deny")) e.cancel = true;
        if (e.pages[0] === "rewrite") e.pages = ["REWRITTEN", ...e.pages.slice(1)];
        if (e.isSigning && e.title === "T") e.title = "T2";
        say(`bookB slot=${e.slot} sign=${e.isSigning} cancel=${e.cancel}`);
    });
    A.bookEdit.subscribe((e) => say(`bookA ${e.pages.join("|")} prev=${e.previousPages.join("|")} sign=${e.isSigning} title=${e.title}`));
    // ---- コマンド ----
    B.commandRun.subscribe((e) => {
        if (e.commandLine === "say kd_deny") e.cancel = true;
        if (e.commandLine === "say kd_a") e.commandLine = "say kd_b";
        if (e.commandLine.startsWith("say ")) say(`cmdB ${e.sourceType} ${e.commandLine} src=${e.source?.typeId} cancel=${e.cancel}`);
    });
    A.commandRun.subscribe((e) => {
        if (e.commandLine.startsWith("say ")) say(`cmdA ${e.sourceType} ${e.commandLine} n=${e.successCount} outs=${e.outputs.length}`);
    });
    world.afterEvents.chatSend.subscribe((e) => {
        const p = e.sender;
        if (e.message === "!book") {
            const it = p.getComponent("inventory")?.container?.getItem(0);
            say(`book ${it?.typeId} ${(it?.getComponent("minecraft:book")?.contents ?? []).join("|")}`);
        }
        if (e.message.startsWith("!sign ")) {
            const [x, y, z] = e.message.slice(6).split(" ").map(Number);
            say(`sign ${p.dimension.getBlock({ x, y, z })?.getComponent("minecraft:sign")?.getText("Front")}`);
        }
        if (e.message === "!run") system.run(() => p.dimension.runCommand("say kd_script"));
    });
    system.run(() => say(`ready ${typeof B.signChange.subscribe} ${typeof B.bookEdit.subscribe} ${typeof B.commandRun.subscribe}`));
}
