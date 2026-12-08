// 独自の形（item_display）のモブが Java で石像にならないか（src/java/ent_anim.rs）と、頭上の名前（透明な本体の代わりの text_display）。
// 呼ぶ → 名前の文字 → 殴る（のけぞり・赤い縁）→ 動かす（揺れ）→ 倒す（横に倒れる）を、item_display の entity data で確かめる。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/animlook.js <host> <port> [独自モブの名前...]
'use strict'
const mineflayer = require('mineflayer')
const fs = require('fs')
const path = require('path')

const [host, portS, ...ids0] = process.argv.slice(2)
const ids = ids0.length ? ids0 : ['karo:graveyard_zombie']
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])
const TSV = fs.readFileSync(path.join(__dirname, '../../data/java/26.3/entities.tsv'), 'utf8').split('\n').filter((l) => l && !l.startsWith('#')).map((l) => l.split('\t'))
const TYPE = Object.fromEntries(TSV.map((c) => [Number(c[0]), { name: c[1], keys: (c[5] || '').split(',') }]))

async function main () {
  const a = mineflayer.createBot({ host, port: Number(portS), username: 'AnimLook', version: '26.3', auth: 'offline', checkTimeoutInterval: 300000 })
  const types = new Map()
  const order = []
  const metas = [] // { eid, key, value, t }
  a._client.on('packet', (d, m) => {
    if (m.name === 'spawn_entity') { types.set(d.entityId, d.type); order.push(d.entityId) } else if (m.name === 'entity_metadata') {
      const t = TYPE[types.get(d.entityId)]
      for (const x of d.metadata) metas.push({ eid: d.entityId, key: t ? t.keys[x.key] : x.key, value: x.value, t: Date.now() })
    }
  })
  await withTimeout(new Promise((res, rej) => { a.once('spawn', res); a.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); a.once('error', rej) }), 120000, 'spawn')
  await withTimeout(a.waitForChunksToLoad(), 120000, 'チャンク')
  const cmd = async (line, ms = 400) => { a.chat(line); await sleep(ms) }
  await cmd('/gamemode creative')
  await cmd('/kill @e[type=!player]', 1500)
  const p = a.entity.position.floored()
  await cmd(`/tp @s ${p.x} ${p.y + 30} ${p.z}`)
  await cmd(`/fill ${p.x - 6} ${p.y + 29} ${p.z + 2} ${p.x + 6} ${p.y + 29} ${p.z + 14} stone`)
  await cmd(`/fill ${p.x - 6} ${p.y + 30} ${p.z + 2} ${p.x + 6} ${p.y + 40} ${p.z + 14} air`, 1000)
  const y = p.y + 30
  for (const [n, id] of ids.entries()) {
    const tag = 'Anim' + n
    const start = order.length
    await cmd(`/summon ${id} ${tag} ${p.x} ${y} ${p.z + 8}`, 2000)
    const news = order.slice(start)
    const name = (eid) => (TYPE[types.get(eid)] || {}).name
    const vis = news.find((e) => name(e) === 'item_display')
    const lab = news.find((e) => name(e) === 'text_display')
    if (!vis) { ng(`${id}: 形（item_display）が来ない`); continue }
    const labText = lab ? JSON.stringify(metas.filter((x) => x.eid === lab && x.key === 'text').map((x) => x.value).pop() || '') : ''
    if (lab && labText.includes(tag)) ok(`${id}: 頭上の名前が文字で出る（${labText.slice(0, 40)}）`); else ng(`${id}: 頭上の名前の文字が無い（${labText}）`)
    const rots = (since) => metas.filter((x) => x.eid === vis && x.t >= since && x.key === 'left_rotation').map((x) => x.value)
    const glows = (since) => metas.filter((x) => x.eid === vis && x.t >= since && x.key === 'glow_color_override').map((x) => x.value)
    // 殴る
    let t0 = Date.now()
    await cmd(`/damage @e[type=${id},c=1] 1`, 800)
    const hr = rots(t0)
    if (hr.some((q) => Math.abs(q.x) > 0.05)) ok(`${id}: 殴られて のけぞる（${JSON.stringify(hr[0])}）`); else ng(`${id}: 殴られても形が動かない（${JSON.stringify(hr)}）`)
    if (glows(t0).some((g) => g !== -1)) ok(`${id}: 殴られて赤い縁（${glows(t0).join(',')}）`); else ng(`${id}: 赤い縁が無い`)
    // 動かす
    t0 = Date.now()
    for (let i = 1; i <= 8; i++) await cmd(`/tp @e[type=${id},c=1] ${p.x + i * 0.3} ${y} ${p.z + 8}`, 100)
    await sleep(500)
    const wr = rots(t0)
    if (wr.some((q) => Math.abs(q.z) > 0.02)) ok(`${id}: 歩くと揺れる（送った回転 ${wr.length} 回）`); else ng(`${id}: 動いても揺れない（${JSON.stringify(wr.slice(0, 3))}）`)
    // 倒す
    t0 = Date.now()
    await cmd(`/kill @e[type=${id}]`, 900)
    const dr = rots(t0)
    if (dr.some((q) => Math.abs(q.z) > 0.6)) ok(`${id}: 倒れると横に倒れる（${JSON.stringify(dr[dr.length - 1])}）`); else ng(`${id}: 倒れても形が立ったまま（${JSON.stringify(dr.slice(-2))}）`)
  }
  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  a.quit()
  await sleep(500)
  process.exit(failed ? 1 : 0)
}
main().catch((e) => { console.log('確認NG 例外', e.stack || e.message); process.exit(2) })
