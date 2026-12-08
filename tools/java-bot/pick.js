// 選ぶ（真ん中クリック）の試験（src/java/pick.rs → src/game/pick.rs）: Java の bot が PICK_ITEM_FROM_BLOCK・PICK_ITEM_FROM_ENTITY を送り、
// 手に来た物（ホットバーと選んだ欄）を確かめる。レッドストーンの線 → レッドストーン・小麦 → 種・額縁（中にダイヤ）→ ダイヤ・
// 空の額縁 → 額縁・絵画 → 絵画・牛 → 牛のスポーンエッグ・雪玉 → 何も来ない・サバイバルで持ち物の外にある物 → ホットバーへ。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/pick.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')
const [host, portS] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function main () {
  const b = mineflayer.createBot({ host, port: Number(portS), username: 'PickJ', version: '26.3', auth: 'offline', checkTimeoutInterval: 60000 })
  const spawns = new Map()
  b._client.on('spawn_entity', (d) => spawns.set(d.entityId, d))
  b._client.on('remove_entities', (d) => { for (const id of d.entityIds) spawns.delete(id) })
  await new Promise((res, rej) => { b.once('spawn', res); b.once('error', rej); b.once('kicked', (r) => rej(new Error(JSON.stringify(r)))) })
  await b.waitForChunksToLoad()
  b.on('message', (m) => { if (process.env.KARO_DEBUG) console.log('  chat:', m.toString()) })
  const p = b.entity.position.floored()
  const cmd = async (l) => { b.chat(l); await sleep(400) }
  const typeName = (s) => (b.registry.entities[s.type] || {}).name
  const hand = () => { const it = b.inventory.slots[36 + b.quickBarSlot]; return it ? it.name : 'なし' }
  const hot = () => b.inventory.slots.slice(36, 45).map((x) => (x ? x.name : '-')).join(',')
  const pickBlock = async (pos) => { b._client.write('pick_item_from_block', { position: pos, includeData: false }); await sleep(900) }
  const pickEnt = async (id) => { b._client.write('pick_item_from_entity', { entityId: id, includeData: false }); await sleep(900) }
  const newest = (name) => [...spawns.values()].filter((s) => typeName(s) === name).pop()
  const want = (what, exp) => { const h = hand(); if (h === exp) ok(`${what} → 手に ${h}（欄 ${b.quickBarSlot}）`); else ng(`${what} → 手に ${h}（欄 ${b.quickBarSlot}・ホットバー ${hot()}・欲しいのは ${exp}）`) }

  await cmd('/gamemode creative')
  const x = p.x + 2; const y = p.y; const z = p.z
  await cmd(`/fill ${x - 1} ${y - 1} ${z - 2} ${x + 3} ${y - 1} ${z + 2} stone`)
  await cmd(`/fill ${x - 1} ${y} ${z - 2} ${x + 3} ${y + 3} ${z + 2} air`)
  // ブロック
  await cmd(`/setblock ${x} ${y - 1} ${z} farmland`)
  for (const [blk, exp] of [['redstone_wire', 'redstone'], ['wheat', 'wheat_seeds'], ['standing_sign', 'oak_sign'], ['stone', 'stone']]) {
    await cmd(`/setblock ${x} ${y} ${z} ${blk}`)
    await cmd('/clear @s'); await sleep(300)
    await pickBlock(new Vec3(x, y, z))
    want(`ブロック ${blk}`, exp)
  }
  // 額縁（統合版のブロック。Java では見た目だけのエンティティ）: 石の西の面に東向き、中にダイヤ
  await cmd(`/setblock ${x + 1} ${y} ${z} stone`)
  await cmd(`/setblock ${x} ${y} ${z} frame ["facing_direction"=4]`)
  await sleep(1500)
  const fr = newest('item_frame')
  if (!fr) ng('額縁が見えない')
  else {
    await cmd('/clear @s'); await sleep(300)
    await pickEnt(fr.entityId)
    want('空の額縁', 'item_frame')
    await cmd('/clear @s'); await cmd('/give .PickJ diamond 1'); await sleep(1200)
    const d = b.inventory.items().find((i) => i.name === 'diamond')
    if (d) await b.equip(d, 'hand').catch(() => {})
    const fe = b.entities[fr.entityId]
    if (fe) { await b.lookAt(fe.position, true); await b.activateEntity(fe).catch(() => {}) }
    await sleep(1000)
    await cmd('/clear @s'); await sleep(300)
    await pickEnt(fr.entityId)
    want('ダイヤ入りの額縁', 'diamond')
  }
  // 絵画（壁に掛ける）
  await cmd(`/fill ${x + 1} ${y} ${z - 2} ${x + 1} ${y + 3} ${z + 2} stone`)
  await cmd(`/setblock ${x} ${y} ${z} air`)
  await cmd('/clear @s'); await cmd('/give .PickJ painting 1'); await sleep(800)
  const pi = b.inventory.items().find((i) => i.name === 'painting')
  if (pi) {
    await b.equip(pi, 'hand')
    try { await b.placeBlock(b.blockAt(new Vec3(x + 1, y + 1, z)), new Vec3(-1, 0, 0)) } catch (e) {}
    await sleep(1500)
  }
  const pa = newest('painting')
  if (!pa) ng('絵画が見えない')
  else {
    await cmd('/clear @s'); await sleep(300)
    await pickEnt(pa.entityId)
    want('絵画', 'painting')
  }
  // モブ・投げた物
  // 投げた雪玉（飛んでいる間に選ぶ → 何も来ない）
  await cmd('/gamemode survival')
  await cmd('/clear @s'); await cmd('/give .PickJ snowball 4'); await sleep(1000)
  const sb = b.inventory.items().find((i) => i.name === 'snowball')
  if (!sb) ng('snowball が持ち物に無い')
  else {
    await b.equip(sb, 'hand').catch(() => {})
    await b.look(0, Math.PI / 2.5, true)
    b.activateItem(); await sleep(250)
    if (process.env.KARO_DEBUG) console.log('  spawns:', [...spawns.values()].map(typeName).join(','))
    const e = newest('snowball')
    if (!e) ng('投げた雪玉が見えない')
    else {
      await pickEnt(e.entityId)
      if (hand() === 'snowball') ok(`投げた雪玉 → 何も来ない（手は雪玉のまま・${hot()}）`); else ng(`投げた雪玉 → 手に ${hand()}・${hot()}`)
    }
  }
  await cmd('/gamemode creative')
  for (const [mob, exp] of [['cow', 'cow_spawn_egg'], ['minecart', 'minecart']]) {
    await cmd(`/summon ${mob} ${x - 1} ${y} ${z + 1}`)
    await sleep(600)
    const e = newest(mob)
    if (!e) { ng(`${mob} が見えない`); continue }
    await cmd('/clear @s'); await sleep(300)
    await pickEnt(e.entityId)
    want(`エンティティ ${mob}`, exp)
  }
  await cmd('/kill @e[type=cow]')
  // サバイバル: 手（0）に土・持ち物の外（27 番 = Java の窓 18）にレッドストーン → ホットバーの空き（1）へ移って選ぶ
  await cmd(`/setblock ${x} ${y} ${z} redstone_wire`)
  await cmd('/gamemode survival')
  await cmd('/clear @s')
  await cmd('/replaceitem entity @s slot.hotbar 0 dirt 4')
  await cmd('/replaceitem entity @s slot.inventory 9 redstone 3')
  await sleep(800)
  b.setQuickBarSlot(0); await sleep(300)
  await pickBlock(new Vec3(x, y, z))
  const st = b.inventory.slots[36 + b.quickBarSlot]
  if (st && st.name === 'redstone' && st.count === 3 && b.quickBarSlot === 1) ok(`サバイバル: 持ち物の外のレッドストーン×3 → ホットバー 1 へ移して選ぶ（${hot()}）`)
  else ng(`サバイバル: 欄 ${b.quickBarSlot}・ホットバー ${hot()}`)
  await cmd('/clear @s')
  await cmd('/replaceitem entity @s slot.hotbar 0 dirt 4')
  await sleep(600)
  b.setQuickBarSlot(0); await sleep(300)
  await pickBlock(new Vec3(x, y, z))
  if (b.quickBarSlot === 0 && hand() === 'dirt') ok('サバイバル: 持っていない → 何も起きない')
  else ng(`サバイバル: 持っていない → 欄 ${b.quickBarSlot}・${hot()}`)
  await cmd('/gamemode creative')
  b.quit()
  console.log(failed === 0 ? '全部OK' : `NG ${failed}`)
  process.exit(failed === 0 ? 0 : 1)
}
main().catch((e) => { console.log('確認NG', e.message); process.exit(1) })
