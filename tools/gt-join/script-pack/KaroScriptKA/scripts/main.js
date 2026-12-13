// karo-server の karo だけのイベント A（blockChange）の試験（gt-join kevblocks）。起きたことを「KT:ka …」で全員へ返す。
// - after: 範囲 "kb"（!kb で登録）の中だけ（regionIds で絞る）。同じ「原因 前->後」は 1 秒に 1 回だけ言う
// - before: !deny <cause> の原因だけ止めて言う（!deny - で止めない）
// - causes で絞った購読（Grow だけ）は bcG で言う
import { world, system } from "@minecraft/server";

const say = (s) => world.sendMessage("KT:ka " + s);
const k = globalThis.karo;
const short = (id) => (id ?? "-").replace(/^minecraft:/, "");
const pt = (p) => short(p?.type?.id);
const xyz = (b) => (b ? `${b.x},${b.y},${b.z}` : "-");
if (!k) {
    system.run(() => say("nokaro"));
} else {
    const A = k.afterEvents, B = k.beforeEvents;
    let deny = null;
    const last = new Map();
    const once = (key) => {
        const t = system.currentTick, l = last.get(key);
        if (l !== undefined && t - l < 20) return false;
        last.set(key, t);
        return true;
    };
    A.blockChange.subscribe((e) => {
        const key = `${e.cause} ${pt(e.previousPermutation)}->${pt(e.newPermutation)}`;
        if (once(key)) say(`bc ${key} ${xyz(e.block)} src=${short(e.source?.typeId)} r=${e.regionIds.join("|")} dim=${e.dimension?.id === "minecraft:overworld"} liq=${e.isLiquidLayer}`);
    }, { regionIds: ["kb"] });
    B.blockChange.subscribe((e) => {
        if (e.cause !== deny) return;
        e.cancel = true;
        const key = `B ${e.cause}`;
        if (once(key)) say(`bcB ${e.cause} ${pt(e.previousPermutation)}->${pt(e.newPermutation)} ${xyz(e.block)} cancel=${e.cancel} n=${e.blocks?.length ?? 1} src=${short(e.source?.typeId)}`);
    }, { regionIds: ["kb"] });
    A.blockChange.subscribe((e) => { if (once(`G ${e.cause}`)) say(`bcG ${e.cause}`); }, { causes: ["Grow"] });
    world.afterEvents.chatSend.subscribe((e) => {
        const p = e.sender, l = p.location;
        const fx = Math.floor(l.x), fy = Math.floor(l.y), fz = Math.floor(l.z);
        const w = e.message.split(" ");
        if (w[0] === "!kb") {
            k.regions.add("kb", { dimension: p.dimension, min: { x: fx - 8, y: fy - 3, z: fz - 8 }, max: { x: fx + 26, y: fy + 12, z: fz + 10 } });
            say(`kb ${k.regions.getIds().join(",")}`);
        }
        if (w[0] === "!deny") { deny = w[1] === "-" ? null : w[1]; say(`deny ${deny}`); }
        if (w[0] === "!at") {
            const b = p.dimension.getBlock({ x: +w[1], y: +w[2], z: +w[3] });
            const g = b?.permutation?.getState("growth");
            say(`at ${w[1]},${w[2]},${w[3]} ${short(b?.typeId)}${g !== undefined ? " g" + g : ""}`);
        }
    });
    system.run(() => say(`ready ${k.isKaro} ${typeof A.blockChange?.subscribe} ${typeof B.blockChange?.subscribe}`));
}
