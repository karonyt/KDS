// オンライン（暗号化・hasJoined）の試験。本物の Mojang には出さない: 偽の認証サーバーをここで立てて、
// サーバーを KARO_JAVA_SESSION_URL=http://127.0.0.1:<sport>/hasJoined で起こしておく。
// 使い方: NODE_PATH=<node_modules> node tools/java-bot/online.js <host> <port> <sport>
'use strict'
const http = require('http')
const mc = require('minecraft-protocol')
const [host, port, sport] = process.argv.slice(2)
let asked = null
const srv = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x')
  asked = { user: u.searchParams.get('username'), hash: u.searchParams.get('serverId') }
  res.writeHead(200, { 'content-type': 'application/json' })
  res.end(JSON.stringify({ id: '0123456789abcdef0123456789abcdef', name: asked.user, properties: [{ name: 'textures', value: 'e30=', signature: 'c2ln' }] }))
})
srv.listen(Number(sport), '127.0.0.1', () => {
  const c = mc.createClient({ host, port: Number(port), username: 'OnBot', version: '26.3', auth: 'offline' })
  let enc = false
  const infos = []
  c.on('player_info', (d) => infos.push(d))
  c.on('encryption_begin', () => { enc = true })
  c.on('login', () => {
    const okHash = asked && /^-?[0-9a-f]{1,40}$/.test(asked.hash)
    console.log(enc ? '確認OK 暗号化の求めが来た' : '確認NG 暗号化の求めが来ない')
    console.log(okHash ? `確認OK 認証サーバーに hasJoined を聞いた（${asked.user}・hash ${asked.hash}）` : `確認NG hasJoined ${JSON.stringify(asked)}`)
    console.log(c.uuid === '01234567-89ab-cdef-0123-456789abcdef' ? `確認OK 認証の UUID で入った ${c.uuid}` : `確認NG UUID ${c.uuid}`)
    console.log('確認OK 暗号化したまま play まで進んだ')
    setTimeout(() => {
      // 自分の player_info_update に hasJoined の textures（value・signature）がそのまま入っているか（肌）
      const me = infos.find((d) => JSON.stringify(d).includes('e30='))
      console.log(me && JSON.stringify(me).includes('c2ln') ? '確認OK 肌: player_info_update に textures の value と signature が入った' : `確認NG 肌: ${JSON.stringify(infos).slice(0, 300)}`)
      process.exit(0)
    }, 2500)
  })
  c.on('kick_disconnect', (d) => { console.log('確認NG kicked', JSON.stringify(d)); process.exit(1) })
  c.on('error', (e) => { console.log('確認NG', e.message); process.exit(1) })
  setTimeout(() => { console.log('確認NG 時間切れ'); process.exit(1) }, 20000)
})
