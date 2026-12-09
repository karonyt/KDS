// ジュークボックス: レコードを入れる → もう一度使って出す（Java のクライアントから）。
// 先にコンソールから: fill 1 -64 15016 1 40 15016 stone（試験ワールドの拒否ブロックをどける）・setblock 1 42 15016 jukebox・
// tp @a 0.5 42 15016.5・replaceitem entity @a slot.hotbar 0 music_disc_flurry
const mineflayer = require('mineflayer');
const V = require('vec3');
const b = mineflayer.createBot({ host: process.argv[2] || '127.0.0.1', port: +(process.argv[3] || 25565), username: 'JJuke', version: '26.3', auth: 'offline' });
b.on('error', (e) => console.log('error', e.message));
b._client.on('world_event', (p) => { if (p.effectId === 1010 || p.effectId === 1011) console.log('出来事', p.effectId, 'data', p.data); });
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
b.once('spawn', async () => {
  await wait(9000);
  const p = new V(1, 42, 15016); // 試験の決めた場所（tools の手順が setblock する）
  const blk = b.blockAt(p);
  console.log('ブロック', blk && blk.name, '手', b.heldItem && b.heldItem.name);
  await b.lookAt(p.offset(0.5, 0.5, 0.5));
  await b.activateBlock(blk);
  await wait(2500);
  console.log('入れたあとの手', b.heldItem ? b.heldItem.name : '空');
  await b.activateBlock(b.blockAt(p));
  await wait(2500);
  const it = Object.values(b.entities).filter((e) => e.name === 'item').length;
  console.log('落ちている物', it);
  process.exit(0);
});
