// tools/build-all が使う BDS 用の撮影パック。ログ（content-log-console-output）に次の行を出す:
//   BSV <状態の名前> <validValues の JSON>   … BlockStates.getAll() の全部（data/block_states_list.json の元）。最後に "BSV END <数>"
//   PERM <ブロック> <状態の JSON>            … 全ブロックの全状態。最後に "PERM END <数>"
//   ARCH <アイテム> <タグ,タグ>              … minecraft:sulfur_cube_archetype_ で始まるタグを持つアイテム（data/vanilla/1.26.66/sulfur_archetypes.json の元）。最後に "ARCH END <数>"
import { world, system, BlockStates, BlockTypes, BlockPermutation, ItemStack, ItemTypes } from "@minecraft/server";
world.afterEvents.worldLoad.subscribe(() => {
    system.run(() => {
        let n = 0;
        for (const s of BlockStates.getAll()) {
            console.warn(`BSV ${s.id} ${JSON.stringify(s.validValues)}`);
            n++;
        }
        console.warn(`BSV END ${n}`);
        // PERM: 全ブロックの全状態（block_states.nbt に無い新しいブロックを足す元。tools/build-all/add-bds-blocks.py）
        const vals = new Map();
        for (const x of BlockStates.getAll()) vals.set(x.id, JSON.parse(JSON.stringify(x.validValues)));
        const types = BlockTypes.getAll().map((t) => t.id).sort();
        let bi = 0, pn = 0;
        const pstep = () => {
            for (const end = Math.min(types.length, bi + 40); bi < end; bi++) {
                const id = types[bi];
                let def;
                try { def = BlockPermutation.resolve(id); } catch (err) { continue; }
                const keys = Object.keys(def.getAllStates()).sort();
                const seen = new Set();
                const walk = (i, cur) => {
                    if (i === keys.length) {
                        let p;
                        try { p = BlockPermutation.resolve(id, cur); } catch (err) { return; }
                        const st = p.getAllStates();
                        const j = JSON.stringify(Object.fromEntries(Object.keys(st).sort().map((k) => [k, st[k]])));
                        if (!seen.has(j)) { seen.add(j); console.warn(`PERM ${id} ${j}`); pn++; }
                        return;
                    }
                    const vv = vals.get(keys[i]) ?? [];
                    for (let q = 0; q < vv.length; q++) walk(i + 1, { ...cur, [keys[i]]: vv[q] });
                };
                walk(0, {});
            }
            if (bi < types.length) system.runTimeout(pstep, 1); else console.warn(`PERM END ${pn}`);
        };
        pstep();
    });
});
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    system.runTimeout(() => {
        const all = ItemTypes.getAll().map((t) => t.id).sort();
        let i = 0, n = 0;
        const step = () => {
            for (const end = Math.min(all.length, i + 100); i < end; i++) {
                let tags = [];
                try { tags = new ItemStack(all[i], 1).getTags().filter((t) => t.startsWith("minecraft:sulfur_cube_archetype_")); } catch (err) { tags = []; }
                if (tags.length) { console.warn(`ARCH ${all[i]} ${tags.join(",")}`); n++; }
            }
            if (i < all.length) system.runTimeout(step, 1); else console.warn(`ARCH END ${n}`);
        };
        step();
    }, 60);
});
