// karo が置けなかった地物の種類 9 つを、同じ足場（石の箱・空洞・水・丸太）に置いて、変わったブロックを数える（12/8）。BDS と karo で比べる
import { world, system } from "@minecraft/server";
const log = (s) => console.warn("FP " + s);
const S = (v) => { try { return JSON.stringify(v); } catch (e) { return String(v); } };
const N = 12, Y0 = 90; // 箱は中心 (cx, Y0+N, cz) の 2N+1 角。数えるのは箱 +3
const cases = [
    ["minecraft:amethyst_geode_feature", "solid", [0, 0, 0]],
    ["minecraft:deepslate_diamond_fossil_feature", "solid", [0, 0, 0]],
    ["minecraft:underground_cave_carver_feature", "solid", [0, 0, 0]],
    ["minecraft:moss_patch_feature", "room", [0, -5, 0]],
    ["minecraft:moss_ceiling_feature", "room", [0, 5, 0]],
    ["minecraft:clay_pool_with_dripleaves_feature", "room", [0, -5, 0]],
    ["minecraft:glow_lichen_feature", "room", [0, 0, 0]],
    ["minecraft:underground_glow_lichen_feature", "room", [0, 0, 0]],
    ["minecraft:sculk_patch_feature", "room", [0, -5, 0]],
    ["minecraft:sculk_vein_feature", "room", [0, -5, 0]],
    ["minecraft:shelf_mushroom_feature", "log", [1, 0, 0]],
    ["minecraft:underwater_magma_feature", "water", [0, -5, 0]],
    ["minecraft:glow_lichen_feature", "room", [6, 0, 0]],
    ["minecraft:shelf_mushroom_feature", "log", [0, 0, 0]],
    ["minecraft:shelf_mushroom_feature", "log", [0, 0, 1]],
    ["minecraft:sculk_patch_feature_ancient_city", "room", [0, -6, 0]],
    ["minecraft:moss_patch_feature", "solid", [0, 0, 0]],
    ["minecraft:underwater_magma_feature", "room", [0, -5, 0]],
    ["minecraft:nope_feature", "room", [0, 0, 0]],
];
const cmd = (d, c) => { try { d.runCommand(c); } catch (e) { log("cmd ERR " + c + " " + e); } };
function build(d, c, kind) {
    const [x, y, z] = c;
    const A = (dx, dy, dz) => `${x + dx} ${y + dy} ${z + dz}`;
    cmd(d, `fill ${A(-N - 3, -N - 3, -N - 3)} ${A(N + 3, N + 3, N + 3)} air`);
    if (kind === "log") { cmd(d, `fill ${A(0, -6, 0)} ${A(0, 6, 0)} oak_log`); cmd(d, `fill ${A(-2, -7, -2)} ${A(2, -7, 2)} grass_block`); return; }
    cmd(d, `fill ${A(-N, -N, -N)} ${A(N, N, N)} stone`);
    if (kind === "room" || kind === "water") cmd(d, `fill ${A(-6, -6, -6)} ${A(6, 6, 6)} ${kind === "water" ? "water" : "air"}`);
}
function snap(d, c) {
    const m = new Map();
    const R = N + 3;
    for (let dx = -R; dx <= R; dx++) for (let dy = -R; dy <= R; dy++) for (let dz = -R; dz <= R; dz++) {
        const b = d.getBlock({ x: c[0] + dx, y: c[1] + dy, z: c[2] + dz });
        m.set(`${dx},${dy},${dz}`, b ? b.permutation.type.id.replace("minecraft:", "") : "?");
    }
    return m;
}
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    const p = e.player, d = p.dimension;
    let t = 40;
    cases.forEach(([name, kind, off], i) => {
        const c = [Math.floor(p.location.x) + 200 + i * 48, Y0 + N, Math.floor(p.location.z)];
        let before;
        system.runTimeout(() => p.teleport({ x: c[0] + 0.5, y: c[1] + N + 8, z: c[2] + 0.5 }), t);
        system.runTimeout(() => build(d, c, kind), t + 60);
        system.runTimeout(() => { before = snap(d, c); }, t + 70);
        system.runTimeout(() => {
            let r;
            try { r = d.placeFeature(name, { x: c[0] + off[0], y: c[1] + off[1], z: c[2] + off[2] }, true); } catch (err) { r = "ERR " + String(err?.name) + "|" + String(err?.message).replace(/\n/g, "\\n"); }
            system.runTimeout(() => {
                const after = snap(d, c);
                const diff = new Map();
                let n = 0, ys = [1e9, -1e9];
                for (const [k, v] of after) { const b = before.get(k); if (b !== v) { n++; const key = `${b}>${v}`; diff.set(key, (diff.get(key) ?? 0) + 1); const dy = +k.split(",")[1]; ys = [Math.min(ys[0], dy), Math.max(ys[1], dy)]; } }
                log(`${name} ret=${S(r)} changed=${n} dy=${S(n ? ys : [])} ${S([...diff].sort((a, b) => b[1] - a[1]).slice(0, 12))}`);
            }, 5);
        }, t + 75);
        t += 120;
    });
    system.runTimeout(() => { try { d.placeFeatureRule("minecraft:nope_rule", p.location); } catch (err) { log("rule unknown ERR " + err?.name + "|" + err?.message); } log("DONE"); }, t + 20);
});
