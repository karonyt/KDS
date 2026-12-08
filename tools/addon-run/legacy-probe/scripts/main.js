// 古いブロック名・数字の data 値が BDS でどう読み替わるかを書く（BlockPermutation.resolve・setBlockType・コマンド）。
import { world, system, BlockPermutation, BlockStates } from "@minecraft/server";
const log = (s) => console.warn("LGP " + s);
const st = (p) => `${p.type.id} ${JSON.stringify(p.getAllStates())}`;
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    system.runTimeout(() => {
        const d = world.getDimension("overworld");
        const resolves = [
            ["minecraft:planks", { wood_type: "birch" }], ["minecraft:planks"], ["planks", { wood_type: "jungle" }],
            ["minecraft:grass"], ["minecraft:wool", { color: "red" }], ["minecraft:stone", { stone_type: "granite" }],
            ["minecraft:log", { old_log_type: "spruce" }], ["minecraft:stone_slab", { stone_slab_type: "brick" }],
            ["minecraft:concrete", { color: "blue" }], ["minecraft:birch_planks", { wood_type: "birch" }], ["minecraft:no_such_block"],
        ];
        for (const [n, s] of resolves) { try { log(`resolve ${n} ${JSON.stringify(s ?? null)} -> ${st(BlockPermutation.resolve(n, s))}`); } catch (err) { log(`resolve ${n} ${JSON.stringify(s ?? null)} -> ERR ${err}`); } }
        const pl = e.player.location;
        let x = Math.floor(pl.x) + 2;
        const Y = Math.min(300, Math.floor(pl.y) + 20), Z = Math.floor(pl.z);
        const at = (x) => { const b = d.getBlock({ x, y: Y, z: Z }); return b ? st(b.permutation) : "undefined"; };
        for (const t of ["minecraft:planks", "minecraft:grass", "minecraft:wool", "minecraft:log"]) {
            x++; try { d.setBlockType({ x, y: Y, z: Z }, t); log(`setBlockType ${t} -> ${at(x)}`); } catch (err) { log(`setBlockType ${t} -> ERR ${err}`); }
        }
        const cmds = ["planks 2", "wool 14", "stone 1", "log 1", 'planks ["wood_type"="acacia"]', "wool", "grass", "concrete 11", "5", "35 14", "stone_slab 4", "minecraft:wool 3"];
        for (const c of cmds) {
            x++;
            let r;
            try { r = d.runCommand(`setblock ${x} ${Y} ${Z} ${c}`).successCount; } catch (err) { r = "ERR " + String(err).slice(0, 120); }
            log(`setblock ${c} -> ${r} ${at(x)}`);
        }
        x++; d.runCommand(`setblock ${x} ${Y} ${Z} red_wool`);
        for (const c of ["wool 14", "wool", "red_wool", 'wool ["color"="red"]']) {
            let r; try { r = d.runCommand(`testforblock ${x} ${Y} ${Z} ${c}`).successCount; } catch (err) { r = "ERR " + String(err).slice(0, 120); }
            log(`testforblock(red_wool) ${c} -> ${r}`);
        }
        x++; let r; try { r = d.runCommand(`fill ${x} ${Y} ${Z} ${x} ${Y} ${Z} wool 5`).successCount; } catch (err) { r = "ERR " + String(err).slice(0, 120); } log(`fill wool 5 -> ${r} ${at(x)}`);
        // 今の名前のときの状態（BDS は消えた状態も見せるか）
        const now = [["minecraft:red_wool"], ["minecraft:red_wool", { color: "blue" }], ["minecraft:oak_log"], ["minecraft:stone"], ["minecraft:granite"],
            ["minecraft:stone", { stone_type: "stone" }], ["minecraft:log", { old_log_type: "spruce", pillar_axis: "x" }], ["minecraft:wool", { color: "red", foo: 1 }],
            ["minecraft:oak_planks"], ["minecraft:grass_block"], ["minecraft:brick_slab"], ["minecraft:smooth_stone_slab"], ["minecraft:stone_slab"],
            ["minecraft:red_wool", { foo: 1 }], ["minecraft:red_wool", { color: "nope" }], ["minecraft:oak_log", { pillar_axis: "q" }], ["minecraft:birch_planks", { wood_type: "oak" }],
            ["minecraft:oak_log", { old_log_type: "birch", pillar_axis: "z" }], ["minecraft:stone", { stone_type: "diorite" }], ["minecraft:brick_slab", { top_slot_bit: true }], ["minecraft:wool", { color: 3 }]];
        for (const [n, s] of now) { try { log(`resolve ${n} ${JSON.stringify(s ?? null)} -> ${st(BlockPermutation.resolve(n, s))}`); } catch (err) { log(`resolve ${n} ${JSON.stringify(s ?? null)} -> ERR ${err}`); } }
        x++; d.runCommand(`setblock ${x} ${Y} ${Z} red_wool`); log(`placed red_wool -> ${at(x)}`);
        const p = d.getBlock({ x, y: Y, z: Z }).permutation;
        for (const f of [() => p.getState("color"), () => st(p.withState("color", "blue")), () => p.matches("minecraft:wool", { color: "red" }), () => p.matches("minecraft:red_wool", { color: "red" }), () => p.matches("minecraft:red_wool"), () => JSON.stringify(Object.keys(p.getAllStates()))]) {
            try { log(`perm ${f.toString().slice(6)} -> ${f()}`); } catch (err) { log(`perm ${f.toString().slice(6)} -> ERR ${err}`); }
        }
        x++; d.runCommand(`setblock ${x} ${Y} ${Z} oak_log ["pillar_axis"="x"]`); log(`placed oak_log x -> ${at(x)}`);
        // コマンドで消えた状態を使う形
        const ac = ['red_wool ["color"="blue"]', 'red_wool ["color"="red"]', 'oak_log ["old_log_type"="birch"]', 'oak_log ["old_log_type"="birch","pillar_axis"="x"]',
            'brick_slab ["top_slot_bit"=true]', 'brick_slab ["stone_slab_type"="quartz"]', 'red_wool ["foo"=1]', 'red_wool ["color"="nope"]', 'red_wool ["color"=3]', 'oak_planks ["wood_type"="birch"]'];
        for (const c of ac) {
            x++;
            let r; try { r = d.runCommand(`setblock ${x} ${Y} ${Z} ${c}`).successCount; } catch (err) { r = "ERR " + String(err).slice(0, 140).replace(/\n/g, " "); }
            log(`asetblock ${c} -> ${r} ${at(x)}`);
        }
        x++; d.runCommand(`setblock ${x} ${Y} ${Z} red_wool`);
        for (const c of ['red_wool ["color"="red"]', 'red_wool ["color"="blue"]', 'wool ["color"="red"]', 'blue_wool ["color"="red"]', 'red_wool ["foo"=1]']) {
            let r; try { r = d.runCommand(`testforblock ${x} ${Y} ${Z} ${c}`).successCount; } catch (err) { r = "ERR " + String(err).slice(0, 140).replace(/\n/g, " "); }
            log(`atestforblock(red_wool) ${c} -> ${r}`);
        }
        x++; let fr; try { fr = d.runCommand(`fill ${x} ${Y} ${Z} ${x} ${Y} ${Z} red_wool ["color"="lime"]`).successCount; } catch (err) { fr = "ERR " + err; } log(`afill red_wool color lime -> ${fr} ${at(x)}`);
        // BlockStates
        try {
            const all = BlockStates.getAll();
            log(`BlockStates.getAll n=${all.length} first=${all.slice(0, 8).map((s) => s.id).join(",")}`);
            for (const k of ["color", "top_slot_bit", "pillar_axis", "minecraft:vertical_half", "old_log_type", "wood_type", "direction"]) {
                const t = BlockStates.get(k);
                let vv; try { const v = t?.validValues; vv = `${typeof v} isArray=${Array.isArray(v)} len=${v?.length} json=${JSON.stringify(v)?.slice(0, 200)}`; } catch (err) { vv = "ERR " + err; }
                log(`BlockStates.get ${k} -> ${t ? t.id : "undefined"} ${vv}`);
            }
            log(`BlockStates ids ${JSON.stringify(all.map((s) => s.id))}`);
            for (const t of all) log(`BSV ${t.id} ${JSON.stringify(t.validValues)}`);
        } catch (err) { log("BlockStates ERR " + err); }
        log("done");
    }, 60);
});
