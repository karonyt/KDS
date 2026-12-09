// 釣り: 竿を持って足元の前の水へ投げ、釣れるまで待つ（bot.fish は浮きが沈む合図で巻く）
const mineflayer = require('mineflayer');
const b = mineflayer.createBot({ host: '127.0.0.1', port: +process.argv[2], username: 'JFish', version: '26.3', auth: 'offline' });
const ts = () => (Date.now() % 100000 / 1000).toFixed(1);
b.on('error', (e) => console.log('error', e.message));
b.on('playerCollect', (c, it) => { if (c === b.entity) console.log(ts(), '拾った', JSON.stringify(it.getDroppedItem && it.getDroppedItem())); });
setTimeout(async () => {
  const rod = b.inventory.items().find((i) => i.name === 'fishing_rod');
  console.log(ts(), '竿', !!rod);
  if (!rod) process.exit(0);
  await b.equip(rod, 'hand');
  await b.look(0, -0.6, true);
  const before = b.inventory.items().map((i) => i.name + 'x' + i.count).join(',');
  try { await b.fish(); console.log(ts(), '釣れた'); } catch (e) { console.log(ts(), '釣り失敗', e.message); }
  setTimeout(() => { console.log(ts(), '前', before); console.log(ts(), '後', b.inventory.items().map((i) => i.name + 'x' + i.count).join(',')); process.exit(0); }, 2500);
}, 10000);
