package main

// 体の大きさ・姿勢・能力・奈落の撮り比べ（pbox モード）。自分あての SetActorData（0/53/54/92 ほか）・UpdateAbilities・
// 位置の直し・体力・死を時刻つきで出す。KARO_PBOX_X/Z で場所。
import (
	"fmt"
	"os"
	"strconv"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func pboxTest(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string)) {
	me := gd.EntityRuntimeID
	t0 := time.Now()
	stage := "join"
	ts := func() string { return fmt.Sprintf("%6.2f [%s]", time.Since(t0).Seconds(), stage) }
	var pos mgl32.Vec3 = gd.PlayerPosition
	last := map[uint32]string{}
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.SetActorData:
			if p.EntityRuntimeID != me {
				return
			}
			for k, v := range p.EntityMetadata {
				s := fmt.Sprintf("%v", v)
				if k == 0 || k == 92 {
					if n, ok := v.(int64); ok {
						bits := ""
						for i := 0; i < 64; i++ {
							if n&(1<<i) != 0 {
								bits += strconv.Itoa(i+int(map[bool]int{true: 64}[k == 92])) + ","
							}
						}
						s = bits
					}
				}
				if last[k] != s {
					fmt.Printf("PB %s meta %d = %s\n", ts(), k, s)
					last[k] = s
				}
			}
		case *packet.UpdateAbilities:
			for _, l := range p.AbilityData.Layers {
				fmt.Printf("PB %s abil layer=%d avail=%x val=%x fly=%.3f vfly=%.3f walk=%.3f\n", ts(), l.Type, l.Abilities, l.Values, l.FlySpeed, l.VerticalFlySpeed, l.WalkSpeed)
			}
		case *packet.UpdateAdventureSettings:
			fmt.Printf("PB %s adv %+v\n", ts(), *p)
		case *packet.MovePlayer:
			if p.EntityRuntimeID == me {
				pos = p.Position
				fmt.Printf("PB %s moveplayer %.2f %.2f %.2f mode=%d\n", ts(), p.Position[0], p.Position[1], p.Position[2], p.Mode)
			}
		case *packet.CorrectPlayerMovePrediction:
			fmt.Printf("PB %s correct %.2f %.2f %.2f onground=%v\n", ts(), p.Position[0], p.Position[1], p.Position[2], p.OnGround)
		case *packet.UpdateAttributes:
			if p.EntityRuntimeID == me {
				for _, a := range p.Attributes {
					if a.Name == "minecraft:health" {
						fmt.Printf("PB %s health %.1f\n", ts(), a.Value)
					}
				}
			}
		case *packet.SetPlayerGameType:
			fmt.Printf("PB %s gametype %d\n", ts(), p.GameType)
		case *packet.UpdatePlayerGameType:
			fmt.Printf("PB %s upd-gametype %d\n", ts(), p.GameType)
		case *packet.Respawn:
			fmt.Printf("PB %s respawn %v state=%d\n", ts(), p.Position, p.State)
		case *packet.DeathInfo:
			fmt.Printf("PB %s deathinfo %q %v\n", ts(), p.Cause, p.Messages)
		case *packet.Text:
			fmt.Printf("PB %s text %q %v\n", ts(), p.Message, p.Parameters)
		case *packet.ActorEvent:
			if p.EntityRuntimeID == me {
				fmt.Printf("PB %s actorevent %d %d\n", ts(), p.EventType, p.EventData)
			}
		case *packet.SetActorMotion:
			if p.EntityRuntimeID == me {
				fmt.Printf("PB %s motion %v\n", ts(), p.Velocity)
			}
		case *packet.UpdateBlock:
			fmt.Printf("PB %s block %v %d layer=%d\n", ts(), p.Position, p.NewBlockRuntimeID, p.Layer)
		case *packet.UpdateSubChunkBlocks:
			for _, e := range p.Blocks {
				fmt.Printf("PB %s sblock %v %d\n", ts(), e.BlockPos, e.BlockRuntimeID)
			}
		case *packet.ChangeDimension:
			fmt.Printf("PB %s changedim %d %v\n", ts(), p.Dimension, p.Position)
			pos = p.Position
			go func() {
				time.Sleep(300 * time.Millisecond)
				_ = conn.WritePacket(&packet.PlayerAction{EntityRuntimeID: me, ActionType: protocol.PlayerActionDimensionChangeDone})
			}()
		case *packet.PlayerList, *packet.AvailableCommands:
		}
	})
	x, _ := strconv.Atoi(os.Getenv("KARO_PBOX_X"))
	z, _ := strconv.Atoi(os.Getenv("KARO_PBOX_Z"))
	y := 100
	tick := uint64(5000)
	send := func(p mgl32.Vec3, flags ...int) {
		tick++
		pk := &packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), InputMode: packet.InputModeMouse, PlayMode: packet.PlayModeNormal, InteractionModel: packet.InteractionModelCrosshair}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
		_ = conn.Flush()
	}
	idle := func(n int, flags ...int) {
		for i := 0; i < n; i++ {
			send(pos, flags...)
			time.Sleep(50 * time.Millisecond)
		}
	}
	go func() {
		time.Sleep(14 * time.Second) // op を待つ
		stage = "setup"
		cmd("gamerule doDaylightCycle false")
		cmd("gamemode survival")
		cmd(fmt.Sprintf("tickingarea add %d 90 %d %d 110 %d pb", x-8, z-8, x+8, z+8))
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d stone", x-5, y-1, z-5, x+5, y-1, z+5))
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", x-5, y, z-5, x+5, y+4, z+5))
		cmd(fmt.Sprintf("tp @s %d %d %d", x, y, z))
		time.Sleep(4 * time.Second)
		pos = mgl32.Vec3{float32(x) + 0.5, float32(y) + 1.62, float32(z) + 0.5}
		idle(20)
		stage = "sneak"
		send(pos, packet.InputFlagStartSneaking, packet.InputFlagSneaking, packet.InputFlagSneakDown, packet.InputFlagSneakPressedRaw, packet.InputFlagSneakCurrentRaw)
		idle(30, packet.InputFlagSneaking, packet.InputFlagSneakDown, packet.InputFlagSneakCurrentRaw)
		send(pos, packet.InputFlagStopSneaking, packet.InputFlagSneakReleasedRaw)
		idle(20)
		stage = "crawl"
		send(pos, packet.InputFlagStartCrawling)
		idle(30)
		send(pos, packet.InputFlagStopCrawling)
		idle(20)
		stage = "crawl-gap"
		cmd(fmt.Sprintf("setblock %d %d %d stone", x, y+1, z))
		time.Sleep(500 * time.Millisecond)
		send(pos, packet.InputFlagStartCrawling)
		idle(30)
		send(pos, packet.InputFlagStopCrawling)
		idle(10)
		cmd(fmt.Sprintf("setblock %d %d %d air", x, y+1, z))
		idle(10)
		stage = "trapdoor-gap"
		cmd(fmt.Sprintf("setblock %d %d %d oak_trapdoor [\"open_bit\"=true,\"direction\"=0]", x, y, z))
		cmd(fmt.Sprintf("setblock %d %d %d stone", x, y+1, z))
		time.Sleep(500 * time.Millisecond)
		send(pos, packet.InputFlagStartCrawling)
		idle(30)
		send(pos, packet.InputFlagStopCrawling)
		idle(10)
		cmd(fmt.Sprintf("setblock %d %d %d air", x, y+1, z))
		cmd(fmt.Sprintf("setblock %d %d %d air", x, y, z))
		idle(10)
		stage = "door"
		cmd(fmt.Sprintf("setblock %d %d %d wooden_door [\"open_bit\"=true]", x, y, z))
		idle(40)
		cmd(fmt.Sprintf("setblock %d %d %d wooden_door [\"open_bit\"=false]", x, y, z))
		idle(40)
		cmd(fmt.Sprintf("setblock %d %d %d air", x, y, z))
		cmd(fmt.Sprintf("setblock %d %d %d air", x, y+1, z))
		idle(10)
		stage = "swim-dry"
		send(pos, packet.InputFlagStartSwimming)
		idle(30)
		send(pos, packet.InputFlagStopSwimming)
		idle(20)
		stage = "swim-water"
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d water", x-2, y, z-2, x+2, y+2, z+2))
		time.Sleep(time.Second)
		send(pos, packet.InputFlagStartSwimming, packet.InputFlagSprinting, packet.InputFlagStartSprinting, packet.InputFlagSprintDown, packet.InputFlagUp)
		idle(30, packet.InputFlagSprinting, packet.InputFlagSprintDown, packet.InputFlagUp)
		send(pos, packet.InputFlagStopSwimming, packet.InputFlagStopSprinting)
		idle(20)
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", x-2, y, z-2, x+2, y+2, z+2))
		stage = "spectator"
		cmd("gamemode spectator")
		idle(30)
		send(pos, packet.InputFlagStartFlying, packet.InputFlagJumpDown, packet.InputFlagJumping)
		idle(30)
		send(pos, packet.InputFlagStopFlying)
		idle(30)
		send(pos, packet.InputFlagStartFlying)
		idle(20)
		stage = "creative-fly"
		cmd("gamemode creative")
		idle(20)
		send(pos, packet.InputFlagStartFlying)
		idle(20)
		send(pos, packet.InputFlagStopFlying)
		idle(20)
		stage = "fall-void"
		cmd("gamemode survival")
		idle(10)
		if os.Getenv("KARO_PBOX_FALL") != "" {
			cmd(fmt.Sprintf("tp @s %d -70 %d", x+40, z))
			time.Sleep(time.Second)
			p := pos
			v := float32(0)
			for i := 0; i < 200 && p[1] > -400; i++ {
				v = (v + 0.08) * 0.98
				if v > 3.92 {
					v = 3.92
				}
				p[1] -= v
				send(p)
				time.Sleep(50 * time.Millisecond)
			}
			pos = p
			idle(40)
			cmd("gamemode survival")
			idle(10)
		}
		stage = "nether-void-50"
		cmd(fmt.Sprintf("execute in nether run tp @s %d -50 %d", x, z))
		for i := 0; i < 60; i++ {
			send(pos)
			time.Sleep(50 * time.Millisecond)
		}
		stage = "nether-void-70"
		cmd(fmt.Sprintf("execute in nether run tp @s %d -70 %d", x, z))
		for i := 0; i < 60; i++ {
			send(pos)
			time.Sleep(50 * time.Millisecond)
		}
		cmd("effect @s instant_health 1 10")
		cmd(fmt.Sprintf("execute in overworld run tp @s %d 101 %d", x, z))
		idle(60)
		stage = "void"
		cmd(fmt.Sprintf("tp @s %d -140 %d", x, z))
		time.Sleep(time.Second)
		for i := 0; i < 160; i++ {
			send(pos)
			time.Sleep(50 * time.Millisecond)
		}
		stage = "end"
		fmt.Println("PB END")
	}()
}
