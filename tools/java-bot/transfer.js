// Java 版のサーバー移動（中継・src/java/proxy.rs）の試験。ロビー役（中継元）と行き先役（KARO_JAVA_BACKEND=1）の KDS を
// 起こしておき、それぞれのコンソールの fifo へコマンドを書いて動かす。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/transfer.js <host> <ロビーの Java の口> <ロビーの fifo> <行き先の fifo> <試験> [名前]
//   試験: roundtrip（ロビー→行き先→ロビー→行き先→ロビー・持ち物と位置）| dup（行き先にいる間に同じ名前で入り直す）
//         | quit（移動の途中で抜ける）| down（行き先が止まっている）| lost（行き先にいる間に行き先が止まる）
//         | direct（行き先の口へ直接つなぐ。<ロビーの Java の口> に行き先の口を渡す）
'use strict'
const fs = require('fs')
const mineflayer = require('mineflayer')

const [host, portS, fifoL, fifoE, test = 'roundtrip', name = 'JBot'] = process.argv.slice(2)
const port = Number(portS)
let failed = 0
const t0 = Date.now()
const ts = () => ((Date.now() - t0) / 1000).toFixed(1).padStart(6)
const ok = (m) => console.log(`${ts()} 確認OK ${m}`)
const ng = (m) => { failed++; console.log(`${ts()} 確認NG ${m}`) }
const log = (m) => console.log(`${ts()} ${m}`)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const con = (f, c) => { log(`コンソール ${f === fifoL ? 'ロビー' : '行き先'}: ${c}`); fs.appendFileSync(f, c + '\n') }
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

function bot (n = name) {
  const b = mineflayer.createBot({ host, port, username: n, version: '26.3', auth: 'offline', checkTimeoutInterval: 90000, respawn: false })
  b.logins = 0
  b.reconfigs = 0
  b.chats = []
  b._client.on('login', () => { b.logins++ })
  b._client.on('start_configuration', () => { b.reconfigs++; log(`${n}: START_CONFIGURATION`) })
  b._client.on('system_chat', (p) => { const t = JSON.stringify(p.content); b.chats.push(t); log(`${n}: chat ${t.slice(0, 200)}`) })
  b.on('kicked', (r) => log(`${n}: kicked ${JSON.stringify(r).slice(0, 200)}`))
  b.on('end', (r) => log(`${n}: end ${r}`))
  b.on('error', (e) => log(`${n}: error ${e.message}`))
  return b
}

// n 回目の login（play）とそのあとの位置が来るまで待つ
async function waitLogin (b, n, ms = 30000) {
  await withTimeout((async () => { while (b.logins < n) await sleep(100) })(), ms, `login ${n} 回目`)
  // 位置（player_position）と持ち物が届くまで
  await sleep(2500)
}

const count = (b, item) => b.inventory.items().filter((i) => i.name === item).reduce((a, i) => a + i.count, 0)
const pos = (b) => b.entity.position.clone()

async function walk (b, ms = 1200) {
  b.setControlState('forward', true)
  await sleep(ms)
  b.setControlState('forward', false)
  await sleep(1200)
}

// 戻ったサーバーで動ける（前に壁があっても通るように 4 方向を試す）
async function canWalk (b) {
  for (const d of ['forward', 'back', 'left', 'right']) {
    const q0 = pos(b)
    b.setControlState(d, true); b.setControlState('jump', true)
    await sleep(1000)
    b.setControlState(d, false); b.setControlState('jump', false)
    await sleep(800)
    if (pos(b).distanceTo(q0) > 0.8) return `${d}: ${q0.floored()} → ${pos(b).floored()}`
  }
  return null
}

async function roundtrip () {
  const b = bot()
  await waitLogin(b, 1)
  ok(`ロビーに入った: 位置 ${pos(b).floored()}`)
  con(fifoL, `clear @a`)
  con(fifoL, `give @a diamond 5`)
  await sleep(1500)
  await walk(b)
  const pL = pos(b)
  log(`ロビーの位置 ${pL} ・ダイヤ ${count(b, 'diamond')}`)
  if (count(b, 'diamond') !== 5) ng(`ロビーでダイヤ 5 個を持てていない（${count(b, 'diamond')}）`)
  // ロビー → 行き先
  con(fifoL, `transfer @a play.test 19133`)
  await waitLogin(b, 2)
  if (b.reconfigs >= 1) ok(`行き先へ移った（切れずに START_CONFIGURATION→login・${b.reconfigs} 回目）・位置 ${pos(b).floored()}・ダイヤ ${count(b, 'diamond')}`)
  else ng('START_CONFIGURATION が来ていない')
  con(fifoE, `clear @a`)
  con(fifoE, `give @a emerald 3`)
  await sleep(1500)
  b.setControlState('back', true); await sleep(1000); b.setControlState('back', false); await sleep(1200)
  const pE = pos(b)
  log(`行き先の位置 ${pE} ・エメラルド ${count(b, 'emerald')}`)
  // 行き先 → ロビー
  con(fifoE, `transfer @a play.test 19132`)
  await waitLogin(b, 3)
  const back = pos(b)
  if (count(b, 'diamond') === 5 && count(b, 'emerald') === 0) ok(`ロビーへ戻った: ダイヤ ${count(b, 'diamond')}（ロビーの持ち物が戻った）`)
  else ng(`ロビーへ戻ったが持ち物が違う: ダイヤ ${count(b, 'diamond')}・エメラルド ${count(b, 'emerald')}`)
  if (back.distanceTo(pL) < 1.5) ok(`ロビーの位置が保たれた: ${back}（抜けたとき ${pL}）`)
  else ng(`ロビーの位置が違う: ${back}（抜けたとき ${pL}）`)
  await walk(b, 600)
  // もう一度 行き先へ
  con(fifoL, `transfer @a play.test 19133`)
  await waitLogin(b, 4)
  const p2 = pos(b)
  if (count(b, 'emerald') === 3 && count(b, 'diamond') === 0) ok(`2 回目の行き先: エメラルド ${count(b, 'emerald')}（行き先の持ち物が戻った）`)
  else ng(`2 回目の行き先の持ち物が違う: ダイヤ ${count(b, 'diamond')}・エメラルド ${count(b, 'emerald')}`)
  if (p2.distanceTo(pE) < 1.5) ok(`行き先の位置が保たれた: ${p2}（抜けたとき ${pE}）`)
  else ng(`行き先の位置が違う: ${p2}（抜けたとき ${pE}）`)
  // 行き先の中で移動を頼む（同じ行き先）
  con(fifoE, `transfer @a earth 0`)
  await sleep(1500)
  // 名前で戻る（port 0）
  con(fifoE, `transfer @a lobby 0`)
  await waitLogin(b, 5)
  if (count(b, 'diamond') === 5) ok('名前（lobby 0）でロビーへ戻った')
  else ng(`名前で戻れていない: ダイヤ ${count(b, 'diamond')}`)
  // ロビーで歩ける（ロビーの本体へ入力が届く）
  const w = await canWalk(b)
  if (w) ok(`戻ったロビーで歩けた ${w}`)
  else ng('戻ったロビーで歩けない')
  b.quit()
  await sleep(1500)
}

async function dup () {
  const b = bot()
  await waitLogin(b, 1)
  con(fifoL, `transfer @a play.test 19133`)
  await waitLogin(b, 2)
  log('行き先にいる。同じ名前で入り直す')
  let ended = false
  b.on('end', () => { ended = true })
  const c = bot()
  await waitLogin(c, 1)
  await sleep(2000)
  if (ended) ok(`前の接続は切られた（理由 ${b.chats.slice(-1)}）・新しい接続はロビーに入った`)
  else ng('前の接続が切れていない')
  con(fifoL, `transfer @a play.test 19133`)
  await waitLogin(c, 2)
  ok('新しい接続で行き先へ移れた')
  c.quit()
  await sleep(1500)
}

async function quit () {
  const b = bot()
  await waitLogin(b, 1)
  con(fifoL, `transfer @a play.test 19133`)
  await withTimeout((async () => { while (b.reconfigs < 1) await sleep(10) })(), 10000, 'START_CONFIGURATION')
  log('移動の途中（configuration）で抜ける')
  b._client.end('quit')
  await sleep(3000)
  const c = bot()
  await waitLogin(c, 1)
  ok('抜けたあと入り直せた（ロビー）')
  con(fifoL, `transfer @a play.test 19133`)
  await waitLogin(c, 2)
  ok('入り直して行き先へ移れた')
  log('行き先にいる間に抜ける')
  c.quit()
  await sleep(2500)
  const d = bot()
  await waitLogin(d, 1)
  ok('行き先にいる間に抜けたあと入り直せた')
  d.quit()
  await sleep(1500)
}

async function down () {
  // 行き先は止まっている前提（呼ぶ側が止める）
  const b = bot()
  await waitLogin(b, 1)
  con(fifoL, `transfer @a play.test 19133`)
  await sleep(4000)
  if (b.logins === 1 && b.chats.some((c) => c.includes('つながりません'))) ok('行き先が止まっているときはロビーに残り、知らせが出た')
  else ng(`行き先が止まっているとき: login ${b.logins}・chat ${b.chats.slice(-2)}`)
  b.quit()
  await sleep(1000)
}

async function lost () {
  // 行き先にいる間に、呼ぶ側が行き先を止める（KDS は止まるとき DISCONNECT を送る）。fifo へ stop を書く
  const b = bot()
  await waitLogin(b, 1)
  con(fifoL, `transfer @a play.test 19133`)
  await waitLogin(b, 2)
  let ended = false
  b.on('end', () => { ended = true })
  con(fifoE, 'stop')
  await sleep(6000)
  if (!ended && b.logins >= 3) ok(`行き先が止まった: 切れずにロビーへ戻った（login ${b.logins} 回目）`)
  else ng(`行き先が止まったあと: login ${b.logins}・ended ${ended}`)
  // 戻ったロビーで歩ける
  if (!ended) {
    const w = await canWalk(b)
    if (w) ok(`戻ったロビーで歩けた ${w}`)
    else ng('戻ったロビーで歩けない')
  }
  if (!ended) b.quit()
  await sleep(1000)
}

async function direct () {
  // 行き先の Java の口へ直接つなぐ（<ロビーの Java の口> の所に行き先の口を渡す）。入れないこと
  const b = bot()
  const r = await withTimeout(new Promise((res) => { b.once('spawn', () => res('spawn')); b.once('kicked', (k) => res('kicked ' + JSON.stringify(k))); b.once('end', (e) => res('end ' + e)) }), 15000, '直接')
  if (r.startsWith('kicked') && r.includes('直接')) ok(`直接つないだら断られた: ${r.slice(0, 160)}`)
  else ng(`直接つないだとき: ${r.slice(0, 160)}`)
  b.end()
}

async function migrate () {
  // 前の ID（java-<uuid>.dat）にダイヤ 5 個の保存を置いてある前提（呼ぶ側）。入ったら持っていること
  const b = bot()
  await waitLogin(b, 1)
  if (count(b, 'diamond') === 5) ok(`前の ID の保存を読めた: ダイヤ ${count(b, 'diamond')}・位置 ${pos(b).floored()}`)
  else ng(`前の ID の保存が読めていない: ダイヤ ${count(b, 'diamond')}`)
  b.quit()
  await sleep(1500)
}

const tests = { roundtrip, dup, quit, down, lost, direct, migrate }
;(async () => {
  try {
    await tests[test]()
  } catch (e) {
    ng(`例外: ${e.message}`)
  }
  console.log(`${ts()} 終わり 確認NG ${failed} 件`)
  process.exit(failed ? 1 : 0)
})()
