// earthplay の steps（tools/gt-join の earthplay モードと同じ書き方）を Java の人（mineflayer）で流す。
// Earth のフォームは Java ではチェストの画面（src/java/gui.rs）になるので、答えはこう読み替える:
//   ans if:<文字> idx:N   … 画面の題名か行の名前・説明に <文字> を含む画面が来たら、ボタン N を押す
//                          （チェストの形ならスロット N。行のフォームなら N 番目のボタンの行）
//   ans if:<文字> raw:[..] … CustomForm（送信のある画面）。値は既定のまま「送信」を押す（数を変える操作はまだ無い）
//   if:stack#NN は「数 NN の物が並ぶ画面」（gui.rs は stack#NN を物の数にして名前から消す）
// 使える行: sleep 秒・cmd /…・ans・useblock x y z [面]・place x y z [面]・holditem 名前・sneak 0|1・closewin・look・inv・mark・expect 文字
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/steps.js <host> <port> <steps.txt> [名前]
'use strict'
const fs = require('fs')
const mineflayer = require('mineflayer')
const nbt = require('prismarine-nbt')
const { Vec3 } = require('vec3')
const [host, portS, file, name = 'JSteps'] = process.argv.slice(2)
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
const nameOf = (it) => { if (!it) return ''; const c = comp(it, 'custom_name') || comp(it, 'item_name'); return c ? strip(plain(c.data)) : '' }
const loreOf = (it) => { const c = comp(it, 'lore'); return c && Array.isArray(c.data) ? c.data.map((l) => strip(plain(l))) : [] }

async function main () {
  const lines = fs.readFileSync(file, 'utf8').split('\n').map((l) => l.trim()).filter((l) => l && !l.startsWith('#'))
  const b = mineflayer.createBot({ host, port: Number(portS), username: name, auth: 'offline', version: '26.3', checkTimeoutInterval: 60000 })
  const chat = []
  let markAt = 0
  let title = ''
  b._client.on('system_chat', (d) => { const t = strip(plain(d.content)); chat.push({ t: Date.now(), s: t }); console.log(`  chat: ${t.slice(0, 200)}`) })
  b._client.on('open_window', (d) => { title = strip(plain(d.windowTitle)) })
  b.on('resourcePack', () => { try { b.acceptResourcePack() } catch {} })
  await new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error(JSON.stringify(r)))); setTimeout(() => rej(new Error('入れない')), 120000) })
  console.log(`  ${name} が入った`)
  await sleep(6000)
  while (b.currentWindow) { b.closeWindow(b.currentWindow); await sleep(1200) }
  // 答えの待ち行列（gt-join と同じく、来た画面に当たる最初の答えを使う）
  const answers = []
  let busy = false
  const view = (w) => {
    const slots = w.slots.map((it, i) => ({ i, it })).filter((x) => x.it && (nameOf(x.it) || x.i < w.inventoryStart))
    return { slots, text: [title, ...slots.map((x) => nameOf(x.it) + ' ' + loreOf(x.it).join(' '))].join(' | '), counts: slots.map((x) => x.it.count) }
  }
  const tryAnswer = async () => {
    const w = b.currentWindow
    if (!w || busy) return
    busy = true
    try {
      await sleep(600)
      const v = view(b.currentWindow || w)
      const custom = v.slots.some((x) => nameOf(x.it) === '送信')
      // 行のフォーム（ActionForm）は 1 行 9 スロットに同じ名前が並ぶ。チェストの形は 1 スロット 1 ボタン
      const byRow = new Map()
      for (const x of v.slots) { const n = nameOf(x.it); if (n && !/前へ|次へ|閉じる|送信/.test(n)) { const r = Math.floor(x.i / 9); const k2 = r + ':' + n; byRow.set(k2, (byRow.get(k2) || 0) + 1) } }
      const rowForm = [...byRow.values()].some((c) => c >= 5)
      const k = answers.findIndex((a) => {
        const m = /^stack#(\d+)/.exec(a.if)
        if (m) return !rowForm && !custom && v.slots.some((x) => nameOf(x.it) && x.it.count === Number(m[1]))
        if (a.raw) return custom
        return v.text.includes(a.if.replace(/^"|"$/g, ''))
      })
      console.log(`  画面「${title.slice(0, 60)}」${custom ? '（CustomForm）' : ''}: ${v.slots.filter((x) => nameOf(x.it)).slice(0, 12).map((x) => `[${x.i}]${nameOf(x.it).slice(0, 24)}${x.it.count > 1 ? 'x' + x.it.count : ''}`).join(' | ')}`)
      if (k < 0) {
        // 当たる答えが無い画面（入ったときの案内など）は閉じる（gt-join も答えない画面は閉じる）
        console.log('  （当たる答えが無い → 閉じる）')
        if (b.currentWindow) b.closeWindow(b.currentWindow)
        return
      }
      const a = answers.splice(k, 1)[0]
      let slot
      if (a.raw) slot = v.slots.find((x) => nameOf(x.it) === '送信').i
      else {
        // チェストの形はスロット N。行のフォームは N 番目のボタン（同じ名前の行をまとめて 1 つと数える）
        const chestLike = !rowForm
        if (chestLike) slot = a.idx
        else {
          const rows = []
          for (const x of v.slots) { const r = Math.floor(x.i / 9); if (!rows.includes(r) && nameOf(x.it) && !/前へ|次へ|閉じる/.test(nameOf(x.it))) rows.push(r) }
          slot = rows[a.idx] !== undefined ? rows[a.idx] * 9 : -1
        }
      }
      console.log(`  答える if:${a.if} ${a.raw ? 'raw（送信）' : 'idx:' + a.idx} → スロット ${slot}`)
      if (slot >= 0) await b.clickWindow(slot, 0, 0).catch((e) => console.log('  押す: ' + e.message))
    } finally { busy = false }
  }
  b._client.on('open_window', () => { setTimeout(tryAnswer, 300) })
  b._client.on('window_items', () => { setTimeout(tryAnswer, 300) })
  const at = (a) => new Vec3(Number(a[0]), Number(a[1]), Number(a[2]))
  for (const l of lines) {
    const [op, ...a] = l.split(/\s+/)
    const rest = l.slice(op.length).trim()
    console.log(`>> ${l}`)
    switch (op) {
      case 'sleep': await sleep(Number(a[0]) * 1000); break
      case 'cmd': b.chat(rest); await sleep(500); break
      case 'ans': {
        const m = /^if:("[^"]*"|\S+)\s+(idx:(\d+)|raw:(.*))$/.exec(rest)
        if (!m) { console.log('  読めない ans'); break }
        answers.push({ if: m[1], idx: m[3] !== undefined ? Number(m[3]) : undefined, raw: m[4] })
        break
      }
      case 'mark': markAt = Date.now(); break
      case 'expect': {
        const want = rest
        const end = Date.now() + 8000
        while (Date.now() < end && !chat.some((c) => c.t >= markAt && c.s.includes(want))) await sleep(300)
        if (chat.some((c) => c.t >= markAt && c.s.includes(want))) ok(`届く: ${want}`); else ng(`届かない: ${want}`)
        break
      }
      case 'useblock': {
        const p = at(a)
        await b.lookAt(p.offset(0.5, 0.5, 0.5), true)
        // 目から見える面を使う（いつも上の面だと、目がブロックの上より低いときチート対策の「見えない面」になる）
        const eye = b.entity.position.offset(0, b.entity.eyeHeight || 1.62, 0)
        const d = eye.minus(p.offset(0.5, 0.5, 0.5))
        const ax = [['x', Math.abs(d.x)], ['y', Math.abs(d.y)], ['z', Math.abs(d.z)]].sort((u, v) => v[1] - u[1])[0][0]
        const face = new Vec3(ax === 'x' ? Math.sign(d.x) : 0, ax === 'y' ? Math.sign(d.y) : 0, ax === 'z' ? Math.sign(d.z) : 0)
        await b.activateBlock(b.blockAt(p), face).catch((e) => console.log('  使う: ' + e.message))
        break
      }
      case 'place': {
        const p = at(a)
        await b.placeBlock(b.blockAt(p), new Vec3(0, 1, 0)).catch((e) => console.log('  置く: ' + e.message))
        break
      }
      case 'holditem': {
        const n = a[0].replace(/^minecraft:/, '')
        const it = b.inventory.items().find((i) => i.name === n || nameOf(i).includes(n))
        if (it) await b.equip(it, 'hand').catch((e) => console.log('  持つ: ' + e.message)); else console.log(`  持ち物に ${a[0]} が無い`)
        break
      }
      case 'sneak': b.setControlState('sneak', a[0] === '1'); break
      case 'closewin': if (b.currentWindow) b.closeWindow(b.currentWindow); break
      case 'look': console.log(`  位置 ${b.entity.position}・画面 ${b.currentWindow ? title.slice(0, 60) : 'なし'}・残りの答え ${answers.length}`); break
      case 'inv': console.log(`  持ち物: ${b.inventory.items().map((i) => `${nameOf(i) || i.name}x${i.count}`).join(', ')}`); break
      default: console.log(`  （Java では飛ばす: ${op}）`)
    }
  }
  b.quit()
}
main().then(() => { console.log(failed ? `NG ${failed}` : '終わり'); process.exit(failed ? 1 : 0) }).catch((e) => { console.log('確認NG', e.message); process.exit(1) })
