// 品の動的プロパティの試験（gt-join itemdp）。返事は「KT:dp …」で全員へ。
//   !dpset <slot> <値>   : 持ち物 slot の品に bp:data:len=1・bp:data_0=<値>・num=7・flag=true・vec を付ける
//   !dpget <slot>        : 持ち物 slot の品の動的プロパティを返す
//   !dpchest x y z       : 入れ物の中身ごとの動的プロパティを返す
import { world, system } from "@minecraft/server";

const say = (s) => world.sendMessage("KT:dp " + s);
const desc = (i) => {
    if (!i) return "-";
    const ids = i.getDynamicPropertyIds().filter((k) => k !== "karo:carry").sort();
    return `${i.typeId}x${i.amount}{` + ids.map((k) => `${k}=${JSON.stringify(i.getDynamicProperty(k))}`).join(";") + "}";
};
world.afterEvents.chatSend.subscribe((e) => {
    const a = e.message.trim().split(/\s+/);
    const p = e.sender;
    system.run(() => {
        try {
            const inv = p.getComponent("minecraft:inventory").container;
            if (a[0] === "!dpset") {
                const s = Number(a[1]);
                const it = inv.getItem(s);
                if (!it) return say(`set ${s} none`);
                it.setDynamicProperty("bp:data:len", 1);
                it.setDynamicProperty("bp:data_0", a[2] ?? "x");
                it.setDynamicProperty("num", 7);
                it.setDynamicProperty("flag", true);
                it.setDynamicProperty("vec", { x: 1, y: 2, z: 3 });
                inv.setItem(s, it);
                say(`set ${s} ${desc(inv.getItem(s))}`);
            } else if (a[0] === "!dpget") {
                const s = Number(a[1]);
                say(`get ${s} ${desc(inv.getItem(s))}`);
            } else if (a[0] === "!dpall") {
                const l = [];
                for (let s = 0; s < inv.size; s++) { const it = inv.getItem(s); if (it) l.push(`${s}:${desc(it)}`); }
                say(`all ${l.join(" ")}`);
            } else if (a[0] === "!dpchest") {
                const b = p.dimension.getBlock({ x: Number(a[1]), y: Number(a[2]), z: Number(a[3]) });
                const c = b?.getComponent("minecraft:inventory")?.container;
                if (!c) return say("chest none");
                const l = [];
                for (let s = 0; s < c.size; s++) { const it = c.getItem(s); if (it) l.push(`${s}:${desc(it)}`); }
                say(`chest ${l.join(" ")}`);
            }
        } catch (err) {
            say(`err ${err}`);
        }
    });
});
system.run(() => say("ready"));
