// 遠くのまだ作られていない場所で、ブロックの種類ごとの数を BDS と KDS で比べる（12/11）。地形は同じにならないので割合を見る。
// 結果は「TPROBE <n> <json の一部>」、終わりに「TPROBE end <読めた列の数>」
import { world, system } from "@minecraft/server";
const CX = 1500, CZ = 1500, HALF = 24, Y0 = -63, Y1 = 140;
let done = false;
world.afterEvents.playerSpawn.subscribe((ev) => {
    if (done) return; done = true;
    const p = ev.player;
    system.runTimeout(() => {
        // プレイヤーの位置ではなく tickingarea で読み込ませる（試験の客は動いた先から入力を送らないので、BDS が地形を作らない）
        try { p.dimension.runCommand(`tickingarea add ${CX - HALF} 0 ${CZ - HALF} ${CX + HALF - 1} 0 ${CZ + HALF - 1} tprobe`); } catch (e) { console.warn("TPROBE ta " + e); }
        // 地形ができるまで待つ（4 隅と真ん中の一番下が岩盤になるまで。最大 4 分）
        let tries = 0;
        const ready = () => {
            const dim = p.dimension;
            const pts = [[CX, CZ], [CX - HALF, CZ - HALF], [CX + HALF - 1, CZ - HALF], [CX - HALF, CZ + HALF - 1], [CX + HALF - 1, CZ + HALF - 1]];
            return pts.every(([x, z]) => { try { return dim.getBlock({ x, y: -64, z })?.typeId === "minecraft:bedrock"; } catch { return false; } });
        };
        const wait = () => {
            if (ready()) { console.warn(`TPROBE ready ${tries}`); start(); return; }
            if (++tries > 240) { console.warn("TPROBE timeout"); start(); return; }
            system.runTimeout(wait, 20);
        };
        const start = () => {
            const dim = p.dimension;
            const cnt = {};
            let cols = 0, miss = 0;
            const job = function* () {
                for (let x = CX - HALF; x < CX + HALF; x++) {
                    for (let z = CZ - HALF; z < CZ + HALF; z++) {
                        let ok = true;
                        for (let y = Y0; y <= Y1; y++) {
                            let b;
                            try { b = dim.getBlock({ x, y, z }); } catch { b = undefined; }
                            if (!b) { ok = false; break; }
                            const t = b.typeId;
                            cnt[t] = (cnt[t] ?? 0) + 1;
                        }
                        if (ok) cols++; else miss++;
                        yield;
                    }
                }
                const s = JSON.stringify({ cols, miss, cnt });
                for (let i = 0, n = 0; i < s.length; i += 3000, n++) console.warn(`TPROBE ${n} ${s.slice(i, i + 3000)}`);
                console.warn(`TPROBE end ${cols}`);
            };
            system.runJob(job());
        };
        system.runTimeout(wait, 20 * 5);
    }, 60);
});
