// earthplay の観測: 起きたイベントを console.warn で書く（[EP] で始まる）
import { world, system, ItemStack } from "@minecraft/server";
const w = (s) => console.warn("[EP] " + s);
world.afterEvents.playerBreakBlock.subscribe((e) => {
  let item = "none";
  try { item = e.itemStackBeforeBreak ? e.itemStackBeforeBreak.typeId : "undefined"; } catch (x) { item = "err " + x; }
  w(`break ${e.player.name} ${e.brokenBlockPermutation?.type?.id} at ${e.block.x},${e.block.y},${e.block.z} item=${item} tags=${e.player.getTags().join(",")}`);
});
world.beforeEvents.playerBreakBlock.subscribe((e) => { w(`before-break ${e.block.typeId} cancel=${e.cancel}`); system.run(()=>{}); });
world.afterEvents.playerPlaceBlock.subscribe((e) => w(`place ${e.block.typeId} at ${e.block.x},${e.block.y},${e.block.z}`));
world.afterEvents.entityDie.subscribe((e) => { let n="?"; try { n = e.deadEntity.typeId; } catch {} w(`die ${n} cause=${e.damageSource?.cause} by=${e.damageSource?.damagingEntity?.typeId}`); });
world.afterEvents.playerInteractWithBlock.subscribe((e) => {
    let inv = "";
    try {
        const c = e.block.getComponent("inventory")?.container;
        if (c) {
            const items = [];
            for (let i = 0; i < c.size; i++) { const it = c.getItem(i); if (it) items.push(`${i}:${it.typeId}x${it.amount}`); }
            inv = ` inv(size=${c.size} empty=${c.emptySlotsCount})=[${items.join(",")}]`;
        }
    } catch (err) { inv = ` inv-err=${err}`; }
    w(`interact-block ${e.block.typeId} ${e.block.x},${e.block.y},${e.block.z} item=${e.itemStack?.typeId}${inv}`);
});
world.afterEvents.playerInteractWithEntity.subscribe((e) => w(`interact-entity ${e.target.typeId} item=${e.itemStack?.typeId}`));
world.afterEvents.itemUse.subscribe((e) => w(`itemUse ${e.itemStack?.typeId}`));
world.afterEvents.entitySpawn.subscribe((e) => { try { if (!e.entity.typeId.startsWith("minecraft:item")) w(`spawn ${e.entity.typeId} ${e.cause}`); } catch {} });
world.afterEvents.playerSpawn.subscribe((e) => w(`playerSpawn ${e.player.name} initial=${e.initialSpawn}`));
import { http, HttpRequest, HttpRequestMethod, HttpHeader } from "@minecraft/server-net";
world.afterEvents.playerSpawn.subscribe((e) => {
  if (!e.initialSpawn) return;
  system.run(async () => {
    const t0 = Date.now();
    try {
      const req = new HttpRequest("http://login.invalid:1/getserver");
      req.body = JSON.stringify({ player_name: e.player.name });
      req.method = HttpRequestMethod.Post;
      req.headers = [new HttpHeader("Content-Type", "application/json")];
      w("http 送る");
      const res = await http.request(req);
      w(`http 返事 status=${res.status} body=${res.body.slice(0, 100)} ${Date.now() - t0}ms`);
    } catch (x) { w("http 失敗 " + x); }
  });
});

// /scriptevent ep:lore → setLore に RawMessage を入れて、getRawLore・getLore の返りを記録（BDS と比べる）
system.afterEvents.scriptEventReceive.subscribe((e) => {
    if (e.id !== "ep:lore") return;
    try {
        const it = new ItemStack("minecraft:diamond", 1);
        it.setLore([{ translate: "item.lore.price", with: ["100", "$"] }, "plain", { rawtext: [{ text: "a" }, { translate: "b" }] }, { text: "t" }]);
        w(`lore raw=${JSON.stringify(it.getRawLore())} lore=${JSON.stringify(it.getLore())}`);
        const p = e.sourceEntity;
        if (p) {
            const c = p.getComponent("inventory").container;
            c.setItem(8, it);
            const back = c.getItem(8);
            w(`lore-inv raw=${JSON.stringify(back?.getRawLore())} lore=${JSON.stringify(back?.getLore())}`);
        }
    } catch (err) { w(`lore-err ${err}`); }
});
