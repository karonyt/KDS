// clientbound のパケットをそのまま（番号 + 中身・圧縮前）記録する。形は KARO_JAVA_DUMP と同じ（[段階][長さ BE][中身]）。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/capture.js <host> <port> <出力> [秒]
'use strict'
const fs = require('fs')
const mc = require('minecraft-protocol')
const [host, port, outPath, secs = '8'] = process.argv.slice(2)
const out = fs.openSync(outPath, 'w')
const phase = { login: 0, configuration: 1, play: 2, status: 3 }
const c = mc.createClient({ host, port: Number(port), username: 'Cap', version: '26.3', auth: 'offline', hideErrors: true })
c.on('raw', (buf, meta) => {
  const h = Buffer.alloc(5)
  h.writeUInt8(phase[meta.state] ?? 9, 0)
  h.writeUInt32BE(buf.length, 1)
  fs.writeSync(out, h)
  fs.writeSync(out, buf)
})
c.on('position', (p) => { if (p.teleportId !== undefined) c.write('teleport_confirm', { teleportId: p.teleportId, x: p.x, y: p.y, z: p.z, yRot: p.yaw, xRot: p.pitch }) })
c.on('error', () => {})
setTimeout(() => { fs.closeSync(out); process.exit(0) }, Number(secs) * 1000)
