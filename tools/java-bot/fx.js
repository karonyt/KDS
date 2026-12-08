// Java の人への読み替え（src/java/fx.rs）の試験: ノックバック・音・粒・天気・雷・転送。確認OK / 確認NG を出す。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/fx.js <host> <port> [試験 kb|fx|custom|self|all] [名前]
// 送られた形が正しいかは KARO_JAVA_DUMP と tools/java-check で見る（ここでは届いたかだけ）。
'use strict'
const mineflayer = require('mineflayer')

const [host, portS, test = 'all', name = 'FxBot'] = process.argv.slice(2)
const port = Number(portS)
let failed = 0
const ok = (m) => console.log(`確認OK ${m}`)
const ng = (m) => { failed++; console.log(`確認NG ${m}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`${what}: ${ms}ms 待っても来ない`)), ms))])

// 届いたパケットを名前ごとに記録
function recorder (b) {
  const seen = []
  b._client.on('packet', (d, meta) => { seen.push({ name: meta.name, d, t: Date.now() }) })
  return {
    since (t0, n) { return seen.filter((x) => x.t >= t0 && x.name === n) },
    names (t0) { const m = new Map(); for (const x of seen) if (x.t >= t0) m.set(x.name, (m.get(x.name) || 0) + 1); return m }
  }
}

async function waitFor (rec, t0, n, pred, ms) {
  const end = Date.now() + ms
  while (Date.now() < end) {
    const hit = rec.since(t0, n).find((x) => pred(x.d))
    if (hit) return hit
    await sleep(100)
  }
  return null
}

async function kb (b, rec) {
  b.chat('/gamemode survival')
  b.chat('/difficulty normal')
  b.chat('/gamerule tntexplodes true')
  await sleep(800)
  // 爆発
  let t0 = Date.now()
  const p0 = b.entity.position.clone()
  b.chat('/summon tnt ~1 ~ ~')
  const h0 = b.health
  const ex = await waitFor(rec, t0, 'entity_velocity', (d) => d.entityId === b.entity.id, 12000)
  await sleep(1000)
  console.log(`  爆発のあと: 体力 ${h0} → ${b.health}・ブロックの変化 ${rec.since(t0, 'block_change').length + rec.since(t0, 'multi_block_change').length}`)
  if (ex) ok(`爆発で飛んだ: ${JSON.stringify(ex.d.velocity)}・動いた ${b.entity.position.distanceTo(p0).toFixed(2)} ブロック`)
  else ng('爆発で entity_velocity が来ない')
  // 爆発の粒と音（26.3 の EXPLODE: 粒・音つき。TNT の導火の音 entity.tnt.primed も）
  // karo は EXPLODE を使わず、粒（world_particles explosion/explosion_emitter）・音・飛ぶ（entity_velocity）を別々に送る
  const exp = rec.since(t0, 'explosion').concat(rec.since(t0, 'world_particles').filter((x) => /explosion/.test(x.d.particle && x.d.particle.type)))
  const fuse = rec.since(t0, 'sound_effect').concat(rec.since(t0, 'entity_sound_effect')).map(sndName)
  if (exp.length && fuse.includes('entity.generic.explode')) ok(`爆発: 粒 ${exp.map((x) => x.d.particle ? x.d.particle.type : 'explosion').join('・')}・音 ${fuse.join('・')}`)
  else ng(`爆発: 粒 ${exp.length}・音 ${fuse.join('・') || 'なし'}`)
  // 殴られる
  t0 = Date.now()
  b.chat('/summon zombie ~1.5 ~ ~')
  const hit = await waitFor(rec, t0, 'entity_velocity', (d) => d.entityId === b.entity.id, 15000)
  if (hit) ok(`殴られて飛んだ: entity_velocity ${JSON.stringify(hit.d.velocity)}・体力 ${b.health}`)
  else ng(`殴られても entity_velocity が来ない（体力 ${b.health}）`)
  b.chat('/kill @e[type=zombie]')
  await sleep(1000)
}


async function effects (b, rec, custom) {
  const T = (n) => rec.since(t0g, n)
  let t0g = Date.now()
  // 音: /playsound（登録の音・アドオンの名前）・レベルアップ
  b.chat('/playsound random.orb @s')
  b.chat('/playsound karo.test.custom @s')
  await sleep(1500)
  const snd = T('sound_effect')
  if (snd.length >= 2) ok(`音: sound_effect ${snd.length} 個（${snd.map((x) => x.d.soundId !== undefined ? 'id ' + x.d.soundId : JSON.stringify(x.d.soundEvent || x.d.sound)).join('・')}）`)
  else ng(`音: sound_effect ${snd.length} 個`)
  // Geyser の表に無く、tools/java-fx-data.py で埋めた定義名（12/8）: 登録の音（番号）で来るか
  const filled = [['block.itemframe.add_item', 'entity.item_frame.add_item'], ['mob.imitate.zombie', 'entity.parrot.imitate.zombie'],
    ['cauldron.fillwater', 'item.bucket.empty'], ['jump.stone', 'block.stone.step'], ['land.wood', 'block.wood.fall']]
  for (const [bn, jn] of filled) {
    t0g = Date.now()
    b.chat(`/playsound ${bn} @s`)
    await sleep(600)
    const got = T('sound_effect').map(sndName)
    if (got.includes(jn)) ok(`音の読み替え: ${bn} → ${jn}`); else ng(`音の読み替え: ${bn} → ${got.join('・') || '来ない'}（${jn} のはず）`)
  }
  // 粒: /particle（バニラ）
  t0g = Date.now()
  b.chat('/particle minecraft:critical_hit_emitter ~ ~1 ~')
  b.chat('/particle minecraft:redstone_ore_dust_particle ~ ~1 ~')
  b.chat('/particle minecraft:falling_dust_gravel_particle ~ ~1 ~')
  await sleep(1500)
  const pt = T('world_particles')
  if (pt.length >= 3) ok(`粒: world_particles ${pt.length} 個（${pt.map((x) => x.d.particle && x.d.particle.type).join('・')}）`)
  else ng(`粒: world_particles ${pt.length} 個`)
  // 天気
  t0g = Date.now()
  b.chat('/weather thunder')
  await sleep(1500)
  if (b.isRaining) ok(`天気: 雨（rainState ${b.rainState}・thunderState ${b.thunderState}）`); else ng('天気: 雨にならない')
  b.chat('/weather clear')
  await sleep(1500)
  if (!b.isRaining) ok('天気: 晴れに戻った'); else ng('天気: 晴れに戻らない')
  // 雷
  t0g = Date.now()
  b.chat('/summon lightning_bolt ~4 ~ ~')
  await sleep(2500)
  const bolt = T('spawn_entity').filter((x) => x.d.type === 78)
  const gone = T('entity_destroy').some((x) => bolt.some((bb) => x.d.entityIds.includes(bb.d.entityId)))
  if (bolt.length) ok(`雷: spawn_entity lightning_bolt・消えた ${gone}`); else ng('雷: lightning_bolt が来ない')
  // ひび・壊れる破片はほかの人が壊したとき（ここでは試さない）
  if (custom) {
    t0g = Date.now()
    for (const n of ['mc:skill_fx_burst', 'karo:cold', 'karoearth:skill_mote', 'mc:katana_iaido_slash', 'karo:tutorial1_en']) b.chat(`/particle ${n} ~ ~1 ~2`)
    await sleep(800)
    const se = T('spawn_entity').filter((x) => x.d.type === 73 || x.d.type === 135)
    const md = T('entity_metadata').filter((x) => se.some((e) => e.d.entityId === x.d.entityId))
    const wp = T('world_particles')
    console.log(`  独自の粒: display ${se.length} 個・その metadata ${md.length}・バニラの粒 ${wp.length}`)
    await sleep(11000)
    const rm = T('entity_destroy').filter((x) => se.some((e) => x.d.entityIds.includes(e.d.entityId)))
    if (se.length || wp.length) ok(`独自の粒: display ${se.length}・バニラ ${wp.length}・消えた display の送り ${rm.length}`); else ng('独自の粒: 何も来ない')
  }
  // 転送（最後）
  t0g = Date.now()
  b.chat('/transfer @s example.invalid 19132')
  await sleep(1500)
}
// 自分の操作の効果: Java では自分の痛い音・壊す粒と音・置く音・ひびはクライアントが自分で出す（サーバーは本人へ送らない）
const SND = require('fs').readFileSync(require('path').join(__dirname, '../../data/java/26.3/sound_events.tsv'), 'utf8').split('\n').reduce((m, l) => { const [i, n] = l.split('\t'); if (n) m[i] = n; return m }, {})
const sndName = (x) => x.d.soundId !== undefined ? SND[x.d.soundId] : x.d.sound?.soundId !== undefined ? SND[x.d.sound.soundId] : (x.d.soundEvent?.resource || x.d.data?.soundName || JSON.stringify(x.d))
async function self (b, rec) {
  const me = b.entity.id
  const snds = (t0) => rec.since(t0, 'sound_effect').concat(rec.since(t0, 'entity_sound_effect'))
  b.chat('/gamemode survival')
  b.chat('/difficulty normal')
  await sleep(800)
  // 殴られる
  let t0 = Date.now()
  b.chat('/summon zombie ~1.5 ~ ~')
  await waitFor(rec, t0, 'damage_event', (d) => d.entityId === me, 15000)
  await sleep(600)
  b.chat('/kill @e[type=zombie]')
  await sleep(600)
  // モブの攻撃（ActorEvent 4）は ents.rs が腕振り（swing_animation）で送る。ゾンビに ENTITY_EVENT 4 は送らない
  const zs = rec.since(t0, 'spawn_entity').filter((x) => x.d.type === b.registry.entitiesByName.zombie?.id).map((x) => x.d.entityId)
  const sw = rec.since(t0, 'swing_animation').filter((x) => zs.includes(x.d.entityId))
  const st4 = rec.since(t0, 'entity_status').filter((x) => zs.includes(x.d.entityId) && x.d.entityStatus === 4)
  const an0 = rec.since(t0, 'animation').filter((x) => zs.includes(x.d.entityId) && x.d.animation === 0)
  console.log(`  ゾンビの攻撃: swing_animation ${sw.length}・entity_status 4 ${st4.length}・animation 0 ${an0.length}`)
  if (sw.length && !st4.length && !an0.length) ok('ゾンビの攻撃は腕振り（swing_animation）だけ'); else ng(`ゾンビの攻撃: swing ${sw.length}・status4 ${st4.length}・animate0 ${an0.length}`)
  const dmg = rec.since(t0, 'damage_event').filter((x) => x.d.entityId === me)
  const hurt = snds(t0).filter((x) => /player\.hurt/.test(sndName(x)))
  console.log(`  殴られた: damage_event(自分) ${dmg.length}・player.hurt の音 ${hurt.length}`)
  if (dmg.length && !hurt.length) ok(`自分の痛い音は送らない（damage_event ${dmg.length} でクライアントが鳴らす）`)
  else ng(`自分の痛い音: damage_event ${dmg.length}・音 ${hurt.length}`)
  // 壊す（土を置いて掘る。試験のワールドは下に deny があるので、OP のクリエイティブで）
  b.chat('/gamemode creative')
  b.chat('/effect @s instant_health 1 10')
  const base = b.entity.position.floored()
  const at = base.offset(2, 0, 0)
  b.chat(`/setblock ${at.x} ${at.y} ${at.z} dirt`)
  b.chat(`/setblock ${at.x} ${at.y - 1} ${at.z} stone`)
  await sleep(1200)
  const blk = b.blockAt(at)
  t0 = Date.now()
  try { await withTimeout(b.dig(blk, true), 8000, '掘る') } catch (e) { ng(`掘れない: ${e.message}（${blk && blk.name}）`) }
  await sleep(1000)
  const same = (p) => p && Math.floor(p.x) === at.x && Math.floor(p.y) === at.y && Math.floor(p.z) === at.z
  const ev = rec.since(t0, 'world_event').filter((x) => x.d.effectId === 2001 && same(x.d.location))
  const crack = rec.since(t0, 'block_break_animation').filter((x) => same(x.d.location))
  const bsnd = snds(t0).filter((x) => /\.break$/.test(sndName(x)))
  console.log(`  掘った ${blk && blk.name}: 2001 ${ev.length}・ひび ${crack.length}・壊す音 ${bsnd.length}・今 ${b.blockAt(at)?.name}`)
  if (b.blockAt(at)?.name === 'air' && !ev.length && !crack.length && !bsnd.length) ok('自分で壊した粒・音・ひびは送らない')
  else ng(`自分で壊した: 2001 ${ev.length}・ひび ${crack.length}・音 ${bsnd.length}`)
  // 置く
  await sleep(800)
  await b.creative.setInventorySlot(36, new (require('prismarine-item')(b.registry))(b.registry.itemsByName.dirt.id, 4))
  await sleep(500)
  b.setQuickBarSlot(0)
  await sleep(300)
  console.log(`  置く前: 自分 ${b.entity.position}・手 ${b.heldItem?.name}・下 ${b.blockAt(at.offset(0, -1, 0))?.name}`)
  t0 = Date.now()
  try { await withTimeout(b.placeBlock(b.blockAt(at.offset(0, -1, 0)), new (require('vec3').Vec3)(0, 1, 0)), 5000, '置く') } catch (e) { console.log(`  置く: ${e.message}`) }
  await sleep(1000)
  const psnd = snds(t0).filter((x) => /\.place$/.test(sndName(x)))
  console.log(`  置いた: 今 ${b.blockAt(at)?.name}・置く音 ${psnd.length}（${psnd.map(sndName).join('・')}）`)
  if (b.blockAt(at)?.name === 'dirt' && !psnd.length) ok('自分で置いた音は送らない')
  else ng(`自分で置いた: ${b.blockAt(at)?.name}・音 ${psnd.length}`)
  // 拾う動きの数（5 個投げて拾う）
  await b.creative.setInventorySlot(37, new (require('prismarine-item')(b.registry))(b.registry.itemsByName.cobblestone.id, 5))
  await sleep(500)
  b.chat('/gamemode survival')
  await sleep(500)
  t0 = Date.now()
  await b.look(0, -Math.PI / 2, true) // 足元へ落とす
  const cs = b.inventory.slots[37]
  console.log(`  投げる前: 枠37 ${cs?.name}×${cs?.count}`)
  if (cs) { try { await b.tossStack(cs) } catch (e) { console.log(`  投げる: ${e.message}`) } }
  await sleep(1500)
  const drop = Object.values(b.entities).filter((e) => e.name === 'item').sort((x, y) => x.position.distanceTo(b.entity.position) - y.position.distanceTo(b.entity.position))[0]
  if (drop) b.chat(`/tp @s ${drop.position.x.toFixed(2)} ${drop.position.y.toFixed(2)} ${drop.position.z.toFixed(2)}`) // 落ちた所へ行って拾う
  const col = await waitFor(rec, t0, 'collect', (d) => d.collectorEntityId === me, 12000)
  console.log(`  投げたあと: 枠37 ${JSON.stringify(b.inventory.slots[37]?.count)}・近くの物 ${Object.values(b.entities).filter((e) => e.name === 'item').map((e) => e.position.distanceTo(b.entity.position).toFixed(1)).join(',')}・collect 全部 ${JSON.stringify(rec.since(t0, 'collect').map((x) => x.d))}`)
  console.log(`  拾った: ${col ? JSON.stringify(col.d) : 'collect が来ない'}`)
  if (col && col.d.pickupItemCount === 5) ok('拾う動きの数 = 5'); else ng(`拾う動きの数: ${col && col.d.pickupItemCount}`)
  b.chat('/gamemode creative')
  // ほかの人の操作の効果はそのまま（コマンドで壊すのはその場の粒と音が来る）
  t0 = Date.now()
  b.chat(`/setblock ${at.x} ${at.y} ${at.z} air destroy`)
  await sleep(1000)
  const other = rec.since(t0, 'world_event').filter((x) => x.d.effectId === 2001)
  if (other.length) ok(`自分で壊していないもの（setblock destroy）の 2001 は届く ${other.length}`)
  else ng('setblock destroy の 2001 が来ない')
}
// MoLang の変数（スクリプトの MolangVariableMap）の色: 試験用の行動パックが入ってから 3 秒後に色つきの粒を出す
async function molang (b, rec) {
  const t0 = Date.now()
  await sleep(8000)
  const dust = rec.since(t0 - 60000, 'world_particles').map((x) => JSON.stringify(x.d.particle ?? x.d)).filter((s) => /dust/.test(s))
  console.log(`  色つきの粒: ${dust.join(' / ')}`)
  if (dust.length) ok(`MoLang の色の粒 ${dust.length}`); else ng('MoLang の色の粒が来ない')
}
async function eat (b, rec, E, show) {
  let t0, e
  // 食べ物（金のりんご: 再生・衝撃吸収）
  b.chat('/give @s golden_apple 2')
  await sleep(1500)
  const ga = b.inventory.items().find((i) => i.name === 'golden_apple')
  if (ga) await b.equip(ga, 'hand')
  t0 = Date.now()
  try { await withTimeout(b.consume(), 8000, '食べる') } catch (e2) { console.log(`  食べる: ${e2.message}`) }
  await sleep(1000)
  await sleep(2000)
  e = E(t0)
  console.log(`  （効果のパケット全部: ${show(rec.since(0, 'entity_effect'))}）`)
  console.log(`  金のりんご: ${show(e)}`)
  if (e.some((x) => x.d.effectId === 9) && e.some((x) => x.d.effectId === 21)) ok('金のりんご: 再生・衝撃吸収'); else ng(`金のりんご: ${show(e)}`)
  // ポーション（飲む: 俊敏）
  b.chat('/give @s potion 1 14')
  await sleep(1500)
  const pot = b.inventory.items().find((i) => i.name === 'potion')
  t0 = Date.now()
  if (pot) { await b.equip(pot, 'hand'); try { await withTimeout(b.consume(), 8000, '飲む') } catch (e4) { console.log(`  飲む: ${e4.message}`) } }
  await sleep(1000)
  await sleep(2000)
  e = E(t0)
  console.log(`  （効果のパケット全部: ${show(rec.since(0, 'entity_effect'))}）`)
  console.log(`  ポーション（${pot ? '持った' : '無い'}）: ${show(e)}`)
  if (e.length) ok(`ポーション: ${show(e)}`); else ng('ポーション: 効果が来ない')
}
// 効果（アイコン・粒）: /effect・消す・食べ物・ポーション・次元移動・死んで戻る・モブの粒の色
async function eff (b, rec) {
  const me = b.entity.id
  const E = (t0) => rec.since(t0, 'entity_effect').filter((x) => x.d.entityId === me)
  const R = (t0) => rec.since(t0, 'remove_entity_effect').filter((x) => x.d.entityId === me)
  const show = (xs) => xs.map((x) => `${x.d.effectId}/${x.d.amplifier}/${x.d.duration}/f${x.d.flags}`).join(' ')
  b.chat('/gamemode survival')
  await sleep(800)
  // スクリプトの addEffect（試験の行動パック MolJava が入って 3 秒後に strength II・粒なし）
  await sleep(3000)
  const se = rec.since(0, 'entity_effect').filter((x) => x.d.entityId === me && x.d.effectId === 4)
  if (se.length) console.log(`  スクリプトの strength: ${show(se)}`)
  if (se.some((x) => x.d.amplifier === 1 && !(x.d.flags & 2) && (x.d.flags & 4))) ok('スクリプトの addEffect（粒なし）: アイコンあり・粒なし'); else console.log('  （スクリプトの効果は MOLBP=1 KARO_SCRIPTS=1 のときだけ）')
  let t0 = Date.now()
  b.chat('/effect @s speed 30 1')
  await waitFor(rec, t0, 'entity_effect', (d) => d.entityId === me, 5000)
  let e = E(t0)
  console.log(`  /effect speed: ${show(e)}`)
  if (e.some((x) => x.d.effectId === 0 && x.d.amplifier === 1 && (x.d.flags & 4) && (x.d.flags & 2))) ok('/effect: アイコンつきで届いた'); else ng(`/effect: ${show(e)}`)
  t0 = Date.now()
  b.chat('/effect @s night_vision 30 0 true')
  await sleep(1500)
  e = E(t0)
  console.log(`  粒を隠す: ${show(e)}`)
  if (e.some((x) => x.d.effectId === 15 && !(x.d.flags & 2) && (x.d.flags & 4))) ok('粒を隠した効果: visible なし・アイコンあり'); else ng(`粒を隠す: ${show(e)}`)
  // 次元を移る・入り直しのように送り直すか（respawn のあと）
  t0 = Date.now()
  b.chat('/execute in nether run tp @s 0 100 0')
  await sleep(4000)
  b.chat('/execute in overworld run tp @s -1.5 60 15016.5')
  await sleep(4000)
  e = E(t0)
  console.log(`  次元を移ったあと: ${show(e)}・respawn ${rec.since(t0, 'respawn').length}`)
  if (e.some((x) => x.d.effectId === 0) && e.some((x) => x.d.effectId === 15)) ok('次元を移ったあと効果を送り直した'); else ng(`次元を移ったあと: ${show(e)}`)
  // 消す
  t0 = Date.now()
  b.chat('/effect @s clear')
  await sleep(1500)
  const r = R(t0)
  console.log(`  clear: remove ${r.map((x) => x.d.effectId).join(',')}`)
  if (r.length >= 2) ok(`clear: remove_entity_effect ${r.length}`); else ng(`clear: ${r.length}`)
  await eat(b, rec, E, show)
  // モブの粒の色（effect_particles）
  t0 = Date.now()
  b.chat('/summon zombie ~3 ~ ~')
  await sleep(1500)
  b.chat('/effect @e[type=zombie] speed 30 0') // アンデッドに毒は効かない
  await sleep(2500)
  const zs = rec.since(t0, 'spawn_entity').filter((x) => x.d.type === b.registry.entitiesByName.zombie?.id).map((x) => x.d.entityId)
  const md = rec.since(t0, 'entity_metadata').filter((x) => zs.includes(x.d.entityId)).flatMap((x) => x.d.metadata).filter((m) => m.key === 10)
  console.log(`  ゾンビの効果の粒: ${JSON.stringify(md.map((m) => m.value))}`)
  if (md.some((m) => Array.isArray(m.value) && m.value.length)) ok('モブの効果の粒（effect_particles）が届いた'); else ng('モブの効果の粒が来ない')
  b.chat('/kill @e[type=zombie]')
  // 死んで戻ったあと（効果は消える。前の効果を出したままにしない）
  b.chat('/effect @s speed 60 0')
  await sleep(1000)
  t0 = Date.now()
  b.chat('/kill @s')
  await sleep(1500)
  try { b.respawn() } catch (e5) {}
  await sleep(3000)
  console.log(`  死んで戻った: remove ${R(t0).map((x) => x.d.effectId).join(',')}・respawn ${rec.since(t0, 'respawn').length}・effect ${show(E(t0))}`)
}
globalThis.fxMore = async (b, rec, h) => { if (h.test === 'eat') { const me = b.entity.id; await eat(b, rec, (t0) => rec.since(t0, 'entity_effect').filter((x) => x.d.entityId === me), (xs) => xs.map((x) => `${x.d.effectId}/${x.d.amplifier}/${x.d.duration}/f${x.d.flags}`).join(' ')); return } if (h.test === 'eff') { await eff(b, rec); return } if (h.test === 'molang') { await molang(b, rec); return } if (h.test === 'self') { await self(b, rec); return } if (h.test === 'all' || h.test === 'fx' || h.test === 'custom') await effects(b, rec, h.test === 'custom' || h.test === 'all') }

;(async () => {
  const b = mineflayer.createBot({ host, port, username: name, version: '26.3', auth: 'offline', checkTimeoutInterval: 60000 })
  const rec = recorder(b)
  try {
    await withTimeout(new Promise((res, rej) => { b.once('spawn', res); b.once('kicked', (r) => rej(new Error('kicked ' + JSON.stringify(r)))); b.once('error', rej) }), 90000, 'spawn')
    ok(`入れた: ${b.entity.position}`)
    await withTimeout(b.waitForChunksToLoad(), 30000, 'チャンク')
    await sleep(1000)
    const t0 = Date.now()
    if (test === 'kb' || test === 'all') await kb(b, rec)
    if (globalThis.fxMore) await globalThis.fxMore(b, rec, { ok, ng, sleep, waitFor, test })
    console.log('  届いたパケット:', [...rec.names(t0)].sort((a, c) => c[1] - a[1]).map(([k, v]) => `${k}×${v}`).join(' '))
  } catch (e) { ng(e.message) }
  b.quit()
  await sleep(500)
  process.exit(failed ? 1 : 0)
})()
