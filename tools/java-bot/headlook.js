// 頭にかぶる独自の物（map.json の head_model）が、防具の見た目の無い equippable（頭）つきで届くか（src/java/rpack.rs item）。
// 頭の枠へ入れて、ほかの人（2 人目）から見た装備（entity_equipment）にも同じ物が出るかも見る。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/headlook.js <host> <port> <頭の物,…>
'use strict'
const mineflayer = require('mineflayer')
const [host, portS, listS = ''] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])
const join = (name) => {
  const b = mineflayer.createBot({ host, port: Number(portS), username: name, version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 })
  return withTimeout(new Promise((res, rej) => { b.once('spawn', () => res(b)); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))) }), 90000, 'spawn')
}

;(async () => {
  let a, w
  try {
    a = await join('HeadA')
    w = await join('HeadW')
    await sleep(2000)
    const eq = []
    w._client.on('entity_equipment', (d) => eq.push(d))
    for (const id of listS.split(',').filter(Boolean)) {
      a.chat('/clear'); await sleep(400)
      a.chat(`/give @s ${id}`); await sleep(1500)
      const it = a.inventory.items()[0]
      const comps = JSON.stringify(it && it.components || [])
      const e = (it && it.components || []).find((c) => c.type === 'equippable')
      if (e && /head/.test(JSON.stringify(e.data)) && !/"model":"/.test(JSON.stringify(e.data))) ok(`${id}: equippable 頭・見た目なし（${JSON.stringify(e.data).slice(0, 120)}）`)
      else ng(`${id}: equippable が無い・違う ${comps.slice(0, 300)}`)
      if (!/item_model/.test(comps)) ng(`${id}: item_model が無い`)
      // 頭の枠（5）へ
      try { await a.equip(it, 'head') } catch (err) { ng(`${id}: 頭に着られない ${err.message}`) }
      await sleep(1500)
      const seen = eq.filter((d) => JSON.stringify(d).includes('item_model'))
      if (seen.length) ok(`${id}: ほかの人から頭の物が見える`); else ng(`${id}: ほかの人に頭の物が届かない（${eq.length} 件）`)
      eq.length = 0
    }
  } catch (e) { ng(e.message) }
  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  if (a) a.quit(); if (w) w.quit(); await sleep(300); process.exit(failed ? 1 : 0)
})()
