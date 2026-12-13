// karo-server の karo だけのイベントの試験（gt-join kev*）。届いたイベントを「KE:<A|B> <名前> 欄=値 …」で全員へ返す。
//   /scriptevent ke:sub <名前> [options の JSON]   after と before の両方を購読（options はどちらにも）
//   /scriptevent ke:unsub <名前>                   両方の購読を外す
//   /scriptevent ke:cancel <名前> <on|off>        before で cancel = true にする
//   /scriptevent ke:rw <名前> <欄> <JSON>          before で欄を書き換える（itemStack 系は {"item":"minecraft:diamond","n":3}）
//   /scriptevent ke:region <id> <JSON>            karo.regions.add
//   /scriptevent ke:near <id> <JSON>              karo.nearby.add
import { world, system, ItemStack, Player, Entity, Block, Dimension } from "@minecraft/server";

const say = (s) => world.sendMessage("KE:" + s);
const k = globalThis.karo;
const subs = new Map();
const cancel = new Set();
const rw = new Map();
const fmt = (v, d = 0) => {
    if (v === undefined) return "-";
    if (v === null) return "null";
    if (v instanceof Player) return v.name;
    if (v instanceof Entity) return v.typeId;
    if (v instanceof Block) return `${v.typeId}@${v.x},${v.y},${v.z}`;
    if (v instanceof ItemStack) return `${v.typeId}x${v.amount}`;
    if (v instanceof Dimension) return v.id;
    if (Array.isArray(v)) return "[" + v.map((x) => fmt(x, d + 1)).join(";") + "]";
    if (typeof v === "number") return Number.isInteger(v) ? String(v) : v.toFixed(2);
    if (typeof v === "object" && d < 2) return "{" + Object.entries(v).map(([a, b]) => `${a}:${fmt(b, d + 1)}`).join(",") + "}";
    return String(v);
};
const line = (tag, name, ev) => `${tag} ${name} ` + Object.keys(ev).filter((x) => x !== "cancel").map((x) => `${x}=${fmt(ev[x])}`).join(" ");
const val = (j) => (j && typeof j === "object" && "item" in j ? (j.item ? new ItemStack(j.item, j.n ?? 1) : undefined) : j);

system.afterEvents.scriptEventReceive.subscribe((e) => {
    if (!e.id.startsWith("ke:")) return;
    const m = e.message.trim();
    const sp = m.indexOf(" ");
    const a = sp < 0 ? m : m.slice(0, sp), rest = sp < 0 ? "" : m.slice(sp + 1).trim();
    try {
        switch (e.id) {
            case "ke:sub": {
                const opts = rest ? JSON.parse(rest) : undefined;
                const s = {};
                if (k.afterEvents[a]) s.a = k.afterEvents[a].subscribe((ev) => say(line("A", a, ev)), opts);
                if (k.beforeEvents[a]) s.b = k.beforeEvents[a].subscribe((ev) => {
                    const t = line("B", a, ev);
                    system.run(() => say(t));
                    if (cancel.has(a)) ev.cancel = true;
                    for (const [f, j] of rw.get(a) ?? []) ev[f] = val(j);
                }, opts);
                subs.set(a, s);
                say(`subbed ${a} a=${!!s.a} b=${!!s.b}`);
                break;
            }
            case "ke:unsub": {
                const s = subs.get(a);
                if (s?.a) k.afterEvents[a].unsubscribe(s.a);
                if (s?.b) k.beforeEvents[a].unsubscribe(s.b);
                subs.delete(a);
                say(`unsubbed ${a}`);
                break;
            }
            case "ke:cancel": if (rest === "on") cancel.add(a); else cancel.delete(a); say(`cancel ${a} ${rest}`); break;
            case "ke:rw": {
                const i = rest.indexOf(" ");
                const f = rest.slice(0, i), j = JSON.parse(rest.slice(i + 1));
                if (!rw.has(a)) rw.set(a, new Map());
                rw.get(a).set(f, j);
                say(`rw ${a} ${f}`);
                break;
            }
            case "ke:rwclear": rw.delete(a); say(`rwclear ${a}`); break;
            case "ke:region": k.regions.add(a, JSON.parse(rest)); say(`region ${a}`); break;
            case "ke:near": k.nearby.add(a, JSON.parse(rest)); say(`near ${a}`); break;
            case "ke:names": say(`names A=${Object.keys(k.afterEvents).join(",")} B=${Object.keys(k.beforeEvents).join(",")}`); break;
        }
    } catch (err) { say(`err ${e.id} ${err}`); }
});
world.afterEvents.worldLoad.subscribe(() => say(k ? "ready" : "nokaro"));
