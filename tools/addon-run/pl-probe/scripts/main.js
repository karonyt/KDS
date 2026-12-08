// BDS 1.26.66 の Player の新しい物（fogSettings・getPing・persistentId・getSplitScreenSlot）と、手なずけの欄を撮る。出力は "PL " で始まる行。
import { world, system } from "@minecraft/server";
const out = (...a) => console.warn("PL " + a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" "));
const err = (e) => (e && typeof e === "object" ? { name: e.name, message: e.message, keys: Object.keys(e), reason: e.reason } : String(e));
const tryv = (label, f) => { try { const v = f(); out(label, "=", v === undefined ? "undefined" : v); return v; } catch (e) { out(label, "ERR", err(e)); } };
world.afterEvents.playerSpawn.subscribe(({ player: p, initialSpawn }) => { if (initialSpawn) system.runTimeout(() => run(p), 40); });
world.afterEvents.entityTamed?.subscribe((e) => out("ev tamed", Object.keys(e), e.entity?.typeId, e.player?.name ?? e.tamer?.name));
world.beforeEvents.entityTamed?.subscribe((e) => out("ev tamed(before)", Object.keys(e)));
function run(p) {
    tryv("ping", () => [p.getPing(), typeof p.getPing()]);
    tryv("persistentId", () => [p.persistentId, p.persistentId.length, p.id]);
    tryv("split", () => p.getSplitScreenSlot());
    const f = tryv("fogSettings same", () => p.fogSettings === p.fogSettings) ; const fs = p.fogSettings;
    tryv("fog keys", () => [Object.keys(fs), fs.constructor.name]);
    tryv("stack0", () => fs.getStack());
    tryv("tags0", () => fs.getTags());
    tryv("push bamboo", () => fs.push("minecraft:fog_bamboo_jungle"));
    tryv("push crimson t1", () => fs.push("minecraft:fog_crimson_forest", "t1"));
    tryv("push bamboo t1", () => fs.push("minecraft:fog_bamboo_jungle", "t1"));
    tryv("push bad", () => fs.push("minecraft:no_such_fog", "t2"));
    tryv("push noNs", () => fs.push("fog_hell"));
    tryv("push empty tag", () => fs.push("minecraft:fog_hell", ""));
    tryv("stack1", () => fs.getStack());
    tryv("tags1", () => fs.getTags());
    tryv("pop t1", () => fs.pop("t1"));
    tryv("pop none", () => fs.pop("nope"));
    tryv("pop", () => fs.pop());
    tryv("stack2", () => [fs.getStack(), fs.getTags()]);
    tryv("remove t1", () => fs.remove("t1"));
    tryv("remove t1 again", () => fs.remove("t1"));
    tryv("setStack 2 x", () => fs.setStack(["minecraft:fog_hell", "minecraft:fog_warped_forest"], "x"));
    tryv("stack3", () => [fs.getStack(), fs.getTags()]);
    tryv("setStack y", () => fs.setStack(["minecraft:fog_ocean"]));
    tryv("stack4", () => [fs.getStack(), fs.getTags()]);
    tryv("setStack bad", () => fs.setStack(["minecraft:nope"]));
    tryv("setStack 17", () => fs.setStack(Array(17).fill("minecraft:fog_ocean")));
    tryv("fill to 16", () => { fs.remove(); for (let i = 0; i < 16; i++) fs.push("minecraft:fog_ocean"); return fs.getStack().length; });
    tryv("push 17th", () => fs.push("minecraft:fog_ocean"));
    tryv("remove all", () => fs.remove());
    tryv("remove all again", () => fs.remove());
    tryv("pop empty", () => fs.pop());
    tryv("cmd fog push", () => { p.runCommand("fog @s push minecraft:fog_hell cmdtag"); return [fs.getStack(), fs.getTags()]; });
    fs.remove();
    // 手なずけ: オオカミを出して tame
    const d = p.dimension, l = p.location;
    const w = d.spawnEntity("minecraft:wolf", { x: l.x + 2, y: l.y, z: l.z });
    const t0 = w.getComponent("minecraft:is_tamed");
    tryv("wolf is_tamed before", () => t0 === undefined ? "none" : [t0.tamedToPlayer, t0.tamedToPlayerId]);
    const tm = w.getComponent("minecraft:tameable");
    tryv("tame", () => tm.tame(p));
    system.runTimeout(() => {
        const t1 = w.getComponent("minecraft:is_tamed");
        tryv("wolf is_tamed after", () => t1 === undefined ? "none" : [t1.tamedToPlayer?.name, t1.tamedToPlayerId === p.id, typeof t1.tamedToPlayerId]);
        tryv("tameable.tamedToPlayer", () => [tm.tamedToPlayer?.name, tm.tamedToPlayerId === p.id]);
        const cat = d.spawnEntity("minecraft:cat", { x: l.x - 2, y: l.y, z: l.z });
        tryv("cat tame", () => cat.getComponent("minecraft:tameable").tame(p));
        system.runTimeout(() => { const c = cat.getComponent("minecraft:is_tamed"); tryv("cat is_tamed", () => c ? [c.tamedToPlayer?.name, c.tamedToPlayerId === p.id] : "none"); out("DONE"); }, 5);
    }, 5);
}
