// Java 版の入口のエンティティの見た目の試験 その 2（src/java/ents.rs）。2 人の Java の bot で入り、
// 繁殖のハート（ENTITY_EVENT 18）・物を拾う動き（TAKE_ITEM_ENTITY）・リード（SET_ENTITY_LINK）・ボートの木の種類・
// 独自モブの形（リソースパックを読み込めた人に item_display の item_model。アドオンとパックがあるとき）を B の側で見て、確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/ents2.js <host> <port> [独自モブの名前]
'use strict'
const mineflayer = require('mineflayer')

const [host, portS, custom] = process.argv.slice(2)
const port = Number(portS)
const VERSION = '26.3'
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

// 26.3 の Java の種類の番号（data/java/26.3/entities.tsv）
const T = { cow: 30, oak_boat: 90, spruce_boat: 115, item_display: 73, leash_knot: 77 }

function bot (n) {
  return mineflayer.createBot({ host, port, username: n, version: VERSION, auth: 'offline', checkTimeoutInterval: 60000 })
}
async function join (b) {
  await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 20000, 'spawn')
  await withTimeout(b.waitForChunksToLoad(), 30000, 'チャンク')
}

async function main () {
  const a = bot('EntA2')
  await join(a)
  const b = bot('EntB2')
  const spawned = []
  const status = []
  const links = []
  const collects = []
  const meta = new Map()
  b._client.on('packet', (d, m) => {
    if (m.name === 'spawn_entity') spawned.push(d)
    else if (m.name === 'entity_status') status.push(d)
    else if (m.name === 'attach_entity') links.push(d)
    else if (m.name === 'collect') collects.push(d)
    else if (m.name === 'entity_metadata') { const cur = meta.get(d.entityId) || {}; for (const x of d.metadata) cur[x.key] = x.value; meta.set(d.entityId, cur) }
  })
  await join(b)
  ok('A・B が入った')
  const cmd = async (line, ms = 400) => { a.chat(line); await sleep(ms) }
  await cmd('/gamemode creative')
  const p = a.entity.position
  await cmd(`/tp .EntB2 ${p.x + 2} ${p.y} ${p.z + 2}`, 1000)
  await cmd('/summon cow ~3 ~ ~')
  await cmd('/summon cow ~3 ~ ~1')
  await cmd('/summon boat ~-3 ~ ~')
  if (custom) await cmd(`/summon ${custom} ~ ~ ~5`)
  await sleep(1500)
  const near = (name) => Object.values(a.entities).filter((e) => e.name === name).sort((x, y) => x.position.distanceTo(p) - y.position.distanceTo(p))
  // 繁殖
  await cmd('/give .EntA2 wheat 8', 1200)
  const wheat = a.inventory.items().find((i) => i.name === 'wheat')
  if (wheat) await a.equip(wheat, 'hand').catch(() => {})
  for (const c of near('cow').slice(0, 2)) { await a.activateEntity(c).catch(() => {}); await sleep(400) }
  await sleep(1500)
  // リード
  await cmd('/give .EntA2 lead 2', 1200)
  const lead = a.inventory.items().find((i) => i.name === 'lead')
  if (lead) await a.equip(lead, 'hand').catch(() => {})
  const cow = near('cow')[0]
  if (cow) { await a.activateEntity(cow).catch(() => {}); await sleep(1000) }
  // 拾う
  await cmd('/give .EntA2 diamond 3', 1000)
  const dia = a.inventory.items().find((i) => i.name === 'diamond')
  await cmd('/gamemode survival', 600)
  const items0 = spawned.length
  if (dia) {
    await a.tossStack(dia).catch(() => {})
    await sleep(2500)
    const it = Object.values(a.entities).find((e) => e.name === 'item')
    if (it) await cmd(`/tp .EntA2 ${it.position.x} ${it.position.y} ${it.position.z}`, 2000)
    console.log(`  拾った後のダイヤ ${a.inventory.items().filter((i) => i.name === 'diamond').map((i) => i.count)}`)
  }
  console.log(`  落とした後に出たエンティティ ${JSON.stringify(spawned.slice(items0).map((s) => s.type))}`)
  await sleep(1000)

  const hearts = status.filter((s) => s.entityStatus === 18)
  if (hearts.length) ok(`繁殖のハート（event 18）${hearts.length} 回`)
  else ng(`繁殖のハートが来ない（来た event: ${[...new Set(status.map((s) => s.entityStatus))].join(',')}）`)
  const link = links.find((l) => l.vehicleId !== 0 && l.vehicleId !== -1)
  if (link) ok(`リード: ${JSON.stringify(link)}`)
  else ng(`リードの SET_ENTITY_LINK が来ない ${JSON.stringify(links)}`)
  if (collects.length) ok(`拾う動き: ${JSON.stringify(collects[0])}`)
  else ng('拾う動き（collect）が来ない')
  const boat = spawned.find((s) => s.type === T.oak_boat)
  if (boat) ok(`ボート: oak_boat（${boat.type}）`)
  else ng(`ボートの種類が違う ${JSON.stringify(spawned.map((s) => s.type))}`)
  if (custom) {
    // B もパックを読み込める（mineflayer は configuration で受け入れる）。独自モブの形 = item_display（item_model つき）
    const disp = spawned.filter((s) => s.type === T.item_display)
    console.log(`  item_display の番号 ${disp.map((d) => d.entityId)}・同じ番号で何度も出たもの ${JSON.stringify(Object.entries(spawned.reduce((m, s) => { m[s.entityId + ":" + s.type] = (m[s.entityId + ":" + s.type] || 0) + 1; return m }, {})).filter(([, n]) => n > 1))}`)
    const withModel = disp.filter((d) => JSON.stringify(meta.get(d.entityId) || {}).includes('karo:entity'))
    if (withModel.length) ok(`独自モブの形: item_display ${disp.length} 個・item_model つき ${withModel.length}（${JSON.stringify(meta.get(withModel[0].entityId)).slice(0, 300)}）`)
    else ng(`独自モブの形が来ない（item_display ${disp.length} 個 ${JSON.stringify(disp.map((d) => meta.get(d.entityId))).slice(0, 400)}）`)
  }
  console.log(failed ? `失敗 ${failed}` : '全部OK')
  a.quit(); b.quit()
  await sleep(500)
  process.exit(failed ? 1 : 0)
}
main().catch((e) => { console.log('確認NG 例外', e.message); process.exit(2) })
