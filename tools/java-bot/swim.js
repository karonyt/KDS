// 走る・跳ぶ・泳ぐ: 平らな所を 3 秒走り、サーバーに戻された回数（forcedMove）と進んだ距離を出す
const mineflayer = require('mineflayer');
const b = mineflayer.createBot({ host: '127.0.0.1', port: +process.argv[2], username: 'JSwim', version: '26.3', auth: 'offline' });
const ts = () => (Date.now() % 100000 / 1000).toFixed(1);
let forced = 0;
b.on('forcedMove', () => { forced++; console.log(ts(), '戻された', b.entity.position.toString()); });
b.on('error', (e) => console.log('error', e.message));
const leg = (name, ctl, ms) => new Promise((res) => {
  const p0 = b.entity.position.clone(); const f0 = forced;
  for (const c of ctl) b.setControlState(c, true);
  setTimeout(() => { b.clearControlStates(); setTimeout(() => { console.log(ts(), name, '距離', p0.distanceTo(b.entity.position).toFixed(2), 'y', b.entity.position.y.toFixed(2), '戻された', forced - f0); res(); }, 600); }, ms);
});
setTimeout(async () => {
  console.log(ts(), '始め', b.entity.position.toString(), 'onGround', b.entity.onGround);
  await b.look(0, 0, true);
  await leg('泳ぐ（前と上）', ['forward', 'jump'], 3000); await leg('沈む', [], 2000);
  process.exit(0);
}, 9000);
