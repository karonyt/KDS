package main

// pushcap: エンティティの押し合いを BDS と KDS で同じ手順で撮る（12/12 資源4「エンティティを押せない」）。
//   KARO_RAKNET=1 gt-join <BDS> Cap 0 pushcap      … BDS（raknet）
//   gt-join http://<karo> Cap 0 pushcap            … KDS
// main.go に「if mode == "pushcap" { pushcapTest(conn, gd, name) }」と mobcap.go（mobcapOn・hooks）が要る（/srv/bulk/work/gtj-push）。
// PUSH_OUT（既定 pushcap.log）へ 1 行 1 パケット: <ms> <種類> ...
// PUSH_SCEN: walk,law,thr,pair2,cram,crowd,cart,boat,mobpush,perf。PUSH_BASE="x y z"（足場の上の足。BDS の平らな世界は "0 -60 0"・KDS は "0 200 0"）

import (
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func pushcapTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	mobcapOn = true
	outPath := os.Getenv("PUSH_OUT")
	if outPath == "" {
		outPath = "pushcap.log"
	}
	f, err := os.Create(outPath)
	if err != nil {
		fmt.Println("NG 記録:", err)
		return
	}
	var mu sync.Mutex
	t0 := time.Now()
	me := gd.EntityRuntimeID
	kind := map[uint64]string{}
	pos := map[uint64]mgl32.Vec3{}
	logf := func(format string, a ...any) {
		fmt.Fprintf(f, "%d ", time.Since(t0).Milliseconds())
		fmt.Fprintf(f, format, a...)
		fmt.Fprintln(f)
	}
	short := func(s string) string { return strings.TrimPrefix(s, "minecraft:") }
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			kind[p.EntityRuntimeID] = short(p.EntityType)
			pos[p.EntityRuntimeID] = p.Position
			logf("add %d %s %.3f %.3f %.3f", p.EntityRuntimeID, short(p.EntityType), p.Position[0], p.Position[1], p.Position[2])
		case *packet.RemoveActor:
			logf("remove %d", p.EntityUniqueID)
		case *packet.MoveActorDelta:
			q := pos[p.EntityRuntimeID]
			if v, ok := p.PositionX.Value(); ok {
				q[0] = v
			}
			if v, ok := p.PositionY.Value(); ok {
				q[1] = v
			}
			if v, ok := p.PositionZ.Value(); ok {
				q[2] = v
			}
			pos[p.EntityRuntimeID] = q
			logf("pos %d %s %.4f %.4f %.4f", p.EntityRuntimeID, kind[p.EntityRuntimeID], q[0], q[1], q[2])
		case *packet.MoveActorAbsolute:
			if p.Flags&0x80 != 0 {
				return
			}
			pos[p.EntityRuntimeID] = p.Position
			logf("abs %d %s %.4f %.4f %.4f", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.Position[0], p.Position[1], p.Position[2])
		case *packet.SetActorMotion:
			who := kind[p.EntityRuntimeID]
			if p.EntityRuntimeID == me {
				who = "ME"
			}
			logf("motion %d %s %.4f %.4f %.4f", p.EntityRuntimeID, who, p.Velocity[0], p.Velocity[1], p.Velocity[2])
		case *packet.MotionPredictionHints:
			logf("hints %d %s %.4f %.4f %.4f", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.Velocity[0], p.Velocity[1], p.Velocity[2])
		case *packet.MovePlayer:
			if p.EntityRuntimeID == me {
				logf("moveplayer ME %.4f %.4f %.4f mode=%d", p.Position[0], p.Position[1], p.Position[2], p.Mode)
			}
		case *packet.CorrectPlayerMovePrediction:
			logf("correct ME %.4f %.4f %.4f d=%.4f %.4f %.4f", p.Position[0], p.Position[1], p.Position[2], p.Delta[0], p.Delta[1], p.Delta[2])
		case *packet.ActorEvent:
			logf("event %d %s %d %d", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.EventType, p.EventData)
		case *packet.UpdateAttributes:
			for _, a := range p.Attributes {
				if a.Name == "minecraft:health" {
					logf("health %d %s %.1f", p.EntityRuntimeID, kind[p.EntityRuntimeID], a.Value)
				}
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				if !m.Success {
					logf("cmdfail %s %v", m.Message, m.Parameters)
				}
			}
		}
	})
	cmd := func(line string) {
		mu.Lock()
		logf("> %s", line)
		mu.Unlock()
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(120 * time.Millisecond)
	}
	phase := func(s string) {
		mu.Lock()
		logf("# phase %s", s)
		mu.Unlock()
		fmt.Printf("[%s] 場面 %s\n", name, s)
	}
	p := gd.PlayerPosition
	bx, by, bz := float32(int(p[0])), float32(150), float32(int(p[2]))
	if b := os.Getenv("PUSH_BASE"); b != "" {
		fmt.Sscan(b, &bx, &by, &bz)
	}
	at := func(dx, dy, dz float32) string { return fmt.Sprintf("%.2f %.2f %.2f", bx+dx, by+dy, bz+dz) }
	blk := func(dx, dy, dz int) string { return fmt.Sprintf("%d %d %d", int(bx)+dx, int(by)+dy, int(bz)+dz) }
	// 自分の位置（足）。入力は 20 回/秒
	var emu sync.Mutex
	feet := mgl32.Vec3{p[0], p[1] - 1.62, p[2]}
	setFeet := func(x, y, z float32) {
		emu.Lock()
		feet = mgl32.Vec3{bx + x, by + y, bz + z}
		emu.Unlock()
		mu.Lock()
		logf("me %.4f %.4f %.4f", bx+x, by+y, bz+z)
		mu.Unlock()
	}
	go func() {
		tick := uint64(1)
		var prev mgl32.Vec3
		for {
			time.Sleep(50 * time.Millisecond)
			tick++
			emu.Lock()
			e := feet.Add(mgl32.Vec3{0, 1.62, 0})
			emu.Unlock()
			d := e.Sub(prev)
			if prev == (mgl32.Vec3{}) {
				d = mgl32.Vec3{}
			}
			prev = e
			if conn.WritePacket(&packet.PlayerAuthInput{Position: e, Delta: d, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), InputMode: packet.InputModeMouse, PlayMode: packet.PlayModeNormal, InteractionModel: packet.InteractionModelCrosshair}) != nil {
				return
			}
		}
	}()
	// 足を (x0,z0) から (x1,z1) へ 1 tick に step ずつ動かし、着いたら hold tick 待つ
	walk := func(x0, z0, x1, z1, step float32, hold int) {
		dx, dz := x1-x0, z1-z0
		n := int(mgl32.Vec2{dx, dz}.Len()/step + 0.5)
		for i := 0; i <= n; i++ {
			t := float32(i) / float32(max(n, 1))
			// BDS は動きをサーバーで決める（入力と違う位置は戻される）ので、/tp で置く（KDS も同じにする）
			_ = conn.WritePacket(&packet.CommandRequest{CommandLine: "tp @s " + at(x0+dx*t, 0, z0+dz*t), CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
			setFeet(x0+dx*t, 0, z0+dz*t)
			time.Sleep(50 * time.Millisecond)
		}
		time.Sleep(time.Duration(hold) * 50 * time.Millisecond)
	}
	scen := os.Getenv("PUSH_SCEN")
	if scen == "" {
		scen = "walk,pair,cram,crowd,cart,boat,mobpush"
	}
	place := func(x, z float32) {
		cmd("tp @s " + at(x, 0, z))
		setFeet(x, 0, z)
	}
	go func() {
		time.Sleep(2 * time.Second)
		phase("setup")
		cmd("tp @s " + at(-12, 0, -12))
		setFeet(-12, 0, -12)
		time.Sleep(6 * time.Second) // チャンクを待つ
		for _, c := range []string{"gamerule domobspawning false", "gamerule dodaylightcycle false", "gamerule mobgriefing false", "time set noon", "weather clear",
			"gamemode survival", "difficulty peaceful", "gamerule domobloot false",
			"effect @s resistance 100000 255 true", "effect @s regeneration 100000 255 true", "effect @s saturation 100000 255 true"} {
			cmd(c)
		}
		cmd("fill " + blk(-16, -2, -16) + " " + blk(16, -1, 16) + " stone")
		cmd("fill " + blk(-16, 0, -16) + " " + blk(16, 5, 16) + " air")
		time.Sleep(2 * time.Second)
		cmd("kill @e[type=!player]")
		time.Sleep(time.Second)
		slow := func() { cmd("effect @e[type=cow] slowness 1000 20 true"); cmd("effect @e[type=sheep] slowness 1000 20 true") }
		for _, s := range strings.Split(scen, ",") {
			switch s {
			case "walk":
				// 牛に歩いてぶつかる（0.1/tick で 4 ブロック。そのあと重なったまま 2 秒）
				place(-3.5, 0.5)
				time.Sleep(time.Second)
				cmd("summon cow " + at(0.5, 0, 0.5))
				slow()
				time.Sleep(2 * time.Second)
				phase("walk")
				walk(-3.5, 0.5, 0.5, 0.5, 0.1, 40)
				phase("walk-fast")
				walk(0.5, 0.5, 4.5, 0.5, 0.2, 40)
			case "law":
				// 押す強さ: 牛 2 頭を x に 0.3 ずらす（効果なし／鈍化あり）・人と牛を 0.5 重ねる（効果なし／鈍化あり）
				place(-12, -12)
				phase("law")
				cmd("summon cow " + at(-8.5, 0, 12.5))
				cmd("summon cow " + at(-8.2, 0, 12.5))
				cmd("summon sheep " + at(-2.5, 0, 12.5))
				cmd("summon sheep " + at(-2.5, 0, 12.8))
				cmd("effect @e[type=sheep] slowness 1000 20 true")
				time.Sleep(3 * time.Second)
				cmd("kill @e[type=!player]")
				time.Sleep(time.Second)
				phase("law-player")
				cmd("summon cow " + at(4.5, 0, 4.5))
				time.Sleep(500 * time.Millisecond)
				place(4.0, 4.5)
				time.Sleep(3 * time.Second)
				cmd("kill @e[type=!player]")
				time.Sleep(time.Second)
				phase("law-player-slow")
				cmd("summon cow " + at(4.5, 0, -4.5))
				slow()
				time.Sleep(500 * time.Millisecond)
				place(4.0, -4.5)
				time.Sleep(3 * time.Second)
			case "thr":
				// 押し合いの始まる距離: 牛どうし（x にずらす）と、人と牛
				place(-14, -14)
				phase("thr-mob")
				for i, d := range []float32{0.89, 0.92, 0.95, 1.0, 1.1, 1.3} {
					z := -12.5 + float32(i)*4
					cmd("summon cow " + at(-10.5, 0, z))
					cmd("summon cow " + at(-10.5+d, 0, z))
				}
				slow()
				time.Sleep(3 * time.Second)
				cmd("kill @e[type=!player]")
				time.Sleep(time.Second)
				for i, d := range playerDs() {
					z := -12.5 + float32(i)*4
					cmd("summon cow " + at(6.5, 0, z))
					slow()
					time.Sleep(500 * time.Millisecond)
					phase(fmt.Sprintf("thr-player %.2f", d))
					place(6.5-d, z)
					time.Sleep(2 * time.Second)
				}
				cmd("kill @e[type=!player]")
				time.Sleep(time.Second)
				// 斜め（x 0.3・z 0.2）
				phase("thr-diag")
				cmd("summon cow " + at(0.5, 0, 0.5))
				cmd("summon cow " + at(0.8, 0, 0.7))
				slow()
				time.Sleep(3 * time.Second)
			case "pair2":
				// 重なり方を変えて 2 頭ずつ（同時に出す）・落ち着いた牛を tp で重ねる・落ち着いた牛に人が tp で重なる
				place(-14, -14)
				phase("pair2")
				offs := [][2]float32{{0.1, 0.05}, {0.3, 0}, {0.2, 0.2}, {0.05, 0}, {0.6, 0}, {0, 0}}
				for i, o := range offs {
					x := -10.5 + float32(i)*4
					cmd("summon cow " + at(x, 0, 10.5))
					cmd("summon cow " + at(x+o[0], 0, 10.5+o[1]))
				}
				slow()
				time.Sleep(3 * time.Second)
				phase("settled")
				for i := range offs {
					x := -10.5 + float32(i)*4
					cmd("summon cow " + at(x, 0, 2.5))
					cmd("summon cow " + at(x+2, 0, 2.5))
				}
				slow()
				time.Sleep(3 * time.Second)
				phase("settled-tp")
				for i, o := range offs {
					x := -10.5 + float32(i)*4
					cmd(fmt.Sprintf("tp @e[type=cow,x=%.2f,y=%.2f,z=%.2f,r=0.3] %s", bx+x+2, by, bz+2.5, at(x+o[0]+0.0001, 0, 2.5+o[1])))
				}
				time.Sleep(3 * time.Second)
				phase("settled-player")
				cmd("summon cow " + at(10.5, 0, -10.5))
				slow()
				time.Sleep(3 * time.Second)
				place(9.9, -10.5)
				time.Sleep(3 * time.Second)
			case "perf":
				// 重さ: 15×15 の囲いに牛 300 頭・2×2 に 150 頭（20 秒）
				cmd("fill " + blk(-16, 0, -16) + " " + blk(0, 0, 0) + " oak_fence")
				cmd("fill " + blk(-15, 0, -15) + " " + blk(-1, 0, -1) + " air")
				cmd("fill " + blk(4, 0, 4) + " " + blk(7, 0, 7) + " oak_fence")
				cmd("fill " + blk(5, 0, 5) + " " + blk(6, 0, 6) + " air")
				place(10, -10)
				phase("perf")
				for i := 0; i < 300; i++ {
					_ = conn.WritePacket(&packet.CommandRequest{CommandLine: "summon cow " + at(-15+float32(i%15), 0, -15+float32(i/15%15)+0.5), CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
					time.Sleep(60 * time.Millisecond)
				}
				for i := 0; i < 150; i++ {
					_ = conn.WritePacket(&packet.CommandRequest{CommandLine: "summon cow " + at(6, 0, 6), CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
					time.Sleep(60 * time.Millisecond)
				}
				time.Sleep(20 * time.Second)
			case "pair":
				// 同じ所に 2 頭（離れる速さ）
				place(-12, -12)
				cmd("summon cow " + at(-6.5, 0, 6.5))
				cmd("summon cow " + at(-6.4, 0, 6.55))
				slow()
				phase("pair")
				time.Sleep(4 * time.Second)
			case "cram":
				// 1×1 の囲いに 30 頭（詰め込み 24 を超える → ダメージ）
				cmd("fill " + blk(7, 0, 7) + " " + blk(9, 0, 9) + " oak_fence")
				cmd("setblock " + blk(8, 0, 8) + " air")
				time.Sleep(500 * time.Millisecond)
				phase("cram")
				for i := 0; i < 30; i++ {
					cmd("summon cow " + at(8.5, 0, 8.5))
				}
				slow()
				time.Sleep(8 * time.Second)
			case "crowd":
				// 3×3 の囲いに 9 頭を真ん中へ（広がり方）
				cmd("fill " + blk(-10, 0, -4) + " " + blk(-6, 0, 0) + " oak_fence")
				cmd("fill " + blk(-9, 0, -3) + " " + blk(-7, 0, -1) + " air")
				time.Sleep(500 * time.Millisecond)
				phase("crowd")
				for i := 0; i < 9; i++ {
					cmd("summon sheep " + at(-7.5, 0, -1.5))
				}
				slow()
				time.Sleep(5 * time.Second)
			case "cart":
				// レールの上のトロッコを歩いて押す
				cmd("fill " + blk(-12, 0, -8) + " " + blk(12, 0, -8) + ` rail ["rail_direction"=1]`)
				time.Sleep(500 * time.Millisecond)
				place(-6.5, -7.5)
				cmd("summon minecart " + at(-2.5, 0, -7.5))
				time.Sleep(2 * time.Second)
				phase("cart")
				walk(-6.5, -7.5, -2.0, -7.5, 0.1, 60)
			case "boat":
				// 地面のボートを歩いて押す
				place(4.5, -12.5)
				cmd("summon boat " + at(8.5, 0, -12.5))
				time.Sleep(2 * time.Second)
				phase("boat")
				walk(4.5, -12.5, 8.5, -12.5, 0.1, 60)
			case "mobpush":
				// 立っている人に牛を重ねる（サーバーから人へ何を送るか）
				place(12.5, 12.5)
				time.Sleep(time.Second)
				phase("mobpush")
				cmd("summon cow " + at(12.7, 0, 12.5))
				cmd("summon cow " + at(12.5, 0, 12.6))
				slow()
				time.Sleep(4 * time.Second)
			}
			cmd("kill @e[type=!player]")
			time.Sleep(1500 * time.Millisecond)
		}
		phase("end")
		mu.Lock()
		f.Sync()
		mu.Unlock()
		fmt.Printf("[%s] 終わり\n", name)
	}()
}

func playerDs() []float32 {
	out := []float32{0.76, 0.8, 0.85, 0.9, 0.95, 1.0}
	if v := os.Getenv("PUSH_PDS"); v != "" {
		out = nil
		for _, s := range strings.Split(v, ",") {
			var f float32
			fmt.Sscan(s, &f)
			out = append(out, f)
		}
	}
	return out
}
