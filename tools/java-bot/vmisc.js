// Java 版の入口の画面まわりの試験（JAVA-PARITY.md V8 最大体力・吸収・V9 死ぬ画面の死因・V10 ポップアップ/ヒント・
// V11 rawtext の score/selector/with・V13 スコアボードの小さい順・V14 一覧のゲームモード・V15 難しさ/出現地点の変更）。
// 1 人の Java の bot で入り、統合版のコマンドを打って、届いたパケットを見る。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/vmisc.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')

const [host, portS] = process.argv.slice(2)
const port = Number(portS)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

const NAME = 'VBot'
const b = mineflayer.createBot({ host, port, username: NAME, version: '26.3', auth: 'offline', checkTimeoutInterval: 120000, respawn: false })
const got = []
for (const n of ['update_attributes', 'entity_update_attributes', 'entity_metadata', 'death_combat_event', 'system_chat', 'action_bar', 'set_title_text', 'scoreboard_score', 'scoreboard_objective', 'scoreboard_display_objective', 'player_info', 'difficulty', 'spawn_position']) {
  b._client.on(n, (d) => got.push({ n, d, t: Date.now() }))
}
const cmd = async (line, ms = 500) => { b.chat(line); await sleep(ms) }
const since = (t, n) => got.filter((x) => x.t >= t && x.n === n)
const flat = (v) => JSON.stringify(v)

async function attrs () {
  const t = Date.now()
  await cmd('/effect @s health_boost 30 1 true', 1500)
  const a = [...since(t, 'update_attributes'), ...since(t, 'entity_update_attributes')].filter((x) => x.d.entityId === b.entity.id)
  // 26.3 の attribute の番号 23 = max_health（jar の Attributes の登録順）。mineflayer の 26.3 の表は名前の並びがずれているので、名前でなく値（20 + 4×2）でも見る
  const mh = a.flatMap((x) => x.d.properties).find((p) => /max_health|maxHealth/.test(String(p.key)) || p.value === 28)
  if (mh && mh.value > 20) ok(`最大体力: ${mh.value}（体力増強 II）`); else ng(`最大体力が来ない: ${flat(a.map((x) => x.d.properties))}`)
  // C5: 攻撃の待ちの目盛りがいつも満ちる（attack_speed 1024。入ったときから）
  const as = got.filter((x) => /attributes/.test(x.n) && x.d.entityId === b.entity.id).flatMap((x) => x.d.properties).find((p) => p.value === 1024)
  if (as) ok('攻撃の待ち: attack_speed 1024'); else ng('攻撃の待ち: attack_speed が来ない')
  const t2 = Date.now()
  await cmd('/effect @s absorption 30 1 true', 1500)
  const m = since(t2, 'entity_metadata').filter((x) => x.d.entityId === b.entity.id).flatMap((x) => x.d.metadata)
  // player_absorption は player の entity data の 18 番目（data/java/26.3/entities.tsv）
  const keys = require('fs').readFileSync(require('path').join(__dirname, '../../data/java/26.3/entities.tsv'), 'utf8').split('\n').find((l) => l.split('\t')[1] === 'player').split('\t')[5].split(',')
  const ab = m.find((x) => x.key === keys.indexOf('player_absorption'))
  if (ab && ab.value > 0) ok(`吸収のハート: ${ab.value}`); else ng(`吸収のハートが来ない: ${flat(m)}`)
  await cmd('/effect @s clear', 800)
}

async function death () {
  // 試験のワールドは showdeathmessages=false（そのときは統合版・Java とも死因を出さない）
  await cmd('/gamerule showdeathmessages true')
  await cmd('/gamemode survival', 800)
  const t = Date.now()
  await cmd('/kill @s', 2500)
  const d = since(t, 'death_combat_event')
  const s = d.map((x) => flat(x.d.message)).join(' ')
  if (d.length && /death|died|死|killed|kill/i.test(s)) ok(`死ぬ画面の死因: ${s.slice(0, 160)}`); else ng(`死ぬ画面の死因が空: ${s}`)
  b._client.write('client_command', { actionId: 0 })
  await sleep(2000)
  await cmd('/gamemode creative', 800)
}

async function popup () {
  // ヒント（tip）・ポップアップ（popup）はアクションバーへ（統合版は画面の下の方に出す。チャットには出さない）
  const t = Date.now()
  await cmd('/title @s actionbar ab-check', 1000)
  const ab = since(t, 'action_bar').map((x) => flat(x.d))
  const chat = since(t, 'system_chat').map((x) => flat(x.d))
  if (ab.some((x) => x.includes('ab-check'))) ok('アクションバー: ab-check'); else ng(`アクションバーが来ない: ${ab.join(' ')}`)
  void chat
}

async function rawtext () {
  await cmd('/scoreboard objectives add vt dummy Vtest')
  await cmd(`/scoreboard players set .${NAME} vt 42`)
  await cmd('/scoreboard players set Fake vt 7', 800)
  const t = Date.now()
  await cmd(`/tellraw @s {"rawtext":[{"text":"R:"},{"score":{"name":"*","objective":"vt"}},{"text":"/"},{"selector":"@s"},{"text":"/"},{"translate":"Q %%s %%s","with":["x1","y2"]}]}`, 1500)
  // NBT の部品から文字（value）を全部拾って並べる
  const strs = []
  const walk = (v) => { if (Array.isArray(v)) v.forEach(walk); else if (v && typeof v === 'object') { if (v.type === 'string') strs.push(v.value); else Object.values(v).forEach(walk) } }
  since(t, 'system_chat').forEach((x) => walk(x.d.content))
  const plain = strs.join('|')
  if (/42/.test(plain) && plain.includes(NAME) && /x1/.test(plain) && /y2/.test(plain)) ok(`rawtext の score・selector・with: ${plain.slice(0, 200)}`); else ng(`rawtext: ${plain.slice(0, 300)}`)
}

async function sortOrder () {
  const t = Date.now()
  await cmd('/scoreboard objectives setdisplay sidebar vt ascending', 1500)
  const sc = since(t, 'scoreboard_score').map((x) => x.d)
  const fake = sc.filter((x) => x.itemName === 'Fake').pop()
  const me = sc.filter((x) => x.itemName !== 'Fake').pop()
  if (fake && me && fake.value > me.value && flat(fake).includes('7')) ok(`小さい順: Fake(7) の並びの値 ${fake.value} > 自分(42) ${me.value}・見せる数 ${flat(fake.numberFormat || fake).slice(0, 120)}`)
  else ng(`小さい順: ${flat(sc).slice(0, 400)}`)
  const t2 = Date.now()
  await cmd('/scoreboard objectives setdisplay sidebar vt descending', 1500)
  const sc2 = since(t2, 'scoreboard_score').map((x) => x.d)
  const f2 = sc2.filter((x) => x.itemName === 'Fake').pop()
  if (f2 && f2.value === 7) ok('大きい順に戻すと値そのまま（7）'); else ng(`大きい順: ${flat(sc2).slice(0, 300)}`)
  await cmd('/scoreboard objectives remove vt')
}

async function listMode () {
  await cmd('/gamemode creative', 800)
  const t = Date.now()
  await cmd('/gamemode survival', 7000) // 一覧は 5 秒ごとに見直す
  const pi = since(t, 'player_info').map((x) => x.d)
  const me = pi.flatMap((x) => x.data || []).filter((x) => x.gamemode !== undefined)
  if (me.some((x) => x.gamemode === 0)) ok(`一覧のゲームモードがサバイバルに変わった（${me.length} 件）`); else ng(`一覧のゲームモード: ${flat(pi).slice(0, 300)}`)
  await cmd('/gamemode creative', 500)
}

async function diffSpawn () {
  const t = Date.now()
  await cmd('/difficulty hard', 1500)
  const d = since(t, 'difficulty').map((x) => x.d)
  if (d.some((x) => x.difficulty === 3 || x.difficulty === 'hard')) ok(`難しさの変更: ${flat(d)}`); else ng(`難しさの変更が来ない: ${flat(d)}`)
  const p = b.entity.position.floored()
  const t2 = Date.now()
  await cmd(`/setworldspawn ${p.x + 3} ${p.y} ${p.z + 3}`, 2000)
  const sp = since(t2, 'spawn_position').map((x) => x.d)
  if (sp.length && flat(sp).includes(String(p.x + 3))) ok(`出現地点の変更: ${flat(sp).slice(0, 160)}`); else ng(`出現地点の変更が来ない: ${flat(sp)}`)
  await cmd('/difficulty normal')
}

;(async () => {
  try {
    await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 90000, 'spawn')
    await sleep(2000)
    ok(`入れた: ${b.entity.position}`)
    await cmd('/gamemode creative')
    for (const f of [attrs, death, popup, rawtext, sortOrder, listMode, diffSpawn]) {
      try { await f() } catch (e) { ng(`${f.name}: ${e.stack || e}`) }
    }
  } catch (e) { ng(e.message) }
  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  b.quit()
  await sleep(500)
  process.exit(failed ? 1 : 0)
})()
