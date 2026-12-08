// 地図（src/java/maps.rs）の試験: Java の人が地図を作る・持ち替える・額縁に入れる・チェストに入れて出す・入り直す、で
// 「不明な地図」にならないか（持ち物の filled_map に map_id があり、その番号の中身（map パケット）がこの接続で届いているか）。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/maps.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')
const [host, portS] = process.argv.slice(2)
const port = Number(portS)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

function join (name) {
  const b = mineflayer.createBot({ host, port, username: name, version: '26.3', auth: 'offline', checkTimeoutInterval: 60000 })
  b.mapData = new Map() // 番号 → 届いた画素の数
  b._client.on('map', (d) => { const n = d.data ? d.data.length : 0; b.mapData.set(d.itemDamage, (b.mapData.get(d.itemDamage) || 0) + n) })
  // 次元が変わる（respawn）と古いクライアントは地図を忘れる。厳しい方に合わせて、そこから数え直す
  b._client.on('respawn', () => b.mapData.clear())
  return new Promise((res, rej) => { b.once('spawn', () => res(b)); b.once('error', rej); b.once('kicked', (r) => rej(new Error(JSON.stringify(r)))) })
}

const mapId = (it) => { if (!it || it.name !== 'filled_map') return null; const c = (it.components || []).find((x) => x.type === 'map_id'); return c ? c.data : undefined }

// 地図の番号があり、その中身が届いているか
function check (b, it, where) {
  const id = mapId(it)
  if (id === undefined) return ng(`${where}: filled_map に map_id が無い（不明な地図）`)
  if (id === null) return ng(`${where}: filled_map でない（${it ? it.name : 'なし'}）`)
  const n = b.mapData.get(id) || 0
  if (n >= 128 * 128) ok(`${where}: map_id ${id}・中身 ${n} 画素`)
  else ng(`${where}: map_id ${id} の中身が届いていない（${n} 画素。不明な地図）`)
}

async function main () {
  console.log('  入る（mineflayer の読み込みは負荷が高いと 1 分ほどかかる）')
  let b = await join('MapBot')
  await b.waitForChunksToLoad()
  const cmd = async (l, ms = 500) => { b.chat(l); await sleep(ms) }
  await cmd('/gamemode creative')
  const p = b.entity.position.floored()
  // 1. 作る
  await cmd('/clear @s')
  await cmd('/give @s empty_map 2', 1500)
  const em = b.inventory.items().find((i) => i.name === 'map')
  if (!em) { ng(`白紙の地図が無い: ${b.inventory.items().map((i) => i.name).join(',')}`); process.exit(1) }
  await b.equip(em, 'hand')
  b.activateItem(); await sleep(300); b.deactivateItem()
  await sleep(3000)
  let fm = b.inventory.items().find((i) => i.name === 'filled_map')
  if (!fm) { ng(`使っても描いた地図にならない: ${b.inventory.items().map((i) => i.name).join(',')}`); process.exit(1) }
  check(b, fm, '作った直後')
  const id0 = mapId(fm)
  // 2. 持ち替え（別の枠を持って、戻す）
  b.setQuickBarSlot((b.quickBarSlot + 4) % 9); await sleep(1500)
  b.setQuickBarSlot(fm.slot - 36); await sleep(1500)
  check(b, b.inventory.slots[fm.slot], '持ち替えたあと')
  // 3. チェストに入れて出す
  const cp = new Vec3(p.x + 2, p.y, p.z)
  await cmd(`/setblock ${cp.x} ${cp.y} ${cp.z} chest`, 1500)
  try {
    let w = await b.openContainer(b.blockAt(cp))
    await w.deposit(fm.type, null, 1, fm.nbt); await sleep(800)
    const inBox = w.containerItems().find((i) => i.name === 'filled_map')
    if (inBox) check(b, inBox, 'チェストの中'); else ng('チェストに入らない')
    w.close(); await sleep(1000)
    w = await b.openContainer(b.blockAt(cp)); await sleep(800)
    const again = w.containerItems().find((i) => i.name === 'filled_map')
    if (again) { check(b, again, 'チェストを開け直した'); await w.withdraw(again.type, null, 1, again.nbt); await sleep(800) }
    w.close(); await sleep(1000)
    fm = b.inventory.items().find((i) => i.name === 'filled_map')
    if (fm) { check(b, fm, 'チェストから出した'); if (mapId(fm) !== id0) ng(`番号が変わった ${id0} → ${mapId(fm)}`) } else ng('チェストから出せない')
  } catch (e) { ng('チェスト: ' + e.message) }
  // 4. 入り直す（持ち物の地図）
  b.quit(); await sleep(3000)
  b = await join('MapBot'); await b.waitForChunksToLoad(); await sleep(3000)
  fm = b.inventory.items().find((i) => i.name === 'filled_map')
  if (fm) { check(b, fm, '入り直した（持ち物）'); if (mapId(fm) !== id0) ng(`入り直して番号が変わった ${id0} → ${mapId(fm)}`) } else ng('入り直したら地図が無い')
  // 5. 額縁に入れて、入り直して見る（手に持たない）
  const fp = new Vec3(p.x - 2, p.y + 1, p.z)
  await cmd(`/setblock ${fp.x - 1} ${fp.y} ${fp.z} stone`)
  await cmd(`/setblock ${fp.x} ${fp.y} ${fp.z} frame ["facing_direction"=5]`, 1500)
  try {
    await b.equip(fm, 'hand'); await sleep(500)
    await b.activateBlock(b.blockAt(fp)); await sleep(1500)
    const still = b.inventory.items().find((i) => i.name === 'filled_map')
    console.log(`  額縁に入れたあとの持ち物の地図: ${still ? still.count : 0}`)
  } catch (e) { ng('額縁: ' + e.message) }
  // 持ち物から外す（額縁の分だけで届くか見る）
  await cmd('/clear @s filled_map')
  b.quit(); await sleep(3000)
  b = await join('MapBot'); await b.waitForChunksToLoad(); await sleep(4000)
  const n = b.mapData.get(id0) || 0
  if (n >= 128 * 128) ok(`額縁の地図（持たずに入り直し）: map_id ${id0}・中身 ${n} 画素`)
  else ng(`額縁の地図の中身が届かない（map_id ${id0}・${n} 画素・届いた番号 ${[...b.mapData.keys()].join(',') || 'なし'}）`)
  // 6. 別の次元へ行って戻る（持ち物の地図は送り直されるか）
  await cmd('/give @s empty_map 1', 1500)
  const em2 = b.inventory.items().find((i) => i.name === 'map')
  if (em2) { await b.equip(em2, 'hand'); b.activateItem(); await sleep(300); b.deactivateItem(); await sleep(2500) }
  const fm2 = b.inventory.items().find((i) => i.name === 'filled_map')
  if (fm2) {
    const id2 = mapId(fm2)
    await cmd('/execute in nether run tp @s 0 100 0', 4000)
    await sleep(2000)
    check(b, b.inventory.items().find((i) => i.name === 'filled_map'), 'ネザーへ行ったあと')
    await cmd(`/execute in overworld run tp @s ${p.x} ${p.y + 1} ${p.z}`, 4000)
    await sleep(2000)
    check(b, b.inventory.items().find((i) => i.name === 'filled_map'), '地上へ戻ったあと')
    void id2
  } else ng('2 枚目の地図を作れない')
  b.quit()
  console.log(failed === 0 ? '全部OK' : `NG ${failed}`)
  process.exit(failed === 0 ? 0 : 1)
}
main().catch((e) => { console.log('確認NG', e.message); process.exit(1) })
