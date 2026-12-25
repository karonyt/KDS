// Java のボットで Earth の行動パックの機能を 1 つずつ動かし、届いた Java のパケットを段ごとに数える。
// 使い方: NODE_PATH=../bot/node_modules node jbot.js <host> <port> <名前> <段の並び（カンマ区切り）>
'use strict'
const mineflayer = require('mineflayer')
const nbt = require('prismarine-nbt')
const { Vec3 } = require('vec3')
const [host, portS, name = 'JAdd', stepsS = ''] = process.argv.slice(2)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const NOISE = /^(keep_alive|ping|map_chunk|chunk_batch_|unload_chunk|update_light|entity_move_look|rel_entity_move|entity_look|entity_head_rotation|entity_teleport|sync_entity_position|update_time|bundle_delimiter|set_ticking_state|step_tick|update_view_position|tick_end|damage_event|entity_status)$/
const plain = (c) => {
  if (c == null) return ''
  if (typeof c === 'string') { try { const j = JSON.parse(c); return typeof j === 'string' ? j : plain(j) } catch { return c } }
  if (Array.isArray(c)) return c.map(plain).join('')
  if (typeof c === 'object') {
    if (c.type && c.value !== undefined) return plain(nbt.simplify(c))
    let s = c.text ?? c[''] ?? (c.translate ? `{${c.translate}}` : '')
    if (c.extra) s += plain(c.extra)
    if (c.with) s += '(' + plain(c.with) + ')'
    return s
  }
  return String(c)
}
const strip = (s) => String(s ?? '').replace(/§./g, '')
function simp (d) { if (d && d.dialog && d.dialog.data && d.dialog.data.type) { try { return nbt.simplify(d.dialog.data) } catch {} } for (const k of Object.keys(d || {})) { const v = d[k]; if (v && typeof v === 'object' && v.type === 'compound') { try { return nbt.simplify(v) } catch {} } } return d }
function nbtIntCompound (o) {
  const parts = [Buffer.from([10])]
  for (const [k, v] of Object.entries(o)) { const kb = Buffer.from(k); const h = Buffer.alloc(3 + kb.length + 4); h[0] = 3; h.writeUInt16BE(kb.length, 1); kb.copy(h, 3); h.writeInt32BE(v, 3 + kb.length); parts.push(h) }
  parts.push(Buffer.from([0])); return Buffer.concat(parts)
}
function varint (n) { const b = []; n >>>= 0; while (n > 0x7f) { b.push((n & 0x7f) | 0x80); n >>>= 7 } b.push(n); return Buffer.from(b) }
async function main () {
  const b = mineflayer.createBot({ host, port: Number(portS), username: name, auth: 'offline', version: '26.3', checkTimeoutInterval: 120000, locale: process.env.LOC || 'ja_jp', clientSettings: { locale: process.env.LOC || 'ja_jp' } })
  let cur = { name: 'join', got: {}, notes: [] }
  const all = []
  let lastDialog = null
  b._client.on('packet', (d, meta) => {
    const n = meta.name
    if (NOISE.test(n)) return
    cur.got[n] = (cur.got[n] || 0) + 1
    const note = (s) => { if (cur.notes.length < 25) cur.notes.push(String(s).slice(0, 220)) }
    try {
    if (n === 'system_chat' || n === 'profileless_chat' || n === 'player_chat') note(`chat${d.isActionBar ? '(actionbar)' : ''}: ${strip(plain(d.content ?? d.plainMessage ?? d.message))}`)
    else if (n === 'action_bar' || n === 'set_title_text' || n === 'set_title_subtitle') note(`${n}: ${strip(plain(d.text))}`)
    else if (n === 'boss_bar') note(`boss_bar action=${d.action} title=${strip(plain(d.title))} health=${d.health}`)
    else if (n === 'show_dialog') { lastDialog = d; note(`show_dialog: ${JSON.stringify(simp(d), (k, v) => typeof v === 'bigint' ? String(v) : v).slice(0, 300)}`) }
    else if (n === 'open_window') note(`open_window ${d.inventoryType}: ${strip(plain(d.windowTitle))}`)
    else if (n === 'scoreboard_objective' || n === 'scoreboard_score' || n === 'scoreboard_display_objective') note(`${n}: ${JSON.stringify(d).slice(0, 120)}`)
    else if (n === 'sound_effect' || n === 'entity_sound_effect') note(`${n}: ${String(JSON.stringify(d.sound ?? d.soundId ?? d.soundEvent ?? Object.keys(d), (k, v) => typeof v === 'bigint' ? String(v) : v)).slice(0, 80)}`)
    else if (n === 'world_particles') note(`particle ${String(JSON.stringify(d.particle ?? d.particleId ?? Object.keys(d))).slice(0, 60)}`)
    else if (n === 'entity_metadata') { for (const m of d.metadata || []) if (m.key === 2 && m.value) note(`name meta ${d.entityId}: ${strip(plain(m.value))}`) }
    else if (n === 'entity_velocity' && d.entityId === b.entity?.id) note(`self velocity ${JSON.stringify(d.velocity ?? d)}`)
    else if (n === 'entity_update_attributes' && d.entityId === b.entity?.id) note(`self attrs ${JSON.stringify(d.properties?.map((p) => [p.key, p.value]))}`)
    else if (n === 'advancements') note(`advancements: ${JSON.stringify(d).slice(0, 200)}`)
    else if (n === 'game_state_change' || n === 'entity_effect' || n === 'remove_entity_effect' || n === 'explosion' || n === 'position' || n === 'set_camera' || n === 'camera') note(`${n}: ${String(JSON.stringify(d, (k, v) => typeof v === 'bigint' ? String(v) : v)).slice(0, 120)}`)
    } catch (e) { cur.notes.push('note err ' + n + ' ' + e.message) }
  })
  b.on('kicked', (r) => console.log('蹴られた: ' + JSON.stringify(r).slice(0, 300)))
  b.on('error', (e) => console.log('エラー: ' + e.message))
  await new Promise((res, rej) => { b.once('spawn', res); setTimeout(() => rej(new Error('入れない')), 120000) })
  try { b.setSettings({ locale: process.env.LOC || 'ja_jp' }) } catch (e) { console.log('setSettings ' + e.message) }
  await sleep(8000)
  const flush = () => { all.push(cur); console.log(`== ${cur.name}: ${Object.entries(cur.got).map(([k, v]) => k + '×' + v).join(' ')}`); for (const x of cur.notes) console.log('   ' + x) }
  const step = async (label, fn, wait = 2500) => { flush(); cur = { name: label, got: {}, notes: [] }; try { await fn() } catch (e) { cur.notes.push('ボット側エラー ' + e.message) } await sleep(wait) }
  const clickDialog = (idx = 0, extra = {}) => {
    if (!lastDialog) return 'ダイアログなし'
    const s = JSON.stringify(simp(lastDialog), (k, v) => typeof v === 'bigint' ? String(v) : v)
    const m = [...s.matchAll(/"additions":\{([^}]*)\}/g)]
    if (!m[idx]) return 'ボタンなし'
    const add = JSON.parse('{' + m[idx][1] + '}')
    Object.assign(add, extra)
    const ints = {}; for (const [k, v] of Object.entries(add)) if (typeof v === 'number') ints[k] = v | 0
    const nb = nbtIntCompound(ints)
    const id = Buffer.from('karo:form')
    b._client.writeRaw(Buffer.concat([varint(0x44), varint(id.length), id, varint(nb.length), nb]))
    lastDialog = null
    return 'クリック ' + JSON.stringify(ints)
  }
  const se = (x) => b.chat('/scriptevent jt:' + x)
  const giveUse = async (item, how) => {
    b.chat(`/clear @s`); await sleep(300)
    b.chat(`/give @s ${item} 1`); await sleep(1200)
    const it = b.inventory.items().find((i) => true)
    cur.notes.push(`持ち物: ${b.inventory.items().map((i) => i.name + 'x' + i.count).join(' ')}`)
    if (!it) return
    await b.equip(it, 'hand')
    if (how === 'hold') { b.activateItem(); await sleep(1500); b.deactivateItem() } else { b.activateItem(); await sleep(200); b.deactivateItem() }
  }
  const steps = {
    action: () => step('ActionForm', async () => { se('action'); await sleep(2000); cur.notes.push(clickDialog(1)) }),
    modal: () => step('ModalForm', async () => { se('modal'); await sleep(2000); cur.notes.push(clickDialog(0)) }),
    message: () => step('MessageForm', async () => { se('message'); await sleep(2000); cur.notes.push(clickDialog(0)) }),
    title: () => step('title', () => se('title')),
    actionbar: () => step('actionbar', () => se('actionbar')),
    bossbar: () => step('bossbar', async () => { se('bossbar'); await sleep(1500); se('bossbar2'); await sleep(1500); se('bossbar0') }),
    tip: () => step('tip/popup/jukebox', async () => { se('tip'); await sleep(700); se('popup'); await sleep(700); se('jukebox') }),
    toast: () => step('toast', () => se('toast')),
    sidebar: () => step('sidebar/belowname', async () => { se('sidebar'); await sleep(800); se('belowname') }),
    npc: () => step('npcDialogue', async () => { se('npc'); await sleep(2000); cur.notes.push(clickDialog(0)) }),
    settings: () => step('serverSettings', () => se('settings')),
    fade: () => step('camera.fade', () => se('fade')),
    camera: () => step('camera.set/clear', async () => { se('camera'); await sleep(1500); se('camera0') }),
    sound: () => step('playSound', () => se('sound')),
    particle: () => step('spawnParticle', () => se('particle')),
    nametag: () => step('nameTag', async () => { se('nametag'); await sleep(800); se('mynametag') }),
    inputperm: () => step('inputPermissions', async () => { se('inputperm'); const p0 = b.entity.position.clone(); b.setControlState('forward', true); await sleep(1500); b.setControlState('forward', false); cur.notes.push(`歩いた距離 ${b.entity.position.distanceTo(p0).toFixed(2)}`) }, 2500),
    knock: () => step('applyKnockback/impulse', async () => { const p0 = b.entity.position.clone(); se('knock'); await sleep(800); se('impulse'); await sleep(800); cur.notes.push(`動いた ${b.entity.position.distanceTo(p0).toFixed(2)}`) }),
    effect: () => step('addEffect', () => se('effect')),
    locale: () => step('locale', () => se('locale')),
    hud: () => step('setHudVisibility', () => se('hud')),
    chat: () => step('rawtext chat', () => se('chat')),
    fog: () => step('fog', () => se('fog')),
    jump: () => step('jump/sneak (playerButtonInput)', async () => { b.setControlState('jump', true); await sleep(300); b.setControlState('jump', false); await sleep(500); b.setControlState('sneak', true); await sleep(400); b.setControlState('sneak', false) }),
    plat: () => step('足場', async () => { b.chat('/tp @s 0 120 0'); await sleep(1500); b.chat('/fill -6 119 -6 6 119 6 stone'); b.chat('/fill -6 120 -6 6 124 6 air'); await sleep(1000); b.chat('/tp @s 0.5 120 0.5'); b.chat('/gamerule mobgriefing false'); b.chat('/effect @s resistance 9999 4 true'); }, 3000),
    pig: () => step('エンティティを使う・叩く (pig)', async () => {
      b.chat('/summon pig ~2 ~ ~'); await sleep(1200)
      const e = b.nearestEntity((x) => x.name === 'pig'); if (!e) { cur.notes.push('豚なし'); return }
      await b.lookAt(e.position.offset(0, 0.5, 0), true); await b.activateEntity(e).catch((x) => cur.notes.push('使う: ' + x.message)); await sleep(500); b.attack(e)
    }),
    money: () => step('/money', () => b.chat('/money')),
    menu: () => step('/menu', async () => { b.chat('/menu'); await sleep(2500); cur.notes.push(clickDialog(0)) }, 3000),
    party: () => step('/earth:party', () => b.chat('/earth:party')),
    guide: () => step('/earth:guide', () => b.chat('/earth:guide')),
    gate: () => step('scriptevent gate_create', () => b.chat('/scriptevent karoearth:gate_create E normal'), 5000),
    potion: () => step('itemUse mc:sl_healing_potion', () => giveUse('mc:sl_healing_potion', 'hold'), 3000),
    katana: () => step('itemUse mc:katana', () => giveUse('mc:katana', 'tap')),
    mana: () => step('itemUse mc:mana_stone', () => giveUse('mc:mana_stone', 'tap')),
    catalyst: () => step('itemUse mc:skill_catalyst', () => giveUse('mc:skill_catalyst', 'tap')),
    block: () => step('custom block place/use/break mc:cutting_board', async () => {
      const p = b.entity.position.floored()
      b.chat(`/fill ${p.x - 2} ${p.y - 1} ${p.z - 2} ${p.x + 2} ${p.y - 1} ${p.z + 2} stone`); b.chat(`/fill ${p.x - 2} ${p.y} ${p.z - 2} ${p.x + 2} ${p.y + 2} ${p.z + 2} air`); await sleep(800)
      b.chat('/clear @s'); b.chat('/give @s mc:cutting_board 1'); await sleep(1200)
      const it = b.inventory.items()[0]; cur.notes.push(`持ち物: ${b.inventory.items().map((i) => i.name).join(' ')}`)
      if (!it) return
      await b.equip(it, 'hand')
      const base = b.blockAt(p.offset(2, -1, 0))
      await b.placeBlock(base, new Vec3(0, 1, 0)).catch((e) => cur.notes.push('置く: ' + e.message))
      await sleep(1000)
      const nb = b.blockAt(p.offset(2, 0, 0)); cur.notes.push(`置いた所: ${nb && nb.name} state=${nb && nb.stateId}`)
      await b.activateBlock(nb).catch((e) => cur.notes.push('使う: ' + e.message)); await sleep(2000)
      if (lastDialog) cur.notes.push(clickDialog(0))
      if (b.currentWindow) { cur.notes.push('窓: ' + b.currentWindow.title); b.closeWindow(b.currentWindow) }
      b.chat('/gamemode creative'); await sleep(500)
      await b.dig(b.blockAt(p.offset(2, 0, 0)), true).catch((e) => cur.notes.push('壊す: ' + e.message))
      b.chat('/gamemode survival')
    }, 3000),
    dummy: () => step('mc:training_dummy を出して殴る', async () => {
      b.chat('/clear @s'); b.chat('/give @s mc:training_dummy 1'); await sleep(1200)
      const it = b.inventory.items()[0]; if (!it) { cur.notes.push('来ない'); return }
      await b.equip(it, 'hand')
      const p = b.entity.position.floored(); const base = b.blockAt(p.offset(0, -1, 2))
      const before = new Set(Object.keys(b.entities))
      await b.lookAt(base.position.offset(0.5, 1, 0.5)); b.activateBlock(base, new Vec3(0, 1, 0)).catch((e) => cur.notes.push('使う: ' + e.message)); await sleep(2000)
      const fresh = Object.values(b.entities).filter((e) => !before.has(String(e.id)) && e !== b.entity)
      cur.notes.push(`出た物: ${fresh.map((e) => `${e.name}#${e.id}`).join(' ')}`)
      if (fresh[0]) { for (let i = 0; i < 3; i++) { b.attack(fresh[0]); await sleep(700) } }
    }, 3000),
    ride: () => step('乗り物 (horse)', async () => {
      b.chat('/summon horse ~2 ~ ~'); await sleep(1000)
      const h = b.nearestEntity((e) => e.name === 'horse'); if (!h) { cur.notes.push('馬なし'); return }
      b.chat('/ride @s start_riding @e[type=horse,c=1]'); await sleep(1500); cur.notes.push(`乗った: ${!!b.vehicle}`)
      b.setControlState('sneak', true); await sleep(500); b.setControlState('sneak', false)
    }),
  }
  for (const s of stepsS.split(',').filter(Boolean)) { if (steps[s]) await steps[s](); else console.log('知らない段 ' + s) }
  flush()
  b.quit(); setTimeout(() => process.exit(0), 500)
}
main().catch((e) => { console.log('NG ' + e.message); process.exit(1) })
