// 独自の次元を調べる: 1 回目は void_arena → sky_lounge → void_arena と tp して金ブロックを置き、そこで終わる。
// 2 回目（再起動の後）は、いる次元と金ブロックが残っているかを書く。
import { world, system } from "@minecraft/server";
const log = (s) => console.warn("S2P " + s);
const info = (d) => { try { return `${d.id} h=${JSON.stringify(d.heightRange)}`; } catch (e) { return "ERR " + e; } };
world.afterEvents.playerDimensionChange.subscribe((e) => log(`dimChange ${e.fromDimension.id} -> ${e.toDimension.id}`));
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    const p = e.player;
    const step = (t, f) => system.runTimeout(() => { try { f(); } catch (err) { log("ERR " + err); } }, t);
    const second = world.getDynamicProperty("dimprobe") === 1;
    step(40, () => { for (const id of ["minecraft:overworld", "custom_dim:void_arena", "custom_dim:sky_lounge", "custom_dim:endless_runner"]) log("dim " + info(world.getDimension(id))); });
    if (second) {
        step(60, () => { const d = p.dimension; log("restart now " + d.id + " " + JSON.stringify(p.location) + " gold=" + world.getDimension("custom_dim:void_arena").getBlock({ x: 3, y: 65, z: 3 })?.typeId); });
        return;
    }
    step(80, () => { p.teleport({ x: 0.5, y: 66, z: 0.5 }, { dimension: world.getDimension("custom_dim:void_arena") }); log("tp void"); });
    step(200, () => { const d = p.dimension; log("now " + d.id + " " + JSON.stringify(p.location)); log("block0,64,0 " + d.getBlock({ x: 0, y: 64, z: 0 })?.typeId); d.setBlockType({ x: 3, y: 65, z: 3 }, "minecraft:gold_block"); log("set gold " + d.getBlock({ x: 3, y: 65, z: 3 })?.typeId);
        // 古いブロック名をコマンドで（Blocks::resolve の読み替え）
        for (const [x, c] of [[4, 'setblock 4 65 3 planks ["wood_type"="spruce"]'], [5, "setblock 5 65 3 grass"]]) { try { d.runCommand(c); } catch (e) { log("cmd ERR " + e); } log("legacy " + c + " -> " + d.getBlock({ x, y: 65, z: 3 })?.typeId); }
    });
    step(260, () => { p.teleport({ x: 0.5, y: 102, z: 0.5 }, { dimension: world.getDimension("custom_dim:sky_lounge") }); log("tp sky"); });
    step(380, () => { log("now " + p.dimension.id); p.teleport({ x: 0.5, y: 66, z: 0.5 }, { dimension: world.getDimension("custom_dim:void_arena") }); log("tp void again"); world.setDynamicProperty("dimprobe", 1); });
    step(460, () => log("end " + p.dimension.id));
});
