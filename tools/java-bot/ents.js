// Java 版の入口のエンティティの見た目の試験（src/java/ents.rs・meta.rs）。2 人の Java の bot で入り、
// モブの性質（羊の色・村人の職業・スライムの大きさ・子供・名札）・透明化・防具立ての防具・経験値のオーブ・
// ほかの人の姿勢（しゃがむ）と腕振り・独自モブ（アドオンがあれば）を見て、確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/ents.js <host> <port> [独自モブの名前...]
'use strict'
const mineflayer = require('mineflayer')

const [host, portS, ...customs] = process.argv.slice(2)
const port = Number(portS)
const VERSION = '26.3'
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

function bot (n) {
  return mineflayer.createBot({ host, port, username: n, version: VERSION, auth: 'offline', checkTimeoutInterval: 60000 })
}
async function join (b) {
  await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 20000, 'spawn')
  await withTimeout(b.waitForChunksToLoad(), 30000, 'チャンク')
}

// 生の entity data（mineflayer の解釈に頼らない）: entityId → { key: value }
function rawMeta (b) {
  const m = new Map()
  b._client.on('entity_metadata', (d) => {
    const cur = m.get(d.entityId) || {}
    for (const x of d.metadata) cur[x.key] = x.value
    m.set(d.entityId, cur)
  })
  return m
}
function rawAttrs (b) {
  const m = new Map()
  b._client.on('entity_update_attributes', (d) => {
    const cur = m.get(d.entityId) || {}
    for (const p of d.properties) cur[p.key] = p.value
    m.set(d.entityId, cur)
  })
  return m
}
const find = (b, name) => Object.values(b.entities).filter((e) => e.name === name)

async function main () {
  const a = bot('EntA')
  const meta = rawMeta(a)
  const attrs = rawAttrs(a)
  const anim = []
  a._client.on('animation', (d) => anim.push({ ...d, kind: 'animate' }))
  a._client.on('packet', (d, meta) => { if (meta.name === 'swing_animation') anim.push({ ...d, kind: 'swing' }) })
  const teams = []
  a._client.on('teams', (d) => teams.push(d))
  await join(a)
  ok(`A が入った ${a.entity.position}`)
  const cmd = async (line, ms = 300) => { a.chat(line); await sleep(ms) }
  await cmd('/gamemode creative')
  await cmd('/summon sheep ~3 ~ ~')
  await cmd('/summon villager ~-3 ~ ~ 0 0 minecraft:spawn_librarian')
  await cmd('/summon slime ~ ~ ~3')
  await cmd('/summon zombie ~ ~ ~-3 0 0 minecraft:entity_spawned Zed')
  await cmd('/summon cow ~-1 ~ ~-4')
  await cmd('/summon cow ~1 ~ ~-4')
  await cmd('/summon armor_stand ~-2 ~ ~2')
  await cmd('/summon xp_orb ~1 ~1 ~1')
  for (const [i, c] of customs.entries()) await cmd(`/summon ${c} ~${6 + i * 4} ~ ~6`)
  if (customs.length) await cmd('/summon mc:gate_b ~-6 ~ ~-6 0 0 minecraft:entity_spawned LabelGate')
  await sleep(2000)
  await cmd('/replaceitem entity @e[type=armor_stand] slot.armor.head 0 diamond_helmet')
  await cmd('/effect @e[type=sheep] invisibility 60 0 true')
  await cmd('/kill @e[type=zombie,name=!Zed]')
  // 牛を繁殖させて子供を作る（統合版の子供は繁殖でだけ生まれる）
  await cmd('/give .EntA wheat 8', 1200)
  const wheat = a.inventory.items().find((i) => i.name === 'wheat')
  if (wheat) await a.equip(wheat, 'hand').catch(() => {})
  for (const c of find(a, 'cow')) { await a.activateEntity(c).catch(() => {}); await sleep(400) }
  await sleep(4000)

  const sheep = find(a, 'sheep')[0]
  if (!sheep) ng('羊が見えない')
  else {
    const m = meta.get(sheep.id) || {}
    if (m[18] !== undefined) ok(`羊の毛の値が来た: ${m[18]}`); else ng(`羊の毛（18）が無い ${JSON.stringify(m)}`)
    if ((m[0] & 0x20) !== 0) ok(`透明化の印（0x20）: ${m[0]}`); else ng(`透明化の印が無い: shared_flags=${m[0]}`)
  }
  const vil = find(a, 'villager')[0]
  if (!vil) ng('村人が見えない')
  else {
    const m = meta.get(vil.id) || {}
    const vd = m[19]
    if (vd && (vd.villagerProfession === 9 || vd.villagerProfession === 3)) ok(`村人の職業 = librarian（9）か cartographer（3）: ${JSON.stringify(vd)}`); else ng(`村人の職業: ${JSON.stringify(vd)}`)
  }
  const sl = find(a, 'slime')[0]
  if (!sl) ng('スライムが見えない')
  else {
    const m = meta.get(sl.id) || {}
    if (m[18] >= 1) ok(`スライムの大きさ: ${m[18]}`); else ng(`スライムの大きさ（18）: ${JSON.stringify(m)}`)
  }
  const zs = find(a, 'zombie')
  const named = zs.find((z) => { const m = meta.get(z.id) || {}; return m[2] && JSON.stringify(m[2]).includes('Zed') })
  if (named) ok(`ゾンビの名札: ${JSON.stringify((meta.get(named.id) || {})[2])}・常に見せる=${(meta.get(named.id) || {})[3]}`); else ng(`名札 Zed が無い: ${zs.map((z) => JSON.stringify(meta.get(z.id))).join(' | ')}`)
  const cows = find(a, 'cow')
  const baby = cows.find((z) => (meta.get(z.id) || {})[16] === true)
  if (baby) ok('子供の牛（16 = true）'); else ng(`子供の牛が無い: ${cows.map((z) => JSON.stringify(meta.get(z.id))).join(' | ')}`)
  const st = find(a, 'armor_stand')[0]
  if (!st) ng('防具立てが見えない')
  else {
    const head = st.equipment && st.equipment[5]
    if (head && head.name === 'diamond_helmet') ok('防具立ての頭: diamond_helmet'); else ng(`防具立ての装備: ${JSON.stringify(st.equipment && st.equipment.map((x) => x && x.name))}`)
    const m = meta.get(st.id) || {}
    if (m[15] !== undefined) ok(`防具立ての印（腕）: ${m[15]}`); else ng('防具立ての印（15）が無い')
  }
  const orb = find(a, 'experience_orb')[0]
  if (orb) ok(`経験値のオーブが見える: 量 ${(meta.get(orb.id) || {})[8]}`); else ng('経験値のオーブが見えない')
  for (const [i, c] of customs.entries()) {
    const at = a.entity.position.offset(6 + i * 4, 0, 6)
    const near = Object.values(a.entities).filter((e) => e !== a.entity && Math.hypot(e.position.x - at.x, e.position.z - at.z) < 1.8)
    if (near.length) ok(`${c}: ${near.map((e) => `${e.name}（大きさ ${JSON.stringify((attrs.get(e.id) || {}))}・名前 ${JSON.stringify((meta.get(e.id) || {})[2] || null)}）`).join(' / ')}`)
    else {
      const all = Object.values(a.entities).filter((e) => e !== a.entity).map((e) => `${e.name}@${Math.hypot(e.position.x - at.x, e.position.z - at.z).toFixed(1)}`)
      ng(`${c}: その場に何も見えない（見えるもの: ${all.join(' ')}）`)
    }
  }

  if (customs.length) {
    const td = find(a, 'text_display').find((e) => JSON.stringify(meta.get(e.id) || {}).includes('LabelGate'))
    if (td) ok(`名前つきゲートの頭上の文字（text_display）: ${JSON.stringify((meta.get(td.id) || {})[23])}`); else ng(`名前つきゲートの文字が無い: ${find(a, 'text_display').length} 個`)
  }

  // ほかの人の姿勢・腕振り
  const b = bot('EntB')
  await join(b)
  await sleep(1500)
  const pb = Object.values(a.entities).find((e) => e.type === 'player' && e.username && e.username.includes('EntB'))
  if (!pb) ng('B が A から見えない')
  else {
    b.setControlState('sneak', true)
    await sleep(1200)
    const m = meta.get(pb.id) || {}
    if (m[6] === 'crouching' || m[6] === 5) ok(`B がしゃがんで見える（pose ${m[6]}・flags ${m[0]}）`); else ng(`B の姿勢: pose ${m[6]}・flags ${m[0]}`)
    b.setControlState('sneak', false)
    const n0 = anim.length
    b._client.write('punch', {})
    await sleep(1000)
    if (anim.slice(n0).some((d) => d.entityId === pb.id && d.kind === 'swing')) ok('B の腕振りが A に見えた'); else ng(`B の腕振りが来ない: ${JSON.stringify(anim.slice(n0))}`)
  }
  b.quit()
  await sleep(500)
  a.quit()
  console.log(failed === 0 ? '全部OK' : `NG ${failed}`)
  process.exit(failed === 0 ? 0 : 1)
}
main().catch((e) => { console.log('確認NG', e.message); process.exit(1) })
