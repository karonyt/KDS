// 樽ショップの客を Java の人がやる（店主は統合版の gt-join が agent-earthplay の steps/shop-owner.txt で、自国の土地に店を出す）。
// 店（-250 52 -522）を使う → 品の画面 → 品を押す → 確かめの画面 → 買う、で持ち物にダイヤ 10 個・お金が減るか。説明文（lore）に JSON や改行が出ないかも見る。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/shopbuyer.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')
const nbt = require('prismarine-nbt')
const { Vec3 } = require('vec3')
const [host, portS] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const plain = (c) => {
  if (c == null) return ''
  if (typeof c === 'string') { try { return plain(JSON.parse(c)) } catch { return c } }
  if (Array.isArray(c)) return c.map(plain).join('')
  if (typeof c === 'object') {
    if (c.type && c.value !== undefined) return plain(nbt.simplify(c))
    let s = c.text ?? c[''] ?? c.translate ?? ''
    if (c.extra) s += plain(c.extra)
    if (c.with) s += ' ' + plain(c.with)
    return s
  }
  return String(c)
}
const strip = (s) => String(s ?? '').replace(/§./g, '').trim()
const comp = (it, t) => (it && it.components || []).find((c) => c.type === t)
const nameOf = (it) => { if (!it) return ''; const c = comp(it, 'custom_name') || comp(it, 'item_name'); return c ? strip(plain(c.data)) : it.name }
const loreOf = (it) => { const c = comp(it, 'lore'); return c && Array.isArray(c.data) ? c.data.map((l) => strip(plain(l))) : [] }

async function main () {
  const b = mineflayer.createBot({ host, port: Number(portS), username: 'JBuyer', auth: 'offline', version: '26.3', checkTimeoutInterval: 60000 })
  const wins = []
  const chat = []
  b._client.on('open_window', (d) => wins.push({ t: Date.now(), title: strip(plain(d.windowTitle)) }))
  b._client.on('system_chat', (d) => chat.push(strip(plain(d.content))))
  b.on('resourcePack', () => { try { b.acceptResourcePack() } catch {} })
  await new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error(JSON.stringify(r)))); setTimeout(() => rej(new Error('入れない')), 120000) })
  console.log('  客が入った')
  await sleep(8000)
  while (b.currentWindow) { b.closeWindow(b.currentWindow); await sleep(1500) }
  b.chat('/scriptevent karo:add 100000'); await sleep(1000)
  b.chat('/tp @s -248 51 -524'); await sleep(3000)
  // 店主が品を入れ終わるまで（shop-owner.txt は入ってから 30 秒ほどで品を入れる）
  await sleep(Number(process.env.BUYER_WAIT || 35000))
  b.chat('/money'); await sleep(1500)
  const money0 = chat.slice(-3).join(' ')
  const sb = new Vec3(-250, 52, -522)
  const t0 = Date.now()
  await b.lookAt(sb.offset(0.5, 0.5, 0.5), true)
  await b.activateBlock(b.blockAt(sb)).catch((e) => console.log('  使う: ' + e.message))
  const end = Date.now() + 8000
  while (Date.now() < end && !wins.some((w) => w.t >= t0)) await sleep(200)
  await sleep(800)
  const w1 = wins.find((w) => w.t >= t0)
  if (!w1 || !b.currentWindow) { ng(`店を使っても画面が出ない（チャット: ${chat.slice(-3).join(' | ')}）`); b.quit(); return }
  ok(`店の画面「${w1.title.slice(0, 80)}」`)
  const slots = b.currentWindow.slots.map((it, i) => ({ i, it })).filter((x) => x.it && x.i < b.currentWindow.inventoryStart)
  console.log(`  行: ${slots.slice(0, 16).map((x) => `[${x.i}]${nameOf(x.it)}`).join(' | ')}`)
  for (const x of slots.slice(0, 16)) {
    const lo = loreOf(x.it)
    if (lo.some((l) => /rawtext|\n/.test(l))) ng(`説明文に JSON か改行: [${x.i}] ${lo.join(' / ').slice(0, 200)}`)
  }
  // 品（ダイヤ）を押す
  const pick = slots.find((x) => /diamond|ダイヤ|1000|\$/i.test(nameOf(x.it) + ' ' + loreOf(x.it).join(' ') + ' ' + x.it.name))
  if (!pick) { ng('品の行が見つからない'); b.quit(); return }
  console.log(`  押す: [${pick.i}] ${nameOf(pick.it)} / ${loreOf(pick.it).join(' / ').slice(0, 160)}`)
  const t1 = Date.now()
  await b.clickWindow(pick.i, 0, 0).catch((e) => console.log('  押す: ' + e.message))
  const end2 = Date.now() + 8000
  while (Date.now() < end2 && !wins.some((w) => w.t >= t1)) await sleep(200)
  await sleep(800)
  const w2 = wins.find((w) => w.t >= t1)
  if (!w2 || !b.currentWindow) { ng(`品を押しても次の画面が出ない（チャット: ${chat.slice(-3).join(' | ')}）`); b.quit(); return }
  ok(`次の画面「${w2.title.slice(0, 80)}」`)
  const s2 = b.currentWindow.slots.map((it, i) => ({ i, it })).filter((x) => x.it && x.i < b.currentWindow.inventoryStart)
  console.log(`  行: ${s2.slice(0, 16).map((x) => `[${x.i}]${nameOf(x.it)} {${loreOf(x.it).join(' / ').slice(0, 80)}}`).join(' | ')}`)
  for (const x of s2.slice(0, 16)) {
    const lo = loreOf(x.it)
    if (lo.some((l) => /rawtext|\n/.test(l))) ng(`説明文に JSON か改行: [${x.i}] ${lo.join(' / ').slice(0, 200)}`)
  }
  // 確かめの画面（CustomForm: 数の slider と送信。送信は下の行のまん中＝持ち物の所まで使った 9 段目）。ActionForm なら最初の行
  const all2 = b.currentWindow.slots.map((it, i) => ({ i, it })).filter((x) => x.it)
  console.log(`  全部の行: ${all2.filter((x) => nameOf(x.it)).map((x) => `[${x.i}]${nameOf(x.it).slice(0, 30)}`).join(' | ').slice(0, 600)}`)
  const submit = all2.find((x) => /送信|submit/i.test(nameOf(x.it))) || all2.find((x) => x.i === 13) || all2.find((x) => nameOf(x.it))
  const t2 = Date.now()
  console.log(`  押す: [${submit.i}] ${nameOf(submit.it)}`)
  await b.clickWindow(submit.i, 0, 0).catch((e) => console.log('  押す: ' + e.message))
  await sleep(6000)
  console.log(`  そのあとの画面: ${wins.filter((w) => w.t >= t2).map((w) => w.title.slice(0, 40)).join(' / ') || 'なし'}・チャット: ${chat.slice(-4).join(' | ').slice(0, 300)}`)
  while (b.currentWindow) { b.closeWindow(b.currentWindow); await sleep(1000) }
  const dia = b.inventory.items().filter((i) => i.name === 'diamond').reduce((a, i) => a + i.count, 0)
  for (const it of b.inventory.items().filter((i) => i.name === 'diamond')) {
    const lo = loreOf(it)
    console.log(`  買ったダイヤの説明文: ${JSON.stringify(lo)}`)
    if (lo.some((l) => /rawtext|\n/.test(l))) ng(`買った物の説明文に JSON か改行: ${JSON.stringify(lo).slice(0, 200)}`)
  }
  if (dia >= 10) ok(`ダイヤ ${dia} 個が持ち物に入った`); else ng(`ダイヤが入らない（${dia} 個）・持ち物 ${b.inventory.items().map((i) => i.name + 'x' + i.count).join(',')}`)
  b.chat('/money'); await sleep(1500)
  console.log(`  お金: 前 ${money0} → 後 ${chat.slice(-3).join(' ')}`)
  b.quit()
}
main().then(() => { console.log(failed ? `NG ${failed}` : '全部OK'); process.exit(failed ? 1 : 0) }).catch((e) => { console.log('確認NG', e.message); process.exit(1) })
