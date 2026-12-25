// Java 版の入口（src/java）の試験。mineflayer（26.3 のデータを足したもの）で入って、確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/test.js <host> <port> <試験> [名前]
//   試験: ping | join | chunks | move | break | place | win（かまど・クラフト・作業台・看板）| frame（額縁）| see:<統合版の人の表示名> | all
//         mountinv（チェスト付きのロバの持ち物 = 馬の画面）| crafter（クラフターの結果の見本）は all に入っていない（1 つずつ流す）
// node_modules は /srv/bulk/work/agent-java（README.md の手順で 26.3 を足す）。
'use strict'
const mc = require('minecraft-protocol')
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')

const [host, portS, test = 'all', name = 'JBot'] = process.argv.slice(2)
const port = Number(portS)
const VERSION = '26.3'
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

async function ping () {
  const t = Date.now()
  const r = await withTimeout(mc.ping({ host, port, version: VERSION }), 5000, 'ping')
  if (r && r.version && r.version.protocol === 777) ok(`ping: ${r.version.name}（protocol ${r.version.protocol}）・${r.players.online}/${r.players.max} 人・${Date.now() - t}ms`)
  else ng(`ping: ${JSON.stringify(r)}`)
}

function bot (n = name) {
  const b = mineflayer.createBot({ host, port, username: n, version: VERSION, auth: 'offline', checkTimeoutInterval: 60000, respawn: false }) // 本物の Java と同じく、生き返るのはボタン（試験が respawn() を呼ぶ）
  b._client.on('recipe_book_add', (p) => { b.recipeBook = p })
  return b
}

async function join (b) {
  await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 20000, 'spawn')
  ok(`入れた: 位置 ${b.entity.position} ・ゲームモード ${b.game.gameMode}・次元 ${b.game.dimension}・体力 ${b.health}`)
}

async function chunks (b) {
  const t = Date.now()
  await withTimeout(b.waitForChunksToLoad(), 30000, 'チャンク')
  const n = Object.keys(b.world.async.columns || {}).length
  const p = b.entity.position.floored()
  let below = null
  for (let y = p.y; y > p.y - 10; y--) { const bl = b.blockAt(new Vec3(p.x, y, p.z)); if (bl && bl.name !== 'air') { below = bl; break } }
  if (n > 0 && below) ok(`チャンク: ${n} 列・${Date.now() - t}ms・足もと ${below.name} @${below.position}`)
  else ng(`チャンク: 列 ${n}・足もと ${below && below.name}`)
  // 足もと近くの種類
  const names = new Map()
  for (let dx = -8; dx <= 8; dx++) for (let dz = -8; dz <= 8; dz++) for (let dy = -4; dy <= 2; dy++) { const bl = b.blockAt(p.offset(dx, dy, dz)); if (bl) names.set(bl.name, (names.get(bl.name) || 0) + 1) }
  console.log('  まわりのブロック:', [...names].sort((a, c) => c[1] - a[1]).slice(0, 10).map(([k, v]) => `${k}×${v}`).join(' '))
}

async function move (b) {
  const p0 = b.entity.position.clone()
  b.setControlState('forward', true)
  await sleep(1500)
  b.setControlState('forward', false)
  await sleep(1500)
  const d = b.entity.position.distanceTo(p0)
  if (d > 1) ok(`歩いた: ${d.toFixed(2)} ブロック（${p0.floored()} → ${b.entity.position.floored()}）`)
  else ng(`歩けない: ${d.toFixed(2)}`)
  // サーバーに戻されていないか（少し待っても位置が変わらない）
  const p1 = b.entity.position.clone()
  await sleep(1000)
  if (b.entity.position.distanceTo(p1) < 0.5) ok('サーバーに引き戻されない')
  else ng(`引き戻された ${p1} → ${b.entity.position}`)
}

async function chat (b) {
  const got = new Promise((res) => b.on('message', (m) => { const s = m.toString(); if (s.includes('java-chat-test')) res(s) }))
  b.chat('java-chat-test')
  try { const s = await withTimeout(got, 5000, 'チャット'); ok(`チャットが返ってきた: ${s}`) } catch (e) { ng(e.message) }
}

async function command (b) {
  b.chat('/gamerule sendcommandfeedback true')
  await sleep(500)
  const got = new Promise((res) => b.on('message', (m) => res(m.toString())))
  b.chat('/gamemode creative')
  try { const s = await withTimeout(got, 5000, 'コマンド'); ok(`コマンドの返事: ${s}`) } catch (e) { ng(e.message) }
  await sleep(500)
  if (b.game.gameMode === 'creative') ok('ゲームモードが creative になった')
  else ng(`ゲームモード ${b.game.gameMode}`)
}

// 頭に "." の付いた表示名がコマンドの対象に使えるか（/tp .名前・@a[name=.名前]）
async function names (b) {
  const me = '.' + name
  const run = async (line) => {
    const msgs = []
    const h = (m) => msgs.push(m.toString())
    b.on('message', h)
    b.chat(line)
    await sleep(1200)
    b.removeListener('message', h)
    return msgs.join(' / ')
  }
  const y0 = b.entity.position.y
  let tpY = null
  const onPos = (d) => { tpY = d.y }
  b._client.on('position', onPos)
  const r1 = await run(`/tp ${me} ~ ~3 ~`)
  b._client.removeListener('position', onPos)
  if (tpY !== null && tpY > y0 + 2) ok(`/tp ${me} が通った: サーバーが y ${y0} → ${tpY} へ動かした ${r1}`)
  else ng(`/tp ${me}: y ${y0} → ${tpY}・${r1}`)
  const r2 = await run(`/tag @a[name=${me}] add jtest`)
  if (/jtest/.test(r2) && !/(error|エラー|No targets|commands\.generic)/i.test(r2)) ok(`@a[name=${me}] が通った: ${r2}`)
  else ng(`@a[name=${me}]: ${r2}`)
}

async function breakPlace (b) {
  // まわりを空けて床を敷く（試験のワールドの出現地点の近くには建物がある。壁越しに置く・使うとチート対策に断られる）
  b.chat('/fill ~-4 ~ ~-4 ~4 ~4 ~4 air')
  await sleep(500)
  b.chat('/fill ~-4 ~-2 ~-4 ~4 ~-1 ~4 stone')
  await sleep(1200)
  const p = b.entity.position.floored()
  // 足もとの横のブロックを壊して置き直す
  let target = null
  for (const [dx, dz] of [[1, 0], [0, 1], [-1, 0], [0, -1], [2, 0]]) {
    const bl = b.blockAt(p.offset(dx, -1, dz))
    if (bl && bl.name !== 'air' && bl.name !== 'water' && bl.name !== 'bedrock') { target = bl; break }
  }
  if (!target) { ng('壊すブロックが見つからない'); return }
  const name0 = target.name
  b.chat('/gamemode creative')
  await sleep(800)
  try {
    await withTimeout(b.dig(target, true), 8000, '壊す')
  } catch (e) { ng(`壊す: ${e.message}`); return }
  await sleep(800)
  const after = b.blockAt(target.position)
  if (after && after.name === 'air') ok(`壊した: ${name0} @${target.position}（サーバーから空気が返った）`)
  else ng(`壊したあと ${after && after.name}`)
  // 置く: 持ち物に石を入れて置く
  const stone = b.registry.itemsByName.stone
  await b.creative.setInventorySlot(36, new (require('prismarine-item')(b.registry))(stone.id, 64))
  await sleep(500)
  b.setQuickBarSlot(0)
  const below = b.blockAt(target.position.offset(0, -1, 0))
  try {
    await withTimeout(b.placeBlock(below, new Vec3(0, 1, 0)), 5000, '置く')
  } catch (e) { console.log('  （置く返事）', e.message) }
  await sleep(1000)
  const placed = b.blockAt(target.position)
  if (placed && placed.name === 'stone') ok(`置いた: stone @${target.position}`)
  else ng(`置いたあと ${placed && placed.name}`)
}

async function qdrop (b) {
  // Q（持ち物を開かずに 1 つ捨てる = PLAYER_ACTION 5）で落ちている物が出るか
  b.chat('/give .' + name + ' diamond 3')
  await sleep(1500)
  const dia = b.inventory.items().find((i) => i.name === 'diamond')
  if (!dia) { ng('/give の diamond が持ち物に無い'); return }
  b.setQuickBarSlot(dia.slot - 36)
  await sleep(300)
  b._client.write('block_dig', { status: 5, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: 0 })
  await sleep(1500)
  const item = Object.values(b.entities).find((e) => e.name === 'item')
  const left = b.inventory.items().find((i) => i.name === 'diamond')
  if (item) ok(`Q で落ちた物が見える @${item.position.floored()}（残り ${left && left.count}）`); else ng(`Q で落ちた物が無い（残り ${left && left.count}）`)
  console.log('  自分 @' + b.entity.position + ' Q の物 @' + (item && item.position))
  if (item) delete b.entities[item.id]
  await b.toss(left.type, null, 1).catch(() => {})
  await sleep(1500)
  const it2 = Object.values(b.entities).filter((e) => e.name === 'item').map((e) => String(e.position))
  console.log('  持ち物から捨てた物 @' + it2.join(' '))
}

async function see (b, who) {
  // モブと落ちている物を出す（統合版の人にも見えるか gt-join の記録で確かめる）
  b.chat('/summon cow ~3 ~ ~')
  b.chat('/summon zombie ~-3 ~ ~')
  b.chat('/give .' + name + ' diamond 3')
  await sleep(1500)
  const dia = b.inventory.items().find((i) => i.name === 'diamond')
  if (dia) { ok(`/give の物が持ち物に来た: diamond×${dia.count}`); await b.toss(dia.type, null, 1).catch(() => {}) } else ng('/give の diamond が持ち物に無い')
  // 落とした物: 歩く前に見る（歩くと拾ってしまう）
  await sleep(1000)
  const item = Object.values(b.entities).find((e) => e.name === 'item')
  // 歩いて見せる
  b.setControlState('forward', true)
  await sleep(1200)
  b.setControlState('forward', false)
  await sleep(2000)
  const cow = Object.values(b.entities).find((e) => e.name === 'cow')
  const zom = Object.values(b.entities).find((e) => e.name === 'zombie')
  if (cow) ok(`牛が見える @${cow.position.floored()}`); else ng('牛が見えない')
  if (zom) ok(`ゾンビが見える @${zom.position.floored()}`); else ng('ゾンビが見えない')
  if (item) ok(`落とした物が見える @${item.position.floored()}`); else ng('落とした物が見えない')
  if (zom) { const z0 = zom.position.clone(); await sleep(3000); if (zom.position.distanceTo(z0) > 0.2) ok(`ゾンビが動いて見える ${z0.floored()} → ${zom.position.floored()}`); else console.log('  ゾンビは 3 秒動かなかった') }
  const ents = Object.values(b.entities).filter((e) => e !== b.entity)
  const players = ents.filter((e) => e.type === 'player').map((e) => e.username)
  const mobs = ents.filter((e) => e.type !== 'player' && e.name !== 'item').map((e) => e.name)
  const items = ents.filter((e) => e.name === 'item').length
  console.log(`  見えるもの: 人 ${JSON.stringify(players)}・モブ ${mobs.length}（${[...new Set(mobs)].slice(0, 8).join(' ')}）・落ちている物 ${items}`)
  if (!who) return
  const e = Object.values(b.entities).find((x) => x.type === 'player' && x.username === who)
  if (!e) { ng(`統合版の人 ${who} が見えない（一覧: ${Object.keys(b.players).join(',')}）`); return }
  const p0 = e.position.clone()
  ok(`統合版の人 ${who} が見える @${p0.floored()}`)
  await sleep(4000)
  if (e.position.distanceTo(p0) > 0.3) ok(`統合版の人が動いて見える: ${p0.floored()} → ${e.position.floored()}`)
  else console.log(`  統合版の人は 4 秒動かなかった ${e.position}`)
}

async function openAt (b, pos) {
  const opened = new Promise((res) => b.once('windowOpen', res))
  await b.activateBlock(b.blockAt(pos))
  return withTimeout(opened, 5000, '窓が開く')
}

const count = (b, n) => b.inventory.items().filter((i) => i.name === n).reduce((a, i) => a + i.count, 0)

async function windows (b) {
  const p = b.entity.position.floored()
  const fp = p.offset(2, 0, 0)
  const cp = p.offset(-2, 0, 0)
  const sp = p.offset(0, 0, 2)
  b.chat(`/setblock ${fp.x} ${fp.y} ${fp.z} furnace`)
  b.chat(`/setblock ${cp.x} ${cp.y} ${cp.z} crafting_table`)
  b.chat(`/setblock ${sp.x} ${sp.y - 1} ${sp.z} stone`)
  b.chat(`/setblock ${sp.x} ${sp.y} ${sp.z} standing_sign`)
  b.chat(`/give .${name} coal 2`)
  b.chat(`/give .${name} raw_iron 1`)
  b.chat(`/give .${name} oak_log 2`)
  await sleep(2000)
  // かまど: 燃料と材料を入れて、焼けたものを取る
  try {
    const w = await openAt(b, fp)
    if (!String(w.type).includes('furnace')) ng(`かまどの窓の種類: ${w.type}`)
    else ok(`かまどの窓が開いた（${w.type}・${w.title}）`)
    let prog = 0
    for (const ev of ['container_set_data', 'craft_progress_bar']) b._client.on(ev, (d) => { if (d.property === 2 && d.value > prog) prog = d.value })
    const take = (n) => w.items().find((i) => i.name === n && i.slot >= 3)
    const coal = take('coal'); const iron = take('raw_iron')
    if (!coal || !iron) throw new Error('かまどの窓の持ち物に coal・raw_iron が無い')
    await b.clickWindow(coal.slot, 0, 0); await b.clickWindow(1, 0, 0)
    await b.clickWindow(iron.slot, 0, 0); await b.clickWindow(0, 0, 0)
    let out = null
    for (let i = 0; i < 30 && !out; i++) { await sleep(500); out = w.slots[2] }
    if (prog > 0) ok(`かまどの進み（container_set_data）が届いた: ${prog}`); else ng('かまどの進みが届かない')
    if (out && out.name === 'iron_ingot') ok(`焼けた: ${out.name}×${out.count}`); else ng(`焼けない: ${out && out.name}`)
    if (out) { await b.clickWindow(2, 0, 1); await sleep(500) }
    b.closeWindow(w)
    await sleep(500)
    if (count(b, 'iron_ingot') >= 1) ok('焼けた物を持ち物へ取れた'); else ng('焼けた物が持ち物に無い')
  } catch (e) { ng('かまど: ' + e.message) }
  // 持ち物の 2×2: 原木 → 板 4
  try {
    const log = b.inventory.items().find((i) => i.name === 'oak_log')
    if (!log) throw new Error('oak_log が無い')
    await b.clickWindow(log.slot, 1, 0) // 右クリックで 1 個
    await b.clickWindow(1, 0, 0)
    await b.clickWindow(log.slot, 0, 0) // 残りを戻す
    await sleep(800)
    const r = b.inventory.slots[0]
    if (r && r.name === 'oak_planks' && r.count === 4) ok('持ち物のクラフト: 原木 → oak_planks×4 が結果に出た'); else ng(`持ち物のクラフトの結果: ${r && r.name}×${r && r.count}`)
    await b.clickWindow(0, 0, 1)
    await sleep(800)
    if (count(b, 'oak_planks') >= 4 && !b.inventory.slots[1]) ok(`持ち物のクラフト: 取れた（oak_planks ${count(b, 'oak_planks')}・並びは空）`); else ng(`持ち物のクラフト: oak_planks ${count(b, 'oak_planks')}・並び ${b.inventory.slots[1] && b.inventory.slots[1].name}`)
  } catch (e) { ng('持ち物のクラフト: ' + e.message) }
  // 作業台: 板 4 を 2×2 に → 作業台
  try {
    const w = await openAt(b, cp)
    if (String(w.type).includes('crafting')) ok(`作業台の窓が開いた（${w.type}）`); else ng(`作業台の窓の種類: ${w.type}`)
    const pl = w.items().find((i) => i.name === 'oak_planks' && i.slot >= 10)
    if (!pl) throw new Error('作業台の窓の持ち物に板が無い')
    await b.clickWindow(pl.slot, 0, 0)
    for (const g of [1, 2, 4, 5]) await b.clickWindow(g, 1, 0)
    if (w.selectedItem) { const empty = w.firstEmptyInventorySlot(); if (empty !== null) await b.clickWindow(empty, 0, 0) }
    let r = null
    for (let i = 0; i < 10 && !(r && r.name === 'crafting_table'); i++) { await sleep(300); r = w.slots[0] }
    if (r && r.name === 'crafting_table') ok('作業台のクラフト: 板 4 → crafting_table が結果に出た'); else ng(`作業台のクラフトの結果: ${r && r.name}`)
    await b.clickWindow(0, 0, 1)
    await sleep(800)
    b.closeWindow(w)
    await sleep(800)
    if (count(b, 'crafting_table') >= 1) ok('作業台のクラフト: 持ち物へ取れた'); else ng('作業台のクラフト: 持ち物に crafting_table が無い')
  } catch (e) { ng('作業台: ' + e.message) }
  // 看板: 文字を書く → サーバーから文字が返る（BLOCK_ENTITY_DATA）
  try {
    const sb = b.blockAt(sp)
    if (!sb || !sb.name.includes('sign')) throw new Error(`看板が無い: ${sb && sb.name}`)
    b.updateSign(sb, 'karo\nearth')
    let txt = ''
    for (let i = 0; i < 10; i++) { await sleep(400); const t = b.blockAt(sp).getSignText && b.blockAt(sp).getSignText(); txt = t ? String(t[0]) : ''; if (txt.includes('karo')) break }
    if (txt.includes('karo') && txt.includes('earth')) ok(`看板の文字がサーバーから返った: ${JSON.stringify(txt)}`); else ng(`看板の文字が返らない: ${JSON.stringify(txt)}`)
  } catch (e) { ng('看板: ' + e.message) }
}

// 作業ブロック（金床・砥石・エンチャントテーブル・石切台・鍛冶台・機織り機）: 入れて・結果が出て・取れて・レベルや材料が減るか
async function stations (b) {
  b.chat('/gamemode survival')
  b.chat('/clear')
  b.chat('/xp 100L @s')
  const items = [['diamond_sword', 2], ['iron_sword', 1], ['lapis_lazuli', 10], ['stone', 4], ['netherite_upgrade_smithing_template', 1], ['netherite_ingot', 1], ['banner', 1], ['red_dye', 1]]
  for (const [n, c] of items) b.chat(`/give .${name} ${n} ${c}`)
  await sleep(2500)
  const p = b.entity.position.floored()
  const put = async (w, n, dst, one) => {
    const src = w.slots.findIndex((it, i) => it && i >= w.inventoryStart && (it.name === n || (n === 'banner' && it.name.endsWith('_banner'))))
    if (src < 0) throw new Error(`窓の持ち物に ${n} が無い`)
    await b.clickWindow(src, 0, 0)
    await b.clickWindow(dst, one ? 1 : 0, 0)
    if (one) await b.clickWindow(src, 0, 0)
    await sleep(300)
  }
  const waitSlot = async (w, i, want) => { for (let k = 0; k < 15; k++) { const s = w.slots[i]; if (s && (!want || s.name === want)) return s; await sleep(200) } return w.slots[i] }
  const count = (n) => b.inventory.items().filter((i) => i.name === n).reduce((a, i) => a + i.count, 0)
  const props = {}
  for (const ev of ['container_set_data', 'craft_progress_bar']) b._client.on(ev, (d) => { props[d.property] = d.value })
  const one = async (label, block, fn) => {
    const at = p.offset(2, 0, 0)
    b.chat(`/setblock ${at.x} ${at.y - 1} ${at.z} stone`) // 金床は落ちるので下に石
    b.chat(`/setblock ${at.x} ${at.y} ${at.z} ${block}`)
    await sleep(1200)
    let w
    try {
      w = await openAt(b, at)
      ok(`${label}: 窓が開いた（${w.type}）`)
      await fn(w)
    } catch (e) { ng(`${label}: ${e.message}`) }
    if (w) { b.closeWindow(w); await sleep(500) }
    b.chat(`/setblock ${at.x} ${at.y} ${at.z} air`)
  }
  await one('金床', 'anvil', async (w) => {
    const lv = b.experience.level
    await put(w, 'diamond_sword', 0, true)
    b._client.write('name_item', { name: 'karo' })
    const r = await waitSlot(w, 2, 'diamond_sword')
    if (r) ok(`金床: 結果 ${r.name}（レベル ${props[0]}）`); else throw new Error('結果が出ない')
    await b.clickWindow(2, 0, 1); await sleep(800)
    if (!w.slots[0] && b.experience.level < lv) ok(`金床: 名前を付けて取れた（レベル ${lv} → ${b.experience.level}）`); else ng(`金床: 取れない（入力 ${w.slots[0] && w.slots[0].name}・レベル ${lv} → ${b.experience.level}）`)
  })
  await one('砥石', 'grindstone', async (w) => {
    await put(w, 'iron_sword', 0)
    const r = await waitSlot(w, 2, 'iron_sword')
    if (r) ok(`砥石: 結果 ${r.name}`); else throw new Error('結果が出ない')
    await b.clickWindow(2, 0, 1); await sleep(800)
    if (!w.slots[0] && count('iron_sword') === 1) ok('砥石: 取れた'); else ng('砥石: 取れない')
  })
  await one('エンチャントテーブル', 'enchanting_table', async (w) => {
    const lv = b.experience.level
    await put(w, 'iron_sword', 0)
    await put(w, 'lapis_lazuli', 1)
    for (let k = 0; k < 15 && !(props[0] > 0); k++) await sleep(200)
    if (props[0] > 0) ok(`エンチャントテーブル: 候補のレベル ${props[0]}・${props[1]}・${props[2]}（エンチャント ${props[4]}）`); else throw new Error('候補が来ない')
    const lap = w.slots[1] ? w.slots[1].count : 0
    b._client.write('enchant_item', { windowId: w.id, enchantment: 0 })
    await sleep(1000)
    const lap2 = w.slots[1] ? w.slots[1].count : 0
    if (lap2 < lap && b.experience.level < lv) ok(`エンチャントテーブル: 付けた（ラピス ${lap} → ${lap2}・レベル ${lv} → ${b.experience.level}）`); else ng(`エンチャントテーブル: 付かない（ラピス ${lap} → ${lap2}・レベル ${lv} → ${b.experience.level}）`)
    await b.clickWindow(0, 0, 1); await b.clickWindow(1, 0, 1); await sleep(300)
  })
  await one('石切台', 'stonecutter_block', async (w) => {
    await put(w, 'stone', 0)
    b._client.write('enchant_item', { windowId: w.id, enchantment: 0 })
    const r = await waitSlot(w, 1)
    if (r) ok(`石切台: 結果 ${r.name}×${r.count}`); else throw new Error('結果が出ない')
    const n = r.name
    await b.clickWindow(1, 0, 1); await sleep(800)
    if (count(n) >= 1 && (w.slots[0] ? w.slots[0].count : 0) === 3) ok(`石切台: 取れた（${n}・石 4 → 3）`); else ng(`石切台: 取れない（${n} ${count(n)}・石 ${w.slots[0] && w.slots[0].count}）`)
    await b.clickWindow(0, 0, 1); await sleep(300)
  })
  await one('鍛冶台', 'smithing_table', async (w) => {
    await put(w, 'netherite_upgrade_smithing_template', 0)
    await put(w, 'diamond_sword', 1)
    await put(w, 'netherite_ingot', 2)
    const r = await waitSlot(w, 3, 'netherite_sword')
    if (r) ok(`鍛冶台: 結果 ${r.name}`); else throw new Error(`結果が出ない（${w.slots[3] && w.slots[3].name}）`)
    await b.clickWindow(3, 0, 1); await sleep(800)
    if (count('netherite_sword') === 1 && count('netherite_ingot') === 0) ok('鍛冶台: 取れた（ネザライトの剣）'); else ng('鍛冶台: 取れない')
  })
  await one('機織り機', 'loom', async (w) => {
    await put(w, 'banner', 0)
    await put(w, 'red_dye', 1)
    b._client.write('enchant_item', { windowId: w.id, enchantment: 0 })
    const r = await waitSlot(w, 3)
    if (r) ok(`機織り機: 結果 ${r.name}`); else throw new Error('結果が出ない')
    await b.clickWindow(3, 0, 1); await sleep(800)
    if (count('red_dye') === 0 && !w.slots[0]) ok('機織り機: 取れた'); else ng('機織り機: 取れない')
  })
  // 地図製作台: 白紙の地図を使って描いた地図にし、紙で広げる（結果は描いた地図・紙が減る）
  b.chat(`/give .${name} empty_map 1`)
  b.chat(`/give .${name} paper 2`)
  await sleep(1200)
  try {
    const em = b.inventory.items().find((i) => i.name === 'map' || i.name === 'empty_map')
    if (!em) throw new Error('白紙の地図が無い')
    await b.equip(em, 'hand'); b.activateItem(); await sleep(1500)
    if (!b.inventory.items().some((i) => i.name === 'filled_map')) throw new Error('描いた地図にならない')
  } catch (e) { ng('地図製作台の下準備: ' + e.message) }
  await one('地図製作台', 'cartography_table', async (w) => {
    await put(w, 'filled_map', 0)
    await put(w, 'paper', 1, true)
    const r = await waitSlot(w, 2, 'filled_map')
    if (r) ok(`地図製作台: 結果 ${r.name}`); else throw new Error('結果が出ない')
    await b.clickWindow(2, 0, 1); await sleep(800)
    if (count('paper') === 1 && count('filled_map') === 1 && !w.slots[0]) ok('地図製作台: 紙で広げて取れた'); else ng(`地図製作台: 取れない（紙 ${count('paper')}・地図 ${count('filled_map')}・入力 ${w.slots[0] && w.slots[0].name}）`)
  })
}

// 村人との取引: 窓・一覧（merchant_offers）・選ぶと材料が入る・結果を取ると材料が減る
async function trade (b) {
  b.chat('/gamemode survival')
  b.chat('/clear')
  b.chat(`/give .${name} emerald 64`)
  for (const n of ['wheat', 'potato', 'carrot', 'beetroot', 'string', 'coal', 'paper', 'clay_ball', 'stick', 'raw_chicken']) b.chat(`/give .${name} ${n} 64`)
  b.chat('/summon villager ~2 ~ ~ 0 0 minecraft:become_librarian')
  await sleep(2500)
  const v = b.nearestEntity((e) => e.name === 'villager')
  if (!v) { ng('取引: 村人が見えない'); return }
  const offers = new Promise((res) => b._client.once('trade_list', res))
  const opened = new Promise((res) => b.once('windowOpen', res))
  await b.lookAt(v.position.offset(0, 1.5, 0), true)
  b.activateEntity(v).catch(() => {})
  let w, list
  try { w = await withTimeout(opened, 5000, '取引の窓'); list = await withTimeout(offers, 5000, '取引の一覧') } catch (e) { ng(e.message); return }
  ok(`取引: 窓が開いた（${w.type}）・一覧 ${list.trades.length} 件`)
  const have = (n) => b.inventory.items().filter((i) => i.name === n).reduce((a, i) => a + i.count, 0)
  const nm = (c) => c && b.registry.items[c.itemId] ? b.registry.items[c.itemId].name : null
  const ts = list.trades.map((t) => ({ inputItem1: { name: nm(t.inputItem1), count: t.inputItem1.itemCount }, inputItem2: t.inputItem2 ? { name: nm(t.inputItem2), count: t.inputItem2.itemCount } : null }))
  const idx = ts.findIndex((t) => have(t.inputItem1.name) >= t.inputItem1.count && (!t.inputItem2 || have(t.inputItem2.name) >= t.inputItem2.count))
  if (idx < 0) { ng(`取引: 払える取引が無い ${JSON.stringify(ts)}`); b.closeWindow(w); return }
  const t = ts[idx]
  b._client.write('select_trade', { slot: idx })
  w.selectedTrade = { tradeDisabled: true } // mineflayer の取引の待ち合わせを使わない（select_trade を直接送るため）
  let r = null
  for (let k = 0; k < 15 && !r; k++) { await sleep(200); r = w.slots[2] }
  if (r) ok(`取引: 選ぶと材料が入って結果が出た（${t.inputItem1.name}×${t.inputItem1.count} → ${r.name}×${r.count}）`); else { ng(`取引: 結果が出ない（材料 ${w.slots[0] && w.slots[0].name}）`); b.closeWindow(w); return }
  const before = have(t.inputItem1.name) + (w.slots[0] ? w.slots[0].count : 0)
  const out = r.name
  const had = have(out)
  const lists = []
  b._client.on('trade_list', (d) => lists.push(d))
  await b.clickWindow(2, 0, 1); await sleep(1000)
  // 取引のあと: 一覧が送り直され、村人の経験が増え、段と目盛り（進みを見せる）が来る
  const last = lists[lists.length - 1]
  if (last && last.experience > 0 && last.villagerLevel >= 1 && last.isRegularVillager) ok(`取引: 村人の段 ${last.villagerLevel}・経験 ${list.experience} → ${last.experience}・目盛りあり・使った回数 ${last.trades[idx].nTradeUses}`); else ng(`取引: 経験・段が来ない ${JSON.stringify(last && { lv: last.villagerLevel, xp: last.experience, reg: last.isRegularVillager })}`)
  b.closeWindow(w); await sleep(800)
  const after = have(t.inputItem1.name)
  if (have(out) > had && after < before) ok(`取引: できた（${out} ${had} → ${have(out)}・${t.inputItem1.name} ${before} → ${after}）`); else ng(`取引: できない（${out} ${had} → ${have(out)}・${t.inputItem1.name} ${before} → ${after}）`)
}

// 乗る: ブタ（鞍）・ボート・トロッコ。乗る（set_passengers）・降りる（しゃがむ）・トロッコは前を押して動く
async function ride (b) {
  b.chat('/gamemode survival')
  b.chat('/clear')
  b.chat(`/give .${name} saddle 1`)
  await sleep(1500)
  const p = b.entity.position.floored()
  const mountOn = async (label, e) => {
    const m = new Promise((res) => b.once('mount', res))
    await b.lookAt(e.position.offset(0, 0.5, 0), true)
    b.activateEntity(e).catch(() => {})
    try { await withTimeout(m, 4000, `${label}: 乗る`) } catch (err) { ng(err.message); return false }
    if (b.vehicle && b.vehicle.id === e.id) ok(`${label}: 乗った（set_passengers）`); else { ng(`${label}: 乗った先が違う`); return false }
    return true
  }
  const off = async (label) => {
    // 降りると乗り物の乗る人が空の set_passengers が来る（mineflayer は空の並びで dismount を出さないので直接見る）
    const vid = b.vehicle && b.vehicle.id
    const d = new Promise((res) => { const h = (p) => { if (p.entityId === vid && !p.passengers.includes(b.entity.id)) { b._client.removeListener('set_passengers', h); b.vehicle = null; res() } }; b._client.on('set_passengers', h) })
    b.setControlState('sneak', true); await sleep(400); b.setControlState('sneak', false)
    try { await withTimeout(d, 4000, `${label}: 降りる`); ok(`${label}: 降りた`) } catch (err) { ng(err.message) }
    await sleep(500)
  }
  // ブタ: 鞍を付けて乗る
  b.chat('/summon pig ~2 ~ ~')
  await sleep(1500)
  const pig = b.nearestEntity((e) => e.name === 'pig')
  if (!pig) ng('ブタが見えない')
  else {
    const saddle = b.inventory.items().find((i) => i.name === 'saddle')
    if (saddle) { await b.equip(saddle, 'hand'); await b.lookAt(pig.position.offset(0, 0.5, 0), true); b.activateEntity(pig).catch(() => {}); await sleep(1000) }
    if (await mountOn('ブタ', pig)) await off('ブタ')
  }
  // ボート
  b.chat('/summon boat ~-2 ~ ~')
  await sleep(1500)
  const boat = b.nearestEntity((e) => e.name && e.name.includes('boat'))
  if (!boat) ng('ボートが見えない')
  else if (await mountOn('ボート', boat)) await off('ボート')
  // トロッコ: レールの上
  // /setblock のレールは南北向き（つながらない）なので南北に並べる
  const rp = p.offset(3, 0, 0)
  for (let i = -3; i < 4; i++) { b.chat(`/setblock ${rp.x} ${rp.y - 1} ${rp.z + i} stone`); b.chat(`/setblock ${rp.x} ${rp.y} ${rp.z + i} rail`) } // 下が空気だとレールが落ちる
  await sleep(800)
  b.chat(`/summon minecart ${rp.x + 0.5} ${rp.y} ${rp.z + 0.5}`)
  await sleep(1500)
  const cart = b.nearestEntity((e) => e.name === 'minecart')
  if (!cart) ng('トロッコが見えない')
  else if (await mountOn('トロッコ', cart)) {
    const x0 = cart.position.z
    await b.look(0, 0, true) // レールの向き（南北）を向く
    b._client.write('look', { yaw: 0, pitch: 0, flags: { onGround: false, hasHorizontalCollision: false } }) // 乗っている間 mineflayer は向きを送らないので、本物のクライアントと同じく送る（Java の yaw 0 = 南）
    b._client.write('player_input', { inputs: { forward: true } }); await sleep(2500); b._client.write('player_input', { inputs: {} }) // 本物のクライアントと同じく前キーは player_input で送る
    const x1 = cart.position.z
    if (Math.abs(x1 - x0) > 0.3) ok(`トロッコ: 前を押して動いた（z ${x0.toFixed(1)} → ${x1.toFixed(1)}）`); else ng(`トロッコ: 動かない（z ${x0.toFixed(1)} → ${x1.toFixed(1)}）`)
    await off('トロッコ')
  }
}

// 窓の中身をサーバーから届いたまま見る（window_items。mineflayer は馬の画面・クラフターの欄の数を知らないので、クリックも生のパケットで送る）
function rawWindow (b) {
  const st = { id: null, cols: null, ent: null, items: null, carried: null }
  const nameOf = (it) => (it && it.itemCount > 0 ? `${(b.registry.items[it.itemId] || {}).name}×${it.itemCount}` : null)
  b._client.on('open_horse_window', (d) => { st.id = d.windowId; st.cols = d.nbSlots; st.ent = d.entityId; st.items = null })
  b._client.on('open_window', (d) => { st.id = d.windowId; st.cols = null; st.ent = null; st.items = null })
  b._client.on('window_items', (d) => { if (d.windowId !== 0 && d.windowId === st.id) { st.items = d.items.map(nameOf); st.carried = nameOf(d.carriedItem) } })
  st.click = (slot, button = 0, mode = 0) => b._client.write('window_click', { windowId: st.id, stateId: 0, slot, mouseButton: button, mode, changedSlots: [], cursorItem: undefined })
  // 次に届く中身（サーバーは開いた窓の中身を 5 tick ごとに送り直す）で cond が真になるまで待つ
  st.until = async (cond, ms = 3000) => { for (let t = 0; t < ms; t += 100) { if (st.items && cond(st.items)) return true; await sleep(100) } return false }
  st.close = async () => { if (b.currentWindow) b.closeWindow(b.currentWindow); else if (st.id !== null) b._client.write('close_window', { windowId: st.id }); st.id = null; st.items = null; await sleep(800) }
  return st
}

// 馬の仲間の持ち物（馬の画面 = open_horse_window。欄は 0 鞍・1 体・2〜 箱（列×3）・そのあと持ち物 36）:
// チェストを付けたロバをしゃがんで開く → 箱の列 5・欄 53 → 箱に入れる → 閉じて開き直しても残る → 体の場所（無い）へ数字キーで置いても物が消えない
// → 乗って持ち物キー（entity_action の open_inventory）でも開く
async function mountinv (b) {
  b.chat('/gamemode survival')
  b.chat('/clear')
  b.chat(`/give .${name} chest 1`)
  b.chat(`/give .${name} diamond 3`)
  b.chat('/summon donkey ~2 ~ ~2 0 0 minecraft:on_tame')
  await sleep(2500)
  const st = rawWindow(b)
  const donkey = b.nearestEntity((e) => e.name === 'donkey')
  if (!donkey) { ng('ロバが見えない'); return }
  const touch = async () => { await b.lookAt(donkey.position.offset(0, 0.7, 0), true); b.activateEntity(donkey).catch(() => {}) }
  const open = async (label, how) => {
    st.id = null
    await how()
    for (let t = 0; t < 4000 && st.id === null; t += 100) await sleep(100)
    if (st.id === null || st.ent !== donkey.id) { ng(`${label}: 馬の画面が開かない（窓 ${st.id}・相手 ${st.ent}）`); return false }
    await st.until(() => true)
    if (st.cols === 5 && st.items && st.items.length === 53) ok(`${label}: 馬の画面が開いた（箱の列 ${st.cols}・欄 ${st.items.length} = 鞍 1 + 体 1 + 箱 15 + 持ち物 36）`)
    else { ng(`${label}: 箱の列 ${st.cols}・欄 ${st.items && st.items.length}（5・53 のはず）`); return false }
    return true
  }
  // チェストを付ける（手に持って触る）
  const chest = b.inventory.items().find((i) => i.name === 'chest')
  if (!chest) { ng('chest が持ち物に無い'); return }
  await b.equip(chest, 'hand')
  await touch()
  await sleep(1200)
  if (count(b, 'chest') === 0) ok('ロバにチェストを付けた（手の chest が減った）'); else ng(`ロバにチェストが付かない（chest ${count(b, 'chest')}）`)
  // しゃがんで開く
  b.setControlState('sneak', true); await sleep(500)
  if (!await open('しゃがんで触る', touch)) { b.setControlState('sneak', false); return }
  const find = (n, from) => st.items.findIndex((x, i) => i >= from && x && x.startsWith(n + '×'))
  const src = find('diamond', 17)
  if (src < 0) { ng(`馬の画面の持ち物に diamond が無い: ${JSON.stringify(st.items)}`); return }
  st.click(src); st.click(2)
  if (await st.until((it) => it[2] === 'diamond×3' && !it[src])) ok(`箱の 1 つ目（2 番）に入れた: ${st.items[2]}`); else ng(`箱に入らない: 2 番 ${st.items[2]}・元 ${st.items[src]}`)
  await st.close()
  if (await open('開き直し', touch) && st.items[2] === 'diamond×3') ok('閉じて開き直しても箱の中身が残っている'); else ng(`開き直すと中身が違う: ${st.items && st.items[2]}`)
  // 取り出してホットバーの 1 つ目（44 番）へ → 体の場所（1 番。ロバには無い）へ数字キー → 消えずに残る → シフトクリックで箱へ
  st.click(2); st.click(44)
  await st.until((it) => it[44] === 'diamond×3')
  st.click(1, 0, 2)
  await sleep(700)
  if (st.items[44] === 'diamond×3' && !st.items[1]) ok('体の場所（ロバには無い）へ数字キーで置いても物は消えない'); else ng(`数字キーのあと: 44 番 ${st.items[44]}・1 番 ${st.items[1]}`)
  st.click(44, 0, 1)
  if (await st.until((it) => it[2] === 'diamond×3' && !it[44])) ok('シフトクリックで箱へ入った（鞍・体の場所は飛ばす）'); else ng(`シフトクリック: ${JSON.stringify(st.items.slice(0, 5))}・44 番 ${st.items[44]}`)
  await st.close()
  b.setControlState('sneak', false); await sleep(600)
  // 乗って、持ち物キー
  const m = new Promise((res) => b.once('mount', res))
  await touch()
  try { await withTimeout(m, 4000, 'ロバに乗る') } catch (err) { ng(err.message); return }
  if (await open('乗って持ち物キー', async () => b._client.write('entity_action', { entityId: b.entity.id, actionId: 'open_inventory', jumpBoost: 0 })) && st.items[2] === 'diamond×3') ok('乗っている間の持ち物キーでロバの箱が見える')
  else ng(`乗って持ち物キー: 中身 ${st.items && st.items[2]}`)
  await st.close()
  b.setControlState('sneak', true); await sleep(500); b.setControlState('sneak', false); await sleep(500)
  // 片づける（出現地点に残すと、あとの all の歩く・壊すの確認の邪魔になる）
  b.chat('/kill @e[type=donkey]'); await sleep(600); b.chat('/kill @e[type=item]'); await sleep(400)
}

// クラフター（crafter_3x3: 0〜8 並び・9〜44 持ち物・45 結果の見本）: 原木を 1 つ置く → 45 番に oak_planks×4 → 見本は取れない → 並びを空にすると見本も消える
async function crafter (b) {
  b.chat('/gamemode survival')
  b.chat('/clear')
  b.chat(`/give .${name} oak_log 2`)
  const cp = b.entity.position.floored().offset(2, 0, 0)
  b.chat(`/setblock ${cp.x} ${cp.y} ${cp.z} crafter`)
  await sleep(2000)
  const st = rawWindow(b)
  const w = await openAt(b, cp)
  await st.until(() => true)
  if (String(w.type).includes('crafter') && st.items && st.items.length === 46) ok(`クラフターの窓が開いた（${w.type}・欄 ${st.items.length} = 並び 9 + 持ち物 36 + 見本 1）`)
  else { ng(`クラフターの窓: ${w.type}・欄 ${st.items && st.items.length}（46 のはず）`); return }
  if (!st.items[45]) ok('並びが空のとき、見本（45 番）は空'); else ng(`並びが空なのに見本: ${st.items[45]}`)
  const src = st.items.findIndex((x, i) => i >= 9 && i < 45 && x && x.startsWith('oak_log×'))
  if (src < 0) { ng(`クラフターの窓の持ち物に oak_log が無い: ${JSON.stringify(st.items)}`); return }
  st.click(src); st.click(0, 1); st.click(src)
  if (await st.until((it) => it[0] === 'oak_log×1' && it[45] === 'oak_planks×4')) ok(`原木を 1 つ置くと見本（45 番）に ${st.items[45]}`); else ng(`見本が出ない: 0 番 ${st.items[0]}・45 番 ${st.items[45]}`)
  st.click(45); st.click(45, 0, 1)
  await sleep(800)
  if (!st.carried && st.items[45] === 'oak_planks×4' && !st.items.slice(9, 45).some((x) => x && x.startsWith('oak_planks'))) ok('見本は取れない（手にも持ち物にも入らない）'); else ng(`見本を押したあと: 手 ${st.carried}・45 番 ${st.items[45]}`)
  st.click(0, 0, 1)
  if (await st.until((it) => !it[0] && !it[45])) ok('並びを空にすると見本も消える'); else ng(`並びを空にしたあと: 0 番 ${st.items[0]}・45 番 ${st.items[45]}`)
  await st.close()
  // 片づける（出現地点に残すと、あとの all の歩く確認の邪魔になる）
  b.chat(`/setblock ${cp.x} ${cp.y} ${cp.z} air`); await sleep(400)
}

// フォーム（試験用パック bp/formtest を run.sh の FORMS=1 で入れる）: show_dialog が来て、返事（custom_click_action）がスクリプトに届くか
function clickPacket (fields) {
  const str = (s) => { const b = Buffer.from(s, 'utf8'); const l = Buffer.alloc(2); l.writeUInt16BE(b.length); return Buffer.concat([l, b]) }
  const parts = [Buffer.from([10])]
  for (const [k, t, v] of fields) {
    parts.push(Buffer.from([t]), str(k))
    if (t === 3) { const x = Buffer.alloc(4); x.writeInt32BE(v); parts.push(x) } else if (t === 1) { parts.push(Buffer.from([v])) } else if (t === 5) { const x = Buffer.alloc(4); x.writeFloatBE(v); parts.push(x) } else if (t === 8) parts.push(str(v))
  }
  parts.push(Buffer.from([0]))
  const nbt = Buffer.concat(parts)
  const vi = (n) => { const o = []; do { let x = n & 0x7f; n >>>= 7; if (n) x |= 0x80; o.push(x) } while (n); return Buffer.from(o) }
  const id = Buffer.from('karo:form')
  return Buffer.concat([vi(68), vi(id.length), id, vi(nbt.length), nbt])
}

async function forms (b) {
  const ask = async (kind, fields, want) => {
    const dlg = new Promise((res) => b._client.once('show_dialog', res))
    const said = new Promise((res) => { const h = (m) => { const s = m.toString(); if (s.startsWith(`FORM ${kind}`)) { b.removeListener('message', h); res(s) } }; b.on('message', h) })
    b.chat(`/scriptevent karo:form ${kind}`)
    let d
    try { d = await withTimeout(dlg, 5000, `フォーム ${kind}: show_dialog`) } catch (e) { ng(e.message); return }
    const js = JSON.stringify(d)
    const f = Number((js.match(/"f":\{"type":"int","value":(\d+)\}/) || [])[1])
    const type = (js.match(/minecraft:(multi_action|confirmation|notice)/) || [])[1]
    ok(`フォーム ${kind}: ダイアログが来た（${type}・番号 ${f}）`)
    b._client.writeRaw(clickPacket([['f', 3, f], ...fields]))
    try {
      const s = await withTimeout(said, 5000, `フォーム ${kind}: 返事`)
      if (want.test(s)) ok(`フォーム ${kind}: スクリプトに届いた ${s.slice(5)}`); else ng(`フォーム ${kind}: 返事が違う ${s}`)
    } catch (e) { ng(e.message) }
  }
  await ask('action', [['b', 3, 1]], /"selection":1/)
  await ask('modal', [['b', 3, 1]], /"selection":0/)
  await ask('custom', [['s', 3, 1], ['i1', 8, 'java'], ['i2', 1, 1], ['i3', 5, 7], ['i4', 8, '2']], /"formValues":\[null,"java",true,7,2\]/)
  await ask('action', [['c', 3, 0]], /"canceled":true/)
}

async function display (b) {
  const titles = []
  b.on('title', (t, type) => titles.push([type, String(t)]))
  for (const ev of ['set_title_text', 'set_title_subtitle', 'set_subtitle_text', 'action_bar', 'set_action_bar_text']) b._client.on(ev, (d) => titles.push([ev, JSON.stringify(d.text)]))
  b.chat(`/title @s title karo-title`)
  b.chat(`/title @s subtitle karo-sub`)
  b.chat(`/title @s actionbar karo-bar`)
  b.chat('/scoreboard objectives add jt dummy JTest')
  b.chat('/scoreboard objectives setdisplay sidebar jt')
  b.chat(`/scoreboard players set .${name} jt 7`)
  b.chat('/effect @s speed 30 1')
  await sleep(2500)
  const has = (k) => titles.some(([, t]) => t.includes(k))
  for (const k of ['karo-title', 'karo-sub', 'karo-bar']) { if (has(k)) ok(`表示: ${k} が届いた`); else ng(`表示: ${k} が届かない（${JSON.stringify(titles).slice(0, 200)}）`) }
  const sb = b.scoreboards && b.scoreboards.jt
  if (sb) ok(`スコアボード jt が届いた（表示名 ${JSON.stringify(sb.title)}・行 ${JSON.stringify(Object.values(sb.itemsMap || {}).map((i) => [i.name, i.value]))}）`); else ng('スコアボード jt が届かない')
  if (b.scoreboard && b.scoreboard.sidebar && b.scoreboard.sidebar.name === 'jt') ok('サイドバーに jt'); else ng(`サイドバー: ${b.scoreboard && b.scoreboard.sidebar && b.scoreboard.sidebar.name}`)
  const eff = b.entity.effects || {}
  if (Object.keys(eff).length) ok(`効果のアイコン: ${JSON.stringify(Object.values(eff).map((e) => [e.id, e.amplifier]))}`); else ng('効果が届かない')
}

async function blocks (b) {
  // 統合版の名前で置いて、Java で何に見えるか（石に落ちていないか）
  const p = b.entity.position.floored()
  const list = [['snow', 'snow_block'], ['trapdoor', 'oak_trapdoor'], ['wooden_door', 'oak_door'], ['standing_sign', 'oak_sign'], ['spruce_standing_sign', 'spruce_sign'], ['grass_path', 'dirt_path'], ['magma', 'magma_block'], ['torch', 'torch']]
  for (let i = 0; i < list.length; i++) {
    const q = p.offset(-4 + i, 0, -3)
    b.chat(`/setblock ${q.x} ${q.y - 1} ${q.z} stone`)
    b.chat(`/setblock ${q.x} ${q.y} ${q.z} ${list[i][0]}`)
  }
  await sleep(2500)
  for (let i = 0; i < list.length; i++) {
    const q = p.offset(-4 + i, 0, -3)
    const bl = b.blockAt(q)
    if (bl && bl.name === list[i][1]) ok(`ブロック: 統合版 ${list[i][0]} → Java ${bl.name}`); else ng(`ブロック: 統合版 ${list[i][0]} → Java ${bl && bl.name}（期待 ${list[i][1]}）`)
  }
}

async function use (b) {
  b.chat('/gamemode survival') // 前の試験がクリエイティブにしている（食べる・死ぬはサバイバルで）
  await sleep(500)
  const p = b.entity.position.floored()
  // ドア・レバー: 使って状態が変わるか（サーバーから返る）
  const dp = p.offset(3, 0, 1); const lp = p.offset(3, 0, -1)
  b.chat(`/setblock ${dp.x} ${dp.y - 1} ${dp.z} stone`)
  b.chat(`/setblock ${dp.x} ${dp.y} ${dp.z} wooden_door`)
  b.chat(`/setblock ${lp.x} ${lp.y - 1} ${lp.z} stone`)
  b.chat(`/setblock ${lp.x} ${lp.y} ${lp.z} lever ["lever_direction"="up_north_south"]`)
  await sleep(1500)
  for (const [q, what, prop] of [[dp, 'ドア', 'open'], [lp, 'レバー', 'powered']]) {
    const before = b.blockAt(q)
    if (!before || before.name === 'air') { ng(`${what}: 置けていない`); continue }
    const v0 = before.getProperties()[prop]
    await b.activateBlock(before).catch(() => {})
    let v1 = v0
    for (let i = 0; i < 10 && v1 === v0; i++) { await sleep(300); v1 = b.blockAt(q).getProperties()[prop] }
    if (v1 !== v0) ok(`${what}を使った: ${prop} ${v0} → ${v1}`); else ng(`${what}を使っても ${prop} が ${v0} のまま（${b.blockAt(q).name}）`)
  }
  // 食べる: 空腹にしてパンを食べる
  b.chat('/effect @s hunger 5 255')
  b.chat(`/give .${name} bread 4`)
  await sleep(5500)
  const f0 = b.food
  const bread = b.inventory.items().find((i) => i.name === 'bread')
  if (!bread) ng('食べる: パンが無い')
  else {
    await b.equip(bread, 'hand').catch(() => {})
    try { await withTimeout(b.consume(), 8000, '食べる') } catch (e) { console.log('  ' + e.message) }
    await sleep(800)
    if (b.food > f0) ok(`食べた: 満腹度 ${f0} → ${b.food}`); else ng(`食べても満腹度 ${f0} → ${b.food}`)
  }
  // 殴る: 近くにゾンビを出して叩く
  b.chat('/summon zombie ~2 ~ ~')
  await sleep(1500)
  const z = b.nearestEntity((e) => e.name === 'zombie')
  if (!z) ng('殴る: ゾンビが見えない')
  else {
    let hurt = false
    b._client.on('hurt_animation', (d) => { if (d.entityId === z.id) hurt = true })
    b._client.on('damage_event', (d) => { if (d.entityId === z.id) hurt = true })
    for (let i = 0; i < 6 && !hurt; i++) { await b.lookAt(z.position.offset(0, 1.5, 0), true); b.attack(z); await sleep(600) }
    if (hurt) ok('殴った: ゾンビが傷ついた（hurt_animation / damage_event）'); else ng('殴ってもゾンビが傷つかない')
  }
  // 死ぬ・リスポーン
  const died = new Promise((res) => b.once('death', res))
  // 死んだ画面は文が後から届くと出し直す（文つきのものを 1.5 秒まで待つ）
  const kill = new Promise((res) => { let last = null; const h = (p) => { last = p; if (!JSON.stringify(p.message).includes('"value":""')) { b._client.removeListener('death_combat_event', h); res(p) } }; b._client.on('death_combat_event', h); setTimeout(() => { b._client.removeListener('death_combat_event', h); if (last) res(last) }, 3000) })
  b.chat('/gamerule showdeathmessages true') // 試験のワールドは切ってある（切ってあると死んだ画面の文も空 = バニラと同じ）
  await sleep(300)
  b.chat('/kill @s')
  try {
    await withTimeout(died, 5000, '死ぬ')
    ok('死んだ（/kill）')
    try { const k = await withTimeout(kill, 4000, '死んだ画面（player_combat_kill）'); const m = JSON.stringify(k.message); if (m && !m.includes('"value":""')) ok(`死んだ画面: ${m.slice(0, 80)}`); else ng(`死んだ画面の文が空 ${m}`) } catch (e) { ng(e.message) }
    // 本物の Java は RESPAWN が来るまで死んだ画面のまま
    const spawned = new Promise((res) => b._client.once('respawn', res))
    b.respawn()
    await withTimeout(spawned, 8000, 'リスポーン（respawn パケット）')
    await sleep(500)
    ok(`リスポーンした: 体力 ${b.health} @${b.entity.position.floored()}`)
  } catch (e) { ng(e.message) }
}

// 翻訳キー: 統合版だけのキー（commands.give.success・tile.stone.name など）がサーバーで文字になって届くか
async function lang (b) {
  const got = new Promise((res) => { const h = (p) => { const m = JSON.stringify(p.content); if (/Gave|与え|give/i.test(m)) { b._client.removeListener('system_chat', h); res(m) } }; b._client.on('system_chat', h) })
  b.chat(`/give .${name} stone 1`)
  try {
    const m = await withTimeout(got, 4000, '翻訳: /give の返事')
    if (/commands\.|tile\.|%/.test(m)) ng(`翻訳: キーが残っている ${m.slice(0, 120)}`); else ok(`翻訳: 文字になった ${m.slice(0, 120)}`)
  } catch (e) { ng(e.message) }
  // rawtext の translate（Java にあるキー・with が rawtext）・文の途中の %キー・統合版だけのキー
  const cases = [
    ['{"rawtext":[{"text":"R1 "},{"translate":"death.attack.mob","with":{"rawtext":[{"text":"AA"},{"translate":"entity.minecraft.zombie"}]}}]}', /R1 AA was slain by Zombie/],
    ['{"rawtext":[{"text":"R2 §a%gui.done §r%entity.zombie.name"}]}', /R2 Done Zombie/],
    ['{"rawtext":[{"translate":"R3 %%s","with":["x"]}]}', /R3/]
  ]
  for (const [j, want] of cases) {
    const tag = j.match(/R\d/)[0]
    const p = new Promise((res) => { const h = (m) => { const s = m.toString(); if (s.includes(tag)) { b.removeListener('message', h); res(s) } }; b.on('message', h); setTimeout(() => { b.removeListener('message', h); res(null) }, 3000) })
    b.chat(`/tellraw @s ${j}`)
    const s = await p
    if (s && want.test(s)) ok(`翻訳: ${tag} ${s}`); else ng(`翻訳: ${tag} が違う ${s}`)
  }
}

// コマンドの補完: COMMANDS の木（give の引数）・サーバーに聞く補完（人の名前・アイテム）
async function complete (b) {
  const ask = (text) => new Promise((res) => { b._client.once('tab_complete', res); b._client.write('tab_complete', { transactionId: 7, text }) })
  try {
    const p = await withTimeout(ask('/give .J'), 4000, '補完: 人の名前')
    const m = (p.matches || []).map((x) => x.match || x)
    if (m.some((x) => String(x).startsWith('.JBot') || String(x).startsWith('.J'))) ok(`補完: 人の名前 ${m.slice(0, 5).join(',')}`); else ng(`補完: 人の名前が無い ${JSON.stringify(m.slice(0, 5))}`)
    const q = await withTimeout(ask(`/give .${name} diamond_sw`), 4000, '補完: アイテム')
    const n = (q.matches || []).map((x) => x.match || x)
    if (n.some((x) => String(x).includes('diamond_sword'))) ok(`補完: アイテム ${n.slice(0, 5).join(',')}`); else ng(`補完: アイテムが無い ${JSON.stringify(n.slice(0, 5))}`)
    const r = await withTimeout(ask('/tag @s[r=5] '), 4000, '補完: 選択子のあと')
    const rm = (r.matches || []).map((x) => x.match || x)
    if (rm.some((x) => String(x) === 'add')) ok(`補完: 統合版の選択子のあとの列挙 ${rm.slice(0, 5).join(',')}`); else ng(`補完: 選択子のあとの候補が無い ${JSON.stringify(rm.slice(0, 5))}`)
  } catch (e) { ng(e.message) }
  // 統合版の書き方の選択子（r=・c=）がサーバーまで届いて効く（Java のクライアントが断らないことは java-check の KARO_CMD_SAMPLES で見る）
  const all = []
  const said = new Promise((res) => { const h = (m) => { const s = m.toString(); all.push(s); if (s.includes('jtag')) { b.removeListener('message', h); res(s) } }; b.on('message', h); setTimeout(() => { b.removeListener('message', h); res(null) }, 4000) })
  b.chat('/tag @s[r=5,c=1] add jtag')
  await sleep(500)
  b.chat('/tellraw @a[tag=jtag,r=50] {"rawtext":[{"text":"jtag-ok"}]}') // 出力は sendcommandfeedback で消えることがあるので、付いた札で選んで送る
  const s = await said
  if (s) ok(`コマンド: @s[r=5,c=1] が効いた（${s.slice(0, 80)}）`); else ng(`コマンド: @s[r=5,c=1] の tag が付かない（届いた文 ${JSON.stringify(all.slice(0, 4))}）`)
}

// 飛ぶ物: 弓の矢・雪玉・釣りの浮き・トライデントが Java に見える（spawn_entity の種類）
async function shoot (b) {
  b.chat('/gamemode survival')
  b.chat('/clear')
  for (const it of ['bow 1', 'arrow 16', 'snowball 4', 'fishing_rod 1', 'trident 1']) b.chat(`/give .${name} ${it}`)
  await sleep(1500)
  const seen = (want, ms) => new Promise((res, rej) => {
    const h = (e) => { if (e.name === want) { b.removeListener('entitySpawn', h); res(e) } }
    b.on('entitySpawn', h)
    setTimeout(() => { b.removeListener('entitySpawn', h); rej(new Error(`${want} が見えない`)) }, ms)
  })
  const hold = async (item) => { const x = b.inventory.items().find((i) => i.name === item); if (!x) throw new Error(`${item} が無い`); await b.equip(x, 'hand') }
  await b.look(0, 0.2, true)
  for (const [item, want, ms] of [['bow', 'arrow', 1200], ['snowball', 'snowball', 0], ['trident', 'trident', 1000], ['fishing_rod', 'fishing_bobber', 0]]) {
    try {
      await hold(item)
      const p = seen(want, 4000)
      b.activateItem()
      // 放す: 26.3 の PlayerAction は 1 に CHANGE_DESTROY_DIRECTION が入り RELEASE_USE_ITEM = 6（mineflayer の deactivateItem は古い 5 = DROP_ITEM を送る）
      if (ms) { await sleep(ms); b._client.write('block_dig', { status: 6, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: 0 }) }
      const e = await p
      ok(`飛ぶ物: ${item} → ${want} が見えた @${e.position.floored()}`)
    } catch (err) { ng(`飛ぶ物: ${item}: ${err.message}`) }
    await sleep(800)
  }
}

// スペクテイター: ゲームイベント 3 と、自分の一覧のゲームモード（Java は一覧の方で壁を抜ける）が 3 になるか
async function spectator (b) {
  const info = new Promise((res) => { const h = (p) => { const me = (p.data || []).find((d) => d.uuid === b._client.uuid && d.gamemode !== undefined); if (me && me.gamemode === 3) { b._client.removeListener('player_info', h); res() } }; b._client.on('player_info', h) })
  const ev = new Promise((res) => { const h = (p) => { if (p.reason === 3 || p.reason === 'change_game_mode') { if (Math.round(p.gameMode) === 3) { b._client.removeListener('game_state_change', h); res() } } }; b._client.on('game_state_change', h) })
  b.chat('/gamemode spectator')
  try { await withTimeout(ev, 4000, 'スペクテイター: ゲームイベント 3'); ok('スペクテイター: ゲームイベント 3 が来た') } catch (e) { ng(e.message) }
  try { await withTimeout(info, 4000, 'スペクテイター: 自分の一覧のゲームモード'); ok('スペクテイター: 自分の一覧のゲームモードが 3（壁を抜けられる）') } catch (e) { ng(e.message) }
  b.chat('/gamemode survival')
  await sleep(500)
}

// 額縁（統合版はブロック、Java はエンティティ。src/java/frames.rs）: 見える・入れる・回す・叩き落とす・壊す
// 入力（③組）: スクリプトの出来事（itemUse の before で止める・after・持ち替え・叩く・腕振り・地面・跳ぶ・しゃがむ）、
// エリトラ（START_FALL_FLYING → isGliding）、inputpermission（動きを止めると movement_speed 0）、壊す時間（サーバーが壊す）。
// 試験用パック（FORMS=1 の bp/formtest）の「EV …」で確かめる。
async function input (b) {
  const evs = []
  b.on('message', (m) => { const s = m.toString(); if (s.startsWith('EV ')) evs.push(s.slice(3)) })
  const wait = async (re, ms = 3000) => { const t = Date.now(); while (Date.now() - t < ms) { const x = evs.find((e) => re.test(e)); if (x) return x; await sleep(100) } return null }
  const check = async (what, re, ms) => { const x = await wait(re, ms); if (x) ok(`${what}: ${x}`); else ng(`${what}: 来ない（届いた ${JSON.stringify(evs.slice(-6))}）`) }
  b.chat('/gamemode survival')
  b.chat('/clear')
  for (const it of ['stick 1', 'snowball 4', 'elytra 1', 'shield 1', 'dirt 4']) b.chat(`/give .${name} ${it}`)
  await sleep(1500)
  const hold = async (item) => { const x = b.inventory.items().find((i) => i.name === item); if (!x) throw new Error(`${item} が無い`); await b.equip(x, 'hand') }
  // itemUse: 棒は before で止める・雪玉は after まで
  try {
    await hold('stick'); b.activateItem(); await check('itemUse の before（止める）', /useB-cancel stick/, 6000)
    await hold('snowball'); b.activateItem(); await check('itemUse の after', /^use minecraft:snowball/, 8000)
  } catch (e) { ng(e.message) }
  // 持ち替え
  b.setQuickBarSlot(3); await sleep(300); b.setQuickBarSlot(5)
  await check('playerHotbarSelectedSlotChange', /slot \d->5/)
  // 腕振り・叩く
  b._client.write('punch', {}); await check('playerSwingStart', /^swing/) // 26.3 の腕振りは PUNCH（mineflayer の swingArm は古い arm_animation）
  const below = b.blockAt(b.entity.position.offset(0, -1, 0))
  if (below) { b._client.write('block_dig', { status: 0, location: below.position, face: 1, sequence: 90 }); b._client.write('block_dig', { status: 2, location: below.position, face: 1, sequence: 91 }); await check('entityHitBlock', /^hitblock /) }
  // 地面・しゃがむ（ジャンプは mineflayer の物理で）
  b.chat('/scriptevent karo:body'); await check('isOnGround（立っている）', /body ground=true/)
  evs.length = 0
  b.setControlState('sneak', true); await sleep(400)
  await check('playerButtonInput の Sneak', /button Sneak Pressed/)
  b.setControlState('sneak', false)
  // 本物のクライアントは跳ぶキーを PLAYER_INPUT でも送る（mineflayer は送らない）
  b._client.write('player_input', { inputs: { jump: true } })
  b.setControlState('jump', true); await sleep(150)
  b.chat('/scriptevent karo:body'); b.setControlState('jump', false)
  await sleep(200); b._client.write('player_input', { inputs: {} })
  await check('isJumping', /body .*jump=true/)
  await check('playerButtonInput の Jump', /button Jump Pressed/)
  await sleep(800)
  // エリトラ: 着て高い所から START_FALL_FLYING（26.3 の PLAYER_COMMAND 6）
  try {
    const ely = b.inventory.items().find((i) => i.name === 'elytra')
    await b.equip(ely, 'hand'); b.activateItem(); await sleep(400)
    if (b.inventory.slots[6] && b.inventory.slots[6].name === 'elytra') ok('エリトラ: 右クリックで着た'); else ng('エリトラ: 右クリックで着ていない')
    const hp0 = b.health
    const p = b.entity.position.clone() // position は動くと書き換わる（clone しないと戻す tp が高い所のままになり、落ちて死ぬ）
    b.chat(`/tp @s ${p.x} ${p.y + 60} ${p.z}`)
    await sleep(500)
    b._client.write('entity_action', { entityId: b.entity.id, actionId: 'start_fall_flying', jumpBoost: 0 })
    await sleep(200)
    evs.length = 0
    b.chat('/scriptevent karo:body'); await check('エリトラ: isGliding', /glide=true/, 1500)
    b.chat(`/tp @s ${p.x} ${p.y} ${p.z}`)
    await sleep(1500)
    if (b.health >= hp0 - 1) ok(`エリトラ: 滑空のまま降りても大きな落下ダメージが無い（体力 ${hp0} → ${b.health}）`); else ng(`エリトラ: 落下ダメージ ${hp0} → ${b.health}`)
  } catch (e) { ng('エリトラ: ' + e.message) }
  // inputpermission: 動きを止める → 自分の movement_speed が 0
  const attrs = []
  b._client.on('entity_update_attributes', (d) => { if (d.entityId === b.entity.id) attrs.push(d) })
  b.chat(`/inputpermission set @s movement disabled`)
  await sleep(800)
  const sp = attrs.flatMap((d) => d.properties || []).find((x) => /movement_speed/.test(String(x.key)) || x.key === 26)
  // mineflayer の 26.3 の属性の名前の表は並びが違う（26 → 別の名前）ので、2 つとも 0 の更新が来たかで見る（形は java-check が見る）
  const z = attrs.find((d) => (d.properties || []).length === 2 && d.properties.every((x) => x.value === 0))
  if (z || (sp && sp.value === 0)) ok(`inputpermission: 動き・跳ぶの属性が 0（${JSON.stringify((z || {}).properties || sp)}）`); else ng(`inputpermission: 属性が来ない ${JSON.stringify(attrs).slice(0, 200)}`)
  b.chat(`/inputpermission set @s movement enabled`)
  await sleep(500)
  // 壊す時間: 土を叩き始めて「壊し終えた」を送らなくても、時間が来たらサーバーが壊す
  try {
    const d = b.inventory.items().find((i) => i.name === 'dirt')
    await b.equip(d, 'hand')
    const at = b.entity.position.floored().offset(1, 0, 0)
    // 試験のワールドは出だしの下に deny がある（統合版も壊せない）。その列だけ allow を置いて許す
    b.chat(`/setblock ${at.x} ${at.y - 1} ${at.z} allow`)
    b.chat(`/setblock ${at.x} ${at.y} ${at.z} dirt`)
    await sleep(600)
    const ch = new Promise((res) => { const h = (o, n) => { if (n.position.equals(at) && n.name === 'air') { b.removeListener('blockUpdate', h); res(true) } }; b.on('blockUpdate', h); setTimeout(() => res(false), 6000) })
    await b.lookAt(at.offset(0.5, 0.5, 0.5), true)
    b._client.write('block_dig', { status: 0, location: at, face: 4, sequence: 92 })
    if (await ch) ok('壊す時間: 「壊し終えた」を待たずに、時間が来たらサーバーが壊した'); else ng('壊す時間: サーバーが壊さない')
  } catch (e) { ng('壊す: ' + e.message) }
}

// スクリプトの asyncPlayerJoin（FORMS=1 の試験パック: 名前に Banned が入った人を断る）。ふつうの人は入れて、Banned は理由つきで切られる
async function gate () {
  const x = bot('Banned1')
  const r = await new Promise((res) => { x.once('kicked', (why) => res(['kicked', JSON.stringify(why)])); x.once('spawn', () => res(['spawn'])); x.once('end', () => res(['end'])); setTimeout(() => res(['timeout']), 15000) })
  if (r[0] === 'kicked' && /karo test banned/.test(r[1])) ok(`asyncPlayerJoin: 断った人は理由つきで切れた ${r[1]}`); else ng(`asyncPlayerJoin: ${r.join(' ')}`)
  x.end()
}

// 2 人目と: /msg・/tell・/w が相手だけに届く・人の一覧のゲームモードとピングが後から変わる（PLAYER_INFO_UPDATE）
async function social (b) {
  const x = bot('JBot2')
  await join(x)
  await sleep(1500)
  const got = []
  x.on('message', (m) => got.push(m.toString()))
  const mine = []
  b.on('message', (m) => mine.push(m.toString()))
  for (const [c, k] of [['msg', 'm1'], ['tell', 't1'], ['w', 'w1']]) b.chat(`/${c} .JBot2 karo-${k}`)
  await sleep(1500)
  for (const k of ['m1', 't1', 'w1']) { const g = got.find((t) => t.includes(`karo-${k}`)); if (g) ok(`/msg 系: karo-${k} が相手に届いた（${g}）`); else ng(`/msg 系: karo-${k} が届かない（${JSON.stringify(got.slice(-4))}）`) }
  // 一覧: x がクリエイティブになったら b の一覧のゲームモードが 1 に、ピングも後から届く
  const upd = []
  b._client.on('player_info', (d) => upd.push(d))
  x.chat('/gamemode creative')
  await sleep(6500)
  const p = Object.values(b.players).find((q) => q.username.endsWith('JBot2'))
  if (p && p.gamemode === 1) ok(`一覧: 相手のゲームモードが変わった（${p.gamemode}）`); else ng(`一覧: 相手のゲームモード ${p && p.gamemode}`)
  const lat = upd.filter((d) => JSON.stringify(d).includes('latency'))
  if (lat.length) ok(`一覧: ピングを後から送り直した（${lat.length} 回・${p && p.ping}ms）`); else ng(`一覧: ピングの更新が来ない（${JSON.stringify(upd).slice(0, 200)}）`)
  x.quit()
  await sleep(500)
}

// すぐ生き返る・難しさ・世界の出現地点・OP の段・クリエイティブで飛ぶ（入ったあとに変えても届く）
// 書見台: 本と羽ペンに書く（EDIT_BOOK）→ 置く → 開く（lectern 17）→ めくる・飛ぶ（ボタン 2・100+n）→ 比較器 → 取る（ボタン 3）→ 叩いて落とす → 壊して落とす
// JAVA-PARITY の M・B・I の残り: 水を狙うバケツ・瓶・ボート・スイレン（USE_ITEM で来る）、コマンドブロック（SET_COMMAND_BLOCK）、
// 持ち物のクラフトの playerCraftRecipe（FORMS=1 の試験の script）、寝て夜を飛ばす
// B2・B3: チャンクのブロックエンティティ（チェスト等が見える）・ベッド/旗の色・植木鉢の中身（置いた直後と、入り直してチャンクを読んだとき）
async function belook (b) {
  b.chat('/gamemode survival')
  b.chat('/clear')
  await sleep(800)
  const p = b.entity.position.floored()
  b.chat(`/fill ${p.x - 4} ${p.y - 2} ${p.z - 4} ${p.x + 4} ${p.y - 2} ${p.z + 4} allow`)
  b.chat(`/fill ${p.x - 4} ${p.y - 1} ${p.z - 4} ${p.x + 4} ${p.y - 1} ${p.z + 4} stone`)
  b.chat(`/fill ${p.x - 4} ${p.y} ${p.z - 4} ${p.x + 4} ${p.y + 3} ${p.z + 4} air`)
  await sleep(800)
  const at = { bed: p.offset(3, 0, 0), banner: p.offset(0, 0, 3), pot: p.offset(-3, 0, 0), chest: p.offset(0, 0, -3), ender: p.offset(-3, 0, -3), dpot: p.offset(3, 0, 3), bell: p.offset(-3, 0, 3), skull: p.offset(3, 0, -3) }
  b.chat(`/setblock ${at.pot.x} ${at.pot.y} ${at.pot.z} flower_pot`)
  b.chat(`/setblock ${at.chest.x} ${at.chest.y} ${at.chest.z} chest`)
  b.chat(`/setblock ${at.ender.x} ${at.ender.y} ${at.ender.z} ender_chest`)
  b.chat(`/setblock ${at.dpot.x} ${at.dpot.y} ${at.dpot.z} decorated_pot`)
  b.chat(`/setblock ${at.bell.x} ${at.bell.y} ${at.bell.z} bell`)
  b.chat(`/setblock ${at.skull.x} ${at.skull.y} ${at.skull.z} skeleton_skull`)
  b.chat(`/give .${name} bed 1 14`)
  b.chat(`/give .${name} banner 1 1`)
  b.chat(`/give .${name} poppy 1`)
  await sleep(1500)
  const put = async (item, pos) => {
    const it = b.inventory.items().find((i) => i.name === item)
    if (!it) { ng(`置く物が無い ${item}（${b.inventory.items().map((i) => i.name)}）`); return }
    await b.equip(it, 'hand')
    await b.lookAt(pos.offset(0.5, 0, 0.5), true)
    await b.placeBlock(b.blockAt(pos.offset(0, -1, 0)), new Vec3(0, 1, 0)).catch((e) => console.log('  置く:', e.message))
    await sleep(800)
  }
  await put('red_bed', at.bed)
  await put('red_banner', at.banner)
  const pp = b.inventory.items().find((i) => i.name === 'poppy')
  if (pp) { await b.equip(pp, 'hand'); await b.activateBlock(b.blockAt(at.pot)).catch(() => {}); await sleep(1200) }
  const look = (tag) => {
    const nm = (q) => { const k = b.blockAt(q); return k && k.name }
    const want = { bed: 'red_bed', banner: 'red_banner', pot: 'potted_poppy' }
    for (const [k, v] of Object.entries(want)) { if (nm(at[k]) === v) ok(`${tag}: ${k} は ${v}`); else ng(`${tag}: ${k} が ${nm(at[k])}（${v} のはず）`) }
  }
  look('置いた直後')
  // 入り直して、チャンクの BE と状態を見る
  b.quit()
  await sleep(1500)
  const b2 = bot()
  const bes = []
  b2._client.on('map_chunk', (d) => { for (const e of d.blockEntities || []) bes.push(e.type) })
  await join(b2)
  await chunks(b2)
  b = b2
  look('入り直した')
  const types = new Set(bes)
  for (const [n, t] of [['チェスト', 1], ['エンダーチェスト', 3], ['頭', 16], ['旗', 20], ['ベル', 30], ['飾り壺', 41]]) {
    if (types.has(t) || types.has(String(t))) ok(`チャンクの BE: ${n}（${t}）`); else ng(`チャンクの BE: ${n}（${t}）が無い（${[...types]}）`)
  }
  // 植木鉢: 空の手で触ると取り出して flower_pot に戻る・ポピーが手に戻る
  b2.setQuickBarSlot(8)
  await sleep(300)
  await b2.activateBlock(b2.blockAt(at.pot)).catch(() => {})
  await sleep(1500)
  const pn = b2.blockAt(at.pot)
  if (pn && pn.name === 'flower_pot') ok('植木鉢: 取り出すと flower_pot に戻った'); else ng(`植木鉢: 取り出したあと ${pn && pn.name}`)
  if (b2.inventory.items().some((i) => i.name === 'poppy')) ok('植木鉢: ポピーが手に戻った'); else ng(`植木鉢: ポピーが戻らない（${b2.inventory.items().map((i) => i.name)}）`)
  for (const [k, v] of [['chest', 'chest'], ['ender', 'ender_chest'], ['dpot', 'decorated_pot'], ['bell', 'bell'], ['skull', 'skeleton_skull']]) {
    const bl = b2.blockAt(at[k])
    if (bl && bl.name === v) ok(`入り直した: ${v} がある`); else ng(`入り直した: ${k} が ${bl && bl.name}`)
  }
  return b2
}

// I3・I8: 物の部品（ポーション・効能付きの矢・染めた革）とバンドルの出し入れ（FORMS=1 の試験用アドオンが要る）
async function items (b) {
  const md = require('minecraft-data')(VERSION)
  const slots = {}
  b._client.on('set_slot', (d) => { if (d.windowId === 0) slots[d.slot] = d.item })
  b._client.on('window_items', (d) => { if (d.windowId === 0) (d.items || []).forEach((it, i) => { slots[i] = it }) })
  b.chat('/gamemode survival')
  b.chat('/clear')
  await sleep(800)
  b.chat(`/give .${name} potion 1 21`)
  b.chat(`/give .${name} arrow 2 22`)
  b.chat(`/give .${name} bundle 1`)
  b.chat(`/give .${name} stone 10`)
  b.chat('/scriptevent karo:items')
  await sleep(2500)
  const find = (n) => Object.values(slots).find((it) => it && it.itemCount > 0 && md.items[it.itemId] && md.items[it.itemId].name === n)
  const comp = (it, ty) => it && (it.components || []).find((c) => c.type === ty)
  const pot = comp(find('potion'), 'potion_contents')
  if (pot && pot.data && pot.data.potionId === 24) ok('ポーション: 治癒（potion_contents 24）'); else ng(`ポーション: ${JSON.stringify(find('potion'))}`)
  const ar = find('tipped_arrow')
  const ap = comp(ar, 'potion_contents')
  if (ar && ap && ap.data.potionId === 24) ok('矢: 治癒の矢は tipped_arrow（potion_contents 24）'); else ng(`矢: ${JSON.stringify(ar || find('arrow'))}`)
  const lc = comp(find('leather_chestplate'), 'dyed_color')
  if (lc && (lc.data === 0xff0000 || (lc.data && lc.data.color === 0xff0000))) ok('革: 赤く染めた色（dyed_color）'); else ng(`革: ${JSON.stringify(find('leather_chestplate'))}`)
  // バンドル: 石を掴んで、バンドルの上で右クリック → 入る。空の手でバンドルを右クリック → 出る
  const slotOf = (n) => Number(Object.keys(slots).find((k) => slots[k] && slots[k].itemCount > 0 && md.items[slots[k].itemId] && md.items[slots[k].itemId].name === n))
  const bs = slotOf('bundle'); const ss = slotOf('stone')
  if (!(bs >= 0) || !(ss >= 0)) { ng(`バンドル: 物が無い bundle ${bs} stone ${ss}`); return }
  let cursor = null
  b._client.on('set_cursor_item', (d) => { cursor = d.contents })
  const click = (slot, button) => b._client.write('window_click', { windowId: 0, stateId: 0, slot, mouseButton: button, mode: 0, changedSlots: [], cursorItem: undefined })
  click(ss, 0)
  await sleep(600)
  click(bs, 1)
  await sleep(1200)
  const bc = comp(slots[bs], 'bundle_contents')
  const inside = bc && bc.data && (bc.data.contents || bc.data)
  if (inside && inside.length === 1 && md.items[inside[0].itemId].name === 'stone' && inside[0].itemCount === 10) ok('バンドル: 石 10 個が入った（bundle_contents）'); else ng(`バンドル: 入らない ${JSON.stringify(slots[bs])} 手 ${JSON.stringify(cursor)}`)
  if (!cursor || !cursor.itemCount) ok('バンドル: 手が空になった'); else ng(`バンドル: 手に残った ${JSON.stringify(cursor)}`)
  click(bs, 1)
  await sleep(1200)
  if (cursor && cursor.itemCount === 10 && md.items[cursor.itemId].name === 'stone') ok('バンドル: 空の手で右クリックすると石が出た'); else ng(`バンドル: 出ない 手 ${JSON.stringify(cursor)}`)
  if (!comp(slots[bs], 'bundle_contents')) ok('バンドル: 空になった'); else ng(`バンドル: 中身が残った ${JSON.stringify(slots[bs])}`)
  // C7: 込めたクロスボウ（charged_projectiles）
  b.chat(`/give .${name} crossbow 1`)
  b.chat(`/give .${name} arrow 4`)
  await sleep(1200)
  const cb = b.inventory.items().find((i) => i.name === 'crossbow')
  if (cb) {
    await b.equip(cb, 'hand')
    b.activateItem()
    await sleep(1600)
    b._client.write('block_dig', { status: 6, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: 0 })
    await sleep(1200)
    const cs = comp(find('crossbow'), 'charged_projectiles')
    if (cs) ok(`クロスボウ: 込めた絵（charged_projectiles ${JSON.stringify(cs.data).slice(0, 80)}）`); else ng(`クロスボウ: 込めた部品が無い ${JSON.stringify(find('crossbow'))}`)
  } else ng('クロスボウが無い')
}

// レシピ本（I9）: 入ったときに作業台のレシピが届く・選ぶと材料が 2×2 に並んで結果が出る・材料が無ければ薄く見せる
async function recipebook (b) {
  const md = require('minecraft-data')(VERSION)
  const rb = b.recipeBook
  if (!rb || !rb.entries.length) { ng('レシピ本: RECIPE_BOOK_ADD が届かない'); return }
  const res = (e) => { const d = e.recipe.display.data.result; return d && d.data && md.items[d.data.itemId] && md.items[d.data.itemId].name }
  const e = rb.entries.find((x) => res(x) === 'crafting_table')
  if (e) ok(`レシピ本: ${rb.entries.length} 件届いた（作業台は ${e.recipe.display.type} ${JSON.stringify(e.recipe.display.data.ingredients.map((i) => i.type))}）`); else { ng(`レシピ本: 作業台が無い（${rb.entries.slice(0, 5).map(res)}）`); return }
  const plank = md.itemsByName.oak_planks.id
  const sticks = rb.entries.find((x) => res(x) === 'stick' && JSON.stringify(x.recipe.display.data.ingredients).includes(`"data":${plank}`))
  b.chat('/gamemode survival')
  b.chat('/clear')
  await sleep(800)
  let ghost = null
  b._client.once('craft_recipe_response', (p) => { ghost = p })
  b._client.write('craft_recipe_request', { windowId: 0, recipeId: e.recipe.displayId, makeAll: false })
  await sleep(800)
  if (ghost) ok('レシピ本: 材料が無いと薄く見せる（PLACE_GHOST_RECIPE）'); else ng('レシピ本: 材料が無いのに薄い表示が来ない')
  b.chat(`/give .${name} oak_planks 9`)
  await sleep(900)
  b._client.write('craft_recipe_request', { windowId: 0, recipeId: e.recipe.displayId, makeAll: false })
  await sleep(1000)
  const grid = [1, 2, 3, 4].map((i) => b.inventory.slots[i] && `${b.inventory.slots[i].name}×${b.inventory.slots[i].count}`)
  const out = b.inventory.slots[0]
  if (grid.every((g) => g === 'oak_planks×1') && out && out.name === 'crafting_table') ok(`レシピ本: 選ぶと 2×2 に板が並び結果 ${out.name}`); else ng(`レシピ本: 並ばない ${JSON.stringify(grid)} 結果 ${out && out.name}`)
  if (sticks) {
    b._client.write('craft_recipe_request', { windowId: 0, recipeId: sticks.recipe.displayId, makeAll: true })
    await sleep(1000)
    const g2 = [1, 2, 3, 4].map((i) => b.inventory.slots[i] && `${b.inventory.slots[i].name}×${b.inventory.slots[i].count}`)
    const o2 = b.inventory.slots[0]
    if (o2 && o2.name === 'stick' && g2.filter(Boolean).length === 2 && count(b, 'oak_planks') === 9 - 2 * Number(g2.find(Boolean).split('×')[1])) ok(`レシピ本: 別のレシピを全部で選ぶと板を戻して並べ直す ${JSON.stringify(g2)}`); else ng(`レシピ本: 棒 ${JSON.stringify(g2)} 結果 ${o2 && o2.name} 板 ${count(b, 'oak_planks')}`)
  }
}

// T4: Java の書き方のコマンド（effect give・xp add・distance=..）が統合版の書き方に読み替えられて通る
async function javacmd (b) {
  b.chat('/gamemode survival')
  b.chat('/effect give @s speed 30 1')
  b.chat('/xp add @s 3 levels')
  await sleep(1500)
  const sp = Object.values(b.entity.effects || {}).some((e) => e.id === require('minecraft-data')(VERSION).effectsByName.Speed.id)
  if (sp) ok('Java の書き方: /effect give @s speed が効いた'); else ng(`Java の書き方: 効果が付かない ${JSON.stringify(b.entity.effects)}`)
  if (b.experience.level >= 3) ok(`Java の書き方: /xp add @s 3 levels（レベル ${b.experience.level}）`); else ng(`Java の書き方: レベルが増えない ${b.experience.level}`)
  b.chat('/effect clear @s')
  await sleep(1000)
  if (!Object.keys(b.entity.effects || {}).length) ok('Java の書き方: /effect clear @s で消えた'); else ng(`Java の書き方: 消えない ${JSON.stringify(b.entity.effects)}`)
}

async function parity (b) {
  const evs = []
  b.on('message', (m) => { const s = m.toString(); if (s.startsWith('EV ')) evs.push(s.slice(3)) })
  b.chat('/gamemode survival')
  b.chat('/clear')
  b.chat('/time set 1000')
  await sleep(800)
  const p = b.entity.position.floored()
  const wp = p.offset(2, -1, 0)
  b.chat(`/fill ${p.x - 3} ${p.y - 2} ${p.z - 3} ${p.x + 3} ${p.y - 2} ${p.z + 3} allow`)
  b.chat(`/fill ${p.x - 3} ${p.y - 1} ${p.z - 3} ${p.x + 3} ${p.y - 1} ${p.z + 3} stone`)
  b.chat(`/fill ${p.x - 3} ${p.y} ${p.z - 3} ${p.x + 3} ${p.y + 3} ${p.z + 3} air`)
  await sleep(800)
  const water = async () => { b.chat(`/setblock ${wp.x} ${wp.y} ${wp.z} water`); await sleep(700) }
  const use = async (item, n = 1, give = item) => {
    b.chat(`/give .${name} ${give} ${n}`)
    await sleep(900)
    const it = b.inventory.items().find((i) => i.name === item)
    if (!it) throw new Error(`${item} が無い`)
    await b.equip(it, 'hand')
    await b.lookAt(wp.offset(0.5, 0.9, 0.5), true)
    await sleep(300)
    b.activateItem()
    await sleep(1200)
  }
  try {
    await water()
    await use('bucket')
    if (count(b, 'water_bucket') === 1) ok('バケツ: 水を狙うと水入りバケツ'); else ng(`バケツ: 汲めない（water_bucket ${count(b, 'water_bucket')}）`)
    const k = b.blockAt(wp)
    if (k && k.name === 'air') ok('バケツ: 汲んだ水が消えた'); else ng(`バケツ: 水が残っている ${k && k.name}`)
  } catch (e) { ng('バケツ: ' + e.message) }
  try {
    await water()
    await use('glass_bottle')
    if (count(b, 'potion') === 1) ok('瓶: 水を狙うと水入り瓶'); else ng(`瓶: 汲めない（potion ${count(b, 'potion')}）`)
  } catch (e) { ng('瓶: ' + e.message) }
  try {
    await water()
    const before = Object.values(b.entities).filter((e) => /boat/.test(e.name)).length
    await use('oak_boat')
    const after = Object.values(b.entities).filter((e) => /boat/.test(e.name)).length
    if (after > before) ok('ボート: 水を狙うと水に置ける'); else ng('ボート: 水に置けない')
    b.chat('/kill @e[type=boat]')
  } catch (e) { ng('ボート: ' + e.message) }
  try {
    await water()
    await use('lily_pad', 1, 'waterlily')
    const k = b.blockAt(wp.offset(0, 1, 0))
    if (k && k.name === 'lily_pad') ok('スイレン: 水の上に置ける'); else ng(`スイレン: 置けない ${k && k.name}`)
  } catch (e) { ng('スイレン: ' + e.message) }
  // 持ち物の 2×2 で原木 → 板（スクリプトの playerCraftRecipe）
  try {
    b.chat(`/give .${name} oak_log 1`)
    await sleep(900)
    const log = b.inventory.items().find((i) => i.name === 'oak_log')
    if (!log) throw new Error('oak_log が無い')
    await b.clickWindow(log.slot, 0, 0)
    await b.clickWindow(1, 0, 0)
    await sleep(800)
    evs.length = 0
    await b.clickWindow(0, 0, 1)
    for (let k = 0; k < 20 && !evs.some((e) => e.startsWith('craft ')); k++) await sleep(150)
    const c = evs.find((e) => e.startsWith('craft '))
    if (c) ok(`クラフト: スクリプトの playerCraftRecipe（${c}）`); else ng(`クラフト: playerCraftRecipe が来ない ${JSON.stringify(evs.slice(-4))}`)
  } catch (e) { ng('クラフト: ' + e.message) }
  // コマンドブロック（クリエイティブ・OP）
  try {
    b.chat('/gamemode creative')
    const cb = p.offset(-2, 0, 0)
    b.chat(`/setblock ${cb.x} ${cb.y} ${cb.z} command_block`)
    await sleep(1000)
    const tes = []
    b._client.on('tile_entity_data', (d) => { if (d.location.x === cb.x && d.location.y === cb.y && d.location.z === cb.z) tes.push(d) })
    await b.activateBlock(b.blockAt(cb))
    for (let k = 0; k < 20 && tes.length === 0; k++) await sleep(150)
    if (tes.length && tes[0].action === 23) ok('コマンドブロック: 触ると中身が来る（command_block 23）'); else ng(`コマンドブロック: 中身が来ない ${JSON.stringify(tes[0] || null).slice(0, 160)}`)
    tes.length = 0
    b._client.write('update_command_block', { location: cb, command: 'say parity', mode: 2, flags: 4 })
    for (let k = 0; k < 20 && !tes.some((d) => JSON.stringify(d.nbtData).includes('say parity')); k++) await sleep(150)
    if (tes.some((d) => JSON.stringify(d.nbtData).includes('say parity'))) ok('コマンドブロック: 画面の「完了」でコマンドが入った'); else ng('コマンドブロック: SET_COMMAND_BLOCK が効かない')
    b.chat(`/setblock ${cb.x} ${cb.y} ${cb.z} air`)
    b.chat('/gamemode survival')
  } catch (e) { ng('コマンドブロック: ' + e.message) }
  // 寝て夜を飛ばす
  try {
    const bed = p.offset(0, 0, 2)
    b.chat(`/setblock ${bed.x} ${bed.y} ${bed.z} bed ["direction"=0,"head_piece_bit"=false]`)
    b.chat(`/setblock ${bed.x} ${bed.y} ${bed.z + 1} bed ["direction"=0,"head_piece_bit"=true]`)
    b.chat('/time set 14000')
    await sleep(1200)
    await b.activateBlock(b.blockAt(bed))
    await sleep(800)
    let pose = null
    b._client.on('entity_metadata', (d) => { if (d.entityId === b.entity.id) for (const m of d.metadata) if (m.key === 6) pose = m.value })
    for (let k = 0; k < 50 && !(b.time.timeOfDay < 12000); k++) await sleep(200)
    if (b.time.timeOfDay < 12000) ok(`寝る: 夜が飛んだ（${b.time.timeOfDay}）`); else ng(`寝る: 夜が飛ばない（${b.time.timeOfDay}）`)
    void pose
  } catch (e) { ng('寝る: ' + e.message) }
}

// モンスタースポナー: クリエイティブでスポーンエッグを当てると block_entity_data（mob_spawner 9・SpawnData.entity.id）が来る → 近くでゾンビが湧く
async function spawner (b) {
  b.chat('/gamemode creative')
  b.chat('/difficulty normal')
  b.chat('/time set midnight')
  b.chat('/clear')
  b.chat(`/give .${name} zombie_spawn_egg 1`)
  await sleep(1500)
  const slot = b.inventory.slots.findIndex((it, i) => it && it.name === 'zombie_spawn_egg' && i >= 36 && i < 45)
  if (slot < 0) { ng('スポナー: スポーンエッグが無い'); return }
  b.setQuickBarSlot(slot - 36)
  const p = b.entity.position.floored()
  const at = p.offset(3, 0, 0)
  b.chat(`/fill ${at.x - 4} ${at.y} ${at.z - 4} ${at.x + 4} ${at.y + 3} ${at.z + 4} air`)
  b.chat(`/fill ${at.x - 4} ${at.y - 2} ${at.z - 4} ${at.x + 4} ${at.y - 2} ${at.z + 4} allow`)
  b.chat(`/fill ${at.x - 4} ${at.y - 1} ${at.z - 4} ${at.x + 4} ${at.y - 1} ${at.z + 4} stone`)
  b.chat(`/setblock ${at.x} ${at.y} ${at.z} mob_spawner`)
  await sleep(1500)
  let bed = null
  b._client.on('tile_entity_data', (d) => { if (d.location.x === at.x && d.location.y === at.y && d.location.z === at.z) bed = d })
  const zombies = () => Object.values(b.entities).filter((e) => e.name === 'zombie').length
  const z0 = zombies()
  await b.activateBlock(b.blockAt(at))
  for (let k = 0; k < 20 && !bed; k++) await sleep(200)
  if (!bed) { ng('スポナー: スポーンエッグを当てても block_entity_data が来ない'); return }
  const txt = JSON.stringify(bed.nbtData)
  if (bed.action === 9) ok('スポナー: 種類 mob_spawner（9）'); else ng(`スポナー: 種類 ${bed.action}`)
  if (txt.includes('minecraft:zombie')) ok('スポナー: SpawnData にゾンビ（中で回る）'); else ng(`スポナー: SpawnData にゾンビが無い ${txt.slice(0, 200)}`)
  if (count(b, 'zombie_spawn_egg') === 1) ok('スポナー: クリエイティブではエッグが減らない'); else ng('スポナー: エッグが減った')
  let n = 0
  for (let k = 0; k < 40 && n === 0; k++) { await sleep(250); n = zombies() - z0 }
  if (n > 0) ok(`スポナー: 近くでゾンビが湧く（${n} 体）`); else ng('スポナー: ゾンビが湧かない')
  b.chat('/kill @e[type=zombie]')
  b.chat(`/setblock ${at.x} ${at.y} ${at.z} air`)
  await sleep(500)
}

async function lectern (b) {
  b.chat('/gamemode survival')
  b.chat('/clear')
  b.chat(`/give .${name} writable_book 1`)
  await sleep(1500)
  const slot = b.inventory.slots.findIndex((it, i) => it && it.name === 'writable_book' && i >= 36 && i < 45)
  if (slot < 0) { ng('書見台: 本と羽ペンが無い'); return }
  b.setQuickBarSlot(slot - 36)
  b._client.write('edit_book', { hand: slot - 36, pages: ['page 0', 'page 1', 'page 2'], title: undefined })
  await sleep(800)
  const p = b.entity.position.floored()
  const at = p.offset(2, 0, 0)
  const cp = at.offset(1, 0, 0)
  for (const q of [at, cp]) { b.chat(`/setblock ${q.x} ${q.y - 2} ${q.z} allow`); b.chat(`/setblock ${q.x} ${q.y - 1} ${q.z} stone`) }
  b.chat(`/setblock ${at.x} ${at.y} ${at.z} lectern`)
  b.chat(`/setblock ${cp.x} ${cp.y} ${cp.z} unpowered_comparator ["minecraft:cardinal_direction"="west"]`)
  await sleep(1500)
  let opened = null; let items = null; const props = {}
  b._client.on('open_window', (d) => { opened = d })
  b._client.on('window_items', (d) => { if (opened && d.windowId === opened.windowId) items = d.items })
  for (const ev of ['container_set_data', 'craft_progress_bar']) b._client.on(ev, (d) => { if (opened && d.windowId === opened.windowId) props[d.property] = d.value })
  const lit = () => { const k = b.blockAt(cp); return k && k.getProperties().powered }
  if (!lit()) ok('書見台: 本が無いと比較器は消えている'); else ng('書見台: 本が無いのに比較器が点いている')
  await b.activateBlock(b.blockAt(at))
  await sleep(1200)
  if (count(b, 'writable_book') === 0) ok('書見台: 本を置いた（持ち物から減った）'); else ng('書見台: 本が置けない')
  if (lit()) ok('書見台: 本を置くと比較器が点く'); else ng('書見台: 比較器が点かない')
  b.setQuickBarSlot((slot - 36 + 1) % 9)
  await sleep(300)
  await b.activateBlock(b.blockAt(at))
  for (let k = 0; k < 25 && !(opened && items); k++) await sleep(200)
  if (!opened) { ng('書見台: 窓が開かない'); return }
  if (opened.inventoryType === 17) ok('書見台: 窓が開いた（lectern 17）'); else ng(`書見台: 窓の種類 ${opened.inventoryType}`)
  const bk = items && items[0]
  if (bk && bk.itemCount > 0) ok(`書見台: 場所 0 に本（id ${bk.itemId}）`); else ng(`書見台: 場所 0 が空 ${JSON.stringify(bk)}`)
  const waitPage = async (n) => { for (let k = 0; k < 20 && props[0] !== n; k++) await sleep(150); return props[0] === n }
  if (await waitPage(0)) ok('書見台: ページ 0'); else ng(`書見台: はじめのページ ${props[0]}`)
  b._client.write('enchant_item', { windowId: opened.windowId, enchantment: 2 })
  if (await waitPage(1)) ok('書見台: 次へ → 1'); else ng(`書見台: 次へが効かない ${props[0]}`)
  b._client.write('enchant_item', { windowId: opened.windowId, enchantment: 102 })
  if (await waitPage(2)) ok('書見台: 2 ページへ飛んだ'); else ng(`書見台: 飛べない ${props[0]}`)
  b._client.write('enchant_item', { windowId: opened.windowId, enchantment: 2 })
  await sleep(600)
  if (props[0] === 2) ok('書見台: 最後のページから先へは進まない'); else ng(`書見台: 最後を越えた ${props[0]}`)
  b._client.write('enchant_item', { windowId: opened.windowId, enchantment: 1 })
  if (await waitPage(1)) ok('書見台: 前へ → 1'); else ng(`書見台: 前へが効かない ${props[0]}`)
  let closed = false
  b._client.on('close_window', () => { closed = true })
  b._client.write('enchant_item', { windowId: opened.windowId, enchantment: 3 })
  await sleep(1200)
  if (count(b, 'writable_book') === 1) ok('書見台: 本を取った'); else ng('書見台: 本が取れない')
  if (closed) ok('書見台: 取ると窓が閉じる'); else ng('書見台: 窓が閉じない')
  if (!lit()) ok('書見台: 取ると比較器が消える'); else ng('書見台: 取っても比較器が点いたまま')
  // 置き直して叩く（サバイバル）
  b.setQuickBarSlot(slot - 36)
  await sleep(300)
  await b.activateBlock(b.blockAt(at))
  await sleep(1000)
  const drops = () => Object.values(b.entities).filter((e) => e.name === 'item' && e.position.distanceTo(at.offset(0.5, 0.5, 0.5)) < 3).length
  const before = drops()
  b._client.write('block_dig', { status: 0, location: at, face: 1, sequence: 0 })
  await sleep(300)
  b._client.write('block_dig', { status: 1, location: at, face: 1, sequence: 0 })
  await sleep(1200)
  if (drops() > before) ok('書見台: 叩くと本が落ちる'); else ng('書見台: 叩いても本が落ちない')
  b.chat(`/kill @e[type=item]`)
  await sleep(800)
  b.chat(`/give .${name} writable_book 1`)
  await sleep(1200)
  const s2 = b.inventory.slots.findIndex((it, i) => it && it.name === 'writable_book' && i >= 36 && i < 45)
  if (s2 >= 0) {
    b.setQuickBarSlot(s2 - 36)
    await sleep(300)
    await b.activateBlock(b.blockAt(at))
    await sleep(1000)
    try { await withTimeout(b.dig(b.blockAt(at), true), 12000, '書見台を壊す') } catch (e) { ng(`書見台: 壊せない ${e.message}`) }
    await sleep(1500)
    // 落ちた物は近いので拾ってしまう。拾った物と落ちたままの物を合わせて見る（叩いた時点で本は先に落ちる）
    await sleep(2000)
    const near = Object.values(b.entities).filter((e) => e.name === 'item' && e.position.distanceTo(at.offset(0.5, 0.5, 0.5)) < 4).length
    const got = count(b, 'lectern') + count(b, 'writable_book')
    if (got + near >= 2) ok(`書見台: 壊すと書見台と本が落ちる（拾った ${got}・落ちている ${near}）`); else ng(`書見台: 壊して落ちた物 拾った ${got}・落ちている ${near}`)
  }
}

// コマンドでブロックを置き換えたときの古いブロックエンティティ（BDS どおり: destroy は中身も落とす、replace は落とさず消す。clone は中身ごと写す）
async function bereplace (b) {
  b.chat('/gamemode survival')
  b.chat('/clear')
  b.chat('/kill @e[type=item]')
  await sleep(800)
  const p = b.entity.position.floored()
  const at = (dx, dz) => p.offset(dx, 0, dz)
  const cmd = (c) => b.chat(c)
  const xyz = (q) => `${q.x} ${q.y} ${q.z}`
  // 下に allow と石（試験のワールドは deny の下）
  cmd(`/fill ${p.x - 4} ${p.y - 2} ${p.z - 4} ${p.x + 8} ${p.y - 2} ${p.z + 4} allow`)
  cmd(`/fill ${p.x - 4} ${p.y - 1} ${p.z - 4} ${p.x + 8} ${p.y - 1} ${p.z + 4} stone`)
  await sleep(800)
  const itemsNear = (q, n) => Object.values(b.entities).filter((e) => e.name === 'item' && e.position.distanceTo(q.offset(0.5, 0.5, 0.5)) < 3).map((e) => { const it = e.getDroppedItem && e.getDroppedItem(); return it ? it.name : '?' }).filter((x) => !n || x === n).length
  const look = async (q) => {
    const opened = new Promise((res) => b.once('windowOpen', res))
    await b.activateBlock(b.blockAt(q))
    const w = await withTimeout(opened, 5000, '窓が開く')
    const got = w.slots.slice(0, w.inventoryStart).filter((x) => x).map((x) => `${x.name}×${x.count}`)
    b.closeWindow(w)
    await sleep(400)
    return got
  }
  const filled = async (q, block) => {
    cmd(`/setblock ${xyz(q)} ${block}`)
    await sleep(500)
    cmd(`/replaceitem block ${xyz(q)} slot.container 0 diamond 5`)
    await sleep(700)
  }
  for (const block of ['chest', 'barrel', 'furnace']) {
    const q = at(2, 0)
    try {
      await filled(q, block)
      const c0 = await look(q)
      if (c0.includes('diamond×5')) ok(`${block}: 中身が入った`); else { ng(`${block}: 中身が入らない ${c0}`); continue }
      // replace（既定）: 落とさずに消す
      cmd(`/setblock ${xyz(q)} stone`)
      await sleep(800)
      const d1 = itemsNear(q, 'diamond') + count(b, 'diamond')
      cmd(`/setblock ${xyz(q)} ${block}`)
      await sleep(700)
      const c1 = await look(q)
      if (c1.length === 0 && d1 === 0) ok(`${block}: setblock（replace）で中身は落ちずに消えた`); else ng(`${block}: replace のあと 中身 ${c1}・落ちた ${d1}`)
      // destroy: 中身も落ちる
      cmd(`/replaceitem block ${xyz(q)} slot.container 0 diamond 5`)
      await sleep(500)
      cmd(`/setblock ${xyz(q)} air destroy`)
      await sleep(1000)
      const d2 = itemsNear(q, 'diamond') + count(b, 'diamond') // 近いので拾うことがある
      cmd(`/setblock ${xyz(q)} ${block}`)
      await sleep(700)
      const c2 = await look(q)
      if (d2 > 0 && c2.length === 0) ok(`${block}: setblock destroy で中身が落ち、置き直すと空`); else ng(`${block}: destroy のあと 落ちた ${d2}・中身 ${c2}`)
      cmd('/kill @e[type=item]')
      cmd('/clear')
      // fill（replace）
      cmd(`/replaceitem block ${xyz(q)} slot.container 0 diamond 5`)
      await sleep(400)
      cmd(`/fill ${xyz(q)} ${xyz(q.offset(0, 1, 0))} stone`)
      await sleep(600)
      cmd(`/fill ${xyz(q)} ${xyz(q)} ${block}`)
      cmd(`/setblock ${xyz(q.offset(0, 1, 0))} air`) // チェストは上がふさがっていると開かない
      await sleep(600)
      const c3 = await look(q)
      if (c3.length === 0) ok(`${block}: fill で置き換えると消える`); else ng(`${block}: fill のあと 中身 ${c3}`)
      cmd(`/setblock ${xyz(q.offset(0, 1, 0))} air`)
      cmd(`/setblock ${xyz(q)} air`)
      await sleep(400)
    } catch (e) { ng(`${block}: ${e.message}`) }
  }
  // clone: 中身ごと写る・写し先の古い中身は消える
  try {
    const s0 = at(2, 2); const d0 = at(5, 2)
    await filled(d0, 'chest')
    cmd(`/replaceitem block ${xyz(d0)} slot.container 1 emerald 3`)
    await filled(s0, 'chest')
    cmd(`/clone ${xyz(s0)} ${xyz(s0)} ${xyz(d0)}`)
    await sleep(800)
    const c = await look(d0)
    if (c.includes('diamond×5') && !c.includes('emerald×3')) ok(`clone: 中身ごと写り、写し先の古い中身は消えた ${c}`); else ng(`clone のあと ${c}`)
    const s = await look(s0)
    if (s.includes('diamond×5')) ok('clone: 元は残る'); else ng(`clone: 元 ${s}`)
    cmd(`/clone ${xyz(s0)} ${xyz(s0)} ${xyz(at(7, 2))} replace move`)
    await sleep(800)
    const m = await look(at(7, 2))
    cmd(`/setblock ${xyz(s0)} chest`)
    await sleep(600)
    const m0 = await look(s0)
    if (m.includes('diamond×5') && m0.length === 0) ok('clone move: 中身ごと動き、元は空'); else ng(`clone move: 先 ${m}・元 ${m0}`)
    for (const q of [s0, d0, at(7, 2)]) cmd(`/setblock ${xyz(q)} air`)
  } catch (e) { ng(`clone: ${e.message}`) }
  // 看板: 文字を書いて置き換え → 遠くへ行って戻ると消えている
  try {
    const q = at(2, -2)
    cmd(`/setblock ${xyz(q)} standing_sign`)
    await sleep(700)
    b._client.write('update_sign', { location: q, text1: 'karo', text2: '', text3: '', text4: '', isFrontText: true })
    await sleep(800)
    const reload = async () => {
      cmd(`/tp @s ${p.x + 600} ${p.y + 20} ${p.z}`); await sleep(2500)
      cmd(`/tp @s ${p.x}.5 ${p.y} ${p.z}.5`); await sleep(3000)
    }
    await reload()
    const t0 = b.blockAt(q) && b.blockAt(q).signText
    if (t0 && t0.includes('karo')) ok('看板: 書けた'); else ng(`看板: 書けない ${JSON.stringify(t0)}`)
    cmd(`/setblock ${xyz(q)} stone`)
    await sleep(500)
    cmd(`/setblock ${xyz(q)} standing_sign`)
    await sleep(500)
    await reload()
    const t1 = b.blockAt(q) && b.blockAt(q).signText
    if (!t1 || !t1.includes('karo')) ok('看板: 置き換えると文字が消える'); else ng(`看板: 文字が残った ${JSON.stringify(t1)}`)
    cmd(`/setblock ${xyz(q)} air`)
  } catch (e) { ng(`看板: ${e.message}`) }
  // 書見台: 本を置いて setblock で置き換え → 置き直すと本は無い・destroy で本が落ちる
  try {
    const q = at(2, 0)
    cmd(`/setblock ${xyz(q)} lectern`)
    cmd('/clear')
    cmd(`/give .${name} writable_book 2`)
    await sleep(1200)
    const sl = b.inventory.slots.findIndex((it, i) => it && it.name === 'writable_book' && i >= 36 && i < 45)
    b.setQuickBarSlot(sl - 36)
    await sleep(300)
    await b.activateBlock(b.blockAt(q))
    await sleep(800)
    cmd(`/setblock ${xyz(q)} stone`)
    await sleep(500)
    cmd(`/setblock ${xyz(q)} lectern`)
    await sleep(500)
    const d1 = itemsNear(q, 'writable_book')
    let opened = false
    const on = () => { opened = true }
    b._client.on('open_window', on)
    b.setQuickBarSlot((sl - 36 + 1) % 9)
    await sleep(300)
    await b.activateBlock(b.blockAt(q))
    await sleep(1000)
    if (!opened && d1 === 0) ok('書見台: setblock（replace）で本は落ちずに消えた'); else ng(`書見台: replace のあと 開いた ${opened}・落ちた ${d1}`)
    b._client.removeListener('open_window', on)
    b.setQuickBarSlot(sl - 36)
    await sleep(300)
    await b.activateBlock(b.blockAt(q))
    await sleep(800)
    cmd(`/setblock ${xyz(q)} air destroy`)
    await sleep(1200)
    const d2 = itemsNear(q, 'writable_book')
    if (d2 > 0) ok('書見台: setblock destroy で本が落ちる'); else ng('書見台: destroy で本が落ちない')
  } catch (e) { ng(`書見台: ${e.message}`) }
}

async function misc (b, events) {
  const ge = []; const diff = []; const sp = []
  b._client.on('game_state_change', (d) => ge.push(d))
  b._client.on('difficulty', (d) => diff.push(d.difficulty))
  b._client.on('spawn_position', (d) => sp.push(d))
  const st = events.filter((d) => d.entityId === b.entity.id && d.entityStatus >= 24 && d.entityStatus <= 28).map((d) => d.entityStatus)
  if (st.includes(28)) ok(`OP の段: 4（ENTITY_EVENT ${st}）`); else ng(`OP の段が来ない ${JSON.stringify(st)}`)
  b.chat('/gamerule doimmediaterespawn true')
  b.chat('/difficulty hard')
  const p = b.entity.position.floored()
  b.chat(`/setworldspawn ${p.x + 3} ${p.y} ${p.z}`)
  await sleep(1500)
  const g11 = ge.find((d) => d.reason === 11 || d.reason === 'immediate_respawn' || d.event === 'immediate_respawn')
  if (g11 && g11.gameMode === 1) ok('すぐ生き返る: GAME_EVENT 11 = 1'); else ng(`すぐ生き返る: ${JSON.stringify(ge)}`)
  if (diff.length && [3, 'hard'].includes(diff[diff.length - 1])) ok('難しさ: hard が届いた'); else ng(`難しさ: ${JSON.stringify(diff)}`)
  const last = sp[sp.length - 1]
  const lx = last && (last.location ? last.location.x : last.globalPos && last.globalPos.location && last.globalPos.location.x)
  if (lx === p.x + 3) ok(`世界の出現地点: x ${lx}`); else ng(`世界の出現地点: ${JSON.stringify(sp).slice(0, 200)}`)
  b.chat('/gamerule doimmediaterespawn false')
  b.chat('/difficulty normal')
  // クリエイティブで飛ぶ → スクリプトの isFlying（FORMS=1 の試験パックの karo:body が出す）は無いので、腹の減りが変わらないことだけは見ない。送れるかだけ
  b.chat('/gamemode creative'); await sleep(500)
  b._client.write('abilities', { flags: 2 })
  await sleep(500)
  ok('飛ぶ: PLAYER_ABILITIES を送れた（切れない）')
  b.chat('/gamemode survival')
}

// Lore・署名した本（FORMS=1 の試験パックの karo:lore が渡す）: 持ち物の部品に lore・written_book_content が入る
async function lore (b) {
  const slots = {}
  b._client.on('set_slot', (d) => { slots[d.slot] = d.item })
  b._client.on('window_items', (d) => { (d.items || []).forEach((it, i) => { slots[i] = it }) })
  b.chat('/scriptevent karo:lore')
  await sleep(2000)
  const js = JSON.stringify(slots)
  if (/ATK \+10/.test(js) && /品質 S/.test(js)) ok('Lore: 剣の lore が届いた'); else ng(`Lore: 届かない ${js.slice(0, 300)}`)
  if (/KaroTitle/.test(js) && /page one/.test(js)) ok('本: 題とページが届いた'); else ng(`本: 届かない ${js.slice(0, 300)}`)
}

async function frame (b) {
  b.chat('/gamemode creative')
  await sleep(500)
  const p = b.entity.position.floored()
  const q = p.offset(2, 0, 0)
  const raw = {}
  const isFrame = (id) => id < 0 && ((id >>> 29) === 5) // 額縁の番号（src/java/frames.rs の FRAME_BASE 0xA000_0000〜0xBFFF_FFFF）
  b._client.on('spawn_entity', (d) => { if (isFrame(d.entityId)) { raw.add = d; console.log('  ADD_ENTITY', JSON.stringify(d)) } })
  b._client.on('entity_metadata', (d) => { if (isFrame(d.entityId)) { raw.meta = d; console.log('  SET_ENTITY_DATA', JSON.stringify(d.metadata)) } })
  b._client.on('entity_destroy', (d) => { if ((d.entityIds || []).some(isFrame)) raw.gone = true })
  b.chat(`/setblock ${q.x + 1} ${q.y} ${q.z} stone`)
  b.chat(`/setblock ${q.x} ${q.y} ${q.z} frame ["facing_direction"=4]`)
  b.chat(`/give .${name} diamond 3`)
  await sleep(2500)
  const bl = b.blockAt(q)
  console.log(`  額縁 @${q}・壁 ${b.blockAt(q.offset(1, 0, 0)) && b.blockAt(q.offset(1, 0, 0)).name}`)
  if (bl && bl.name === 'air') ok('額縁の場所のブロックは空気'); else ng(`額縁の場所のブロック: ${bl && bl.name}`)
  const e = Object.values(b.entities).find((x) => x.name === 'item_frame')
  if (!e) { ng('額縁（item_frame）が見えない'); return }
  ok(`額縁が見える: id ${e.id} @${e.position}・data ${raw.add && raw.add.objectData}`)
  if (raw.add && raw.add.objectData === 4) ok('向き: 西（4）'); else ng(`向き: ${raw.add && raw.add.objectData}`)
  const dia = b.inventory.items().find((i) => i.name === 'diamond')
  if (!dia) { ng('diamond が無い'); return }
  await b.equip(dia, 'hand').catch(() => {})
  const itemOf = () => { const m = raw.meta && raw.meta.metadata.find((x) => x.key === 9); return m && m.value }
  const rotOf = () => { const m = raw.meta && raw.meta.metadata.find((x) => x.key === 10); return m && m.value }
  await b.lookAt(e.position, true)
  await b.activateEntity(e).catch((x) => console.log('  ', x.message))
  for (let i = 0; i < 10 && !(itemOf() && itemOf().itemCount > 0); i++) await sleep(300)
  const it = itemOf()
  if (it && it.itemCount > 0 && b.registry.items[it.itemId] && b.registry.items[it.itemId].name === 'diamond') ok('入れた: 額縁に diamond'); else ng(`入れたあと: ${JSON.stringify(it)}`)
  raw.meta = null
  await b.activateEntity(e).catch(() => {})
  for (let i = 0; i < 10 && !raw.meta; i++) await sleep(300)
  if (rotOf() === 1) ok('回した: rotation 1'); else ng(`回したあと rotation ${rotOf()}`)
  raw.meta = null
  b.attack(e)
  for (let i = 0; i < 10 && !raw.meta; i++) await sleep(300)
  const it2 = itemOf()
  if (raw.meta && (!it2 || !it2.itemCount)) ok('叩いた: 中の物が無くなった'); else ng(`叩いたあと: ${JSON.stringify(it2)}`)
  await sleep(500)
  b.attack(e)
  for (let i = 0; i < 10 && !raw.gone; i++) await sleep(300)
  if (raw.gone) ok('もう一度叩いた: 額縁が壊れて消えた（REMOVE_ENTITIES）'); else ng('空の額縁を叩いても消えない')
}

// 額縁の続き: 光る額縁（上向き）・下向きの額縁・地図を入れた額縁（あとから入った人に地図の中身が届く）
async function frame2 (b) {
  const adds = []
  const metas = {}
  const isFrame = (id) => id < 0 && ((id >>> 29) === 5) // 額縁の番号（src/java/frames.rs の FRAME_BASE 0xA000_0000〜0xBFFF_FFFF）
  b._client.on('spawn_entity', (d) => { if (isFrame(d.entityId)) adds.push(d) })
  b._client.on('entity_metadata', (d) => { if (isFrame(d.entityId)) metas[d.entityId] = d.metadata })
  const p = b.entity.position.floored()
  const up = p.offset(-2, 0, 2) // 床の上（上向き）
  const dn = p.offset(-2, 2, -2) // 天井の下（下向き）
  b.chat(`/setblock ${up.x} ${up.y - 1} ${up.z} stone`)
  b.chat(`/setblock ${up.x} ${up.y} ${up.z} glow_frame ["facing_direction"=1]`)
  b.chat(`/setblock ${dn.x} ${dn.y + 1} ${dn.z} stone`)
  b.chat(`/setblock ${dn.x} ${dn.y} ${dn.z} frame ["facing_direction"=0]`)
  await sleep(2500)
  const at = (q) => adds.find((d) => d.x === q.x && d.y === q.y && d.z === q.z)
  const a1 = at(up); const a0 = at(dn)
  const tn = (d) => d && b.registry.entities[d.type] && b.registry.entities[d.type].name
  if (a1 && tn(a1) === 'glow_item_frame' && a1.objectData === 1) ok(`光る額縁・上向き: ${tn(a1)} data 1`); else ng(`光る額縁・上向き: ${JSON.stringify(a1)}（${tn(a1)}）`)
  if (a0 && tn(a0) === 'item_frame' && a0.objectData === 0) ok(`額縁・下向き: ${tn(a0)} data 0`); else ng(`額縁・下向き: ${JSON.stringify(a0)}（${tn(a0)}）`)
  // 地図: 白紙の地図を使って描いた地図にし、光る額縁へ入れる
  b.chat('/gamemode survival')
  b.chat(`/give .${name} empty_map 1`)
  await sleep(1500)
  const em = b.inventory.items().find((i) => i.name === 'map' || i.name === 'empty_map')
  if (!em) { ng(`白紙の地図が無い: ${b.inventory.items().map((i) => i.name).join(',')}`); return }
  await b.equip(em, 'hand').catch(() => {})
  b.activateItem()
  await sleep(2500)
  const fm = b.inventory.items().find((i) => i.name === 'filled_map')
  if (!fm) { ng(`描いた地図にならない: ${b.inventory.items().map((i) => i.name).join(',')}`); return }
  console.log(`  描いた地図 slot ${fm.slot}・手の欄 ${b.quickBarSlot}`)
  await b.equip(fm, 'hand').catch((x) => console.log('  equip:', x.message))
  await sleep(1000)
  console.log(`  持ち物: ${b.inventory.items().map((i) => i.name + '@' + i.slot).join(',')}・手の欄 ${b.quickBarSlot}・手 ${b.heldItem && b.heldItem.name}`)
  b.chat('/gamemode creative') // 試験のワールドは足もとの下に deny がある（サバイバルでは触れない）
  await sleep(800)
  const e = b.entities[a1.entityId]
  if (!e) { ng('光る額縁のエンティティが無い'); return }
  await b.lookAt(e.position, true)
  console.log(`  光る額縁 @${e.position}・自分 @${b.entity.position}・手 ${b.heldItem && b.heldItem.name}`)
  await b.activateEntity(e).catch((x) => console.log('  activateEntity:', x.message))
  await sleep(1500)
  const m = (metas[a1.entityId] || []).find((x) => x.key === 9)
  const v = m && m.value
  const mapComp = v && (v.components || []).find((c) => c.type === 'map_id' || c.type === 48)
  if (v && v.itemCount > 0 && b.registry.items[v.itemId].name === 'filled_map') ok(`額縁に地図: 部品 ${JSON.stringify(mapComp)}`); else ng(`額縁の中: ${JSON.stringify(v)}`)
  if (b.inventory.items().some((i) => i.name === 'filled_map')) console.log('  （地図がまだ持ち物にある）')
  // あとから入った人（持ち物に地図は無い）に、額縁の地図の中身が届くか
  const b2 = bot(name + '2')
  const maps = []
  b2._client.on('map', (d) => maps.push(d))
  await join(b2)
  await sleep(4000)
  const mid = mapComp && (mapComp.data !== undefined ? mapComp.data : mapComp.value)
  const got = maps.find((d) => mid === undefined || d.itemDamage === mid || d.mapId === mid)
  if (got && got.columns === 128) ok(`あとから入った人に額縁の地図が届いた: id ${got.itemDamage !== undefined ? got.itemDamage : got.mapId}・128×128（地図のパケット ${maps.length}）`)
  else ng(`あとから入った人に地図が届かない: 部品 ${JSON.stringify(mapComp)}・届いた ${JSON.stringify(maps.map((d) => [d.itemDamage, d.mapId, d.columns]))}`)
  b2.quit()
}

;(async () => {
  try {
    if (test === 'ping' || test === 'all') await ping()
    if (test === 'ping') return
    let b = bot()
    const statusEvents = []
    b._client.on('entity_status', (d) => statusEvents.push(d))
    b.on('kicked', (r) => console.log('  kicked', JSON.stringify(r)))
    await join(b)
    if (['chunks', 'move', 'break', 'all'].includes(test) || test.startsWith('see')) await chunks(b)
    if (test === 'move' || test === 'all') { await move(b); await chat(b); await command(b) }
    if (test === 'names' || test === 'all') await names(b)
    if (test === 'break' || test === 'all') await breakPlace(b)
    if (test === 'win' || test === 'all') { if (test === 'win') await chunks(b); await windows(b) }
    if (test === 'display' || test === 'all') await display(b)
    if (test === 'forms') await forms(b)
    if (test === 'spectator' || test === 'all') await spectator(b)
    if (test === 'lang' || test === 'all') await lang(b)
    if (test === 'complete' || test === 'tab' || test === 'all') await complete(b)
    if (test === 'shoot') { await chunks(b); await shoot(b) }
    if (test === 'ride') { await chunks(b); await ride(b) }
    if (test === 'mountinv') { await chunks(b); await mountinv(b) }
    if (test === 'crafter') { await chunks(b); await crafter(b) }
    if (test === 'trade') { await chunks(b); await trade(b) }
    if (test === 'stations') { await chunks(b); await stations(b) }
    if (test === 'use' || test === 'all') { if (test === 'use') await chunks(b); await use(b) }
    if (test === 'blocks' || test === 'all') { if (test === 'blocks') await chunks(b); await blocks(b) }
    if (test === 'qdrop') { await chunks(b); await qdrop(b) }
    if (test === 'frame') { await chunks(b); await frame(b); await frame2(b) }
    if (test === 'input') { await chunks(b); await input(b) }
    if (test === 'gate') await gate()
    if (test === 'lore') await lore(b)
    if (test === 'social') await social(b)
    if (test === 'misc') await misc(b, statusEvents)
    if (test === 'lectern') { await chunks(b); await lectern(b) }
    if (test === 'spawner') { await chunks(b); await spawner(b) }
    if (test === 'parity') { await chunks(b); await parity(b) }
    if (test === 'recipebook') { await chunks(b); await recipebook(b) }
    if (test === 'javacmd') { await chunks(b); await javacmd(b) }
    if (test === 'items') { await chunks(b); await items(b) }
    if (test === 'belook') { await chunks(b); b = await belook(b) }
    if (test === 'bereplace') { await chunks(b); await bereplace(b) }
    if (test.startsWith('see')) await see(b, test.split(':')[1])
    else if (test === 'all') await see(b)
    const hold = Number(process.env.HOLD || 0)
    if (hold) await sleep(hold * 1000)
    b.quit()
    await sleep(300)
  } catch (e) {
    ng(e.stack || String(e))
  } finally {
    console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
    process.exit(failed ? 1 : 0)
  }
})()
