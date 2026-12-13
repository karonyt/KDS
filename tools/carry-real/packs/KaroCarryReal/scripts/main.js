// 試験だけ（carry-real）: 本物の MakeCountry の鯖移動（scriptevent karo:transfer → savePlayerData → 行き先の loadPlayerData）で品を運ぶ。
// 段階は偽の Core の /carryreal/phase で決める: A（品を持たせて hunterdungeon へ）・B（着いた品を出して earth へ）・D（戻った品を出す）
import { world, system } from "@minecraft/server";
import { http, HttpRequest, HttpRequestMethod } from "@minecraft/server-net";

const say = (s) => console.warn(`carryreal: ${s}`);
const show = (ph, k, it) => say(`${ph} ${k} ${it ? JSON.stringify(it._d) : "null"}`);
const EQ = ["Head", "Chest", "Legs", "Feet", "Offhand"];

async function phase() {
    const req = new HttpRequest("http://127.0.0.1:10015/carryreal/phase");
    req.method = HttpRequestMethod.Get;
    const res = await http.request(req);
    return JSON.parse(res.body).phase;
}

function dump(ph, p) {
    const inv = p.getComponent("inventory").container;
    for (let i = 0; i < inv.size; i++) { const it = inv.getItem(i); if (it) show(ph, `inv${i}`, it); }
    const eq = p.getComponent("equippable");
    for (const s of EQ) { const it = eq.getEquipment(s); if (it) show(ph, `eq${s}`, it); }
}

// 移動の保存が済んだころに送り元から外す（試験の bot は Transfer で切れないので、残るとアドオンの「移動を確かめられない」戻しが
// ログイン鯖の行き先を送り元へ戻してしまう。本番は Transfer で切れる）
async function kickLater(p) {
    await system.waitTicks(60);
    try { if (p.isValid) world.getDimension("overworld").runCommand(`kick "${p.name}"`); } catch (e) { say(`kick できない ${e}`); }
}

world.afterEvents.playerSpawn.subscribe((ev) => {
    if (!ev.initialSpawn) return;
    const p = ev.player;
    system.run(async () => {
        try {
            // MakeCountry の読み込み（status:loading）が付いて外れるのを待つ
            let seen = false;
            for (let t = 0; t < 1200; t += 5) {
                await system.waitTicks(5);
                if (!p.isValid) return;
                const l = p.hasTag("status:loading");
                if (l) seen = true;
                if (seen && !l) break;
                if (!seen && t >= 200) break; // 付いて外れるのが見えなかった（読み込みが先に済んだ）
            }
            say(`読み込み ${seen ? "済" : "見えず"}`);
            await system.waitTicks(20);
            const ph = await phase();
            say(`段階 ${ph}`);
            if (ph === "A") {
                const dim = p.dimension, l = p.location;
                const at = { x: Math.floor(l.x) + 2, y: Math.floor(l.y), z: Math.floor(l.z) + 2 };
                dim.runCommand(`structure load carryreal:items ${at.x} ${at.y} ${at.z}`);
                await system.waitTicks(5);
                const c = dim.getBlock(at)?.getComponent("inventory")?.container;
                if (!c) { say("NG チェストが無い"); return; }
                const inv = p.getComponent("inventory").container, eq = p.getComponent("equippable");
                inv.clearAll();
                for (let i = 0; i < c.size; i++) {
                    const it = c.getItem(i);
                    if (!it) continue;
                    if (i < 24) inv.setItem(i, it);
                    else eq.setEquipment({ 24: "Head", 25: "Chest", 26: "Offhand" }[i], it);
                }
                dim.runCommand(`setblock ${at.x} ${at.y} ${at.z} air`);
                await system.waitTicks(5);
                dump("A", p);
                say("A 移動へ");
                p.runCommand("scriptevent karo:transfer hunterdungeon");
                await kickLater(p);
            } else if (ph === "B") {
                dump("B", p);
                say("B 移動へ");
                p.runCommand("scriptevent karo:transfer earth");
                await kickLater(p);
            } else if (ph === "D") {
                dump("D", p);
                say("D 済");
            }
        } catch (e) { say(`NG ${e} ${e?.stack ?? ""}`); }
    });
});
