// 試験パック ohtest の scripts/main.js（manifest は @minecraft/server 2.0.0）。oh:wl・oh:fl・oh:set・oh:setp・oh:types
import { system, world } from "@minecraft/server";
// /scriptevent oh:wl x y z → 「WL x y z 名前 水入り」をログへ
system.afterEvents.scriptEventReceive.subscribe((e) => {
  if (e.id !== "oh:wl") return;
  const [x, y, z] = e.message.split(" ").map(Number);
  const b = world.getDimension("overworld").getBlock({ x, y, z });
  console.warn(`WL ${x} ${y} ${z} ${b?.typeId} ${b?.isWaterlogged}`);
});
// /scriptevent oh:fl x y z 印 → 流れる水・溶岩の見え方を「FL 印 項目 値」でログへ
import { BlockPermutation, BlockTypes, BlockVolume } from "@minecraft/server";
const T = (f) => { try { const v = f(); return typeof v === "object" ? JSON.stringify(v) : String(v); } catch (e) { return "ERR:" + String(e).slice(0, 80); } };
system.afterEvents.scriptEventReceive.subscribe((e) => {
  if (e.id === "oh:types") {
    const all = BlockTypes.getAll().map((t) => t.id);
    console.warn(`FL types count ${all.length}`);
    for (let i = 0; i < all.length; i += 100) console.warn(`FL typesall ${all.slice(i, i + 100).sort().join(",")}`);
    console.warn(`FL types liquid ${JSON.stringify(all.filter((n) => /water|lava/.test(n)).sort())}`);
    for (const n of ["minecraft:water", "minecraft:flowing_water", "minecraft:lava", "minecraft:flowing_lava", "minecraft:disc_press"]) {
      console.warn(`FL types get ${n} ${T(() => BlockTypes.get(n)?.id)}`);
      console.warn(`FL types resolve ${n} ${T(() => BlockPermutation.resolve(n).type.id)} ${T(() => BlockPermutation.resolve(n).getAllStates())}`);
      console.warn(`FL types resolve_d3 ${n} ${T(() => BlockPermutation.resolve(n, { liquid_depth: 3 }).type.id)}`);
    }
    return;
  }
  if (e.id !== "oh:fl") return;
  const [x, y, z, tag] = e.message.split(" ");
  const d = world.getDimension("overworld");
  const p = { x: +x, y: +y, z: +z };
  const b = d.getBlock(p);
  const out = (k, v) => console.warn(`FL ${tag} ${k} ${v}`);
  out("typeId", T(() => b.typeId));
  out("type.id", T(() => b.type.id));
  out("perm.type.id", T(() => b.permutation.type.id));
  out("states", T(() => b.permutation.getAllStates()));
  out("depth", T(() => b.permutation.getState("liquid_depth")));
  out("perm.matches water", T(() => b.permutation.matches("minecraft:water")));
  out("perm.matches flowing_water", T(() => b.permutation.matches("minecraft:flowing_water")));
  out("perm.matches lava", T(() => b.permutation.matches("minecraft:lava")));
  out("perm.matches flowing_lava", T(() => b.permutation.matches("minecraft:flowing_lava")));
  out("block.matches water", T(() => b.matches("minecraft:water")));
  out("block.matches flowing_water", T(() => b.matches("minecraft:flowing_water")));
  out("isLiquid", T(() => b.isLiquid));
  out("isAir", T(() => b.isAir));
  out("getItemStack", T(() => b.getItemStack()?.typeId));
  out("perm.getItemStack", T(() => b.permutation.getItemStack()?.typeId));
  out("canContainLiquid", T(() => b.canContainLiquid("Water")));
  out("isLiquidBlock", T(() => b.isLiquidBlock("Water")));
  out("perm.withState d2", T(() => b.permutation.withState("liquid_depth", 2).type.id));
  out("getBlocks inc water", T(() => d.getBlocks(new BlockVolume(p, p), { includeTypes: ["minecraft:water"] }, true).getCapacity()));
  out("getBlocks inc flowing_water", T(() => d.getBlocks(new BlockVolume(p, p), { includeTypes: ["minecraft:flowing_water"] }, true).getCapacity()));
  out("containsBlock water", T(() => d.containsBlock(new BlockVolume(p, p), { includeTypes: ["minecraft:water"] }, true)));
  out("containsBlock flowing_water", T(() => d.containsBlock(new BlockVolume(p, p), { includeTypes: ["minecraft:flowing_water"] }, true)));
  out("bt.matches water", T(() => BlockPermutation.resolve("minecraft:water").matches(b.typeId)));
  out("resolve(typeId) states", T(() => BlockPermutation.resolve(b.typeId, b.permutation.getAllStates()).type.id));
});
// /scriptevent oh:set x y z 名前 [depth] → setType / setPermutation で置く
system.afterEvents.scriptEventReceive.subscribe((e) => {
  if (e.id !== "oh:set" && e.id !== "oh:setp") return;
  const [x, y, z, n, dp] = e.message.split(" ");
  const b = world.getDimension("overworld").getBlock({ x: +x, y: +y, z: +z });
  const r = e.id === "oh:set" ? T(() => b.setType(n)) : T(() => b.setPermutation(BlockPermutation.resolve(n, dp ? { liquid_depth: +dp } : undefined)));
  console.warn(`FL set ${e.id} ${n} ${dp ?? ""} ${r} -> ${T(() => b.typeId)} ${T(() => b.permutation.getAllStates())}`);
});
