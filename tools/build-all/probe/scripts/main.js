// tools/build-all が使う BDS 用の撮影パック。ログ（content-log-console-output）に次の行を出す:
//   BSV <状態の名前> <validValues の JSON>   … BlockStates.getAll() の全部（data/block_states_list.json の元）。最後に "BSV END <数>"
//   ARCH <アイテム> <タグ,タグ>              … minecraft:sulfur_cube_archetype_ で始まるタグを持つアイテム（data/vanilla/1.26.66/sulfur_archetypes.json の元）。最後に "ARCH END <数>"
import { world, system, BlockStates, ItemStack, ItemTypes } from "@minecraft/server";
world.afterEvents.worldLoad.subscribe(() => {
    system.run(() => {
        let n = 0;
        for (const s of BlockStates.getAll()) {
            console.warn(`BSV ${s.id} ${JSON.stringify(s.validValues)}`);
            n++;
        }
        console.warn(`BSV END ${n}`);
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
