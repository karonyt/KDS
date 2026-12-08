// Java 版の入口のエンティティの見た目の試験 その 3（JAVA-PARITY.md E2 NPC・残留ポーションの雲／E13 落ちるブロック／E15 ボートの木／
// E16 モブがモブに乗る／E17 ほかの人・モブの効果の粒／E18 ミルク・毛刈り／E1 独自モブ（アドオンがあるとき））。
// 2 人の Java の bot（A が操作、B が見る）。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/ents3.js <host> <port> [独自モブの名前...]
'use strict'
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')

const [host, portS, ...customs] = process.argv.slice(2)
const port = Number(portS)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])
const KEYS = Object.fromEntries(require('fs').readFileSync(require('path').join(__dirname, '../../data/java/26.3/entities.tsv'), 'utf8').split('\n').filter((l) => l && !l.startsWith('#')).map((l) => { const c = l.split('\t'); return [c[1], (c[5] || '').split(',')] }))

function bot (n) { return mineflayer.createBot({ host, port, username: n, version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 }) }
async function join (b) {
  await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 60000, 'spawn')
  await withTimeout(b.waitForChunksToLoad(), 60000, 'チャンク')
}

async function main () {
  const a = bot('EntA3')
  await join(a)
  const b = bot('EntB3')
  const meta = new Map()
  const spawned = []
  const passengers = []
  const blocks = []
  b._client.on('packet', (d, m) => {
    if (m.name === 'spawn_entity') spawned.push(d)
    else if (m.name === 'set_passengers') passengers.push(d)
    else if (m.name === 'entity_metadata') { const cur = meta.get(d.entityId) || {}; for (const x of d.metadata) cur[x.key] = x.value; meta.set(d.entityId, cur) }
  })
  b.on('blockUpdate', (o, n) => blocks.push({ pos: n.position, name: n.name, t: Date.now() }))
  await join(b)
  ok('A・B が入った')
  const cmd = async (line, ms = 500) => { a.chat(line); await sleep(ms) }
  const M = (e) => { const r = meta.get(e.id) || {}; const ks = KEYS[e.name] || []; const o = {}; ks.forEach((k, i) => { if (r[i] !== undefined) o[k] = r[i] }); return o }
  const seen = (name) => Object.values(b.entities).filter((e) => e.name === name)
  await cmd('/gamemode creative')
  await cmd('/kill @e[type=!player]', 1000)
  const p = a.entity.position.floored()
  await cmd(`/tp .EntB3 ${p.x + 1} ${p.y} ${p.z - 3}`, 1500)

  // E2: NPC（Java の mannequin）
  await cmd('/summon npc ~3 ~ ~', 1500)
  const npc = seen('mannequin')
  if (npc.length) ok(`NPC → mannequin（${npc.length}）`); else ng(`NPC が見えない（見えた種類: ${[...new Set(Object.values(b.entities).map((e) => e.name))].join(',')}）`)

  // E2: 残留ポーションの雲（投げて落とす）
  await cmd('/give .EntA3 lingering_potion 1 25', 1000)
  const lp = a.inventory.items().find((i) => i.name === 'lingering_potion')
  if (lp) {
    await a.equip(lp, 'hand').catch(() => {})
    await a.look(0, -Math.PI / 2, true)
    a.activateItem()
    let cl = []
    for (let i = 0; i < 30 && !cl.length; i++) { await sleep(200); cl = seen('area_effect_cloud') }
    if (cl.length) {
      const m = M(cl[0])
      if (m.radius > 0.5 && m.particle) ok(`残留ポーションの雲: 半径 ${m.radius}・粒 ${JSON.stringify(m.particle)}`); else ng(`雲の entity data: ${JSON.stringify(m)}`)
    } else ng('残留ポーションの雲が見えない')
  } else ng('残留ポーションが無い')
  await cmd('/kill @e[type=area_effect_cloud]', 300)

  // E13: 落ちるブロック（統合版のこの本体はエンティティを出さず、下の止まる所へ一気に移す。Java にも同じく移った砂が見える）
  const sx = p.x + 2; const sz = p.z + 2
  await cmd(`/fill ${sx} ${p.y} ${sz} ${sx} ${p.y + 5} ${sz} air`)
  await cmd(`/setblock ${sx} ${p.y - 1} ${sz} stone`)
  await cmd(`/setblock ${sx} ${p.y + 4} ${sz} sand`, 2000)
  const bl = b.blockAt(new Vec3(sx, p.y, sz))
  const top = b.blockAt(new Vec3(sx, p.y + 4, sz))
  if (bl && bl.name === 'sand' && top && top.name === 'air') ok('落ちるブロック: 砂が下まで落ちて見えた（統合版と同じく一気に）'); else ng(`落ちるブロック: 下 ${bl && bl.name}・上 ${top && top.name}`)

  // E15: ボートの木（トウヒのボートを地面に置く）
  await cmd('/give .EntA3 spruce_boat 1', 1000)
  const sb = a.inventory.items().find((i) => i.name === 'spruce_boat')
  if (sb) {
    await a.equip(sb, 'hand').catch(() => {})
    const gx = p.x + 1; const gz = p.z - 1
    await cmd(`/fill ${gx - 1} ${p.y} ${gz - 1} ${gx + 1} ${p.y + 2} ${gz + 1} air`)
    await cmd(`/setblock ${gx} ${p.y - 1} ${gz} stone`, 1000)
    const ground = a.blockAt(new Vec3(gx, p.y - 1, gz))
    await a.lookAt(ground.position.offset(0.5, 1, 0.5), true)
    await a.activateBlock(ground, new Vec3(0, 1, 0)).catch((e) => console.log('  ボートを置く:', e.message))
    await sleep(1500)
    const boats = Object.values(b.entities).filter((e) => /boat|raft/.test(e.name || ''))
    if (boats.some((e) => e.name === 'spruce_boat')) ok('ボートの木: spruce_boat'); else ng(`ボートの木: ${boats.map((e) => e.name).join(',') || 'ボートが無い'}`)
  } else ng('トウヒのボートが無い')

  // E16: モブがモブに乗る（/ride）
  await cmd('/summon zombie ~4 ~ ~-2 0 0 minecraft:as_baby RideZ')
  await cmd('/summon chicken ~4 ~ ~-2 0 0 minecraft:entity_spawned RideC', 800)
  await cmd('/ride @e[type=zombie,name=RideZ] start_riding @e[type=chicken,name=RideC] teleport_rider', 1500)
  const ch = seen('chicken')[0]
  const ps = passengers.filter((x) => ch && x.entityId === ch.id && x.passengers.length)
  if (ps.length) ok(`モブがモブに乗る: 鶏 ${ch.id} に ${JSON.stringify(ps[ps.length - 1].passengers)}`); else ng(`モブがモブに乗る: set_passengers ${JSON.stringify(passengers.slice(-4))}`)

  // E17: ほかの人・モブの効果の粒
  await cmd('/summon cow ~-3 ~ ~3 0 0 minecraft:entity_spawned FxCow', 800)
  await cmd('/effect @e[type=cow,name=FxCow] speed 60 1', 800)
  await cmd('/effect .EntA3 strength 60 1', 1500)
  const cow = seen('cow')[0]
  const cm = cow ? M(cow) : {}
  if (cm.effect_particles && cm.effect_particles.length) ok(`モブの効果の粒: ${JSON.stringify(cm.effect_particles).slice(0, 100)}`); else ng(`モブの効果の粒: ${JSON.stringify(cm)}`)
  const ae = Object.values(b.entities).find((e) => e.type === 'player' && /EntA3/.test(e.username || ''))
  const am = ae ? M(ae) : {}
  if (am.effect_particles && am.effect_particles.length) ok(`ほかの人の効果の粒: ${JSON.stringify(am.effect_particles).slice(0, 100)}`); else ng(`ほかの人の効果の粒: ${JSON.stringify(am).slice(0, 200)}`)

  // E18: ミルク・毛刈り（Java の人が触る）
  await cmd('/gamemode survival')
  await cmd('/clear .EntA3', 300)
  await cmd('/give .EntA3 bucket 1')
  await cmd('/give .EntA3 shears 1', 1000)
  const bucket = a.inventory.items().find((i) => i.name === 'bucket')
  if (bucket && cow) {
    await a.equip(bucket, 'hand').catch(() => {})
    await a.lookAt(cow.position.offset(0, 1, 0), true)
    const c2 = a.entities[cow.id]
    if (c2) await a.activateEntity(c2).catch(() => {})
    await sleep(1200)
    if (a.inventory.items().some((i) => i.name === 'milk_bucket')) ok('ミルク: 牛にバケツで milk_bucket'); else ng(`ミルク: ${a.inventory.items().map((i) => i.name).join(',')}`)
  } else ng('ミルクの試験ができない')
  await cmd('/summon sheep ~2 ~ ~-1 0 0 minecraft:entity_spawned ShearS', 1500)
  const sh = Object.values(a.entities).find((e) => e.name === 'sheep')
  const shears = a.inventory.items().find((i) => i.name === 'shears')
  if (sh && shears) {
    await a.equip(shears, 'hand').catch(() => {})
    await a.lookAt(sh.position.offset(0, 0.8, 0), true)
    await a.activateEntity(sh).catch(() => {})
    await sleep(1500)
    const bs = Object.values(b.entities).find((e) => e.name === 'sheep')
    const wool = bs ? M(bs).wool : undefined
    if (wool !== undefined && (wool & 0x10)) ok(`毛刈り: 刈った羊が B に見えた（wool ${wool}）`); else ng(`毛刈り: wool ${wool}`)
  } else ng('毛刈りの試験ができない')
  await cmd('/gamemode creative')

  // E1: 独自モブ（アドオンがあるとき）
  for (const [i, c] of customs.entries()) {
    const before = new Set(Object.keys(b.entities))
    await cmd(`/summon ${c} ~${-4 - i * 3} ~ ~-4`, 2000)
    const news = Object.values(b.entities).filter((e) => !before.has(String(e.id)))
    if (news.length) ok(`独自モブ ${c}: ${news.map((e) => e.name).join(',')}`); else ng(`独自モブ ${c} が見えない`)
  }

  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  a.quit(); b.quit()
  await sleep(500)
  process.exit(failed ? 1 : 0)
}
main().catch((e) => { console.log('確認NG 例外', e.stack || e.message); process.exit(2) })
