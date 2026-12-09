const mineflayer = require('mineflayer');
const b = mineflayer.createBot({ host: '127.0.0.1', port: +process.argv[2], username: 'JHorse', version: '26.3', auth: 'offline' });
b.on('error', (e) => console.log('error', e.message));
b._client.on('entity_update_attributes', (p) => { const e = b.entities[p.entityId]; if (e && /horse|donkey/.test(e.name || '')) console.log(e.name, JSON.stringify(p.properties.map((x) => [x.key, +x.value.toFixed(3)]))); });
setTimeout(() => process.exit(0), 16000);
