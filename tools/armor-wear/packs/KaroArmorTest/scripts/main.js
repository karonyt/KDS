// #1595 試験: プレイヤーに大きな傷を与えたとき、着ている防具の Damage がどれだけ増えるか（BDS 1.26.70.3 と KDS を比べる）
import { world, system, ItemStack, EquipmentSlot, EntityDamageCause } from "@minecraft/server";
const SLOTS = [EquipmentSlot.Head, EquipmentSlot.Chest, EquipmentSlot.Legs, EquipmentSlot.Feet];
const CUSTOM = ["t:ahead", "t:achest", "t:alegs", "t:afeet"];
const DIAMOND = ["minecraft:diamond_helmet", "minecraft:diamond_chestplate", "minecraft:diamond_leggings", "minecraft:diamond_boots"];
let mode = "none", cur = "";
const log = (s) => console.warn(`ARMOR ${cur} ${s}`);
function equip(p, ids, d0) {
  const eq = p.getComponent("minecraft:equippable");
  SLOTS.forEach((sl, i) => { const it = new ItemStack(ids[i], 1); const d = it.getComponent("minecraft:durability"); if (d) d.damage = d0; eq.setEquipment(sl, it); });
}
function read(p) {
  const eq = p.getComponent("minecraft:equippable");
  return SLOTS.map((sl) => { const it = eq.getEquipment(sl); if (!it) return "none"; const d = it.getComponent("minecraft:durability"); return `${it.typeId.replace("minecraft:", "")}=${d ? d.damage : "?"}`; }).join(" ");
}
world.beforeEvents.entityHurt.subscribe((e) => {
  if (e.hurtEntity.typeId !== "minecraft:player") return;
  log(`before dmg=${e.damage} cause=${e.damageSource.cause} mode=${mode}`);
  if (mode === "cancel" || mode === "hunter") e.cancel = true;
  if (mode === "set800") e.damage = 800;
  if (mode === "set2") e.damage = 2;
  if (mode === "set15") e.damage = 15;
  if (mode === "hunter") { const p = e.hurtEntity; mode = "none"; system.run(() => { p.applyDamage(0.01, { cause: EntityDamageCause.entityAttack }); }); }
});
world.afterEvents.entityHurt.subscribe((e) => {
  if (e.hurtEntity.typeId !== "minecraft:player") return;
  log(`after dmg=${e.damage} cause=${e.damageSource.cause} armor=${read(e.hurtEntity)}`);
  });
world.afterEvents.entityDie.subscribe((e) => { if (e.deadEntity.typeId === "minecraft:player") log(`died`); });
// [名前, 防具, 始めの Damage, 傷（負なら /damage）, cause, mode, 耐性の効果の強さ（-1 = なし）]
const CASES = [
  ["dia_8", DIAMOND, 0, 8, "entityAttack", "none", -1],
  ["cus_800_totem", CUSTOM, 257, 800, "entityAttack", "none", -1],
  ["dia_12_set40", DIAMOND, 0, 12, "entityAttack", "set15", -1],
  ["dia_80", DIAMOND, 0, 80, "entityAttack", "none", -1],
  ["cus_20", CUSTOM, 257, 20, "entityAttack", "none", -1],
  ["dia_800_lethal", DIAMOND, 0, 800, "entityAttack", "none", -1],
  ["cus_800_lethal", CUSTOM, 257, 800, "entityAttack", "none", -1],
  ["cus_10000_lethal", CUSTOM, 257, 10000, "entityAttack", "none", -1],
  ["dia_800_res4", DIAMOND, 0, 800, "entityAttack", "none", 4],
  ["cus_10000_res4", CUSTOM, 257, 10000, "entityAttack", "none", 4],
  ["dia_80_res2", DIAMOND, 0, 80, "entityAttack", "none", 2],
  ["cus_10000_cancel", CUSTOM, 257, 10000, "entityAttack", "cancel", -1],
  ["dia_40_set2", DIAMOND, 0, 40, "entityAttack", "set2", -1],
  ["cus_8_set800", CUSTOM, 257, 8, "entityAttack", "set800", -1],
  ["dia_15_magic", DIAMOND, 0, 15, "magic", "none", -1],
  ["cus_10000_magic", CUSTOM, 257, 10000, "magic", "none", -1],
  ["cus_001", CUSTOM, 257, 0.01, "entityAttack", "none", -1],
  ["cus_10000_hunter", CUSTOM, 257, 10000, "entityAttack", "hunter", -1],
  ["dia_cmd_80", DIAMOND, 0, -80, "entity_attack", "none", -1],
  ["cus_cmd_10000", CUSTOM, 257, -10000, "entity_attack", "none", -1],
];
function alive(p) { try { return p.isValid && p.getComponent("minecraft:health").currentValue > 0; } catch { return false; } }
function run(p, i) {
  if (i >= CASES.length) { cur = "END"; log("done"); return; }
  if (!alive(p)) { system.runTimeout(() => run(p, i), 10); return; }
  const [name, ids, d0, dmg, cause, m, res] = CASES[i];
  cur = name;
  log(`respawned/prev armor=${read(p)}`);
  p.runCommand("effect @s clear");
  p.getComponent("minecraft:health").resetToMaxValue();
  if (res >= 0) p.addEffect("resistance", 600, { amplifier: res, showParticles: false });
  equip(p, ids, d0);
  if (name.includes("totem")) p.getComponent("minecraft:equippable").setEquipment(EquipmentSlot.Offhand, new ItemStack("minecraft:totem_of_undying", 1));
  system.runTimeout(() => {
    cur = name; mode = m;
    log(`start armor=${read(p)} hp=${p.getComponent("minecraft:health").currentValue}`);
    let r;
    try { r = dmg < 0 ? p.runCommand(`damage @s ${-dmg} ${cause}`).successCount : p.applyDamage(dmg, { cause }); } catch (e) { r = `err ${e}`; }
    log(`ret=${r} now armor=${read(p)} hp=${p.getComponent("minecraft:health").currentValue}`);
    system.runTimeout(() => { log(`late armor=${read(p)} alive=${alive(p)}`); mode = "none"; run(p, i + 1); }, 25);
  }, 5);
}
world.afterEvents.playerSpawn.subscribe((e) => {
  if (!e.initialSpawn) return;
  const p = e.player;
  system.runTimeout(() => {
    p.runCommand("gamemode survival @s");
    p.runCommand("gamerule keepinventory true");
    run(p, 0);
  }, 260); // KDS は入ってから 10 秒は傷を受けない（JOIN_GUARD_SECS）
});
