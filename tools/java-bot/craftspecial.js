// 作業台の特別なレシピ（src/game/craft_special.rs）と地図の写しを止める仕組み（jfx）の Java の試験。
// 作業台に並べて、出来上がりの見本（窓の 0）と取った物を見る: 地図の写し（印なし → 2 枚・印あり → 見本が出ない）・花火・花火の星。
// 印はパック KaroScriptMC の /scriptevent karotest:lockheld <名前>。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/craftspecial.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')
const [host, portS] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])
const NAME = 'CsBot'
const comp = (it, type) => it && (it.components || []).find((c) => c.type === type)

;(async () => {
  const b = mineflayer.createBot({ host, port: Number(portS), username: NAME, version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 })
  const cmd = async (l, ms = 400) => { b.chat(l); await sleep(ms) }
  try {
    await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))) }), 90000, 'spawn')
    await withTimeout(b.waitForChunksToLoad(), 60000, 'チャンク')
    await cmd('/gamemode survival')
    await cmd('/clear')
    await cmd(`/give .${NAME} empty_map 1`, 800)
    // 地図を描く
    const em = b.inventory.items().find((i) => i.name === 'map' || i.name === 'empty_map')
    if (!em) throw new Error('白紙の地図が無い')
    await b.equip(em, 'hand'); await sleep(300)
    b.activateItem(); await sleep(1500)
    const fm = b.inventory.items().find((i) => i.name === 'filled_map')
    if (fm) ok(`地図を描いた ${JSON.stringify(comp(fm, 'map_id'))}`); else throw new Error('描いた地図が無い')
    for (const it of ['empty_map 2', 'paper 1', 'gunpowder 2', 'red_dye 1']) await cmd(`/give .${NAME} ${it}`, 200)
    await sleep(1000)
    const p = b.entity.position.floored()
    const cp = p.offset(-2, 0, 0)
    await cmd(`/setblock ${cp.x} ${cp.y} ${cp.z} crafting_table`, 1200)
    const openTable = async () => { const o = new Promise((res) => b.once('windowOpen', res)); await b.activateBlock(b.blockAt(cp)); return withTimeout(o, 5000, '作業台') }
    // 並べる（名前 → 升 1〜9）。一つずつ右クリックで置き、手に残った物は戻す
    const place = async (w, n, cell) => {
      const src = w.slots.findIndex((it, i) => it && i >= w.inventoryStart && it.name === n)
      if (src < 0) throw new Error(`${n} が無い`)
      await b.clickWindow(src, 0, 0); await b.clickWindow(cell, 1, 0); await b.clickWindow(src, 0, 0)
      await sleep(250)
    }
    const result = async (w, name) => { let r = null; for (let i = 0; i < 10; i++) { r = w.slots[0]; if (r && (!name || r.name === name)) break; await sleep(300) } return r }
    const clearGrid = async (w) => { for (let g = 1; g <= 9; g++) if (w.slots[g]) { await b.clickWindow(g, 0, 1); await sleep(150) } }

    let w = await openTable()
    // 地図の写し（印なし）
    await place(w, 'filled_map', 1); await place(w, 'map', 2)
    let r = await result(w, 'filled_map')
    if (r && r.name === 'filled_map' && r.count === 2) ok(`地図の写し: 見本 filled_map×2 ${JSON.stringify(comp(r, 'map_id'))}`); else ng(`地図の写し: 見本 ${r && r.name}×${r && r.count}`)
    if (r) { await b.clickWindow(0, 0, 1); await sleep(800) }
    const maps = b.inventory.items().filter((i) => i.name === 'filled_map').reduce((a, i) => a + i.count, 0)
    if (maps === 2) ok('地図の写し: 取れた（2 枚）'); else ng(`地図の写し: 持ち物の地図 ${maps}`)
    await clearGrid(w)
    b.closeWindow(w); await sleep(500)
    // 印を付けて、もう一度
    const fm2 = b.inventory.items().find((i) => i.name === 'filled_map')
    await b.equip(fm2, 'hand'); await sleep(400)
    await cmd(`/scriptevent karotest:lockheld ${NAME}`, 800)
    w = await openTable()
    await place(w, 'filled_map', 1); await place(w, 'map', 2)
    await sleep(800)
    r = w.slots[0]
    if (!r) ok('印のある地図: 見本が出ない'); else ng(`印のある地図: 見本が出た ${r.name}×${r.count}`)
    await b.clickWindow(0, 0, 1); await sleep(600)
    const maps2 = b.inventory.items().filter((i) => i.name === 'filled_map').reduce((a, i) => a + i.count, 0) + [1, 2, 3, 4, 5, 6, 7, 8, 9].reduce((a, g) => a + (w.slots[g] && w.slots[g].name === 'filled_map' ? w.slots[g].count : 0), 0)
    if (maps2 === 2) ok('印のある地図: 押しても増えない（2 枚のまま）'); else ng(`印のある地図: 地図 ${maps2} 枚`)
    await clearGrid(w)
    // 花火: 紙 + 火薬 2
    await place(w, 'paper', 1); await place(w, 'gunpowder', 2); await place(w, 'gunpowder', 3)
    r = await result(w, 'firework_rocket')
    const fw = comp(r, 'fireworks')
    if (r && r.name === 'firework_rocket' && r.count === 3 && fw && JSON.stringify(fw.data).includes('2')) ok(`花火: 見本 ×3 ${JSON.stringify(fw.data)}`); else ng(`花火: 見本 ${r && r.name}×${r && r.count} ${JSON.stringify(fw)}`)
    if (r) { await b.clickWindow(0, 0, 1); await sleep(800) }
    if (b.inventory.items().some((i) => i.name === 'firework_rocket' && i.count === 3)) ok('花火: 取れた'); else ng('花火: 持ち物に無い')
    await clearGrid(w)
    // 花火の星: 火薬 + 赤の染料
    await cmd(`/give .${NAME} gunpowder 1`, 600)
    await place(w, 'gunpowder', 1); await place(w, 'red_dye', 2)
    r = await result(w, 'firework_star')
    const ex = comp(r, 'firework_explosion')
    if (r && r.name === 'firework_star' && ex) ok(`花火の星: 見本 ${JSON.stringify(ex.data)}`); else ng(`花火の星: 見本 ${r && r.name} ${JSON.stringify(r && r.components)}`)
    b.closeWindow(w)
  } catch (e) { ng(e.message) }
  console.log(failed ? `確認 NG ${failed} 件` : '確認 全部 OK')
  b.quit(); setTimeout(() => process.exit(0), 500)
})()
