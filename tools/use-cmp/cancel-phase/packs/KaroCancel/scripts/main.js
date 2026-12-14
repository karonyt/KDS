import { world } from "@minecraft/server";
world.beforeEvents.playerInteractWithBlock.subscribe((ev) => {
  const id = ev.block.typeId;
  if (/door|fence_gate/.test(id) && !id.startsWith("minecraft:iron") && ev.block.location.x < 100) { ev.cancel = true; console.warn("cancel " + ev.block.typeId + " " + JSON.stringify(ev.block.location)); }
});
world.beforeEvents.playerBreakBlock.subscribe((ev) => {
  if (ev.block.typeId.includes("wool")) { ev.cancel = true; console.warn("cancel " + ev.block.typeId + " " + JSON.stringify(ev.block.location)); }
});
