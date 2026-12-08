// Java の人のコマンドの候補に、アドオンのスクリプトの独自コマンド（makecountry:get・earth:warp など）が出るか（src/java/cmds.rs）。
// COMMANDS の根の名前を数え、BP のスクリプトに書かれた独自コマンドの名前（name: "ns:cmd"）と突き合わせる。
// 打ちかけの補完（COMMAND_SUGGESTION）と、1 つ打って返事が来るかも見る。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/cmdlook.js <host> <port> <BP のフォルダ> [待つ秒]
'use strict'
const mineflayer = require('mineflayer')
const fs = require('fs')
const path = require('path')

const [host, portS, bpDir, waitS] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

function scriptNames () {
  const set = new Set()
  for (const p of fs.readdirSync(bpDir)) {
    const d = path.join(bpDir, p, 'scripts')
    if (!fs.existsSync(d)) continue
    for (const f of fs.readdirSync(d)) {
      if (!f.endsWith('.js')) continue
      const s = fs.readFileSync(path.join(d, f), 'utf8')
      if (!s.includes('registerCommand')) continue
      for (const m of s.matchAll(/registerCommand\(\s*(?:commandInfo\(\s*)?\{\s*name:\s*"([a-z0-9_]+:[a-z0-9_]+)"/g)) set.add(m[1])
    }
  }
  return set
}

async function main () {
  const want = scriptNames()
  const b = mineflayer.createBot({ host, port: Number(portS), username: 'CmdLook', version: '26.3', auth: 'offline', checkTimeoutInterval: 300000 })
  let roots = []
  b._client.on('declare_commands', (d) => {
    const nodes = d.nodes
    roots = (nodes[d.rootIndex].children || []).map((i) => nodes[i]).map((n) => (n.extraNodeData && n.extraNodeData.name) || n.name).filter(Boolean)
  })
  const chats = []
  b.on('messagestr', (m) => chats.push(m))
  await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 120000, 'spawn')
  await sleep(Number(waitS || 10) * 1000)
  b.chat('/op CmdLook')
  await sleep(4000)
  const have = new Set(roots)
  const custom = roots.filter((x) => x.includes(':') && !x.startsWith('minecraft:'))
  console.log(`根の名前 ${roots.length}・名前空間つき ${custom.length}（例 ${custom.slice(0, 8).join(' ')}）`)
  const missing = [...want].filter((x) => !have.has(x))
  if (want.size && missing.length === 0) ok(`スクリプトの独自コマンド ${want.size} 個すべてが候補にある`)
  else if (want.size) ng(`スクリプトの独自コマンドのうち候補に無い ${missing.length}/${want.size}: ${missing.slice(0, 15).join(' ')}`)
  else ng('BP のスクリプトに独自コマンドが見つからない')
  // 名前空間なしの短い名前（統合版は makecountry:get を get とも打てる）
  const shortOk = [...want].filter((x) => have.has(x.split(':')[1])).length
  console.log(`  名前空間なしで候補にある ${shortOk}/${want.size}`)
  for (const t of ['makecountry:get', 'earth:warp']) if (want.has(t)) { if (have.has(t)) ok(`/${t} が候補にある`); else ng(`/${t} が候補に無い`) }

  // 打ちかけの補完（サーバーに聞く）
  const sug = (text) => new Promise((res) => {
    const id = Math.floor(Math.random() * 1e6)
    const on = (d) => { if (d.transactionId === id) { b._client.removeListener('tab_complete', on); res(d) } }
    b._client.on('tab_complete', on)
    b._client.write('tab_complete', { transactionId: id, text })
    setTimeout(() => { b._client.removeListener('tab_complete', on); res(null) }, 4000)
  })
  const s1 = await sug('/makecountry:get ')
  const m1 = s1 ? s1.matches.map((x) => x.match) : []
  if (m1.includes('@s')) ok(`/makecountry:get の 1 つ目の補完（人）: ${m1.slice(0, 6).join(' ')}`); else ng(`/makecountry:get の 1 つ目の補完: ${JSON.stringify(m1.slice(0, 6))}`)
  const s2 = await sug('/makecountry:get @s ')
  const m2 = s2 ? s2.matches.map((x) => x.match) : []
  if (m2.length > 5) ok(`/makecountry:get の 2 つ目の補完（物 ${m2.length} 個）: ${m2.slice(0, 4).join(' ')}`); else ng(`/makecountry:get の 2 つ目の補完: ${JSON.stringify(m2.slice(0, 6))}`)

  // 1 つ打って返事が来るか（名前空間つき）
  const n0 = chats.length
  b.chat('/makecountry:get')
  await sleep(3000)
  const got = chats.slice(n0)
  if (got.length && !got.some((m) => /Unknown command/.test(m))) ok(`/makecountry:get（引数なし）は独自コマンドとして読まれる: ${got[0].slice(0, 80)}`)
  else ng(`/makecountry:get（引数なし）の返事: ${JSON.stringify(got.slice(0, 3))}`)
  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  b.quit()
  await sleep(500)
  process.exit(failed ? 1 : 0)
}
main().catch((e) => { console.log('確認NG 例外', e.stack || e.message); process.exit(2) })
