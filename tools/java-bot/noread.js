// noread: 入ってから受け取るのをやめる（ソケットを止める）。サーバーが何秒で切るか、またはこちらが歩いても溜まり続けないかを見る。
// 使い方: node noread.js <host> <port> [秒] [名前]
const mc = require('minecraft-protocol')
const [host, port, secs = '120', name = 'JNoRead'] = process.argv.slice(2)
const c = mc.createClient({ host, port: +port, username: name, auth: 'offline', version: '26.3' })
let start = 0
c.on('login', () => {
  setTimeout(() => {
    start = Date.now()
    c.socket.pause()
    console.log('noread: 入った。受け取るのを止める')
    let x = 0
    const iv = setInterval(() => {
      x += 0.5
      try { c.write('position', { x: x, y: 100, z: 0, flags: { onGround: false, hasHorizontalCollision: false } }) } catch (e) {}
    }, 50)
    c.socket.on('close', () => { clearInterval(iv); console.log(`noread: ${((Date.now() - start) / 1000).toFixed(0)} 秒で切られた`); process.exit(0) })
  }, 3000)
})
c.on('error', e => console.log('noread: error', e.message))
setTimeout(() => { console.log(`noread: ${secs} 秒たっても切られなかった`); process.exit(0) }, (+secs + 5) * 1000)
