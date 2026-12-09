// 天気・ベッド・音・粒を Java で確かめる。サーバーのコンソールから /weather・/time・ベッドを置くのは外から
const mineflayer = require('mineflayer');
const b = mineflayer.createBot({ host: '127.0.0.1', port: +process.argv[2], username: 'JWx', version: '26.3', auth: 'offline' });
const ts = () => (Date.now() % 100000 / 1000).toFixed(1);
let snd = {}, part = 0;
b.on('spawn', () => console.log(ts(), '出現', b.entity.position.floored().toString()));
b.on('error', (e) => console.log('error', e.message));
b.on('rain', () => console.log(ts(), '雨', b.isRaining, 'rainState', b.rainState.toFixed(2), 'thunder', b.thunderState.toFixed(2)));
b.on('weatherUpdate', () => console.log(ts(), '天気', b.isRaining, b.rainState.toFixed(2), b.thunderState.toFixed(2)));
b.on('soundEffectHeard', (n) => { snd[n] = (snd[n] || 0) + 1; });
b.on('hardcodedSoundEffectHeard', (id) => { snd['#' + id] = (snd['#' + id] || 0) + 1; });
b._client.on('world_particles', () => part++);
b._client.on('animation', (p) => { if (p.entityId === b.entity.id) console.log(ts(), '自分の ANIMATE', p.animation); });
b.on('sleep', () => console.log(ts(), '眠った'));
b.on('wake', () => console.log(ts(), '起きた'));
b.on('time', () => {});
setTimeout(async () => {
  const bed = b.findBlock({ matching: (bl) => bl.name.endsWith('_bed'), maxDistance: 6 });
  console.log(ts(), 'ベッド', bed && bed.name, bed && bed.position.toString(), '時刻', b.time.timeOfDay);
  if (bed) { try { await b.sleep(bed); console.log(ts(), 'sleep() 成功 isSleeping', b.isSleeping); } catch (e) { console.log(ts(), 'sleep() 失敗', e.message); } }
}, 14000);
setTimeout(() => { console.log(ts(), '音', JSON.stringify(snd), '粒', part, '時刻', b.time.timeOfDay, '眠り', b.isSleeping); process.exit(0); }, 28000);
