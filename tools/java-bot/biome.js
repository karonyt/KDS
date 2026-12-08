// 独自バイオームの試験（JAVA-PARITY.md A7・src/java/biome_reg.rs）: Java の bot で入り、
// configuration の minecraft:worldgen/biome に独自バイオーム（mc:…）が中身つきで来るか・入れたか（クライアントが読めたか）・
// 読み込んだチャンクにその番号があるかを見る。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/biome.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')
const [host, portS] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

;(async () => {
  const b = mineflayer.createBot({ host, port: Number(portS), username: 'BiomeBot', version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 })
  let entries = null
  b._client.on('registry_data', (d) => { if (/worldgen\/biome$/.test(d.id || d.registryId || '')) entries = d.entries })
  try {
    await Promise.race([new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), sleep(90000).then(() => { throw new Error('spawn が来ない') })])
    ok('入れた（独自バイオームの中身つきのレジストリを読めた）')
    if (!entries) { ng('biome のレジストリが来ない'); return }
    const custom = entries.map((e, i) => ({ i, key: e.key, has: e.value !== undefined && e.value !== null })).filter((e) => !String(e.key).startsWith('minecraft:'))
    if (custom.length && custom.every((e) => e.has)) ok(`独自バイオーム ${custom.length} 個（中身つき）: ${custom.map((e) => `${e.key}=${e.i}`).join(' ')}`); else ng(`独自バイオーム: ${JSON.stringify(custom)}`)
    if (custom.length) console.log(`  1 つ目の中身: ${JSON.stringify(entries[custom[0].i].value).slice(0, 400)}`)
    await sleep(5000)
    // 読み込んだチャンクのバイオーム（4×4×4 ごと）
    const ids = new Set(custom.map((e) => e.i))
    const found = {}
    const p = b.entity.position.floored()
    for (let x = -64; x <= 64; x += 4) for (let z = -64; z <= 64; z += 4) for (let y = -32; y <= 32; y += 8) {
      const q = p.offset(x, y, z)
      const bl = b.blockAt(q)
      if (bl && ids.has(bl.biome && bl.biome.id)) found[bl.biome.id] = (found[bl.biome.id] || 0) + 1
    }
    const n = Object.values(found).reduce((a, c) => a + c, 0)
    if (n) ok(`チャンクに独自バイオーム: ${JSON.stringify(found)}`); else console.log('  （近くのチャンクに独自バイオームは無かった）')
  } catch (e) { ng(e.message) } finally {
    console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
    b.quit(); await sleep(300); process.exit(failed ? 1 : 0)
  }
})()
