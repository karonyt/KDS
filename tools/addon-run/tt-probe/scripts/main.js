// BDS 1.26.66 の Entity.tryTeleport（ブロックと重なる・読み込んでいない所）とプレイヤーへの applyImpulse を撮る。出力は "TT "。
import { world, system } from "@minecraft/server";
const out = (...a) => console.warn("TT " + a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" "));
const err = (e) => (e && typeof e === "object" ? { name: e.name, message: e.message } : String(e));
const tryv = (label, f) => { try { const v = f(); out(label, "=", v === undefined ? "undefined" : v); return v; } catch (e) { out(label, "ERR", err(e)); } };
const r1 = (l) => ({ x: Math.round(l.x * 100) / 100, y: Math.round(l.y * 100) / 100, z: Math.round(l.z * 100) / 100 });
world.afterEvents.playerSpawn.subscribe(({ player: p, initialSpawn }) => { if (initialSpawn) system.runTimeout(() => run(p), 40); });
function run(p) {
    const d = p.dimension;
    const b = p.location; const base = { x: Math.floor(b.x) + 0.5, y: Math.floor(b.y), z: Math.floor(b.z) + 0.5 };
    // 石の柱（下 1 段の上に、ちょうど体の所に石）
    const at = { x: base.x + 6, y: base.y, z: base.z };
    d.runCommand(`fill ${at.x - 0.5} ${at.y} ${at.z - 0.5} ${at.x - 0.5} ${at.y + 2} ${at.z - 0.5} stone`);
    d.runCommand(`fill ${at.x + 1.5} ${at.y} ${at.z - 0.5} ${at.x + 1.5} ${at.y} ${at.z - 0.5} stone`);
    tryv("stone placed", () => [d.getBlock({ x: at.x - 0.5, y: at.y, z: at.z - 0.5 })?.typeId, d.getBlock({ x: at.x - 0.5, y: at.y + 1, z: at.z - 0.5 })?.typeId, d.getBlock({ x: at.x + 1.5, y: at.y, z: at.z - 0.5 })?.typeId]);
    const pig = d.spawnEntity("minecraft:pig", { x: base.x - 4, y: base.y, z: base.z });
    system.runTimeout(() => {
        for (const [who, e] of [["pig", pig], ["player", p]]) {
            const from = r1(e.location);
            tryv(`${who} into stone`, () => [e.tryTeleport(at), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} into stone check`, () => [e.tryTeleport(at, { checkForBlocks: true }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} feet in stone check`, () => [e.tryTeleport({ x: at.x + 2, y: at.y, z: at.z }, { checkForBlocks: true }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} half into stone check`, () => [e.tryTeleport({ x: at.x + 0.6, y: at.y, z: at.z }, { checkForBlocks: true }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} edge 0.75 check`, () => [e.tryTeleport({ x: at.x + 0.75, y: at.y, z: at.z }, { checkForBlocks: true }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} on stone check`, () => [e.tryTeleport({ x: at.x + 2, y: at.y + 1, z: at.z }, { checkForBlocks: true }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} unloaded check`, () => [e.tryTeleport({ x: at.x + 50000, y: 100, z: at.z }, { checkForBlocks: true }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} into stone noCheck`, () => [e.tryTeleport(at, { checkForBlocks: false }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} feet in stone (head air)`, () => [e.tryTeleport({ x: at.x + 2, y: at.y, z: at.z }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} on stone`, () => [e.tryTeleport({ x: at.x + 2, y: at.y + 1, z: at.z }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} half into stone (x edge)`, () => [e.tryTeleport({ x: at.x + 0.6, y: at.y, z: at.z }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} air`, () => [e.tryTeleport({ x: base.x + 3, y: base.y + 5, z: base.z }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} unloaded`, () => [e.tryTeleport({ x: base.x + 50000, y: 100, z: base.z }), r1(e.location)]);
            e.teleport(from);
            tryv(`${who} other dim`, () => [e.tryTeleport({ x: 0, y: 100, z: 0 }, { dimension: world.getDimension("nether") }), e.dimension.id]);
            e.teleport(from, { dimension: d });
        }
        tryv("player applyImpulse", () => { const v0 = p.getVelocity(); p.applyImpulse({ x: 0, y: 1, z: 0 }); return [v0, p.getVelocity()]; });
        system.runTimeout(() => {
            tryv("player after 2", () => [r1(p.location), p.getVelocity()]);
            tryv("player clearVelocity", () => p.clearVelocity());
            tryv("player knockback", () => p.applyKnockback({ x: 1, z: 0 }, 0.5));
            system.runTimeout(() => { tryv("player after kb", () => r1(p.location)); out("DONE"); }, 4);
        }, 2);
    }, 10);
}
