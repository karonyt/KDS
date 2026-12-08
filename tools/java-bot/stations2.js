// 窓の試験 その 2（JAVA-PARITY.md I12 の残り: 醸造台・ビーコン・ホッパー・発射装置）。1 人の Java の bot で、
// 置いて開き、物を入れて動くか（醸造でポーションが変わる・ビーコンの効果が付く・ホッパーが下へ送る・発射装置が撃つ）を見る。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/stations2.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')
const [host, portS] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])
const NAME = 'StBot'

;(async () => {
  const b = mineflayer.createBot({ host, port: Number(portS), username: NAME, version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 })
  const cmd = async (l, ms = 400) => { b.chat(l); await sleep(ms) }
  const openAt = async (pos) => { const o = new Promise((res) => b.once('windowOpen', res)); await b.activateBlock(b.blockAt(pos)); return withTimeout(o, 5000, '窓が開く') }
  const put = async (w, n, dst, one) => {
    const src = w.slots.findIndex((it, i) => it && i >= w.inventoryStart && it.name === n)
    if (src < 0) throw new Error(`窓の持ち物に ${n} が無い（${w.slots.filter(Boolean).map((x) => x.name).join(',')}）`)
    await b.clickWindow(src, 0, 0)
    await b.clickWindow(dst, one ? 1 : 0, 0)
    if (one) await b.clickWindow(src, 0, 0)
    await sleep(300)
  }
  const effects = {}
  b._client.on('entity_effect', (d) => { if (d.entityId === b.entity.id) effects[d.effectId] = d })
  try {
    await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))) }), 90000, 'spawn')
    await withTimeout(b.waitForChunksToLoad(), 60000, 'チャンク')
    ok(`入れた ${b.entity.position}`)
    await cmd('/gamemode survival')
    await cmd('/clear')
    for (const it of ['blaze_powder 2', 'nether_wart 2', 'potion 1', 'iron_ingot 2', 'cobblestone 8', 'arrow 4']) await cmd(`/give .${NAME} ${it}`, 200)
    await sleep(1500)
    const p = b.entity.position.floored()

    // 醸造台: 燃料・ネザーウォート・水のビン → 奇妙なポーション
    const at = p.offset(2, 0, 0)
    await cmd(`/setblock ${at.x} ${at.y - 1} ${at.z} stone`)
    await cmd(`/setblock ${at.x} ${at.y} ${at.z} brewing_stand`, 1200)
    try {
      const w = await openAt(at)
      ok(`醸造台: 窓が開いた（${w.type}）`)
      // 0〜2 ビン・3 材料・4 燃料
      await put(w, 'blaze_powder', 4, true)
      await put(w, 'potion', 0)
      await put(w, 'nether_wart', 3, true)
      let r
      for (let i = 0; i < 40; i++) { r = w.slots[0]; if (r && JSON.stringify(r.components || []).includes('"potionId":3')) break; await sleep(1000) }
      const s = JSON.stringify(r && r.components || [])
      if (s.includes('"potionId":3')) ok(`醸造台: 水のビン → 奇妙なポーション（${s.slice(0, 120)}）`); else ng(`醸造台: 変わらない ${r && r.name} ${s.slice(0, 200)}`)
      b.closeWindow(w); await sleep(400)
    } catch (e) { ng(`醸造台: ${e.message}`) }
    await cmd(`/setblock ${at.x} ${at.y} ${at.z} air`)

    // ビーコン: 鉄ブロック 3×3 の上 → 鉄インゴットを払って移動速度
    const bc = p.offset(-4, 1, 0)
    await cmd(`/fill ${bc.x - 1} ${bc.y - 1} ${bc.z - 1} ${bc.x + 1} ${bc.y - 1} ${bc.z + 1} iron_block`)
    await cmd(`/fill ${bc.x} ${bc.y + 1} ${bc.z} ${bc.x} ${bc.y + 40} ${bc.z} air`)
    await cmd(`/setblock ${bc.x} ${bc.y} ${bc.z} beacon`, 4000)
    try {
      await b.lookAt(bc.offset(0.5, 0.5, 0.5), true)
      const w = await openAt(bc)
      ok(`ビーコン: 窓が開いた（${w.type}）`)
      await put(w, 'iron_ingot', 0, true)
      b._client.write('set_beacon_effect', { primary_effect: 0, secondary_effect: undefined })
      await sleep(800)
      b.closeWindow(w)
      for (let i = 0; i < 10 && !effects[0] && !effects[1]; i++) await sleep(1000)
      const got = Object.keys(effects)
      if (got.length) ok(`ビーコン: 効果が付いた（${got.join(',')}）`); else ng('ビーコン: 効果が付かない')
    } catch (e) { ng(`ビーコン: ${e.message}`) }

    // ホッパー: 上のチェストから下のチェストへ
    const h = p.offset(0, 0, 3)
    await cmd(`/setblock ${h.x} ${h.y - 1} ${h.z} chest`)
    await cmd(`/setblock ${h.x} ${h.y} ${h.z} hopper`, 800)
    try {
      const w = await openAt(h)
      ok(`ホッパー: 窓が開いた（${w.type}・${w.inventoryStart} マス）`)
      await put(w, 'cobblestone', 0)
      b.closeWindow(w)
      await sleep(5000)
      const w2 = await openAt(h.offset(0, -1, 0)).catch(() => null)
      const n = w2 ? w2.slots.slice(0, w2.inventoryStart).filter(Boolean).reduce((a, x) => a + x.count, 0) : -1
      if (n > 0) ok(`ホッパー: 下のチェストへ ${n} 個送った`); else ng(`ホッパー: 送らない（${n}）`)
      if (w2) b.closeWindow(w2)
    } catch (e) { ng(`ホッパー: ${e.message}`) }

    // 発射装置: 矢を入れてレッドストーンで撃つ
    const d = p.offset(0, 0, -3)
    await cmd(`/setblock ${d.x} ${d.y} ${d.z} dispenser ["facing_direction"=2]`, 800)
    try {
      const w = await openAt(d)
      ok(`発射装置: 窓が開いた（${w.type}・${w.inventoryStart} マス）`)
      await put(w, 'arrow', 4)
      b.closeWindow(w); await sleep(400)
      const before = Object.values(b.entities).filter((e) => e.name === 'arrow').length
      await cmd(`/setblock ${d.x + 1} ${d.y} ${d.z} redstone_block`, 1500)
      const after = Object.values(b.entities).filter((e) => e.name === 'arrow').length
      if (after > before) ok('発射装置: 矢を撃った'); else ng(`発射装置: 撃たない（矢 ${before}→${after}）`)
    } catch (e) { ng(`発射装置: ${e.message}`) }
  } catch (e) { ng(e.message) }
  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  b.quit(); await sleep(300); process.exit(failed ? 1 : 0)
})()
