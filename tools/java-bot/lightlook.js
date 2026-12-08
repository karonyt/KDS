// 光る独自ブロックの周りが Java でも明るいか（src/java/addon_light.rs）。置いたあと、2 ブロック横のブロックの光（block light）を見る。
// 置いた直後の LIGHT_UPDATE と、入り直したとき（チャンクの光の配列）の両方。壊したら暗く戻るかも見る。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/lightlook.js <host> <port> <光るブロック>=<明るさ>,…
'use strict'
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')
const [host, portS, listS = ''] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])
// 光の配列（map_chunk・update_light）から (x,y,z) の block light を読む（mineflayer は 26.3 の光を読まないので自分で）
const light = new Map() // "cx,cz" → { mask: [section…], arrays }
const bits = (mask) => {
  // 26.3 の BitSet は長さつきのバイト列（バイト i のビット k = 区切り i*8+k）
  const out = []
  const buf = mask && mask.data ? mask.data : mask || []
  for (let i = 0; i < buf.length; i++) for (let k = 0; k < 8; k++) if ((buf[i] >> k) & 1) out.push(i * 8 + k)
  return out
}
let dbg = 0
const onLight = (d) => {
  if (process.env.LDEBUG && dbg++ < 2) console.log('光', Object.keys(d).join(','), JSON.stringify(d.blockLightMask, (k, v) => typeof v === 'bigint' ? v.toString() : v), (d.blockLight || []).length, d.blockLight && d.blockLight[0] && d.blockLight[0].length)
  const key = `${d.x ?? d.chunkX},${d.z ?? d.chunkZ}`
  const secs = bits(d.blockLightMask)
  const cur = light.get(key) || {}
  secs.forEach((s, i) => { cur[s] = d.blockLight[i] })
  for (const s of bits(d.emptyBlockLightMask)) cur[s] = null
  light.set(key, cur)
}
const blockLight = (pos) => {
  const cur = light.get(`${Math.floor(pos.x / 16)},${Math.floor(pos.z / 16)}`)
  if (!cur) return -1
  const s = Math.floor((pos.y + 64) / 16) + 1
  const arr = cur[s]
  if (!arr) return 0
  const idx = ((pos.y & 15) << 8) | ((pos.z & 15) << 4) | (pos.x & 15)
  return (arr[idx >> 1] >> ((idx & 1) * 4)) & 15
}
const join = () => {
  const b = mineflayer.createBot({ host, port: Number(portS), username: 'LightBot', version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 })
  b._client.on('map_chunk', onLight)
  b._client.on('update_light', onLight)
  return withTimeout(new Promise((res, rej) => { b.once('spawn', () => res(b)); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))) }), 90000, 'spawn')
}

;(async () => {
  let b
  try {
    b = await join()
    await withTimeout(b.waitForChunksToLoad(), 60000, 'チャンク')
    const p = b.entity.position.floored()
    let i = 0
    for (const it of listS.split(',').filter(Boolean)) {
      const [name, ls] = it.split('=')
      const want = Number(ls)
      const at = p.offset(3, 1, 3 + i * 6)
      i++
      const near = at.offset(2, 0, 0)
      b.chat(`/setblock ${at.x} ${at.y} ${at.z} ${name}`)
      await sleep(2500)
      const l1 = blockLight(near)
      // バニラの光るブロックは比べるためだけ（クライアントが自分で照らすので、置いた・壊したときは光を送らない）
      const vanilla = name.startsWith('minecraft:')
      if (vanilla) { /* 入り直したあとだけ見る */ } else if (l1 >= want - 3) ok(`${name}: 置いた直後 2 ブロック横の光 ${l1}（${want - 2} のはず）`); else ng(`${name}: 置いた直後 2 ブロック横の光 ${l1}（${want - 2} のはず）`)
      b.quit(); await sleep(1500)
      light.clear()
      b = await join()
      await withTimeout(b.waitForChunksToLoad(), 60000, 'チャンク')
      await sleep(1000)
      const l2 = blockLight(near)
      if (l2 >= want - 3) ok(`${name}: 入り直したあと（チャンクの光）${l2}`); else ng(`${name}: 入り直したあと（チャンクの光）${l2}`)
      b.chat(`/setblock ${at.x} ${at.y} ${at.z} air`)
      await sleep(2500)
      const l3 = blockLight(near)
      if (vanilla) { /* 見ない */ } else if (l3 < want - 3) ok(`${name}: 壊したあと ${l3}`); else ng(`${name}: 壊したあとも明るい ${l3}`)
    }
  } catch (e) { ng(e.message) }
  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  if (b) b.quit(); await sleep(300); process.exit(failed ? 1 : 0)
})()
