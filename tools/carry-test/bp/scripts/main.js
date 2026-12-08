// karo:carry の試験（tools/carry-test/run.sh）。入った人の名前で役を決める（下の tag）:
// - 送り元（A）: 構造物 carrytest:items（チェストに表の品）を置き、中身をアドオンと同じ containerToData で偽の Core へ /save する
// - 行き先（B）: 偽の Core から /load し、アドオンと同じ createItemStackFromData で作ってチェストへ入れる
// どちらも 1 品ずつ「carrytest: <役> <枠> <_d の JSON>」を出す（run.sh が見比べる）。
// containerToData と createItemStackFromData は MakeCountry/src/plugins/karoearth/transfer.ts の写し（型の注記を外しただけ）。
import { world, system, ItemStack, ItemComponentTypes, EnchantmentTypes, Potions } from "@minecraft/server";
import { http, HttpRequest, HttpRequestMethod, HttpHeader } from "@minecraft/server-net";

const URL = "http://127.0.0.1:10015";

function containerToData(item) {
    if (!item) return undefined;
    const dyp = (item.getDynamicPropertyIds() || []).map((id) => ({
        id,
        data: item.getDynamicProperty(id)
    }));
    const enchantments = item.getComponent(ItemComponentTypes.Enchantable)?.getEnchantments().map((ench) => ({
        typeId: ench.type.id,
        level: ench.level
    }));
    const potionComponent = item.getComponent(ItemComponentTypes.Potion);
    let potion = [];
    if (potionComponent?.isValid) {
        potion.push({ id: potionComponent.potionEffectType.id, durationTicks: potionComponent.potionEffectType?.durationTicks, deliveryType: potionComponent.potionDeliveryType.id })
    };
    const damage = item.getComponent(ItemComponentTypes.Durability)?.damage;
    return {
        typeId: item.typeId,
        amount: item.amount,
        nameTag: item.nameTag,
        lore: item.getLore(),
        enchantments: enchantments,
        nbt: damage,
        dyp: dyp,
        potion: potion,
    };
}

function createItemStackFromData(itemData) {
    let itemStack = new ItemStack(itemData.typeId);
    const potionComponent = itemStack.getComponent(ItemComponentTypes.Potion);
    if (potionComponent && itemData.potion) {
        if (itemData.potion.length > 0) {
            const potion = itemData.potion[0]
            itemStack = Potions.resolve(potion.id, potion.deliveryType);
        };
    };
    itemStack.amount = itemData.amount;
    if (itemData.nameTag) itemStack.nameTag = itemData.nameTag;
    if (itemData.lore) itemStack.setLore(itemData.lore);
    const durability = itemStack.getComponent("durability");
    if (durability && itemData.nbt) durability.damage = itemData.nbt;
    const enchantable = itemStack.getComponent(ItemComponentTypes.Enchantable);
    if (enchantable && itemData.enchantments) {
        for (const enchData of itemData.enchantments) {
            const type = EnchantmentTypes.get(enchData.typeId);
            if (type) enchantable.addEnchantment({ type, level: enchData.level });
        }
    }
    if (itemData.dyp) {
        for (const dypData of itemData.dyp) {
            itemStack.setDynamicProperty(dypData.id, dypData.data);
        }
    }
    return itemStack;
}

async function post(path, body) {
    const req = new HttpRequest(URL + path);
    req.method = HttpRequestMethod.Post;
    req.body = JSON.stringify(body);
    req.headers = [new HttpHeader("Content-Type", "application/json")];
    const res = await http.request(req);
    return res.status === 200 ? JSON.parse(res.body) : null;
}

const show = (role, i, it) => console.warn(`carrytest: ${role} ${i} ${it ? JSON.stringify(it._d) : "null"}`);

world.afterEvents.playerSpawn.subscribe((ev) => {
    if (!ev.initialSpawn) return;
    const p = ev.player;
    const dim = p.dimension;
    const l = p.location;
    const at = { x: Math.floor(l.x) + 2, y: Math.floor(l.y), z: Math.floor(l.z) + 2 };
    system.runTimeout(async () => {
        try {
            // CarryA: 構造物の品を保存（A）・CarryB: 戻す（B）・CarryB2: B のチェストを保存（C）・CarryA2: A へ戻す（D）
            const tag = { CarryA: "A", CarryB: "B", CarryB2: "C", CarryA2: "D" }[p.name] ?? "B";
            const mode = tag === "A" || tag === "C" ? "save" : "load";
            if (mode === "save") {
                if (tag === "A") dim.runCommand(`structure load carrytest:items ${at.x} ${at.y} ${at.z}`);
                await system.waitTicks(5);
                const c = dim.getBlock(at)?.getComponent("inventory")?.container;
                if (!c) { console.warn("carrytest: NG チェストが無い"); return; }
                const contents = [];
                for (let i = 0; i < c.size; i++) {
                    const it = c.getItem(i);
                    if (!it) { contents.push(undefined); continue; }
                    show(tag, i, it);
                    contents.push(containerToData(it));
                }
                const saved = JSON.stringify(contents);
                console.warn(`carrytest: ${tag} 保存 ${saved.length} 字・karo:carry ${(saved.match(/karo:carry/g) ?? []).length} 個`);
                await post("/save", { playerName: "carrytest", data: { inventory: { contents } } });
                console.warn(`carrytest: ${tag} 済`);
            } else {
                const r = await post("/load", { playerName: "carrytest" });
                const contents = r?.data?.inventory?.contents;
                if (!contents) { console.warn("carrytest: NG 読めない"); return; }
                dim.runCommand(`setblock ${at.x} ${at.y} ${at.z} air`);
                dim.runCommand(`setblock ${at.x} ${at.y} ${at.z} chest`);
                await system.waitTicks(2);
                const c = dim.getBlock(at)?.getComponent("inventory")?.container;
                for (let i = 0; i < contents.length; i++) {
                    if (!contents[i]) continue;
                    try { c.setItem(i, createItemStackFromData(contents[i])); } catch (e) { console.warn(`carrytest: ${tag} ${i} 作れない ${e}`); }
                }
                for (let i = 0; i < c.size; i++) { const it = c.getItem(i); if (it) show(tag, i, it); }
                console.warn(`carrytest: ${tag} 済`);
            }
        } catch (e) { console.warn(`carrytest: NG ${e} ${e?.stack ?? ""}`); }
    }, 40);
});
