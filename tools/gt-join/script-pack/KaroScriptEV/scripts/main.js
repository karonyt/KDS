// karo-server の ScriptAPI の試験（gt-join scriptev）。操作で起きるイベントを「KT:ev …」で全員へ返す。
import { world, system, ItemStack } from "@minecraft/server";
import { beforeEvents as netBefore } from "@minecraft/server-net";

const say = (s) => world.sendMessage("KT:ev " + s);
const id = (e) => e?.typeId ?? "-";
const W = world.afterEvents;

W.buttonPush.subscribe((e) => say(`buttonPush ${id(e.source)} ${e.block.typeId}`));
W.leverAction.subscribe((e) => say(`lever ${e.player?.name} ${e.isPowered}`));
W.pressurePlatePush.subscribe((e) => say(`plate ${id(e.source)} ${e.block.typeId} ${e.previousRedstonePower}->${e.redstonePower}`));
W.entityHitBlock.subscribe((e) => say(`hitBlock ${id(e.damagingEntity)} ${e.hitBlock.typeId} ${e.blockFace}`));
W.blockContainerOpened.subscribe((e) => say(`open ${e.openSource.entity?.name} ${e.block.typeId}`));
W.blockContainerClosed.subscribe((e) => say(`close ${e.closeSource.entity?.name} ${e.block.typeId}`));
world.beforeEvents.entityItemPickup.subscribe((e) => say(`pickupB ${id(e.entity)} ${id(e.item)}`));
W.entityItemPickup.subscribe((e) => say(`pickup ${id(e.entity)} ${e.items.map((i) => i.typeId + "x" + i.amount).join(",")}`));
W.entityItemDrop.subscribe((e) => say(`drop ${id(e.entity)} ${e.items.map((i) => i.getComponent("item")?.itemStack?.typeId).join(",")}`));
W.playerCraftRecipe.subscribe((e) => say(`craft ${e.player.name} ${e.itemStack?.typeId}x${e.itemStack?.amount}`));
W.entityTamed.subscribe((e) => say(`tamed ${id(e.entity)} by=${id(e.tamingEntity)}`));
W.playerCursorItemGrab.subscribe((e) => say(`grab ${e.item.typeId}x${e.item.amount}`));
W.playerCursorItemRelease.subscribe((e) => say(`release ${e.item.typeId}x${e.item.amount}`));
W.itemStopUse.subscribe((e) => say(`stopUse ${e.itemStack?.typeId}`));
W.playerEmote.subscribe((e) => say(`emote ${e.player.name} ${e.personaPieceId}`));
W.projectileHitBlock.subscribe((e) => {
    const p = e.projectile;
    say(`projBlock ${id(p)} valid=${p.isValid} src=${id(e.source)} block=${e.getBlockHit().block?.typeId} dp=${p.isValid ? p.getDynamicProperty("kt") : "-"}`);
    if (p.isValid && p.getDynamicProperty("kt") === 7) p.remove();
});
W.projectileHitEntity.subscribe((e) => say(`projEnt ${id(e.projectile)} src=${id(e.source)} hit=${id(e.getEntityHit().entity)}`));
W.entityHurt.subscribe((e) => {
    const pr = e.damageSource.damagingProjectile;
    if (pr) say(`hurtProj ${id(e.hurtEntity)} proj=${id(pr)} by=${id(e.damageSource.damagingEntity)} owner=${id(pr.isValid ? pr.getComponent("projectile")?.owner : undefined)}`);
});
W.entityRemove.subscribe((e) => { if (e.typeId === "minecraft:arrow") say(`removed ${e.typeId}`); });
netBefore.packetReceive.subscribe((e) => say(`packet ${e.packetId} ${e.sender?.name}`), { monitoredPacketIds: ["CommandRequestPacket"] });

world.beforeEvents.chatSend.subscribe((ev) => {
    const p = ev.sender;
    const m = ev.message;
    if (!m.startsWith("!")) return;
    ev.cancel = true;
    const l = p.location;
    switch (m.slice(1)) {
        case "item":
            // 2 つ東に落とす（歩いて拾う）
            p.dimension.spawnItem(new ItemStack("minecraft:diamond", 2), { x: l.x + 2, y: l.y + 0.2, z: l.z });
            say("item spawned");
            break;
        case "arrow": {
            // 矢を出して、下（足もとの石）へ撃つ
            const a = p.dimension.spawnEntity("minecraft:arrow", { x: l.x, y: l.y + 3, z: l.z + 3 });
            a.setDynamicProperty("kt", 7);
            const c = a.getComponent("projectile");
            c.owner = p;
            say(`arrow valid=${a.isValid} type=${a.typeId} dp=${a.getDynamicProperty("kt")} owner=${c.owner?.name} found=${p.dimension.getEntities({ type: "minecraft:arrow" }).length > 0}`);
            c.shoot({ x: 0, y: -1.5, z: 0 });
            break;
        }
        case "cow": {
            // 牛を東 4 に出し、横から矢を当てる
            const cow = p.dimension.spawnEntity("minecraft:cow", { x: l.x + 4, y: l.y, z: l.z - 3 });
            system.runTimeout(() => {
                // 牛は 10 tick の間に歩くので、今いる所の 2.5 西から撃つ（負荷が高いと外れていた）
                const c0 = cow.location;
                const a = p.dimension.spawnEntity("minecraft:arrow", { x: c0.x - 2.5, y: c0.y + 0.7, z: c0.z });
                const c = a.getComponent("projectile");
                c.owner = p;
                c.shoot({ x: 2, y: 0, z: 0 });
            }, 10);
            say("cow spawned");
            break;
        }
        case "rm": {
            const a = p.dimension.spawnEntity("minecraft:arrow", { x: l.x - 3, y: l.y + 5, z: l.z });
            a.remove();
            system.runTimeout(() => say(`rm valid=${a.isValid}`), 2);
            break;
        }
        case "name":
            p.nameTag = "KT名札2";
            say("name set");
            break;
        case "name3":
            p.nameTag = "KT名札3";
            say("name3 set");
            break;
    }
});
