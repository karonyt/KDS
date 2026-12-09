// クラフター: 開く（crafter_3x3）→ 4 番を止める → 止めた合図（ContainerSetData 4 = 1）→ 物を入れる → 戻す
const mineflayer = require('mineflayer');
const b = mineflayer.createBot({ host: '127.0.0.1', port: +process.argv[2], username: 'JCraft', version: '26.3', auth: 'offline' });
const ts = () => (Date.now() % 100000 / 1000).toFixed(1);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
b.on('error', (e) => console.log('error', e.message));
b._client.on('craft_progress_bar', (p) => console.log(ts(), 'データ', p.property, '=', p.value));
setTimeout(async () => {
  const bl = b.findBlock({ matching: (x) => x.name === 'crafter', maxDistance: 6 });
  if (!bl) { console.log('クラフターが見えない'); process.exit(0); }
  const w = await b.openBlock(bl);
  console.log(ts(), '開いた', w.type, '欄', w.slots.length);
  b._client.write('set_slot_state', { slot_id: 4, window_id: w.id, state: false });
  await sleep(800);
  const src = w.slots.findIndex((s) => s && s.name === 'diamond');
  await b.clickWindow(src, 0, 0); await b.clickWindow(4, 0, 0); await sleep(400);
  console.log(ts(), '止めた 4 番に置いたあと', w.slots[4] ? w.slots[4].name : '空');
  await b.clickWindow(0, 0, 0); await sleep(400);
  console.log(ts(), '0 番に置いたあと', w.slots[0] ? w.slots[0].name + 'x' + w.slots[0].count : '空');
  b._client.write('set_slot_state', { slot_id: 4, window_id: w.id, state: true });
  await sleep(800);
  b.closeWindow(w); await sleep(500);
  process.exit(0);
}, 10000);
