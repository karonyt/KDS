package main

// 次元の試験（nether・end モード）。
// どのモードでも ChangeDimension を受けたら DimensionChangeDone を返す（dimSeen）。
// nether: 黒曜石の枠を作って火打石で点け、中に 5 秒立つ → ネザーへ。着いたゲートから一度出て、また 5 秒立つ → 地上の元のゲートの近くへ。
// end: エンドポータルの枠 12 個に目を入れる → 中に入る → エンドの 100,49,0 へ → /execute in overworld run tp で地上へ。

import (
	"fmt"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type dimState struct {
	mu     sync.Mutex
	dim    int32
	pos    mgl32.Vec3
	ch     chan *packet.ChangeDimension
	chunks map[int32]int
}

var dimS = &dimState{ch: make(chan *packet.ChangeDimension, 8), chunks: map[int32]int{}}

// 受けたパケットを見る（main の読む所から）
func dimSeen(conn *minecraft.Conn, rid uint64, name string, pk packet.Packet) {
	switch p := pk.(type) {
	case *packet.ChangeDimension:
		id, _ := p.LoadingScreenID.Value()
		fmt.Printf("[%s] 次元の変更 dim=%d 位置=%v respawn=%v 画面=%d\n", name, p.Dimension, p.Position, p.Respawn, id)
		dimS.mu.Lock()
		dimS.dim = p.Dimension
		dimS.pos = p.Position
		dimS.mu.Unlock()
		_ = conn.WritePacket(&packet.PlayerAction{EntityRuntimeID: rid, ActionType: protocol.PlayerActionDimensionChangeDone})
		select {
		case dimS.ch <- p:
		default:
		}
	case *packet.LevelChunk:
		dimS.mu.Lock()
		dimS.chunks[p.Dimension]++
		n := dimS.chunks[p.Dimension]
		dimS.mu.Unlock()
		if n == 1 || n == 50 {
			fmt.Printf("[%s] チャンク dim=%d %d 個目 %v sub=%d %dB\n", name, p.Dimension, n, p.Position, p.SubChunkCount, len(p.RawPayload))
		}
	}
}

// ChangeDimension の位置は足（BDS 1.26.66 と同じ）。move は目の高さで渡す
func eyeOf(p mgl32.Vec3) mgl32.Vec3 { return mgl32.Vec3{p[0], p[1] + 1.62, p[2]} }

func waitDim(name string, d time.Duration) *packet.ChangeDimension {
	select {
	case p := <-dimS.ch:
		return p
	case <-time.After(d):
		fmt.Printf("[%s] NG 次元が変わらない\n", name)
		return nil
	}
}

func netherTest(name string, cmd func(string), hold func(byte), move func(mgl32.Vec3, ...int), conn *minecraft.Conn) {
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule sendcommandfeedback true")
	cmd("/gamemode survival")
	cmd("/clear")
	cmd("/fill -146 60 14898 -143 64 14898 obsidian")
	cmd("/fill -145 61 14898 -144 63 14898 air")
	cmd("/give @s flint_and_steel")
	// ゲートの前へは /tp で（動きで 190 ブロック跳ぶとチート対策が戻し、火打石が「届かない設置」で捨てられていた）
	cmd("/tp @s -144.5 61 14896.5")
	time.Sleep(500 * time.Millisecond)
	hold(0)
	move(mgl32.Vec3{-144.5, 61.62, 14896.5})
	_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{-145, 60, 14898}, BlockFace: 1,
		HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: 301}, Count: 1}},
	}})
	time.Sleep(500 * time.Millisecond)
	cmd("/testforblock -145 61 14898 portal")
	// ゲートの中に立ち続ける（80 tick = 4 秒）
	in := mgl32.Vec3{-144.0, 61.62, 14898.5}
	got := make(chan *packet.ChangeDimension, 1)
	go func() { got <- waitDim(name, 8*time.Second) }()
	t0 := time.Now()
	var cd *packet.ChangeDimension
wait1:
	for {
		select {
		case cd = <-got:
			break wait1
		case <-time.After(50 * time.Millisecond):
			move(in)
		}
	}
	if cd == nil || cd.Dimension != 1 {
		fmt.Printf("[%s] NG ネザーへ行けない\n", name)
		return
	}
	fmt.Printf("[%s] ネザーへ %.1f 秒 位置 %v\n", name, time.Since(t0).Seconds(), cd.Position)
	time.Sleep(1500 * time.Millisecond)
	np := eyeOf(cd.Position)
	move(np)
	cmd(fmt.Sprintf("/testforblock %d %d %d portal", int(np[0]-0.5), int(np[1]-1.62+0.01), int(np[2]-0.5)))
	time.Sleep(500 * time.Millisecond)
	// 一度出る（z+2 は空いている）→ また入る → 地上へ
	out := mgl32.Vec3{np[0], np[1], np[2] + 2}
	for i := 0; i < 5; i++ {
		move(out)
		time.Sleep(50 * time.Millisecond)
	}
	go func() { got <- waitDim(name, 8*time.Second) }()
	t0 = time.Now()
	cd = nil
wait2:
	for {
		select {
		case cd = <-got:
			break wait2
		case <-time.After(50 * time.Millisecond):
			move(np)
		}
	}
	if cd == nil || cd.Dimension != 0 {
		fmt.Printf("[%s] NG 地上へ戻れない\n", name)
		return
	}
	fmt.Printf("[%s] 地上へ %.1f 秒 位置 %v（元のゲート -145..-144,61,14898）\n", name, time.Since(t0).Seconds(), cd.Position)
	time.Sleep(1000 * time.Millisecond)
	move(eyeOf(cd.Position))
	dimS.mu.Lock()
	fmt.Printf("[%s] 次元ごとのチャンク %v\n", name, dimS.chunks)
	dimS.mu.Unlock()
	fmt.Printf("[%s] ネザーの試験おわり\n", name)
}

func endTest(name string, cmd func(string), hold func(byte), move func(mgl32.Vec3, ...int), conn *minecraft.Conn, eye int32) {
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule sendcommandfeedback true")
	cmd("/gamemode creative")
	c := [3]int32{-150, 70, 14890}
	cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", c[0]-3, c[1], c[2]-3, c[0]+3, c[1]+3, c[2]+3))
	cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", c[0]-3, c[1]-1, c[2]-3, c[0]+3, c[1]-1, c[2]+3))
	ring := [][2]int32{}
	for k := int32(-1); k <= 1; k++ {
		ring = append(ring, [2]int32{k, -2}, [2]int32{k, 2}, [2]int32{-2, k}, [2]int32{2, k})
	}
	for _, o := range ring {
		cmd(fmt.Sprintf("/setblock %d %d %d end_portal_frame", c[0]+o[0], c[1], c[2]+o[1]))
	}
	cmd("/give @s ender_eye 12")
	time.Sleep(800 * time.Millisecond)
	hold(0)
	move(mgl32.Vec3{float32(c[0]) + 0.5, float32(c[1]) + 1.62, float32(c[2]) - 3.5})
	for _, o := range ring {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{c[0] + o[0], c[1], c[2] + o[1]}, BlockFace: 1,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: eye}, Count: 1}},
		}})
		time.Sleep(60 * time.Millisecond)
	}
	time.Sleep(500 * time.Millisecond)
	cmd(fmt.Sprintf("/testforblock %d %d %d end_portal", c[0], c[1], c[2]))
	cmd(fmt.Sprintf("/testforblock %d %d %d end_portal", c[0]+1, c[1], c[2]-1))
	time.Sleep(300 * time.Millisecond)
	got := make(chan *packet.ChangeDimension, 1)
	go func() { got <- waitDim(name, 5*time.Second) }()
	var cd *packet.ChangeDimension
wait1:
	for {
		select {
		case cd = <-got:
			break wait1
		case <-time.After(50 * time.Millisecond):
			move(mgl32.Vec3{float32(c[0]) + 0.5, float32(c[1]) + 1.62, float32(c[2]) + 0.5})
		}
	}
	if cd == nil || cd.Dimension != 2 {
		fmt.Printf("[%s] NG エンドへ行けない\n", name)
		return
	}
	fmt.Printf("[%s] エンドへ 位置 %v\n", name, cd.Position)
	time.Sleep(1500 * time.Millisecond)
	move(eyeOf(cd.Position))
	cmd("/testforblock 100 48 0 obsidian")
	cmd("/testforblock 0 60 0 end_stone")
	cmd("/setblock 101 49 1 glowstone")
	time.Sleep(500 * time.Millisecond)
	cmd("/execute in overworld run tp @s -144 70 14885")
	cd = waitDim(name, 5*time.Second)
	if cd == nil || cd.Dimension != 0 {
		fmt.Printf("[%s] NG execute in overworld で戻れない\n", name)
		return
	}
	time.Sleep(1000 * time.Millisecond)
	// 地上の同じ位置は光石になっていない（次元が分かれている）
	cmd("/testforblock 101 49 1 glowstone")
	cmd("/execute in the_end run testforblock 101 49 1 glowstone")
	cmd("/execute in nether run tp @s 10 70 10")
	cd = waitDim(name, 5*time.Second)
	if cd != nil {
		fmt.Printf("[%s] execute in nether → dim=%d\n", name, cd.Dimension)
	}
	time.Sleep(1500 * time.Millisecond)
	dimS.mu.Lock()
	fmt.Printf("[%s] 次元ごとのチャンク %v\n", name, dimS.chunks)
	dimS.mu.Unlock()
	fmt.Printf("[%s] エンドの試験おわり\n", name)
}
