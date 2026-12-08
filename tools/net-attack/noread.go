package main

// noread: ふつうに入ってから、受け取るのをやめる（下の NetherNet の ReadPacket を止める。gophertunnel は
// アプリが読まなくても裏で受け取り続けるので、その下で止める）。サーバーが何秒で切るかを見る。
// 止めている間も、こちらからは動く入力を送り続ける（サーバーにチャンクなどを送らせる）。

import (
	"context"
	"fmt"
	"net"
	"sync/atomic"
	"time"

	"github.com/df-mc/go-nethernet"
	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/google/uuid"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type pausedConn struct {
	*nethernet.Conn
	paused *atomic.Bool
	closed chan struct{}
}

func (c *pausedConn) ReadPacket() ([]byte, error) {
	for c.paused.Load() {
		select {
		case <-c.closed:
			return nil, net.ErrClosed
		case <-time.After(50 * time.Millisecond):
		}
	}
	return c.Conn.ReadPacket()
}

type pausedNet struct {
	minecraft.NetherNet
	paused *atomic.Bool
	conn   *pausedConn
}

func (n *pausedNet) DialContext(ctx context.Context, address string) (net.Conn, error) {
	c, err := n.NetherNet.DialContext(ctx, address)
	if err != nil {
		return nil, err
	}
	nc, ok := c.(*nethernet.Conn)
	if !ok {
		return c, nil
	}
	n.conn = &pausedConn{Conn: nc, paused: n.paused, closed: make(chan struct{})}
	return n.conn, nil
}

func noread(secs int) {
	var paused atomic.Bool
	pn := &pausedNet{paused: &paused}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	d := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: "NoReader"}}
	c, err := d.DialContextNetwork(ctx, pn, "http://"+addr)
	if err != nil {
		fmt.Println("noread: 入れない:", err)
		return
	}
	defer c.Close()
	if err := c.DoSpawnContext(ctx); err != nil {
		fmt.Println("noread: スポーンできない:", err)
		return
	}
	pos := c.GameData().PlayerPosition
	spawn := pos
	// 遠くまでのチャンクを頼んでから止める（サーバーに数 MB 送らせる）
	c.WritePacket(&packet.RequestChunkRadius{ChunkRadius: 32, MaxChunkRadius: 32})
	c.Flush()
	paused.Store(true)
	start := time.Now()
	fmt.Println("noread: 入った。受け取るのを止める")
	tick := uint64(0)
	for time.Since(start) < time.Duration(secs)*time.Second {
		tick++
		// 少しずつ歩く（チャンクの境目をまたがせる）
		pos = pos.Add(mgl32.Vec3{0.6, 0, 0})
		err := c.WritePacket(&packet.PlayerAuthInput{Position: pos, Tick: tick, InputMode: packet.InputModeMouse, PlayMode: packet.PlayModeNormal, InteractionModel: packet.InteractionModelCrosshair})
		if err == nil {
			// 返事の大きいコマンドでサーバーに送らせる（受け取らない相手に溜まるか）
			// 運営の権限があれば 1 秒ごとに遠くへ飛ぶ（新しいチャンクを送らせる）。無ければ /help
			line := "/help"
			if tick%20 == 0 {
				// スポーンと遠くを行き来する（戻るたびに、スポーンの周りの中身のあるチャンクを送り直させる）
				x := spawn.X()
				if tick%40 == 0 {
					x += 3000
				}
				line = fmt.Sprintf("/tp @s %.1f %.1f %.1f", x, spawn.Y()+20, spawn.Z())
			}
			err = c.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer, UUID: uuid.New()}})
		}
		if err == nil {
			err = c.Flush()
		}
		if err != nil {
			fmt.Printf("noread: %s で送れなくなった: %s\n", time.Since(start).Round(time.Second), short(err))
			return
		}
		select {
		case <-c.Context().Done():
			fmt.Printf("noread: %s で切られた\n", time.Since(start).Round(time.Second))
			return
		case <-time.After(50 * time.Millisecond):
		}
	}
	fmt.Printf("noread: %d 秒たっても切られなかった\n", secs)
}
