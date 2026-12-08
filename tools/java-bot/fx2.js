// Java の人への読み替え（src/java/fx.rs）の試験 その 2: JAVA-PARITY.md の B12 ほかの人のひび・B13 チェストのふた／音符ブロック／ベル・
// I10 物の使う待ち・C9 不死のトーテム・T2 転送。2 人の Java の bot（A が操作、B が見る）。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/fx2.js <host> <port>
'use strict'
const mineflayer = require('mineflayer')
const { Vec3 } = require('vec3')

const [host, portS] = process.argv.slice(2)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

function bot (n) { return mineflayer.createBot({ host, port: Number(portS), username: n, version: '26.3', auth: 'offline', checkTimeoutInterval: 120000 }) }
async function join (b) {
  await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 60000, 'spawn')
  await withTimeout(b.waitForChunksToLoad(), 60000, 'チャンク')
}
function recorder (b) {
  const list = []
  b._client.on('packet', (d, m) => list.push({ name: m.name, d, t: Date.now() }))
  return { since: (t, name) => list.filter((x) => x.t >= t && x.name === name) }
}

async function main () {
  const a = bot('FxA2')
  const ra = recorder(a)
  await join(a)
  const b = bot('FxB2')
  const rb = recorder(b)
  await join(b)
  ok('A・B が入った')
  const cmd = async (line, ms = 500) => { a.chat(line); await sleep(ms) }
  await cmd('/gamemode creative')
  const p = a.entity.position.floored()
  await cmd(`/fill ${p.x - 4} ${p.y} ${p.z - 4} ${p.x + 4} ${p.y + 3} ${p.z + 4} air`)
  await cmd(`/fill ${p.x - 4} ${p.y - 1} ${p.z - 4} ${p.x + 4} ${p.y - 1} ${p.z + 4} stone`)
  await cmd(`/tp .FxB2 ${p.x - 3} ${p.y} ${p.z - 3}`, 1500)

  // B13: チェストのふた（A が開ける → B に block_action）
  const cp = new Vec3(p.x + 2, p.y, p.z)
  await cmd(`/setblock ${cp.x} ${cp.y} ${cp.z} chest`, 1000)
  let t0 = Date.now()
  const chest = a.blockAt(cp)
  let win = null
  try { win = await withTimeout(a.openContainer(chest), 5000, 'チェスト') } catch (e) { console.log('  チェスト:', e.message) }
  await sleep(800)
  const lid = rb.since(t0, 'block_action').filter((x) => x.d.location.x === cp.x && x.d.location.z === cp.z)
  if (lid.length && lid.some((x) => x.d.byte2 > 0)) ok(`チェストのふた: B に block_action（${JSON.stringify(lid.map((x) => [x.d.byte1, x.d.byte2]))}）`); else ng(`チェストのふた: ${JSON.stringify(lid.map((x) => x.d))}`)
  if (win) win.close()
  await sleep(800)

  // B13: 音符ブロック（A が叩く → B に block_action か音）
  const np = new Vec3(p.x + 2, p.y, p.z + 2)
  await cmd(`/setblock ${np.x} ${np.y} ${np.z} noteblock`, 1000)
  t0 = Date.now()
  await a.activateBlock(a.blockAt(np)).catch(() => {})
  await sleep(1000)
  const nb = rb.since(t0, 'block_action').filter((x) => x.d.location.x === np.x && x.d.location.z === np.z)
  const ns = rb.since(t0, 'sound_effect').concat(rb.since(t0, 'named_sound_effect'))
  const np2 = rb.since(t0, 'world_particles')
  if (nb.length || ns.length) ok(`音符ブロック: block_action ${nb.length}・音 ${ns.length}・粒 ${np2.length}`); else ng('音符ブロック: B に何も来ない')

  // B13: ベル
  const bp = new Vec3(p.x - 2, p.y, p.z + 2)
  await cmd(`/setblock ${bp.x} ${bp.y} ${bp.z} bell`, 1000)
  t0 = Date.now()
  await a.activateBlock(a.blockAt(bp)).catch(() => {})
  await sleep(1000)
  const bl = rb.since(t0, 'block_action').filter((x) => x.d.location.x === bp.x && x.d.location.z === bp.z)
  const bs = rb.since(t0, 'sound_effect')
  if (bl.length && bs.length) ok(`ベル（揺れる・音）: block_action ${bl.length}・音 ${bs.length}`); else ng(`ベル: block_action ${bl.length}・音 ${bs.length}`)

  // B12: ほかの人のひび（A がサバイバルでゆっくり掘る → B に block_break_animation）
  await cmd('/gamemode survival')
  await cmd('/clear @s')
  const op = new Vec3(p.x - 2, p.y, p.z)
  await cmd(`/setblock ${op.x} ${op.y} ${op.z} obsidian`, 1000)
  t0 = Date.now()
  a.dig(a.blockAt(op), true).catch(() => {})
  await sleep(2500)
  a.stopDigging()
  const crack = rb.since(t0, 'block_break_animation').filter((x) => x.d.location.x === op.x && x.d.location.z === op.z)
  if (crack.length) ok(`ほかの人のひび: B に block_break_animation ${crack.length}（段 ${[...new Set(crack.map((x) => x.d.destroyStage))].join(',')}）`); else ng('ほかの人のひび: B に来ない')

  // I10: ヤギの角笛の待ち（エンダーパールは統合版でも Java でもクライアントが自分で待つので、サーバーが送るのは角笛・アドオンの物）
  await cmd('/give @s goat_horn 1', 800)
  const pearl = a.inventory.items().find((i) => i.name === 'goat_horn')
  if (pearl) {
    await a.equip(pearl, 'hand').catch(() => {})
    await a.look(0, 0, true)
    t0 = Date.now()
    a.activateItem()
    await sleep(1000)
    const cd = ra.since(t0, 'set_cooldown')
    if (cd.length) ok(`物の使う待ち: set_cooldown ${JSON.stringify(cd[0].d)}`); else ng('物の使う待ち: set_cooldown が来ない')
  } else ng('ヤギの角笛が無い')

  // C9: 不死のトーテム（左手に持って大きなダメージ → entity_status 35）
  await cmd('/clear @s')
  await cmd('/replaceitem entity @s slot.weapon.offhand 0 totem_of_undying', 800)
  t0 = Date.now()
  await cmd('/damage @s 100', 1500)
  const tot = ra.since(t0, 'entity_status').filter((x) => x.d.entityStatus === 35)
  const totB = rb.since(t0, 'entity_status').filter((x) => x.d.entityStatus === 35)
  if (tot.length && a.health > 0) ok(`不死のトーテム: 自分に entity_status 35・B にも ${totB.length}・体力 ${a.health}`); else ng(`不死のトーテム: 自分 ${tot.length}・B ${totB.length}・体力 ${a.health}`)
  await cmd('/gamemode creative')

  // T2: 転送（サーバーは KARO_JAVA_TRANSFER_PORT=<この鯖の Java の口> で起こす。transfer_probe.rs）
  // ① Java の口が答えない行き先（BDS のダンジョン鯖など）→ 移さずに知らせる
  const chats = []
  a.on('messagestr', (m) => chats.push(m))
  t0 = Date.now()
  await cmd('/transfer @s example.invalid 19132', 3000)
  const tr0 = ra.since(t0, 'transfer')
  if (!tr0.length && chats.some((m) => m.includes('Java 版ではまだ移れません'))) ok('転送: Java の口が答えない行き先へは移さず知らせる'); else ng(`転送（答えない行き先）: transfer ${tr0.length}・文 ${JSON.stringify(chats.slice(-2))}`)
  // ② Java の口が答える行き先（この鯖自身）→ TRANSFER
  t0 = Date.now()
  await cmd(`/transfer @s 127.0.0.1 ${process.env.BED_PORT || 39351}`, 3000)
  const tr = ra.since(t0, 'transfer')
  if (tr.length && tr[0].d.port === Number(portS)) ok(`転送: Java の口が答える行き先へ transfer ${JSON.stringify(tr[0].d)}`); else ng(`転送: ${JSON.stringify(tr.map((x) => x.d))}`)

  console.log(failed ? `結果: 確認NG ${failed} 件` : '結果: すべて確認OK')
  a.quit(); b.quit()
  await sleep(500)
  process.exit(failed ? 1 : 0)
}
main().catch((e) => { console.log('確認NG 例外', e.stack || e.message); process.exit(2) })
