// 試験だけ: 試験鯖には bds_enhancer が無く、MakeCountry の ban.ts が「checking」の印を残した人を蹴るので、入った人の印を外す
import { system, world } from "@minecraft/server";
world.afterEvents.playerSpawn.subscribe((ev) => {
    const p = ev.player;
    for (const t of [5, 20, 40, 80, 120]) system.runTimeout(() => { try { if (p.isValid && p.hasTag("checking")) p.removeTag("checking"); } catch {} }, t);
});
