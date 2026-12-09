// 動物・乗り物の持ち物: チェスト付きトロッコ（そのまま）と馬（しゃがんで）を開き、物を入れて閉じ、開き直して残っているか
const mineflayer = require('mineflayer');
const b = mineflayer.createBot({ host: '127.0.0.1', port: +process.argv[2], username: 'JInv', version: '26.3', auth: 'offline' });
const ts = () => (Date.now() % 100000 / 1000).toFixed(1);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
b.on('error', (e) => console.log('error', e.message));
b._client.on('horse_window', (p) => console.log(ts(), 'horse_window', JSON.stringify(p)));
const openEnt = (e, ms = 4000) => new Promise((res) => {
  const t = setTimeout(() => { b.removeListener('windowOpen', on); res(null); }, ms);
  const on = (w) => { clearTimeout(t); res(w); };
  b.once('windowOpen', on);
  b.activateEntity(e);
});
setTimeout(async () => {
  const find = (n) => Object.values(b.entities).find((e) => e.name === n);
  for (const [name, sneak] of [['chest_minecart', false], ['horse', true], ['donkey', true]]) {
    const e = find(name);
    if (!e) { console.log(ts(), name, '見えない', Object.values(b.entities).map((x) => x.name).join(',')); continue; }
    b.setControlState('sneak', sneak); await sleep(400);
    let w = await openEnt(e);
    if (!w) { console.log(ts(), name, '開かない'); b.setControlState('sneak', false); continue; }
    console.log(ts(), name, '開いた', w.type, '欄', w.slots.length, '中身', w.containerItems().map((i) => i.name + 'x' + i.count).join(','));
    const it = b.inventory.items().find((i) => i.name === (name === 'chest_minecart' ? 'diamond' : 'saddle'));
    if (it) {
      const src = w.slots.findIndex((s) => s && s.name === it.name && s.count === it.count);
      console.log(ts(), 'src', src, '持ち物', b.inventory.items().map((i) => i.name + '@' + i.slot).join(','), '窓', w.slots.map((x, i) => x ? i + ':' + x.name : '').filter(Boolean).join(',')); try { await b.clickWindow(src, 0, 0); await b.clickWindow(0, 0, 0); } catch (err) { console.log(ts(), 'クリック失敗', err.message); }
      await sleep(600);
      console.log(ts(), name, '入れたあと', w.containerItems().map((i) => i.name + 'x' + i.count).join(','), '欄0-2', [0,1,2].map((i) => w.slots[i] ? w.slots[i].name : '-').join(','));
    }
    b.closeWindow(w); await sleep(800);
    w = await openEnt(e);
    console.log(ts(), name, '開き直し', w ? w.containerItems().map((i) => i.name + 'x' + i.count).join(',') + ' 欄0-2 ' + [0,1,2].map((i) => w.slots[i] ? w.slots[i].name : '-').join(',') : '開かない');
    if (w) b.closeWindow(w);
    b.setControlState('sneak', false); await sleep(600);
  }
  process.exit(0);
}, 12000);
