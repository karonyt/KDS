// 試験だけ（本番に入れない）: 入れ物の読みの写し（KARO_BLOCK_READ_MEMO）を確かめる。
// 入れ物を毎 tick スクリプトで読み、中身が変わったら「MEMO 名前 中身」を書く。中身はコマンド・スクリプト・ホッパー・setblock・
// 人の操作（gt-join chesttake）で変える。写しあり／なしで「MEMO」の並びが同じなら、写しで中身が増えたり消えたりしていない。
import { ItemStack, system, world } from "@minecraft/server";
const Y = 101;
const P = {
  take: { x: 10, y: Y, z: 8 },      // 人が取る・置く（gt-join chesttake の CHEST_AT=10,101,8）
  hopA: { x: 20, y: Y, z: 8 },      // 上のホッパーから入り、下のホッパーで出る
  hopB: { x: 20, y: Y - 2, z: 8 },  // 下のホッパーの行き先
  pairL: { x: 15, y: Y, z: 4 },     // ラージチェスト（チャンクの境 x=15|16 をまたぐ）
  pairR: { x: 16, y: Y, z: 4 },
  cmd: { x: 24, y: Y, z: 8 },       // コマンドとスクリプトで書く
};
const ov = () => world.getDimension("overworld");
const run = (c) => { try { ov().runCommand(c); } catch (e) { console.warn(`MEMOERR ${c} ${e}`); } };
function dump(p) {
  try {
    const b = ov().getBlock(p);
    const c = b?.getComponent("inventory")?.container;
    if (!c) return "none";
    const out = [];
    for (let i = 0; i < c.size; i++) { const it = c.getItem(i); if (it) out.push(`${i}:${it.typeId.replace("minecraft:", "")}x${it.amount}`); }
    return `${c.size}/${c.emptySlotsCount}[${out.join(",")}]`;
  } catch (e) { return `err:${e}`; }
}
const last = {};
let t = 0;
const steps = {
  40: () => {
    run(`fill 0 ${Y - 4} 0 30 ${Y - 4} 16 stone`);
    run(`fill 0 ${Y - 3} 0 30 ${Y + 4} 16 air`);
    run(`setblock 10 ${Y} 8 chest`);
    run(`replaceitem block 10 ${Y} 8 slot.container 0 diamond 5`);
    run(`replaceitem block 10 ${Y} 8 slot.container 1 emerald 3`);
    run(`replaceitem block 10 ${Y} 8 slot.container 2 iron_ingot 7`);
    run(`replaceitem block 10 ${Y} 8 slot.container 3 gold_ingot 9`);
    run(`setblock 15 ${Y} 4 chest`);
    run(`setblock 16 ${Y} 4 chest`);
    run(`setblock 24 ${Y} 8 barrel`);
    run(`setblock 20 ${Y} 8 chest`);
    run(`setblock 20 ${Y - 2} 8 chest`);
    run(`setblock 20 ${Y + 1} 8 hopper`);
    run(`setblock 20 ${Y - 1} 8 hopper`);
  },
  60: () => run(`replaceitem block 20 ${Y + 1} 8 slot.container 0 cobblestone 10`),
  80: () => { run(`replaceitem block 16 ${Y} 4 slot.container 0 apple 4`); },
  100: () => { const c = ov().getBlock(P.pairL).getComponent("inventory").container; c.setItem(30, new ItemStack("minecraft:bread", 6)); },
  120: () => run(`replaceitem block 24 ${Y} 8 slot.container 0 stick 2`),
  140: () => { const c = ov().getBlock(P.cmd).getComponent("inventory").container; c.setItem(1, new ItemStack("minecraft:arrow", 16)); },
  160: () => { const c = ov().getBlock(P.cmd).getComponent("inventory").container; c.setItem(0, undefined); },
  180: () => run(`setblock 24 ${Y} 8 air`),
  200: () => run(`setblock 24 ${Y} 8 barrel`),
  220: () => run(`replaceitem block 16 ${Y} 4 slot.container 2 carrot 8`),
  240: () => { const c = ov().getBlock(P.pairR).getComponent("inventory").container; c.transferItem(0, ov().getBlock(P.cmd).getComponent("inventory").container); },
  260: () => run(`clone 15 ${Y} 4 16 ${Y} 4 15 ${Y} 12`),
  280: () => run(`fill 15 ${Y} 4 16 ${Y} 4 air`),
};
system.runInterval(() => {
  // 人が入ってから数える（ホッパーは人の近くでだけ動くので、入る時刻がずれると比べられない）
  if (t === 0 && world.getAllPlayers().length === 0) return;
  t++;
  try { steps[t]?.(); } catch (e) { console.warn(`MEMOERR step ${t} ${e}`); }
  if (t < 40) return;
  for (const [k, p] of Object.entries(P)) {
    const s = dump(p);
    if (last[k] !== s) { last[k] = s; console.warn(`MEMO ${k} ${s}`); }
  }
  const c2 = { x: 15, y: Y, z: 12 };
  const s2 = dump(c2);
  if (last.clone !== s2) { last.clone = s2; console.warn(`MEMO clone ${s2}`); }
}, 1);
