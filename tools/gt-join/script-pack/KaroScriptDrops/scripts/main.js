// karo-server の blockDrops の試験（gt-join kevdrops）。「KE:B blockDrops …」「KE:A blockDrops …」で全員へ返す。
// /scriptevent kd:mode <none|double|cancel|xp> で before の動きを変える。
import { world, system } from "@minecraft/server";

const say = (s) => world.sendMessage("KE:" + s);
const k = globalThis.karo;
let mode = "none";
system.afterEvents.scriptEventReceive.subscribe((e) => {
    if (e.id === "kd:mode") { mode = e.message.trim(); say(`mode ${mode}`); }
});
const list = (ds) => ds.map((d) => `${d.typeId}x${d.amount}`).join(",") || "-";
const desc = (e) => `player=${e.player.name} block=${e.brokenBlockPermutation?.type.id}@${e.block.x},${e.block.y},${e.block.z} dimension=${e.dimension?.id} item=${e.itemStack?.typeId ?? "-"} drops=${list(e.drops)} xp=${e.experience}`;
if (!k) {
    say("nokaro");
} else {
    k.beforeEvents.blockDrops.subscribe((e) => {
        const m = `B blockDrops ${desc(e)}`;
        system.run(() => say(m));
        if (mode === "cancel") e.cancel = true;
        if (mode === "double") e.drops = e.drops.flatMap((d) => [d, d.clone()]);
        if (mode === "xp") e.experience = 7;
    });
    k.afterEvents.blockDrops.subscribe((e) => say(`A blockDrops ${desc(e)}`));
}
