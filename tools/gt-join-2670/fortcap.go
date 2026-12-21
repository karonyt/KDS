package main

// fortcap: ネザー要塞の湧きを BDS と karo-server で比べる（12/19 wither。phantomcap の写しに、次元の移動・文の表示を足した）。
// 元の説明: ファントムの動きを比べる場面。
//   KARO_CMDS（| 区切り。"!sleep ms" で待つ）を打ったあと、立ったまま secs 秒記録する。
//   人の動きは簡単にまねる: 自分への SetActorMotion を速さにし、毎 tick 重力 0.08・空気 0.98（横 0.91）、地面（入った高さ）で止まる。
//   出力: 「当たり」（自分の ActorEvent hurt）・自分の高さ・ファントムの位置（5 tick ごと）。
import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func fortcap(conn *minecraft.Conn, gd minecraft.GameData, name string, secs int) {
	t0 := time.Now()
	ts := func() string { return fmt.Sprintf("%6.2f", time.Since(t0).Seconds()) }
	var mu sync.Mutex
	pos := gd.PlayerPosition
	ground := pos[1]
	grounded := false
	vel := mgl32.Vec3{}
	self := gd.EntityRuntimeID
	ents := map[uint64]mgl32.Vec3{}
	names := map[uint64]string{}
	go func() {
		tick := uint64(100)
		for i := 0; ; i++ {
			time.Sleep(50 * time.Millisecond)
			tick++
			mu.Lock()
			pos = pos.Add(vel)
			vel[1] = (vel[1] - 0.08) * 0.98
			if pos[1] <= ground {
				pos[1] = ground
				vel[1] = 0
				vel[0] *= 0.546
				vel[2] *= 0.546
			} else {
				vel[0] *= 0.91
				vel[2] *= 0.91
			}
			p := pos
			if i%5 == 0 {
				for rid, e := range ents {
					if names[rid] == "minecraft:phantom" {
						fmt.Printf("%s 位置 rid=%d ph=%.1f,%.1f,%.1f 人=%.2f 横=%.1f 上=%.1f\n", ts(), rid, e[0], e[1], e[2], p[1]-ground,
							mgl32.Vec2{e[0] - p[0], e[2] - p[2]}.Len(), e[1]-(p[1]-1.62))
					}
				}
			}
			mu.Unlock()
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
		}
	}()
	go func() {
		time.Sleep(3 * time.Second)
		for _, line := range strings.Split(os.Getenv("KARO_CMDS"), "|") {
			if strings.HasPrefix(line, "!sleep ") {
				n, _ := strconv.Atoi(strings.TrimPrefix(line, "!sleep "))
				time.Sleep(time.Duration(n) * time.Millisecond)
				continue
			}
			fmt.Printf("%s > %s\n", ts(), line)
			_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		}
	}()
	deadline := time.Now().Add(time.Duration(secs) * time.Second)
	for time.Now().Before(deadline) {
		_ = conn.SetReadDeadline(deadline)
		pk, err := conn.ReadPacket()
		if err != nil {
			break
		}
		dimSeen(conn, self, name, pk)
		mu.Lock()
		switch p := pk.(type) {
		case *packet.ChangeDimension:
			pos = p.Position.Add(mgl32.Vec3{0, 1.62, 0})
			ground, grounded = pos[1], true
			vel = mgl32.Vec3{}

		case *packet.AddActor:
			ents[p.EntityRuntimeID] = p.Position
			names[p.EntityRuntimeID] = p.EntityType
			fmt.Printf("%s AddActor rid=%d %s pos=%v\n", ts(), p.EntityRuntimeID, p.EntityType, p.Position)
		case *packet.RemoveActor:
			fmt.Printf("%s RemoveActor uid=%d\n", ts(), p.EntityUniqueID)
		case *packet.MoveActorAbsolute:
			if _, ok := ents[p.EntityRuntimeID]; ok {
				ents[p.EntityRuntimeID] = p.Position
			}
		case *packet.MoveActorDelta:
			if e, ok := ents[p.EntityRuntimeID]; ok {
				if v, ok := p.PositionX.Value(); ok {
					e[0] = v
				}
				if v, ok := p.PositionY.Value(); ok {
					e[1] = v
				}
				if v, ok := p.PositionZ.Value(); ok {
					e[2] = v
				}
				ents[p.EntityRuntimeID] = e
			}
		case *packet.SetActorMotion:
			if p.EntityRuntimeID == self {
				fmt.Printf("%s 自分 Motion v=%.3f,%.3f,%.3f 人=%.2f\n", ts(), p.Velocity[0], p.Velocity[1], p.Velocity[2], pos[1]-ground)
				vel = p.Velocity
			}
		case *packet.ActorEvent:
			if p.EntityRuntimeID == self && p.EventType == packet.ActorEventHurt {
				near := ""
				for rid, e := range ents {
					if names[rid] == "minecraft:phantom" {
						near += fmt.Sprintf(" %d:%.1f", rid, e.Sub(pos.Sub(mgl32.Vec3{0, 1.62, 0})).Len())
					}
				}
				fmt.Printf("%s 当たり 人=%.2f 近さ%s\n", ts(), pos[1]-ground, near)
			}
		case *packet.UpdateAttributes:
			if p.EntityRuntimeID == self {
				for _, a := range p.Attributes {
					if a.Name == "minecraft:health" {
						fmt.Printf("%s 体力 %.1f\n", ts(), a.Value)
					}
				}
			}
		case *packet.MovePlayer:
			if p.EntityRuntimeID == self {
				fmt.Printf("%s 自分 MovePlayer pos=%v\n", ts(), p.Position)
				pos = p.Position
				ground, grounded = pos[1], true
				vel = mgl32.Vec3{}
			}
		case *packet.CorrectPlayerMovePrediction:
			fmt.Printf("%s 自分 Correct pos=%v\n", ts(), p.Position)
			pos = p.Position
			vel = p.Delta
			if !grounded {
				ground, grounded = pos[1], true
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				fmt.Printf("%s 出力 %v %s %v\n", ts(), m.Success, m.Message, m.Parameters)
			}
		case *packet.Text:
			fmt.Printf("%s 文字 %s %v\n", ts(), p.Message, p.Parameters)
		}
		mu.Unlock()
	}
	fmt.Println("OK")
	os.Exit(0)
}
