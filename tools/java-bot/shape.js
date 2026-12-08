// 独自ブロックの当たりの形の試験（tools/java-rp/shape_pools.py）。Java の bot を独自ブロックの上へ落として立つ高さを測り、
// 横から歩いて当たるかを見る。統合版の collision_box の高さ（画素）と近いか（±5 画素）を見る。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/shape.js <host> <port> <名前=統合版の高さ,…>（高さ 0 は当たり無し）
'use strict'
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')
const [host, portS, listS = ''] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

;(async () => {
  const b = mineflayer.createBot({ host, port: Number(portS), username: 'ShapeBot', version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 })
  const cmd = async (l, ms = 400) => { b.chat(l); await sleep(ms) }
  try {
    await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))) }), 90000, 'spawn')
    await withTimeout(b.waitForChunksToLoad(), 60000, 'チャンク')
    await cmd('/gamemode survival')
    const p = b.entity.position.floored()
    const y0 = p.y + 3
    await cmd(`/fill ${p.x - 2} ${y0 - 1} ${p.z - 2} ${p.x + 12} ${y0 + 4} ${p.z + 2} air`)
    await cmd(`/fill ${p.x - 2} ${y0 - 1} ${p.z - 2} ${p.x + 12} ${y0 - 1} ${p.z + 2} stone`)
    for (const it of listS.split(',').filter(Boolean)) {
      const [name, hs] = it.split('=')
      const want = Number(hs)
      const at = { x: p.x + 5, y: y0, z: p.z }
      // 作物は耕地の上でないと置けない（統合版の決まり）
      if (/crop/.test(name)) await cmd(`/setblock ${at.x} ${at.y - 1} ${at.z} farmland`)
      await cmd(`/setblock ${at.x} ${at.y} ${at.z} ${name}`, 1200)
      const blk = b.blockAt(new Vec3(at.x, at.y, at.z))
      // 上に落とす
      await cmd(`/tp @s ${at.x + 0.5} ${at.y + 1.5} ${at.z + 0.5}`, 2500)
      const stand = Math.round((b.entity.position.y - at.y) * 16)
      const ws = want <= 1 ? 0 : want
      const msg = `${name}: 統合版の高さ ${want}・Java（${blk && blk.name}）で立つ高さ ${stand}`
      if (!blk || blk.name === 'air') ng(`${name}: 置けていない（Java で ${blk && blk.name}）`)
      else if (Math.abs(stand - ws) <= 5) ok(msg); else ng(msg)
      // 横から歩いて当たるか（高さ 10 画素以上なら当たる・当たり無しなら通り抜ける）
      await cmd(`/tp @s ${at.x - 1.5} ${at.y} ${at.z + 0.5} -90 0`, 1500)
      b.setControlState('forward', true)
      await sleep(1500)
      b.setControlState('forward', false)
      const x = b.entity.position.x
      const through = x > at.x + 1
      const blocked = x < at.x + 0.1
      const climbed = b.entity.position.y > at.y + 0.05
      const m2 = `${name}: 横から歩くと x ${x.toFixed(2)}・y ${(b.entity.position.y - at.y).toFixed(2)}（${through ? '通り抜け' : blocked ? '当たって止まる' : climbed ? '上に乗った' : '中'}）`
      if (want === 0 ? through : want >= 10 ? blocked : (climbed || through || blocked)) ok(m2); else ng(m2)
      await cmd(`/setblock ${at.x} ${at.y} ${at.z} air`)
      await cmd(`/setblock ${at.x} ${at.y - 1} ${at.z} stone`)
      await cmd(`/tp @s ${p.x + 0.5} ${y0} ${p.z + 0.5}`, 800)
    }
  } catch (e) { ng(e.message) }
  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  b.quit(); await sleep(300); process.exit(failed ? 1 : 0)
})()
