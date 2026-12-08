// 絵画の試験（src/java/ents.rs の painting_place・meta.rs の painting）: Java の bot が壁に絵画を掛け、
// 見えた絵画の向き（direction）・絵（painting_variant）・位置を出す。生のパケットは KARO_JAVA_DUMP と tools/java-check で読む。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/painting.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')
const [host, portS] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function main () {
  const b = mineflayer.createBot({ host, port: Number(portS), username: 'PaintB', version: '26.3', auth: 'offline', checkTimeoutInterval: 60000 })
  const meta = new Map()
  const spawns = []
  b._client.on('entity_metadata', (d) => { const c = meta.get(d.entityId) || {}; for (const x of d.metadata) c[x.key] = x.value; meta.set(d.entityId, c) })
  b._client.on('spawn_entity', (d) => spawns.push(d))
  await new Promise((res, rej) => { b.once('spawn', res); b.once('error', rej); b.once('kicked', (r) => rej(new Error(JSON.stringify(r)))) })
  await b.waitForChunksToLoad()
  b.on('message', (m) => console.log('  chat:', m.toString()))
  const p = b.entity.position.floored()
  const cmd = async (l) => { b.chat(l); await sleep(400) }
  await cmd('/gamemode creative')
  // 東に 5×5 の石の壁（x+3）
  await cmd(`/fill ${p.x + 3} ${p.y} ${p.z - 2} ${p.x + 3} ${p.y + 4} ${p.z + 2} stone`)
  await cmd(`/fill ${p.x + 1} ${p.y} ${p.z - 2} ${p.x + 2} ${p.y + 4} ${p.z + 2} air`)
  await cmd('/give .PaintB painting 8'); await sleep(2000)
  await sleep(1000)
  const item = b.inventory.items().find((i) => i.name === 'painting')
  if (!item) { ng(`painting が持ち物に無い: ${b.inventory.items().map((i) => i.name).join(',')}`); process.exit(1) }
  await b.equip(item, 'hand')
  const wall = b.blockAt(new Vec3(p.x + 3, p.y + 1, p.z))
  for (let i = 0; i < 3; i++) {
    try { await b.placeBlock(b.blockAt(new Vec3(p.x + 3, p.y + 1 + (i % 2) * 2, p.z - 1 + i)), new Vec3(-1, 0, 0)) } catch (e) {}
    await sleep(800)
  }
  void wall
  await sleep(1500)
  const ps = spawns.filter((s) => b.registry.entities[s.type] && b.registry.entities[s.type].name === 'painting')
  if (!ps.length) ng(`絵画が見えない（spawn ${spawns.length}）`)
  for (const s of ps) {
    const m = meta.get(s.entityId) || {}
    const line = `絵画 id ${s.entityId}: data ${s.objectData}・位置 ${s.x},${s.y},${s.z}・direction ${JSON.stringify(m[8])}・variant ${JSON.stringify(m[9])}`
    if (s.objectData === 4 && m[9] !== undefined) ok(line); else ng(line)
  }
  b.quit()
  console.log(failed === 0 ? '全部OK' : `NG ${failed}`)
  process.exit(failed === 0 ? 0 : 1)
}
main().catch((e) => { console.log('確認NG', e.message); process.exit(1) })
