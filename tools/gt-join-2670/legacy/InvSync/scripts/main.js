// アドオン（MakeCountry の transfer.ts）と同じ書き換えをする: 全品のロックを付ける・外す、全部消して入れ直す、左手に同じ物を入れ直す
import { world, system, EquipmentSlot, ItemLockMode, ItemStack } from "@minecraft/server";
const ES = [EquipmentSlot.Head, EquipmentSlot.Chest, EquipmentSlot.Legs, EquipmentSlot.Feet, EquipmentSlot.Offhand];
function lockItems(p, lock) {
    const mode = lock ? ItemLockMode.slot : ItemLockMode.none;
    const inv = p.getComponent("inventory").container;
    const eq = p.getComponent("equippable");
    for (let i = 0; i < inv.size; i++) { const it = inv.getItem(i); if (it) { it.lockMode = mode; inv.setItem(i, it); } }
    for (const es of [...ES, EquipmentSlot.Mainhand]) { const it = eq.getEquipment(es); if (it) { it.lockMode = mode; eq.setEquipment(es, it); } }
}
function snapshot(p) {
    const inv = p.getComponent("inventory").container; const eq = p.getComponent("equippable");
    const items = []; for (let i = 0; i < inv.size; i++) items.push(inv.getItem(i));
    const eqs = ES.map((es) => [es, eq.getEquipment(es)]);
    return { items, eqs };
}
function clearAll(p) {
    const inv = p.getComponent("inventory").container; const eq = p.getComponent("equippable");
    inv.clearAll(); for (const es of ES) eq.setEquipment(es, undefined);
}
function restore(p, s) {
    const inv = p.getComponent("inventory").container; const eq = p.getComponent("equippable");
    s.items.forEach((it, i) => { if (it) inv.setItem(i, it); });
    for (const [es, it] of s.eqs) if (it) eq.setEquipment(es, it);
}
let cancelUse = false;
world.beforeEvents.itemUse.subscribe((e) => { if (cancelUse) e.cancel = true; });
system.afterEvents.scriptEventReceive.subscribe((e) => {
    if (e.id !== "test:inv") return;
    const p = e.sourceEntity ?? world.getAllPlayers()[0];
    if (!p) return;
    const eq = p.getComponent("equippable");
    try {
        switch (e.message) {
            case "cancelon": cancelUse = true; break;
            case "canceloff": cancelUse = false; break;
            case "reoff": eq.setEquipment(EquipmentSlot.Offhand, eq.getEquipment(EquipmentSlot.Offhand)); break;
            case "rechest": eq.setEquipment(EquipmentSlot.Chest, eq.getEquipment(EquipmentSlot.Chest)); break;
            case "newoff": eq.setEquipment(EquipmentSlot.Offhand, new ItemStack("minecraft:totem_of_undying", 1)); break;
            case "clearoff": eq.setEquipment(EquipmentSlot.Offhand, undefined); break;
            case "lock": lockItems(p, true); break;
            case "unlock": lockItems(p, false); break;
            case "lockunlock": lockItems(p, true); lockItems(p, false); break;
            case "restore": { const s = snapshot(p); clearAll(p); restore(p, s); break; }
            case "dp": {
                // 見えない所（動的プロパティ）だけ書き換えて入れ直す（重ねられる物は動的プロパティを持てないので飛ばす）
                const inv = p.getComponent("inventory").container;
                let n = 0;
                for (const es of ES) { const it = eq.getEquipment(es); if (!it) continue; try { it.setDynamicProperty("t", (it.getDynamicProperty("t") ?? 0) + 1); eq.setEquipment(es, it); n++; } catch (err) {} }
                for (let i = 0; i < inv.size; i++) { const it = inv.getItem(i); if (!it) continue; try { it.setDynamicProperty("t", (it.getDynamicProperty("t") ?? 0) + 1); inv.setItem(i, it); n++; } catch (err) {} }
                console.warn("INVSYNC dp 書き換えた数 " + n + " 左手の値 " + eq.getEquipment(EquipmentSlot.Offhand)?.getDynamicProperty("t"));
                break;
            }
            case "restore2": { const s = snapshot(p); clearAll(p); system.runTimeout(() => restore(p, s), 6); break; }
        }
        console.warn("INVSYNC " + e.message + " ok");
    } catch (err) { console.warn("INVSYNC " + e.message + " ERR " + String(err)); }
});
