// karo-server の karo だけのイベント（担当 C: 傷・飛び道具・ワープ・湧き・チャンク）の試験（gt-join kevdmg）。起きたことを「KT:kc …」で全員へ返す。
// チャットの「!flag <名前> <on|off>」で、取消・書き換えの切り替え。「!chunks」で読み込み・手放しの数。
import { world, system } from "@minecraft/server";

const say = (s) => world.sendMessage("KT:kc " + s);
const k = globalThis.karo;
if (!k) {
    system.run(() => say("nokaro"));
} else {
    const A = k.afterEvents, B = k.beforeEvents;
    const flag = { dmgset: false, dmgcancel: false, projcancel: false, warpcancel: false, warpup: false };
    const r1 = (n) => Math.round(n * 10) / 10;
    const loc = (l) => `${r1(l.x)},${r1(l.y)},${r1(l.z)}`;
    // ---- 傷（防具の後・殴った物・クリティカル）。殴った傷だけ（日に当たって燃えるのは見ない）----
    B.entityDamage.subscribe((e) => {
        let act = "";
        if (flag.dmgcancel) { e.cancel = true; act = " cancel"; }
        else if (flag.dmgset) { e.damage = 1.5; act = " set1.5"; }
        say(`dmg ${e.entity.typeId} ${e.cause} w=${e.weapon?.typeId ?? "-"} crit=${e.isCritical} by=${e.damagingEntity?.typeId ?? "-"} raw=${r1(e.rawDamage)} d=${r1(e.damage)}${act}`);
    }, { causes: ["entityAttack", "projectile"] });
    world.afterEvents.entityHurt.subscribe((e) => {
        if (e.damageSource.cause === "entityAttack" || e.damageSource.cause === "projectile") say(`hurt ${e.hurtEntity.typeId} ${r1(e.damage)}`);
    });
    // ---- 飛び道具 ----
    B.projectileHit.subscribe((e) => {
        if (flag.projcancel) e.cancel = true;
        say(`proj ${e.projectile?.typeId} src=${e.source?.typeId ?? "-"} ent=${e.hitEntity?.typeId ?? "-"} blk=${e.hitBlock?.typeId ?? "-"} face=${e.blockFace ?? "-"} cancel=${e.cancel}`);
    });
    world.afterEvents.projectileHitBlock.subscribe((e) => say(`phb ${e.projectile?.typeId} ${e.getBlockHit().block?.typeId}`));
    world.afterEvents.projectileHitEntity.subscribe((e) => say(`phe ${e.projectile?.typeId} ${e.getEntityHit().entity?.typeId}`));
    // ---- ワープ ----
    B.playerWarp.subscribe((e) => {
        if (flag.warpcancel) e.cancel = true;
        else if (flag.warpup) e.toLocation = { x: e.toLocation.x, y: e.toLocation.y + 3, z: e.toLocation.z };
        say(`warpB ${e.cause} cancel=${e.cancel}`);
    });
    A.playerWarp.subscribe((e) => say(`warp ${e.cause} to=${loc(e.toLocation)}`));
    // ---- ポータル（いつも止める）----
    B.playerPortal.subscribe((e) => { e.cancel = true; say(`portal ${e.portal} ${e.fromDimension.id}->${e.toDimension.id}`); });
    world.afterEvents.playerDimensionChange.subscribe((e) => say(`dimchg ${e.toDimension.id}`));
    // ---- 湧く（豚の /summon・スポーンエッグの牛は止める）----
    B.entitySpawn.subscribe((e) => {
        if ((e.typeId === "minecraft:pig" && e.cause === "Command") || (e.typeId === "minecraft:cow" && e.cause === "SpawnEgg")) e.cancel = true;
        say(`spawnB ${e.typeId} ${e.cause} ${e.dimension.id} cancel=${e.cancel}`);
    }, { causes: ["Command", "SpawnEgg"] });
    // ---- チャンク ----
    let loads = 0, unloads = 0;
    A.chunkLoad.subscribe(() => loads++);
    A.chunkUnload.subscribe(() => unloads++);
    world.afterEvents.chatSend.subscribe((e) => {
        const m = e.message.split(" ");
        if (m[0] === "!flag") { flag[m[1]] = m[2] === "on"; say(`flag ${m[1]} ${flag[m[1]]}`); }
        if (m[0] === "!chunks0") { loads = 0; unloads = 0; say("chunks0"); }
        if (m[0] === "!chunks") say(`chunks load=${loads > 0} unload=${unloads > 0} ${loads}/${unloads}`);
    });
    system.run(() => say(`ready ${k.isKaro}`));
}
