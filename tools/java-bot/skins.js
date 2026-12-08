// 肌の橋渡しの試験（src/java/skins.rs）。本物の Mojang・GeyserMC には出さない: ここで偽物を立てる。
//   - 偽の認証サーバー（hasJoined）: textures に、ここで配る PNG（64x32 の古い形・slim・マント）の URL を入れて返す
//   - 偽の GeyserMC Global API: GET /v2/skin/<xuid> と、WebSocket /ws（Geyser の uploadSkin の JSON を受け、SKIN_UPLOADED を返す）
// サーバーは次で起こしておく:
//   KARO_JAVA_SESSION_URL=http://127.0.0.1:<sport>/hasJoined KARO_SKIN_TEXTURE_HOSTS=127.0.0.1:<sport>
//   KARO_GEYSER_API=http://127.0.0.1:<sport> KARO_GEYSER_WS=ws://127.0.0.1:<sport>/ws KARO_SKIN_UPLOAD_UNVERIFIED=1
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/skins.js <host> <port> <sport> <統合版の人の表示名> [wsfail] [秒]
//   wsfail: WebSocket をすぐ閉じる（GET に切り替わるかを見る）
// 統合版の人は gt-join（KARO_XUID を付けて skin / skinchange）で同時に入れる。
'use strict'
const http = require('http')
const crypto = require('crypto')
const zlib = require('zlib')
const mc = require('minecraft-protocol')
const [host, port, sport, bedrockName, mode = '', secsS = '25'] = process.argv.slice(2)
const wsfail = mode === 'wsfail'
// 試験の統合版の人の XUID（サーバーの KARO_SKIN_TEST_XUIDS と同じ。gophertunnel の自己署名のログインは XUID を入れられない）
const TEST_XUIDS = { BedA: '2535400000000001', BedB: '2535400000000002' }

function png (w, h, fill) {
  const raw = Buffer.alloc((w * 4 + 1) * h)
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const c = fill(x, y)
      c.forEach((v, i) => { raw[y * (w * 4 + 1) + 1 + x * 4 + i] = v })
    }
  }
  const crcTable = []
  for (let n = 0; n < 256; n++) { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; crcTable[n] = c >>> 0 }
  const crc = (b) => { let c = 0xffffffff; for (const x of b) c = crcTable[(c ^ x) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0 }
  const chunk = (t, d) => { const l = Buffer.alloc(4); l.writeUInt32BE(d.length); const td = Buffer.concat([Buffer.from(t), d]); const c = Buffer.alloc(4); c.writeUInt32BE(crc(td)); return Buffer.concat([l, td, c]) }
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 6
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0))])
}
// 古い 64x32: 頭の前（8..16, 8..16）は橙、右脚（0..16, 16..32）は x を色にする、ほかは灰
const skinPng = png(64, 32, (x, y) => (x >= 8 && x < 16 && y >= 8 && y < 16) ? [0xff, 0x88, 0x00, 0xff] : (y >= 16 && x < 16) ? [x * 10, 0x20, 0x20, 0xff] : [0x80, 0x80, 0x80, 0xff])
const capePng = png(64, 32, () => [0x10, 0x20, 0xc0, 0xff])
const base = `http://127.0.0.1:${sport}`
const textures = Buffer.from(JSON.stringify({ timestamp: 0, profileName: 'JSkin', textures: { SKIN: { url: `${base}/skin.png`, metadata: { model: 'slim' } }, CAPE: { url: `${base}/cape.png` } } })).toString('base64')

const got = { uploads: [], gets: [], tex: 0 }
const srv = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x')
  if (u.pathname === '/hasJoined') {
    res.writeHead(200, { 'content-type': 'application/json' })
    res.end(JSON.stringify({ id: '0123456789abcdef0123456789abcd01', name: u.searchParams.get('username'), properties: [{ name: 'textures', value: textures, signature: 'c2ln' }] }))
  } else if (u.pathname === '/skin.png' || u.pathname === '/cape.png') {
    got.tex++
    res.writeHead(200, { 'content-type': 'image/png' })
    res.end(u.pathname === '/skin.png' ? skinPng : capePng)
  } else if (u.pathname.startsWith('/v2/skin/')) {
    const xuid = u.pathname.split('/').pop()
    got.gets.push({ xuid, ua: req.headers['user-agent'] })
    res.writeHead(200, { 'content-type': 'application/json' })
    res.end(JSON.stringify({ hash: 'h', is_steve: false, texture_id: 't', value: Buffer.from('get-tex-' + xuid).toString('base64'), signature: 'get-sig' }))
  } else {
    res.writeHead(404); res.end()
  }
})
// WebSocket（マスクを外して読むだけの最小のもの）
srv.on('upgrade', (req, sock) => {
  const accept = crypto.createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64')
  sock.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`)
  const send = (obj) => { const p = Buffer.from(JSON.stringify(obj)); const h = p.length < 126 ? Buffer.from([0x81, p.length]) : Buffer.from([0x81, 126, p.length >> 8, p.length & 0xff]); sock.write(Buffer.concat([h, p])) }
  if (wsfail) { sock.end(Buffer.from([0x88, 2, 0x03, 0xea])); return }
  send({ event_id: 0, id: 1, verify_code: 'x', allow_subscribers: false })
  let buf = Buffer.alloc(0)
  sock.on('data', (d) => {
    buf = Buffer.concat([buf, d])
    while (buf.length >= 2) {
      const op = buf[0] & 0x0f
      let n = buf[1] & 0x7f; let off = 2
      if (n === 126) { if (buf.length < 4) return; n = buf.readUInt16BE(2); off = 4 } else if (n === 127) { if (buf.length < 10) return; n = Number(buf.readBigUInt64BE(2)); off = 10 }
      if (buf.length < off + 4 + n) return
      const m = buf.slice(off, off + 4); const p = Buffer.from(buf.slice(off + 4, off + 4 + n)).map((b, i) => b ^ m[i % 4])
      buf = buf.slice(off + 4 + n)
      if (op === 9) { sock.write(Buffer.concat([Buffer.from([0x8a, p.length]), p])); continue }
      if (op !== 1) continue
      const j = JSON.parse(p.toString())
      const keys = Object.keys(j).sort()
      // xuid は chain の最後の JWT の extraData から（本物の GeyserMC も同じものを見る）
      let xuid = ''
      const chain = j.chain_data || []
      for (const t of chain) { try { const c = JSON.parse(Buffer.from(t.split('.')[1], 'base64url')); if (c.extraData && c.extraData.XUID) xuid = c.extraData.XUID } catch (e) {} }
      if (j.token) { try { const c = JSON.parse(Buffer.from(j.token.split('.')[1], 'base64url')); if (c.xid) xuid = c.xid; else if (TEST_XUIDS[c.xname]) xuid = TEST_XUIDS[c.xname] } catch (e) {} }
      let cd = {}
      try { cd = JSON.parse(Buffer.from(j.client_data.split('.')[1], 'base64url')) } catch (e) {}
      got.uploads.push({ keys, xuid, ua: req.headers['user-agent'], skin: cd.SkinImageWidth + 'x' + cd.SkinImageHeight })
      setTimeout(() => send({ event_id: 2 }), 100)
      setTimeout(() => send({ event_id: 3, xuid, success: true, data: { hash: 'h', is_steve: false, texture_id: 't', value: Buffer.from('ws-tex-' + xuid).toString('base64'), signature: 'ws-sig' } }), 800)
    }
  })
  sock.on('error', () => {})
})
srv.listen(Number(sport), '127.0.0.1', () => {
  const c = mc.createClient({ host, port: Number(port), username: 'JSkin', version: '26.3', auth: 'offline' })
  const infos = []
  c.on('player_info', (d) => infos.push(d))
  c.on('player_remove', (d) => infos.push({ removed: d }))
  c.on('login', () => console.log('入った（Java）'))
  setTimeout(() => {
    // 統合版の人の textures（最後に届いたもの）
    let props = null
    let removed = 0
    for (const d of infos) {
      if (d.removed) { removed++; continue }
      for (const e of d.data || []) {
        const n = e.player && e.player.name
        if (n === bedrockName) props = e.player.properties
      }
    }
    console.log(`統合版の人 ${bedrockName} の properties: ${JSON.stringify(props)}（一覧から消した回数 ${removed}）`)
    const want = wsfail ? 'get-sig' : 'ws-sig'
    const p = (props || []).find((x) => x.key === 'textures' || x.name === 'textures')
    console.log(p && JSON.stringify(p).includes(want) ? `確認OK ①: Java から見た ${bedrockName} の textures に ${want} が入った` : `確認NG ①: textures ${JSON.stringify(props)}`)
    console.log(`GeyserMC（偽）: アップロード ${JSON.stringify(got.uploads)}・GET ${JSON.stringify(got.gets)}・PNG を配った回数 ${got.tex}`)
    if (!wsfail) {
      const u = got.uploads[0]
      console.log(u && ['chain_data,client_data', 'client_data,token'].includes(u.keys.join(',')) && u.ua === 'karo-server/0.1' ? `確認OK 上げた中身は ${u.keys.join('・')} だけ・User-Agent karo-server/0.1` : `確認NG 上げた中身 ${JSON.stringify(got.uploads)}`)
    }
    process.exit(0)
  }, Number(secsS) * 1000)
  c.on('kick_disconnect', (d) => { console.log('確認NG kicked', JSON.stringify(d)); process.exit(1) })
  c.on('error', (e) => { console.log('確認NG', e.message); process.exit(1) })
})
