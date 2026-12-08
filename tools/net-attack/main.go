// net-attack: 自分の試験用 karo-server（127.0.0.1）にだけ当てる、壊れた・悪意のある通信の試験。
// 外のサーバー・本番には当てない（宛先が 127.0.0.1 / ::1 でなければ断る）。
//
//	net-attack <host:port> <試験> [数]
//
// 試験:
//
//	longline   HTTP の 1 行目を改行なしで 64MB 送る（行の長さの上限）
//	slowloris  TCP を [数] 本開け、1 バイトずつゆっくり送る（同時に開ける数・時間の上限）
//	offers     WebRTC の offer を [数] 個送り、ICE を始めずに放置（つながりかけの数と時間の上限）
//	udpflood   でたらめな UDP と RakNet の ping を [数] 個（列の上限・反射の上限）
//	raw        NetherNet でつなぎ、壊れたまとめ（ゴミ・順番違い・圧縮爆弾・大きい・不正な JWT・数の洪水）を送る
//	idle       NetherNet でつないで何も送らない（入る途中の放置で切られるか。[数] 秒待つ）
//	fuzz       ふつうに入ってから、全部のパケット番号へ壊れた中身を [数] 回ずつ送る
//	dup        同じ名前で 2 回入る（前の接続が「別の場所でログイン」で切られ、後の接続が残るか）
//	j*         Java の口への試験（java.go）
//	rakflood   RakNet の接続を開いてから壊れたフレーム・分割・ACK を [数] 個（raknet.go）
//	idlekick   放置で切られるか（何を動いたと数えるか、idle.go。NA_NET=raknet で BDS）
//	devices    機種ごとの client data（Switch・PS・Xbox・スマホ・PC）で入る（devices.go）
//	noread     入ってから受け取るのをやめる（[数] 秒のうちに切られるか、noread.go）
//	alive      ふつうに入れるか（ほかの試験の前後に使う）
package main

import (
	"bufio"
	"bytes"
	"compress/flate"
	"context"
	"encoding/base64"
	"encoding/binary"
	"fmt"
	"math/rand"
	"net"
	"net/http"
	"os"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/pion/webrtc/v4"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var addr string

func main() {
	if len(os.Args) < 3 {
		fmt.Println("使い方: net-attack <host:port> <試験> [数]")
		os.Exit(2)
	}
	addr = os.Args[1]
	host, _, err := net.SplitHostPort(addr)
	if err != nil || !(host == "127.0.0.1" || host == "::1" || host == "localhost") {
		fmt.Println("NG 宛先は 127.0.0.1 だけ（自分の試験用サーバー）")
		os.Exit(2)
	}
	n := 0
	if len(os.Args) > 3 {
		n, _ = strconv.Atoi(os.Args[3])
	}
	switch os.Args[2] {
	case "longline":
		longline()
	case "slowloris":
		slowloris(def(n, 300))
	case "offers":
		offers(def(n, 200))
	case "udpflood":
		udpflood(def(n, 200000))
	case "raw":
		raw()
	case "idle":
		idle(def(n, 75))
	case "fuzz":
		fuzz(def(n, 3))
	case "dup":
		dup()
	case "jidle":
		jidle(def(n, 50))
	case "jslow":
		jslow(def(n, 50))
	case "jbig":
		jbig()
	case "jflood":
		jflood(def(n, 200))
	case "jbomb":
		jbomb(def(n, 20))
	case "jstatus":
		fmt.Println("jstatus: protocol", jstatus())
	case "rakflood":
		rakflood(def(n, 100000))
	case "idlekick":
		idlekick(def(n, 150), os.Getenv("NA_IDLE"))
	case "devices":
		devices()
	case "noread":
		noread(def(n, 90))
	case "alive":
		if err := alive("Alive"); err != nil {
			fmt.Println("NG 入れない:", err)
			os.Exit(1)
		}
		fmt.Println("OK 入れる")
	default:
		fmt.Println("知らない試験", os.Args[2])
		os.Exit(2)
	}
}

func def(n, d int) int {
	if n <= 0 {
		return d
	}
	return n
}

// ふつうに入ってスポーンまで進む
func alive(name string) error {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	d := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: name}}
	c, err := d.DialContextNetwork(ctx, minecraft.NetherNet{}, "http://"+addr)
	if err != nil {
		return err
	}
	defer c.Close()
	return c.DoSpawnContext(ctx)
}

func dup() {
	join := func() (*minecraft.Conn, error) {
		ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		defer cancel()
		d := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: "DupTester"}}
		c, err := d.DialContextNetwork(ctx, minecraft.NetherNet{}, "http://"+addr)
		if err != nil {
			return nil, err
		}
		return c, c.DoSpawnContext(ctx)
	}
	a, err := join()
	if err != nil {
		fmt.Println("NG 1 回目:", err)
		return
	}
	gone := make(chan string, 1)
	go func() {
		for {
			pk, err := a.ReadPacket()
			if err != nil {
				gone <- "閉じた: " + short(err)
				return
			}
			if d, ok := pk.(*packet.Disconnect); ok {
				gone <- "Disconnect: " + d.Message
				return
			}
		}
	}()
	b, err := join()
	if err != nil {
		fmt.Println("NG 2 回目:", err)
		return
	}
	defer b.Close()
	select {
	case why := <-gone:
		fmt.Println("dup: 前の接続は", why)
	case <-time.After(8 * time.Second):
		fmt.Println("dup: 前の接続が 8 秒たっても残っている（二重に入れている）")
	}
	b.WritePacket(&packet.Text{TextType: packet.TextTypeChat, Message: "dup ok"})
	b.Flush()
	time.Sleep(500 * time.Millisecond)
	fmt.Println("dup: 後の接続は入ったまま")
}

func statusOK() bool {
	cl := http.Client{Timeout: 5 * time.Second}
	r, err := cl.Get("http://" + addr + "/v1/join")
	if err != nil {
		return false
	}
	r.Body.Close()
	return r.StatusCode == 200
}

func longline() {
	c, err := net.Dial("tcp", addr)
	if err != nil {
		fmt.Println("NG", err)
		return
	}
	defer c.Close()
	c.SetWriteDeadline(time.Now().Add(20 * time.Second))
	buf := bytes.Repeat([]byte("A"), 1<<20)
	c.Write([]byte("GET /"))
	sent := 0
	for i := 0; i < 64; i++ {
		if _, err := c.Write(buf); err != nil {
			break
		}
		sent++
	}
	fmt.Printf("longline: %d MB 送れた（上限があれば少しで切られる）\n", sent)
	fmt.Println("状態の GET:", statusOK())
}

func slowloris(n int) {
	var open atomic.Int32
	var conns []net.Conn
	for i := 0; i < n; i++ {
		c, err := net.Dial("tcp", addr)
		if err != nil {
			continue
		}
		c.Write([]byte("POST /v1/join/1 HTTP/1.1\r\n"))
		conns = append(conns, c)
		open.Add(1)
	}
	fmt.Printf("slowloris: %d 本開けた\n", len(conns))
	var wg sync.WaitGroup
	alivec := make([]bool, len(conns))
	for i, c := range conns {
		wg.Add(1)
		go func(i int, c net.Conn) {
			defer wg.Done()
			for k := 0; k < 6; k++ {
				c.SetWriteDeadline(time.Now().Add(2 * time.Second))
				if _, err := c.Write([]byte("X")); err != nil {
					return
				}
				time.Sleep(3 * time.Second)
			}
			// 18 秒たっても切られていないか（読んでみる）
			c.SetReadDeadline(time.Now().Add(500 * time.Millisecond))
			b := make([]byte, 1)
			_, err := c.Read(b)
			if ne, ok := err.(net.Error); ok && ne.Timeout() {
				alivec[i] = true
			}
		}(i, c)
	}
	time.Sleep(2 * time.Second)
	fmt.Println("ゆっくり送られている最中の状態の GET:", statusOK())
	wg.Wait()
	left := 0
	for _, a := range alivec {
		if a {
			left++
		}
	}
	fmt.Printf("slowloris: 18 秒後にまだ開いていた %d 本（期限 10 秒なら 0）\n", left)
	for _, c := range conns {
		c.Close()
	}
}

func makeOffer() (string, error) {
	pc, err := webrtc.NewPeerConnection(webrtc.Configuration{})
	if err != nil {
		return "", err
	}
	defer pc.Close()
	if _, err := pc.CreateDataChannel("ReliableDataChannel", nil); err != nil {
		return "", err
	}
	o, err := pc.CreateOffer(nil)
	if err != nil {
		return "", err
	}
	g := webrtc.GatheringCompletePromise(pc)
	if err := pc.SetLocalDescription(o); err != nil {
		return "", err
	}
	<-g
	return pc.LocalDescription().SDP, nil
}

func offers(n int) {
	sdp, err := makeOffer()
	if err != nil {
		fmt.Println("NG offer を作れない:", err)
		return
	}
	cl := http.Client{Timeout: 20 * time.Second}
	codes := map[int]int{}
	var mu sync.Mutex
	var wg sync.WaitGroup
	sem := make(chan struct{}, 32)
	t := time.Now()
	for i := 0; i < n; i++ {
		wg.Add(1)
		sem <- struct{}{}
		go func(i int) {
			defer wg.Done()
			defer func() { <-sem }()
			req, _ := http.NewRequest("POST", fmt.Sprintf("http://%s/v1/join/%d", addr, rand.Uint64()), strings.NewReader(sdp))
			req.Header.Set("Content-Type", "application/sdp")
			// NA_XFF=203.0.113.5: 中継（nginx）を通った人のふりをする（127.0.0.1 は中継として信じられる）
			if x := os.Getenv("NA_XFF"); x != "" {
				req.Header.Set("X-Real-IP", x)
			}
			r, err := cl.Do(req)
			code := -1
			if err == nil {
				code = r.StatusCode
				r.Body.Close()
			}
			mu.Lock()
			codes[code]++
			mu.Unlock()
		}(i)
	}
	wg.Wait()
	fmt.Printf("offers: %d 個を %v で送った 答え=%v\n", n, time.Since(t).Round(time.Millisecond), codes)
}

func udpflood(n int) {
	c, err := net.Dial("udp", addr)
	if err != nil {
		fmt.Println("NG", err)
		return
	}
	defer c.Close()
	magic := []byte{0x00, 0xff, 0xff, 0x00, 0xfe, 0xfe, 0xfe, 0xfe, 0xfd, 0xfd, 0xfd, 0xfd, 0x12, 0x34, 0x56, 0x78}
	ping := append([]byte{0x01, 0, 0, 0, 0, 0, 0, 0, 1}, magic...)
	ping = append(ping, make([]byte, 8)...)
	junk := make([]byte, 1200)
	got := atomic.Int64{}
	go func() {
		b := make([]byte, 2000)
		for {
			c.SetReadDeadline(time.Now().Add(3 * time.Second))
			if _, err := c.Read(b); err != nil {
				return
			}
			got.Add(1)
		}
	}()
	t := time.Now()
	for i := 0; i < n; i++ {
		if i%2 == 0 {
			c.Write(ping)
		} else {
			rand.Read(junk)
			junk[0] = byte(0x80 + rand.Intn(0x40)) // STUN/DTLS にも RakNet にも見えない
			c.Write(junk)
		}
	}
	fmt.Printf("udpflood: %d 個を %v で送った\n", n, time.Since(t).Round(time.Millisecond))
	time.Sleep(3500 * time.Millisecond)
	fmt.Printf("udpflood: 返ってきた %d 個（127.0.0.1 は反射の上限の外）\n", got.Load())
}

func varuint(b *bytes.Buffer, v uint32) {
	for v >= 0x80 {
		b.WriteByte(byte(v) | 0x80)
		v >>= 7
	}
	b.WriteByte(byte(v))
}

func batch(pks ...[]byte) []byte {
	var b bytes.Buffer
	for _, p := range pks {
		varuint(&b, uint32(len(p)))
		b.Write(p)
	}
	return b.Bytes()
}

func pkt(id uint32, payload []byte) []byte {
	var b bytes.Buffer
	varuint(&b, id)
	b.Write(payload)
	return b.Bytes()
}

func deflate(b []byte) []byte {
	var o bytes.Buffer
	w, _ := flate.NewWriter(&o, 9)
	w.Write(b)
	w.Close()
	return o.Bytes()
}

func rns() []byte {
	p := make([]byte, 4)
	binary.BigEndian.PutUint32(p, uint32(protoVersion()))
	return pkt(193, p)
}

func protoVersion() int {
	if v := os.Getenv("KARO_PROTO"); v != "" {
		n, _ := strconv.Atoi(v)
		return n
	}
	return int(protocol.CurrentProtocol)
}

func loginPk(chain, token string) []byte {
	var req bytes.Buffer
	binary.Write(&req, binary.LittleEndian, int32(len(chain)))
	req.WriteString(chain)
	binary.Write(&req, binary.LittleEndian, int32(len(token)))
	req.WriteString(token)
	var p bytes.Buffer
	binary.Write(&p, binary.BigEndian, int32(protoVersion()))
	varuint(&p, uint32(req.Len()))
	p.Write(req.Bytes())
	return pkt(1, p.Bytes())
}

// 1 回つないで、送って、切られるまでの時間を見る
func rawCase(name string, f func(c net.Conn) error) {
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	c, err := minecraft.NetherNet{}.DialContext(ctx, "http://"+addr)
	if err != nil {
		fmt.Printf("raw %-14s つなげない: %v\n", name, err)
		return
	}
	defer c.Close()
	t := time.Now()
	if err := f(c); err != nil {
		fmt.Printf("raw %-14s 送る途中で切れた %v: %v\n", name, time.Since(t).Round(time.Millisecond), err)
		return
	}
	// 切られるのを待つ（8 秒まで）。切る合図（Disconnect パケット）が届いたか、接続が閉じたかを見る
	done := make(chan string, 1)
	go func() {
		b := make([]byte, 1<<20)
		for {
			n, err := c.Read(b)
			if err != nil {
				done <- "閉じた: " + short(err)
				return
			}
			// まとめの中に Disconnect（id 5）があれば、切られたとみなす（圧縮されているので中は見ない。大きさだけ）
			_ = n
		}
	}()
	select {
	case why := <-done:
		fmt.Printf("raw %-14s %v で%s\n", name, time.Since(t).Round(time.Millisecond), why)
	case <-time.After(8 * time.Second):
		fmt.Printf("raw %-14s 8 秒たっても開いたまま（サーバーは生きている）\n", name)
	}
}

func short(err error) string {
	s := err.Error()
	if len(s) > 60 {
		s = s[:60]
	}
	return s
}

func raw() {
	settled := func(c net.Conn) error {
		if _, err := c.Write(batch(rns())); err != nil {
			return err
		}
		b := make([]byte, 4096)
		c.SetReadDeadline(time.Now().Add(5 * time.Second))
		_, err := c.Read(b) // NetworkSettings
		return err
	}
	rawCase("garbage", func(c net.Conn) error {
		g := make([]byte, 5000)
		rand.Read(g)
		_, err := c.Write(g)
		return err
	})
	rawCase("bad-length", func(c net.Conn) error {
		_, err := c.Write([]byte{0xff, 0xff, 0xff, 0xff, 0x0f, 1, 2, 3})
		return err
	})
	rawCase("login-first", func(c net.Conn) error {
		_, err := c.Write(batch(loginPk("{}", "")))
		return err
	})
	rawCase("wrong-proto", func(c net.Conn) error {
		p := make([]byte, 4)
		binary.BigEndian.PutUint32(p, 1)
		_, err := c.Write(batch(pkt(193, p)))
		return err
	})
	rawCase("bomb", func(c net.Conn) error {
		if err := settled(c); err != nil {
			return err
		}
		// 展開すると 1GB になる 1MB ほどのまとめ
		var o bytes.Buffer
		w, _ := flate.NewWriter(&o, 9)
		z := make([]byte, 1<<20)
		for i := 0; i < 1024; i++ {
			w.Write(z)
		}
		w.Close()
		_, err := c.Write(append([]byte{0}, o.Bytes()...))
		return err
	})
	rawCase("huge-raw", func(c net.Conn) error {
		if err := settled(c); err != nil {
			return err
		}
		big := make([]byte, 7<<20)
		rand.Read(big)
		big[0] = 0xff
		_, err := c.Write(big)
		return err
	})
	rawCase("bad-jwt", func(c net.Conn) error {
		if err := settled(c); err != nil {
			return err
		}
		chain := `{"Certificate":"{\"chain\":[\"x.!!!.y\"]}","AuthenticationType":0,"Token":""}`
		b := batch(loginPk(chain, "a.b.c"))
		_, err := c.Write(append([]byte{0}, deflate(b)...))
		return err
	})
	rawCase("bad-jwt2", func(c net.Conn) error {
		if err := settled(c); err != nil {
			return err
		}
		payload := base64.RawURLEncoding.EncodeToString([]byte(`{"extraData":{"displayName":` + strings.Repeat("[", 100000) + `}}`))
		chain := `{"chain":["h.` + payload + `.s"]}`
		b := batch(loginPk(chain, "h."+payload+".s"))
		_, err := c.Write(append([]byte{0}, deflate(b)...))
		return err
	})
	rawCase("neg-length", func(c net.Conn) error {
		if err := settled(c); err != nil {
			return err
		}
		var p bytes.Buffer
		binary.Write(&p, binary.BigEndian, int32(protoVersion()))
		varuint(&p, 8)
		binary.Write(&p, binary.LittleEndian, int32(-5))
		binary.Write(&p, binary.LittleEndian, int32(0x7fffffff))
		b := batch(pkt(1, p.Bytes()))
		_, err := c.Write(append([]byte{0xff}, b...))
		return err
	})
	rawCase("many-batches", func(c net.Conn) error {
		if err := settled(c); err != nil {
			return err
		}
		for i := 0; i < 3000; i++ {
			if _, err := c.Write([]byte{0xff, 1, 0x81}); err != nil {
				return err
			}
		}
		return nil
	})
	rawCase("many-packets", func(c net.Conn) error {
		if err := settled(c); err != nil {
			return err
		}
		var pks [][]byte
		for i := 0; i < 100000; i++ {
			pks = append(pks, []byte{0x81, 0x01})
		}
		_, err := c.Write(append([]byte{0}, deflate(batch(pks...))...))
		return err
	})
}

func idle(secs int) {
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	c, err := minecraft.NetherNet{}.DialContext(ctx, "http://"+addr)
	if err != nil {
		fmt.Println("NG", err)
		return
	}
	defer c.Close()
	t := time.Now()
	c.SetReadDeadline(time.Now().Add(time.Duration(secs) * time.Second))
	b := make([]byte, 4096)
	for {
		if _, err := c.Read(b); err != nil {
			fmt.Printf("idle: %v で終わり（%v）\n", time.Since(t).Round(time.Second), short(err))
			return
		}
	}
}

func fuzz(rounds int) {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	d := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: "Fuzz"}}
	c, err := d.DialContextNetwork(ctx, minecraft.NetherNet{}, "http://"+addr)
	if err != nil {
		fmt.Println("NG 入れない:", err)
		return
	}
	defer c.Close()
	if err := c.DoSpawnContext(ctx); err != nil {
		fmt.Println("NG スポーン:", err)
		return
	}
	go func() {
		for {
			if _, err := c.ReadPacket(); err != nil {
				return
			}
		}
	}()
	r := rand.New(rand.NewSource(int64(os.Getpid())))
	sent := 0
	skip := map[uint32]bool{1: true, 193: true, 143: true} // Login・RequestNetworkSettings・NetworkSettings はやり直しになるので除く
	for round := 0; round < rounds; round++ {
		for id := uint32(2); id < 360; id++ {
			if skip[id] {
				continue
			}
			var p []byte
			switch round % 3 {
			case 0:
				p = make([]byte, r.Intn(64))
			case 1:
				p = bytes.Repeat([]byte{0xff}, r.Intn(64)+1)
			default:
				p = make([]byte, r.Intn(400))
			}
			if round%3 != 1 {
				r.Read(p)
			}
			if err := c.WritePacket(&packet.Unknown{PacketID: id, Payload: p}); err != nil {
				fmt.Printf("fuzz: %d 個目（id %d）で切れた: %v\n", sent, id, short(err))
				return
			}
			sent++
			if sent%40 == 0 {
				c.Flush()
				time.Sleep(60 * time.Millisecond) // 入ってからの数の上限に当たらない速さ
			}
		}
	}
	c.Flush()
	time.Sleep(time.Second)
	fmt.Printf("fuzz: %d 個送った（切られずに済んだ。切られるのも可）\n", sent)
}

var _ = bufio.NewReader
