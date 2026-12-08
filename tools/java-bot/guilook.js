// Earth のフォーム（/menu・/jobs・/shop など）が Java の人にチェストの画面（gui.rs）で出て、ボタンに絵（item_model）が付くか（JAVA-PARITY.md A4）。
// Java 用リソースパックを読み込んだ bot で、コマンドを 1 つずつ打ち、開いた窓の物を数える。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/guilook.js <host> <port> [コマンド...]（既定 /makecountry:menu /makecountry:jobs /makecountry:shop）
'use strict'
const mineflayer = require('mineflayer')

const [host, portS, ...cmds0] = process.argv.slice(2)
const cmds = cmds0.length ? cmds0 : ['/makecountry:menu', '/makecountry:jobs', '/makecountry:shop']
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

async function main () {
  const b = mineflayer.createBot({ host, port: Number(portS), username: 'GuiLook', version: '26.3', auth: 'offline', checkTimeoutInterval: 300000 })
  let packOffered = false
  b._client.on('add_resource_pack', () => { packOffered = true })
  const wins = []
  const dialogs = []
  b._client.on('open_window', (d) => wins.push({ id: d.windowId, title: JSON.stringify(d.windowTitle).slice(0, 60), items: null }))
  b._client.on('window_items', (d) => { const w = wins.find((x) => x.id === d.windowId); if (w) w.items = d.items })
  b._client.on('show_dialog', (d) => dialogs.push(d))
  await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 120000, 'spawn')
  if (packOffered) ok('Java のリソースパックが配られた'); else ng('Java のリソースパックが配られない（チェストの画面は出ない）')
  await sleep(10000)
  for (const c of cmds) {
    const n0 = wins.length; const d0 = dialogs.length
    b.chat(c)
    for (let i = 0; i < 40 && wins.length === n0 && dialogs.length === d0; i++) await sleep(250)
    await sleep(800)
    const w = wins[wins.length - 1]
    if (wins.length > n0 && w.items) {
      const all = w.items.filter((it) => it && it.itemCount > 0)
      // 部品 item_model の値（karo:… の絵・バニラの物）。透明・背景の物は数えない
      const models = all.flatMap((it) => [...JSON.stringify(it.components || it).matchAll(/"((?:karo|minecraft):[a-z0-9_/.\-]+)"/g)].map((m) => m[1]))
      const icons = [...new Set(models.filter((x) => !/transparent|blank|empty|^karo:gui|^minecraft:paper$/.test(x)))]
      console.log(`  ${c}: 物の名前 ${[...new Set(models)].slice(0, 12).join(' ')}`)
      // Earth の /menu・/jobs のボタンは統合版でも絵が無い（スクリプトが絵を付けていない）。絵を付けるフォーム（/shop）だけ絵を求める
      if (icons.length) ok(`${c}: チェストの画面・物 ${all.length}・絵 ${icons.length} 種（${icons.slice(0, 5).join(' ')}）`)
      else if (/shop/.test(c)) ng(`${c}: チェストの画面は出たがボタンの絵が無い（物 ${all.length}）`)
      else ok(`${c}: チェストの画面・物 ${all.length}（このフォームは統合版でも絵なし）`)
      b._client.write('close_window', { windowId: w.id })
    } else if (dialogs.length > d0) ng(`${c}: ダイアログで出た（チェストの画面にならない）`)
    else ng(`${c}: 何も開かない`)
    await sleep(1500)
  }
  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  b.quit()
  await sleep(500)
  process.exit(failed ? 1 : 0)
}
main().catch((e) => { console.log('確認NG 例外', e.stack || e.message); process.exit(2) })
