// karo-server の釣りイベントの試験（gt-join fishev）。「KF:…」で全員へ返す。
// /scriptevent kf:mode <none|cancel|rewrite> で fishCatch の before の動きを変える。
import { world, system, ItemStack } from "@minecraft/server";

const say = (s) => world.sendMessage("KF:" + s);
const k = globalThis.karo;
let mode = "none";
system.afterEvents.scriptEventReceive.subscribe((e) => {
    if (e.id === "kf:mode") { mode = e.message.trim(); say(`mode ${mode}`); }
});
if (!k) {
    say("nokaro");
} else {
    const pos = (l) => `${l.x.toFixed(1)},${l.y.toFixed(1)},${l.z.toFixed(1)}`;
    k.afterEvents.fishCast.subscribe((e) => say(`cast ${e.player.name} ${e.hook?.typeId} ${e.dimension.id} ${pos(e.location)}`));
    k.afterEvents.fishBite.subscribe((e) => say(`bite ${e.player.name} ${e.hook?.typeId}`));
    k.beforeEvents.fishCatch.subscribe((e) => {
        // before の中は読むだけ（sendMessage は後へ回す）
        const m = `catchB ${e.player.name} ${e.lootTable} ${e.itemStack?.typeId}x${e.itemStack?.amount} xp=${e.experience} hooked=${e.hookedEntity?.typeId ?? "-"}`;
        system.run(() => say(m));
        if (mode === "cancel") e.cancel = true;
        if (mode === "rewrite") { e.itemStack = new ItemStack("minecraft:diamond", 3); e.experience = 0; }
    });
    k.afterEvents.fishCatch.subscribe((e) => say(`catch ${e.player.name} ${e.lootTable} ${e.itemStack?.typeId}x${e.itemStack?.amount} xp=${e.experience}`));
}
