// Java 版の入口で、ウィザー・ガーディアン・エルダーガーディアンの見え方の試験（src/java/boss.rs・meta.rs・display.rs・fx.rs）。
// サーバーは KARO_NEWMOB_FAST=1 で起こす（エルダーの呪いが 5 秒おき）。1 人の bot で入り、
//   ウィザー: 出てくる間の inv（19）> 0・ボスバー（boss_bar）・出終わって inv = 0・頭の相手（16〜18 = bot）・半分以下で health（9）≤ 150・
//             /kill のあと倒れる間 inv がもう一度増える・ボスバーが消える
//   ガーディアン: attack_target（17）= bot・moving（16）が来る
//   エルダー: 呪い（game_state_change の reason 10）
// を見て、確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/boss.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')

const [host, portS] = process.argv.slice(2)
const port = Number(portS)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

async function waitFor (secs, f) {
  const end = Date.now() + secs * 1000
  while (Date.now() < end) {
    if (f()) return true
    await sleep(100)
  }
  return false
}

async function main () {
  const b = mineflayer.createBot({ host, port, username: 'JBoss', version: '26.3', auth: 'offline', checkTimeoutInterval: 60000 })
  await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 20000, 'spawn')
  await withTimeout(b.waitForChunksToLoad(), 30000, 'チャンク')
  const meta = new Map() // entityId → { key: value }（一度でも来た値は seen に）
  const seen = new Map()
  const types = new Map()
  b._client.on('spawn_entity', (d) => types.set(d.entityId, d.type))
  b._client.on('entity_metadata', (d) => {
    const cur = meta.get(d.entityId) || {}
    const s = seen.get(d.entityId) || {}
    for (const x of d.metadata) {
      cur[x.key] = x.value
      s[x.key] = s[x.key] || new Set()
      s[x.key].add(JSON.stringify(x.value))
    }
    meta.set(d.entityId, cur)
    seen.set(d.entityId, s)
  })
  const bars = []
  b._client.on('boss_bar', (d) => bars.push(d))
  const games = []
  b._client.on('game_state_change', (d) => games.push(d))
  const reg = b.registry
  const typeId = (n) => reg.entitiesByName[n] && reg.entitiesByName[n].id
  const find = (n) => { let r = 0; for (const [id, t] of types) if (t === typeId(n) && id > r) r = id; return r }
  const cmd = async (line, ms = 300) => { b.chat(line); await sleep(ms) }
  await cmd('/gamemode creative')
  await cmd('/difficulty normal')
  await cmd('/gamerule domobspawning false')
  await cmd('/kill @e[type=!player]')
  await sleep(500)
  const me = b.entity.id

  // ---- ウィザー ----
  await cmd('/summon wither ~8 ~ ~')
  if (await waitFor(4, () => find('wither'))) ok('ウィザーが見える'); else ng('ウィザーが来ない')
  const w = find('wither')
  if (await waitFor(3, () => (meta.get(w) || {})[19] > 100)) ok(`出てくる間 inv = ${(meta.get(w) || {})[19]}`); else ng(`inv（19）: ${JSON.stringify(meta.get(w))}`)
  if (await waitFor(3, () => bars.some((x) => x.action === 0))) ok('ボスバーが出た'); else ng('ボスバー（boss_bar add）が来ない')
  if (await waitFor(14, () => (meta.get(w) || {})[19] === 0)) ok('出終わり inv = 0'); else ng(`出終わらない inv=${(meta.get(w) || {})[19]}`)
  await cmd('/effect @s resistance 200 4 true')
  await cmd('/gamemode survival')
  const tgt = () => { const s = seen.get(w) || {}; return [16, 17, 18].some((k) => s[k] && s[k].has(String(me))) }
  if (await waitFor(10, tgt)) ok('頭が bot を向く（16〜18 = bot）'); else ng(`頭の相手: ${JSON.stringify(meta.get(w))} me=${me}`)
  await cmd('/gamemode creative')
  await cmd('/damage @e[type=wither] 400')
  if (await waitFor(4, () => (meta.get(w) || {})[9] <= 150)) ok(`半分以下の health（鎧）: ${(meta.get(w) || {})[9]}`); else ng(`health（9）: ${(meta.get(w) || {})[9]}`)
  await cmd('/kill @e[type=wither]')
  if (await waitFor(3, () => (meta.get(w) || {})[19] > 100)) ok('倒れる間 inv がもう一度'); else ng(`倒れる間の inv: ${(meta.get(w) || {})[19]}`)
  if (await waitFor(14, () => bars.some((x) => x.action === 1))) ok('ボスバーが消えた'); else ng('ボスバー（remove）が来ない')

  // ---- ガーディアン ----
  await cmd('/fill ~-7 ~-1 ~-7 ~7 ~5 ~7 glass')
  await cmd('/fill ~-6 ~ ~-6 ~6 ~4 ~6 water')
  await sleep(500)
  await cmd('/effect @s water_breathing 300 0 true')
  await cmd('/gamemode survival')
  await cmd('/summon guardian ~5 ~1 ~')
  if (await waitFor(4, () => find('guardian'))) ok('ガーディアンが見える'); else ng('ガーディアンが来ない')
  const g = find('guardian')
  if (await waitFor(8, () => (meta.get(g) || {})[17] === me)) ok('attack_target（17）= bot'); else ng(`attack_target: ${JSON.stringify(meta.get(g))} me=${me}`)
  if ((seen.get(g) || {})[16]) ok(`moving（16）が来た: ${[...seen.get(g)[16]].join(',')}`); else ng('moving（16）が来ない')
  await cmd('/kill @e[type=guardian]')

  // ---- エルダー ----
  await cmd('/summon elder_guardian ~4 ~1 ~')
  if (await waitFor(12, () => games.some((x) => x.reason === 10 || x.reason === 'guardian_elder_effect'))) ok('エルダーの呪い（game event 10）'); else ng(`game event: ${JSON.stringify(games.slice(-3))}`)
  await cmd('/kill @e[type=elder_guardian]')
  console.log(failed ? `NG ${failed}` : 'すべて確認OK')
  b.quit()
  setTimeout(() => process.exit(failed ? 1 : 0), 500)
}
main().catch((e) => { console.log('確認NG ' + e.message); process.exit(1) })
