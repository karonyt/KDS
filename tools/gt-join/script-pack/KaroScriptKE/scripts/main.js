// karo-server の karo だけのイベントの試験（gt-join kevents）。起きたことを「KT:ke …」で全員へ返す。
import { world, system } from "@minecraft/server";

const say = (s) => world.sendMessage("KT:ke " + s);
const k = globalThis.karo;
if (!k) {
    system.run(() => say("nokaro"));
} else {
    const A = k.afterEvents, B = k.beforeEvents;
    const it = (i) => (i ? `${i.typeId}x${i.amount}` : "-");
    A.playerSneak.subscribe((e) => say(`sneak ${e.isSneaking}`));
    A.playerSprint.subscribe((e) => say(`sprint ${e.isSprinting}`));
    A.playerJump.subscribe((e) => say(`jump ${e.player.name}`));
    A.playerFallStart.subscribe(() => say("fallStart"));
    A.playerLand.subscribe((e) => say(`land ${e.fallDistance.toFixed(1)} ${e.block?.typeId}`), { minFallDistance: 1 });
    A.playerHeldItemChange.subscribe((e) => say(`held ${e.previousSlot}->${e.slot} ${it(e.beforeItemStack)}->${it(e.itemStack)}`));
    A.playerEquipmentChange.subscribe((e) => say(`equip ${e.slot} ${it(e.beforeItemStack)}->${it(e.itemStack)}`));
    A.playerXpChange.subscribe((e) => say(`xp ${e.previousLevel}->${e.level} ${e.previousXp}->${e.xp}`));
    A.playerChunkChange.subscribe((e) => say(`chunk ${e.from.x},${e.from.z}->${e.to.x},${e.to.z}`));
    A.playerBlockEnter.subscribe((e) => say(`feet ${e.previousTypeId}->${e.block?.typeId}`));
    A.playerInput.subscribe((e) => say(`input +${e.pressed.join("+")} -${e.released.join("+")}`), { buttons: ["SneakDown", "JumpDown", "StartJumping", "MissedSwing", "Up"] });
    A.playerMoveVector.subscribe((e) => say(`mv ${e.moveVector.x},${e.moveVector.y}`));
    A.playerBlockDig.subscribe((e) => say(`dig ${e.action} ${e.block?.typeId} ${e.blockFace}`));
    A.regionEnter.subscribe((e) => say(`enter ${e.regionId}`));
    A.regionLeave.subscribe((e) => say(`leave ${e.regionId}`));
    B.regionEnter.subscribe((e) => { if (e.regionId === "deny") e.cancel = true; say(`enterB ${e.regionId} cancel=${e.cancel}`); });
    A.entityNear.subscribe((e) => say(`near ${e.watchId} ${e.entity?.typeId}`));
    A.entityFar.subscribe((e) => say(`far ${e.watchId}`));
    world.afterEvents.playerButtonInput.subscribe((e) => say(`button ${e.button} ${e.newButtonState}`));
    let ticks = 0;
    const te = (e) => { if (++ticks === 40) { say(`tickEnd ${e.currentTick > 0} tps=${e.tps.toFixed(0)} ms=${e.durationMs >= 0}`); A.tickEnd.unsubscribe(te); } };
    A.tickEnd.subscribe(te);
    world.afterEvents.chatSend.subscribe((e) => {
        const p = e.sender, l = p.location;
        const fx = Math.floor(l.x), fy = Math.floor(l.y), fz = Math.floor(l.z);
        if (e.message === "!region") {
            k.regions.add("box", { dimension: p.dimension, min: { x: fx + 3, y: fy - 1, z: fz - 1 }, max: { x: fx + 5, y: fy + 3, z: fz + 2 } });
            k.regions.add("deny", { dimension: p.dimension, center: { x: fx - 4, y: fy - 1, z: fz + 0.5 }, radius: 1.5, height: 4 });
            say(`regions ${k.regions.getIds().sort().join(",")}`);
        }
        if (e.message === "!mine") say(`mine [${k.regions.getPlayerRegions(p).join(",")}]`);
        if (e.message === "!near") { k.nearby.add("pigs", { types: ["pig"], radius: 4 }); say("nearby set"); }
        if (e.message === "!btn") say(`btnstate jump=${p.inputInfo.getButtonState("Jump")} sneak=${p.inputInfo.getButtonState("Sneak")} mode=${p.inputInfo.lastInputModeUsed} mv=${p.inputInfo.getMovementVector().y}`);
    });
    system.run(() => say(`ready ${k.isKaro} ${k.inputButtons.length}`));
}
