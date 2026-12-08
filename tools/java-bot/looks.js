// Java 版の入口のモブの見た目の試験（JAVA-PARITY.md の E3 モブの性質・E4 名札・E9 防具と手の物・E11 経験値のオーブ）。
// 1 人の Java の bot で入り、統合版のコマンドでモブを出して、届いた entity data（生の値）・装備・属性を見る。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/looks.js <host> <port> [試験 all|baby|variety|shear|tame|creeper|names|orbs|gear|title]（title は TAGBP=1 のときだけ・all に入らない）
// entity data は番号でなく名前で見る（data/java/26.3/entities.tsv）。
'use strict'
const mineflayer = require('mineflayer')

const [host, portS, only = 'all'] = process.argv.slice(2)
const port = Number(portS)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

const b = mineflayer.createBot({ host, port, username: 'LookBot', version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 })
const meta = new Map()
b._client.on('entity_metadata', (d) => {
  const cur = meta.get(d.entityId) || {}
  for (const x of d.metadata) cur[x.key] = x.value
  meta.set(d.entityId, cur)
})
const equip = new Map()
b._client.on('entity_equipment', (d) => {
  const cur = equip.get(d.entityId) || {}
  for (const e of d.equipments) cur[e.slot] = e.item && e.item.itemId
  equip.set(d.entityId, cur)
})
const attrs = new Map()
b._client.on('entity_update_attributes', (d) => {
  const cur = attrs.get(d.entityId) || {}
  for (const p of d.properties) cur[p.key] = p.value
  attrs.set(d.entityId, cur)
})
const find = (name) => Object.values(b.entities).filter((e) => e.name === name)
const near = (name, r = 12) => find(name).filter((e) => e.position.distanceTo(b.entity.position) < r)
// entity data の番号は data/java/26.3/entities.tsv（jar の登録順）から名前で引く
const KEYS = Object.fromEntries(require('fs').readFileSync(require('path').join(__dirname, '../../data/java/26.3/entities.tsv'), 'utf8').split('\n').filter(Boolean).map((l) => { const c = l.split('\t'); return [c[1], c[5].split(',')] }))
const raw = (e) => meta.get(e.id) || {}
// 名前で引いた値（e.name は Java の種類の名前）
const M = (e) => { const r = raw(e); const ks = KEYS[e.name] || []; const o = {}; ks.forEach((k, i) => { if (r[i] !== undefined) o[k] = r[i] }); return o }
const cmd = async (line, ms = 400) => { b.chat(line); await sleep(ms) }
const itemName = (id) => (b.registry.items[id] || {}).name
const want = (t) => only === 'all' || only.split(',').includes(t)

async function baby () {
  // 統合版の子供は繁殖でだけ生まれる（/summon の entity_born は大人のまま）。牛 2 頭をすぐ横に出して小麦をやる
  await cmd('/kill @e[type=cow]')
  await cmd('/summon cow ~1.5 ~ ~')
  await cmd('/summon cow ~-1.5 ~ ~', 1500)
  await cmd('/give @s wheat 8', 1200)
  const wheat = b.inventory.items().find((i) => i.name === 'wheat')
  if (wheat) await b.equip(wheat, 'hand').catch(() => {})
  const cows = near('cow', 6)
  console.log(`  牛 ${cows.length} 頭（距離 ${cows.map((c) => c.position.distanceTo(b.entity.position).toFixed(1)).join(',')}）・手 ${b.heldItem && b.heldItem.name}`)
  for (const c of cows) { await b.lookAt(c.position.offset(0, 1, 0), true); await b.activateEntity(c).catch((e) => console.log('  えさ:', e.message)); await sleep(500) }
  // 恋をした 2 頭は寄っていって 2 ブロック以内で子供を産む（重いときは時間がかかる）
  for (let i = 0; i < 30 && !near('cow', 16).some((c) => M(c).baby === true); i++) await sleep(1000)
  const all = near('cow', 16)
  const kid = all.find((c) => M(c).baby === true)
  console.log(`  牛: ${all.map((c) => `${c.id}:baby=${M(c).baby}`).join(' ')}`)
  if (kid) ok(`子供の牛（16 = true）・大きさの属性 ${JSON.stringify(attrs.get(kid.id) || {})}`); else ng('子供の牛が無い')
}

async function variety () {
  await cmd('/summon sheep ~3 ~ ~3')
  await cmd('/summon cat ~-3 ~ ~3')
  await cmd('/summon horse ~3 ~ ~-3')
  await cmd('/summon villager ~-3 ~ ~-3 0 0 minecraft:spawn_farmer')
  await cmd('/summon slime ~5 ~ ~')
  await cmd('/summon magma_cube ~-5 ~ ~')
  await cmd('/summon fox ~ ~ ~5')
  await cmd('/summon parrot ~ ~1 ~-5')
  await cmd('/summon axolotl ~2 ~ ~5', 3000)
  const one = (n) => near(n, 16)[0]
  const show = (n, keys) => { const e = one(n); if (!e) { ng(`${n} が見えない`); return null } const m = M(e); console.log(`  ${n}: ${keys.map((k) => `${k}=${JSON.stringify(m[k])}`).join(' ')}`); return m }
  let m = show('sheep', ['wool'])
  if (m) { if (typeof m.wool === 'number') ok(`羊の毛の色: ${m.wool & 15}・刈った ${!!(m.wool & 16)}`); else ng('羊の毛（wool）が無い') }
  m = show('cat', ['variant', 'collar_color'])
  if (m) { if (m.variant !== undefined) ok(`猫の種類: ${JSON.stringify(m.variant)}`); else ng(`猫の種類が無い ${JSON.stringify(m)}`) }
  m = show('horse', ['type_variant', 'flags'])
  if (m) { const v = m.type_variant; if (typeof v === 'number') ok(`馬の色と模様: ${v}（色 ${v & 255}・模様 ${v >> 8}）`); else ng(`馬の種類が無い ${JSON.stringify(m)}`) }
  m = show('villager', ['villager_data'])
  if (m) { const vd = m.villager_data; // spawn_farmer は農民・漁師・羊飼い・矢師のどれか（Java の villager_profession: farmer 5・fisherman 6・fletcher 7・shepherd 12）
  if (vd && [5, 6, 7, 12].includes(vd.villagerProfession)) ok(`村人の職業（農民の仲間）: ${JSON.stringify(vd)}`); else ng(`村人の職業: ${JSON.stringify(vd)}`) }
  m = show('slime', ['size'])
  if (m) { if (m.size >= 1) ok(`スライムの大きさ: ${m.size}`); else ng(`スライムの大きさ: ${JSON.stringify(m)}`) }
  m = show('magma_cube', ['size'])
  if (m) { if (m.size >= 1) ok(`マグマキューブの大きさ: ${m.size}`); else ng(`マグマキューブの大きさ: ${JSON.stringify(m)}`) }
  m = show('fox', ['type'])
  if (m) { if (m.type !== undefined) ok(`キツネの種類: ${m.type}`); else ng(`キツネの種類: ${JSON.stringify(m)}`) }
  m = show('parrot', ['variant'])
  if (m) { if (m.variant !== undefined) ok(`オウムの色: ${m.variant}`); else ng(`オウムの色: ${JSON.stringify(m)}`) }
  m = show('axolotl', ['variant'])
  if (m) { if (m.variant !== undefined) ok(`ウーパールーパーの色: ${m.variant}`); else ng(`ウーパールーパーの色: ${JSON.stringify(m)}`) }
}

async function shear () {
  await cmd('/kill @e[type=sheep]')
  await cmd('/summon sheep ~1.5 ~ ~', 1500)
  await cmd('/give @s shears 1', 1200)
  const sh = b.inventory.items().find((i) => i.name === 'shears')
  if (sh) await b.equip(sh, 'hand').catch(() => {})
  const s = near('sheep', 5)[0]
  if (!s) { ng('羊が見えない（毛刈り）'); return }
  const before = M(s).wool
  await b.lookAt(s.position.offset(0, 1, 0), true)
  await b.activateEntity(s).catch(() => {})
  await sleep(1500)
  const after = M(s).wool
  console.log(`  毛刈り: ${before} → ${after}`)
  if (typeof after === 'number' && (after & 16)) ok('刈った羊（wool の 0x10）'); else ng(`刈った印が無い: ${before} → ${after}`)
}

async function tame () {
  await cmd('/kill @e[type=wolf]')
  await cmd('/summon wolf ~1.5 ~ ~', 1500)
  await cmd('/give @s bone 32', 1200)
  const bone = b.inventory.items().find((i) => i.name === 'bone')
  if (bone) await b.equip(bone, 'hand').catch(() => {})
  const w = near('wolf', 5)[0]
  if (!w) { ng('オオカミが見えない'); return }
  for (let i = 0; i < 20 && !((M(w).flags || 0) & 4); i++) { await b.lookAt(w.position.offset(0, 0.6, 0), true); await b.activateEntity(w).catch(() => {}); await sleep(500) }
  const m = M(w)
  console.log(`  オオカミ: ${JSON.stringify(m)}`)
  if ((m.flags || 0) & 4) ok('なついたオオカミ（flags の 0x04）'); else ng('オオカミがなつかない／印が無い')
  if (m.collar_color === 14) ok('なついたオオカミの首輪は赤（14）'); else ng(`首輪の色: ${m.collar_color}`)
  // 名札（ペットの名前）: 金床の代わりに名前の付いた名札を /give（統合版の give は名前を付けられないので replaceitem の nbt は使わない）。
  // 名札は名前が無いと使えないので、/summon で名前を付けた狼をなつかせて、名前が残るかを見る
  await cmd('/summon wolf ~-1.5 ~ ~ 0 0 minecraft:entity_spawned Pochi', 1500)
  const pw = near('wolf', 6).find((e) => M(e).custom_name && JSON.stringify(M(e).custom_name).includes('Pochi'))
  if (!pw) { ng('名前つきの狼が見えない'); return }
  for (let i = 0; i < 20 && !((M(pw).flags || 0) & 4); i++) { await b.lookAt(pw.position.offset(0, 0.6, 0), true); await b.activateEntity(pw).catch(() => {}); await sleep(500) }
  const pm = M(pw)
  if ((pm.flags || 0) & 4 && pm.custom_name && pm.custom_name_visible === true) ok(`ペットの名前: ${JSON.stringify(pm.custom_name)}・常に見せる ${pm.custom_name_visible}・首輪 ${pm.collar_color}`)
  else ng(`ペットの名前: ${JSON.stringify(pm)}`)
}

// モブ（防具立て以外）の防具（src/game/mobs/gear.rs）: 湧いたときの防具・拾う・拾った物は死んだら落とす
async function gear () {
  await cmd('/difficulty hard')
  await cmd('/kill @e[type=zombie]')
  await cmd('/kill @e[type=item]', 600)
  // 湧いたときの防具: 地域の難しさ 0.5 で 1 体あたり約 7.5%。60 体ならほぼ必ず何体かは着ている
  for (let i = 0; i < 60; i++) await cmd(`/summon zombie ~${(i % 10) - 5} ~ ~${Math.floor(i / 10) + 4}`, 60)
  await sleep(2500)
  const zs = near('zombie', 24)
  const worn = zs.filter((e) => { const q = equip.get(e.id) || {}; return [2, 3, 4, 5].some((k) => q[k] && itemName(q[k])) })
  console.log(`  ゾンビ ${zs.length} 体・防具を着ている ${worn.length} 体: ${worn.slice(0, 4).map((e) => JSON.stringify(Object.fromEntries(Object.entries(equip.get(e.id)).filter(([, v]) => v).map(([k, v]) => [k, itemName(v)])))).join(' ')}`)
  if (worn.length > 0) ok(`湧いたゾンビの防具 ${worn.length}/${zs.length}`); else ng(`湧いたゾンビが防具を着ていない（${zs.length} 体）`)
  // 拾う: 落ちたダイヤの兜を、拾えるゾンビ（約 27%）が拾ってかぶる。兜を先に投げて、落ちた所を囲むように 16 体出す
  await cmd('/kill @e[type=zombie]', 800)
  await cmd('/kill @e[type=item]', 600)
  await cmd('/give @s diamond_helmet 4', 800)
  // クリエイティブの持ち物からは投げられないので、投げる間だけサバイバル
  await cmd('/gamemode survival', 600)
  const h = b.inventory.items().find((x) => x.name === 'diamond_helmet')
  if (h) { await b.lookAt(b.entity.position.offset(0, 1.2, 4), true); await b.tossStack(h).catch((e) => console.log('  投げる:', e.message)) }
  await cmd('/gamemode creative', 300)
  await sleep(1500)
  const hs = Object.values(b.entities).filter((e) => e.name === 'item' && e.getDroppedItem && e.getDroppedItem() && e.getDroppedItem().name === 'diamond_helmet')
  console.log(`  落ちた兜 ${hs.length} 個: ${hs.map((e) => e.position.toString()).join(' ')}`)
  if (!hs.length) { ng('兜が投げられない'); return }
  const hp = hs[0].position
  for (let i = 0; i < 16; i++) {
    const a = (i / 16) * Math.PI * 2
    await cmd(`/summon zombie ${(hp.x + Math.cos(a) * 2).toFixed(1)} ${Math.floor(hp.y)} ${(hp.z + Math.sin(a) * 2).toFixed(1)}`, 60)
  }
  let picker = null
  for (let i = 0; i < 20 && !picker; i++) {
    await sleep(500)
    picker = near('zombie', 24).find((e) => itemName((equip.get(e.id) || {})[5]) === 'diamond_helmet')
  }
  if (picker) ok('ゾンビが落ちたダイヤの兜を拾ってかぶった'); else { ng('ゾンビが兜を拾わない'); return }
  // 拾った物は死んだら必ず落とす（/kill でも）
  await cmd('/kill @e[type=item]', 800)
  await cmd(`/kill @e[type=zombie]`, 2000)
  const dropped = Object.values(b.entities).filter((e) => e.name === 'item' && e.getDroppedItem && e.getDroppedItem() && e.getDroppedItem().name === 'diamond_helmet')
  if (dropped.length) ok(`拾った兜は死んだら落ちる（${dropped.length} 個）`); else ng('拾った兜が落ちない')
}

async function creeper () {
  await cmd('/summon creeper ~2 ~ ~', 1500)
  await cmd('/give @s flint_and_steel 1', 1200)
  const fs = b.inventory.items().find((i) => i.name === 'flint_and_steel')
  if (fs) await b.equip(fs, 'hand').catch(() => {})
  const c = near('creeper', 5)[0]
  if (!c) { ng('クリーパーが見えない'); return }
  await b.lookAt(c.position.offset(0, 1, 0), true)
  await b.activateEntity(c).catch(() => {})
  await sleep(700)
  const m = M(c)
  console.log(`  クリーパー: ${JSON.stringify(m)}`)
  if (m.is_ignited === true) ok(`火打石でクリーパーに火（ignited ${m.is_ignited}）`); else ng(`クリーパーに火が付かない ${JSON.stringify(m)}`)
  // 1.5 秒で爆発して消える
  await sleep(2500)
  if (!b.entities[c.id]) ok('火の付いたクリーパーが爆発した'); else ng('クリーパーが爆発しない')
}

async function names () {
  await cmd('/summon zombie ~4 ~ ~ 0 0 minecraft:entity_spawned Zed', 1500)
  const z = near('zombie', 8).find((e) => M(e).custom_name)
  if (z) ok(`名札: ${JSON.stringify(M(z).custom_name)}・常に見せる ${M(z).custom_name_visible}`); else ng('名札（custom_name）が来ない')
  // 防具と手の物
  await cmd('/replaceitem entity @e[type=zombie] slot.armor.head 0 diamond_helmet')
  await cmd('/replaceitem entity @e[type=zombie] slot.armor.chest 0 iron_chestplate')
  await cmd('/replaceitem entity @e[type=zombie] slot.weapon.mainhand 0 iron_sword', 1500)
  const zs = near('zombie', 8)
  const eq = zs.map((e) => equip.get(e.id) || {})
  console.log(`  ゾンビの装備: ${eq.map((x) => JSON.stringify(Object.fromEntries(Object.entries(x).map(([k, v]) => [k, itemName(v)])))).join(' | ')}`)
  const has = (slot, n) => eq.some((x) => itemName(x[slot]) === n)
  if (has(0, 'iron_sword')) ok('ゾンビの手の物'); else ng('ゾンビの手の物が来ない')
  if (has(5, 'diamond_helmet') && has(4, 'iron_chestplate')) ok('ゾンビの頭・胴（replaceitem の slot.armor.*）'); else ng('ゾンビの防具が来ない')
  await cmd('/summon armor_stand ~-4 ~ ~', 1500)
  await cmd('/replaceitem entity @e[type=armor_stand] slot.armor.feet 0 golden_boots')
  await cmd('/replaceitem entity @e[type=armor_stand] slot.weapon.mainhand 0 torch', 1500)
  const st = near('armor_stand', 8)[0]
  const se = st ? equip.get(st.id) || {} : {}
  console.log(`  防具立て: ${JSON.stringify(Object.fromEntries(Object.entries(se).map(([k, v]) => [k, itemName(v)])))}`)
  if (itemName(se[2]) === 'golden_boots' && itemName(se[0]) === 'torch') ok('防具立ての足・手の物'); else ng('防具立ての装備が足りない')
  await cmd('/kill @e[type=zombie]')
}

// Earth の頭上の称号の行（スクリプトの Player.nameTag に改行）。run.sh の TAGBP=1 で入れるパック（tools/java-bot/tagbp）が
// 入った人の nameTag を「§6[称号テスト]§r\n名前」にする。2 人目の bot から、1 人目の頭上の text_display を見る
async function title () {
  const b2 = mineflayer.createBot({ host, port, username: 'TagBot2', version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 })
  const m2 = new Map()
  b2._client.on('entity_metadata', (d) => { const cur = m2.get(d.entityId) || {}; for (const x of d.metadata) cur[x.key] = x.value; m2.set(d.entityId, cur) })
  try {
    await withTimeout(new Promise((res, rej) => { b2.once('spawn', res); b2.once('error', rej) }), 90000, '2 人目の spawn')
    await cmd('/tp TagBot2 @s', 500)
    let td = null
    for (let i = 0; i < 20 && !td; i++) {
      await sleep(500)
      td = Object.values(b2.entities).find((e) => e.name === 'text_display' && JSON.stringify(m2.get(e.id) || {}).includes('称号テスト'))
    }
    if (td) ok(`頭上の称号の行（text_display）: ${JSON.stringify((m2.get(td.id) || {})[23]).slice(0, 160)}`); else ng(`頭上の称号が見えない（text_display ${Object.values(b2.entities).filter((e) => e.name === 'text_display').length} 個）`)
    const me = Object.values(b2.entities).find((e) => e.type === 'player' && String(e.username).endsWith('LookBot'))
    console.log(`  2 人目から見た LookBot: ${me ? 'いる' : 'いない'}`)
  } catch (e) { ng(e.message) }
  b2.quit()
}

async function orbs () {
  await cmd('/summon xp_orb ~2 ~1 ~', 1500)
  const o = near('experience_orb', 6)
  if (o.length) ok(`経験値のオーブ ${o.length} 個・量 ${M(o[0]).value}`); else ng('経験値のオーブが見えない')
}

;(async () => {
  try {
    await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 90000, 'spawn')
    await withTimeout(b.waitForChunksToLoad(), 60000, 'チャンク')
    ok(`入れた: ${b.entity.position}`)
    await cmd('/gamemode creative')
    await cmd('/kill @e[type=!player]', 1000)
    if (want('baby')) await baby()
    if (want('variety')) await variety()
    if (want('shear')) await shear()
    if (want('tame')) await tame()
    if (want('creeper')) await creeper()
    if (want('names')) await names()
    if (want('orbs')) await orbs()
    if (want('gear')) await gear()
    if (only.split(',').includes('title')) await title()
  } catch (e) { ng(e.message) }
  b.quit()
  await sleep(500)
  process.exit(failed ? 1 : 0)
})()
