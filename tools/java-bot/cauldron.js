// 大釜: 水バケツで満たす → ガラス瓶で汲む → 空のバケツ（満杯でないので何も起きない）→ 溶岩バケツ（混ざって空になる）
// 先にコンソールから: fill 1 -64 15016 1 40 15016 stone・setblock 1 42 15016 cauldron・tp @a 0.5 42 15016.5。
// 手の物は 3 秒おきにコンソールから replaceitem で入れ替える（water_bucket → glass_bottle → bucket → lava_bucket）
const mineflayer = require('mineflayer');
const V = require('vec3');
const b = mineflayer.createBot({ host: process.argv[2] || '127.0.0.1', port: +(process.argv[3] || 25565), username: 'JCaul', version: '26.3', auth: 'offline' });
b.on('error', (e) => console.log('error', e.message));
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
b.once('spawn', async () => {
  await wait(9000);
  const p = new V(1, 42, 15016);
  for (let i = 0; i < 4; i++) {
    const before = b.heldItem ? b.heldItem.name : '空';
    await b.lookAt(p.offset(0.5, 0.5, 0.5));
    await b.activateBlock(b.blockAt(p));
    await wait(1200);
    const bl = b.blockAt(p);
    console.log(i, before, '→', b.heldItem ? b.heldItem.name : '空', '大釜', bl.name, JSON.stringify(bl.getProperties()));
    await wait(1800);
  }
  process.exit(0);
});
