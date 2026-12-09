// 1.26.70 の新しいブロック・モブ・物が Java でどう見えるか
const mineflayer = require('mineflayer');
const b = mineflayer.createBot({ host: '127.0.0.1', port: +process.argv[2], username: 'JNew', version: '26.3', auth: 'offline' });
b.on('error', (e) => console.log('error', e.message));
b.on('entitySpawn', (e) => { if (e.name !== 'item' && e.type !== 'player') console.log('出た', e.name); });
b._client.on('entity_effect', (p) => console.log('効果', p.effectId, p.amplifier, p.duration));
setTimeout(() => {
  const P = [[-3, 'calcite_stairs'], [-2, 'snow_brick_wall'], [-1, 'packed_ice_brick_slab'], [0, 'brittle_ice'], [1, 'icicle'], [2, 'polished_calcite_brick_double_slab'], [3, 'calcite_pillar']];
  for (const [x, n] of P) { const bl = b.blockAt(new (require('vec3'))(x, 42, 15019)); console.log(n, '→', bl && bl.name, bl && JSON.stringify(bl.getProperties())); }
  console.log('持ち物', b.inventory.items().map((i) => i.name + 'x' + i.count).join(' '));
  process.exit(0);
}, 16000);
