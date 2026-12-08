// Earth の BP 入りの karo に Java で入り、統合版の人と同じに遊べるかを見る（フォーム＝チェストの画面・チャットのコマンド・お金）。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/earth.js <host> <port> [名前]
// 出すもの: 確認OK / 確認NG と、開いた画面の題名・行（ボタン）の名前。
'use strict'
const mineflayer = require('mineflayer')
const nbt = require('prismarine-nbt')

const [host, portS, name = 'JEarth'] = process.argv.slice(2)
const port = Number(portS)
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => console.log(`確認NG ${m}`)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const plain = (c) => {
  if (c == null) return ''
  if (typeof c === 'string') { try { return plain(JSON.parse(c)) } catch { return c } }
  if (Array.isArray(c)) return c.map(plain).join('')
  if (typeof c === 'object') {
    if (c.type && c.value !== undefined) return plain(nbt.simplify(c))
    let s = c.text ?? c[''] ?? c.translate ?? ''
    if (c.value !== undefined && typeof c.value !== 'object') s = String(c.value)
    if (c.value && typeof c.value === 'object') s = plain(c.value)
    if (c.extra) s += plain(c.extra)
    if (c.with) s += ' ' + plain(c.with)
    return s
  }
  return String(c)
}
const strip = (s) => String(s ?? '').replace(/§./g, '').replace(/[-]/g, '').trim()

function nbtPlain (n) { try { return require('prismarine-nbt').simplify(n) } catch { return n } }
function itemName (it) {
  if (!it) return ''
  try {
    if (it.customName) return strip(plain(it.customName))
    const cn = (it.components || []).find((c) => c.type === 'custom_name' || c.type === 'item_name')
    if (cn) return strip(plain(cn.data))
  } catch {}
  return ''
}

async function main () {
  const b = mineflayer.createBot({ host, port, username: name, auth: 'offline', version: '26.3', checkTimeoutInterval: 60000 })
  const chat = []
  const screens = []
  const dialogs = []
  b._client.on('packet', (d, meta) => {
    if (meta.name === 'system_chat' || meta.name === 'player_chat' || meta.name === 'profileless_chat') chat.push({ t: Date.now(), s: strip(plain(d.content ?? d.plainMessage ?? d.message)) })
    if (meta.name === 'open_window') screens.push({ t: Date.now(), id: d.windowId, type: d.inventoryType, title: strip(plain(d.windowTitle)) })
    if (meta.name === 'show_dialog') dialogs.push({ t: Date.now(), d })
  })
  b.on('resourcePack', () => { try { b.acceptResourcePack() } catch (e) { console.log('パック: ' + e.message) } })
  b.on('kicked', (r) => console.log('蹴られた: ' + JSON.stringify(r).slice(0, 300)))
  b.on('error', (e) => console.log('エラー: ' + e.message))
  await new Promise((res, rej) => { b.once('spawn', res); setTimeout(() => rej(new Error('入れない')), 120000) })
  ok(`入れた: ${b.entity.position}`)

  const waitScreen = async (t0, ms) => {
    const end = Date.now() + ms
    while (Date.now() < end) {
      const s = screens.find((x) => x.t >= t0)
      if (s) return s
      const d = dialogs.find((x) => x.t >= t0)
      if (d) return { dialog: d }
      await sleep(200)
    }
    return null
  }
  const rows = () => {
    const w = b.currentWindow
    if (!w) return []
    const out = []
    for (let i = 0; i < w.slots.length; i++) {
      const n = itemName(w.slots[i])
      if (n) out.push({ slot: i, n })
    }
    return out
  }
  const show = (what) => {
    const r = rows()
    console.log(`  ${what}: 画面 ${b.currentWindow ? b.currentWindow.title : 'なし'}・行 ${r.length}: ${r.slice(0, 24).map((x) => `[${x.slot}]${x.n}`).join(' | ')}`)
    return r
  }

  // 1. 入ってすぐのフォーム（チュートリアル）
  let s = await waitScreen(0, 30000)
  if (s && !s.dialog) { ok(`最初のフォームがチェストの画面で出た: 「${s.title}」`); await sleep(800); show('最初') } else if (s) ok('最初のフォームがダイアログで出た（パックが読めていない）'); else ng('最初のフォームが出ない')
  if (b.currentWindow) b.closeWindow(b.currentWindow)
  await sleep(2000)
  // 閉じたあとに次の画面（職業の稼ぎ方など）が続けて出たら閉じる
  for (let i = 0; i < 3 && b.currentWindow; i++) { show(`続けて出た ${i + 1}`); b.closeWindow(b.currentWindow); await sleep(1500) }

  // 2. チャットのコマンド
  let t0 = Date.now()
  b.chat('/money')
  await sleep(2500)
  const m = chat.filter((x) => x.t >= t0)
  if (m.length) ok(`/money: ${m.map((x) => x.s).join(' / ').slice(0, 160)}`); else ng('/money に何も返らない')
  t0 = Date.now()
  b.chat('/help eco')
  await sleep(2500)
  const h = chat.filter((x) => x.t >= t0)
  if (h.length) ok(`/help eco: ${h.length} 行（${h[0].s.slice(0, 60)}）`); else ng('/help eco に何も返らない')

  // 3. /menu → チェストの画面 → いちばん上のボタンを押す → 次の画面
  t0 = Date.now()
  b.chat('/menu')
  s = await waitScreen(t0, 8000)
  if (!s) { ng('/menu の画面が出ない'); return end(b) }
  if (s.dialog) { ng('/menu がダイアログで出た（チェストの画面のはず）'); return end(b) }
  ok(`/menu: 「${s.title}」`)
  await sleep(800)
  const r = show('/menu')
  if (!r.length) ng('/menu の行に名前が無い')
  else {
    const first = r[0]
    t0 = Date.now()
    await b.clickWindow(first.slot, 0, 0).catch((e) => console.log('  押す: ' + e.message))
    const s2 = await waitScreen(t0, 6000)
    if (s2 && !s2.dialog) { ok(`/menu の「${first.n}」を押すと次の画面「${s2.title}」`); await sleep(800); show('次') } else if (s2) ok(`/menu の「${first.n}」→ ダイアログ`); else {
      const c = chat.filter((x) => x.t >= t0)
      if (c.length) ok(`/menu の「${first.n}」→ チャット ${c[0].s.slice(0, 80)}`); else ng(`/menu の「${first.n}」を押しても何も起きない`)
    }
  }
  if (b.currentWindow) b.closeWindow(b.currentWindow)
  await sleep(1000)

  // 4. 樽ショップ（earthplay の s7 の最小手順: 樽 → 中身 → mc:shop_block をスニークで樽の上へ → 店主が使うと編集フォーム）
  const { Vec3 } = require('vec3')
  // earthplay と同じ場所（-238 51 -520 付近。スポーンの近くは守られていて使えない）
  b.chat('/fill -246 50 -528 -230 50 -512 stone')
  b.chat('/fill -246 51 -528 -230 54 -512 air')
  b.chat('/tp @s -238.5 51 -519.5')
  await sleep(2500)
  const p = b.entity.position.floored()
  const bp = p.offset(2, 0, 0)
  b.chat(`/setblock ${bp.x} ${bp.y} ${bp.z} barrel`)
  b.chat(`/setblock ${bp.x} ${bp.y + 1} ${bp.z} air`)
  b.chat(`/replaceitem block ${bp.x} ${bp.y} ${bp.z} slot.container 0 diamond 10`)
  b.chat('/give @s mc:shop_block')
  await sleep(2000)
  const shopItem = b.inventory.items().find((it) => /shop/.test(it.name) || /shop/i.test(itemName(it)))
  console.log(`  持ち物: ${b.inventory.items().map((it) => `${it.name}${itemName(it) ? '(' + itemName(it) + ')' : ''}x${it.count}`).join(' ').slice(0, 200)}`)
  if (!shopItem) ng('mc:shop_block が持ち物に来ない')
  else {
    await b.equip(shopItem, 'hand').catch((e) => console.log('  持つ: ' + e.message))
    b.setControlState('sneak', true)
    await sleep(500)
    const barrel = b.blockAt(bp)
    console.log(`  樽: ${barrel && barrel.name}`)
    t0 = Date.now()
    await b.placeBlock(barrel, new Vec3(0, 1, 0)).catch((e) => console.log('  置く: ' + e.message))
    await sleep(1500)
    b.setControlState('sneak', false)
    const top = b.blockAt(bp.offset(0, 1, 0))
    if (top && top.name !== 'air') ok(`shop_block を樽の上に置けた（${top.name}）`); else ng(`shop_block が置けない（上は ${top && top.name}）`)
    const c = chat.filter((x) => x.t >= t0)
    if (c.length) console.log(`  置いたときのチャット: ${c.map((x) => x.s).join(' / ').slice(0, 200)}`)
    if (b.currentWindow) { show('置いたとき'); b.closeWindow(b.currentWindow); await sleep(800) }
    t0 = Date.now()
    if (top) await b.activateBlock(top).catch((e) => console.log('  使う: ' + e.message))
    s = await waitScreen(t0, 6000)
    if (s && !s.dialog) { ok(`店主が使うと「${s.title.slice(0, 120)}」`); await sleep(800); show('店') } else if (s) ok('店: ダイアログ'); else {
      const c2 = chat.filter((x) => x.t >= t0)
      ng(`店の画面が出ない（チャット: ${c2.map((x) => x.s).join(' / ').slice(0, 160) || 'なし'}）`)
    }
    if (b.currentWindow) b.closeWindow(b.currentWindow)
    await sleep(1000)
    // 客（2 人目の Java の人）が使うと買う画面
    const cb = mineflayer.createBot({ host, port, username: 'JBuyer', auth: 'offline', version: '26.3', checkTimeoutInterval: 60000 })
    const cs = []
    cb._client.on('packet', (d, meta) => { if (meta.name === 'open_window') cs.push({ t: Date.now(), title: strip(plain(d.windowTitle)) }) })
    cb.on('resourcePack', () => { try { cb.acceptResourcePack() } catch {} })
    const ow = cb._client.write.bind(cb._client)
    cb._client.write = (n, d) => { if (!/position|look|keep_alive|tick_end|player_loaded|client_tick|chunk_batch|resource_pack|settings/.test(n)) console.log(`  客→ ${n} ${JSON.stringify(d, (k, v) => typeof v === "bigint" ? String(v) : v).slice(0, 120)}`); return ow(n, d) }
    try {
      await new Promise((res, rej) => { cb.once('spawn', res); setTimeout(() => rej(new Error('客が入れない')), 90000) })
      await sleep(15000)
      while (cb.currentWindow) { cb.closeWindow(cb.currentWindow); await sleep(1500) }
      cb.chat(`/tp @s ${bp.x - 1.5} ${bp.y} ${bp.z + 0.5}`)
      await sleep(2500)
      const tb = cb.blockAt(bp.offset(0, 1, 0))
      const tc = Date.now()
      console.log(`  客の位置 ${cb.entity.position}・ブロック ${tb && tb.position}・距離 ${tb && cb.entity.position.distanceTo(tb.position.offset(0.5, 0.5, 0.5)).toFixed(2)}・画面 ${cb.currentWindow ? 'あり' : 'なし'}`)
      await cb.lookAt(tb.position.offset(0.5, 0.5, 0.5), true)
      await cb.activateBlock(tb).catch((e) => console.log('  客が使う: ' + e.message))
      const end2 = Date.now() + 6000
      while (Date.now() < end2 && !cs.some((x) => x.t >= tc)) await sleep(200)
      // 樽そのものを使う（何か届くかの比べ）
      const tc2 = Date.now()
      await cb.activateBlock(cb.blockAt(bp)).catch((e) => console.log('  客が樽を使う: ' + e.message))
      await sleep(3000)
      console.log(`  客が樽を使ったあと: 画面 ${cs.filter((x) => x.t >= tc2).map((x) => x.title.slice(0, 40)).join(' / ') || 'なし'}・currentWindow ${cb.currentWindow ? cb.currentWindow.type : 'なし'}`)
      const got = cs.find((x) => x.t >= tc)
      if (got) { ok(`客が使うと「${got.title.slice(0, 120)}」`); await sleep(800); const w = cb.currentWindow; if (w) { console.log(`  客の画面の行: ${w.slots.map((it, i) => [i, itemName(it)]).filter((x) => x[1]).slice(0, 12).map((x) => `[${x[0]}]${x[1]}`).join(' | ')}`); for (const it of w.slots.filter(Boolean).slice(0, 4)) { const lo = (it.components || []).find((c) => c.type === 'lore'); if (lo) { const ls = (Array.isArray(lo.data) ? lo.data : []).map((l) => JSON.stringify(nbtPlain(l))); console.log(`  説明文 ${itemName(it)}: ${ls.join(' / ').slice(0, 300)}`); if (ls.some((l) => /rawtext|\\n/.test(l))) ng(`説明文に JSON か改行が出る: ${ls.join(' / ').slice(0, 200)}`) } } } } else ng(`客が使っても画面が出ない（上は ${tb && tb.name}）`)
    } catch (e) { ng('客: ' + e.message) }
    cb.quit()
  }

  // 5. ゲート（運営のコマンドで E 級を出し、触る）
  t0 = Date.now()
  const before = new Set(Object.keys(b.entities))
  b.chat('/scriptevent karoearth:gate_create E normal')
  await sleep(6000)
  const c3 = chat.filter((x) => x.t >= t0)
  console.log(`  ゲートのチャット: ${c3.map((x) => x.s).join(' / ').slice(0, 300) || 'なし'}`)
  const fresh = Object.values(b.entities).filter((e) => !before.has(String(e.id)) && e !== b.entity)
  console.log(`  新しい物: ${fresh.map((e) => `${e.name || e.type}@${e.position.floored()}`).join(' ').slice(0, 300)}`)
  const gate = fresh.sort((x, y) => x.position.distanceTo(b.entity.position) - y.position.distanceTo(b.entity.position))[0]
  if (!gate) ng('ゲートが見えない')
  else {
    const p0 = b.entity.position.clone()
    await b.lookAt(gate.position.offset(0, 1, 0))
    t0 = Date.now()
    b.chat(`/tp @s ${gate.position.x.toFixed(1)} ${gate.position.y.toFixed(1)} ${(gate.position.z - 1.5).toFixed(1)}`)
    await sleep(1500)
    await b.activateEntity(gate).catch((e) => console.log('  触る: ' + e.message))
    b.attack(gate)
    await sleep(8000)
    const sc = screens.filter((x) => x.t >= t0)
    const c4 = chat.filter((x) => x.t >= t0)
    console.log(`  ゲートを触ったあと: 画面 ${sc.map((x) => x.title.slice(0, 60)).join(' / ') || 'なし'}・チャット ${c4.map((x) => x.s).join(' / ').slice(0, 200) || 'なし'}・位置 ${p0.floored()} → ${b.entity.position.floored()}・次元 ${b.game.dimension}`)
    if (sc.length) { ok(`ゲート: 画面が出た「${sc[0].title.slice(0, 80)}」`); await sleep(500); show('ゲート') } else if (b.entity.position.distanceTo(p0) > 50) ok('ゲート: 入った（遠くへ移った）'); else ng('ゲートを触っても何も起きない')
  }
  end(b)
}
function end (b) { console.log('おわり'); b.quit(); setTimeout(() => process.exit(0), 500) }
main().catch((e) => { ng(e.message); process.exit(1) })
