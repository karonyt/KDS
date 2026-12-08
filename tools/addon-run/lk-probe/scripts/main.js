// 全アイテムの localizationKey を BDS から撮る（karo の表 data/vanilla/1.26.66/item_lockeys.json の元）
import { world, system, ItemStack, ItemTypes } from "@minecraft/server";
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    system.runTimeout(() => {
        const all = ItemTypes.getAll().map((t) => t.id).sort();
        let i = 0;
        const step = () => {
            for (const end = Math.min(all.length, i + 100); i < end; i++) {
                let k;
                try { k = new ItemStack(all[i], 1).localizationKey; } catch (err) { k = "ERR " + String(err).slice(0, 80); }
                console.warn(`LK ${all[i]} ${k}`);
            }
            if (i < all.length) system.runTimeout(step, 1); else console.warn("LK DONE " + all.length);
        };
        step();
    }, 40);
});
