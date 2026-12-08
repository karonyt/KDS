// 重さの計測: Java の人を N 人（minecraft-protocol だけ・1 プロセス）入れて、円を歩かせ続ける。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/load.js <host> <port> <人数> <秒>
'use strict'
const mc = require('minecraft-protocol')
const [host, port, nS, secsS] = process.argv.slice(2)
const n = Number(nS)
const secs = Number(secsS)
let joined = 0
let chunks = 0
let kicked = 0
for (let i = 0; i < n; i++) {
  setTimeout(() => {
    const c = mc.createClient({ host, port: Number(port), username: 'L' + i, version: '26.3', auth: 'offline' })
    let pos = null
    let ang = i
    c.on('login', () => { joined++ })
    c.on('map_chunk', () => { chunks++ })
    c.on('position', (p) => { if (p.teleportId === undefined) return; pos = { x: p.x, y: p.y, z: p.z }; c.write('teleport_confirm', { teleportId: p.teleportId, x: p.x, y: p.y, z: p.z, yRot: p.yaw, xRot: p.pitch }) })
    c.on('kick_disconnect', () => { kicked++ })
    c.on('error', () => {})
    const t = setInterval(() => {
      if (!pos) return
      ang += 4.3 / 20 / 20
      const x = pos.x + Math.cos(ang) * 0.2
      const z = pos.z + Math.sin(ang) * 0.2
      pos.x = x; pos.z = z
      c.write('position_look', { x, y: pos.y, z, yaw: ang * 57.3, pitch: 0, flags: { onGround: true, hasHorizontalCollision: false } })
    }, 50)
    setTimeout(() => { clearInterval(t); c.end() }, secs * 1000 - i * 100)
  }, i * 100)
}
setTimeout(() => { console.log(`入った ${joined}/${n}・チャンク ${chunks}・断られた ${kicked}`); process.exit(0) }, secs * 1000 + 1500)
