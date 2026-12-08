package main

// RakNet: 接続を開く 2 往復（OCR1/OCR2）のあと、つながったあとのデータグラムを壊して送る。
// 大きすぎる分割（数 2^31）・分割番号の穴・順番番号の飛び・ACK/NACK の洪水（範囲 65535 個）・同じ番号の再送の嵐。
// 送り終えたら ping に返事があるか（落ちていないか）を見る。

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"math/rand"
	"net"
	"time"
)

var rakMagic = []byte{0x00, 0xff, 0xff, 0x00, 0xfe, 0xfe, 0xfe, 0xfe, 0xfd, 0xfd, 0xfd, 0xfd, 0x12, 0x34, 0x56, 0x78}

func u24(b *bytes.Buffer, v uint32) { b.Write([]byte{byte(v), byte(v >> 8), byte(v >> 16)}) }

func rakPing(c *net.UDPConn) bool {
	var b bytes.Buffer
	b.WriteByte(0x01)
	binary.Write(&b, binary.BigEndian, time.Now().UnixMilli())
	b.Write(rakMagic)
	binary.Write(&b, binary.BigEndian, int64(42))
	for i := 0; i < 3; i++ {
		c.Write(b.Bytes())
		c.SetReadDeadline(time.Now().Add(time.Second))
		buf := make([]byte, 2048)
		for {
			n, err := c.Read(buf)
			if err != nil {
				break
			}
			if n > 0 && buf[0] == 0x1c {
				return true
			}
		}
	}
	return false
}

func rakOpen(c *net.UDPConn) (bool, string) {
	var o1 bytes.Buffer
	o1.WriteByte(0x05)
	o1.Write(rakMagic)
	o1.WriteByte(11)
	o1.Write(make([]byte, 1400-o1.Len()-28))
	c.Write(o1.Bytes())
	c.SetReadDeadline(time.Now().Add(2 * time.Second))
	buf := make([]byte, 2048)
	n, err := c.Read(buf)
	if err != nil || n == 0 {
		return false, fmt.Sprintf("OCR1 の返事なし（%v）", err)
	}
	if buf[0] != 0x06 {
		return false, fmt.Sprintf("OCR1 の返事が %x", buf[0])
	}
	var o2 bytes.Buffer
	o2.WriteByte(0x07)
	o2.Write(rakMagic)
	o2.Write([]byte{4, ^byte(127), ^byte(0), ^byte(0), ^byte(1)})
	binary.Write(&o2, binary.BigEndian, uint16(19132))
	binary.Write(&o2, binary.BigEndian, uint16(1400))
	binary.Write(&o2, binary.BigEndian, int64(rand.Uint64()))
	c.Write(o2.Bytes())
	n, err = c.Read(buf)
	if err != nil || n == 0 {
		return false, "OCR2 の返事なし"
	}
	return buf[0] == 0x08, fmt.Sprintf("OCR2 の返事 %x", buf[0])
}

// 分割つきの reliable ordered フレーム 1 つを入れたデータグラム
func rakSplit(seq uint32, count uint32, id uint16, index uint32, body []byte) []byte {
	var b bytes.Buffer
	b.WriteByte(0x84)
	u24(&b, seq)
	b.WriteByte(3<<5 | 0x10)
	binary.Write(&b, binary.BigEndian, uint16(len(body)*8))
	u24(&b, seq)   // reliable index
	u24(&b, seq)   // ordered index
	b.WriteByte(0) // channel
	binary.Write(&b, binary.BigEndian, count)
	binary.Write(&b, binary.BigEndian, id)
	binary.Write(&b, binary.BigEndian, index)
	b.Write(body)
	return b.Bytes()
}

func rakAck(kind byte, ranges int) []byte {
	var b bytes.Buffer
	b.WriteByte(kind)
	binary.Write(&b, binary.BigEndian, uint16(ranges))
	for i := 0; i < ranges && b.Len() < 1400; i++ {
		b.WriteByte(0)
		u24(&b, 0)
		u24(&b, 0xffffff)
	}
	return b.Bytes()
}

func rakflood(n int) {
	ua, err := net.ResolveUDPAddr("udp", addr)
	if err != nil {
		fmt.Println(err)
		return
	}
	c, err := net.DialUDP("udp", nil, ua)
	if err != nil {
		fmt.Println(err)
		return
	}
	defer c.Close()
	fmt.Println("rakflood: 始めの ping:", rakPing(c))
	ok, why := rakOpen(c)
	fmt.Println("rakflood: 接続を開く:", ok, why)
	body := bytes.Repeat([]byte{0xab}, 1200)
	start := time.Now()
	for i := 0; i < n; i++ {
		var d []byte
		switch i % 6 {
		case 0: // 大きすぎる分割（数 2^31）
			d = rakSplit(uint32(i), 0x7fffffff, uint16(i), uint32(i), body)
		case 1: // 分割番号の穴（数 1000 のうち飛び飛び・毎回ちがう id）
			d = rakSplit(uint32(i), 1000, uint16(i), uint32(rand.Intn(1000)), body)
		case 2: // 順番番号の大きな飛び
			d = rakSplit(uint32(i)*4096+0xfff000, 2, uint16(i), 0, body)
		case 3:
			d = rakAck(0xc0, 65535)
		case 4:
			d = rakAck(0xa0, 65535)
		case 5: // 同じ番号の再送の嵐
			d = rakSplit(7, 2, 7, 0, body)
		}
		c.Write(d)
	}
	fmt.Printf("rakflood: %d 個を %s で送った\n", n, time.Since(start).Round(time.Millisecond))
	time.Sleep(time.Second)
	fmt.Println("rakflood: そのあとの ping:", rakPing(c))
}
