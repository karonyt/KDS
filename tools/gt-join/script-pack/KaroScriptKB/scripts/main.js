// karo-server の karo だけのイベント（容器・ホッパー）の試験（gt-join kevcont）。起きたことを「KT:kb …」で全員へ返す。
// 決まり: 樽は開かせない・ダイヤは動かさない（containerItemMove・hopperItemMove の before で止める）。
import { world, system } from "@minecraft/server";

const say = (s) => world.sendMessage("KT:kb " + s);
const k = globalThis.karo;
if (!k) {
    system.run(() => say("nokaro"));
} else {
    const A = k.afterEvents, B = k.beforeEvents;
    const it = (i) => (i ? `${i.typeId}x${i.amount}` : "-");
    const sl = (x) => `${x.type}:${x.slot ?? "-"}`;
    const at = (x) => `${x.type}${x.block ? "@" + x.block.x : ""}`;
    B.containerOpen.subscribe((e) => {
        if (e.containerType === "minecraft:barrel") e.cancel = true;
        say(`openB ${e.containerType} cancel=${e.cancel}`);
    });
    A.containerOpen.subscribe((e) => say(`open ${e.containerType} ${e.block?.typeId ?? e.entity?.typeId}`));
    B.containerItemMove.subscribe((e) => {
        if (e.itemStack.typeId === "minecraft:diamond") e.cancel = true;
        say(`moveB ${sl(e.from)}->${sl(e.to)} ${it(e.itemStack)} ${e.containerType} cancel=${e.cancel}`);
    }, { containerTypes: ["minecraft:chest"] });
    A.containerItemMove.subscribe((e) => say(`move ${sl(e.from)}->${sl(e.to)} ${it(e.itemStack)} ${e.containerType}`));
    // 持ち物の中だけの動きは includePlayerInventory を付けた購読にだけ来る
    A.containerItemMove.subscribe((e) => say(`pmove ${sl(e.from)}->${sl(e.to)} ${it(e.itemStack)}`), { includePlayerInventory: true });
    B.hopperItemMove.subscribe((e) => {
        if (e.itemStack.typeId === "minecraft:diamond") e.cancel = true;
        say(`hopB ${e.block.x} ${at(e.from)}->${at(e.to)} ${it(e.itemStack)} cancel=${e.cancel}`);
    }, { regionIds: ["hop"] });
    A.hopperItemMove.subscribe((e) => say(`hop ${e.block.x} ${at(e.from)}->${at(e.to)} ${it(e.itemStack)} [${e.regionIds.join(",")}]`), { regionIds: ["hop"] });
    world.afterEvents.chatSend.subscribe((e) => {
        const p = e.sender, a = e.message.split(" ");
        // !hreg x0 y0 z0 x1 y1 z1: ホッパーの範囲（max は含まない）
        if (a[0] === "!hreg") {
            const n = a.slice(1).map(Number);
            k.regions.add("hop", { dimension: p.dimension, min: { x: n[0], y: n[1], z: n[2] }, max: { x: n[3], y: n[4], z: n[5] } });
            say(`hreg ${k.regions.getIds().join(",")}`);
        }
        // !count x y z: 入れ物の中身
        if (a[0] === "!count") {
            const [x, y, z] = a.slice(1).map(Number);
            const c = p.dimension.getBlock({ x, y, z })?.getComponent("inventory")?.container;
            const v = [];
            for (let i = 0; c && i < c.size; i++) {
                const s = c.getItem(i);
                if (s) v.push(`${i}=${s.typeId}x${s.amount}`);
            }
            say(`count ${x} ${c ? v.join(",") || "empty" : "none"}`);
        }
    });
    system.run(() => say(`ready ${k.isKaro}`));
}
