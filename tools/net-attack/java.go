package main

// Java の口（KARO_JAVA_PORT）への試験。宛先は main と同じく 127.0.0.1 だけ。
//
//	jidle  [数]  つないで何も送らない（何秒で切られるか）
//	jslow  [数]  handshake を 1 バイトずつ 2 秒おきに送る（入るまでの持ち時間で切られるか）
//	jbig         大きすぎる長さ（3MB・100KB）を送る（すぐ切られるか）
//	jflood [数]  一度に [数] 本つなぐ（KARO_NET_PER_IP=strict で IP ごとの上限が効くか）
//	jbomb  [数]  オフラインで login を通し、8MB に膨らむ圧縮パケットを [数] 個送る（展開の上限・落ちないか）
//	jstatus      状態の一覧が返るか（ほかの試験の前後に使う）

import (
	"bytes"
	"compress/zlib"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"sync"
	"sync/atomic"
	"time"
)

func jvar(b *bytes.Buffer, v int) {
	u := uint32(v)
	for u >= 0x80 {
		b.WriteByte(byte(u) | 0x80)
		u >>= 7
	}
	b.WriteByte(byte(u))
}

func jstr(b *bytes.Buffer, s string) {
	jvar(b, len(s))
	b.WriteString(s)
}

func jframe(body []byte) []byte {
	var b bytes.Buffer
	jvar(&b, len(body))
	b.Write(body)
	return b.Bytes()
}

func jhandshake(proto, next int) []byte {
	var b bytes.Buffer
	jvar(&b, 0)
	jvar(&b, proto)
	jstr(&b, "127.0.0.1")
	binary.Write(&b, binary.BigEndian, uint16(25565))
	jvar(&b, next)
	return jframe(b.Bytes())
}

func jreadVar(r io.Reader) (int, error) {
	var v uint32
	for i := 0; i < 5; i++ {
		var c [1]byte
		if _, err := io.ReadFull(r, c[:]); err != nil {
			return 0, err
		}
		v |= uint32(c[0]&0x7f) << (7 * i)
		if c[0]&0x80 == 0 {
			return int(v), nil
		}
	}
	return 0, fmt.Errorf("varint")
}

func jreadFrame(r io.Reader) ([]byte, error) {
	n, err := jreadVar(r)
	if err != nil {
		return nil, err
	}
	if n > 4<<20 {
		return nil, fmt.Errorf("大きい %d", n)
	}
	b := make([]byte, n)
	_, err = io.ReadFull(r, b)
	return b, err
}

// 状態の一覧を読んで protocol を返す（-1 なら失敗）
func jstatus() int {
	c, err := net.DialTimeout("tcp", addr, 3*time.Second)
	if err != nil {
		fmt.Println("jstatus: つながらない:", err)
		return -1
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(5 * time.Second))
	c.Write(jhandshake(0, 1))
	c.Write(jframe([]byte{0}))
	f, err := jreadFrame(c)
	if err != nil {
		fmt.Println("jstatus: 返事がない:", err)
		return -1
	}
	r := bytes.NewReader(f)
	jreadVar(r)
	l, _ := jreadVar(r)
	js := make([]byte, l)
	io.ReadFull(r, js)
	var st struct {
		Version struct{ Protocol int } `json:"version"`
	}
	json.Unmarshal(js, &st)
	return st.Version.Protocol
}

// c が閉じられるまでの時間（limit で打ち切り）
func jwaitClosed(c net.Conn, limit time.Duration) (time.Duration, bool) {
	start := time.Now()
	c.SetReadDeadline(time.Now().Add(limit))
	buf := make([]byte, 4096)
	for {
		_, err := c.Read(buf)
		if err != nil {
			if ne, ok := err.(net.Error); ok && ne.Timeout() {
				return time.Since(start), false
			}
			return time.Since(start), true
		}
	}
}

func jidle(n int) {
	var wg sync.WaitGroup
	var closed, open int32
	var worst time.Duration
	var mu sync.Mutex
	for i := 0; i < n; i++ {
		c, err := net.DialTimeout("tcp", addr, 3*time.Second)
		if err != nil {
			continue
		}
		wg.Add(1)
		go func() {
			defer wg.Done()
			defer c.Close()
			d, ok := jwaitClosed(c, 60*time.Second)
			if ok {
				atomic.AddInt32(&closed, 1)
				mu.Lock()
				if d > worst {
					worst = d
				}
				mu.Unlock()
			} else {
				atomic.AddInt32(&open, 1)
			}
		}()
	}
	wg.Wait()
	fmt.Printf("jidle: %d 本 → 切られた %d 本（いちばん遅くて %s）・60 秒後も開いていた %d 本\n", n, closed, worst.Round(time.Second), open)
}

func jslow(n int) {
	var wg sync.WaitGroup
	var closed, open int32
	var worst time.Duration
	var mu sync.Mutex
	hs := jhandshake(775, 2)
	for i := 0; i < n; i++ {
		c, err := net.DialTimeout("tcp", addr, 3*time.Second)
		if err != nil {
			continue
		}
		wg.Add(1)
		go func() {
			defer wg.Done()
			defer c.Close()
			start := time.Now()
			// 1 バイトずつ送り続ける（handshake のあとは名前の長さを大きく見せて終わらせない）
			stream := append(append([]byte{}, hs...), 0xff, 0x7f)
			for k := 0; time.Since(start) < 60*time.Second; k++ {
				b := byte(0x41)
				if k < len(stream) {
					b = stream[k]
				}
				if _, err := c.Write([]byte{b}); err != nil {
					break
				}
				c.SetReadDeadline(time.Now().Add(2 * time.Second))
				var x [1]byte
				if _, err := c.Read(x[:]); err != nil {
					if ne, ok := err.(net.Error); ok && ne.Timeout() {
						continue
					}
					break
				}
			}
			d := time.Since(start)
			if d < 59*time.Second {
				atomic.AddInt32(&closed, 1)
				mu.Lock()
				if d > worst {
					worst = d
				}
				mu.Unlock()
			} else {
				atomic.AddInt32(&open, 1)
			}
		}()
	}
	wg.Wait()
	fmt.Printf("jslow: %d 本 → 切られた %d 本（いちばん遅くて %s）・60 秒居座れた %d 本\n", n, closed, worst.Round(time.Second), open)
}

func jbig() {
	for _, size := range []int{3 << 20, 100 << 10} {
		c, err := net.DialTimeout("tcp", addr, 3*time.Second)
		if err != nil {
			fmt.Println("jbig: つながらない", err)
			return
		}
		var b bytes.Buffer
		jvar(&b, size)
		c.Write(b.Bytes())
		// 中身も少し送る
		c.Write(bytes.Repeat([]byte{0}, 64<<10))
		d, ok := jwaitClosed(c, 15*time.Second)
		fmt.Printf("jbig: 長さ %d KB → 閉じた=%v（%s）\n", size>>10, ok, d.Round(time.Millisecond))
		c.Close()
	}
}

func jflood(n int) {
	var ok, refused int32
	conns := make([]net.Conn, 0, n)
	for i := 0; i < n; i++ {
		c, err := net.DialTimeout("tcp", addr, 3*time.Second)
		if err != nil {
			refused++
			continue
		}
		conns = append(conns, c)
	}
	time.Sleep(500 * time.Millisecond)
	for _, c := range conns {
		c.SetReadDeadline(time.Now().Add(200 * time.Millisecond))
		var x [1]byte
		_, err := c.Read(x[:])
		if ne, isNe := err.(net.Error); isNe && ne.Timeout() {
			ok++
		} else {
			refused++
		}
	}
	fmt.Printf("jflood: %d 本つないだ → 開いたまま %d 本・すぐ閉じられた %d 本\n", n, ok, refused)
	fmt.Println("jflood: つないだまま状態の一覧:", jstatus() > 0)
	for _, c := range conns {
		c.Close()
	}
}

func jbomb(n int) {
	proto := jstatus()
	if proto <= 0 {
		return
	}
	c, err := net.DialTimeout("tcp", addr, 3*time.Second)
	if err != nil {
		fmt.Println("jbomb:", err)
		return
	}
	defer c.Close()
	c.Write(jhandshake(proto, 2))
	var h bytes.Buffer
	jvar(&h, 0)
	jstr(&h, "BombTester")
	h.Write(make([]byte, 16))
	c.Write(jframe(h.Bytes()))
	c.SetReadDeadline(time.Now().Add(10 * time.Second))
	// 圧縮の知らせ → login 完了（圧縮つき）を読む
	f, err := jreadFrame(c)
	if err != nil {
		fmt.Println("jbomb: 圧縮の知らせが来ない:", err)
		return
	}
	if len(f) == 0 || f[0] != 3 {
		fmt.Printf("jbomb: 圧縮の知らせでない（%x）\n", f[:min(len(f), 16)])
		return
	}
	if _, err := jreadFrame(c); err != nil {
		fmt.Println("jbomb: login 完了が来ない:", err)
		return
	}
	// login_acknowledged（圧縮しない形: 0 + 中身）
	c.Write(jframe([]byte{0, 3}))
	// 8MB の 0（pid 0x7f の後ろ）を zlib で
	var z bytes.Buffer
	zw, _ := zlib.NewWriterLevel(&z, zlib.BestCompression)
	zw.Write([]byte{0x7f})
	zw.Write(make([]byte, 8<<20-1))
	zw.Close()
	var big bytes.Buffer
	jvar(&big, 8<<20)
	big.Write(z.Bytes())
	// 長さを小さく偽った形（中身は 8MB に膨らむ）
	var liar bytes.Buffer
	jvar(&liar, 300)
	liar.Write(z.Bytes())
	start := time.Now()
	sent := 0
	for i := 0; i < n; i++ {
		c.SetWriteDeadline(time.Now().Add(5 * time.Second))
		if _, err := c.Write(jframe(big.Bytes())); err != nil {
			break
		}
		if _, err := c.Write(jframe(liar.Bytes())); err != nil {
			break
		}
		sent += 2
	}
	fmt.Printf("jbomb: 1 個 %d バイト→8MB の爆弾を %d 個送った（%s）\n", z.Len(), sent, time.Since(start).Round(time.Millisecond))
	d, ok := jwaitClosed(c, 5*time.Second)
	fmt.Printf("jbomb: そのあと 閉じた=%v（%s）\n", ok, d.Round(time.Millisecond))
}
