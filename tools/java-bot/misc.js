// ボスバー・次元の移動・ドロッパー/醸造台の窓・走る/跳ぶ を Java で確かめる（コマンドは外からコンソールで）
const mineflayer = require('mineflayer');
const b = mineflayer.createBot({ host: '127.0.0.1', port: +process.argv[2], username: 'JMisc', version: '26.3', auth: 'offline' });
const ts = () => (Date.now() % 100000 / 1000).toFixed(1);
b.on('error', (e) => console.log('error', e.message));
b.on('spawn', () => console.log(ts(), '出現', b.game.dimension, b.entity.position.floored().toString()));
b.on('bossBarCreated', (x) => console.log(ts(), 'ボスバー', JSON.stringify(x.title && x.title.toString ? x.title.toString() : x.title), x.health));
b.on('bossBarUpdated', (x) => console.log(ts(), 'ボスバー更新', x.health));
b.on('windowOpen', (w) => console.log(ts(), '窓', w.type, w.title, '枠', w.slots.length));
setTimeout(async () => {
  for (const n of ['dropper', 'brewing_stand', 'dispenser']) {
    const bl = b.findBlock({ matching: (x) => x.name === n, maxDistance: 6 });
    if (!bl) { console.log(ts(), n, '見えない'); continue; }
    try { const w = await b.openBlock(bl); console.log(ts(), n, '開いた', w.type); w.close(); } catch (e) { console.log(ts(), n, '開けない', e.message); }
    await new Promise((r) => setTimeout(r, 800));
  }
  const p0 = b.entity.position.clone();
  b.setControlState('sprint', true); b.setControlState('forward', true); b.setControlState('jump', true);
  setTimeout(() => { b.clearControlStates(); console.log(ts(), '走って跳んだ距離', p0.distanceTo(b.entity.position).toFixed(2), 'y', b.entity.position.y.toFixed(2)); }, 2000);
}, 9000);
setTimeout(() => { console.log(ts(), '次元', b.game.dimension, b.entity.position.floored().toString()); process.exit(0); }, 30000);
