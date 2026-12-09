const mineflayer = require('mineflayer');
const b = mineflayer.createBot({ host: '127.0.0.1', port: +process.argv[2], username: 'JBolt', version: '26.3', auth: 'offline' });
const ts = () => (Date.now() % 100000 / 1000).toFixed(1);
b.on('error', (e) => console.log('error', e.message));
b.on('entitySpawn', (e) => { if (/lightning|arrow|firework|snowball/.test(e.name || '')) console.log(ts(), '見えた', e.name); });
setTimeout(() => process.exit(0), 20000);
