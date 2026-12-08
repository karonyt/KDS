// アドオンの独自エンティティ（ゲートの敵 mc:sl_mob・ペット・ボス・門など）が Java の人にどう見えるかを 1 つずつ数える。
// 1 体ずつ名前つきで呼び、Java に届いたもの（本体の種類・透明か・大きさ・item_display の独自モデル・触れる箱・名札）を記録し、
// 統合版の当たり（BP の minecraft:collision_box）と比べる。
// 分類: model（独自の形）・stand（バニラの代役が見える）・box（触れる箱＋物の見た目でモデル無し）・none（何も来ない）・nomodel（本体が透明なのに形が無い）
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/entlook.js <host> <port> <BP のフォルダ> <Java RP の zip の中の一覧(任意)> [名前の頭で絞る...]
'use strict'
const mineflayer = require('mineflayer')
const fs = require('fs')
const path = require('path')

const [host, portS, bpDir, rpList, ...only] = process.argv.slice(2)
const port = Number(portS)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])
const TSV = fs.readFileSync(path.join(__dirname, '../../data/java/26.3/entities.tsv'), 'utf8').split('\n').filter((l) => l && !l.startsWith('#')).map((l) => l.split('\t'))
const TYPE = Object.fromEntries(TSV.map((c) => [Number(c[0]), { name: c[1], w: Number(c[3]), h: Number(c[4]), keys: (c[5] || '').split(',') }]))
const RP = rpList && rpList !== '-' ? new Set(fs.readFileSync(rpList, 'utf8').split('\n')) : null

// BP の独自エンティティ: 名前 → 当たり（幅・高さ）・召喚できるか
function bpEntities () {
  const out = new Map()
  const walk = (d) => {
    for (const f of fs.readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, f.name)
      if (f.isDirectory()) walk(p)
      else if (f.name.endsWith('.json')) {
        let j
        try { j = JSON.parse(fs.readFileSync(p, 'utf8').replace(/^﻿/, '').replace(/\/\/[^\n"]*$/gm, '')) } catch { continue }
        const e = j['minecraft:entity']
        if (!e || !e.description) continue
        const id = e.description.identifier
        if (!id || id.startsWith('minecraft:')) continue
        const cb = (e.components || {})['minecraft:collision_box'] || {}
        out.set(id, { w: cb.width ?? 0.6, h: cb.height ?? 1.8, summonable: e.description.is_summonable !== false })
      }
    }
  }
  for (const p of fs.readdirSync(bpDir)) { const d = path.join(bpDir, p, 'entities'); if (fs.existsSync(d)) walk(d) }
  return out
}

async function main () {
  const ents = bpEntities()
  let ids = [...ents.keys()].sort()
  if (only.length) ids = ids.filter((x) => only.some((o) => x.startsWith(o)))
  const a = mineflayer.createBot({ host, port, username: 'EntLook', version: '26.3', auth: 'offline', checkTimeoutInterval: 300000 })
  const spawned = new Map() // id → { type, uuid }
  const meta = new Map()
  const scale = new Map()
  const order = []
  const chats = []
  a.on('messagestr', (m) => chats.push(m))
  a._client.on('packet', (d, m) => {
    if (m.name === 'spawn_entity') { spawned.set(d.entityId, { type: d.type }); order.push(d.entityId) } else if (m.name === 'entity_metadata') {
      const cur = meta.get(d.entityId) || {}
      for (const x of d.metadata) cur[x.key] = x.value
      meta.set(d.entityId, cur)
    } else if (m.name === 'entity_update_attributes' || m.name === 'update_attributes') {
      // minecraft-data の 26.3 の属性の名前の表は古い（26.3 の 30 = scale を waypoint_receive_range と読む）
      for (const p of d.properties || []) if (p.key === 'waypoint_receive_range' || p.key === 30) scale.set(d.entityId, p.value)
    }
  })
  await withTimeout(new Promise((res, rej) => { a.once('spawn', res); a.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); a.once('error', rej) }), 120000, 'spawn')
  await withTimeout(a.waitForChunksToLoad(), 120000, 'チャンク')
  const cmd = async (line, ms = 300) => { a.chat(line); await sleep(ms) }
  await cmd('/gamemode creative')
  await cmd('/gamerule domobspawning false')
  await cmd('/gamerule doDaylightCycle false')
  await cmd('/kill @e[type=!player]', 1500)
  const p = a.entity.position.floored()
  await cmd(`/tp @s ${p.x} ${p.y + 30} ${p.z}`, 300)
  await cmd(`/fill ${p.x - 6} ${p.y + 29} ${p.z + 2} ${p.x + 6} ${p.y + 29} ${p.z + 14} stone`, 300)
  await cmd(`/fill ${p.x - 6} ${p.y + 30} ${p.z + 2} ${p.x + 6} ${p.y + 40} ${p.z + 14} air`, 1000)
  const M = (eid) => { const r = meta.get(eid) || {}; const ks = (TYPE[spawned.get(eid).type] || {}).keys || []; const o = {}; ks.forEach((k, i) => { if (r[i] !== undefined) o[k] = r[i] }); return o }
  const rows = []
  const count = {}
  for (const [n, id] of ids.entries()) {
    const info = ents.get(id)
    const tag = 'Lk' + n
    const start = order.length
    const c0 = chats.length
    await cmd(`/summon ${id} ${tag} ${p.x} ${p.y + 30} ${p.z + 8}`, 1500)
    const news = order.slice(start)
    let cls = 'none'; let det = ''
    if (news.length) {
      const parts = news.map((eid) => {
        const t = TYPE[spawned.get(eid).type] || { name: '?' + spawned.get(eid).type, w: 0, h: 0 }
        const m = M(eid)
        const o = { eid, name: t.name, w: t.w, h: t.h, m }
        if (t.name === 'item_display') {
          const s = JSON.stringify(m.item_stack || {})
          const mm = s.match(/"(karo:[^"]+)"/)
          o.model = mm ? mm[1] : ''
          o.size = m.scale ? m.scale.x : 1
        }
        if (t.name === 'interaction') { o.w = m.width; o.h = m.height }
        if (t.name === 'text_display') o.text = JSON.stringify(m.text || '').slice(0, 60)
        o.invis = ((m.shared_flags || 0) & 0x20) !== 0
        o.scale = scale.get(eid) || 1
        o.name2 = m.custom_name ? JSON.stringify(m.custom_name).slice(0, 40) : ''
        return o
      })
      const body = parts.find((x) => !['item_display', 'text_display'].includes(x.name))
      const vis = parts.find((x) => x.name === 'item_display')
      const lab = parts.find((x) => x.name === 'text_display')
      const named = parts.some((x) => x.name2.includes(tag)) || (lab && lab.text.includes(tag))
      if (vis && vis.model) cls = 'model'
      else if (body && body.name === 'interaction') cls = 'box'
      else if (body && body.invis) cls = 'nomodel'
      else if (body) cls = 'stand'
      else cls = 'label'
      // 人の形の独自エンティティ: mannequin の肌（ent_skin.rs）
      const skin = body && body.name === 'mannequin' && body.m.profile ? (JSON.stringify(body.m.profile).match(/karo:[a-z0-9_/.-]+/) || [''])[0] : ''
      if (skin) cls = 'skin'
      const jw = body ? (body.name === 'interaction' ? body.w : body.w * body.scale) : 0
      const jh = body ? (body.name === 'interaction' ? body.h : body.h * body.scale) : 0
      const off = info.h > 0.05 && Math.abs(jh - info.h) / info.h > 0.4
      const missing = vis && vis.model && RP && !RP.has(vis.model)
      if (missing) cls = 'missing'
      det = `${body ? body.name : '-'}${body && body.invis ? '(透明)' : ''} 当たりJ ${jw.toFixed(2)}x${jh.toFixed(2)} 統 ${info.w}x${info.h}${off ? ' ずれ' : ''}` +
        `${vis ? ` 形 ${vis.model || '(モデル無し)'}×${(vis.size || 1).toFixed(2)}` : ''}${skin ? ` 肌 ${skin}` : ''} 名札 ${named ? 'あり' : 'なし'}`
    } else if (!info.summonable) { cls = 'nosummon' } else det = (chats.slice(c0)[0] || '').slice(0, 80)
    count[cls] = (count[cls] || 0) + 1
    rows.push(`${id}\t${cls}\t${det}`)
    console.log(`${id}\t${cls}\t${det}`)
    await cmd(`/kill @e[type=${id}]`, 200)
    if (n % 10 === 9) await cmd('/kill @e[type=!player]', 800)
  }
  console.log('集計 ' + JSON.stringify(count))
  a.quit()
  await sleep(500)
  process.exit(0)
}
main().catch((e) => { console.log('確認NG 例外', e.stack || e.message); process.exit(2) })
