package main

// 足場・はしごの上り下り（scaffold）: 本物のクライアントのように動き、サーバーから戻される（MovePlayer reset/teleport）回数を数える。
// 12/14 Earth: 足場で上下すると下へ戻され、横の足場の無い所へ飛ばされると報告された。
// 場所: y=70 の石の床（-4..12, -130..-120）。足場の柱 A（x=0）・柱 B（x=6）を y=71..85、上を y=85 の足場の橋でつなぐ。
// はしごの柱（x=10・石の壁に付ける）も y=71..85。
// 流れ: 柱 A に入る → 0.2/tick で上る（ジャンプ）→ 柱の上に立つ 3 秒 → 橋を歩いて柱 B の上へ → 立つ 2 秒 →
//       しゃがみで 0.15/tick 下りる → 床。はしごも上って下りる。
// サーバーのログ（不正: …）は別に数える。

import (
	"fmt"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func scaffoldTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string)) {
	var mu sync.Mutex
	pos := gd.PlayerPosition
	resets := 0
	phase := "入る前"
	me := gd.EntityRuntimeID
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.MovePlayer:
			if p.EntityRuntimeID == me && (p.Mode == packet.MoveModeReset || p.Mode == packet.MoveModeTeleport) {
				if phase != "入る前" && phase != "準備" {
					fmt.Printf("[%s] 戻された（%s）: %.2f %.2f %.2f ← いた所 %.2f %.2f %.2f mode=%d\n", name, phase, p.Position[0], p.Position[1]-1.62, p.Position[2], pos[0], pos[1]-1.62, pos[2], p.Mode)
					resets++
				}
				pos = p.Position
			}
		case *packet.CorrectPlayerMovePrediction:
			fmt.Printf("[%s] CorrectPlayerMovePrediction（%s）: %.2f %.2f %.2f\n", name, phase, p.Position[0], p.Position[1], p.Position[2])
			if phase != "入る前" && phase != "準備" {
				resets++
			}
		}
	})
	tick := uint64(9000)
	var flags []int
	send := func(p mgl32.Vec3) {
		tick++
		in := protocol.NewInputFlags(packet.InputFlagCount)
		for _, f := range flags {
			in.Set(f)
		}
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputData: in})
	}
	cur := func() mgl32.Vec3 { mu.Lock(); defer mu.Unlock(); return pos }
	setPos := func(p mgl32.Vec3) { mu.Lock(); pos = p; mu.Unlock() }
	setPhase := func(s string) { mu.Lock(); phase = s; mu.Unlock() }
	nres := func() int { mu.Lock(); defer mu.Unlock(); return resets }
	step := func(d mgl32.Vec3) {
		p := cur().Add(d)
		setPos(p)
		send(p)
		time.Sleep(50 * time.Millisecond)
	}
	idle := func(n int) {
		for i := 0; i < n; i++ {
			send(cur())
			time.Sleep(50 * time.Millisecond)
		}
	}
	feet := func() float32 { return cur()[1] - 1.62 }

	time.Sleep(1500 * time.Millisecond)
	setPhase("準備")
	cmd("/gamemode survival")
	// 先に行って、まわりのチャンクができるのを待つ（できる前のコマンドは遅れて効き、動いている途中で /tp が効いた）
	cmd("/tp @s 0.5 75 -126.5")
	time.Sleep(800 * time.Millisecond)
	setPos(mgl32.Vec3{0.5, 75 + 1.62, -126.5})
	idle(200)
	cmd("/gamerule domobspawning false")
	cmd("/fill -4 70 -130 12 70 -120 stone")
	cmd("/fill -4 71 -130 12 90 -120 air")
	cmd("/fill 0 71 -125 0 85 -125 scaffolding")
	cmd("/fill 6 71 -125 6 85 -125 scaffolding")
	cmd("/fill 1 85 -125 5 85 -125 scaffolding")
	cmd("/fill 11 71 -125 11 86 -125 stone")
	cmd("/fill 10 71 -125 10 85 -125 ladder [\"facing_direction\"=4]")
	idle(60)
	cmd("/tp @s 0.5 71 -126.5")
	time.Sleep(800 * time.Millisecond)
	setPos(mgl32.Vec3{0.5, 71 + 1.62, -126.5})
	idle(60)

	// ---- 足場 ----
	setPhase("足場へ入る")
	for cur()[2] < -124.5 {
		step(mgl32.Vec3{0, 0, 0.1})
	}
	idle(5)
	setPhase("足場を上る")
	flags = []int{packet.InputFlagJumping, packet.InputFlagJumpDown, packet.InputFlagWantUp}
	for i := 0; i < 200 && feet() < 86.0; i++ {
		d := float32(0.2)
		if f := feet(); f+d > 86.0 {
			d = 86.0 - f
		}
		step(mgl32.Vec3{0, d, 0})
	}
	flags = nil
	// 本物のクライアントは柱の上でちょうど 86.0 の足（目 87.62）を送る（足し算の誤差で 85.99… にしない）
	{
		p := cur()
		setPos(mgl32.Vec3{p[0], 86 + 1.62, p[2]})
	}
	setPhase("足場の上に立つ")
	idle(60)
	setPhase("橋を歩く")
	for cur()[0] < 6.5 {
		step(mgl32.Vec3{0.2, 0, 0})
	}
	setPhase("柱 B の上に立つ")
	idle(40)
	setPhase("足場を下りる")
	flags = []int{packet.InputFlagSneaking, packet.InputFlagSneakDown, packet.InputFlagWantDown}
	for i := 0; i < 200 && feet() > 71.0; i++ {
		d := float32(-0.15)
		if f := feet(); f+d < 71.0 {
			d = 71.0 - f
		}
		step(mgl32.Vec3{0, d, 0})
	}
	flags = nil
	setPhase("床")
	idle(40)
	a := nres()
	fmt.Printf("[%s] 足場 終わり: 戻された %d 回・最後の足 %.2f %.2f %.2f\n", name, a, cur()[0], feet(), cur()[2])

	// ---- はしご ----
	setPhase("はしごへ")
	for cur()[0] < 10.45 {
		step(mgl32.Vec3{0.2, 0, 0})
	}
	for cur()[2] > -124.5 {
		step(mgl32.Vec3{0, 0, -0.1})
	}
	idle(5)
	setPhase("はしごを上る")
	flags = []int{packet.InputFlagJumping, packet.InputFlagJumpDown, packet.InputFlagWantUp}
	for i := 0; i < 200 && feet() < 85.0; i++ {
		step(mgl32.Vec3{0, 0.1176, 0})
	}
	flags = nil
	setPhase("はしごで止まる（しゃがみ）")
	flags = []int{packet.InputFlagSneaking, packet.InputFlagSneakDown}
	idle(40)
	setPhase("はしごを下りる")
	flags = nil
	for i := 0; i < 200 && feet() > 71.0; i++ {
		d := float32(-0.15)
		if f := feet(); f+d < 71.0 {
			d = 71.0 - f
		}
		step(mgl32.Vec3{0, d, 0})
	}
	setPhase("床2")
	idle(40)
	fmt.Printf("[%s] はしご 終わり: 戻された %d 回・最後の足 %.2f %.2f %.2f\n", name, nres()-a, cur()[0], feet(), cur()[2])
	fmt.Printf("[%s] scaffold 全部: 戻された %d 回\n", name, nres())
}
