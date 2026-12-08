// ClickBlock（ブロックへ右クリック）で itemUse が出るか（ワイヤー機動装置 mc:wire_gear の調べ。BDS と karo で比べる）
import { world, system } from "@minecraft/server";
const L = (s) => console.warn("UP " + s);
system.afterEvents.scriptEventReceive.subscribe((e) => { if (e.id === "up:step") L("---- " + e.message); });
world.beforeEvents.itemUse.subscribe((e) => L(`B itemUse ${e.itemStack?.typeId}`));
world.afterEvents.itemUse.subscribe((e) => L(`A itemUse ${e.itemStack?.typeId}`));
world.beforeEvents.playerInteractWithBlock.subscribe((e) => L(`B interactBlock ${e.itemStack?.typeId} ${e.block.typeId} first=${e.isFirstEvent}`));
world.afterEvents.playerInteractWithBlock.subscribe((e) => L(`A interactBlock ${e.itemStack?.typeId} ${e.block.typeId}`));
world.afterEvents.itemStartUse?.subscribe((e) => L(`A startUse ${e.itemStack?.typeId}`));
world.afterEvents.itemStartUseOn?.subscribe((e) => L(`A startUseOn ${e.itemStack?.typeId} ${e.block?.typeId}`));
world.afterEvents.itemCompleteUse?.subscribe((e) => L(`A completeUse ${e.itemStack?.typeId}`));
world.afterEvents.itemReleaseUse?.subscribe((e) => L(`A releaseUse ${e.itemStack?.typeId}`));
world.afterEvents.projectileHitBlock.subscribe((e) => L(`A projectileHitBlock`));
world.afterEvents.entitySpawn.subscribe((e) => { try { if (e.entity.typeId === "minecraft:snowball") L("A spawn snowball"); } catch {} });
system.run(() => L("ready"));
