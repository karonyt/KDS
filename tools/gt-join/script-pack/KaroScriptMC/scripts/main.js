// karo-server の地図の写し（担当 F・jfx）の試験（gt-join mapcopy）。起きたことを「KT:mc …」で返す。
// /scriptevent karotest:lock <番号>・karotest:other <番号>（持ち主はほかの人）・karotest:lockheld <名前>・karotest:own <番号>（持ち主は最初のプレイヤー）・karotest:unlock <番号>・karotest:cancel on|off
import { world, system } from "@minecraft/server";

const say = (s) => world.sendMessage("KT:mc " + s);
const k = globalThis.karo;
let cancel = false;
if (!k?.maps) {
    system.run(() => say("nokaro"));
} else {
    k.beforeEvents.mapCopy.subscribe((e) => {
        say(`copyB map=${e.mapId} block=${e.blockType} count=${e.count} blockedBy=${e.blockedBy ?? "-"} player=${e.player?.name}`);
        if (cancel) e.cancel = true;
    });
    k.afterEvents.mapCopy.subscribe((e) => say(`copy map=${e.mapId} block=${e.blockType} count=${e.count} player=${e.player?.name}`));
    system.afterEvents.scriptEventReceive.subscribe((e) => {
        const n = Number(e.message);
        const p = world.getPlayers()[0];
        try {
            switch (e.id) {
                case "karotest:lock": say(`lock ${k.maps.setCopyLocked(n, true)} ${k.maps.isCopyLocked(n)} owner=${k.maps.getCopyOwner(n) ?? "-"}`); break;
                case "karotest:own": say(`own ${k.maps.setCopyLocked(n, true, { owner: p })} ${k.maps.isCopyLocked(n)} owner=${k.maps.getCopyOwner(n) === p.id}`); break;
                // 持ち主を別の人（入っていない Player.id）にする: 試験の人は持ち主ではない
                case "karotest:other": say(`other ${k.maps.setCopyLocked(n, true, { owner: "-424242" })} ${k.maps.isCopyLocked(n)} owner=${k.maps.getCopyOwner(n)}`); break;
                case "karotest:unlock": say(`unlock ${k.maps.setCopyLocked(n, false)} ${k.maps.isCopyLocked(n)}`); break;
                case "karotest:cancel": cancel = e.message === "on"; say(`cancel ${cancel}`); break;
                case "karotest:lockheld": {
                    // 名前（message）の人が持っている地図に印（Java の試験）
                    const q = world.getPlayers().find((x) => x.name === e.message) ?? p;
                    const it = q.getComponent("minecraft:inventory").container.getItem(q.selectedSlotIndex);
                    say(`lockheld ${it ? k.maps.setCopyLocked(it, true) : "noitem"}`);
                    break;
                }
                case "karotest:held": {
                    // message が番号ならその場所（無ければ手の物）
                    const it = p.getComponent("minecraft:inventory").container.getItem(e.message !== "" && Number.isInteger(n) ? n : p.selectedSlotIndex);
                    say(`held ${it?.typeId} id=${k.maps.getMapId(it)} locked=${it ? k.maps.isCopyLocked(it) : "-"}`);
                    break;
                }
            }
        } catch (err) {
            say(`err ${e.id} ${err}`);
        }
    });
    system.run(() => say("ready"));
    // 起動のときは誰もいないので、入ったときにも言う
    world.afterEvents.playerSpawn.subscribe((e) => { if (e.initialSpawn) system.runTimeout(() => say("ready"), 20); });
}
