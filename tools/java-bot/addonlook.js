// アドオンの独自アイテム・独自ブロックの Java での見た目の試験（JAVA-PARITY.md I1・B1・A1）。
// earth-bp と Java の RP（KARO_JAVA_RP）で起こした本体に入り、独自アイテムを貰って item_model・名前（石でない）を、
// 独自ブロックを置いて Java の状態（石でない）を見る。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/addonlook.js <host> <port> <アイテム,…> <ブロック,…>
'use strict'
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')
const [host, portS, itemsS = 'mc:osechi', blocksS = 'mc:iron_board'] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

;(async () => {
  const b = mineflayer.createBot({ host, port: Number(portS), username: 'AddonBot', version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 })
  let packOffered = false
  b._client.on('add_resource_pack', () => { packOffered = true })
  b._client.on('resource_pack_send', () => { packOffered = true })
  try {
    await Promise.race([new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))) }), sleep(120000).then(() => { throw new Error('spawn が来ない') })])
    await sleep(3000)
    if (packOffered) ok('Java のリソースパックが配られた'); else ng('Java のリソースパックが配られない')
    b.chat('/gamemode creative'); await sleep(500)
    b.chat('/clear'); await sleep(500)
    for (const it of itemsS.split(',')) {
      b.chat(`/give @s ${it} 1`); await sleep(1500)
      const x = b.inventory.items().find((i) => i.name !== 'air')
      const comps = x && x.componentMap ? [...x.componentMap.keys()] : []
      const raw = JSON.stringify(x && (x.components || [])).slice(0, 300)
      if (x && x.name !== 'stone' && /item_model|custom_model_data/.test(raw + comps.join(','))) ok(`独自アイテム ${it}: ${x.name}・${raw.slice(0, 160)}`)
      else ng(`独自アイテム ${it}: ${x && x.name}・${raw}`)
      b.chat('/clear'); await sleep(500)
    }
    const p = b.entity.position.floored()
    for (const [i, bl] of blocksS.split(',').entries()) {
      const q = p.offset(2 + i, 0, 2)
      b.chat(`/setblock ${q.x} ${q.y} ${q.z} ${bl}`); await sleep(1500)
      const got = b.blockAt(new Vec3(q.x, q.y, q.z))
      if (got && got.name !== 'stone' && got.name !== 'air') ok(`独自ブロック ${bl}: Java の状態 ${got.name}（${got.stateId}）`); else ng(`独自ブロック ${bl}: ${got && got.name}`)
    }
  } catch (e) { ng(e.message) } finally {
    console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
    b.quit(); await sleep(300); process.exit(failed ? 1 : 0)
  }
})()
